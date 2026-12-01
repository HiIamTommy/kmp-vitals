//! `vitals lint [android|ios]`: spustí lintery projektu a ukáže jejich nálezy na jednom místě.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Instant;

use anyhow::Result;
use serde::Serialize;
use vitals_core::Project;
use vitals_runner::lint::{
    collect_reports, find_swiftlint, is_not_our_code, plan_lint, swiftlint_default_config,
    swiftlint_issue, vendor_dirs, LintIssue, LintScope, LintTool, ReportFile,
};
use vitals_runner::{DiagnosticSeverity, RunOutcome};

use crate::build::{self, Job, INTERRUPTED};
use crate::style;

pub struct LintArgs<'a> {
    pub path: &'a Path,
    pub scope: LintScope,
    pub fix: bool,
    pub json: bool,
    pub verbose: bool,
    pub extra: Vec<String>,
}

/// Bez `--verbose` se vypíše nejvýš tolik varování (chyby vždy všechny).
const WARNING_LIMIT: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ToolStatus {
    /// Doběhl, nálezy jsou v seznamu.
    Ok,
    /// Task/příkaz selhal z jiného důvodu než nálezy (nebo nálezy neumí reportovat, Spotless).
    Failed,
}

#[derive(Debug, Serialize)]
struct ToolResult {
    tool: LintTool,
    status: ToolStatus,
    errors: usize,
    warnings: usize,
}

#[derive(Debug, Serialize)]
struct Skipped {
    tool: LintTool,
    reason: String,
}

#[derive(Debug, Serialize)]
struct JsonReport<'a> {
    success: bool,
    tools: &'a [ToolResult],
    skipped: Vec<Skipped>,
    issues: &'a [LintIssue],
    reports: &'a [ReportFile],
}

/// Ke kterému linteru Gradle task patří (`:app:lintDebug`, `:shared:detektMetadataMain`).
fn tool_of_task(task: &str) -> Option<LintTool> {
    let name = task.rsplit(':').next().unwrap_or(task);
    if name.starts_with("lint") {
        Some(LintTool::AndroidLint)
    } else if name.starts_with("detekt") {
        Some(LintTool::Detekt)
    } else if name.starts_with("ktlint") {
        Some(LintTool::Ktlint)
    } else if name.starts_with("spotless") {
        Some(LintTool::Spotless)
    } else {
        None
    }
}

fn count(issues: &[LintIssue], tool: LintTool, sev: DiagnosticSeverity) -> usize {
    issues
        .iter()
        .filter(|i| i.tool == tool && i.severity == sev)
        .count()
}

