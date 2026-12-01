//! Oblast `deps`: knihovny, které do sdíleného kódu nepatří.

use std::sync::LazyLock;

use regex::Regex;

use super::{
    has_non_jvm_target, is_jvm_source_set, is_shared_source_set, resolved_dependencies, FnRule,
    ResolvedDependency, Rule, RuleMeta, RuleScope,
};
use crate::finding::{Area, Finding, Severity};
use crate::project::Project;
use crate::version::Version;

const fn meta(
    id: &'static str,
    severity: Severity,
    title: &'static str,
    why: &'static str,
    docs: Option<&'static str>,
) -> RuleMeta {
    RuleMeta {
        id,
        area: Area::Deps,
        severity,
        title,
        why,
        docs,
        fast: true,
        scope: RuleScope::Kmp,
    }
}

pub fn rules() -> Vec<Box<dyn Rule>> {
    let list = vec![
        FnRule {
            meta: meta(
                "DEPS-001",
                Severity::Error,
                "JVM/Android knihovna ve sdíleném source setu",
                "Knihovna existuje jen pro JVM nebo Android. Ve sdíleném kódu se pro iOS (a další ne-JVM targety) nezkompiluje.",
                Some("https://klibs.io"),
            ),
            check: jvm_only_in_shared,
        },
        FnRule {
            meta: meta(
                "DEPS-002",
                Severity::Error,
                "JVM nebo Android API ve commonMain",
                "Balíčky java.*, javax.* a android.* existují jen na JVM a Androidu. Kód ve commonMain se s nimi pro iOS nezkompiluje.",
                None,
            ),
            check: jvm_imports_in_common,
        },
        FnRule {
            meta: meta(
                "DEPS-003",
                Severity::Warning,
                "JUnit nebo MockK ve sdílených testech",
                "JUnit a MockK běží jen na JVM, takže testy v commonTest pak nejdou spustit pro iOS.",
                Some("https://kotlinlang.org/api/core/kotlin-test/"),
            ),
            check: jvm_test_libs_in_common,
        },
        FnRule {
            meta: meta(
                "DEPS-004",
                Severity::Error,
                "AndroidX knihovna bez KMP verze ve sdíleném kódu",
                "Jen některé AndroidX knihovny mají multiplatformní verzi, a to až od určité verze.",
                Some("https://developer.android.com/kotlin/multiplatform"),
            ),
            check: androidx_in_shared,
        },
        FnRule {
            meta: meta(
                "DEPS-005",
                Severity::Warning,
                "Dynamická verze závislosti",
                "Verze jako 1.+, latest.release nebo rozsah [1.0,2.0) se vyřeší pokaždé jinak. Stejný commit se zítra postaví s jinou knihovnou a build není opakovatelný.",
                Some("https://docs.gradle.org/current/userguide/dynamic_versions.html"),
            )
            .scoped(RuleScope::Gradle),
            check: dynamic_versions,
        },
        FnRule {
            meta: meta(
                "DEPS-006",
                Severity::Warning,
                "SNAPSHOT závislost",
                "SNAPSHOT verze se mění pod rukama a z veřejných repozitářů mizí. Do release buildu nepatří.",
                Some("https://docs.gradle.org/current/userguide/dynamic_versions.html#sub:declaring_dependency_with_changing_version"),
            )
            .scoped(RuleScope::Gradle),
            check: snapshot_versions,
        },
        FnRule {
            meta: meta(
                "DEPS-007",
                Severity::Warning,
                "Stejná knihovna v různých verzích",
                "Moduly deklarují stejnou knihovnu s jinou verzí. Gradle nakonec vybere tu nejvyšší, takže modul ve skutečnosti běží s jinou verzí, než má v build skriptu.",
                Some("https://docs.gradle.org/current/userguide/version_catalogs.html"),
            )
            .scoped(RuleScope::Gradle),
            check: conflicting_versions,
        },
    ];
    list.into_iter()
        .map(|r| Box::new(r) as Box<dyn Rule>)
        .collect()
}

