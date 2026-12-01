//! Oblast `build`: verze nástrojů, Gradle nastavení, targety a source sety.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::LazyLock;

use regex::Regex;

use super::{FnRule, Rule, RuleMeta, RuleScope};
use crate::finding::{Area, Finding, Severity};
use crate::gradle::catalog::normalize_alias;
use crate::gradle::properties::xmx_megabytes;
use crate::gradle::DependencyNotation;
use crate::project::{walk_files, Project, COMPOSE_COMPILER_PLUGIN, COMPOSE_MP_PLUGIN};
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
        area: Area::Build,
        severity,
        title,
        why,
        docs,
        fast: true,
        scope: RuleScope::Gradle,
    }
}

pub fn rules() -> Vec<Box<dyn Rule>> {
    let list: Vec<FnRule> = vec![
        FnRule {
            meta: meta(
                "BUILD-001",
                Severity::Error,
                "Chybí Gradle wrapper",
                "Bez wrapperu každý (i CI) builduje jinou verzí Gradle a Vitals nemá co spustit.",
                Some("https://docs.gradle.org/current/userguide/gradle_wrapper.html"),
            ),
            check: gradle_wrapper,
        },
        FnRule {
            meta: meta(
                "BUILD-002",
                Severity::Error,
                "Gradle je příliš starý pro Android Gradle Plugin",
                "Každá verze AGP vyžaduje minimální verzi Gradle, se starší build hned na začátku spadne.",
                Some("https://developer.android.com/build/releases/gradle-plugin#updating-gradle"),
            ),
            check: agp_needs_newer_gradle,
        },
        FnRule {
            meta: meta(
                "BUILD-003",
                Severity::Warning,
                "Zastaralá verze Kotlinu",
                "Kotlin 2.x přinesl kompilátor K2, rychlejší buildy a stabilní KMP. Nové verze knihoven už starší Kotlin často nepodporují.",
                Some("https://kotlinlang.org/docs/releases.html"),
            ),
            check: old_kotlin,
        },
        FnRule {
            meta: meta(
                "BUILD-004",
                Severity::Error,
                "Chybí Compose compiler plugin",
                "Od Kotlinu 2.0 je Compose compiler součástí Kotlinu a musí se zapnout pluginem org.jetbrains.kotlin.plugin.compose.",
                Some("https://kotlinlang.org/docs/compose-compiler-migration-guide.html"),
            ),
            check: missing_compose_compiler,
        },
        FnRule {
            meta: meta(
                "BUILD-005",
                Severity::Error,
                "Compose compiler plugin má jinou verzi než Kotlin",
                "Plugin org.jetbrains.kotlin.plugin.compose se vydává spolu s Kotlinem a musí mít přesně stejnou verzi.",
                Some("https://kotlinlang.org/docs/compose-compiler-migration-guide.html"),
            ),
            check: compose_compiler_version,
        },
        FnRule {
            meta: meta(
                "BUILD-006",
                Severity::Error,
                "Compose Multiplatform nepodporuje tuto verzi Kotlinu",
                "Compose Multiplatform starší než 1.6.10 neumí Kotlin 2.0 a nový Compose compiler plugin.",
                Some("https://www.jetbrains.com/help/kotlin-multiplatform-dev/compose-compatibility-and-versioning.html"),
            )
            .kmp_only(),
            check: compose_mp_vs_kotlin,
        },
        FnRule {
            meta: meta(
                "BUILD-007",
                Severity::Warning,
                "Zastaralé kotlinOptions",
                "kotlinOptions je deprecated a v Kotlinu 2.2 se z něj stala chyba. Nahrazuje ho compilerOptions.",
                Some("https://kotlinlang.org/docs/gradle-compiler-options.html"),
            ),
            check: kotlin_options,
        },
        FnRule {
            meta: meta(
                "BUILD-008",
                Severity::Warning,
                "Zastaralý target android()",
                "Target android() byl přejmenován na androidTarget() a v Kotlinu 2.x už nefunguje.",
                Some("https://kotlinlang.org/docs/multiplatform-compatibility-guide.html"),
            )
            .kmp_only(),
            check: old_android_target,
        },
        FnRule {
            meta: meta(
                "BUILD-009",
                Severity::Warning,
                "Ručně skládaná hierarchie source setů",
                "Od Kotlinu 1.9.20 vytváří default hierarchy template source sety iosMain, appleMain, nativeMain sám. Ruční dependsOn je zbytečný kód a snadno se rozejde s targety.",
                Some("https://kotlinlang.org/docs/multiplatform-hierarchy.html"),
            )
            .kmp_only(),
            check: manual_hierarchy,
        },
        FnRule {
            meta: meta(
                "BUILD-010",
                Severity::Warning,
                "Chybí target iosSimulatorArm64",
                "Bez iosSimulatorArm64 nejde aplikace spustit v simulátoru na Macu s Apple Silicon.",
                Some("https://kotlinlang.org/docs/multiplatform-dsl-reference.html#targets"),
            )
            .kmp_only(),
            check: missing_simulator_arm64,
        },
        FnRule {
            meta: meta(
                "BUILD-011",
                Severity::Warning,
                "Málo paměti pro Gradle daemon",
                "KMP build (hlavně Kotlin/Native linkování) potřebuje hodně paměti. S malou haldou je build pomalý nebo padá na OutOfMemoryError.",
                Some("https://docs.gradle.org/current/userguide/build_environment.html"),
            ),
            check: gradle_memory,
        },
        FnRule {
            meta: meta(
                "BUILD-012",
                Severity::Info,
                "Nejsou zapnuté zrychlení buildu",
                "Build cache, configuration cache a paralelní build výrazně zkracují opakované buildy.",
                Some("https://docs.gradle.org/current/userguide/performance.html"),
            ),
            check: build_speed_flags,
        },
        FnRule {
            meta: meta(
                "BUILD-013",
                Severity::Warning,
                "Vypnutá cache Kotlin/Native",
                "Bez cache se při každém buildu znovu kompilují všechny závislosti pro iOS, což build zpomalí o minuty.",
                Some("https://kotlinlang.org/docs/native-improving-compilation-time.html"),
            ),
            check: native_cache_disabled,
        },
        FnRule {
            meta: meta(
                "BUILD-014",
                Severity::Info,
                "Verze napsaná natvrdo mimo version catalog",
                "Projekt používá version catalog, ale některé verze jsou přímo v build skriptu. Takové verze se snadno rozejdou a nástroje na aktualizace je nevidí.",
                Some("https://docs.gradle.org/current/userguide/version_catalogs.html"),
            ),
            check: hardcoded_versions,
        },
        FnRule {
            meta: meta(
                "BUILD-015",
                Severity::Info,
                "Nepoužitá položka version catalogu",
                "Nepoužité knihovny v catalogu matou a zbytečně se aktualizují.",
                None,
            ),
            check: unused_catalog_entries,
        },
        FnRule {
            meta: meta(
                "BUILD-016",
                Severity::Info,
                "Prázdný source set",
                "Složka source setu existuje, ale nemá žádný kód ani resources.",
                None,
            ),
            check: empty_source_sets,
        },
        FnRule {
            meta: meta(
                "BUILD-017",
                Severity::Warning,
                "Zastaralá vlastnost v gradle.properties",
                "Vlastnost už Kotlin Gradle plugin nepodporuje nebo ignoruje.",
                Some("https://kotlinlang.org/docs/multiplatform-compatibility-guide.html"),
            ),
            check: deprecated_properties,
        },
        FnRule {
            meta: meta(
                "BUILD-018",
                Severity::Info,
                "Starý způsob aplikace pluginů (buildscript, apply plugin)",
                "Bloky buildscript { classpath } a apply plugin: obcházejí plugins { } a version catalog, zpomalují konfiguraci a nefungují s nimi typově bezpečné accessory.",
                Some("https://docs.gradle.org/current/userguide/plugins.html#sec:old_plugin_application"),
            ),
            check: legacy_plugin_application,
        },
        FnRule {
            meta: meta(
                "BUILD-019",
                Severity::Warning,
                "Repozitář JCenter",
                "JCenter je od roku 2021 jen pro čtení a postupně se vypíná. Build, který z něj něco stahuje, může kdykoli přestat fungovat.",
                Some("https://blog.gradle.org/jcenter-shutdown"),
            ),
            check: jcenter,
        },
        FnRule {
            meta: meta(
                "BUILD-020",
                Severity::Warning,
                "Zastaralá verze Gradle",
                "Starý Gradle nepodporuje současný Kotlin Gradle plugin, configuration cache ani nové JDK.",
                Some("https://docs.gradle.org/current/userguide/compatibility.html"),
            ),
            check: old_gradle,
        },
    ];
    list.into_iter()
        .map(|r| Box::new(r) as Box<dyn Rule>)
        .collect()
}

