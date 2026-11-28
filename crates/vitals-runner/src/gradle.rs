//! Spuštění `./gradlew` jako podprocesu s průběžným čtením výstupu a uloženým logem.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use vitals_core::Finding;

use crate::known::match_known_failures;
use crate::output::{BuildSummary, Event, OutputParser};

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error(
        "v {0} chybí gradlew (na Windows gradlew.bat). Vytvoř wrapper příkazem `gradle wrapper`."
    )]
    NoWrapper(PathBuf),
    #[error("gradlew v {0} není funkční Gradle wrapper: chybí gradle/wrapper/gradle-wrapper.jar. Spusť `gradle wrapper` a jar commitni.")]
    NoWrapperJar(PathBuf),
    #[error("nejde spustit {cmd}: {source}")]
    Spawn { cmd: String, source: std::io::Error },
    #[error("nejde zapsat log {path}: {source}")]
    Log {
        path: PathBuf,
        source: std::io::Error,
    },
}

/// Výsledek jednoho běhu Gradle.
#[derive(Debug, Clone)]
pub struct RunOutcome {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub duration: Duration,
    pub log_path: PathBuf,
    pub summary: BuildSummary,
    /// Rady k známým chybám nalezeným ve výstupu.
    pub hints: Vec<Finding>,
}

impl RunOutcome {
    /// Proces skončil bez chyby, ale Gradle nevypsal `BUILD SUCCESSFUL`/`BUILD FAILED`.
    /// Typicky to znamená, že `gradlew` není skutečný Gradle wrapper.
    pub fn missing_gradle_result(&self) -> bool {
        self.summary.success.is_none()
    }
}

/// Odkud řádek přišel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

/// Cesta ke Gradle wrapperu pro aktuální OS.
pub fn wrapper_path(root: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "gradlew.bat"
    } else {
        "gradlew"
    };
    let p = root.join(name);
    p.is_file().then_some(p)
}

/// Sestaví příkaz pro wrapper. Na Unixu jde přes `sh`, takže nevadí chybějící `chmod +x`.
pub fn gradle_command(root: &Path, args: &[String]) -> Result<Command, RunError> {
    let wrapper = wrapper_path(root).ok_or_else(|| RunError::NoWrapper(root.to_path_buf()))?;
    if !root.join(vitals_core::project::WRAPPER_JAR).is_file() {
        return Err(RunError::NoWrapperJar(root.to_path_buf()));
    }
    let mut cmd = if cfg!(windows) {
        Command::new(&wrapper)
    } else {
        let mut c = Command::new("sh");
        c.arg(&wrapper);
        c
    };
    cmd.args(args).current_dir(root);
    Ok(cmd)
}

/// Složka `.vitals/` v projektu. Při prvním použití dostane vlastní `.gitignore`.
pub fn vitals_dir(root: &Path, sub: &str) -> std::io::Result<PathBuf> {
    let base = root.join(".vitals");
    let dir = base.join(sub);
    fs::create_dir_all(&dir)?;
    let gi = base.join(".gitignore");
    if !gi.exists() {
        fs::write(
            gi,
            "# Vytvořeno nástrojem Vitals, obsah složky se necommituje.\n*\n",
        )?;
    }
    Ok(dir)
}

/// Spustí Gradle s argumenty, výstup průběžně parsuje a ukládá do `.vitals/logs/`.
/// `on_line` dostane každý řádek a případnou událost (task, diagnostika), aby šlo ukazovat průběh.
pub fn run_gradle(
    root: &Path,
    args: &[String],
    label: &str,
    on_line: impl FnMut(Stream, &str, Option<&Event>),
) -> Result<RunOutcome, RunError> {
    let mut cmd = gradle_command(root, args)?;
    // Barevný/rich výstup by rozbil parsování; plain je stabilní.
    if !args.iter().any(|a| a.starts_with("--console")) {
        cmd.arg("--console=plain");
    }
    run_logged(
        root,
        cmd,
        &format!("gradlew {}", args.join(" ")),
        label,
        on_line,
    )
}