/// JVM-only knihovna a její KMP náhrada.
struct JvmOnly {
    group: &'static str,
    /// `None` = celá skupina.
    name: Option<&'static str>,
    label: &'static str,
    alternative: &'static str,
}

const JVM_ONLY: &[JvmOnly] = &[
    JvmOnly { group: "com.squareup.retrofit2", name: None, label: "Retrofit", alternative: "Ktor (io.ktor:ktor-client-core)" },
    JvmOnly { group: "com.squareup.okhttp3", name: None, label: "OkHttp", alternative: "Ktor (io.ktor:ktor-client-core), OkHttp jen jako engine v androidMain" },
    JvmOnly { group: "com.google.code.gson", name: None, label: "Gson", alternative: "kotlinx.serialization" },
    JvmOnly { group: "com.squareup.moshi", name: None, label: "Moshi", alternative: "kotlinx.serialization" },
    JvmOnly { group: "com.fasterxml.jackson.core", name: None, label: "Jackson", alternative: "kotlinx.serialization" },
    JvmOnly { group: "com.fasterxml.jackson.module", name: None, label: "Jackson", alternative: "kotlinx.serialization" },
    JvmOnly { group: "com.google.dagger", name: None, label: "Dagger/Hilt", alternative: "Koin nebo kotlin-inject" },
    JvmOnly { group: "joda-time", name: None, label: "Joda-Time", alternative: "kotlinx-datetime" },
    JvmOnly { group: "org.threeten", name: None, label: "ThreeTen", alternative: "kotlinx-datetime" },
    JvmOnly { group: "com.jakewharton.threetenabp", name: None, label: "ThreeTenABP", alternative: "kotlinx-datetime" },
    JvmOnly { group: "io.reactivex.rxjava2", name: None, label: "RxJava 2", alternative: "kotlinx.coroutines a Flow" },
    JvmOnly { group: "io.reactivex.rxjava3", name: None, label: "RxJava 3", alternative: "kotlinx.coroutines a Flow" },
    JvmOnly { group: "com.jakewharton.timber", name: None, label: "Timber", alternative: "Kermit (co.touchlab:kermit) nebo Napier" },
    JvmOnly { group: "ch.qos.logback", name: None, label: "Logback", alternative: "Kermit (co.touchlab:kermit) nebo Napier" },
    JvmOnly { group: "com.github.bumptech.glide", name: None, label: "Glide", alternative: "Coil 3 (io.coil-kt.coil3)" },
    JvmOnly { group: "io.coil-kt", name: None, label: "Coil 2", alternative: "Coil 3 (io.coil-kt.coil3)" },
    JvmOnly { group: "com.squareup.picasso", name: None, label: "Picasso", alternative: "Coil 3 (io.coil-kt.coil3)" },
    JvmOnly { group: "com.google.accompanist", name: None, label: "Accompanist", alternative: "API přímo z Compose Multiplatform" },
    JvmOnly { group: "org.jetbrains.kotlinx", name: Some("kotlinx-coroutines-android"), label: "kotlinx-coroutines-android", alternative: "kotlinx-coroutines-core (Android část dej do androidMain)" },
    JvmOnly { group: "io.ktor", name: Some("ktor-client-okhttp"), label: "Ktor engine OkHttp", alternative: "engine do platformních source setů: ktor-client-okhttp do androidMain, ktor-client-darwin do iosMain" },
    JvmOnly { group: "io.ktor", name: Some("ktor-client-android"), label: "Ktor engine Android", alternative: "engine do platformních source setů: ktor-client-android do androidMain, ktor-client-darwin do iosMain" },
    JvmOnly { group: "io.ktor", name: Some("ktor-client-cio"), label: "Ktor engine CIO", alternative: "engine do platformních source setů, pro iOS ktor-client-darwin" },
    JvmOnly { group: "org.jetbrains.kotlinx", name: Some("kotlinx-coroutines-swing"), label: "kotlinx-coroutines-swing", alternative: "dej do desktopMain/jvmMain" },
    JvmOnly { group: "com.google.firebase", name: None, label: "Firebase Android SDK", alternative: "GitLive Firebase SDK (dev.gitlive:firebase-*) nebo Firebase jen v platformním kódu" },
];