fn gradle_wrapper(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    if p.wrapper_properties.is_none() {
        out.push(
            meta.finding("Chybí gradle/wrapper/gradle-wrapper.properties.")
                .fix(
                    "Spusť `gradle wrapper --gradle-version <verze>` a soubory wrapperu commitni.",
                ),
        );
    }
    if (p.has_gradlew || p.has_gradlew_bat) && !p.has_wrapper_jar {
        out.push(
            meta.finding("Chybí gradle/wrapper/gradle-wrapper.jar, skripty gradlew bez něj Gradle nespustí.")
                .fix("Spusť `gradle wrapper` a commitni i gradle-wrapper.jar (zkontroluj, že ho .gitignore nevyřazuje přes `*.jar`).")
                .at(crate::project::WRAPPER_JAR, None),
        );
    }
    if !p.has_gradlew && !p.has_gradlew_bat {
        out.push(
            meta.finding("V kořeni projektu chybí skripty gradlew a gradlew.bat.")
                .fix("Spusť `gradle wrapper` a commitni gradlew, gradlew.bat i složku gradle/wrapper."),
        );
    } else if !p.has_gradlew {
        out.push(
            meta.finding("Chybí skript gradlew, build na macOS a Linuxu (i v CI) nepůjde spustit.")
                .severity(Severity::Warning)
                .fix("Spusť `gradle wrapper` a commitni i gradlew."),
        );
    } else if !p.has_gradlew_bat {
        out.push(
            meta.finding("Chybí skript gradlew.bat, build na Windows nepůjde spustit.")
                .severity(Severity::Warning)
                .fix("Spusť `gradle wrapper` a commitni i gradlew.bat."),
        );
    }
    out
}