/// Spustí libovolný příkaz (Gradle, xcodebuild) s průběžným parsováním výstupu
/// a logem v `.vitals/logs/`. `display` je text příkazu do logu a chybových hlášek.
pub fn run_logged(
    root: &Path,
    mut cmd: Command,
    display: &str,
    label: &str,
    mut on_line: impl FnMut(Stream, &str, Option<&Event>),
) -> Result<RunOutcome, RunError> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let log_dir = vitals_dir(root, "logs").map_err(|source| RunError::Log {
        path: root.join(".vitals/logs"),
        source,
    })?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let safe_label: String = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let log_path = log_dir.join(format!("{ts}-{safe_label}.log"));
    let mut log = File::create(&log_path).map_err(|source| RunError::Log {
        path: log_path.clone(),
        source,
    })?;
    let _ = writeln!(log, "$ {display}");
    let program = display
        .split_whitespace()
        .next()
        .unwrap_or("příkaz")
        .to_string();

    let start = Instant::now();
    let mut child = cmd.spawn().map_err(|source| RunError::Spawn {
        cmd: program.clone(),
        source,
    })?;

    let (tx, rx) = mpsc::channel::<(Stream, String)>();
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        readers.push(thread::spawn(move || read_lines(out, Stream::Stdout, tx)));
    }
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        readers.push(thread::spawn(move || read_lines(err, Stream::Stderr, tx)));
    }
    drop(tx);

    let mut parser = OutputParser::new();
    let mut all_lines: Vec<String> = Vec::new();
    for (stream, line) in rx {
        let _ = writeln!(log, "{line}");
        let event = parser.feed(&line);
        on_line(stream, &line, event.as_ref());
        all_lines.push(line);
    }
    for r in readers {
        let _ = r.join();
    }
    let status = child.wait().map_err(|source| RunError::Spawn {
        cmd: program,
        source,
    })?;
    let duration = start.elapsed();
    let _ = writeln!(
        log,
        "\n# exit: {:?}, čas: {:.1}s",
        status.code(),
        duration.as_secs_f64()
    );

    let summary = parser.into_summary();
    let hints = if status.success() {
        Vec::new()
    } else {
        match_known_failures(all_lines.iter().map(String::as_str))
    };
    Ok(RunOutcome {
        success: status.success(),
        exit_code: status.code(),
        duration,
        log_path,
        summary,
        hints,
    })
}

fn read_lines(r: impl std::io::Read, stream: Stream, tx: mpsc::Sender<(Stream, String)>) {
    let mut reader = BufReader::new(r);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let line = String::from_utf8_lossy(&buf)
                    .trim_end_matches(['\r', '\n'])
                    .to_string();
                if tx.send((stream, line)).is_err() {
                    break;
                }
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn runs_fake_wrapper_and_collects_hints() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("gradle/wrapper")).unwrap();
        fs::write(dir.path().join("gradle/wrapper/gradle-wrapper.jar"), "").unwrap();
        fs::write(
            dir.path().join("gradlew"),
            "#!/bin/sh\necho \"> Task :app:compileKotlin\"\necho \"e: file:///p/A.kt:1:2 Boom\" >&2\necho 'java.lang.OutOfMemoryError: Java heap space' >&2\necho 'BUILD FAILED in 1s'\necho \"args: $*\"\nexit 1\n",
        )
        .unwrap();
        let mut seen = Vec::new();
        let out = run_gradle(dir.path(), &["build".to_string()], "build", |_, l, _| {
            seen.push(l.to_string())
        })
        .unwrap();
        assert!(!out.success);
        assert_eq!(out.exit_code, Some(1));
        assert_eq!(out.summary.diagnostics.len(), 1);
        assert_eq!(out.summary.success, Some(false));
        assert!(
            seen.iter().any(|l| l == "args: build --console=plain"),
            "{seen:?}"
        );
        assert_eq!(out.hints.len(), 1);
        assert_eq!(out.hints[0].rule, "RUN-001");
        let log = fs::read_to_string(&out.log_path).unwrap();
        assert!(log.contains("Boom"));
        assert!(dir.path().join(".vitals/.gitignore").is_file());
    }

    #[test]
    fn missing_wrapper() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_gradle(dir.path(), &[], "x", |_, _, _| {}).unwrap_err();
        assert!(matches!(err, RunError::NoWrapper(_)));
    }

    #[test]
    fn wrapper_without_jar_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("gradlew"), "#!/bin/sh\necho hi\n").unwrap();
        let err = run_gradle(dir.path(), &[], "x", |_, _, _| {}).unwrap_err();
        assert!(matches!(err, RunError::NoWrapperJar(_)), "{err}");
    }

    #[test]
    fn script_that_is_not_gradle() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("gradle/wrapper")).unwrap();
        fs::write(dir.path().join("gradle/wrapper/gradle-wrapper.jar"), "").unwrap();
        fs::write(dir.path().join("gradlew"), "#!/bin/sh\necho stub\n").unwrap();
        let out = run_gradle(dir.path(), &[], "x", |_, _, _| {}).unwrap();
        assert!(out.success);
        assert!(out.missing_gradle_result());
    }
}
