//! `vitals ci`: vygeneruje `.gitlab-ci.yml` (nebo s `--github` workflow pro GitHub Actions).

use std::io::IsTerminal;
use std::path::Path;

use anyhow::{Context, Result};
use vitals_core::fix::FixPlan;
use vitals_core::{Config, Project};
use vitals_runner::ci::{self, Provider};

use crate::style;

pub struct CiArgs<'a> {
    pub path: &'a Path,
    pub github: bool,
    pub print: bool,
    pub dry_run: bool,
    pub yes: bool,
}

pub fn run(a: CiArgs) -> Result<i32> {
    let project = Project::load(a.path)?;
    let config = Config::load(&project.root).context("chyba v konfiguraci")?;
    let provider = if a.github {
        Provider::GitHub
    } else {
        Provider::GitLab
    };
    let plan = ci::plan(&project, &config);
    let text = plan.render(provider);
    if a.print {
        print!("{text}");
        return Ok(0);
    }

    let file = provider.file();
    println!(
        "{} pro {} projekt:",
        style::bold(provider.label()),
        plan.project_kind
    );
    for (name, what) in plan.jobs() {
        println!("  {}  {}", style::cyan(&format!("{name:<16}")), what);
    }
    for n in &plan.notes {
        println!("  {}", style::dim(n));
    }
    println!();

    let mut fix = FixPlan::new(&project.root);
    fix.set(
        &file,
        text,
        "CI",
        format!("{} konfigurace", provider.label()),
    );
    let diffs = fix.diffs();
    let Some(d) = diffs.first() else {
        println!(
            "{} {} je aktuální, není co měnit.",
            style::green("✓"),
            file.display()
        );
        return Ok(0);
    };
    if d.created {
        println!("{} (nový soubor)", style::bold(&d.file));
        println!("{}", style::dim("  Celý obsah ukáže `vitals ci --print`."));
    } else {
        println!("{}", style::bold(&d.file));
        for l in &d.lines {
            let painted = match l.chars().next() {
                Some('+') => style::green(l),
                Some('-') => style::red(l),
                _ => style::dim(l),
            };
            println!("  {painted}");
        }
    }
    println!();

    if a.dry_run {
        println!("Nic jsem nezapsal (--dry-run).");
        return Ok(0);
    }
    // Nový soubor nic nepřepíše, potvrzení je potřeba jen u existujícího.
    if !a.yes && !d.created {
        if !std::io::stdin().is_terminal() {
            println!("Nic jsem nezapsal. Bez terminálu potvrď přepsání přepínačem --yes.");
            return Ok(1);
        }
        if !crate::ops::confirm(&format!("Přepsat {}?", d.file)) {
            println!("Nic jsem nezapsal.");
            return Ok(0);
        }
    }
    fix.write().context("zápis CI konfigurace selhal")?;
    println!("{} Zapsáno {}.", style::green("✓"), style::bold(&d.file));
    if plan.ios.is_some() && provider == Provider::GitLab {
        println!(
            "{}",
            style::dim(&format!(
                "iOS joby potřebují macOS runner (na gitlab.com tag {}, Premium/Ultimate). Vlastní Mac runner nastavíš v `.macos`.",
                ci::GITLAB_MACOS_TAG
            ))
        );
    }
    Ok(0)
}
