//! `vitals deps`: zastaralé knihovny, pluginy, Gradle a iOS závislosti, jejich kompatibilita
//! a aktualizace (`--update`).
//!
//! Inventář se čte ze statických souborů (version catalog, build skripty, Gradle wrapper,
//! Package.resolved, Podfile.lock). Nové verze se zjišťují z `maven-metadata.xml` v Maven
//! repozitářích, z services.gradle.org, přes `git ls-remote` (SPM) a z CDN CocoaPods.

pub mod fetch;
mod md5;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use vitals_core::fix::{map_line, FixPlan};
use vitals_core::gradle::DependencyNotation;
use vitals_core::version::Version;
use vitals_core::Project;

pub use fetch::{Fetcher, FetcherOptions};

/// Co se kde hledá.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Artifact {
    Maven {
        group: String,
        name: String,
    },
    /// Gradle plugin přes marker artefakt `id:id.gradle.plugin`.
    Plugin {
        id: String,
    },
    Gradle,
    Git {
        url: String,
    },
    Pod {
        name: String,
    },
}

impl Artifact {
    pub fn label(&self) -> String {
        match self {
            Artifact::Maven { group, name } => format!("{group}:{name}"),
            Artifact::Plugin { id } => id.clone(),
            Artifact::Gradle => "gradle".into(),
            Artifact::Git { url } => url.clone(),
            Artifact::Pod { name } => name.clone(),
        }
    }
}

/// Kde je verze zapsaná (a jak ji `--update` změní).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Site {
    /// `[versions] key = "x"` v catalogu.
    CatalogVersion { key: String },
    /// Verze přímo u knihovny nebo pluginu v catalogu.
    CatalogEntry { section: String, alias: String },
    /// `"group:name:version"` v build skriptu.
    ScriptCoordinates { coords: String },
    /// `id("x") version "y"` v build skriptu.
    ScriptPlugin,
    /// distributionUrl v gradle-wrapper.properties.
    Wrapper,
    /// Package.resolved / Podfile.lock: verzi mění Xcode nebo `pod update`.
    Lockfile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ecosystem {
    Gradle,
    Spm,
    CocoaPods,
}

/// Jedna položka inventáře (jedna verze na jednom místě).
#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub name: String,
    pub ecosystem: Ecosystem,
    #[serde(serialize_with = "ser_version")]
    pub current: Version,
    pub artifacts: Vec<Artifact>,
    pub site: Site,
    pub file: PathBuf,
    pub line: Option<u32>,
}

fn ser_version<S: serde::Serializer>(v: &Version, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&v.to_string())
}

fn ser_opt_version<S: serde::Serializer>(v: &Option<Version>, s: S) -> Result<S::Ok, S::Error> {
    match v {
        Some(v) => s.serialize_str(&v.to_string()),
        None => s.serialize_none(),
    }
}

/// Jak velká je změna verze.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Bump {
    Patch,
    Minor,
    Major,
}

impl Bump {
    pub fn between(from: &Version, to: &Version) -> Bump {
        if from.major() != to.major() {
            Bump::Major
        } else if from.minor() != to.minor() {
            Bump::Minor
        } else {
            Bump::Patch
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Bump::Patch => "patch",
            Bump::Minor => "minor",
            Bump::Major => "major",
        }
    }
}

/// Výsledek pro jednu položku.
#[derive(Debug, Clone, Serialize)]
pub struct Row {
    #[serde(flatten)]
    pub item: Item,
    /// Nejnovější stabilní verze (bez ohledu na `--no-major`).
    #[serde(serialize_with = "ser_opt_version")]
    pub latest: Option<Version>,
    /// Na co `--update` aktualizuje (po úpravách kvůli kompatibilitě). `None` = nic.
    #[serde(serialize_with = "ser_opt_version")]
    pub target: Option<Version>,
    pub bump: Option<Bump>,
    /// Chyba při zjišťování verze.
    pub error: Option<String>,
    pub notes: Vec<String>,
}