fn lookup_jvm_only(dep: &ResolvedDependency) -> Option<&'static JvmOnly> {
    JVM_ONLY
        .iter()
        .find(|j| j.group == dep.group && j.name.is_none_or(|n| n == dep.name))
}

fn jvm_only_in_shared(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for m in p.multiplatform_modules() {
        if !has_non_jvm_target(m) {
            continue;
        }
        for dep in resolved_dependencies(p, m) {
            let set = dep.source_set.as_deref();
            if !is_shared_source_set(set) || is_test_source_set(set) && is_test_lib(&dep) {
                continue;
            }
            let Some(j) = lookup_jvm_only(&dep) else {
                continue;
            };
            out.push(
                meta.finding(format!(
                    "{} ({}) je v {} modulu {}.",
                    j.label,
                    dep.coordinates(),
                    set.unwrap_or("?"),
                    m.display_name()
                ))
                .fix(format!("Použij {}.", j.alternative))
                .at(dep.build_file.clone(), Some(dep.line)),
            );
        }
    }
    out
}

static JVM_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*import\s+((?:java|javax|android)\.[A-Za-z0-9_.]+)").unwrap()
});

fn jvm_imports_in_common(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for m in p.multiplatform_modules() {
        if !has_non_jvm_target(m) {
            continue;
        }
        for (name, set) in &m.source_sets {
            if is_jvm_source_set(name) || !(name.starts_with("common")) {
                continue;
            }
            for file in &set.kotlin_files {
                let Some(text) = p.read_to_string(file) else {
                    continue;
                };
                for c in JVM_IMPORT.captures_iter(&text) {
                    let import = &c[1];
                    let line = text[..c.get(0).unwrap().start()].matches('\n').count() as u32 + 1;
                    let line = line + leading_newlines(c.get(0).unwrap().as_str());
                    out.push(
                        meta.finding(format!("{name} importuje `{import}`."))
                            .fix(jvm_import_fix(import))
                            .at(file.clone(), Some(line)),
                    );
                }
            }
        }
    }
    out
}

fn leading_newlines(s: &str) -> u32 {
    s.chars()
        .take_while(|c| c.is_whitespace())
        .filter(|c| *c == '\n')
        .count() as u32
}

fn jvm_import_fix(import: &str) -> String {
    if import.starts_with("java.time") {
        "Použij kotlinx-datetime (Instant, LocalDate, Clock).".into()
    } else if import.starts_with("java.util.UUID") {
        "Použij kotlin.uuid.Uuid (Kotlin 2.0.20+) nebo knihovnu com.benasher44:uuid.".into()
    } else if import.starts_with("java.io") || import.starts_with("java.nio") {
        "Použij kotlinx-io nebo Okio, případně expect/actual.".into()
    } else if import.starts_with("java.util.concurrent") {
        "Použij kotlinx.coroutines (Mutex, Channel, atomicfu).".into()
    } else if import.starts_with("android.") {
        "Přesuň kód do androidMain, nebo ho schovej za expect/actual či interface.".into()
    } else {
        "Najdi multiplatformní alternativu, nebo kód přesuň do platformního source setu.".into()
    }
}

fn is_test_source_set(set: Option<&str>) -> bool {
    set.is_some_and(|s| s.ends_with("Test"))
}

fn is_test_lib(dep: &ResolvedDependency) -> bool {
    matches!(
        dep.group.as_str(),
        "junit" | "org.junit.jupiter" | "io.mockk" | "org.mockito"
    )
}

