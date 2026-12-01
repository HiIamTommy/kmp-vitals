//! `vitals lint [android|ios]`: zjistí, které lintery projekt používá, spustí je
//! a jejich nálezy sjednotí do jednoho seznamu.
//!
//! - Android Lint (AGP) patří k Androidu.
//! - SwiftLint (iOS aplikace ve Swiftu) patří k iOS.
//! - detekt, ktlint a Spotless kontrolují Kotlin, který je sdílený, takže patří k oběma.
//! - Čistý Android projekt (bez iOS části) lintuje jen Android a Kotlin.
//! - Čistý iOS projekt (bez Gradle) lintuje jen SwiftLintem.
//!
//! Nálezy se čtou z reportů, které lintery zapisují do `build/reports`, ne z konzole:
//! Gradle tasky lintů jsou cacheované a při `UP-TO-DATE` do konzole nic nevypíšou.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::SystemTime;

use regex::Regex;
use serde::Serialize;
use vitals_core::project::{ANDROID_APP_PLUGIN, ANDROID_LIB_PLUGIN, SKIP_DIRS};
use vitals_core::{Module, Project};

use crate::output::{Diagnostic, DiagnosticSeverity};

pub const DETEKT_PLUGINS: &[&str] = &["io.gitlab.arturbosch.detekt", "dev.detekt"];
pub const KTLINT_PLUGINS: &[&str] = &["org.jlleitschuh.gradle.ktlint"];
pub const SPOTLESS_PLUGINS: &[&str] = &["com.diffplug.spotless"];

/// Které platformy lintovat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LintScope {
    Android,
    Ios,
    /// Bez argumentu: obě platformy.
    All,
}

impl LintScope {
    fn android(self) -> bool {
        matches!(self, LintScope::Android | LintScope::All)
    }
    fn ios(self) -> bool {
        matches!(self, LintScope::Ios | LintScope::All)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LintTool {
    AndroidLint,
    Detekt,
    Ktlint,
    Spotless,
    #[serde(rename = "swiftlint")]
    SwiftLint,
}

impl LintTool {
    pub fn label(self) -> &'static str {
        match self {
            LintTool::AndroidLint => "Android Lint",
            LintTool::Detekt => "detekt",
            LintTool::Ktlint => "ktlint",
            LintTool::Spotless => "Spotless",
            LintTool::SwiftLint => "SwiftLint",
        }
    }

    /// Gradle task (bez cesty modulu) pro kontrolu a pro `--fix`.
    fn gradle_task(self, fix: bool) -> Option<&'static str> {
        Some(match (self, fix) {
            (LintTool::AndroidLint, false) => "lint",
            (LintTool::AndroidLint, true) => "lintFix",
            (LintTool::Detekt, _) => "detekt",
            (LintTool::Ktlint, false) => "ktlintCheck",
            (LintTool::Ktlint, true) => "ktlintFormat",
            (LintTool::Spotless, false) => "spotlessCheck",
            (LintTool::Spotless, true) => "spotlessApply",
            (LintTool::SwiftLint, _) => return None,
        })
    }
}

/// Linter, který se spustí, a moduly, ve kterých bude hledat reporty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRun {
    pub tool: LintTool,
    /// Složky modulů (relativně ke kořeni), kde se hledají reporty.
    pub module_dirs: Vec<PathBuf>,
}

/// SwiftLint: kde ho spustit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwiftLintRun {
    pub binary: PathBuf,
    /// Složky (absolutní), ve kterých se SwiftLint spustí. S `.swiftlint.yml` v kořeni
    /// je to kořen, jinak složky iOS aplikací.
    pub dirs: Vec<PathBuf>,
}

/// Co `vitals lint` udělá.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LintPlan {
    pub gradle_tasks: Vec<String>,
    pub gradle_tools: Vec<ToolRun>,
    pub swiftlint: Option<SwiftLintRun>,
    /// Lintery, které se nespustí, s důvodem (a radou).
    pub skipped: Vec<(LintTool, String)>,
    pub fix: bool,
}

impl LintPlan {
    pub fn is_empty(&self) -> bool {
        self.gradle_tasks.is_empty() && self.swiftlint.is_none()
    }
}