/// Upozornění na kompatibilitu mezi položkami.
#[derive(Debug, Clone, Serialize)]
pub struct CompatNote {
    pub level: NoteLevel,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum NoteLevel {
    Info,
    Warning,
}

#[derive(Debug, Clone, Serialize)]
pub struct DepsReport {
    pub rows: Vec<Row>,
    pub compat: Vec<CompatNote>,
}

impl DepsReport {
    pub fn outdated(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(|r| r.target.is_some())
    }
}

#[derive(Debug, Clone, Default)]
pub struct AnalyzeOptions {
    /// Jen minor a patch aktualizace (v rámci stejné major verze).
    pub no_major: bool,
    /// Položky, které se nehlásí (název, alias, souřadnice, ID pluginu).
    pub ignore: Vec<String>,
}

pub const KOTLIN_PLUGINS: &[&str] = &[
    "org.jetbrains.kotlin.multiplatform",
    "org.jetbrains.kotlin.android",
    "org.jetbrains.kotlin.jvm",
];
const KSP_PLUGIN: &str = "com.google.devtools.ksp";
const COMPOSE_COMPILER: &str = "org.jetbrains.kotlin.plugin.compose";
const AGP_PLUGINS: &[&str] = &["com.android.application", "com.android.library"];

static PLUGIN_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\b(id|kotlin)\s*\(\s*"([^"]+)"\s*\)\s*version\s*"([^"]+)""#).unwrap()
});

/// Inventář verzí v projektu.
pub fn inventory(p: &Project) -> Vec<Item> {
    let mut items = Vec::new();
    if let Some(c) = &p.catalog {
        let cat = &c.value;
        // [versions]: jedna položka za klíč, se všemi knihovnami a pluginy, které ho používají.
        for (key, raw) in &cat.versions {
            let Some(current) = Version::parse(raw) else {
                continue;
            };
            let mut artifacts: Vec<Artifact> = cat
                .libraries
                .values()
                .filter(|l| l.version_ref.as_deref() == Some(key.as_str()))
                .map(|l| Artifact::Maven {
                    group: l.group.clone(),
                    name: l.name.clone(),
                })
                .collect();
            artifacts.extend(
                cat.plugins
                    .values()
                    .filter(|pl| pl.version_ref.as_deref() == Some(key.as_str()))
                    .map(|pl| Artifact::Plugin { id: pl.id.clone() }),
            );
            if artifacts.is_empty() {
                continue;
            }
            artifacts.sort();
            artifacts.dedup();
            items.push(Item {
                name: key.clone(),
                ecosystem: Ecosystem::Gradle,
                current,
                artifacts,
                site: Site::CatalogVersion { key: key.clone() },
                file: c.path.clone(),
                line: cat.lines.get(&format!("versions.{key}")).copied(),
            });
        }
        for (alias, l) in &cat.libraries {
            let Some(current) = l.version.as_deref().and_then(Version::parse) else {
                continue;
            };
            if l.version_ref.is_some() {
                continue;
            }
            items.push(Item {
                name: alias.clone(),
                ecosystem: Ecosystem::Gradle,
                current,
                artifacts: vec![Artifact::Maven {
                    group: l.group.clone(),
                    name: l.name.clone(),
                }],
                site: Site::CatalogEntry {
                    section: "libraries".into(),
                    alias: alias.clone(),
                },
                file: c.path.clone(),
                line: cat.lines.get(&format!("libraries.{alias}")).copied(),
            });
        }
        for (alias, pl) in &cat.plugins {
            let Some(current) = pl.version.as_deref().and_then(Version::parse) else {
                continue;
            };
            if pl.version_ref.is_some() {
                continue;
            }
            items.push(Item {
                name: alias.clone(),
                ecosystem: Ecosystem::Gradle,
                current,
                artifacts: vec![Artifact::Plugin { id: pl.id.clone() }],
                site: Site::CatalogEntry {
                    section: "plugins".into(),
                    alias: alias.clone(),
                },
                file: c.path.clone(),
                line: cat.lines.get(&format!("plugins.{alias}")).copied(),
            });
        }
    }

    let mut seen: BTreeSet<(PathBuf, u32, String)> = BTreeSet::new();
    for m in &p.modules {
        let (Some(s), Some(b)) = (&m.script, &m.build_file) else {
            continue;
        };
        for d in &s.dependencies {
            if let DependencyNotation::Coordinates {
                group,
                name,
                version: Some(v),
            } = &d.notation
            {
                let Some(current) = Version::parse(v) else {
                    continue;
                };
                let coords = format!("{group}:{name}");
                if !seen.insert((b.clone(), d.line, coords.clone())) {
                    continue;
                }
                items.push(Item {
                    name: coords.clone(),
                    ecosystem: Ecosystem::Gradle,
                    current,
                    artifacts: vec![Artifact::Maven {
                        group: group.clone(),
                        name: name.clone(),
                    }],
                    site: Site::ScriptCoordinates { coords },
                    file: b.clone(),
                    line: Some(d.line),
                });
            }
        }
        for c in PLUGIN_VERSION.captures_iter(&s.code) {
            let id = if &c[1] == "kotlin" {
                format!("org.jetbrains.kotlin.{}", &c[2])
            } else {
                c[2].to_string()
            };
            let Some(current) = Version::parse(&c[3]) else {
                continue;
            };
            let line = s.line_at(c.get(0).unwrap().start());
            if !seen.insert((b.clone(), line, id.clone())) {
                continue;
            }
            items.push(Item {
                name: id.clone(),
                ecosystem: Ecosystem::Gradle,
                current,
                artifacts: vec![Artifact::Plugin { id }],
                site: Site::ScriptPlugin,
                file: b.clone(),
                line: Some(line),
            });
        }
    }

    if let (Some(w), Some(v)) = (&p.wrapper_properties, p.gradle_version()) {
        items.push(Item {
            name: "Gradle".into(),
            ecosystem: Ecosystem::Gradle,
            current: v,
            artifacts: vec![Artifact::Gradle],
            site: Site::Wrapper,
            file: w.path.clone(),
            line: w.value.line_of("distributionUrl"),
        });
    }

    for app in &p.ios_apps {
        if let Some(resolved) = &app.package_resolved {
            if let Some(text) = p.read_to_string(resolved) {
                for (name, url, version) in parse_package_resolved(&text) {
                    let Some(current) = Version::parse(&version) else {
                        continue;
                    };
                    items.push(Item {
                        name,
                        ecosystem: Ecosystem::Spm,
                        current,
                        artifacts: vec![Artifact::Git { url }],
                        site: Site::Lockfile,
                        file: resolved.clone(),
                        line: None,
                    });
                }
            }
        }
        if let Some(lock) = &app.podfile_lock {
            if let Some(text) = p.read_to_string(lock) {
                for (name, version) in parse_podfile_lock(&text) {
                    let Some(current) = Version::parse(&version) else {
                        continue;
                    };
                    items.push(Item {
                        name: name.clone(),
                        ecosystem: Ecosystem::CocoaPods,
                        current,
                        artifacts: vec![Artifact::Pod { name }],
                        site: Site::Lockfile,
                        file: lock.clone(),
                        line: None,
                    });
                }
            }
        }
    }
    items
}