pub fn run(args: LintArgs) -> Result<i32> {
    let project = Project::load(args.path)?;
    let plan = plan_lint(&project, args.scope, args.fix, find_swiftlint());
    let start = Instant::now();
    let out = !args.json;

    if out {
        let mut names: Vec<&str> = plan.gradle_tools.iter().map(|t| t.tool.label()).collect();
        if plan.swiftlint.is_some() {
            names.push(LintTool::SwiftLint.label());
        }
        if !names.is_empty() {
            eprintln!(
                "{} {}{}",
                style::dim(if args.fix { "Opravuji:" } else { "Lintery:" }),
                names.join(", "),
                if args.fix {
                    style::dim(" (detekt opraví jen pravidla, která to umí)")
                } else {
                    String::new()
                }
            );
        }
        for (tool, reason) in &plan.skipped {
            let label = if *tool == LintTool::Detekt {
                "Kotlin"
            } else {
                tool.label()
            };
            eprintln!("{} {label}: {reason}", style::yellow("–"));
        }
        eprintln!();
    }
    if plan.is_empty() {
        if out {
            eprintln!("Pro tuhle platformu tu není co spustit.");
        } else {
            print_json(&[], &[], &[], &plan.skipped, true)?;
        }
        return Ok(0);
    }

    build::install_ctrlc();
    let mut issues: Vec<LintIssue> = Vec::new();
    let mut results: Vec<ToolResult> = Vec::new();
    let mut reports: Vec<ReportFile> = Vec::new();
    let mut gradle_outcome: Option<RunOutcome> = None;
    let mut not_gradle = false;

    if !plan.gradle_tasks.is_empty() {
        let mut gradle_args = plan.gradle_tasks.clone();
        // Ať doběhnou všechny lintery, i když jeden najde chybu.
        gradle_args.push("--continue".into());
        gradle_args.extend(args.extra.iter().cloned());
        let label = if args.fix { "lint-fix" } else { "lint" };
        let o = build::run_with_progress(
            &project.root,
            Job::Gradle(&gradle_args),
            label,
            args.verbose,
        )?;
        build::record_history(&project.root, label, &o);
        not_gradle = o.success && o.missing_gradle_result();

        let (found, html) = collect_reports(&project.root, &plan.gradle_tools, args.fix);
        reports.extend(html);
        for run in &plan.gradle_tools {
            let failed = o
                .summary
                .failed_tasks
                .iter()
                .any(|t| tool_of_task(t) == Some(run.tool));
            let errors = count(&found, run.tool, DiagnosticSeverity::Error);
            let warnings = count(&found, run.tool, DiagnosticSeverity::Warning);
            results.push(ToolResult {
                tool: run.tool,
                // Task, který selhal kvůli nalezeným chybám, je v pořádku: chyby ukážeme.
                status: if failed && errors == 0 {
                    ToolStatus::Failed
                } else {
                    ToolStatus::Ok
                },
                errors,
                warnings,
            });
        }
        issues.extend(found);
        gradle_outcome = Some(o);
    }

    if let Some(sl) = plan.swiftlint.as_ref() {
        if !INTERRUPTED.load(Ordering::SeqCst) {
            let mut errors = 0;
            let mut warnings = 0;
            let mut failed = false;
            for (i, dir) in sl.dirs.iter().enumerate() {
                // Bez vlastního .swiftlint.yml by SwiftLint lintoval i Pods a další
                // cizí kód. Dostane konfiguraci, která tyhle složky vynechá.
                let mut config_args: Vec<String> = Vec::new();
                if !dir.join(".swiftlint.yml").is_file() {
                    let cfg = project
                        .root
                        .join(".vitals")
                        .join(format!("swiftlint-{i}.yml"));
                    let yml = swiftlint_default_config(&vendor_dirs(dir));
                    if std::fs::create_dir_all(project.root.join(".vitals")).is_ok()
                        && std::fs::write(&cfg, yml).is_ok()
                    {
                        config_args = vec!["--config".into(), cfg.display().to_string()];
                    }
                }
                if args.fix {
                    let _ = std::process::Command::new(&sl.binary)
                        .args(["lint", "--fix", "--quiet"])
                        .args(&config_args)
                        .current_dir(dir)
                        .output();
                }
                let mut sl_args: Vec<String> = ["lint", "--reporter", "xcode", "--quiet"]
                    .map(String::from)
                    .to_vec();
                sl_args.extend(config_args);
                let mut cmd = std::process::Command::new(&sl.binary);
                cmd.args(&sl_args).current_dir(dir);
                let o = build::run_with_progress(
                    &project.root,
                    Job::Process {
                        cmd: Box::new(cmd),
                        display: format!("swiftlint {}", sl_args.join(" ")),
                    },
                    "lint-ios",
                    args.verbose,
                )?;
                // Nálezy v cizím a vygenerovaném kódu se zahazují (i u vlastní konfigurace,
                // která je nevynechává).
                let found: Vec<LintIssue> = o
                    .summary
                    .diagnostics
                    .iter()
                    .filter(|d| !d.file.as_deref().is_some_and(is_not_our_code))
                    .map(swiftlint_issue)
                    .collect();
                errors += count(&found, LintTool::SwiftLint, DiagnosticSeverity::Error);
                warnings += count(&found, LintTool::SwiftLint, DiagnosticSeverity::Warning);
                // SwiftLint vrací 2, když našel chyby (serious violations).
                let code = o.exit_code.unwrap_or(-1);
                if !(code == 0 || code == 2 && !found.is_empty()) {
                    failed = true;
                    if out {
                        eprintln!(
                            "{} SwiftLint skončil s kódem {code}, detail v logu {}",
                            style::red("✗"),
                            o.log_path.display()
                        );
                    }
                }
                issues.extend(found);
            }
            results.push(ToolResult {
                tool: LintTool::SwiftLint,
                status: if failed {
                    ToolStatus::Failed
                } else {
                    ToolStatus::Ok
                },
                errors,
                warnings,
            });
        }
    }

    issues.sort_by(|a, b| {
        (&a.file, std::cmp::Reverse(a.severity), a.line, a.column).cmp(&(
            &b.file,
            std::cmp::Reverse(b.severity),
            b.line,
            b.column,
        ))
    });
    let errors = issues
        .iter()
        .filter(|i| i.severity == DiagnosticSeverity::Error)
        .count();
    let warnings = issues.len() - errors;
    let any_failed = results.iter().any(|r| r.status == ToolStatus::Failed);
    let interrupted = INTERRUPTED.load(Ordering::SeqCst);
    let success = errors == 0 && !any_failed && !not_gradle && !interrupted;

    if args.json {
        print_json(&results, &issues, &reports, &plan.skipped, success)?;
    } else {
        print_issues(&project.root, &issues, args.verbose);
        if let Some(o) = &gradle_outcome {
            print_gradle_problems(o, &results);
        }
        print_summary(&results, &reports, &project.root);
        if let Some(o) = &gradle_outcome {
            eprintln!("{} {}", style::dim("Log Gradle:"), o.log_path.display());
        }
        if not_gradle {
            eprintln!("{}", build::not_gradle_warning());
        }
        let secs = start.elapsed().as_secs_f64();
        let counts = format!(
            "{}, {} varování",
            style::plural(errors, "chyba", "chyby", "chyb"),
            warnings
        );
        if interrupted {
            eprintln!("{}", style::yellow("Přerušeno (Ctrl+C)."));
        } else if success {
            eprintln!(
                "{} za {secs:.1} s ({counts})",
                style::green("✓ Lint bez chyb")
            );
        } else if errors > 0 {
            eprintln!(
                "{} za {secs:.1} s ({counts})",
                style::red("✗ Lint našel chyby")
            );
        } else {
            eprintln!(
                "{} za {secs:.1} s ({counts})",
                style::red("✗ Lint nedoběhl")
            );
        }
    }
    Ok(if interrupted {
        130
    } else if success {
        0
    } else {
        1
    })
}

