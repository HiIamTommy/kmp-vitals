//! Průběžné zpracování výstupu Gradle: aktuální task, chyby kompilátoru a souhrn.

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

/// Diagnostika z Kotlin kompilátoru (`e: file:///.../Foo.kt:12:5 Unresolved reference`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub severity: DiagnosticSeverity,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Warning,
    Error,
}

/// Co se z jednoho řádku výstupu dozvíme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Začal task (`:shared:compileKotlinIosArm64`).
    Task {
        path: String,
        outcome: Option<String>,
    },
    Diagnostic(Diagnostic),
    /// Gradle ohlásil výsledek buildu.
    Finished {
        success: bool,
        duration: Option<String>,
    },
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BuildSummary {
    pub tasks_run: usize,
    pub tasks_up_to_date: usize,
    pub failed_tasks: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
    /// Text sekce `* What went wrong:`.
    pub what_went_wrong: Vec<String>,
    pub success: Option<bool>,
    pub gradle_duration: Option<String>,
}

static TASK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^> Task (:\S+)(?:\s+(\S[^\n]*))?$").unwrap());
// Kotlin 2.x: `e: file:///C:/proj/src/Foo.kt:12:5 Message`
static DIAG_URI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([ew]): file://(/?[^\s]+?):(\d+):(\d+) (.*)$").unwrap());
// Kotlin 1.x: `e: /proj/src/Foo.kt: (12, 5): Message`
static DIAG_OLD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([ew]): (.+?): \((\d+), (\d+)\): (.*)$").unwrap());
// Bez umístění: `e: Message`
static DIAG_BARE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([ew]): (.*)$").unwrap());
static FINISHED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^BUILD (SUCCESSFUL|FAILED)(?: in (.+))?$").unwrap());
// xcodebuild: `** BUILD SUCCEEDED **`, `** BUILD FAILED **`
static XCODE_FINISHED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\*\* (?:BUILD|TEST|ARCHIVE) (SUCCEEDED|FAILED) \*\*").unwrap());
// clang/swiftc v xcodebuild: `/path/File.swift:12:5: error: message`,
// selhaný XCTest: `/path/Tests.swift:12: error: -[Tests testX] : XCTAssertEqual failed`
static XCODE_DIAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^((?:/|[A-Za-z]:\\)[^:]+):(\d+)(?::(\d+))?: (error|warning): (.*)$").unwrap()
});

#[derive(Debug, Default)]
pub struct OutputParser {
    summary: BuildSummary,
    in_what_went_wrong: bool,
}

impl OutputParser {
    pub fn new() -> OutputParser {
        OutputParser::default()
    }

    /// Zpracuje jeden řádek výstupu a vrátí událost, pokud nějaká nastala.
    pub fn feed(&mut self, raw: &str) -> Option<Event> {
        let line = raw.trim_end_matches(['\r', '\n']);

        if self.in_what_went_wrong {
            if line.starts_with("* Try:")
                || line.starts_with("* Exception is:")
                || line.starts_with("* Get more help")
            {
                self.in_what_went_wrong = false;
            } else {
                if !line.trim().is_empty() || !self.summary.what_went_wrong.is_empty() {
                    self.summary.what_went_wrong.push(line.to_string());
                }
                return None;
            }
        }
        if line.starts_with("* What went wrong:") {
            self.in_what_went_wrong = true;
            return None;
        }

        if let Some(c) = TASK.captures(line) {
            let path = c[1].to_string();
            let outcome = c.get(2).map(|m| m.as_str().trim().to_string());
            match outcome.as_deref() {
                Some("UP-TO-DATE") | Some("FROM-CACHE") | Some("NO-SOURCE") | Some("SKIPPED") => {
                    self.summary.tasks_up_to_date += 1
                }
                Some("FAILED") => self.summary.failed_tasks.push(path.clone()),
                _ => self.summary.tasks_run += 1,
            }
            return Some(Event::Task { path, outcome });
        }

        if let Some(c) = FINISHED.captures(line) {
            let success = &c[1] == "SUCCESSFUL";
            let duration = c.get(2).map(|m| m.as_str().to_string());
            self.summary.success = Some(success);
            self.summary.gradle_duration = duration.clone();
            return Some(Event::Finished { success, duration });
        }

        if let Some(c) = XCODE_FINISHED.captures(line) {
            let success = &c[1] == "SUCCEEDED";
            self.summary.success = Some(success);
            return Some(Event::Finished {
                success,
                duration: None,
            });
        }

        let diag = parse_diagnostic(line)?;
        if !self.summary.diagnostics.contains(&diag) {
            self.summary.diagnostics.push(diag.clone());
        }
        Some(Event::Diagnostic(diag))
    }

    pub fn summary(&self) -> &BuildSummary {
        &self.summary
    }

    pub fn into_summary(mut self) -> BuildSummary {
        while self
            .summary
            .what_went_wrong
            .last()
            .is_some_and(|l| l.trim().is_empty())
        {
            self.summary.what_went_wrong.pop();
        }
        self.summary
    }
}

fn severity(c: &str) -> DiagnosticSeverity {
    if c == "e" {
        DiagnosticSeverity::Error
    } else {
        DiagnosticSeverity::Warning
    }
}

