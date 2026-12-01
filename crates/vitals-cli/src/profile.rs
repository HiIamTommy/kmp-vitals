//! `vitals build --profile`.

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use vitals_core::{Config, Project};
use vitals_runner::profile::{self, Profile};
use vitals_runner::GradlePlan;

use crate::build::{self, ExecOptions};
use crate::style;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn secs(ms: u64) -> String {
    if ms >= 60_000 {
        format!("{} min {} s", ms / 60_000, (ms % 60_000) / 1000)
    } else {
        format!("{:.1} s", ms as f64 / 1000.0)
    }
}

pub fn run(
    project: &Project,
    config: &Config,
    plan: GradlePlan,
    opts: &ExecOptions,
    top: usize,
) -> Result<i32> {
    if !opts.no_check {
        build::quick_check(project, config);
    }
    let dir = vitals_runner::gradle::vitals_dir(&project.root, "profile")?;
    let script = dir.join("vitals-profile.init.gradle");
    std::fs::write(&script, profile::INIT_SCRIPT).context("nejde zapsat init skript")?;
    // Stálá cesta: s configuration cache si ji Gradle pamatuje z prvního běhu.
    let out = dir.join("tasks.tsv");
    let _ = std::fs::remove_file(&out);
    std::env::set_var("VITALS_PROFILE_OUT", &out);

    let mut args = plan.tasks.clone();
    args.push("-I".into());
    args.push(script.display().to_string());
    args.extend(opts.extra.iter().cloned());
    let launched = now_ms();
    let code = build::run_and_report(&project.root, &args, &plan.label, opts.verbose)?;
    let total = now_ms().saturating_sub(launched);

    let tasks = profile::parse_timings(&std::fs::read_to_string(&out).unwrap_or_default());
    if tasks.is_empty() {
        eprintln!(
            "{} Gradle nezapsal časy tasků (init skript {}). Je Gradle aspoň 6.1?",
            style::yellow("Pozor:"),
            script.display()
        );
        return Ok(if code == 0 { 1 } else { code });
    }
    let p = Profile::new(tasks, launched, total, &plan.label);
    print(project, &p, top);
    if let Some(prev) = profile::save(&project.root, &p) {
        let diff = p.total_ms as i64 - prev.total_ms as i64;
        let word = if diff <= 0 {
            "rychlejší"
        } else {
            "pomalejší"
        };
        eprintln!(
            "{}",
            style::dim(&format!(
                "Minulý profil `{}`: {} (teď o {} {word}).",
                prev.label,
                secs(prev.total_ms),
                secs(diff.unsigned_abs())
            ))
        );
    }
    Ok(code)
}

fn print(project: &Project, p: &Profile, top: usize) {
    eprintln!();
    let executed = p.tasks.iter().filter(|t| t.executed()).count();
    eprintln!(
        "{} {} celkem, z toho start a konfigurace {}",
        style::bold("Profil buildu:"),
        style::bold(&secs(p.total_ms)),
        secs(p.configuration_ms)
    );
    eprintln!(
        "  {}",
        style::dim(&format!(
            "tasky: provedeno {executed}, beze změny {}, z cache {}, přeskočeno {}",
            p.count("UP-TO-DATE"),
            p.count("FROM-CACHE"),
            p.count("SKIPPED")
        ))
    );
    let work = p.work_ms().max(1);
    let slow = p.slowest(top);
    if executed * 10 < p.tasks.len() {
        eprintln!(
            "  {}",
            style::dim("Skoro nic se nestavělo (beze změny nebo z cache). Celý build změříš přes `vitals build --profile -- --rerun-tasks`.")
        );
    }
    if !slow.is_empty() {
        eprintln!();
        eprintln!("{}", style::bold("Nejpomalejší tasky"));
        for t in slow {
            eprintln!(
                "  {:>9}  {}{}",
                secs(t.duration_ms()),
                t.path,
                if t.outcome == "FAILED" {
                    style::red(" (selhal)")
                } else {
                    String::new()
                }
            );
        }
    }
    let cats = p.by_category();
    if cats.len() > 1 {
        eprintln!();
        eprintln!(
            "{} {}",
            style::bold("Podle druhu práce"),
            style::dim("(součet tasků; při paralelním buildu běží současně)")
        );
        for (name, ms, n) in cats.iter().take(8) {
            let pct = (*ms * 100 / work) as usize;
            let bar = "█".repeat(pct.div_ceil(5).min(20));
            eprintln!(
                "  {:>9}  {:>3} %  {:<20} {name} {}",
                secs(*ms),
                pct,
                style::cyan(&bar),
                style::dim(&format!("({n})"))
            );
        }
    }
    let tips = p.tips(project);
    if !tips.is_empty() {
        eprintln!();
        eprintln!("{}", style::bold("Jak build zrychlit"));
        for t in tips {
            eprintln!("  {} {}", style::yellow("•"), t.message);
            eprintln!("    {}", style::dim(&t.fix));
        }
    }
    eprintln!();
}
