//! `vitals run`, `vitals test`, `vitals build` a `vitals gradle`: jednodušší `./gradlew`.

use std::collections::BTreeMap;
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{Context, Result};
use vitals_core::report::RunOptions;
use vitals_core::{all_rules, Config, Finding, Project, Report, Severity};
use vitals_runner::{
    android, run_gradle, run_logged, DiagnosticSeverity, Event, GradlePlan, RunOutcome, Stream,
};

use crate::style;

pub static INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// Ctrl+C dostane Gradle přímo od terminálu (stejná skupina procesů). Vitals jen počká,
/// až Gradle skončí, a vypíše souhrn.
pub fn install_ctrlc() {
    let _ = ctrlc::set_handler(|| INTERRUPTED.store(true, Ordering::SeqCst));
}

pub struct ExecOptions {
    pub verbose: bool,
    pub no_check: bool,
    /// Extra argumenty pro Gradle (za `--`).
    pub extra: Vec<String>,
}

pub fn load(path: &Path) -> Result<(Project, Config)> {
    let project = Project::load(path)?;
    let config = Config::load(&project.root).context("chyba v konfiguraci")?;
    Ok((project, config))
}

/// Rychlá kontrola před buildem: chyby ukáže celé, zbytek jedním řádkem.
pub fn quick_check(project: &Project, config: &Config) {
    let start = Instant::now();
    let report = Report::run(
        project,
        &all_rules(),
        config,
        &RunOptions {
            areas: Vec::new(),
            fast_only: true,
        },
    );
    let errors: Vec<&Finding> = report
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    for f in &errors {
        let loc = f
            .location
            .as_ref()
            .map(|l| format!("  {}", style::cyan(&l.to_string())))
            .unwrap_or_default();
        eprintln!(
            "{} {}  {}{loc}",
            style::severity_badge(f.severity),
            style::dim(&f.rule),
            f.message
        );
    }
    let others = report.findings.len() - errors.len();
    if !errors.is_empty() || others > 0 {
        let mut parts = Vec::new();
        if !errors.is_empty() {
            parts.push(style::plural(errors.len(), "chyba", "chyby", "chyb"));
        }
        if others > 0 {
            parts.push(format!("{others} dalších nálezů"));
        }
        eprintln!(
            "{} {} (`vitals check` ukáže detail, `--no-check` kontrolu vypne, {} ms)",
            style::dim("Kontrola projektu:"),
            parts.join(", "),
            start.elapsed().as_millis()
        );
        eprintln!();
    }
}

/// Spustí plán v Gradle a vypíše čitelný výsledek. Vrací exit code.
pub fn execute(
    project: &Project,
    config: &Config,
    plan: GradlePlan,
    opts: &ExecOptions,
) -> Result<i32> {
    if !opts.no_check {
        quick_check(project, config);
    }
    let mut args = plan.tasks.clone();
    args.extend(opts.extra.iter().cloned());
    let code = run_and_report(&project.root, &args, &plan.label, opts.verbose)?;
    if code != 0 {
        return Ok(code);
    }
    if let Some(app_id) = &plan.launch_android {
        eprintln!("{} {app_id}", style::dim("Spouštím aplikaci"));
        if let Err(e) = android::launch_app(&project.root, app_id) {
            eprintln!("{} {e}", style::red("chyba:"));
            return Ok(1);
        }
    }
    Ok(0)
}

/// Spustí Gradle s průběhem na jednom řádku a souhrnem na konci.
pub fn run_and_report(root: &Path, args: &[String], label: &str, verbose: bool) -> Result<i32> {
    run_job(root, Job::Gradle(args), label, verbose)
}

/// Co se spouští: Gradle wrapper, nebo jiný příkaz (xcodebuild).
pub enum Job<'a> {
    Gradle(&'a [String]),
    Process {
        cmd: Box<std::process::Command>,
        display: String,
    },
}

pub fn run_job(root: &Path, job: Job, label: &str, verbose: bool) -> Result<i32> {
    let is_gradle = matches!(job, Job::Gradle(_));
    let outcome = run_with_progress(root, job, label, verbose)?;
    print_outcome(root, &outcome, verbose, is_gradle, label);
    record_history(root, label, &outcome);
    if is_gradle
        && outcome.success
        && outcome.missing_gradle_result()
        && !INTERRUPTED.load(Ordering::SeqCst)
    {
        eprintln!("{}", not_gradle_warning());
        return Ok(1);
    }
    if INTERRUPTED.load(Ordering::SeqCst) {
        eprintln!("{}", style::yellow("Přerušeno (Ctrl+C)."));
        return Ok(130);
    }
    Ok(if outcome.success {
        0
    } else {
        outcome.exit_code.filter(|c| *c != 0).unwrap_or(1)
    })
}