/// Minimální verze Gradle pro danou řadu AGP (major.minor).
pub fn min_gradle_for_agp(agp: &Version) -> Option<&'static str> {
    let table: &[((u64, u64), &str)] = &[
        ((7, 0), "7.0"),
        ((7, 1), "7.2"),
        ((7, 2), "7.3.3"),
        ((7, 3), "7.4"),
        ((7, 4), "7.5"),
        ((8, 0), "8.0"),
        ((8, 1), "8.0"),
        ((8, 2), "8.2"),
        ((8, 3), "8.4"),
        ((8, 4), "8.6"),
        ((8, 5), "8.7"),
        ((8, 6), "8.7"),
        ((8, 7), "8.9"),
        ((8, 8), "8.10.2"),
        ((8, 9), "8.11.1"),
        ((8, 10), "8.11.1"),
        ((8, 11), "8.13"),
        ((8, 12), "8.13"),
        ((8, 13), "8.13"),
    ];
    let key = (agp.major(), agp.minor());
    // Novější řady AGP zatím tabulka nezná, raději nic nehlásit než hlásit špatně.
    if agp.major() > 8 {
        return None;
    }
    table.iter().rev().find(|(k, _)| *k <= key).map(|(_, g)| *g)
}

fn wrapper_location(p: &Project) -> Option<(PathBuf, Option<u32>)> {
    let w = p.wrapper_properties.as_ref()?;
    Some((w.path.clone(), w.value.line_of("distributionUrl")))
}

fn agp_needs_newer_gradle(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let (Some(agp), Some(gradle)) = (p.agp_version(), p.gradle_version()) else {
        return Vec::new();
    };
    let Some(min) = min_gradle_for_agp(&agp) else {
        return Vec::new();
    };
    if gradle.at_least(min) {
        return Vec::new();
    }
    let mut f = meta
        .finding(format!(
            "Android Gradle Plugin {agp} potřebuje Gradle {min} nebo novější, wrapper má {gradle}."
        ))
        .fix(format!(
            "Spusť `./gradlew wrapper --gradle-version {min}` (nebo novější), případně sniž verzi AGP."
        ));
    if let Some((file, line)) = wrapper_location(p) {
        f = f.at(file, line);
    }
    vec![f]
}

