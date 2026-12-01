//! Pravidla kontroly zdraví. Každé pravidlo má ID, oblast, výchozí závažnost
//! a funkci, která nad modelem projektu vrátí nálezy.

pub mod android;
pub mod build;
pub mod deps;
pub mod ios;
pub mod testing;
pub mod ui;

use std::path::PathBuf;

use crate::finding::{Area, Finding, Severity};
use crate::gradle::DependencyNotation;
use crate::project::{Module, Project, ProjectKind};
use crate::ui::SharedUiMode;
use crate::version::Version;

/// Popis pravidla (stejný pro všechny jeho nálezy).
#[derive(Debug, Clone, Copy)]
pub struct RuleMeta {
    pub id: &'static str,
    pub area: Area,
    pub severity: Severity,
    pub title: &'static str,
    /// Proč na tom záleží.
    pub why: &'static str,
    pub docs: Option<&'static str>,
    /// Rychlé pravidlo (jen statické soubory). Takové se spouští i před buildem.
    pub fast: bool,
    /// Pro jaké projekty pravidlo platí. Mimo ně se nespouští a jeho oblast se nehodnotí.
    pub scope: RuleScope,
}

/// Pro jaké projekty pravidlo platí.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleScope {
    /// Každý Gradle projekt (KMP, čistý Android, jiný Gradle).
    Gradle,
    /// Jen Kotlin Multiplatform.
    Kmp,
    /// Projekt s iOS aplikací v Xcode (čistý iOS i `iosApp` v KMP).
    Xcode,
    /// Čistý iOS projekt (bez Gradle).
    IosOnly,
    /// Projekt s Android částí (čistý Android i Android target v KMP).
    Android,
    /// Projekt se sdíleným UI (Compose Multiplatform).
    ComposeMp,
}

impl RuleScope {
    /// Krátký popis pro `vitals rules` (u Gradle nic).
    pub fn label(self) -> Option<&'static str> {
        match self {
            RuleScope::Gradle => None,
            RuleScope::Kmp => Some("jen KMP"),
            RuleScope::Xcode => Some("iOS/Xcode"),
            RuleScope::IosOnly => Some("jen čistý iOS"),
            RuleScope::Android => Some("Android"),
            RuleScope::ComposeMp => Some("Compose Multiplatform"),
        }
    }
}

impl RuleMeta {
    /// Označí pravidlo jako platné jen pro KMP projekty.
    pub const fn kmp_only(mut self) -> Self {
        self.scope = RuleScope::Kmp;
        self
    }

    /// Nastaví rozsah pravidla.
    pub const fn scoped(mut self, scope: RuleScope) -> Self {
        self.scope = scope;
        self
    }

    /// Platí pravidlo pro tento projekt?
    pub fn applies_to(&self, project: &Project) -> bool {
        match self.scope {
            RuleScope::Gradle => project.is_gradle(),
            RuleScope::Kmp => project.is_multiplatform(),
            RuleScope::Xcode => !project.ios_apps.is_empty(),
            RuleScope::IosOnly => project.kind == ProjectKind::Ios,
            RuleScope::Android => project.has_android(),
            RuleScope::ComposeMp => project.shared_ui.mode != SharedUiMode::None,
        }
    }

    /// Nový nález s výchozí závažností pravidla.
    pub fn finding(&self, message: impl Into<String>) -> Finding {
        Finding {
            rule: self.id.to_string(),
            area: self.area,
            severity: self.severity,
            message: message.into(),
            why: Some(self.why.to_string()).filter(|w| !w.is_empty()),
            fix: None,
            docs: self.docs.map(str::to_string),
            location: None,
        }
    }
}

pub trait Rule: Send + Sync {
    fn meta(&self) -> &RuleMeta;
    fn check(&self, project: &Project) -> Vec<Finding>;
}

/// Pravidlo zapsané jako obyčejná funkce.
pub struct FnRule {
    pub meta: RuleMeta,
    pub check: fn(&RuleMeta, &Project) -> Vec<Finding>,
}

impl Rule for FnRule {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, project: &Project) -> Vec<Finding> {
        (self.check)(&self.meta, project)
    }
}

