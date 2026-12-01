//! Automatické opravy nálezů (`vitals check --fix`).
//!
//! Opravují se jen věci, u kterých je jedna správná a bezpečná úprava textu: chybějící nebo
//! zastaralé vlastnosti v gradle.properties, jcenter(), sjednocení verzí, bitcode, .gitignore
//! a podobně. Opravy se nejdřív sestaví v paměti ([`FixPlan`]), CLI je ukáže a teprve po
//! potvrzení zapíše na disk ([`FixPlan::write`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::finding::Finding;
use crate::gradle::properties::xmx_megabytes;
use crate::gradle::DependencyNotation;
use crate::project::{
    Project, COMPOSE_COMPILER_PLUGIN, KMP_PLUGIN, KOTLIN_ANDROID_PLUGIN, KOTLIN_JVM_PLUGIN,
};
use crate::version::Version;

/// Jedna provedená úprava.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub rule: String,
    /// Relativní cesta (s `/`).
    pub file: String,
    pub description: String,
}

/// Nález, který jde opravit, ale Vitals ho schválně neopravil (s důvodem).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Skipped {
    pub rule: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
struct FileState {
    original: Option<String>,
    current: String,
}

/// Opravy připravené v paměti.
#[derive(Debug, Clone, Default)]
pub struct FixPlan {
    root: PathBuf,
    files: BTreeMap<PathBuf, FileState>,
    pub changes: Vec<Change>,
    pub skipped: Vec<Skipped>,
}

/// Pravidla, která `--fix` umí opravit.
pub const FIXABLE_RULES: &[&str] = &[
    "BUILD-005",
    "BUILD-008",
    "BUILD-011",
    "BUILD-012",
    "BUILD-013",
    "BUILD-017",
    "BUILD-019",
    "DEPS-007",
    "IOS-009",
    "IOS-013",
    "UI-001",
];

pub fn is_fixable(rule: &str) -> bool {
    FIXABLE_RULES.contains(&rule)
}

/// Diff jednoho souboru pro výpis.
#[derive(Debug, Clone, Serialize)]
pub struct FileDiff {
    pub file: String,
    pub created: bool,
    /// Řádky s prefixem `-`, `+` nebo ` ` (kontext).
    pub lines: Vec<String>,
}