fn has_any(m: &Module, ids: &[&str]) -> bool {
    ids.iter().any(|id| m.has_plugin(id))
}

/// Plugin může být aplikovaný i nepřímo: `subprojects { apply(plugin = "...") }`
/// v kořenovém skriptu nebo convention plugin v `build-logic`/`buildSrc`.
fn applied_indirectly(project: &Project, ids: &[&str]) -> bool {
    let mentions = |text: &str| {
        ids.iter()
            .any(|id| text.contains(&format!("\"{id}\"")) || text.contains(&format!("'{id}'")))
    };
    if let Some(root) = project.module(":").and_then(|m| m.script.as_ref()) {
        let code = &root.code;
        if (code.contains("subprojects") || code.contains("allprojects")) && mentions(code) {
            return true;
        }
    }
    for dir in [
        "build-logic",
        "buildSrc",
        "gradle/build-logic",
        "convention-plugins",
    ] {
        let mut found = false;
        vitals_core::project::walk_files(&project.root, Path::new(dir), &mut |p| {
            if found {
                return;
            }
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            if matches!(ext, "kts" | "gradle" | "kt") {
                if let Some(text) = project.read_to_string(p) {
                    found = mentions(&text);
                }
            }
        });
        if found {
            return true;
        }
    }
    false
}

/// Kotlin lintery (detekt, ktlint, Spotless): moduly, kde jsou, nebo všechny moduly,
/// když jsou aplikované nepřímo.
fn kotlin_tool(project: &Project, tool: LintTool, ids: &[&str]) -> Option<ToolRun> {
    let direct: Vec<PathBuf> = project
        .modules
        .iter()
        .filter(|m| has_any(m, ids))
        .map(|m| m.dir.clone())
        .collect();
    if !direct.is_empty() {
        return Some(ToolRun {
            tool,
            module_dirs: direct,
        });
    }
    applied_indirectly(project, ids).then(|| ToolRun {
        tool,
        module_dirs: project.modules.iter().map(|m| m.dir.clone()).collect(),
    })
}

/// Najde `swiftlint` v PATH (a v obvyklých složkách Homebrew, které v PATH chybět můžou).
pub fn find_swiftlint() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "swiftlint.exe"
    } else {
        "swiftlint"
    };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if cfg!(target_os = "macos") {
        dirs.push("/opt/homebrew/bin".into());
        dirs.push("/usr/local/bin".into());
    }
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// Sestaví plán. `swiftlint` je cesta k binárce (z `find_swiftlint`), předává se kvůli testům.
pub fn plan_lint(
    project: &Project,
    scope: LintScope,
    fix: bool,
    swiftlint: Option<PathBuf>,
) -> LintPlan {
    let mut plan = LintPlan {
        fix,
        ..LintPlan::default()
    };

    // Čistý Android projekt nemá co lintovat pro iOS. `vitals lint ios` to jen oznámí
    // a bez argumentu se lintuje jen Android (bez hlášky o chybějícím SwiftLintu).
    let has_ios = project.has_ios();
    if scope == LintScope::Ios && !has_ios {
        plan.skipped.push((
            LintTool::SwiftLint,
            format!("projekt ({}) nemá iOS část", project.kind.label()),
        ));
        return plan;
    }
    // Čistý iOS projekt: jen SwiftLint, Android a Kotlin tu nejsou.
    if !project.is_gradle() {
        if scope == LintScope::Android {
            plan.skipped.push((
                LintTool::AndroidLint,
                format!("projekt ({}) nemá Android část", project.kind.label()),
            ));
            return plan;
        }
        plan_swiftlint(project, &mut plan, swiftlint);
        return plan;
    }

    if scope.android() {
        // Android Lint jen pro klasické AGP pluginy; com.android.kotlin.multiplatform.library
        // ho má zatím jen na vyžádání.
        let mut tasks = Vec::new();
        let mut dirs = Vec::new();
        for m in &project.modules {
            if m.has_plugin(ANDROID_APP_PLUGIN) || m.has_plugin(ANDROID_LIB_PLUGIN) {
                let t = LintTool::AndroidLint.gradle_task(fix).unwrap();
                tasks.push(if m.path == ":" {
                    format!(":{t}")
                } else {
                    format!("{}:{t}", m.path)
                });
                dirs.push(m.dir.clone());
            }
        }
        if tasks.is_empty() {
            plan.skipped.push((
                LintTool::AndroidLint,
                "projekt nemá modul s com.android.application ani com.android.library".into(),
            ));
        } else {
            plan.gradle_tasks.extend(tasks);
            plan.gradle_tools.push(ToolRun {
                tool: LintTool::AndroidLint,
                module_dirs: dirs,
            });
        }
    }

    // Kotlin lintery: sdílený kód patří k oběma platformám.
    let mut kotlin_found = false;
    for (tool, ids) in [
        (LintTool::Detekt, DETEKT_PLUGINS),
        (LintTool::Ktlint, KTLINT_PLUGINS),
        (LintTool::Spotless, SPOTLESS_PLUGINS),
    ] {
        if let Some(run) = kotlin_tool(project, tool, ids) {
            kotlin_found = true;
            // Bez cesty modulu: Gradle spustí task ve všech modulech, které ho mají.
            plan.gradle_tasks
                .push(tool.gradle_task(fix).unwrap().to_string());
            if tool == LintTool::Detekt && fix {
                plan.gradle_tasks.push("--auto-correct".into());
            }
            plan.gradle_tools.push(run);
        }
    }
    if !kotlin_found {
        let what = if project.is_multiplatform() {
            "Pro sdílený kód"
        } else {
            "Pro Kotlin"
        };
        plan.skipped.push((
            LintTool::Detekt,
            format!("Kotlin kód nekontroluje žádný linter (detekt, ktlint ani Spotless). {what} doporučuju detekt: https://detekt.dev/docs/gettingstarted/gradle"),
        ));
    }

    if scope.ios() && has_ios {
        plan_swiftlint(project, &mut plan, swiftlint);
    }

    plan
}