pub fn not_gradle_warning() -> String {
    format!(
        "{} Gradle nevypsal výsledek buildu (řádek BUILD SUCCESSFUL), takže se nejspíš nic nespustilo. \
Je {} opravdu Gradle wrapper? Testovací projekty ve fixtures/ mají jen falešný gradlew.",
        style::yellow("Pozor:"),
        if cfg!(windows) { "gradlew.bat" } else { "gradlew" }
    )
}

/// Spustí Gradle nebo jiný příkaz s průběhem na jednom řádku. Nic nevypisuje o výsledku.
pub fn run_with_progress(root: &Path, job: Job, label: &str, verbose: bool) -> Result<RunOutcome> {
    match &job {
        Job::Gradle(args) => eprintln!("{} {}", style::bold("▶ gradlew"), args.join(" ")),
        Job::Process { display, .. } => eprintln!("{} {display}", style::bold("▶")),
    }
    let live = std::io::stderr().is_terminal() && !verbose;
    let start = Instant::now();
    let mut current = String::new();
    let mut status_shown = false;

    let on_line = |stream: Stream, line: &str, event: Option<&Event>| {
        if verbose {
            match stream {
                Stream::Stdout => println!("{line}"),
                Stream::Stderr => eprintln!("{line}"),
            }
            return;
        }
        if let Some(Event::Task { path, outcome }) = event {
            current = path.clone();
            if live {
                let secs = start.elapsed().as_secs();
                let text = format!("  {} {current}", style::dim(&format!("[{secs:>3}s]")));
                eprint!("\r\x1b[2K{text}");
                let _ = std::io::stderr().flush();
                status_shown = true;
            } else if outcome.as_deref() == Some("FAILED") {
                eprintln!("  {} {path}", style::red("✗"));
            }
        }
        // Logy, které Gradle tiskne jako `> Configure project`, se nezobrazují; celý výstup je v logu.
    };
    let outcome = match job {
        Job::Gradle(args) => run_gradle(root, args, label, on_line)?,
        Job::Process { cmd, display } => run_logged(root, *cmd, &display, label, on_line)?,
    };
    if status_shown {
        eprint!("\r\x1b[2K");
    }
    Ok(outcome)
}

/// Cesta relativně ke kořeni projektu, pokud v něm leží.
pub fn relative(root: &Path, file: &str) -> String {
    let norm = |s: &str| s.replace('\\', "/");
    let file_n = norm(file);
    let root_n = norm(&root.display().to_string());
    let root_n = root_n.trim_end_matches('/');
    match file_n.strip_prefix(root_n) {
        Some(rest) if rest.starts_with('/') => rest[1..].to_string(),
        _ => file_n,
    }
}

/// Konec běhu jiného nástroje než Gradle (xcodebuild). Tasky Gradlu tu nedávají smysl,
/// u testů se místo nich vypíše počet testů z logu.
fn print_process_outcome(o: &RunOutcome, secs: f64, label: &str) {
    let mut extra = String::new();
    let mut no_tests = false;
    if label.starts_with("test") {
        let log = std::fs::read_to_string(&o.log_path).unwrap_or_default();
        let t = vitals_runner::ios::parse_xcode_tests(&log);
        if t.total() == 0 {
            no_tests = o.success;
        } else {
            let mut parts = vec![format!("prošlo {}", t.passed)];
            if t.failed > 0 {
                parts.push(format!("selhalo {}", t.failed));
            }
            if t.skipped > 0 {
                parts.push(format!("přeskočeno {}", t.skipped));
            }
            extra = format!(
                " ({}: {})",
                style::plural(t.total(), "test", "testy", "testů"),
                parts.join(", ")
            );
            for f in &t.failures {
                eprintln!("{} {f}", style::red("✗"));
            }
        }
    }
    if no_tests {
        eprintln!(
            "{} za {secs:.1} s, ale neproběhl žádný test. Má schéma test target v akci Test \
             (Edit Scheme → Test)? Případně zvol jiné přes `--scheme`.",
            style::yellow("? xcodebuild skončil")
        );
    } else if o.success {
        eprintln!("{} za {secs:.1} s{extra}", style::green("✓ Hotovo"));
    } else {
        eprintln!("{} za {secs:.1} s{extra}", style::red("✗ Selhalo"));
    }
    eprintln!("{} {}", style::dim("Celý log:"), o.log_path.display());
}