/// Package.resolved (formát 1, 2 i 3): (název, URL, verze).
pub fn parse_package_resolved(text: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let pins = v
        .get("pins")
        .or_else(|| v.get("object").and_then(|o| o.get("pins")))
        .and_then(|p| p.as_array())
        .cloned()
        .unwrap_or_default();
    pins.iter()
        .filter_map(|pin| {
            let url = pin
                .get("location")
                .or_else(|| pin.get("repositoryURL"))?
                .as_str()?
                .to_string();
            let name = pin
                .get("identity")
                .or_else(|| pin.get("package"))
                .and_then(|n| n.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| url.clone());
            let version = pin.get("state")?.get("version")?.as_str()?.to_string();
            Some((name, url, version))
        })
        .collect()
}

static POD_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^  - "?([^\s/"(]+)"? \(([^)=<>~ ]+)\)"?:?\s*$"#).unwrap());

/// Podfile.lock: hlavní pody (bez subspec) a jejich verze.
pub fn parse_podfile_lock(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut in_pods = false;
    for line in text.lines() {
        if !line.starts_with(' ') {
            in_pods = line.trim_end() == "PODS:";
            continue;
        }
        if !in_pods {
            continue;
        }
        if let Some(c) = POD_LINE.captures(line) {
            if line.contains('/') && line.split('(').next().unwrap_or("").contains('/') {
                continue;
            }
            out.push((c[1].to_string(), c[2].to_string()));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Porovnání verzí, které bere číselný suffix (`2.1.0-1.0.29`) jako verzi.
pub fn ver_cmp(a: &Version, b: &Version) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let base = |v: &Version| {
        Version::parse(
            &v.parts
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join("."),
        )
    };
    match base(a).cmp(&base(b)) {
        Ordering::Equal => {}
        o => return o,
    }
    match (&a.suffix, &b.suffix) {
        (Some(x), Some(y)) => match (numeric_suffix(x), numeric_suffix(y)) {
            (Some(x), Some(y)) => x.cmp(&y),
            _ => a.cmp(b),
        },
        _ => a.cmp(b),
    }
}

fn numeric_suffix(s: &str) -> Option<Version> {
    s.chars()
        .all(|c| c.is_ascii_digit() || c == '.')
        .then(|| Version::parse(s))
        .flatten()
}

static UNSTABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(alpha|beta|\brc|rc\d|^rc|\bcr\d|dev|eap|preview|snapshot|milestone|^m\d|-m\d|\bpre|nightly|canary|experimental)").unwrap()
});

/// Je verze stabilní? `1.0.0-jre`, `2.1.0-1.0.29` ano, `1.0.0-rc01`, `2.0.0-Beta1` ne.
pub fn is_stable(v: &Version) -> bool {
    match &v.suffix {
        None => true,
        Some(s) => !UNSTABLE.is_match(s),
    }
}