fn jvm_test_libs_in_common(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for m in p.multiplatform_modules() {
        if !has_non_jvm_target(m) {
            continue;
        }
        for dep in resolved_dependencies(p, m) {
            let set = dep.source_set.as_deref();
            if !is_shared_source_set(set) || !is_test_source_set(set) || !is_test_lib(&dep) {
                continue;
            }
            let alternative = if dep.group.contains("mock") {
                "Mokkery (dev.mokkery) nebo ruční fake implementace"
            } else {
                "kotlin(\"test\") (kotlin.test anotace @Test fungují na všech targetech)"
            };
            out.push(
                meta.finding(format!(
                    "{} je v {} modulu {}.",
                    dep.coordinates(),
                    set.unwrap_or("?"),
                    m.display_name()
                ))
                .fix(format!("Použij {alternative}. JVM-only knihovnu případně přesuň do androidUnitTest/jvmTest."))
                .at(dep.build_file.clone(), Some(dep.line)),
            );
        }
    }
    out
}

/// AndroidX knihovny s KMP verzí: (skupina, minimální verze s podporou KMP).
const ANDROIDX_KMP: &[(&str, &str)] = &[
    ("androidx.annotation", "1.7.0"),
    ("androidx.collection", "1.4.0"),
    ("androidx.datastore", "1.1.0"),
    ("androidx.lifecycle", "2.8.0"),
    ("androidx.room", "2.7.0"),
    ("androidx.sqlite", "2.5.0"),
    ("androidx.paging", "3.3.0"),
];

fn androidx_in_shared(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for m in p.multiplatform_modules() {
        if !has_non_jvm_target(m) {
            continue;
        }
        for dep in resolved_dependencies(p, m) {
            let set = dep.source_set.as_deref();
            if !is_shared_source_set(set) || !dep.group.starts_with("androidx.") {
                continue;
            }
            // Compose Multiplatform si nese vlastní androidx.compose artefakty přes org.jetbrains.compose.
            if dep.group.starts_with("androidx.compose") {
                out.push(
                    meta.finding(format!(
                        "{} je Jetpack Compose jen pro Android, ale je v {}.",
                        dep.coordinates(),
                        set.unwrap_or("?")
                    ))
                    .fix("Ve sdíleném kódu použij Compose Multiplatform (`compose.runtime`, `compose.material3`, ...).")
                    .at(dep.build_file.clone(), Some(dep.line)),
                );
                continue;
            }
            if dep.group == "androidx.navigation" {
                out.push(
                    meta.finding(format!("{} je ve sdíleném kódu.", dep.coordinates()))
                        .fix("Použij Navigation Compose pro KMP: org.jetbrains.androidx.navigation:navigation-compose.")
                        .at(dep.build_file.clone(), Some(dep.line)),
                );
                continue;
            }
            match ANDROIDX_KMP.iter().find(|(g, _)| *g == dep.group) {
                Some((_, min)) => {
                    if let Some(v) = &dep.version {
                        if !v.at_least(min) {
                            out.push(
                                meta.finding(format!(
                                    "{} {v} ještě nemá KMP verzi (ta je od {min}).",
                                    dep.coordinates()
                                ))
                                .fix(format!("Aktualizuj {} aspoň na {min}.", dep.group))
                                .at(dep.build_file.clone(), Some(dep.line)),
                            );
                        }
                    }
                }
                None => out.push(
                    meta.finding(format!(
                        "{} je jen pro Android, ale je v {}.",
                        dep.coordinates(),
                        set.unwrap_or("?")
                    ))
                    .fix("Přesuň závislost do androidMain, nebo najdi multiplatformní alternativu.")
                    .at(dep.build_file.clone(), Some(dep.line)),
                ),
            }
        }
    }
    out
}

/// Verze napsaná v catalogu nebo v build skriptu (surový text) a kde je.
struct RawVersion {
    what: String,
    version: String,
    file: std::path::PathBuf,
    line: Option<u32>,
}