fn old_kotlin(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let Some(k) = p.kotlin_version() else {
        return Vec::new();
    };
    if k.at_least("2.0.0") {
        return Vec::new();
    }
    let severity = if k.at_least("1.9.20") {
        Severity::Warning
    } else {
        Severity::Error
    };
    let msg = if severity == Severity::Error {
        format!("Kotlin {k} je starší než 1.9.20, kdy se KMP stal stabilním.")
    } else {
        format!("Projekt používá Kotlin {k}, aktuální řada je 2.x.")
    };
    vec![with_catalog_version(
        p,
        "kotlin",
        meta.finding(msg)
            .severity(severity)
            .fix("Aktualizuj Kotlin na 2.x (a s ním KSP, Compose compiler plugin a Compose Multiplatform)."),
    )]
}

/// Doplní umístění `[versions] <key>` v catalogu, pokud existuje.
fn with_catalog_version(p: &Project, key: &str, f: Finding) -> Finding {
    match &p.catalog {
        Some(c) if c.value.versions.contains_key(key) => {
            let line = c.value.lines.get(&format!("versions.{key}")).copied();
            f.at(c.path.clone(), line)
        }
        _ => f,
    }
}

static COMPOSE_FEATURE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bcompose\s*=\s*true\b").unwrap());

/// Používá modul Compose (Multiplatform plugin, nebo `buildFeatures { compose = true }`)?
fn module_uses_compose(m: &crate::project::Module) -> bool {
    m.has_plugin(COMPOSE_MP_PLUGIN)
        || m.script.as_ref().is_some_and(|s| {
            COMPOSE_FEATURE
                .find_iter(&s.code)
                .any(|mm| s.is_inside(mm.start(), "buildFeatures"))
        })
}

fn missing_compose_compiler(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let Some(k) = p.kotlin_version() else {
        return Vec::new();
    };
    if !k.at_least("2.0.0") {
        return Vec::new();
    }
    let mut out = Vec::new();
    for m in &p.modules {
        if module_uses_compose(m) && !m.has_plugin(COMPOSE_COMPILER_PLUGIN) {
            let mut f = meta
                .finding(format!(
                    "Modul {} používá Compose s Kotlinem {k}, ale nemá plugin {COMPOSE_COMPILER_PLUGIN}.",
                    m.display_name()
                ))
                .fix(format!(
                    "Do catalogu přidej `composeCompiler = {{ id = \"{COMPOSE_COMPILER_PLUGIN}\", version.ref = \"kotlin\" }}` a do pluginů modulu `alias(libs.plugins.composeCompiler)`."
                ));
            if let Some(b) = &m.build_file {
                f = f.at(b.clone(), None);
            }
            out.push(f);
        }
    }
    out
}

fn compose_compiler_version(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let (Some(k), Some(cc)) = (
        p.kotlin_version(),
        p.plugin_version(COMPOSE_COMPILER_PLUGIN),
    ) else {
        return Vec::new();
    };
    if k == cc {
        return Vec::new();
    }
    let mut f = meta
        .finding(format!(
            "Compose compiler plugin má verzi {cc}, ale Kotlin {k}."
        ))
        .fix("V catalogu nastav pluginu `version.ref = \"kotlin\"`, aby verze byly vždy stejné.");
    if let Some(c) = &p.catalog {
        if let Some((alias, _)) = c
            .value
            .plugins
            .iter()
            .find(|(_, pl)| pl.id == COMPOSE_COMPILER_PLUGIN)
        {
            let line = c.value.lines.get(&format!("plugins.{alias}")).copied();
            f = f.at(c.path.clone(), line);
        }
    }
    vec![f]
}

fn compose_mp_vs_kotlin(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let (Some(k), Some(cmp)) = (p.kotlin_version(), p.compose_mp_version()) else {
        return Vec::new();
    };
    if !k.at_least("2.0.0") || cmp.at_least("1.6.10") {
        return Vec::new();
    }
    vec![meta
        .finding(format!(
            "Compose Multiplatform {cmp} nefunguje s Kotlinem {k}."
        ))
        .fix("Aktualizuj Compose Multiplatform aspoň na 1.6.10, ideálně na nejnovější verzi.")]
}

static KOTLIN_OPTIONS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bkotlinOptions\b").unwrap());

fn kotlin_options(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for m in &p.modules {
        let (Some(s), Some(b)) = (&m.script, &m.build_file) else {
            continue;
        };
        for line in s.find_lines(&KOTLIN_OPTIONS) {
            out.push(
                meta.finding(format!("{} používá kotlinOptions.", m.display_name()))
                    .fix("Nahraď `kotlinOptions { jvmTarget = \"17\" }` za `compilerOptions { jvmTarget.set(JvmTarget.JVM_17) }`.")
                    .at(b.clone(), Some(line)),
            );
        }
    }
    out
}