/// Nestabilní suffix bez čísel (`jre`, `android`) je „příchuť“ verze, ne předběžná verze.
fn flavor(v: &Version) -> Option<String> {
    let s = v.suffix.as_deref()?;
    if numeric_suffix(s).is_some() {
        return None;
    }
    is_stable(v).then(|| s.to_ascii_lowercase())
}

/// Nejnovější vhodná verze z `available` (stabilní, stejná příchuť, s `no_major` stejná major).
pub fn pick_latest(current: &Version, available: &[Version], no_major: bool) -> Option<Version> {
    let want_flavor = flavor(current);
    available
        .iter()
        .filter(|v| is_stable(v) || (!is_stable(current) && v.parts > current.parts))
        .filter(|v| flavor(v) == want_flavor)
        .filter(|v| !no_major || v.major() == current.major())
        .max_by(|a, b| ver_cmp(a, b))
        .cloned()
}

fn is_ignored(item: &Item, ignore: &[String]) -> bool {
    ignore.iter().any(|i| {
        item.name.eq_ignore_ascii_case(i) || item.artifacts.iter().any(|a| a.label() == *i)
    })
}

/// Dostupné verze pro všechny artefakty položek.
pub type VersionMap = BTreeMap<Artifact, Result<Vec<Version>, String>>;

/// Spojí inventář s dostupnými verzemi a zkontroluje kompatibilitu.
pub fn analyze(items: Vec<Item>, versions: &VersionMap, opts: &AnalyzeOptions) -> DepsReport {
    let mut rows: Vec<Row> = Vec::new();
    for item in items {
        if is_ignored(&item, &opts.ignore) {
            continue;
        }
        // Verze, které mají všechny artefakty položky (sdílený klíč v catalogu).
        let mut common: Option<Vec<Version>> = None;
        let mut errors = Vec::new();
        for a in &item.artifacts {
            match versions.get(a) {
                Some(Ok(list)) => {
                    common = Some(match common {
                        None => list.clone(),
                        Some(prev) => prev.into_iter().filter(|v| list.contains(v)).collect(),
                    });
                }
                Some(Err(e)) => errors.push(format!("{}: {e}", a.label())),
                None => {}
            }
        }
        let (latest, target, error) = match &common {
            Some(list) => {
                let latest = pick_latest(&item.current, list, false);
                let target = pick_latest(&item.current, list, opts.no_major)
                    .filter(|t| ver_cmp(t, &item.current).is_gt());
                (latest, target, None)
            }
            None => (
                None,
                None,
                Some(errors.join("; ")).filter(|e| !e.is_empty()),
            ),
        };
        let mut notes = Vec::new();
        if common.is_some() && !errors.is_empty() {
            notes.push(format!("nezjištěno: {}", errors.join("; ")));
        }
        rows.push(Row {
            bump: target.as_ref().map(|t| Bump::between(&item.current, t)),
            item,
            latest,
            target,
            error,
            notes,
        });
    }
    let compat = apply_compat(&mut rows, versions, opts);
    rows.sort_by(|a, b| {
        (
            a.item.ecosystem,
            a.target.is_none(),
            a.item.name.to_lowercase(),
        )
            .cmp(&(
                b.item.ecosystem,
                b.target.is_none(),
                b.item.name.to_lowercase(),
            ))
    });
    DepsReport { rows, compat }
}

fn has_plugin(row: &Row, ids: &[&str]) -> bool {
    row.item
        .artifacts
        .iter()
        .any(|a| matches!(a, Artifact::Plugin { id } if ids.contains(&id.as_str())))
}

fn find_row(rows: &[Row], ids: &[&str]) -> Option<usize> {
    rows.iter().position(|r| has_plugin(r, ids))
}

/// Verze řádku po aktualizaci (cíl, jinak současná).
fn effective(row: &Row) -> &Version {
    row.target.as_ref().unwrap_or(&row.item.current)
}

/// KSP s verzí ve tvaru `<kotlin>-<ksp>` (do KSP 2.2), kde prefix musí sedět s Kotlinem.
fn ksp_kotlin_prefix(v: &Version) -> Option<String> {
    v.suffix.as_deref().and_then(numeric_suffix)?;
    Some(
        v.parts
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join("."),
    )
}

