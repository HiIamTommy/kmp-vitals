//! `vitals.toml` v kořeni projektu.
//!
//! ```toml
//! [rules]
//! disable = ["BUILD-015"]
//!
//! [rules.severity]
//! "DEPS-003" = "error"
//!
//! [paths]
//! exclude = ["legacy/**", "samples/**"]
//!
//! [run]
//! target = "ios"                # co spustí samotné `vitals run` v KMP projektu
//! android-module = ":composeApp"
//! android-variant = "freeDebug"
//! ios-simulator = "iPhone 16 Pro"
//! ios-configuration = "Debug"
//! ```

use std::collections::BTreeMap;
use std::path::Path;

use regex::Regex;
use serde::Deserialize;

use crate::finding::{Finding, Severity};

pub const FILE_NAME: &str = "vitals.toml";

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub rules: RulesConfig,
    pub paths: PathsConfig,
    pub run: RunConfig,
    pub deps: DepsConfig,
}

/// `[deps]`: nastavení pro `vitals deps`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct DepsConfig {
    /// Maven repozitáře, kde hledat nové verze (např. firemní Nexus). Prázdné = Google Maven,
    /// Maven Central a Gradle Plugin Portal.
    pub repositories: Vec<String>,
    /// Položky, které `vitals deps` nehlásí a `--update` nemění (název, alias, souřadnice nebo ID pluginu).
    pub ignore: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RulesConfig {
    pub disable: Vec<String>,
    pub severity: BTreeMap<String, Severity>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PathsConfig {
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct RunConfig {
    /// Co spustí samotné `vitals run`, když projekt umí víc platforem
    /// (`android`, `ios`, `desktop`, `web`). Výchozí je Android.
    pub target: Option<String>,
    /// Gradle cesta aplikačního modulu pro `vitals run android`.
    pub android_module: Option<String>,
    /// Výchozí varianta pro `vitals run android` (`freeDebug`). Výchozí je debug.
    pub android_variant: Option<String>,
    /// Modul, jehož testy spouští `vitals test`.
    pub test_module: Option<String>,
    /// Xcode schéma pro `vitals run ios` (výchozí je název Xcode projektu).
    pub ios_scheme: Option<String>,
    /// Název nebo UDID simulátoru pro `vitals run ios`.
    pub ios_simulator: Option<String>,
    /// Xcode konfigurace pro `vitals run ios`. Výchozí je konfigurace Run akce schématu (Debug).
    pub ios_configuration: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("nejde přečíst {0}: {1}")]
    Io(String, std::io::Error),
    #[error("chyba v {0}: {1}")]
    Parse(String, Box<toml::de::Error>),
}

impl Config {
    /// Načte `vitals.toml` z kořene projektu. Když soubor neexistuje, vrátí výchozí konfiguraci.
    pub fn load(root: &Path) -> Result<Config, ConfigError> {
        let path = root.join(FILE_NAME);
        if !path.is_file() {
            return Ok(Config::default());
        }
        let text = std::fs::read_to_string(&path)
            .map_err(|e| ConfigError::Io(path.display().to_string(), e))?;
        Config::parse(&text).map_err(|e| ConfigError::Parse(FILE_NAME.to_string(), Box::new(e)))
    }

    pub fn parse(text: &str) -> Result<Config, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn is_disabled(&self, rule: &str) -> bool {
        self.rules
            .disable
            .iter()
            .any(|r| r.eq_ignore_ascii_case(rule))
    }

    /// Aplikuje konfiguraci na nálezy: vypnutá pravidla, změny závažnosti a vyjmuté cesty.
    pub fn apply(&self, findings: Vec<Finding>) -> Vec<Finding> {
        let excludes: Vec<Regex> = self
            .paths
            .exclude
            .iter()
            .filter_map(|g| glob_to_regex(g))
            .collect();
        findings
            .into_iter()
            .filter(|f| !self.is_disabled(&f.rule))
            .filter(|f| match &f.location {
                Some(loc) => {
                    let path = loc.file.to_string_lossy().replace('\\', "/");
                    !excludes.iter().any(|re| re.is_match(&path))
                }
                None => true,
            })
            .map(|mut f| {
                if let Some(sev) = self.rules.severity.get(&f.rule) {
                    f.severity = *sev;
                }
                f
            })
            .collect()
    }
}

/// Převede jednoduchý glob (`*`, `**`, `?`) na regex nad cestou s `/`.
/// Glob bez zástupných znaků platí jako prefix složky (`legacy` = `legacy/**`).
pub fn glob_to_regex(glob: &str) -> Option<Regex> {
    let glob = glob.trim().trim_start_matches("./").replace('\\', "/");
    if glob.is_empty() {
        return None;
    }
    let mut re = String::from("^");
    let chars: Vec<char> = glob.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' if chars.get(i + 1) == Some(&'*') => {
                re.push_str(".*");
                i += 2;
                if chars.get(i) == Some(&'/') {
                    i += 1;
                }
                continue;
            }
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    if !glob.contains('*') && !glob.contains('?') {
        re.push_str("(?:/.*)?");
    }
    re.push('$');
    Regex::new(&re).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finding::{Area, Location};

    fn finding(rule: &str, file: &str) -> Finding {
        Finding {
            rule: rule.into(),
            area: Area::Build,
            severity: Severity::Warning,
            message: "x".into(),
            why: None,
            fix: None,
            docs: None,
            location: Some(Location::new(file, None)),
        }
    }

    #[test]
    fn applies_config() {
        let c = Config::parse(
            r#"
[rules]
disable = ["BUILD-015"]
[rules.severity]
"DEPS-001" = "info"
[paths]
exclude = ["legacy", "samples/**/build.gradle.kts"]
[run]
android-module = ":app"
"#,
        )
        .unwrap();
        assert_eq!(c.run.android_module.as_deref(), Some(":app"));
        let out = c.apply(vec![
            finding("BUILD-015", "a"),
            finding("DEPS-001", "shared/build.gradle.kts"),
            finding("BUILD-001", "legacy/build.gradle.kts"),
            finding("BUILD-001", "samples/x/y/build.gradle.kts"),
            finding("BUILD-001", "legacyfoo/build.gradle.kts"),
        ]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].severity, Severity::Info);
        assert_eq!(
            out[1].location.as_ref().unwrap().file.to_str(),
            Some("legacyfoo/build.gradle.kts")
        );
    }

    #[test]
    fn rejects_unknown_keys() {
        assert!(Config::parse("[rules]\ndisabled = []\n").is_err());
    }
}
