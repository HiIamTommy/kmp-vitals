//! Nálezy pravidel: závažnost, oblast a místo v projektu.

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Error => "error",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Severity {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "info" => Ok(Severity::Info),
            "warning" | "warn" => Ok(Severity::Warning),
            "error" => Ok(Severity::Error),
            other => Err(format!(
                "neznámá závažnost `{other}` (povolené: error, warning, info)"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Area {
    Build,
    Deps,
    Code,
    SwiftApi,
    Ios,
    /// Android aplikace a knihovny (manifest, SDK verze, release build).
    Android,
    Ui,
    Tests,
    /// Vzory známých chyb z výstupu `./gradlew`.
    Run,
}

impl Area {
    pub const CHECKABLE: [Area; 8] = [
        Area::Build,
        Area::Deps,
        Area::Code,
        Area::SwiftApi,
        Area::Ios,
        Area::Android,
        Area::Ui,
        Area::Tests,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Area::Build => "build",
            Area::Deps => "deps",
            Area::Code => "code",
            Area::SwiftApi => "swift-api",
            Area::Ios => "ios",
            Area::Android => "android",
            Area::Ui => "ui",
            Area::Tests => "tests",
            Area::Run => "run",
        }
    }
}

impl fmt::Display for Area {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Area {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Area::CHECKABLE
            .iter()
            .chain(std::iter::once(&Area::Run))
            .find(|a| a.as_str() == s.to_ascii_lowercase())
            .copied()
            .ok_or_else(|| {
                format!(
                    "neznámá oblast `{s}` (povolené: build, deps, code, swift-api, ios, android, ui, tests)"
                )
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Location {
    /// Cesta relativně ke kořeni projektu (vždy s `/`).
    pub file: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

impl Location {
    pub fn new(file: impl Into<PathBuf>, line: Option<u32>) -> Location {
        Location {
            file: file.into(),
            line,
        }
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let file = self.file.to_string_lossy().replace('\\', "/");
        match self.line {
            Some(l) => write!(f, "{file}:{l}"),
            None => f.write_str(&file),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub rule: String,
    pub area: Area,
    pub severity: Severity,
    /// Krátký popis problému (jedna věta).
    pub message: String,
    /// Proč na tom záleží.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Jak to opravit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub docs: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
}

impl Finding {
    pub fn at(mut self, file: impl Into<PathBuf>, line: Option<u32>) -> Finding {
        self.location = Some(Location::new(file, line));
        self
    }

    pub fn fix(mut self, fix: impl Into<String>) -> Finding {
        self.fix = Some(fix.into());
        self
    }

    pub fn severity(mut self, severity: Severity) -> Finding {
        self.severity = severity;
        self
    }
}