fn kotlin_string(v: &Version) -> String {
    v.parts
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

/// Úpravy cílových verzí kvůli kompatibilitě (Kotlin ↔ KSP ↔ Compose compiler, AGP ↔ Gradle).
fn apply_compat(rows: &mut [Row], versions: &VersionMap, opts: &AnalyzeOptions) -> Vec<CompatNote> {
    let mut notes = Vec::new();
    let kotlin = find_row(rows, KOTLIN_PLUGINS);
    let ksp = find_row(rows, &[KSP_PLUGIN]);

    // KSP: buď nové číslování (2.3+, nezávislé na Kotlinu), nebo prefix podle Kotlinu.
    if let (Some(ki), Some(si)) = (kotlin, ksp) {
        if ki != si {
            let ksp_versions: Vec<Version> = versions
                .get(&Artifact::Plugin {
                    id: KSP_PLUGIN.into(),
                })
                .and_then(|r| r.as_ref().ok())
                .cloned()
                .unwrap_or_default();
            let independent = rows[si]
                .target
                .as_ref()
                .is_some_and(|t| ksp_kotlin_prefix(t).is_none());
            if independent {
                if ksp_kotlin_prefix(&rows[si].item.current).is_some() {
                    notes.push(CompatNote {
                        level: NoteLevel::Info,
                        message: format!(
                            "KSP {} už nemá verzi podle Kotlinu (KSP2), s novým Kotlinem ho aktualizuj spolu.",
                            effective(&rows[si])
                        ),
                    });
                }
            } else if !ksp_versions.is_empty() {
                // Najdi nejvyšší cílový Kotlin, pro který KSP existuje.
                let kotlin_candidates: Vec<Version> = {
                    let mut c: Vec<Version> = versions
                        .iter()
                        .filter(|(a, _)| rows[ki].item.artifacts.contains(a))
                        .filter_map(|(_, r)| r.as_ref().ok())
                        .flatten()
                        .filter(|v| is_stable(v))
                        .filter(|v| ver_cmp(v, effective(&rows[ki])).is_le())
                        .cloned()
                        .collect();
                    c.sort_by(|a, b| ver_cmp(b, a));
                    c.dedup();
                    c
                };
                let ksp_for = |k: &Version| -> Option<Version> {
                    let prefix = kotlin_string(k);
                    ksp_versions
                        .iter()
                        .filter(|v| {
                            is_stable(v) && ksp_kotlin_prefix(v).as_deref() == Some(prefix.as_str())
                        })
                        .max_by(|a, b| ver_cmp(a, b))
                        .cloned()
                };
                let wanted_kotlin = effective(&rows[ki]).clone();
                if ksp_for(&wanted_kotlin).is_none() {
                    if let Some((k, ks)) = kotlin_candidates
                        .iter()
                        .find_map(|k| ksp_for(k).map(|ks| (k.clone(), ks)))
                    {
                        if rows[ki].target.is_some() {
                            notes.push(CompatNote {
                                level: NoteLevel::Warning,
                                message: format!(
                                    "Pro Kotlin {wanted_kotlin} zatím nevyšlo KSP, Kotlin se aktualizuje jen na {k} (s KSP {ks})."
                                ),
                            });
                            let cur = rows[ki].item.current.clone();
                            rows[ki].target = Some(k.clone()).filter(|t| ver_cmp(t, &cur).is_gt());
                            rows[ki].bump =
                                rows[ki].target.as_ref().map(|t| Bump::between(&cur, t));
                            rows[ki]
                                .notes
                                .push(format!("drženo kvůli KSP (nejnovější {wanted_kotlin})"));
                        }
                    }
                }
                let k = effective(&rows[ki]).clone();
                if let Some(ks) = ksp_for(&k) {
                    let cur = rows[si].item.current.clone();
                    if ver_cmp(&ks, &cur).is_ne() {
                        rows[si].target = Some(ks.clone()).filter(|t| ver_cmp(t, &cur).is_gt());
                        rows[si].bump = rows[si].target.as_ref().map(|t| Bump::between(&cur, t));
                        rows[si].notes.push(format!("verze pro Kotlin {k}"));
                    }
                } else if ksp_kotlin_prefix(&rows[si].item.current).as_deref()
                    != Some(kotlin_string(&k).as_str())
                {
                    notes.push(CompatNote {
                        level: NoteLevel::Warning,
                        message: format!(
                            "KSP {} je pro jiný Kotlin než {k}, build nejspíš spadne.",
                            rows[si].item.current
                        ),
                    });
                }
            }
        }
    }

    // Compose compiler plugin musí mít stejnou verzi jako Kotlin.
    if let (Some(ki), Some(ci)) = (kotlin, find_row(rows, &[COMPOSE_COMPILER])) {
        if ki != ci {
            let k = effective(&rows[ki]).clone();
            let cur = rows[ci].item.current.clone();
            if ver_cmp(&k, &cur).is_ne() {
                rows[ci].target = Some(k.clone()).filter(|t| ver_cmp(t, &cur).is_gt());
                rows[ci].bump = rows[ci].target.as_ref().map(|t| Bump::between(&cur, t));
                rows[ci].notes.push(format!("stejná verze jako Kotlin {k}"));
                notes.push(CompatNote {
                    level: NoteLevel::Info,
                    message: format!(
                        "Compose compiler plugin musí mít stejnou verzi jako Kotlin ({k}). V catalogu mu dej `version.ref` na Kotlin, ať se to hlídá samo."
                    ),
                });
            }
        }
    }

    // AGP potřebuje minimální Gradle.
    if let Some(ai) = find_row(rows, AGP_PLUGINS) {
        let agp = effective(&rows[ai]).clone();
        let gi = rows
            .iter()
            .position(|r| r.item.artifacts.contains(&Artifact::Gradle));
        if let Some(min) = vitals_core::rules::build::min_gradle_for_agp(&agp) {
            if let Some(gi) = gi {
                let gradle = effective(&rows[gi]).clone();
                if !gradle.at_least(min) {
                    let latest_ok = rows[gi].latest.clone().filter(|l| l.at_least(min));
                    match latest_ok {
                        Some(l) if !opts.no_major || l.major() == rows[gi].item.current.major() => {
                            let cur = rows[gi].item.current.clone();
                            rows[gi].bump = Some(Bump::between(&cur, &l));
                            rows[gi].target = Some(l);
                            rows[gi].notes.push(format!("AGP {agp} potřebuje Gradle {min}+"));
                        }
                        _ => notes.push(CompatNote {
                            level: NoteLevel::Warning,
                            message: format!("AGP {agp} potřebuje Gradle {min} nebo novější, projekt má {gradle}."),
                        }),
                    }
                }
            }
        } else if agp.major() > 8 && rows[ai].target.is_some() {
            notes.push(CompatNote {
                level: NoteLevel::Info,
                message: format!(
                    "AGP {agp} je nová major verze: zkontroluj požadovanou verzi Gradle a JDK v release notes (developer.android.com/build/releases)."
                ),
            });
        }
    }

    // Kompilátorové pluginy vázané na konkrétní verze Kotlinu.
    if let Some(ki) = kotlin {
        if rows[ki].target.is_some() {
            let k = effective(&rows[ki]).clone();
            for (id, name) in [("co.touchlab.skie", "SKIE"), ("dev.mokkery", "Mokkery")] {
                if let Some(i) = find_row(rows, &[id]) {
                    if i != ki {
                        notes.push(CompatNote {
                            level: NoteLevel::Info,
                            message: format!(
                                "{name} {} podporuje jen vybrané verze Kotlinu, ověř v jeho release notes, že zvládne Kotlin {k}.",
                                effective(&rows[i])
                            ),
                        });
                    }
                }
            }
        }
    }

    // Nová major verze Gradle často vyžaduje novější AGP a Kotlin Gradle plugin.
    if let Some(gi) = rows
        .iter()
        .position(|r| r.item.artifacts.contains(&Artifact::Gradle))
    {
        if rows[gi].bump == Some(Bump::Major) {
            let mut needs = Vec::new();
            if let Some(ai) = find_row(rows, AGP_PLUGINS) {
                needs.push(format!("AGP {}", effective(&rows[ai])));
            }
            if let Some(ki) = kotlin {
                needs.push(format!("Kotlin {}", effective(&rows[ki])));
            }
            if !needs.is_empty() {
                notes.push(CompatNote {
                    level: NoteLevel::Warning,
                    message: format!(
                        "Gradle {} je nová major verze: ověř, že ji podporuje {} (jinak aktualizuj bez ní: `--no-major`).",
                        effective(&rows[gi]),
                        needs.join(" a ")
                    ),
                });
            }
        }
    }

    for r in rows.iter() {
        if r.bump == Some(Bump::Major) && !r.item.artifacts.contains(&Artifact::Gradle) {
            if let Some(t) = &r.target {
                if has_plugin(r, KOTLIN_PLUGINS) || has_plugin(r, AGP_PLUGINS) {
                    notes.push(CompatNote {
                        level: NoteLevel::Info,
                        message: format!(
                            "{} {} → {t} je major verze, projdi si změny, které rozbíjejí kompatibilitu.",
                            r.item.name, r.item.current
                        ),
                    });
                }
            }
        }
    }
    notes
}

/// Které řádky `--update` mění: všechny zastaralé, nebo jen vybrané názvy.
pub fn select<'a>(report: &'a DepsReport, names: &[String]) -> Vec<&'a Row> {
    report
        .outdated()
        .filter(|r| {
            names.is_empty()
                || names.iter().any(|n| {
                    r.item.name.eq_ignore_ascii_case(n)
                        || r.item
                            .artifacts
                            .iter()
                            .any(|a| a.label().contains(n.as_str()))
                })
        })
        .collect()
}