fn print_issues(root: &Path, issues: &[LintIssue], verbose: bool) {
    if issues.is_empty() {
        return;
    }
    let mut by_file: BTreeMap<String, Vec<&LintIssue>> = BTreeMap::new();
    for i in issues {
        by_file
            .entry(
                i.file
                    .as_deref()
                    .map(|f| build::relative(root, f))
                    .unwrap_or_default(),
            )
            .or_default()
            .push(i);
    }
    let mut warnings_left = if verbose { usize::MAX } else { WARNING_LIMIT };
    let mut hidden = 0;
    for (file, list) in &by_file {
        let shown: Vec<&&LintIssue> = list
            .iter()
            .filter(|i| {
                if i.severity == DiagnosticSeverity::Error {
                    return true;
                }
                if warnings_left == 0 {
                    hidden += 1;
                    return false;
                }
                warnings_left -= 1;
                true
            })
            .collect();
        if shown.is_empty() {
            continue;
        }
        if file.is_empty() {
            eprintln!("{}", style::bold("(bez souboru)"));
        } else {
            eprintln!("{}", style::cyan(file));
        }
        for i in shown {
            let pos = match (i.line, i.column) {
                (Some(l), Some(c)) => format!("{l}:{c}"),
                (Some(l), None) => l.to_string(),
                _ => String::new(),
            };
            let badge = match i.severity {
                DiagnosticSeverity::Error => style::red("error"),
                DiagnosticSeverity::Warning => style::yellow("warn "),
            };
            let source = match &i.rule {
                Some(r) => format!("[{} {r}]", i.tool.label()),
                None => format!("[{}]", i.tool.label()),
            };
            eprintln!(
                "  {badge} {:>8}  {}  {}",
                style::dim(&pos),
                i.message,
                style::dim(&source)
            );
        }
    }
    if hidden > 0 {
        eprintln!(
            "{}",
            style::dim(&format!(
                "… a dalších {hidden} varování (`--verbose` ukáže všechna, nebo viz reporty níž)"
            ))
        );
    }
    eprintln!();
}

