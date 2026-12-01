//! `vitals deps`: zastaralé závislosti a jejich aktualizace.

use std::io::IsTerminal;
use std::path::Path;

use anyhow::{Context, Result};
use vitals_core::{Config, Project};
use vitals_runner::deps::{
    self, AnalyzeOptions, Bump, DepsReport, Ecosystem, Fetcher, FetcherOptions, NoteLevel, Row,
};

use crate::style;

pub struct DepsArgs<'a> {
    pub path: &'a Path,
    /// `Some(prázdné)` = aktualizovat vše, `Some(názvy)` = jen vybrané.
    pub update: Option<Vec<String>>,
    pub no_major: bool,
    pub all: bool,
    pub yes: bool,
    pub dry_run: bool,
    pub json: bool,
    pub refresh: bool,
}

pub fn run(a: DepsArgs) -> Result<i32> {
    let project = Project::load(a.path)?;
    let config = Config::load(&project.root).context("chyba v konfiguraci")?;
    let items = deps::inventory(&project);
    if items.is_empty() {
        println!("V projektu nejsou žádné závislosti s verzí (version catalog, build skripty, Gradle wrapper, Package.resolved, Podfile.lock).");
        return Ok(0);
    }
    let fetcher = Fetcher::new(FetcherOptions {
        repositories: config.deps.repositories.clone(),
        cache_dir: vitals_runner::gradle::vitals_dir(&project.root, "cache").ok(),
        refresh: a.refresh,
    });
    let mut artifacts: Vec<_> = items.iter().flat_map(|i| i.artifacts.clone()).collect();
    artifacts.sort();
    artifacts.dedup();
    if !a.json && std::io::stderr().is_terminal() {
        eprintln!(
            "{}",
            style::dim(&format!(
                "Zjišťuji nejnovější verze ({} artefaktů)…",
                artifacts.len()
            ))
        );
    }
    let versions = fetcher.fetch_all(&artifacts);
    let report = deps::analyze(
        items,
        &versions,
        &AnalyzeOptions {
            no_major: a.no_major,
            ignore: config.deps.ignore.clone(),
        },
    );

    let Some(names) = &a.update else {
        if a.json {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            print_report(&report, a.all, a.no_major);
        }
        return Ok(0);
    };

    let selected = deps::select(&report, names);
    let plan = deps::plan_update(&project, &selected);
    if a.json {
        let apply = a.yes && !a.dry_run && !plan.is_empty();
        if apply {
            plan.write().context("zápis selhal")?;
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "applied": apply,
                "changes": plan.changes,
                "skipped": plan.skipped,
                "diffs": plan.diffs(),
                "compat": report.compat,
            }))?
        );
        return Ok(0);
    }
    if !names.is_empty() && selected.is_empty() {
        println!(
            "Nic k aktualizaci: {} je aktuální nebo v projektu není.",
            names.join(", ")
        );
        return Ok(0);
    }
    print_compat(&report);
    if plan.is_empty() && plan.skipped.is_empty() {
        println!("{}", style::green("Všechno je aktuální."));
        return Ok(0);
    }
    if !plan.is_empty() {
        println!(
            "{}",
            style::bold(&format!(
                "Vitals aktualizuje {}:",
                style::plural(plan.changes.len(), "položku", "položky", "položek")
            ))
        );
        for c in &plan.changes {
            println!(
                "  {} {}  {}",
                style::green("↑"),
                c.description,
                style::dim(&c.file)
            );
        }
        println!();
        for d in plan.diffs() {
            println!("{}", style::bold(&d.file));
            for l in &d.lines {
                let painted = match l.chars().next() {
                    Some('+') => style::green(l),
                    Some('-') => style::red(l),
                    _ => style::dim(l),
                };
                println!("  {painted}");
            }
            println!();
        }
    }
    if !plan.skipped.is_empty() {
        println!("{}", style::yellow("Ručně:"));
        for s in &plan.skipped {
            println!("  {}", s.reason);
        }
        println!();
    }
    if plan.is_empty() {
        return Ok(0);
    }
    if a.dry_run {
        println!("Nic jsem nezapsal (--dry-run).");
        return Ok(0);
    }
    if !a.yes {
        if !std::io::stdin().is_terminal() {
            println!("Nic jsem nezapsal. Bez terminálu potvrď zápis přepínačem --yes.");
            return Ok(1);
        }
        if !crate::ops::confirm("Zapsat změny?") {
            println!("Nic jsem nezapsal.");
            return Ok(0);
        }
    }
    let written = plan.write().context("zápis selhal")?;
    println!(
        "{} Upraveno {}. Ověř build: {}",
        style::green("✓"),
        style::plural(written.len(), "soubor", "soubory", "souborů"),
        style::bold("vitals build")
    );
    Ok(0)
}

fn bump_label(b: Option<Bump>) -> String {
    match b {
        Some(Bump::Major) => style::red("major"),
        Some(Bump::Minor) => style::yellow("minor"),
        Some(Bump::Patch) => style::green("patch"),
        None => String::new(),
    }
}

fn ecosystem_title(e: Ecosystem) -> &'static str {
    match e {
        Ecosystem::Gradle => "Gradle (knihovny, pluginy, wrapper)",
        Ecosystem::Spm => "Swift Package Manager",
        Ecosystem::CocoaPods => "CocoaPods",
    }
}