fn raw_versions(p: &Project) -> Vec<RawVersion> {
    let mut out = Vec::new();
    if let Some(c) = &p.catalog {
        for (k, v) in &c.value.versions {
            out.push(RawVersion {
                what: format!("verze `{k}`"),
                version: v.clone(),
                file: c.path.clone(),
                line: c.value.lines.get(&format!("versions.{k}")).copied(),
            });
        }
        for (alias, lib) in &c.value.libraries {
            if let Some(v) = &lib.version {
                out.push(RawVersion {
                    what: lib.coordinates(),
                    version: v.clone(),
                    file: c.path.clone(),
                    line: c.value.lines.get(&format!("libraries.{alias}")).copied(),
                });
            }
        }
        for (alias, pl) in &c.value.plugins {
            if let Some(v) = &pl.version {
                out.push(RawVersion {
                    what: format!("plugin {}", pl.id),
                    version: v.clone(),
                    file: c.path.clone(),
                    line: c.value.lines.get(&format!("plugins.{alias}")).copied(),
                });
            }
        }
    }
    for m in &p.modules {
        let (Some(s), Some(b)) = (&m.script, &m.build_file) else {
            continue;
        };
        for d in &s.dependencies {
            if let crate::gradle::DependencyNotation::Coordinates {
                group,
                name,
                version: Some(v),
            } = &d.notation
            {
                out.push(RawVersion {
                    what: format!("{group}:{name}"),
                    version: v.clone(),
                    file: b.clone(),
                    line: Some(d.line),
                });
            }
        }
    }
    out
}

fn is_dynamic(v: &str) -> bool {
    v.contains('+')
        || v.starts_with("latest.")
        || v.starts_with('[')
        || v.starts_with('(')
        || (v.ends_with(']') || v.ends_with(')')) && v.contains(',')
}

fn dynamic_versions(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    raw_versions(p)
        .into_iter()
        .filter(|r| is_dynamic(&r.version))
        .map(|r| {
            meta.finding(format!("{} má dynamickou verzi `{}`.", r.what, r.version))
                .fix("Nastav pevnou verzi. Na aktualizace použij Renovate, Dependabot nebo plugin com.github.ben-manes.versions.")
                .at(r.file, r.line)
        })
        .collect()
}

fn snapshot_versions(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    raw_versions(p)
        .into_iter()
        .filter(|r| r.version.to_ascii_uppercase().ends_with("-SNAPSHOT"))
        .map(|r| {
            meta.finding(format!("{} používá {}.", r.what, r.version))
                .fix("Použij vydanou verzi, nebo knihovnu zatím zamkni na konkrétní build.")
                .at(r.file, r.line)
        })
        .collect()
}

fn conflicting_versions(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    use std::collections::BTreeMap;
    let mut by_coords: BTreeMap<String, Vec<(Version, String, std::path::PathBuf, u32)>> =
        BTreeMap::new();
    for m in &p.modules {
        for d in super::resolved_dependencies(p, m) {
            if let Some(v) = d.version.clone() {
                by_coords.entry(d.coordinates()).or_default().push((
                    v,
                    m.display_name().to_string(),
                    d.build_file.clone(),
                    d.line,
                ));
            }
        }
    }
    let mut out = Vec::new();
    for (coords, uses) in by_coords {
        let mut versions: Vec<&Version> = uses.iter().map(|u| &u.0).collect();
        versions.sort();
        versions.dedup();
        if versions.len() < 2 {
            continue;
        }
        let lowest = versions[0];
        let list: Vec<String> = versions.iter().map(|v| v.to_string()).collect();
        let first = uses.iter().find(|u| &u.0 == lowest).unwrap();
        let mods: std::collections::BTreeSet<&str> = uses.iter().map(|u| u.1.as_str()).collect();
        out.push(
            meta.finding(format!(
                "{coords} má verze {} (moduly {}).",
                list.join(", "),
                mods.into_iter().collect::<Vec<_>>().join(", ")
            ))
            .fix("Dej knihovnu do version catalogu a ve všech modulech použij `libs.…`, ať má jednu verzi.")
            .at(first.2.clone(), Some(first.3)),
        );
    }
    out
}

#[cfg(test)]
mod version_tests {
    use super::is_dynamic;

    #[test]
    fn dynamic() {
        assert!(is_dynamic("1.+"));
        assert!(is_dynamic("latest.release"));
        assert!(is_dynamic("[1.0,2.0)"));
        assert!(!is_dynamic("1.2.3"));
        assert!(!is_dynamic("1.0.0-beta01"));
    }
}