impl FixPlan {
    /// Sestaví opravy pro nálezy z `findings` (jen pravidla z [`FIXABLE_RULES`]).
    pub fn build(project: &Project, findings: &[Finding]) -> FixPlan {
        let mut plan = FixPlan {
            root: project.root.clone(),
            ..FixPlan::default()
        };
        let rules: BTreeSet<&str> = findings.iter().map(|f| f.rule.as_str()).collect();
        for rule in rules {
            match rule {
                "BUILD-005" => compose_compiler_version(&mut plan, project),
                "BUILD-008" => android_target(&mut plan, project),
                "BUILD-011" => gradle_memory(&mut plan, project),
                "BUILD-012" => speed_flags(&mut plan, project),
                "BUILD-013" => native_cache(&mut plan, project),
                "BUILD-017" => deprecated_properties(&mut plan, project),
                "BUILD-019" => jcenter(&mut plan, project),
                "DEPS-007" => conflicting_versions(&mut plan, project),
                "IOS-009" => bitcode(&mut plan, project),
                "IOS-013" => gitignore(&mut plan, project),
                "UI-001" => frame_duration(&mut plan, project),
                _ => {}
            }
        }
        plan
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Prázdný plán pro jiné úpravy než `check --fix` (např. `vitals deps --update`).
    pub fn new(root: impl Into<PathBuf>) -> FixPlan {
        FixPlan {
            root: root.into(),
            ..FixPlan::default()
        }
    }

    /// Aktuální text souboru (s už naplánovanými úpravami).
    pub fn read(&mut self, rel: &Path) -> Option<String> {
        if let Some(s) = self.files.get(rel) {
            return Some(s.current.clone());
        }
        let text = std::fs::read_to_string(self.root.join(rel)).ok()?;
        self.files.insert(
            rel.to_path_buf(),
            FileState {
                original: Some(text.clone()),
                current: text.clone(),
            },
        );
        Some(text)
    }

    pub fn set(&mut self, rel: &Path, text: String, rule: &str, description: impl Into<String>) {
        match self.files.get_mut(rel) {
            Some(s) => s.current = text,
            None => {
                let original = std::fs::read_to_string(self.root.join(rel)).ok();
                self.files.insert(
                    rel.to_path_buf(),
                    FileState {
                        original,
                        current: text,
                    },
                );
            }
        }
        self.changes.push(Change {
            rule: rule.to_string(),
            file: rel.to_string_lossy().replace('\\', "/"),
            description: description.into(),
        });
    }

    pub fn skip(&mut self, rule: &str, reason: impl Into<String>) {
        self.skipped.push(Skipped {
            rule: rule.to_string(),
            reason: reason.into(),
        });
    }

    /// Upraví soubor funkcí `f`. Když se text nezmění, nic se nezapíše.
    pub fn edit(
        &mut self,
        rel: &Path,
        rule: &str,
        description: impl Into<String>,
        f: impl FnOnce(&str) -> Option<String>,
    ) -> bool {
        let Some(text) = self.read(rel) else {
            return false;
        };
        match f(&text) {
            Some(new) if new != text => {
                self.set(rel, new, rule, description);
                true
            }
            _ => false,
        }
    }

    /// Změněné soubory jako diff (jen změněné řádky a jeden řádek kontextu).
    pub fn diffs(&self) -> Vec<FileDiff> {
        self.files
            .iter()
            .filter(|(_, s)| s.original.as_deref() != Some(s.current.as_str()))
            .map(|(path, s)| FileDiff {
                file: path.to_string_lossy().replace('\\', "/"),
                created: s.original.is_none(),
                lines: line_diff(s.original.as_deref().unwrap_or(""), &s.current),
            })
            .collect()
    }

    /// Zapíše změněné soubory. Vrátí jejich relativní cesty.
    pub fn write(&self) -> std::io::Result<Vec<PathBuf>> {
        let mut written = Vec::new();
        for (rel, s) in &self.files {
            if s.original.as_deref() == Some(s.current.as_str()) {
                continue;
            }
            let abs = self.root.join(rel);
            if let Some(parent) = abs.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&abs, &s.current)?;
            written.push(rel.clone());
        }
        Ok(written)
    }
}

/// Jednoduchý řádkový diff (LCS). Soubory, které Vitals opravuje, jsou malé.
fn line_diff(old: &str, new: &str) -> Vec<String> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    // pbxproj může mít desítky tisíc řádků: společný začátek a konec vynech předem.
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (am, bm) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);
    let mut ops: Vec<(char, &str)> = Vec::new();
    if am.len() * bm.len() > 4_000_000 {
        ops.extend(am.iter().map(|l| ('-', *l)));
        ops.extend(bm.iter().map(|l| ('+', *l)));
    } else {
        let (n, m) = (am.len(), bm.len());
        let mut lcs = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i][j] = if am[i] == bm[j] {
                    lcs[i + 1][j + 1] + 1
                } else {
                    lcs[i + 1][j].max(lcs[i][j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && am[i] == bm[j] {
                ops.push((' ', am[i]));
                i += 1;
                j += 1;
            } else if i < n && (j == m || lcs[i + 1][j] >= lcs[i][j + 1]) {
                ops.push(('-', am[i]));
                i += 1;
            } else {
                ops.push(('+', bm[j]));
                j += 1;
            }
        }
    }
    // Kontext: řádek před a za změněným blokem.
    let mut full: Vec<(char, &str)> = Vec::new();
    if prefix > 0 {
        full.push((' ', a[prefix - 1]));
    }
    full.extend(ops);
    if suffix > 0 {
        full.push((' ', a[a.len() - suffix]));
    }
    let keep: Vec<bool> = (0..full.len())
        .map(|i| {
            full[i].0 != ' '
                || (i > 0 && full[i - 1].0 != ' ')
                || (i + 1 < full.len() && full[i + 1].0 != ' ')
        })
        .collect();
    let mut out = Vec::new();
    let mut gap = false;
    for (i, (op, line)) in full.iter().enumerate() {
        if keep[i] {
            if gap && !out.is_empty() {
                out.push("  …".to_string());
            }
            gap = false;
            out.push(format!("{op} {line}"));
        } else {
            gap = true;
        }
    }
    out
}

