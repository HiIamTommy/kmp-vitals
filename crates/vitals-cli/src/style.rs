//! Barvy v terminálu (ANSI). Vypínají se, když výstup není terminál nebo je nastavené `NO_COLOR`.

use std::io::IsTerminal;
use std::sync::OnceLock;

use vitals_core::Severity;

static ENABLED: OnceLock<bool> = OnceLock::new();

pub fn init(force_off: bool) {
    let on =
        !force_off && std::env::var_os("NO_COLOR").is_none() && std::io::stdout().is_terminal();
    let _ = ENABLED.set(on);
}

pub fn enabled() -> bool {
    *ENABLED.get().unwrap_or(&false)
}

fn paint(code: &str, s: &str) -> String {
    if enabled() {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

pub fn bold(s: &str) -> String {
    paint("1", s)
}
pub fn dim(s: &str) -> String {
    paint("2", s)
}
pub fn red(s: &str) -> String {
    paint("31", s)
}
pub fn green(s: &str) -> String {
    paint("32", s)
}
pub fn yellow(s: &str) -> String {
    paint("33", s)
}
pub fn cyan(s: &str) -> String {
    paint("36", s)
}

pub fn severity_badge(s: Severity) -> String {
    match s {
        Severity::Error => paint("1;31", "ERROR  "),
        Severity::Warning => paint("1;33", "WARNING"),
        Severity::Info => paint("1;36", "INFO   "),
    }
}

pub fn score(score: u8) -> String {
    let s = format!("{score:>3}");
    match score {
        80..=100 => green(&s),
        50..=79 => yellow(&s),
        _ => red(&s),
    }
}

/// Jednoduchý ukazatel `███████░░░`.
pub fn bar(score: u8) -> String {
    let filled = (score as usize + 5) / 10;
    let s = format!("{}{}", "█".repeat(filled), "░".repeat(10 - filled));
    match score {
        80..=100 => green(&s),
        50..=79 => yellow(&s),
        _ => red(&s),
    }
}

/// Česky skloňovaný počet: `plural(2, "chyba", "chyby", "chyb")`.
pub fn plural(n: usize, one: &str, few: &str, many: &str) -> String {
    let word = match n {
        1 => one,
        2..=4 => few,
        _ => many,
    };
    format!("{n} {word}")
}