/// SwiftLint pro iOS aplikace projektu (nebo pro kořen s `.swiftlint.yml`).
fn plan_swiftlint(project: &Project, plan: &mut LintPlan, swiftlint: Option<PathBuf>) {
    let swift_apps: Vec<PathBuf> = project
        .ios_apps
        .iter()
        .filter(|a| !a.swift_files.is_empty())
        .map(|a| project.root.join(&a.dir))
        .collect();
    let root_config = project.root.join(".swiftlint.yml").is_file();
    if swift_apps.is_empty() && !root_config {
        plan.skipped.push((
            LintTool::SwiftLint,
            "projekt nemá iOS aplikaci se Swift soubory".into(),
        ));
    } else if let Some(binary) = swiftlint {
        plan.swiftlint = Some(SwiftLintRun {
            binary,
            dirs: if root_config {
                vec![project.root.clone()]
            } else {
                swift_apps
            },
        });
    } else {
        let how = if cfg!(target_os = "macos") {
            "nainstaluj ho `brew install swiftlint`"
        } else {
            "běží hlavně na macOS (`brew install swiftlint`), spusť `vitals lint ios` na Macu"
        };
        plan.skipped
            .push((LintTool::SwiftLint, format!("není nainstalovaný, {how}")));
    }
}

/// Jeden nález linteru.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct LintIssue {
    pub tool: LintTool,
    pub severity: DiagnosticSeverity,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub column: Option<u32>,
    /// ID pravidla (`UnusedResources`, `LongMethod`, `trailing_whitespace`).
    pub rule: Option<String>,
    pub message: String,
}

