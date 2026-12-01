//! `vitals check --fix`: automatické opravy nálezů.

use std::io::IsTerminal;

use anyhow::{Context, Result};
use vitals_core::fix::{is_fixable, FixPlan};
use vitals_core::report::RunOptions;
use vitals_core::{all_rules, Config, Project, Report, Severity};

use crate::check::FixMode;
use crate::style;

pub fn run(
    project: &Project,
    config: &Config,
    opts: &RunOptions,
    report: &Report,
    mode: FixMode,
    json: bool,
    fail_on: Severity,
) -> Result<i32> {
    let plan = FixPlan::build(project, &report.findings);
    let manual = report
        .findings
        .iter()
        .filter(|f| !is_fixable(&f.rule))
        .count();

    // JSON (pro CI a skripty): bez dotazů, zapisuje se jen s --yes.
    if json {
        let apply = mode.yes && !mode.dry_run && !plan.is_empty();
        if apply {
            plan.write().context("zápis oprav selhal")?;
        }
        let after = apply.then(|| rerun(project, config, opts)).transpose()?;
        let out = serde_json::json!({
            "applied": apply,
            "changes": plan.changes,
            "skipped": plan.skipped,
            "diffs": plan.diffs(),
            "score_before": report.score,
            "score_after": after.as_ref().map(|r| r.score),
            "remaining": after.as_ref().map(|r| &r.findings),
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        let final_report = after.as_ref().unwrap_or(report);
        return Ok(i32::from(final_report.has_at_least(fail_on)));
    }

    if plan.is_empty() {
        println!("{}", style::bold("Nic k automatické opravě."));
        print_skipped(&plan);
        if manual > 0 {
            println!(
                "Ruční opravu potřebuje: {}, podrobnosti ukáže `vitals check`.",
                style::plural(manual, "nález", "nálezy", "nálezů")
            );
        }
        return Ok(i32::from(report.has_at_least(fail_on)));
    }

    println!(
        "{}",
        style::bold(&format!(
            "Vitals opraví {}:",
            style::plural(plan.changes.len(), "věc", "věci", "věcí")
        ))
    );
    for c in &plan.changes {
        println!(
            "  {} {}  {}  {}",
            style::green("✓"),
            style::dim(&c.rule),
            style::cyan(&c.file),
            c.description
        );
    }
    println!();
    for d in plan.diffs() {
        let head = if d.created {
            format!("{} (nový soubor)", d.file)
        } else {
            d.file.clone()
        };
        println!("{}", style::bold(&head));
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
    print_skipped(&plan);

    if mode.dry_run {
        println!("Nic jsem nezapsal (--dry-run).");
        return Ok(0);
    }
    if !mode.yes {
        if !std::io::stdin().is_terminal() {
            println!("Nic jsem nezapsal. Bez terminálu potvrď zápis přepínačem --yes.");
            return Ok(1);
        }
        if !crate::ops::confirm("Zapsat změny?") {
            println!("Nic jsem nezapsal.");
            return Ok(0);
        }
    }
    let written = plan.write().context("zápis oprav selhal")?;
    let after = rerun(project, config, opts)?;
    println!(
        "{} Upraveno {}. Skóre zdraví: {} → {}",
        style::green("✓"),
        style::plural(written.len(), "soubor", "soubory", "souborů"),
        report.score,
        style::bold(&after.score.to_string())
    );
    let left = after.findings.len();
    if left > 0 {
        println!(
            "Ruční opravu potřebuje: {}, podrobnosti ukáže `vitals check`.",
            style::plural(left, "nález", "nálezy", "nálezů")
        );
    }
    println!(
        "{}",
        style::dim("Změny jsou jen v souborech, zkontroluj je v gitu (git diff) a sestav projekt.")
    );
    Ok(i32::from(after.has_at_least(fail_on)))
}

fn rerun(project: &Project, config: &Config, opts: &RunOptions) -> Result<Report> {
    let fresh = Project::load(&project.root)?;
    Ok(Report::run(&fresh, &all_rules(), config, opts))
}

fn print_skipped(plan: &FixPlan) {
    if plan.skipped.is_empty() {
        return;
    }
    println!("{}", style::yellow("Neopraveno automaticky:"));
    for s in &plan.skipped {
        println!("  {}  {}", style::dim(&s.rule), s.reason);
    }
    println!();
}