static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""[^"]*""#).unwrap());

/// Naplánuje změny verzí pro vybrané řádky.
pub fn plan_update(project: &Project, rows: &[&Row]) -> FixPlan {
    let mut plan = FixPlan::new(&project.root);
    for r in rows {
        let Some(target) = &r.target else { continue };
        let it = &r.item;
        let cur = it.current.to_string();
        let new = target.to_string();
        let desc = format!("{} {cur} → {new}", it.name);
        let tag = match it.ecosystem {
            Ecosystem::Gradle => "deps",
            Ecosystem::Spm => "spm",
            Ecosystem::CocoaPods => "pods",
        };
        let ok = match (&it.site, it.line) {
            (Site::CatalogVersion { .. }, Some(line)) => plan.edit(&it.file, tag, desc, |text| {
                let mut hit = false;
                let out = map_line(text, line, |l| {
                    let Some((k, v)) = l.split_once('=') else {
                        return l.to_string();
                    };
                    if v.contains('{') || !v.contains(&format!("\"{cur}\"")) {
                        return l.to_string();
                    }
                    hit = true;
                    format!("{k}={}", QUOTED.replace(v, format!("\"{new}\"").as_str()))
                });
                hit.then_some(out)
            }),
            (Site::CatalogEntry { .. }, Some(line)) | (Site::ScriptPlugin, Some(line)) => plan
                .edit(&it.file, tag, desc, |text| {
                    let mut hit = false;
                    let out = map_line(text, line, |l| {
                        for (from, to) in [
                            (format!("\"{cur}\""), format!("\"{new}\"")),
                            (format!(":{cur}\""), format!(":{new}\"")),
                        ] {
                            if l.contains(&from) {
                                hit = true;
                                return l.replacen(&from, &to, 1);
                            }
                        }
                        l.to_string()
                    });
                    hit.then_some(out)
                }),
            (Site::ScriptCoordinates { coords }, Some(line)) => {
                let from = format!("{coords}:{cur}");
                let to = format!("{coords}:{new}");
                plan.edit(&it.file, tag, desc, |text| {
                    let mut hit = false;
                    let out = map_line(text, line, |l| {
                        hit = l.contains(&from);
                        l.replacen(&from, &to, 1)
                    });
                    hit.then_some(out)
                })
            }
            (Site::Wrapper, Some(line)) => {
                let text = plan.read(&it.file).unwrap_or_default();
                if text.contains("distributionSha256Sum") {
                    plan.skip(
                        "Gradle",
                        format!("wrapper má distributionSha256Sum, spusť `./gradlew wrapper --gradle-version {new}` (stáhne i nový kontrolní součet)."),
                    );
                    continue;
                }
                let from = format!("gradle-{cur}-");
                let to = format!("gradle-{new}-");
                plan.edit(&it.file, tag, desc, |text| {
                    let mut hit = false;
                    let out = map_line(text, line, |l| {
                        hit = l.contains(&from);
                        l.replacen(&from, &to, 1)
                    });
                    hit.then_some(out)
                })
            }
            (Site::Lockfile, _) => {
                let hint = match it.ecosystem {
                    Ecosystem::CocoaPods => format!("`pod update {}`", it.name),
                    _ => "v Xcode File → Packages → Update to Latest Package Versions (nebo uprav pravidlo verze balíčku)".to_string(),
                };
                plan.skip(&it.name, format!("{} {cur} → {new}: {hint}.", it.name));
                continue;
            }
            _ => false,
        };
        if !ok {
            plan.skip(
                &it.name,
                format!(
                    "{}: verzi {cur} se nepodařilo najít v {}, uprav ji ručně.",
                    it.name,
                    it.file.display()
                ),
            );
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn stable_versions() {
        assert!(is_stable(&v("1.2.3")));
        assert!(is_stable(&v("33.0.0-jre")));
        assert!(is_stable(&v("2.1.0-1.0.29")));
        assert!(!is_stable(&v("1.7.0-rc01")));
        assert!(!is_stable(&v("2.0.0-Beta1")));
        assert!(!is_stable(&v("1.8.0-alpha05")));
        assert!(!is_stable(&v("2.5.0-RC2")));
        assert!(!is_stable(&v("1.10.0-dev-1234")));
        assert!(!is_stable(&v("2.2.0-M1")));
        assert!(!is_stable(&v("1.0-SNAPSHOT")));
    }

    #[test]
    fn picks_latest_stable_with_flavor() {
        let avail: Vec<Version> = ["32.0.0-jre", "33.0.0-android", "33.1.0-jre", "34.0.0-rc1"]
            .iter()
            .map(|s| v(s))
            .collect();
        assert_eq!(
            pick_latest(&v("32.0.0-jre"), &avail, false),
            Some(v("33.1.0-jre"))
        );
        let avail: Vec<Version> = ["2.9.0", "3.0.1", "3.1.0", "4.0.0"]
            .iter()
            .map(|s| v(s))
            .collect();
        assert_eq!(pick_latest(&v("3.0.0"), &avail, true), Some(v("3.1.0")));
        assert_eq!(pick_latest(&v("3.0.0"), &avail, false), Some(v("4.0.0")));
    }

    #[test]
    fn ksp_ordering() {
        assert!(ver_cmp(&v("2.1.0-1.0.29"), &v("2.1.0-1.0.9")).is_gt());
        assert!(ver_cmp(&v("2.3.0"), &v("2.2.20-2.0.4")).is_gt());
    }

    #[test]
    fn podfile_lock() {
        let t = "PODS:\n  - Alamofire (5.9.1)\n  - Firebase/Core (10.0.0):\n    - FirebaseCore\n  - FirebaseCore (10.0.0)\n\nDEPENDENCIES:\n  - Alamofire (~> 5.9)\n";
        assert_eq!(
            parse_podfile_lock(t),
            vec![
                ("Alamofire".to_string(), "5.9.1".to_string()),
                ("FirebaseCore".to_string(), "10.0.0".to_string())
            ]
        );
    }

    #[test]
    fn package_resolved_v2() {
        let t = r#"{"pins":[{"identity":"alamofire","kind":"remoteSourceControl","location":"https://github.com/Alamofire/Alamofire.git","state":{"revision":"x","version":"5.9.1"}}],"version":2}"#;
        assert_eq!(
            parse_package_resolved(t),
            vec![(
                "alamofire".to_string(),
                "https://github.com/Alamofire/Alamofire.git".to_string(),
                "5.9.1".to_string()
            )]
        );
    }

    fn row(name: &str, artifact: Artifact, cur: &str, latest: Option<&str>) -> Row {
        let current = v(cur);
        let latest = latest.map(v);
        Row {
            item: Item {
                name: name.into(),
                ecosystem: Ecosystem::Gradle,
                current: current.clone(),
                artifacts: vec![artifact],
                site: Site::CatalogVersion { key: name.into() },
                file: "gradle/libs.versions.toml".into(),
                line: Some(1),
            },
            target: latest.clone().filter(|l| ver_cmp(l, &current).is_gt()),
            bump: latest.as_ref().map(|l| Bump::between(&current, l)),
            latest,
            error: None,
            notes: vec![],
        }
    }

    #[test]
    fn kotlin_is_held_back_for_old_style_ksp() {
        let kotlin = Artifact::Plugin {
            id: KOTLIN_PLUGINS[0].into(),
        };
        let ksp = Artifact::Plugin {
            id: KSP_PLUGIN.into(),
        };
        let mut versions = VersionMap::new();
        versions.insert(
            kotlin.clone(),
            Ok(vec![v("2.0.21"), v("2.1.0"), v("2.1.10")]),
        );
        versions.insert(ksp.clone(), Ok(vec![v("2.0.21-1.0.28"), v("2.1.0-1.0.29")]));
        let mut rows = vec![
            row("kotlin", kotlin, "2.0.21", Some("2.1.10")),
            row("ksp", ksp, "2.0.21-1.0.28", Some("2.1.0-1.0.29")),
        ];
        let notes = apply_compat(&mut rows, &versions, &AnalyzeOptions::default());
        assert_eq!(rows[0].target, Some(v("2.1.0")));
        assert_eq!(rows[1].target, Some(v("2.1.0-1.0.29")));
        assert!(notes
            .iter()
            .any(|n| n.message.contains("zatím nevyšlo KSP")));
    }

    #[test]
    fn compose_compiler_follows_kotlin() {
        let kotlin = Artifact::Plugin {
            id: KOTLIN_PLUGINS[0].into(),
        };
        let cc = Artifact::Plugin {
            id: COMPOSE_COMPILER.into(),
        };
        let versions = VersionMap::new();
        let mut rows = vec![
            row("kotlin", kotlin, "2.0.21", Some("2.1.0")),
            row("compose-compiler", cc, "2.0.20", Some("2.1.10")),
        ];
        apply_compat(&mut rows, &versions, &AnalyzeOptions::default());
        assert_eq!(rows[1].target, Some(v("2.1.0")));
    }
}
