//! `vitals check`: kontrola zdraví projektu.

use std::path::Path;

use anyhow::{Context, Result};
use vitals_core::report::RunOptions;
use vitals_core::ui::SharedUiMode;
use vitals_core::{all_rules, Area, Config, Project, ProjectKind, Report, Severity};

use crate::style;

pub struct CheckArgs<'a> {
    pub path: &'a Path,
    pub json: bool,
    pub areas: Vec<Area>,
    pub fail_on: Severity,
    pub fast: bool,
    pub fix: Option<FixMode>,
}

#[derive(Clone, Copy)]
pub struct FixMode {
    pub dry_run: bool,
    pub yes: bool,
}

/// Vrátí exit code: 0 = v pořádku, 1 = nálezy aspoň `fail_on`.
pub fn run(args: CheckArgs) -> Result<i32> {
    let project = Project::load(args.path)?;
    let config = Config::load(&project.root).context("chyba v konfiguraci")?;
    let opts = RunOptions {
        areas: args.areas,
        fast_only: args.fast,
    };
    let report = Report::run(&project, &all_rules(), &config, &opts);
    if let Some(mode) = args.fix {
        return crate::fix::run(
            &project,
            &config,
            &opts,
            &report,
            mode,
            args.json,
            args.fail_on,
        );
    }
    if args.json {
        println!("{}", report.to_json());
    } else {
        print_report(&report);
    }
    Ok(if report.has_at_least(args.fail_on) {
        1
    } else {
        0
    })
}

pub fn shared_ui_label(mode: SharedUiMode) -> &'static str {
    match mode {
        SharedUiMode::None => "žádné (oblast ui se přeskočí)",
        SharedUiMode::Partial => "částečně sdílené (Compose Multiplatform)",
        SharedUiMode::Full => "plně sdílené (Compose Multiplatform)",
    }
}

fn print_report(r: &Report) {
    let p = &r.project;
    let mut versions = Vec::new();
    if let Some(v) = &p.kotlin {
        versions.push(format!("Kotlin {v}"));
    }
    if let Some(v) = &p.gradle {
        versions.push(format!("Gradle {v}"));
    }
    if let Some(v) = &p.agp {
        versions.push(format!("AGP {v}"));
    }
    if let Some(v) = &p.compose_multiplatform {
        versions.push(format!("Compose MP {v}"));
    }
    if let Some(v) = &p.ios_deployment_target {
        versions.push(format!("iOS {v}+"));
    }
    if let Some(v) = &p.swift {
        versions.push(format!("Swift {v}"));
    }
    if !p.ios_dependencies.is_empty() {
        let names: Vec<&str> = p.ios_dependencies.iter().map(|d| d.label()).collect();
        versions.push(names.join(" + "));
    }
    let name = p.name.clone().unwrap_or_else(|| p.root.clone());
    println!(
        "{} {}",
        style::bold(&name),
        style::dim(&if versions.is_empty() {
            String::new()
        } else {
            format!("({})", versions.join(", "))
        })
    );
    println!("Typ projektu: {}", p.kind.label());
    // Sdílené UI dává smysl jen u KMP. U čistého Androidu je Compose prostě Jetpack Compose.
    if p.kind == ProjectKind::Multiplatform {
        println!("Sdílené UI: {}", shared_ui_label(p.shared_ui.mode));
    }
    println!();

    for f in &r.findings {
        print!(
            "{} {}  {}",
            style::severity_badge(f.severity),
            style::dim(&f.rule),
            style::bold(&f.message)
        );
        println!();
        if let Some(loc) = &f.location {
            println!("        {}", style::cyan(&loc.to_string()));
        }
        if let Some(why) = &f.why {
            println!("        {} {why}", style::dim("Proč:"));
        }
        if let Some(fix) = &f.fix {
            let mut lines = fix.lines();
            if let Some(first) = lines.next() {
                println!("        {} {first}", style::green("Oprava:"));
            }
            for l in lines {
                println!("                {l}");
            }
        }
        if let Some(docs) = &f.docs {
            println!("        {}", style::dim(docs));
        }
        println!();
    }

    println!(
        "{} {}/100",
        style::bold("Skóre zdraví:"),
        style::score(r.score).trim_start()
    );
    for a in &r.areas {
        let mut parts = Vec::new();
        if a.errors > 0 {
            parts.push(style::plural(a.errors, "chyba", "chyby", "chyb"));
        }
        if a.warnings > 0 {
            parts.push(style::plural(
                a.warnings,
                "varování",
                "varování",
                "varování",
            ));
        }
        if a.infos > 0 {
            parts.push(style::plural(a.infos, "tip", "tipy", "tipů"));
        }
        let detail = if parts.is_empty() {
            style::green("v pořádku")
        } else {
            parts.join(", ")
        };
        println!(
            "  {:<9} {} {}  {}",
            a.area.as_str(),
            style::score(a.score),
            style::bar(a.score),
            detail
        );
    }
    if r.findings.is_empty() {
        println!();
        println!("{}", style::green("Žádné problémy nenalezeny."));
    }
    let fixable = r
        .findings
        .iter()
        .filter(|f| vitals_core::fix::is_fixable(&f.rule))
        .count();
    if fixable > 0 {
        println!();
        println!(
            "{} lze opravit automaticky: {}",
            style::plural(fixable, "nález", "nálezy", "nálezů"),
            style::bold("vitals check --fix")
        );
    }
}

/// `vitals rules`: seznam všech pravidel.
pub fn list_rules(json: bool) {
    let rules = all_rules();
    if json {
        let v: Vec<_> = rules
            .iter()
            .map(|r| {
                let m = r.meta();
                serde_json::json!({
                    "id": m.id,
                    "area": m.area,
                    "severity": m.severity,
                    "title": m.title,
                    "why": m.why,
                    "docs": m.docs,
                    "fast": m.fast,
                    "scope": m.scope,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&v).unwrap());
        return;
    }
    for r in &rules {
        let m = r.meta();
        println!(
            "{}  {:<9} {}  {}{}",
            style::bold(m.id),
            m.area.as_str(),
            style::severity_badge(m.severity),
            m.title,
            m.scope
                .label()
                .map(|l| style::dim(&format!(" ({l})")))
                .unwrap_or_default()
        );
    }
}