/// Všechna registrovaná pravidla.
pub fn all_rules() -> Vec<Box<dyn Rule>> {
    let mut rules: Vec<Box<dyn Rule>> = Vec::new();
    rules.extend(build::rules());
    rules.extend(deps::rules());
    rules.extend(ios::rules());
    rules.extend(android::rules());
    rules.extend(ui::rules());
    rules.extend(testing::rules());
    rules
}

/// Závislost přeložená na Maven souřadnice (přes catalog).
#[derive(Debug, Clone)]
pub struct ResolvedDependency {
    pub group: String,
    pub name: String,
    pub version: Option<Version>,
    pub configuration: String,
    pub source_set: Option<String>,
    pub build_file: PathBuf,
    pub line: u32,
}

impl ResolvedDependency {
    pub fn coordinates(&self) -> String {
        format!("{}:{}", self.group, self.name)
    }
}

/// Závislosti modulu se souřadnicemi. Projektové a Compose accessory se vynechají.
pub fn resolved_dependencies(project: &Project, module: &Module) -> Vec<ResolvedDependency> {
    let (Some(script), Some(build_file)) = (&module.script, &module.build_file) else {
        return Vec::new();
    };
    let catalog = project.catalog.as_ref().map(|c| &c.value);
    let mut out = Vec::new();
    for dep in &script.dependencies {
        let mut push = |group: &str, name: &str, version: Option<Version>| {
            out.push(ResolvedDependency {
                group: group.to_string(),
                name: name.to_string(),
                version,
                configuration: dep.configuration.clone(),
                source_set: dep.source_set.clone(),
                build_file: build_file.clone(),
                line: dep.line,
            })
        };
        match &dep.notation {
            DependencyNotation::Coordinates {
                group,
                name,
                version,
            } => push(group, name, version.as_deref().and_then(Version::parse)),
            DependencyNotation::Catalog { accessor } => {
                if let Some((_, lib)) = catalog.and_then(|c| c.library_by_accessor(accessor)) {
                    let v = catalog.and_then(|c| c.library_version(lib));
                    push(&lib.group, &lib.name, v);
                }
            }
            DependencyNotation::Bundle { accessor } => {
                let Some(c) = catalog else { continue };
                if let Some((_, members)) = c.bundle_by_accessor(accessor) {
                    for alias in members {
                        if let Some(lib) = c.libraries.get(alias) {
                            push(&lib.group, &lib.name, c.library_version(lib));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Source sety, které se kompilují jen pro JVM/Android (tam JVM knihovny nevadí).
pub fn is_jvm_source_set(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("android") && !n.starts_with("androidnative")
        || n.starts_with("jvm")
        || n.starts_with("desktop")
}

/// Má modul nějaký ne-JVM target (iOS, JS, wasm, native)? Jen pak dává smysl hlídat
/// JVM-only knihovny ve `commonMain`.
pub fn has_non_jvm_target(module: &Module) -> bool {
    let Some(script) = &module.script else {
        return false;
    };
    script
        .targets
        .iter()
        .any(|t| !matches!(t.kind.as_str(), "androidTarget" | "android" | "jvm"))
}

/// Source set závislosti, do kterého se kompiluje i ne-JVM kód.
pub fn is_shared_source_set(source_set: Option<&str>) -> bool {
    match source_set {
        Some(s) => !is_jvm_source_set(s),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jvm_source_sets() {
        assert!(is_jvm_source_set("androidMain"));
        assert!(is_jvm_source_set("jvmTest"));
        assert!(is_jvm_source_set("desktopMain"));
        assert!(!is_jvm_source_set("androidNativeArm64Main"));
        assert!(!is_jvm_source_set("commonMain"));
        assert!(!is_jvm_source_set("iosMain"));
    }

    #[test]
    fn rule_ids_are_unique_and_well_formed() {
        let rules = all_rules();
        let mut ids: Vec<_> = rules.iter().map(|r| r.meta().id).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n, "duplicitní ID pravidla");
        let re = regex::Regex::new(r"^[A-Z]+-\d{3}$").unwrap();
        for id in ids {
            assert!(re.is_match(id), "{id}");
        }
    }
}