fn old_android_target(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let kotlin2 = p.kotlin_version().is_some_and(|k| k.at_least("2.0.0"));
    let mut out = Vec::new();
    for m in p.multiplatform_modules() {
        let (Some(s), Some(b)) = (&m.script, &m.build_file) else {
            continue;
        };
        for t in s.targets.iter().filter(|t| t.kind == "android") {
            let mut f = meta
                .finding(format!("{} deklaruje target android().", m.display_name()))
                .fix("Přejmenuj `android()` na `androidTarget()`.")
                .at(b.clone(), Some(t.line));
            if kotlin2 {
                f = f.severity(Severity::Error);
            }
            out.push(f);
        }
    }
    out
}

static DEPENDS_ON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bdependsOn\s*\(").unwrap());

fn manual_hierarchy(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for m in p.multiplatform_modules() {
        let (Some(s), Some(b)) = (&m.script, &m.build_file) else {
            continue;
        };
        let lines: Vec<u32> = DEPENDS_ON
            .find_iter(&s.code)
            .filter(|mm| s.is_inside(mm.start(), "sourceSets"))
            .map(|mm| s.line_at(mm.start()))
            .collect();
        if let Some(first) = lines.first() {
            out.push(
                meta.finding(format!(
                    "{} skládá source sety ručně přes dependsOn ({}×).",
                    m.display_name(),
                    lines.len()
                ))
                .fix("Smaž `val iosMain by creating { dependsOn(commonMain) }` a podobné bloky. Default hierarchy template je vytvoří sám, závislosti pak piš do `iosMain.dependencies { }`.")
                .at(b.clone(), Some(*first)),
            );
        }
    }
    out
}

fn missing_simulator_arm64(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for m in p.multiplatform_modules() {
        let (Some(s), Some(b)) = (&m.script, &m.build_file) else {
            continue;
        };
        let kinds: BTreeSet<&str> = s.targets.iter().map(|t| t.kind.as_str()).collect();
        let has_ios = kinds.contains("iosArm64") || kinds.contains("iosX64");
        if has_ios && !kinds.contains("iosSimulatorArm64") {
            let line = s
                .targets
                .iter()
                .find(|t| t.kind.starts_with("ios"))
                .map(|t| t.line);
            out.push(
                meta.finding(format!(
                    "{} má iOS targety, ale ne iosSimulatorArm64.",
                    m.display_name()
                ))
                .fix("Přidej `iosSimulatorArm64()` vedle `iosArm64()`.")
                .at(b.clone(), line),
            );
        }
    }
    out
}

pub(crate) fn has_native_targets(p: &Project) -> bool {
    p.multiplatform_modules().any(|m| {
        m.script.as_ref().is_some_and(|s| {
            s.targets.iter().any(|t| {
                t.kind.starts_with("ios")
                    || t.kind.starts_with("macos")
                    || t.kind.starts_with("watchos")
                    || t.kind.starts_with("tvos")
            })
        })
    })
}

fn gradle_memory(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let recommended = if has_native_targets(p) { 4096 } else { 2048 };
    let Some(props) = &p.gradle_properties else {
        return vec![meta
            .finding("Projekt nemá gradle.properties, Gradle daemon běží s výchozí haldou 512 MB.")
            .fix(format!(
                "Vytvoř gradle.properties s `org.gradle.jvmargs=-Xmx{}g -Dfile.encoding=UTF-8`.",
                recommended / 1024
            ))];
    };
    let fix = format!(
        "Nastav `org.gradle.jvmargs=-Xmx{}g -Dfile.encoding=UTF-8` (a případně `kotlin.daemon.jvmOptions=-Xmx{}g`).",
        recommended / 1024,
        recommended / 1024
    );
    match props.value.get("org.gradle.jvmargs") {
        None => vec![meta
            .finding("V gradle.properties chybí org.gradle.jvmargs, Gradle daemon běží s výchozí haldou 512 MB.")
            .fix(fix)
            .at(props.path.clone(), None)],
        Some(args) => match xmx_megabytes(args) {
            Some(mb) if mb < recommended => vec![meta
                .finding(format!(
                    "Gradle daemon má haldu {mb} MB, pro tento projekt je doporučeno aspoň {recommended} MB."
                ))
                .severity(if mb < 2048 { Severity::Warning } else { Severity::Info })
                .fix(fix)
                .at(props.path.clone(), props.value.line_of("org.gradle.jvmargs"))],
            _ => Vec::new(),
        },
    }
}

fn build_speed_flags(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let flags = [
        ("org.gradle.caching", "build cache"),
        ("org.gradle.configuration-cache", "configuration cache"),
        ("org.gradle.parallel", "paralelní build"),
    ];
    let props = p.gradle_properties.as_ref();
    let missing: Vec<(&str, &str)> = flags
        .into_iter()
        .filter(|(key, _)| {
            let v = props.and_then(|pr| pr.value.get_bool(key));
            // `org.gradle.unsafe.configuration-cache` je starší název.
            let legacy = *key == "org.gradle.configuration-cache"
                && props.and_then(|pr| pr.value.get_bool("org.gradle.unsafe.configuration-cache"))
                    == Some(true);
            v != Some(true) && !legacy
        })
        .collect();
    if missing.is_empty() {
        return Vec::new();
    }
    let names: Vec<&str> = missing.iter().map(|(_, n)| *n).collect();
    let lines: Vec<String> = missing.iter().map(|(k, _)| format!("{k}=true")).collect();
    let mut f = meta
        .finding(format!("Vypnuto: {}.", names.join(", ")))
        .fix(format!(
            "Do gradle.properties přidej:\n{}",
            lines.join("\n")
        ));
    if let Some(pr) = props {
        f = f.at(pr.path.clone(), None);
    }
    vec![f]
}

fn native_cache_disabled(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let Some(props) = &p.gradle_properties else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for key in props.value.keys() {
        let is_cache_key =
            key == "kotlin.native.cacheKind" || key.starts_with("kotlin.native.cacheKind.");
        if is_cache_key && props.value.get(key) == Some("none") {
            {
                out.push(
                    meta.finding(format!("{key}=none vypíná cache Kotlin/Native."))
                        .fix("Řádek smaž. Pokud byl workaround na starou chybu, ověř, že s aktuálním Kotlinem už není potřeba.")
                        .at(props.path.clone(), props.value.line_of(key)),
                );
            }
        }
    }
    out
}

static PLUGIN_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\b(?:id|kotlin)\s*\(\s*"[^"]+"\s*\)\s*version\s*"[^"]+""#).unwrap()
});