static XML_TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<([A-Za-z_][\w.-]*)((?:\s+[\w:.-]+\s*=\s*"[^"]*")*)\s*/?>"#).unwrap()
});
static XML_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"([\w:.-]+)\s*=\s*"([^"]*)""#).unwrap());

fn xml_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        let Some(end) = rest.find(';') else { break };
        let entity = &rest[1..end];
        let ch = match entity {
            "quot" => Some('"'),
            "apos" => Some('\''),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            e if e.starts_with("#x") || e.starts_with("#X") => u32::from_str_radix(&e[2..], 16)
                .ok()
                .and_then(char::from_u32),
            e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Prvky XML jako (název, atributy). Na reporty lintů (bez CDATA, jednoduché atributy) stačí.
fn xml_elements(xml: &str) -> impl Iterator<Item = (&str, Vec<(String, String)>)> {
    XML_TAG.captures_iter(xml).map(|c| {
        let name = c.get(1).unwrap().as_str();
        let attrs = XML_ATTR
            .captures_iter(c.get(2).map(|m| m.as_str()).unwrap_or(""))
            .map(|a| (a[1].to_string(), xml_unescape(&a[2])))
            .collect();
        (name, attrs)
    })
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// Clean message: Android Lint a detekt zalamují dlouhé zprávy, v seznamu chceme jeden řádek.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// XML report Android Lintu (`build/reports/lint-results-debug.xml`).
pub fn parse_android_lint_xml(xml: &str) -> Vec<LintIssue> {
    let mut issues: Vec<LintIssue> = Vec::new();
    let mut open = false;
    for (name, attrs) in xml_elements(xml) {
        match name {
            "issue" => {
                let severity = match attr(&attrs, "severity").unwrap_or("Warning") {
                    "Fatal" | "Error" => DiagnosticSeverity::Error,
                    "Ignore" => continue,
                    _ => DiagnosticSeverity::Warning,
                };
                issues.push(LintIssue {
                    tool: LintTool::AndroidLint,
                    severity,
                    file: None,
                    line: None,
                    column: None,
                    rule: attr(&attrs, "id").map(str::to_string),
                    message: one_line(attr(&attrs, "message").unwrap_or("")),
                });
                open = true;
            }
            "location" if open => {
                let last = issues.last_mut().unwrap();
                last.file = attr(&attrs, "file").map(str::to_string);
                last.line = attr(&attrs, "line").and_then(|v| v.parse().ok());
                last.column = attr(&attrs, "column").and_then(|v| v.parse().ok());
                // Další <location> téhož nálezu jsou jen sekundární místa.
                open = false;
            }
            _ => {}
        }
    }
    issues
}

/// Checkstyle XML (detekt `build/reports/detekt/detekt.xml`, ktlint s checkstyle reporterem).
pub fn parse_checkstyle_xml(xml: &str, tool: LintTool) -> Vec<LintIssue> {
    let mut issues = Vec::new();
    let mut file: Option<String> = None;
    for (name, attrs) in xml_elements(xml) {
        match name {
            "file" => file = attr(&attrs, "name").map(str::to_string),
            "error" => {
                let severity = match attr(&attrs, "severity") {
                    Some("error") => DiagnosticSeverity::Error,
                    _ => DiagnosticSeverity::Warning,
                };
                // detekt: `detekt.LongMethod`, ktlint: `standard:no-wildcard-imports`.
                let rule = attr(&attrs, "source")
                    .map(|s| s.strip_prefix("detekt.").unwrap_or(s).to_string());
                issues.push(LintIssue {
                    tool,
                    severity,
                    file: file.clone(),
                    line: attr(&attrs, "line").and_then(|v| v.parse().ok()),
                    column: attr(&attrs, "column").and_then(|v| v.parse().ok()),
                    rule,
                    message: one_line(attr(&attrs, "message").unwrap_or("")),
                });
            }
            _ => {}
        }
    }
    issues
}

// ktlint plain reporter: `src/commonMain/kotlin/Foo.kt:12:1 Unexpected blank line(s) (standard:no-blank-line)`
static KTLINT_PLAIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.+?\.kts?):(\d+):(\d+):? (.*?)(?: \(([\w:-]+)\))?$").unwrap());

/// Plain report ktlintu (`build/reports/ktlint/<task>/<task>.txt`). Nálezy ktlintu
/// shazují build, proto jsou to chyby.
pub fn parse_ktlint_plain(text: &str) -> Vec<LintIssue> {
    text.lines()
        .filter_map(|l| KTLINT_PLAIN.captures(l.trim_end()))
        .map(|c| LintIssue {
            tool: LintTool::Ktlint,
            severity: DiagnosticSeverity::Error,
            file: Some(c[1].to_string()),
            line: c[2].parse().ok(),
            column: c[3].parse().ok(),
            rule: c.get(5).map(|m| m.as_str().to_string()),
            message: c[4].to_string(),
        })
        .collect()
}

static SWIFTLINT_RULE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.*?) \(([a-z0-9_]+)\)$").unwrap());

/// Řádek SwiftLintu (xcode reporter) už rozparsoval `OutputParser` jako diagnostiku.
pub fn swiftlint_issue(d: &Diagnostic) -> LintIssue {
    let (message, rule) = match SWIFTLINT_RULE.captures(&d.message) {
        Some(c) => (c[1].to_string(), Some(c[2].to_string())),
        None => (d.message.clone(), None),
    };
    LintIssue {
        tool: LintTool::SwiftLint,
        severity: d.severity,
        file: d.file.clone(),
        line: d.line,
        column: d.column,
        rule,
        message,
    }
}

/// Složky s vygenerovaným Swift kódem (Apollo GraphQL, SwiftGen, Sourcery...).
pub const GENERATED_DIRS: &[&str] = &["Generated", "generated", "__generated__"];

/// Přípony vygenerovaných Swift souborů.
const GENERATED_SUFFIXES: &[&str] = &[".generated.swift", ".graphql.swift"];

/// Značky v hlavičce vygenerovaného souboru (porovnává se malými písmeny).
const GENERATED_MARKERS: &[&str] = &[
    "@generated",
    "generated by",
    "generated using",
    "autogenerated",
    "auto-generated",
    "do not edit",
];

fn is_skipped_dir(name: &str) -> bool {
    SKIP_DIRS.contains(&name) || GENERATED_DIRS.contains(&name)
}

/// Leží soubor ve složce s cizím nebo generovaným kódem (Pods, Carthage, build,
/// Generated...), nebo má jméno vygenerovaného souboru? Nálezy SwiftLintu v takovém
/// kódu nejsou naše práce, takže se zahazují.
pub fn is_vendor_path(file: &str) -> bool {
    file.split(['/', '\\']).any(is_skipped_dir)
        || GENERATED_SUFFIXES.iter().any(|s| file.ends_with(s))
}

/// Říká hlavička souboru (prvních 10 řádků), že je vygenerovaný?
pub fn has_generated_header(text: &str) -> bool {
    text.lines().take(10).any(|l| {
        let l = l.to_lowercase();
        GENERATED_MARKERS.iter().any(|m| l.contains(m))
    })
}

/// Soubor, jehož nálezy SwiftLintu se nepočítají: cizí kód nebo vygenerovaný soubor.
pub fn is_not_our_code(file: &str) -> bool {
    is_vendor_path(file)
        || fs::read(file)
            .map(|b| has_generated_header(&String::from_utf8_lossy(&b[..b.len().min(2048)])))
            .unwrap_or(false)
}

/// Složky s cizím nebo vygenerovaným kódem pod `dir` (do hloubky 4).
pub fn vendor_dirs(dir: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        let mut entries: Vec<PathBuf> = rd
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .collect();
        entries.sort();
        for p in entries {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            if is_skipped_dir(name) {
                out.push(p);
            } else if depth > 0 && !name.starts_with('.') && !name.ends_with(".xcodeproj") {
                walk(&p, depth - 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, 4, &mut out);
    out
}

/// Výchozí konfigurace SwiftLintu pro projekt bez vlastního `.swiftlint.yml`:
/// jen vynechá složky s cizím kódem (absolutní cesty v YAML s apostrofy, bez escapování).
pub fn swiftlint_default_config(excluded: &[PathBuf]) -> String {
    let mut yml =
        String::from("# Vygeneroval vitals: projekt nemá vlastní .swiftlint.yml.\nexcluded:\n");
    for p in excluded {
        yml.push_str(&format!(
            "  - '{}'\n",
            p.display().to_string().replace('\'', "''")
        ));
    }
    yml
}

fn modified(p: &Path) -> SystemTime {
    fs::metadata(p)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default()
}

/// Relativní cestu z reportu (ktlint) převede na absolutní vůči modulu nebo kořeni.
fn absolutize(root: &Path, module_dir: &Path, file: Option<String>) -> Option<String> {
    let f = file?;
    let p = Path::new(&f);
    if p.is_absolute() || f.starts_with('/') {
        return Some(f);
    }
    for base in [root.join(module_dir), root.to_path_buf()] {
        let candidate = base.join(p);
        if candidate.exists() {
            return Some(candidate.display().to_string());
        }
    }
    Some(f)
}

/// Report, ze kterého se nálezy přečetly (HTML verze je pro člověka nejčitelnější).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportFile {
    pub tool: LintTool,
    pub path: PathBuf,
}

/// Přečte reporty linterů z `build/reports` modulů. Vrací nálezy bez duplicit
/// (Android Lint s `checkDependencies` hlásí stejný nález z víc modulů) a cesty k HTML reportům.
pub fn collect_reports(
    root: &Path,
    runs: &[ToolRun],
    fix: bool,
) -> (Vec<LintIssue>, Vec<ReportFile>) {
    let mut issues = BTreeSet::new();
    let mut html = Vec::new();
    for run in runs {
        for dir in &run.module_dirs {
            let reports = root.join(dir).join("build/reports");
            let mut found: Vec<LintIssue> = Vec::new();
            match run.tool {
                LintTool::AndroidLint => {
                    // Nejnovější XML report (lint běží pro výchozí variantu, starší reporty
                    // jiných variant můžou ve složce zůstat).
                    let newest = files_in(&reports)
                        .into_iter()
                        .filter(|p| {
                            let n = p.file_name().unwrap_or_default().to_string_lossy();
                            n.starts_with("lint-results") && n.ends_with(".xml")
                        })
                        .max_by_key(|p| modified(p));
                    if let Some(xml) = newest {
                        if let Ok(text) = fs::read_to_string(&xml) {
                            found.extend(parse_android_lint_xml(&text));
                        }
                        let h = xml.with_extension("html");
                        if h.is_file() {
                            html.push(ReportFile {
                                tool: run.tool,
                                path: h,
                            });
                        }
                    }
                }
                LintTool::Detekt => {
                    let d = reports.join("detekt");
                    if let Ok(text) = fs::read_to_string(d.join("detekt.xml")) {
                        found.extend(parse_checkstyle_xml(&text, LintTool::Detekt));
                    }
                    if d.join("detekt.html").is_file() {
                        html.push(ReportFile {
                            tool: run.tool,
                            path: d.join("detekt.html"),
                        });
                    }
                }
                LintTool::Ktlint => {
                    // Jedna podsložka na task (`ktlintCommonMainSourceSetCheck`).
                    let suffix = if fix { "Format" } else { "Check" };
                    for task_dir in files_in(&reports.join("ktlint")) {
                        let name = task_dir
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        if !task_dir.is_dir() || !name.ends_with(suffix) {
                            continue;
                        }
                        for f in files_in(&task_dir) {
                            let Ok(text) = fs::read_to_string(&f) else {
                                continue;
                            };
                            match f.extension().and_then(|e| e.to_str()) {
                                Some("txt") => found.extend(parse_ktlint_plain(&text)),
                                Some("xml") => {
                                    found.extend(parse_checkstyle_xml(&text, LintTool::Ktlint))
                                }
                                _ => {}
                            }
                        }
                    }
                }
                // Spotless reporty nepíše, výsledek je jen úspěch/neúspěch tasku.
                LintTool::Spotless | LintTool::SwiftLint => {}
            }
            for mut issue in found {
                issue.file = absolutize(root, dir, issue.file.take());
                issues.insert(issue);
            }
        }
    }
    (issues.into_iter().collect(), html)
}

#[cfg(test)]
mod tests {
    #[test]
    fn vendor_paths_are_skipped() {
        assert!(super::is_vendor_path(
            "/p/iosApp/Pods/Alamofire/Source/AF.swift"
        ));
        assert!(super::is_vendor_path(
            "iosApp\\Carthage\\Checkouts\\X.swift"
        ));
        assert!(!super::is_vendor_path("/p/iosApp/iosApp/ContentView.swift"));
        assert!(!super::is_vendor_path("/p/iosApp/PodsHelper.swift"));
        assert!(super::is_vendor_path("/p/iosApp/Generated/Schema.swift"));
        assert!(super::is_vendor_path("/p/iosApp/API/Queries.graphql.swift"));
        assert!(super::is_vendor_path("/p/iosApp/Assets.generated.swift"));
    }

    #[test]
    fn generated_header_is_detected() {
        assert!(super::has_generated_header(
            "// @generated\n// This file was automatically generated and should not be edited.\n"
        ));
        assert!(super::has_generated_header(
            "// swiftlint:disable all\n// Generated using SwiftGen\n"
        ));
        assert!(!super::has_generated_header(
            "import SwiftUI\n\nstruct ContentView: View {}\n"
        ));
    }

    #[test]
    fn default_swiftlint_config_excludes_vendor_dirs() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Pods/Alamofire")).unwrap();
        std::fs::create_dir_all(dir.path().join("iosApp/Sources")).unwrap();
        std::fs::create_dir_all(dir.path().join("iosApp/build")).unwrap();
        let dirs = super::vendor_dirs(dir.path());
        assert_eq!(
            dirs,
            [dir.path().join("Pods"), dir.path().join("iosApp/build")]
        );
        let yml = super::swiftlint_default_config(&dirs);
        assert!(yml.contains("excluded:\n"));
        assert!(yml.contains(&format!("  - '{}'", dir.path().join("Pods").display())));
    }

    use super::*;

    fn fixture(name: &str) -> Project {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(name);
        Project::load(&p).unwrap()
    }

    #[test]
    fn plan_per_platform() {
        let p = fixture("no-ui");
        let android = plan_lint(&p, LintScope::Android, false, None);
        assert_eq!(android.gradle_tasks, [":shared:lint", ":androidApp:lint"]);
        assert!(android.swiftlint.is_none());
        assert!(android
            .skipped
            .iter()
            .all(|(t, _)| *t != LintTool::SwiftLint));

        let ios = plan_lint(&p, LintScope::Ios, false, Some("/bin/swiftlint".into()));
        assert!(ios.gradle_tasks.is_empty());
        let sl = ios.swiftlint.unwrap();
        assert_eq!(sl.dirs, [p.root.join("iosApp")]);

        let ios_missing = plan_lint(&p, LintScope::Ios, false, None);
        assert!(ios_missing.is_empty());
        assert!(ios_missing
            .skipped
            .iter()
            .any(|(t, _)| *t == LintTool::SwiftLint));

        let all = plan_lint(&p, LintScope::All, true, Some("/bin/swiftlint".into()));
        assert_eq!(all.gradle_tasks, [":shared:lintFix", ":androidApp:lintFix"]);
        assert!(all.swiftlint.is_some());
    }

    #[test]
    fn ios_only_project_lints_only_swift() {
        let p = fixture("ios-only");
        let all = plan_lint(&p, LintScope::All, false, Some("/bin/swiftlint".into()));
        assert!(all.gradle_tasks.is_empty());
        assert!(all.skipped.is_empty(), "{:?}", all.skipped);
        assert_eq!(all.swiftlint.unwrap().dirs, std::slice::from_ref(&p.root));

        let android = plan_lint(&p, LintScope::Android, false, Some("/bin/swiftlint".into()));
        assert!(android.is_empty());
        assert!(android.skipped[0].1.contains("nemá Android část"));
    }

    #[test]
    fn android_only_project_lints_only_android() {
        let p = fixture("android-only");
        let all = plan_lint(&p, LintScope::All, false, Some("/bin/swiftlint".into()));
        assert_eq!(all.gradle_tasks, [":app:lint", ":core:lint"]);
        assert!(all.swiftlint.is_none());
        assert!(all.skipped.iter().all(|(t, _)| *t != LintTool::SwiftLint));

        let ios = plan_lint(&p, LintScope::Ios, false, Some("/bin/swiftlint".into()));
        assert!(ios.is_empty());
        assert_eq!(ios.skipped.len(), 1);
        assert!(
            ios.skipped[0].1.contains("nemá iOS část"),
            "{:?}",
            ios.skipped
        );
    }

    #[test]
    fn parses_android_lint_xml() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<issues format="6" by="lint 8.7.0">
    <issue
        id="UnusedResources"
        severity="Warning"
        message="The resource `R.string.unused` appears to be unused"
        category="Performance">
        <location
            file="/proj/androidApp/src/main/res/values/strings.xml"
            line="3"
            column="13"/>
    </issue>
    <issue
        id="MissingPermission"
        severity="Error"
        message="Call requires permission &quot;android.permission.CAMERA&quot;&#xA;which may be rejected">
        <location file="/proj/androidApp/src/main/kotlin/Cam.kt" line="10" column="5"/>
        <location file="/proj/androidApp/src/main/kotlin/Other.kt" line="1"/>
    </issue>
</issues>"#;
        let issues = parse_android_lint_xml(xml);
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].rule.as_deref(), Some("UnusedResources"));
        assert_eq!(issues[0].line, Some(3));
        assert_eq!(issues[1].severity, DiagnosticSeverity::Error);
        assert_eq!(
            issues[1].message,
            "Call requires permission \"android.permission.CAMERA\" which may be rejected"
        );
        assert_eq!(
            issues[1].file.as_deref(),
            Some("/proj/androidApp/src/main/kotlin/Cam.kt")
        );
    }

    #[test]
    fn parses_checkstyle_and_ktlint() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<checkstyle version="4.3">