fn print_outcome(root: &Path, o: &RunOutcome, verbose: bool, is_gradle: bool, label: &str) {
    let s = &o.summary;
    let secs = o.duration.as_secs_f64();

    if !verbose {
        // Diagnostiky seskupené podle souboru, chyby první.
        let mut by_file: BTreeMap<String, Vec<&vitals_runner::Diagnostic>> = BTreeMap::new();
        for d in &s.diagnostics {
            if d.severity == DiagnosticSeverity::Warning && o.success {
                continue;
            }
            by_file
                .entry(
                    d.file
                        .as_deref()
                        .map(|f| relative(root, f))
                        .unwrap_or_default(),
                )
                .or_default()
                .push(d);
        }
        let warnings = s
            .diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Warning)
            .count();
        for (file, diags) in &by_file {
            if file.is_empty() {
                eprintln!("{}", style::bold("(bez souboru)"));
            } else {
                eprintln!("{}", style::cyan(file));
            }
            let mut sorted = diags.clone();
            sorted.sort_by_key(|d| (std::cmp::Reverse(d.severity), d.line));
            for d in sorted {
                let pos = match (d.line, d.column) {
                    (Some(l), Some(c)) => format!("{l}:{c}"),
                    (Some(l), None) => l.to_string(),
                    _ => String::new(),
                };
                let badge = match d.severity {
                    DiagnosticSeverity::Error => style::red("error"),
                    DiagnosticSeverity::Warning => style::yellow("warn "),
                };
                eprintln!("  {badge} {:>8}  {}", style::dim(&pos), d.message);
            }
        }
        if !o.success
            && s.diagnostics
                .iter()
                .all(|d| d.severity != DiagnosticSeverity::Error)
            && !s.what_went_wrong.is_empty()
        {
            eprintln!("{}", style::bold("Co se pokazilo:"));
            for l in s.what_went_wrong.iter().take(25) {
                eprintln!("  {l}");
            }
        }
        if !by_file.is_empty() || !s.what_went_wrong.is_empty() && !o.success {
            eprintln!();
        }
        if warnings > 0 && o.success {
            eprintln!(
                "{}",
                style::dim(&format!(
                    "Varování kompilátoru: {warnings} (celý výpis v logu)"
                ))
            );
        }
    }

    for h in &o.hints {
        eprintln!(
            "{} {}  {}",
            style::severity_badge(h.severity),
            style::dim(&h.rule),
            style::bold(h.message.split(':').next().unwrap_or(""))
        );
        if let Some(why) = &h.why {
            eprintln!("        {} {why}", style::dim("Proč:"));
        }
        if let Some(fix) = &h.fix {
            eprintln!("        {} {fix}", style::green("Oprava:"));
        }
        if let Some(d) = &h.docs {
            eprintln!("        {}", style::dim(d));
        }
        eprintln!();
    }

    if !is_gradle {
        print_process_outcome(o, secs, label);
        return;
    }
    let ran = s.tasks_run + s.failed_tasks.len();
    let tasks = format!(
        "spuštěno {}, beze změny {}",
        style::plural(ran, "task", "tasky", "tasků"),
        s.tasks_up_to_date
    );
    if o.success && o.missing_gradle_result() {
        eprintln!(
            "{} za {secs:.1} s",
            style::yellow("? gradlew skončil bez výsledku buildu")
        );
    } else if o.success {
        eprintln!("{} za {secs:.1} s ({tasks})", style::green("✓ Hotovo"));
    } else {
        let failed = if s.failed_tasks.is_empty() {
            String::new()
        } else {
            format!(", selhalo: {}", s.failed_tasks.join(", "))
        };
        eprintln!(
            "{} za {secs:.1} s ({tasks}{failed})",
            style::red("✗ Build selhal")
        );
    }
    eprintln!("{} {}", style::dim("Celý log:"), o.log_path.display());
}

/// Doba každého buildu do `.vitals/history/builds.jsonl` (pro trend v `vitals status`).
pub fn record_history(root: &Path, label: &str, o: &RunOutcome) {
    let Ok(dir) = vitals_runner::gradle::vitals_dir(root, "history") else {
        return;
    };
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let entry = serde_json::json!({
        "timestamp": ts,
        "command": label,
        "success": o.success,
        "duration_ms": o.duration.as_millis() as u64,
        "tasks_run": o.summary.tasks_run,
        "tasks_up_to_date": o.summary.tasks_up_to_date,
    });
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("builds.jsonl"))
    {
        let _ = writeln!(f, "{entry}");
    }
}