fn hardcoded_versions(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    if p.catalog.is_none() {
        return Vec::new();
    }
    let mut out = Vec::new();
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
                out.push(
                    meta.finding(format!(
                        "{group}:{name}:{v} je napsaná přímo v build skriptu."
                    ))
                    .fix("Přesuň knihovnu do gradle/libs.versions.toml a použij `libs.<alias>`.")
                    .at(b.clone(), Some(d.line)),
                );
            }
        }
        for line in s.find_lines(&PLUGIN_VERSION) {
            out.push(
                meta.finding("Verze pluginu je napsaná přímo v build skriptu.")
                    .fix("Přidej plugin do sekce [plugins] v catalogu a použij `alias(libs.plugins.<alias>)`.")
                    .at(b.clone(), Some(line)),
            );
        }
    }
    out
}

static LIBS_ACCESSOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\blibs\.([A-Za-z0-9_.]+)").unwrap());

fn unused_catalog_entries(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let Some(catalog) = &p.catalog else {
        return Vec::new();
    };
    // Accessory ze všech Gradle skriptů v projektu (včetně build-logic, buildSrc a convention pluginů).
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut scan = |text: &str| {
        for c in LIBS_ACCESSOR.captures_iter(text) {
            let acc = c[1].trim_end_matches(".get");
            used.insert(normalize_alias(acc));
            // `libs.findLibrary("x")` apod. jsou dynamické, ty Vitals neumí vyhodnotit.
        }
    };
    let mut dynamic_lookup = false;
    walk_files(&p.root, std::path::Path::new(""), &mut |rel| {
        let name = rel.to_string_lossy();
        if name.ends_with(".gradle.kts") || name.ends_with(".gradle") || is_build_logic_kt(rel) {
            if let Some(text) = p.read_to_string(rel) {
                if text.contains("findLibrary(") || text.contains("findPlugin(") {
                    dynamic_lookup = true;
                }
                scan(&text);
            }
        }
    });
    if dynamic_lookup {
        return Vec::new();
    }
    let bundled: BTreeSet<&String> = catalog
        .value
        .bundles
        .iter()
        .filter(|(alias, _)| used.contains(&normalize_alias(&format!("bundles.{alias}"))))
        .flat_map(|(_, libs)| libs)
        .collect();

    let mut out = Vec::new();
    for alias in catalog.value.libraries.keys() {
        if used.contains(&normalize_alias(alias)) || bundled.contains(alias) {
            continue;
        }
        let line = catalog
            .value
            .lines
            .get(&format!("libraries.{alias}"))
            .copied();
        out.push(
            meta.finding(format!("Knihovna `{alias}` se nikde nepoužívá."))
                .fix("Pokud ji opravdu nic nepotřebuje, smaž ji z catalogu.")
                .at(catalog.path.clone(), line),
        );
    }
    for alias in catalog.value.plugins.keys() {
        if used.contains(&normalize_alias(&format!("plugins.{alias}"))) {
            continue;
        }
        let line = catalog
            .value
            .lines
            .get(&format!("plugins.{alias}"))
            .copied();
        out.push(
            meta.finding(format!("Plugin `{alias}` se nikde nepoužívá."))
                .fix("Pokud ho opravdu nic nepotřebuje, smaž ho z catalogu.")
                .at(catalog.path.clone(), line),
        );
    }
    out
}