/// Konec řádku, který soubor používá (Windows `\r\n` se zachová).
fn newline(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// Přidá řádky na konec textu (s ohledem na chybějící konec řádku).
fn append_lines(text: &str, lines: &[String]) -> String {
    let nl = newline(text);
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(nl);
    }
    for l in lines {
        out.push_str(l);
        out.push_str(nl);
    }
    out
}

/// Odstraní řádky (číslované od 1).
fn remove_lines(text: &str, remove: &BTreeSet<u32>) -> String {
    text.split_inclusive('\n')
        .enumerate()
        .filter(|(i, _)| !remove.contains(&(*i as u32 + 1)))
        .map(|(_, l)| l)
        .collect()
}

/// Nahradí obsah jednoho řádku (číslovaného od 1) funkcí `f`.
pub fn map_line(text: &str, line: u32, f: impl FnOnce(&str) -> String) -> String {
    let mut f = Some(f);
    text.split_inclusive('\n')
        .enumerate()
        .map(|(i, l)| {
            if i as u32 + 1 != line {
                return l.to_string();
            }
            let (body, end) = split_line_ending(l);
            format!("{}{end}", (f.take().unwrap())(body))
        })
        .collect()
}

fn split_line_ending(l: &str) -> (&str, &str) {
    if let Some(b) = l.strip_suffix("\r\n") {
        (b, "\r\n")
    } else if let Some(b) = l.strip_suffix('\n') {
        (b, "\n")
    } else {
        (l, "")
    }
}

/// Čísla řádků (od 1) se zadaným klíčem v `.properties` (bez komentářů).
fn property_lines(text: &str, key: impl Fn(&str) -> bool) -> BTreeSet<u32> {
    text.lines()
        .enumerate()
        .filter(|(_, l)| {
            let t = l.trim_start();
            if t.starts_with('#') || t.starts_with('!') {
                return false;
            }
            let k = t.split(['=', ':']).next().unwrap_or("").trim();
            key(k)
        })
        .map(|(i, _)| i as u32 + 1)
        .collect()
}

fn gradle_properties_path(p: &Project) -> PathBuf {
    p.gradle_properties
        .as_ref()
        .map(|g| g.path.clone())
        .unwrap_or_else(|| PathBuf::from("gradle.properties"))
}

fn gradle_memory(plan: &mut FixPlan, p: &Project) {
    let rule = "BUILD-011";
    let gb = if crate::rules::build::has_native_targets(p) {
        4
    } else {
        2
    };
    let path = gradle_properties_path(p);
    let text = plan.read(&path).unwrap_or_default();
    let lines = property_lines(&text, |k| k == "org.gradle.jvmargs");
    if let Some(&line) = lines.iter().last() {
        let current = p
            .gradle_properties
            .as_ref()
            .and_then(|g| g.value.get("org.gradle.jvmargs"))
            .unwrap_or("");
        if current.ends_with('\\')
            || text
                .lines()
                .nth(line as usize - 1)
                .is_some_and(|l| l.trim_end().ends_with('\\'))
        {
            plan.skip(
                rule,
                "org.gradle.jvmargs je na více řádcích, uprav -Xmx ručně.",
            );
            return;
        }
        if xmx_megabytes(current).is_some_and(|mb| mb >= gb * 1024) {
            return;
        }
        static XMX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-Xmx\S+").unwrap());
        let new = map_line(&text, line, |l| {
            if XMX.is_match(l) {
                XMX.replace(l, format!("-Xmx{gb}g")).into_owned()
            } else {
                format!("{} -Xmx{gb}g", l.trim_end())
            }
        });
        plan.set(
            &path,
            new,
            rule,
            format!("org.gradle.jvmargs: halda Gradle daemonu na {gb} GB"),
        );
    } else {
        let new = append_lines(
            &text,
            &[format!(
                "org.gradle.jvmargs=-Xmx{gb}g -Dfile.encoding=UTF-8"
            )],
        );
        plan.set(
            &path,
            new,
            rule,
            format!("přidáno org.gradle.jvmargs=-Xmx{gb}g -Dfile.encoding=UTF-8"),
        );
    }
}