fn location(r: &Row) -> String {
    let f = r.item.file.to_string_lossy().replace('\\', "/");
    match r.item.line {
        Some(l) => format!("{f}:{l}"),
        None => f,
    }
}

fn print_report(report: &DepsReport, all: bool, no_major: bool) {
    let total = report.rows.len();
    let outdated = report.outdated().count();
    let failed: Vec<&Row> = report.rows.iter().filter(|r| r.error.is_some()).collect();
    println!(
        "{} {}, {}",
        style::bold("Závislosti:"),
        style::plural(total, "položka", "položky", "položek"),
        if outdated == 0 {
            style::green("všechny aktuální")
        } else {
            style::yellow(&format!("zastaralé: {outdated}"))
        }
    );
    let shown: Vec<&Row> = report
        .rows
        .iter()
        .filter(|r| all || r.target.is_some())
        .collect();
    let name_w = shown
        .iter()
        .map(|r| r.item.name.chars().count())
        .max()
        .unwrap_or(4)
        .clamp(4, 40);
    let cur_w = shown
        .iter()
        .map(|r| r.item.current.to_string().len())
        .max()
        .unwrap_or(3)
        .max(3);
    let new_w = shown
        .iter()
        .map(|r| {
            r.target
                .as_ref()
                .or(r.latest.as_ref())
                .map(|v| v.to_string().len())
                .unwrap_or(1)
        })
        .max()
        .unwrap_or(10)
        .max(10);
    let mut eco = None;
    for r in &shown {
        if eco != Some(r.item.ecosystem) {
            eco = Some(r.item.ecosystem);
            println!();
            println!("{}", style::bold(ecosystem_title(r.item.ecosystem)));
        }
        let newest = match (&r.target, &r.latest, &r.error) {
            (Some(t), _, _) => t.to_string(),
            (None, Some(_), _) => "aktuální".to_string(),
            (None, None, Some(_)) => "?".to_string(),
            _ => "aktuální".to_string(),
        };
        let mut extra: Vec<String> = Vec::new();
        if r.item.artifacts.len() > 1 {
            extra.push(style::plural(
                r.item.artifacts.len(),
                "artefakt",
                "artefakty",
                "artefaktů",
            ));
        }
        if let (Some(l), Some(t)) = (&r.latest, &r.target) {
            if l != t {
                extra.push(format!("nejnovější {l}"));
            }
        } else if no_major {
            if let Some(l) = &r.latest {
                if l.major() != r.item.current.major() {
                    extra.push(format!("major {l} vynechána (--no-major)"));
                }
            }
        }
        extra.extend(r.notes.iter().cloned());
        let name: String = r.item.name.chars().take(name_w).collect();
        println!(
            "  {:<name_w$}  {:<cur_w$}  {}  {:<5}  {}{}",
            name,
            r.item.current.to_string(),
            pad(&newest, new_w, r.target.is_some()),
            bump_label(r.bump),
            style::dim(&location(r)),
            if extra.is_empty() {
                String::new()
            } else {
                format!("  {}", style::dim(&format!("({})", extra.join(", "))))
            }
        );
    }
    if !failed.is_empty() {
        println!();
        println!("{}", style::yellow("Nepodařilo se zjistit:"));
        for r in failed.iter().take(10) {
            let err = r.error.as_deref().unwrap_or("");
            let mut parts = err.split("; ");
            let first = parts.next().unwrap_or("");
            let more = match parts.count() {
                0 => String::new(),
                n => format!(" (+{n})"),
            };
            println!(
                "  {}  {}",
                r.item.name,
                style::dim(&format!("{first}{more}"))
            );
        }
        if failed.len() > 10 {
            println!("  … a dalších {}", failed.len() - 10);
        }
    }
    println!();
    print_compat(report);
    if outdated > 0 {
        let updatable = report
            .outdated()
            .filter(|r| r.item.site != deps::Site::Lockfile)
            .count();
        if updatable > 0 {
            println!(
                "Aktualizace: {} (vše), {} (jen vybrané), {} (bez major verzí).",
                style::bold("vitals deps --update"),
                style::bold("vitals deps --update kotlin ktor"),
                style::bold("--no-major")
            );
        }
        if report
            .outdated()
            .any(|r| r.item.site == deps::Site::Lockfile)
        {
            println!(
                "{}",
                style::dim("iOS závislosti aktualizuj v Xcode (File → Packages → Update to Latest Package Versions) nebo přes `pod update`.")
            );
        }
    }
    if !all && outdated < total {
        println!(
            "{}",
            style::dim("Všechny položky včetně aktuálních ukáže `vitals deps --all`.")
        );
    }
}

fn pad(s: &str, w: usize, highlight: bool) -> String {
    let padded = format!("{s:<w$}");
    if highlight {
        style::bold(&padded)
    } else {
        style::dim(&padded)
    }
}

fn print_compat(report: &DepsReport) {
    if report.compat.is_empty() {
        return;
    }
    println!("{}", style::bold("Kompatibilita:"));
    for n in &report.compat {
        let mark = match n.level {
            NoteLevel::Warning => style::yellow("!"),
            NoteLevel::Info => style::cyan("i"),
        };
        println!("  {mark} {}", n.message);
    }
    println!();
}