fn is_build_logic_kt(rel: &std::path::Path) -> bool {
    let s = rel.to_string_lossy().replace('\\', "/");
    (s.starts_with("buildSrc/")
        || s.starts_with("build-logic/")
        || s.starts_with("convention-plugins/"))
        && s.ends_with(".kt")
}

fn empty_source_sets(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for m in &p.modules {
        for set in m.source_sets.values() {
            if set.code_file_count() > 0 {
                continue;
            }
            let mut any_file = false;
            walk_files(&p.root, &set.dir, &mut |f| {
                // `.gitkeep` jen drží prázdnou složku v gitu.
                if f.file_name().is_none_or(|n| n != ".gitkeep") {
                    any_file = true;
                }
            });
            if !any_file {
                out.push(
                    meta.finding(format!(
                        "Source set {} v {} je prázdný.",
                        set.name,
                        m.display_name()
                    ))
                    .fix("Prázdnou složku smaž, nebo do ní přidej kód.")
                    .at(set.dir.clone(), None),
                );
            }
        }
    }
    out
}

fn deprecated_properties(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let Some(props) = &p.gradle_properties else {
        return Vec::new();
    };
    let deprecated: &[(&str, &str)] = &[
        (
            "kotlin.mpp.enableGranularSourceSetsMetadata",
            "Hierarchické source sety jsou zapnuté vždy.",
        ),
        (
            "kotlin.native.enableDependencyPropagation",
            "Commonizace platformních knihoven je zapnutá vždy.",
        ),
        (
            "kotlin.mpp.enableCompatibilityMetadataVariant",
            "Kompatibilní metadata varianta už neexistuje.",
        ),
        (
            "kotlin.mpp.androidSourceSetLayoutVersion",
            "Starý layout Android source setů byl odstraněn.",
        ),
        (
            "kotlin.mpp.enableCInteropCommonization",
            "Commonizace cinteropů je zapnutá vždy.",
        ),
        (
            "kotlin.mpp.hierarchicalStructureSupport",
            "Hierarchická struktura je zapnutá vždy.",
        ),
        (
            "kotlin.native.binary.memoryModel",
            "Starý memory model byl odstraněn, nový je jediný.",
        ),
        (
            "kotlin.mpp.stability.nowarn",
            "KMP je stabilní, vlastnost nic nedělá.",
        ),
        (
            "android.enableJetifier",
            "Jetifier je potřeba jen pro staré knihovny se support library a zpomaluje build.",
        ),
    ];
    let mut out = Vec::new();
    for (key, reason) in deprecated {
        if props.value.get(key).is_some() {
            out.push(
                meta.finding(format!("{key} je zastaralá. {reason}"))
                    .fix(format!("Smaž řádek `{key}` z gradle.properties."))
                    .at(props.path.clone(), props.value.line_of(key)),
            );
        }
    }
    out
}