<file name="/proj/shared/src/commonMain/kotlin/Repo.kt">
	<error line="12" column="5" severity="warning" message="The function load is too long (65). The maximum length is 60." source="detekt.LongMethod" />
</file>
</checkstyle>"#;
        let d = parse_checkstyle_xml(xml, LintTool::Detekt);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].rule.as_deref(), Some("LongMethod"));
        assert_eq!(d[0].line, Some(12));
        assert_eq!(d[0].severity, DiagnosticSeverity::Warning);

        let k = parse_ktlint_plain(
            "src/commonMain/kotlin/Repo.kt:3:1 Wildcard import (standard:no-wildcard-imports)\nC:\\p\\A.kt:1:2 Missing newline\n\nSummary error count\n",
        );
        assert_eq!(k.len(), 2);
        assert_eq!(k[0].rule.as_deref(), Some("standard:no-wildcard-imports"));
        assert_eq!(k[0].message, "Wildcard import");
        assert_eq!(k[1].file.as_deref(), Some("C:\\p\\A.kt"));
        assert_eq!(k[1].rule, None);
    }

    #[test]
    fn swiftlint_rule_from_message() {
        let d = crate::output::parse_diagnostic(
            "/p/iosApp/ContentView.swift:4:1: warning: Trailing Whitespace Violation: Lines should not have trailing whitespace (trailing_whitespace)",
        )
        .unwrap();
        let i = swiftlint_issue(&d);
        assert_eq!(i.rule.as_deref(), Some("trailing_whitespace"));
        assert_eq!(i.line, Some(4));
        assert!(i.message.starts_with("Trailing Whitespace Violation"));
    }

    #[test]
    fn collects_reports_and_dedupes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let xml = r#"<issues><issue id="X" severity="Error" message="m"><location file="/a/B.kt" line="1"/></issue></issues>"#;
        for m in ["app", "lib"] {
            fs::create_dir_all(root.join(m).join("build/reports")).unwrap();
            fs::write(
                root.join(m).join("build/reports/lint-results-debug.xml"),
                xml,
            )
            .unwrap();
        }
        fs::write(root.join("app/build/reports/lint-results-debug.html"), "").unwrap();
        let ktl = root.join("lib/build/reports/ktlint/ktlintMainSourceSetCheck");
        fs::create_dir_all(&ktl).unwrap();
        fs::create_dir_all(root.join("lib/src")).unwrap();
        fs::write(root.join("lib/src/A.kt"), "").unwrap();
        fs::write(ktl.join("x.txt"), "src/A.kt:1:1 Bad (standard:x)\n").unwrap();
        let runs = vec![
            ToolRun {
                tool: LintTool::AndroidLint,
                module_dirs: vec!["app".into(), "lib".into()],
            },
            ToolRun {
                tool: LintTool::Ktlint,
                module_dirs: vec!["lib".into()],
            },
        ];
        let (issues, html) = collect_reports(root, &runs, false);
        assert_eq!(issues.len(), 2, "{issues:?}");
        assert_eq!(html.len(), 1);
        let k = issues.iter().find(|i| i.tool == LintTool::Ktlint).unwrap();
        assert_eq!(
            k.file.as_deref(),
            Some(
                root.join("lib")
                    .join("src/A.kt")
                    .display()
                    .to_string()
                    .as_str()
            )
        );
        // Ve fix režimu se čtou jen reporty ktlintFormat.
        let (issues, _) = collect_reports(root, &runs[1..], true);
        assert!(issues.is_empty());
    }
}