/// Selhání Gradle, které nálezy nevysvětlují (Spotless, chyba konfigurace, kompilace pro detekt).
fn print_gradle_problems(o: &RunOutcome, results: &[ToolResult]) {
    if o.success {
        return;
    }
    let explained = !o.summary.failed_tasks.is_empty()
        && o.summary.failed_tasks.iter().all(|t| {
            tool_of_task(t).is_some_and(|tool| {
                results
                    .iter()
                    .any(|r| r.tool == tool && r.status == ToolStatus::Ok)
            })
        });
    if explained {
        return;
    }
    let compile_errors: Vec<_> = o
        .summary
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .collect();
    for d in compile_errors.iter().take(20) {
        let loc = match (&d.file, d.line) {
            (Some(f), Some(l)) => format!("{f}:{l}  "),
            _ => String::new(),
        };
        eprintln!(
            "  {} {}{}",
            style::red("error"),
            style::dim(&loc),
            d.message
        );
    }
    if !o.summary.what_went_wrong.is_empty() {
        eprintln!("{}", style::bold("Co se pokazilo:"));
        for l in o.summary.what_went_wrong.iter().take(25) {
            eprintln!("  {l}");
        }
    }
    if o.summary
        .failed_tasks
        .iter()
        .any(|t| tool_of_task(t) == Some(LintTool::Spotless))
    {
        eprintln!(
            "  {} `vitals lint --fix` formát opraví (spotlessApply).",
            style::green("Oprava:")
        );
    }
    for h in &o.hints {
        eprintln!(
            "{} {}  {}",
            style::severity_badge(h.severity),
            style::dim(&h.rule),
            style::bold(h.message.split(':').next().unwrap_or(""))
        );
        if let Some(fix) = &h.fix {
            eprintln!("        {} {fix}", style::green("Oprava:"));
        }
    }
    eprintln!();
}

fn print_summary(results: &[ToolResult], reports: &[ReportFile], root: &Path) {
    for r in results {
        let state = match r.status {
            ToolStatus::Failed => style::red("✗ selhal"),
            ToolStatus::Ok if r.errors == 0 && r.warnings == 0 => style::green("✓ bez nálezů"),
            ToolStatus::Ok => {
                let text = if r.errors == 0 {
                    format!("{} varování", r.warnings)
                } else {
                    format!(
                        "{}, {} varování",
                        style::plural(r.errors, "chyba", "chyby", "chyb"),
                        r.warnings
                    )
                };
                if r.errors > 0 {
                    style::red(&text)
                } else {
                    style::yellow(&text)
                }
            }
        };
        eprintln!("  {:<13} {state}", r.tool.label());
    }
    for rep in reports {
        eprintln!(
            "  {} {}",
            style::dim(&format!("{} report:", rep.tool.label())),
            build::relative(root, &rep.path.display().to_string())
        );
    }
}

fn print_json(
    results: &[ToolResult],
    issues: &[LintIssue],
    reports: &[ReportFile],
    skipped: &[(LintTool, String)],
    success: bool,
) -> Result<()> {
    let report = JsonReport {
        success,
        tools: results,
        skipped: skipped
            .iter()
            .map(|(tool, reason)| Skipped {
                tool: *tool,
                reason: reason.clone(),
            })
            .collect(),
        issues,
        reports,
    };
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_to_tool() {
        assert_eq!(tool_of_task(":app:lint"), Some(LintTool::AndroidLint));
        assert_eq!(tool_of_task(":app:lintDebug"), Some(LintTool::AndroidLint));
        assert_eq!(
            tool_of_task(":shared:detektMetadataMain"),
            Some(LintTool::Detekt)
        );
        assert_eq!(
            tool_of_task(":shared:ktlintCommonMainSourceSetCheck"),
            Some(LintTool::Ktlint)
        );
        assert_eq!(
            tool_of_task(":spotlessKotlinCheck"),
            Some(LintTool::Spotless)
        );
        assert_eq!(tool_of_task(":shared:compileKotlinJvm"), None);
    }
}