static APPLY_PLUGIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*apply\s*(?:\(\s*)?plugin\s*[:=]\s*["']([^"']+)["']"#).unwrap()
});
static CLASSPATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\bclasspath\s*\(?\s*["'(]"#).unwrap());

fn legacy_plugin_application(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for m in &p.modules {
        let (Some(s), Some(b)) = (&m.script, &m.build_file) else {
            continue;
        };
        let classpath = CLASSPATH
            .find_iter(&s.code)
            .find(|mm| s.is_inside(mm.start(), "buildscript"))
            .map(|mm| s.line_at(mm.start()));
        let applied: Vec<(String, u32)> = APPLY_PLUGIN
            .captures_iter(&s.code)
            .map(|c| (c[1].to_string(), s.line_at(c.get(0).unwrap().start())))
            .collect();
        if let Some(line) = classpath {
            out.push(
                meta.finding(format!(
                    "{} načítá pluginy přes buildscript {{ classpath }}.",
                    m.display_name()
                ))
                .fix("Pluginy deklaruj v kořenovém `plugins { alias(libs.plugins.x) apply false }` a v modulech `plugins { alias(libs.plugins.x) }`, blok buildscript smaž.")
                .at(b.clone(), Some(line)),
            );
        }
        if let Some((_, line)) = applied.first() {
            let names: Vec<&str> = applied.iter().map(|(n, _)| n.as_str()).collect();
            out.push(
                meta.finding(format!(
                    "{} aplikuje pluginy přes apply plugin ({}).",
                    m.display_name(),
                    names.join(", ")
                ))
                .fix("Přesuň je do bloku `plugins { }` na začátku build skriptu.")
                .at(b.clone(), Some(*line)),
            );
        }
    }
    out
}

static JCENTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bjcenter\s*\(\s*\)").unwrap());

fn jcenter(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    let fix = "Smaž `jcenter()`, místo něj stačí `mavenCentral()` (a `google()` pro Android). Knihovny, které byly jen na JCenter, nahraď.";
    if let Some(settings) = &p.settings {
        if let Some(text) = p.read_to_string(&settings.path) {
            let code = crate::gradle::buildscript::strip_comments(&text);
            if let Some(m) = JCENTER.find(&code) {
                let line = code[..m.start()].matches('\n').count() as u32 + 1;
                out.push(
                    meta.finding("settings používá repozitář jcenter().")
                        .fix(fix)
                        .at(settings.path.clone(), Some(line)),
                );
            }
        }
    }
    for m in &p.modules {
        let (Some(s), Some(b)) = (&m.script, &m.build_file) else {
            continue;
        };
        if let Some(line) = s.find_lines(&JCENTER).first() {
            out.push(
                meta.finding(format!("{} používá repozitář jcenter().", m.display_name()))
                    .fix(fix)
                    .at(b.clone(), Some(*line)),
            );
        }
    }
    out
}

/// Nejstarší Gradle, který Vitals nehlásí.
const MIN_GRADLE: &str = "8.0";

fn old_gradle(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let Some(g) = p.gradle_version() else {
        return Vec::new();
    };
    let loc = wrapper_location(p);
    let at = |f: Finding| match &loc {
        Some((file, line)) => f.at(file.clone(), *line),
        None => f,
    };
    // Kotlin Gradle plugin 2.x vyžaduje Gradle 7.6.3.
    if let Some(k) = p.kotlin_version().filter(|k| k.at_least("2.0.0")) {
        if !g.at_least("7.6.3") {
            return vec![at(meta
                .finding(format!(
                    "Kotlin {k} vyžaduje Gradle 7.6.3 nebo novější, wrapper má {g}."
                ))
                .severity(Severity::Error)
                .fix(
                    "Spusť `./gradlew wrapper --gradle-version 8.14` (nebo novější).",
                ))];
        }
    }
    if g.at_least(MIN_GRADLE) {
        return Vec::new();
    }
    vec![at(meta
        .finding(format!("Projekt používá Gradle {g}, aktuální řada je 8.x a 9.x."))
        .fix("Spusť `./gradlew wrapper --gradle-version 8.14` (nebo novější) a ověř, že build projde."))]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agp_table() {
        let v = |s| Version::parse(s).unwrap();
        assert_eq!(min_gradle_for_agp(&v("8.7.3")), Some("8.9"));
        assert_eq!(min_gradle_for_agp(&v("8.2.0")), Some("8.2"));
        assert_eq!(min_gradle_for_agp(&v("8.13.1")), Some("8.13"));
        assert_eq!(min_gradle_for_agp(&v("9.0.0")), None);
        assert_eq!(min_gradle_for_agp(&v("4.2.0")), None);
    }
}