fn speed_flags(plan: &mut FixPlan, p: &Project) {
    let rule = "BUILD-012";
    let props = p.gradle_properties.as_ref().map(|g| &g.value);
    let mut add = Vec::new();
    for key in [
        "org.gradle.caching",
        "org.gradle.parallel",
        "org.gradle.configuration-cache",
    ] {
        let legacy = key == "org.gradle.configuration-cache"
            && props.and_then(|pr| pr.get_bool("org.gradle.unsafe.configuration-cache"))
                == Some(true);
        match props.and_then(|pr| pr.get_bool(key)) {
            Some(true) => {}
            _ if legacy => {}
            Some(false) => plan.skip(
                rule,
                format!("{key}=false je vypnuté ručně, Vitals ho nepřepíná (nejspíš to má důvod)."),
            ),
            None => add.push(format!("{key}=true")),
        }
    }
    if add.is_empty() {
        return;
    }
    let path = gradle_properties_path(p);
    let text = plan.read(&path).unwrap_or_default();
    let desc = format!("přidáno {}", add.join(", "));
    plan.set(&path, append_lines(&text, &add), rule, desc);
}

fn native_cache(plan: &mut FixPlan, p: &Project) {
    let rule = "BUILD-013";
    let path = gradle_properties_path(p);
    let Some(props) = p.gradle_properties.as_ref().map(|g| &g.value) else {
        return;
    };
    let keys: Vec<String> = props
        .keys()
        .filter(|k| {
            (*k == "kotlin.native.cacheKind" || k.starts_with("kotlin.native.cacheKind."))
                && props.get(k) == Some("none")
        })
        .map(str::to_string)
        .collect();
    if keys.is_empty() {
        return;
    }
    let desc = format!(
        "smazáno {}",
        keys.iter()
            .map(|k| format!("{k}=none"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    plan.edit(&path, rule, desc, |text| {
        Some(remove_lines(
            text,
            &property_lines(text, |k| keys.iter().any(|x| x == k)),
        ))
    });
}

/// Zastaralé vlastnosti, které jde bez náhrady smazat.
const DEPRECATED_PROPERTIES: &[&str] = &[
    "kotlin.mpp.enableGranularSourceSetsMetadata",
    "kotlin.native.enableDependencyPropagation",
    "kotlin.mpp.enableCompatibilityMetadataVariant",
    "kotlin.mpp.androidSourceSetLayoutVersion",
    "kotlin.mpp.enableCInteropCommonization",
    "kotlin.mpp.hierarchicalStructureSupport",
    "kotlin.native.binary.memoryModel",
    "kotlin.mpp.stability.nowarn",
];

fn deprecated_properties(plan: &mut FixPlan, p: &Project) {
    let rule = "BUILD-017";
    let Some(props) = p.gradle_properties.as_ref().map(|g| &g.value) else {
        return;
    };
    let path = gradle_properties_path(p);
    let mut keys: Vec<&str> = DEPRECATED_PROPERTIES
        .iter()
        .copied()
        .filter(|k| props.get(k).is_some())
        .collect();
    match props.get_bool("android.enableJetifier") {
        Some(true) => plan.skip(
            rule,
            "android.enableJetifier=true nechávám: bez Jetifieru spadne build, pokud nějaká knihovna ještě používá support library. Až ověříš, že ho žádná závislost nepotřebuje, smaž ho ručně.",
        ),
        Some(false) => keys.push("android.enableJetifier"),
        None => {}
    }
    if keys.is_empty() {
        return;
    }
    let desc = format!("smazány zastaralé vlastnosti: {}", keys.join(", "));
    plan.edit(&path, rule, desc, |text| {
        Some(remove_lines(
            text,
            &property_lines(text, |k| keys.contains(&k)),
        ))
    });
}

static JCENTER_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*jcenter\s*\(\s*\)\s*(//.*)?$").unwrap());
static JCENTER_CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bjcenter\s*\(\s*\)").unwrap());
static MAVEN_CENTRAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bmavenCentral\s*\(\s*\)").unwrap());

fn jcenter(plan: &mut FixPlan, p: &Project) {
    let rule = "BUILD-019";
    let mut files: Vec<PathBuf> = Vec::new();
    if let Some(s) = &p.settings {
        files.push(s.path.clone());
    }
    files.extend(p.modules.iter().filter_map(|m| m.build_file.clone()));
    files.sort();
    files.dedup();
    for file in files {
        let Some(text) = plan.read(&file) else {
            continue;
        };
        if !JCENTER_CALL.is_match(&text) {
            continue;
        }
        let code = crate::gradle::buildscript::strip_comments(&text);
        let has_central = MAVEN_CENTRAL.is_match(&code);
        let mut out = String::new();
        let mut removed = 0;
        let mut replaced = 0;
        let mut odd = false;
        for l in text.split_inclusive('\n') {
            let (body, _) = split_line_ending(l);
            if JCENTER_LINE.is_match(body) {
                if has_central {
                    removed += 1;
                    continue;
                }
                out.push_str(&JCENTER_CALL.replace(l, "mavenCentral()"));
                replaced += 1;
            } else {
                if JCENTER_CALL.is_match(body) && !body.trim_start().starts_with("//") {
                    odd = true;
                }
                out.push_str(l);
            }
        }
        if odd {
            plan.skip(
                rule,
                format!(
                    "{}: jcenter() není na samostatném řádku, uprav ho ručně.",
                    file.display()
                ),
            );
        }
        if removed + replaced > 0 {
            let desc = if replaced > 0 {
                "jcenter() nahrazen mavenCentral()".to_string()
            } else {
                "smazán jcenter() (mavenCentral() už tam je)".to_string()
            };
            plan.set(&file, out, rule, desc);
        }
    }
}

static TARGET_ANDROID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bandroid(\s*[({])").unwrap());

fn android_target(plan: &mut FixPlan, p: &Project) {
    let rule = "BUILD-008";
    for m in p.multiplatform_modules() {
        let (Some(s), Some(b)) = (&m.script, &m.build_file) else {
            continue;
        };
        for t in s.targets.iter().filter(|t| t.kind == "android") {
            let line = t.line;
            plan.edit(
                b,
                rule,
                format!("{}: android() → androidTarget()", m.display_name()),
                |text| {
                    let mut hit = false;
                    let new = map_line(text, line, |l| {
                        hit = TARGET_ANDROID.is_match(l);
                        TARGET_ANDROID.replace(l, "androidTarget$1").into_owned()
                    });
                    hit.then_some(new)
                },
            );
        }
    }
}

static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""[^"]*""#).unwrap());
static VERSION_FIELD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"version(?:\.ref)?\s*=\s*"[^"]*""#).unwrap());

/// Klíč v `[versions]`, ze kterého bere verzi Kotlin plugin.
fn kotlin_version_ref(c: &crate::gradle::VersionCatalog) -> Option<String> {
    for id in [KMP_PLUGIN, KOTLIN_ANDROID_PLUGIN, KOTLIN_JVM_PLUGIN] {
        if let Some(r) = c
            .plugins
            .values()
            .find(|pl| pl.id == id)
            .and_then(|pl| pl.version_ref.clone())
        {
            return Some(r);
        }
    }
    c.versions
        .contains_key("kotlin")
        .then(|| "kotlin".to_string())
}

fn compose_compiler_version(plan: &mut FixPlan, p: &Project) {
    let rule = "BUILD-005";
    let Some(c) = &p.catalog else {
        plan.skip(
            rule,
            "Compose compiler plugin není ve version catalogu, nastav mu verzi Kotlinu ručně.",
        );
        return;
    };
    let Some((alias, _)) = c
        .value
        .plugins
        .iter()
        .find(|(_, pl)| pl.id == COMPOSE_COMPILER_PLUGIN)
    else {
        plan.skip(
            rule,
            "Compose compiler plugin není ve version catalogu, nastav mu verzi Kotlinu ručně.",
        );
        return;
    };
    let Some(line) = c.value.lines.get(&format!("plugins.{alias}")).copied() else {
        return;
    };
    let replacement = match kotlin_version_ref(&c.value) {
        Some(r) => format!("version.ref = \"{r}\""),
        None => match p.kotlin_version() {
            Some(v) => format!("version = \"{v}\""),
            None => return,
        },
    };
    let path = c.path.clone();
    let ok = plan.edit(
        &path,
        rule,
        format!("plugin {alias}: {replacement} (stejná verze jako Kotlin)"),
        |text| {
            let mut hit = false;
            let new = map_line(text, line, |l| {
                hit = VERSION_FIELD.is_match(l);
                VERSION_FIELD.replace(l, replacement.as_str()).into_owned()
            });
            hit.then_some(new)
        },
    );
    if !ok {
        plan.skip(
            rule,
            format!("plugin {alias} v catalogu nemá verzi na jednom řádku, uprav ji ručně."),
        );
    }
}

fn conflicting_versions(plan: &mut FixPlan, p: &Project) {
    let rule = "DEPS-007";
    // Kde je která verze zapsaná: přímo v build skriptu, nebo v catalogu.
    #[derive(Clone)]
    enum Site {
        Script {
            file: PathBuf,
            line: u32,
            raw: String,
        },
        CatalogInline {
            alias: String,
            raw: String,
        },
        CatalogRef {
            alias: String,
            key: String,
        },
    }
    let catalog = p.catalog.as_ref();
    let mut uses: BTreeMap<String, Vec<(Version, Site)>> = BTreeMap::new();
    for m in &p.modules {
        let (Some(s), Some(b)) = (&m.script, &m.build_file) else {
            continue;
        };
        for d in &s.dependencies {
            match &d.notation {
                DependencyNotation::Coordinates {
                    group,
                    name,
                    version: Some(v),
                } => {
                    if let Some(ver) = Version::parse(v) {
                        uses.entry(format!("{group}:{name}")).or_default().push((
                            ver,
                            Site::Script {
                                file: b.clone(),
                                line: d.line,
                                raw: v.clone(),
                            },
                        ));
                    }
                }
                DependencyNotation::Catalog { accessor } => {
                    let Some(c) = catalog else { continue };
                    let Some((alias, lib)) = c.value.library_by_accessor(accessor) else {
                        continue;
                    };
                    let Some(ver) = c.value.library_version(lib) else {
                        continue;
                    };
                    let site = match (&lib.version, &lib.version_ref) {
                        (_, Some(key)) => Site::CatalogRef {
                            alias: alias.to_string(),
                            key: key.clone(),
                        },
                        (Some(raw), None) => Site::CatalogInline {
                            alias: alias.to_string(),
                            raw: raw.clone(),
                        },
                        _ => continue,
                    };
                    uses.entry(lib.coordinates()).or_default().push((ver, site));
                }
                _ => {}
            }
        }
    }
    for (coords, list) in uses {
        let Some(highest) = list.iter().map(|(v, _)| v.clone()).max() else {
            continue;
        };
        if list.iter().all(|(v, _)| *v == highest) {
            continue;
        }
        // Klíč v [versions], který už nejvyšší verzi drží (pro version.ref).
        let highest_key = list.iter().find_map(|(v, s)| match s {
            Site::CatalogRef { key, .. } if *v == highest => Some(key.clone()),
            _ => None,
        });
        let mut done = BTreeSet::new();
        for (v, site) in list.iter().filter(|(v, _)| *v != highest) {
            let desc = format!("{coords}: {v} → {highest}");
            match site {
                Site::Script { file, line, raw } => {
                    let (raw, line) = (raw.clone(), *line);
                    let needle = format!("{coords}:{raw}");
                    let with = format!("{coords}:{highest}");
                    let ok = plan.edit(file, rule, desc, |text| {
                        let mut hit = false;
                        let new = map_line(text, line, |l| {
                            hit = l.contains(&needle);
                            l.replace(&needle, &with)
                        });
                        hit.then_some(new)
                    });
                    if !ok {
                        plan.skip(
                            rule,
                            format!("{coords} v {}: verzi uprav ručně.", file.display()),
                        );
                    }
                }
                Site::CatalogInline { alias, raw } => {
                    let Some(c) = catalog else { continue };
                    if !done.insert(alias.clone()) {
                        continue;
                    }
                    let Some(line) = c.value.lines.get(&format!("libraries.{alias}")).copied()
                    else {
                        continue;
                    };
                    let raw = raw.clone();
                    let highest_s = highest.to_string();
                    let key = highest_key.clone();
                    plan.edit(&c.path, rule, desc, |text| {
                        let mut hit = false;
                        let new = map_line(text, line, |l| match &key {
                            Some(k) if VERSION_FIELD.is_match(l) => {
                                hit = true;
                                VERSION_FIELD
                                    .replace(l, format!("version.ref = \"{k}\""))
                                    .into_owned()
                            }
                            _ => {
                                // `version = "1.0"` i zkrácené `"g:n:1.0"`.
                                let from = [format!("\"{raw}\""), format!(":{raw}\"")];
                                let to = [format!("\"{highest_s}\""), format!(":{highest_s}\"")];
                                for (f, t) in from.iter().zip(&to) {
                                    if l.contains(f.as_str()) {
                                        hit = true;
                                        return l.replacen(f.as_str(), t, 1);
                                    }
                                }
                                l.to_string()
                            }
                        });
                        hit.then_some(new)
                    });
                }
                Site::CatalogRef { alias, key } => {
                    let Some(c) = catalog else { continue };
                    if !done.insert(alias.clone()) {
                        continue;
                    }
                    match &highest_key {
                        Some(hk) => {
                            let Some(line) =
                                c.value.lines.get(&format!("libraries.{alias}")).copied()
                            else {
                                continue;
                            };
                            let to = format!("version.ref = \"{hk}\"");
                            plan.edit(&c.path, rule, desc, |text| {
                                let mut hit = false;
                                let new = map_line(text, line, |l| {
                                    hit = VERSION_FIELD.is_match(l);
                                    VERSION_FIELD.replace(l, to.as_str()).into_owned()
                                });
                                hit.then_some(new)
                            });
                        }
                        None => {
                            // Sdílený klíč by změnil i jiné knihovny, jen když ho používají.
                            let shared = c.value.libraries.iter().any(|(a, l)| {
                                a != alias
                                    && l.version_ref.as_deref() == Some(key.as_str())
                                    && l.coordinates() != coords
                            });
                            if shared {
                                plan.skip(rule, format!("{coords}: verze `{key}` v catalogu sdílí i jiné knihovny, zvyš ji ručně."));
                                continue;
                            }
                            let Some(line) = c.value.lines.get(&format!("versions.{key}")).copied()
                            else {
                                continue;
                            };
                            let to = format!("\"{highest}\"");
                            plan.edit(&c.path, rule, desc, |text| {
                                let mut hit = false;
                                let new = map_line(text, line, |l| {
                                    hit = QUOTED.is_match(l);
                                    QUOTED.replace(l, to.as_str()).into_owned()
                                });
                                hit.then_some(new)
                            });
                        }
                    }
                }
            }
        }
    }
}

static BITCODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"ENABLE_BITCODE = (?:YES|\x22YES\x22);").unwrap());

fn bitcode(plan: &mut FixPlan, p: &Project) {
    let rule = "IOS-009";
    for app in &p.ios_apps {
        let Some(path) = &app.pbxproj_path else {
            continue;
        };
        plan.edit(path, rule, "ENABLE_BITCODE = NO", |text| {
            Some(
                BITCODE
                    .replace_all(text, "ENABLE_BITCODE = NO;")
                    .into_owned(),
            )
        });
    }
}

fn gitignore(plan: &mut FixPlan, p: &Project) {
    let rule = "IOS-013";
    if p.ios_apps.is_empty() {
        return;
    }
    let path = PathBuf::from(".gitignore");
    let Some(text) = plan.read(&path) else {
        return;
    };
    let wanted = ["xcuserdata/", "*.xcuserstate", "DerivedData/"];
    let present: BTreeSet<&str> = text.lines().map(str::trim).collect();
    let add: Vec<String> = wanted
        .iter()
        .filter(|w| !present.contains(*w) && !(**w == "xcuserdata/" && text.contains("xcuserdata")))
        .map(|w| w.to_string())
        .collect();
    if add.is_empty() {
        return;
    }
    let mut lines = vec![String::new(), "# Xcode".to_string()];
    lines.extend(add.iter().cloned());
    let desc = format!("přidáno {}", add.join(", "));
    plan.set(&path, append_lines(&text, &lines), rule, desc);
}

/// Vloží klíč s `<true/>` před poslední `</dict>` v XML plistu.
fn insert_plist_true(text: &str, key: &str) -> Option<String> {
    if !text.trim_start().starts_with("<?xml") && !text.contains("<plist") {
        return None;
    }
    let end = text.rfind("</dict>")?;
    let line_start = text[..end].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let indent = &text[line_start..end];
    if !indent.chars().all(|c| c == ' ' || c == '\t') {
        return None;
    }
    let nl = newline(text);
    let mut out = text[..line_start].to_string();
    out.push_str(&format!(
        "{indent}\t<key>{key}</key>{nl}{indent}\t<true/>{nl}"
    ));
    out.push_str(&text[line_start..]);
    Some(out)
}

fn frame_duration(plan: &mut FixPlan, p: &Project) {
    let rule = "UI-001";
    for app in &p.ios_apps {
        let already = app.pbxproj.as_ref().is_some_and(|x| {
            x.setting_values("INFOPLIST_KEY_CADisableMinimumFrameDurationOnPhone")
                .any(|s| s.value.eq_ignore_ascii_case("YES"))
        });
        if already {
            continue;
        }
        let plists: Vec<&PathBuf> = app
            .info_plists
            .iter()
            .filter(|f| !f.to_string_lossy().contains("Tests"))
            .collect();
        let Some(plist) = plists.first() else {
            plan.skip(rule, "Aplikace nemá vlastní Info.plist, v Xcode přidej do Build Settings INFOPLIST_KEY_CADisableMinimumFrameDurationOnPhone = YES.");
            continue;
        };
        let ok = plan.edit(
            plist,
            rule,
            "přidáno CADisableMinimumFrameDurationOnPhone = true",
            |text| {
                if text.contains("CADisableMinimumFrameDurationOnPhone") {
                    return None;
                }
                insert_plist_true(text, "CADisableMinimumFrameDurationOnPhone")
            },
        );
        if !ok
            && !plan
                .read(plist)
                .unwrap_or_default()
                .contains("CADisableMinimumFrameDurationOnPhone")
        {
            plan.skip(
                rule,
                format!(
                    "{}: Info.plist není v XML formátu, klíč přidej v Xcode.",
                    plist.display()
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_shows_changes_with_context() {
        let d = line_diff("a\nb\nc\nd\ne\n", "a\nb\nX\nd\ne\n");
        assert_eq!(d, vec!["  b", "- c", "+ X", "  d"]);
    }

    #[test]
    fn append_keeps_crlf() {
        assert_eq!(append_lines("a=1\r\n", &["b=2".into()]), "a=1\r\nb=2\r\n");
        assert_eq!(append_lines("a=1", &["b=2".into()]), "a=1\nb=2\n");
    }

    #[test]
    fn removes_property_lines() {
        let t = "# kotlin.native.cacheKind=none\nkotlin.native.cacheKind=none\na=1\n";
        let lines = property_lines(t, |k| k == "kotlin.native.cacheKind");
        assert_eq!(
            remove_lines(t, &lines),
            "# kotlin.native.cacheKind=none\na=1\n"
        );
    }

    #[test]
    fn plist_key_is_inserted_before_end() {
        let t = "<?xml version=\"1.0\"?>\n<plist version=\"1.0\">\n<dict>\n\t<key>A</key>\n\t<string>b</string>\n</dict>\n</plist>\n";
        let out = insert_plist_true(t, "K").unwrap();
        assert!(
            out.contains("\t<string>b</string>\n\t<key>K</key>\n\t<true/>\n</dict>\n</plist>\n"),
            "{out}"
        );
    }

    #[test]
    fn android_target_regex() {
        assert_eq!(
            TARGET_ANDROID.replace("    android()", "androidTarget$1"),
            "    androidTarget()"
        );
        assert_eq!(
            TARGET_ANDROID.replace("    android {", "androidTarget$1"),
            "    androidTarget {"
        );
    }
}