/// Převede `file:///C:/x` (Windows) i `file:///home/x` na normální cestu.
fn uri_path(p: &str) -> String {
    let p = percent_decode(p);
    let bytes = p.as_bytes();
    if bytes.len() > 3 && bytes[0] == b'/' && bytes[2] == b':' && bytes[1].is_ascii_alphabetic() {
        p[1..].to_string()
    } else {
        p
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_diagnostic(line: &str) -> Option<Diagnostic> {
    if let Some(c) = XCODE_DIAG.captures(line) {
        return Some(Diagnostic {
            severity: if &c[4] == "error" {
                DiagnosticSeverity::Error
            } else {
                DiagnosticSeverity::Warning
            },
            file: Some(c[1].to_string()),
            line: c[2].parse().ok(),
            column: c.get(3).and_then(|m| m.as_str().parse().ok()),
            message: c[5].to_string(),
        });
    }
    if let Some(c) = DIAG_URI.captures(line) {
        return Some(Diagnostic {
            severity: severity(&c[1]),
            file: Some(uri_path(&c[2])),
            line: c[3].parse().ok(),
            column: c[4].parse().ok(),
            message: c[5].to_string(),
        });
    }
    if let Some(c) = DIAG_OLD.captures(line) {
        return Some(Diagnostic {
            severity: severity(&c[1]),
            file: Some(c[2].to_string()),
            line: c[3].parse().ok(),
            column: c[4].parse().ok(),
            message: c[5].to_string(),
        });
    }
    if let Some(c) = DIAG_BARE.captures(line) {
        return Some(Diagnostic {
            severity: severity(&c[1]),
            file: None,
            line: None,
            column: None,
            message: c[2].to_string(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_xcodebuild_output() {
        let mut p = OutputParser::new();
        p.feed("/Users/me/app/iosApp/ContentView.swift:2:8: error: no such module 'Shared'");
        p.feed("** BUILD FAILED **");
        let s = p.into_summary();
        assert_eq!(s.success, Some(false));
        assert_eq!(s.diagnostics.len(), 1);
        assert_eq!(s.diagnostics[0].line, Some(2));
        assert_eq!(s.diagnostics[0].message, "no such module 'Shared'");
    }

    #[test]
    fn parses_failed_xctest() {
        let mut p = OutputParser::new();
        p.feed("/Users/me/App/AppTests/AppTests.swift:14: error: -[AppTests.AppTests testSum] : XCTAssertEqual failed: (\"3\") is not equal to (\"4\")");
        p.feed("** TEST FAILED **");
        let s = p.into_summary();
        assert_eq!(s.success, Some(false));
        assert_eq!(s.diagnostics[0].line, Some(14));
        assert_eq!(s.diagnostics[0].column, None);
        assert!(s.diagnostics[0].message.contains("testSum"));
    }

    #[test]
    fn parses_gradle_output() {
        let out = "\
> Task :shared:checkKotlinGradlePluginConfigurationErrors
> Task :shared:compileKotlinMetadata UP-TO-DATE
> Task :shared:compileKotlinIosSimulatorArm64 FAILED
e: file:///C:/Users/me/proj/shared/src/commonMain/kotlin/A%20B.kt:12:5 Unresolved reference 'foo'.
w: file:///home/me/proj/shared/src/iosMain/kotlin/P.kt:3:1 'expect'/'actual' classes are in Beta.
e: /old/path/Foo.kt: (7, 9): Type mismatch
e: Could not find something

FAILURE: Build failed with an exception.

* What went wrong:
Execution failed for task ':shared:compileKotlinIosSimulatorArm64'.
> Compilation finished with errors

* Try:
> Run with --stacktrace option to get the stack trace.

BUILD FAILED in 14s
";
        let mut p = OutputParser::new();
        let events: Vec<_> = out.lines().filter_map(|l| p.feed(l)).collect();
        assert_eq!(events.len(), 8);
        let s = p.into_summary();
        assert_eq!(s.tasks_run, 1);
        assert_eq!(s.tasks_up_to_date, 1);
        assert_eq!(s.failed_tasks, [":shared:compileKotlinIosSimulatorArm64"]);
        assert_eq!(s.diagnostics.len(), 4);
        assert_eq!(
            s.diagnostics[0].file.as_deref(),
            Some("C:/Users/me/proj/shared/src/commonMain/kotlin/A B.kt")
        );
        assert_eq!(s.diagnostics[0].line, Some(12));
        assert_eq!(s.diagnostics[1].severity, DiagnosticSeverity::Warning);
        assert_eq!(
            s.diagnostics[1].file.as_deref(),
            Some("/home/me/proj/shared/src/iosMain/kotlin/P.kt")
        );
        assert_eq!(s.diagnostics[2].line, Some(7));
        assert_eq!(s.diagnostics[3].file, None);
        assert_eq!(
            s.what_went_wrong,
            [
                "Execution failed for task ':shared:compileKotlinIosSimulatorArm64'.",
                "> Compilation finished with errors"
            ]
        );
        assert_eq!(s.success, Some(false));
        assert_eq!(s.gradle_duration.as_deref(), Some("14s"));
    }
}
