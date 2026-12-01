//! Oblast `ios`: Xcode projekt a závislosti iOS aplikace.
//!
//! Pravidla čtou jen statické soubory (`project.pbxproj`, `Package.swift`,
//! `Package.resolved`, `Podfile`), takže běží i na Windows. Platí pro čistý iOS
//! projekt i pro `iosApp` v KMP projektu.

use super::{FnRule, Rule, RuleMeta, RuleScope};
use crate::finding::{Area, Finding, Severity};
use crate::project::{IosApp, Project};
use crate::version::Version;
use crate::xcode;

use std::sync::LazyLock;

use regex::Regex;

const fn meta(
    id: &'static str,
    severity: Severity,
    title: &'static str,
    why: &'static str,
    docs: Option<&'static str>,
) -> RuleMeta {
    RuleMeta {
        id,
        area: Area::Ios,
        severity,
        title,
        why,
        docs,
        fast: true,
        scope: RuleScope::Xcode,
    }
}

/// Nejnižší deployment target, který podporuje aktuální Xcode (16).
const MIN_SUPPORTED_IOS: &str = "12.0";

pub fn rules() -> Vec<Box<dyn Rule>> {
    let list: Vec<FnRule> = vec![
        FnRule {
            meta: meta(
                "IOS-001",
                Severity::Warning,
                "SPM závislosti nemají zamčené verze (Package.resolved)",
                "Bez Package.resolved v gitu si každý počítač a CI vyřeší jiné verze balíčků. Build pak jinde padá nebo se chová jinak.",
                Some("https://developer.apple.com/documentation/xcode/adding-package-dependencies-to-your-app"),
            ),
            check: package_resolved,
        },
        FnRule {
            meta: meta(
                "IOS-002",
                Severity::Warning,
                "SPM závislost na větvi",
                "Závislost na větvi (branch) se mění pod rukama. Stejný commit projektu se zítra může postavit s jiným kódem knihovny.",
                Some("https://developer.apple.com/documentation/packagedescription/package/dependency"),
            ),
            check: branch_dependency,
        },
        FnRule {
            meta: meta(
                "IOS-003",
                Severity::Warning,
                "CocoaPods nejsou zamčené nebo nainstalované",
                "Podfile.lock drží verze podů pro všechny stejné. Bez .xcworkspace (vznikne po `pod install`) se projekt v Xcode neotevře se závislostmi.",
                Some("https://guides.cocoapods.org/using/using-cocoapods.html"),
            ),
            check: cocoapods,
        },
        FnRule {
            meta: meta(
                "IOS-004",
                Severity::Warning,
                "Rozdílný deployment target",
                "Targety nebo konfigurace s jiným IPHONEOS_DEPLOYMENT_TARGET se chovají různě (Debug projde, Release ne) a framework z KMP musí sedět s aplikací.",
                Some("https://developer.apple.com/documentation/xcode/build-settings-reference#iOS-Deployment-Target"),
            ),
            check: deployment_target_mismatch,
        },
        FnRule {
            meta: meta(
                "IOS-005",
                Severity::Warning,
                "Deployment target pod minimem Xcode",
                "Xcode 15 a novější umí stavět jen pro iOS 12 a výš. Nižší hodnota znamená varování při každém buildu a u knihoven i chyby linkování.",
                Some("https://developer.apple.com/support/xcode/"),
            ),
            check: deployment_target_too_low,
        },
        FnRule {
            meta: meta(
                "IOS-006",
                Severity::Warning,
                "Zastaralá verze Swiftu",
                "Swift 4 a staré swift-tools-version nepodporují současné knihovny ani Swift concurrency.",
                Some("https://www.swift.org/documentation/"),
            ),
            check: old_swift,
        },
        FnRule {
            meta: meta(
                "IOS-007",
                Severity::Error,
                "User script sandboxing blokuje build fázi s Gradle",
                "S ENABLE_USER_SCRIPT_SANDBOXING = YES nesmí skript v build fázi číst a zapisovat mimo deklarované soubory. Fáze, která volá ./gradlew (embedAndSignAppleFrameworkForXcode), pak spadne s „Sandbox: deny“.",
                Some("https://kotlinlang.org/docs/multiplatform/multiplatform-direct-integration.html"),
            ),
            check: script_sandboxing,
        },
        FnRule {
            meta: meta(
                "IOS-008",
                Severity::Info,
                "Xcode projekt nemá sdílené schéma",
                "Schémata, která Xcode vytvoří sám, leží v xcuserdata a nejsou v gitu. CI, xcodebuild a ostatní vývojáři je nevidí, takže `xcodebuild -scheme` i `vitals test` selžou.",
                Some("https://developer.apple.com/documentation/xcode/customizing-the-build-schemes-for-a-project"),
            ),
            check: shared_scheme,
        },
        FnRule {
            meta: meta(
                "IOS-009",
                Severity::Warning,
                "Zapnutý bitcode",
                "Bitcode je od Xcode 14 deprecated, App Store ho nepřijímá a Kotlin/Native ho už neumí. ENABLE_BITCODE = YES jen zdržuje build a u KMP frameworku končí chybou.",
                Some("https://developer.apple.com/documentation/xcode-release-notes/xcode-14-release-notes"),
            ),
            check: bitcode,
        },
        FnRule {
            meta: meta(
                "IOS-010",
                Severity::Warning,
                "Vyřazená architektura arm64 (EXCLUDED_ARCHS, VALID_ARCHS)",
                "Vyřazení arm64 pro simulátor je obezlička z doby Intel Maců. Na Apple Silicon pak aplikace běží jen přes Rosettu, nebo se v simulátoru vůbec nespustí. VALID_ARCHS je od Xcode 12 deprecated.",
                Some("https://developer.apple.com/documentation/xcode/build-settings-reference#Excluded-Architectures"),
            ),
            check: excluded_archs,
        },
        FnRule {
            meta: meta(
                "IOS-011",
                Severity::Warning,
                "App Transport Security je vypnutá",
                "NSAllowsArbitraryLoads = true povolí nešifrované HTTP spojení na všechny domény. App Review to chce zdůvodnit a je to bezpečnostní riziko.",
                Some("https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity"),
            ),
            check: arbitrary_loads,
        },
        FnRule {
            meta: meta(
                "IOS-012",
                Severity::Warning,
                "Podfile nemá platformu nebo nesedí s deployment targetem",
                "Bez `platform :ios` si CocoaPods vybere výchozí verzi a pody se mohou postavit pro jiný iOS než aplikace. Nižší platforma než deployment target vede k varováním a chybám linkování.",
                Some("https://guides.cocoapods.org/syntax/podfile.html#platform"),
            ),
            check: podfile_platform,
        },
        FnRule {
            meta: meta(
                "IOS-013",
                Severity::Info,
                ".gitignore nevyřazuje xcuserdata",
                "xcuserdata obsahuje osobní nastavení Xcode (otevřené soubory, breakpointy, lokální schémata). V gitu vyrábí zbytečné konflikty.",
                Some("https://github.com/github/gitignore/blob/main/Swift.gitignore"),
            ),
            check: gitignore_xcuserdata,
        },
        FnRule {
            meta: meta(
                "IOS-014",
                Severity::Info,
                "Závislosti přes Carthage",
                "Carthage se už téměř nevyvíjí a většina knihoven dnes podporuje Swift Package Manager, který je přímo v Xcode.",
                Some("https://developer.apple.com/documentation/xcode/adding-package-dependencies-to-your-app"),
            ),
            check: carthage,
        },
        FnRule {
            meta: meta(
                "IOS-015",
                Severity::Warning,
                "KMP framework není napojený na iOS aplikaci",
                "iOS aplikace musí sdílený Kotlin kód dostat jako framework: build fází s embedAndSignAppleFrameworkForXcode, přes CocoaPods plugin, nebo jako XCFramework/SPM balíček. Jinak Swift nevidí `import Shared`.",
                Some("https://kotlinlang.org/docs/multiplatform/multiplatform-ios-integration-overview.html"),
            )
            .kmp_only(),
            check: kmp_framework_integration,
        },
        FnRule {
            meta: meta(
                "IOS-016",
                Severity::Error,
                "Build fáze v Xcode volá neexistující Gradle modul",
                "Skript v build fázi volá task modulu, který v settings.gradle(.kts) není (typicky po přejmenování `shared` na `composeApp`). iOS build pak spadne na „project not found“.",
                Some("https://kotlinlang.org/docs/multiplatform/multiplatform-direct-integration.html"),
            )
            .kmp_only(),
            check: embed_task_module,
        },
        FnRule {
            meta: meta(
                "IOS-017",
                Severity::Warning,
                "Framework má vyšší deployment target než aplikace",
                "Framework z KMP (cocoapods.ios.deploymentTarget) nejde nalinkovat do aplikace, která podporuje starší iOS. Xcode build skončí varováním nebo chybou linkeru.",
                Some("https://kotlinlang.org/docs/multiplatform/multiplatform-cocoapods-overview.html"),
            )
            .kmp_only(),
            check: cocoapods_deployment_target,
        },
    ];
    list.into_iter()
        .map(|r| Box::new(r) as Box<dyn Rule>)
        .collect()
}

fn app_label(app: &IosApp) -> String {
    app.name().unwrap_or_else(|| {
        if app.dir.as_os_str().is_empty() {
            "iOS aplikace".into()
        } else {
            app.dir.display().to_string()
        }
    })
}

/// Ignoruje `.gitignore` v kořeni nebo ve složce aplikace `Package.resolved`?
fn gitignores_package_resolved(p: &Project, app: &IosApp) -> Option<(std::path::PathBuf, u32)> {
    let mut candidates = vec![std::path::PathBuf::from(".gitignore")];
    if !app.dir.as_os_str().is_empty() {
        candidates.push(app.dir.join(".gitignore"));
    }
    for c in candidates {
        let Some(text) = p.read_to_string(&c) else {
            continue;
        };
        for (i, line) in text.lines().enumerate() {
            let l = line.trim();
            if !l.starts_with('#') && !l.starts_with('!') && l.contains("Package.resolved") {
                return Some((c, i as u32 + 1));
            }
        }
    }
    None
}

fn package_resolved(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for app in &p.ios_apps {
        let remote_in_project = app.pbxproj.as_ref().is_some_and(|x| !x.packages.is_empty());
        // Knihovna (jen Package.swift bez Xcode projektu) Package.resolved commitovat nemusí.
        let app_package = app.xcodeproj.is_some() || app.workspace.is_some();
        let remote_in_package = app_package
            && app
                .package
                .as_ref()
                .is_some_and(|pk| !pk.dependency_lines.is_empty());
        if !remote_in_project && !remote_in_package {
            continue;
        }
        if let Some((file, line)) = gitignores_package_resolved(p, app) {
            out.push(
                meta.finding(format!(
                    "{} má SPM závislosti, ale .gitignore vyřazuje Package.resolved.",
                    app_label(app)
                ))
                .fix("Řádek z .gitignore smaž a Package.resolved commitni.")
                .at(file, Some(line)),
            );
        } else if app.package_resolved.is_none() {
            let mut f = meta
                .finding(format!(
                    "{} má SPM závislosti, ale v projektu chybí Package.resolved.",
                    app_label(app)
                ))
                .fix("Otevři projekt v Xcode (nebo spusť `xcodebuild -resolvePackageDependencies`) a vzniklý Package.resolved commitni.");
            if let Some(path) = app.pbxproj_path.clone() {
                f = f.at(path, None);
            }
            out.push(f);
        }
    }
    out
}

fn branch_dependency(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for app in &p.ios_apps {
        if let (Some(x), Some(path)) = (&app.pbxproj, &app.pbxproj_path) {
            for pkg in x
                .packages
                .iter()
                .filter(|k| k.kind.as_deref() == Some("branch"))
            {
                out.push(
                    meta.finding(format!("Balíček {} je závislý na větvi.", pkg.url))
                        .fix("V Xcode (Package Dependencies) nastav pravidlo Up to Next Major Version, nebo pevnou verzi.")
                        .at(path.clone(), Some(pkg.line)),
                );
            }
        }
        if let Some(pk) = &app.package {
            for line in &pk.branch_lines {
                out.push(
                    meta.finding("Package.swift má závislost na větvi.")
                        .fix("Místo `branch: \"main\"` použij `from: \"1.2.0\"` nebo `exact:`.")
                        .at(pk.path.clone(), Some(*line)),
                );
            }
        }
    }
    out
}

fn cocoapods(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for app in &p.ios_apps {
        let Some(podfile) = &app.podfile else {
            continue;
        };
        if app.podfile_lock.is_none() {
            out.push(
                meta.finding(format!(
                    "{} má Podfile, ale chybí Podfile.lock.",
                    app_label(app)
                ))
                .fix("Spusť `pod install` a Podfile.lock commitni.")
                .at(podfile.clone(), None),
            );
        }
        if app.workspace.is_none() {
            out.push(
                meta.finding(format!(
                    "{} má Podfile, ale chybí .xcworkspace, CocoaPods nejsou nainstalované.",
                    app_label(app)
                ))
                .fix("Spusť `pod install` a dál otevírej .xcworkspace, ne .xcodeproj.")
                .at(podfile.clone(), None),
            );
        }
    }
    out
}

fn deployment_target_mismatch(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for app in &p.ios_apps {
        let (Some(x), Some(path)) = (&app.pbxproj, &app.pbxproj_path) else {
            continue;
        };
        let values: Vec<&xcode::Setting> = x.setting_values("IPHONEOS_DEPLOYMENT_TARGET").collect();
        let mut distinct: Vec<Version> = values
            .iter()
            .filter_map(|s| Version::parse(&s.value))
            .collect();
        distinct.sort();
        distinct.dedup();
        if distinct.len() > 1 {
            let list: Vec<String> = distinct.iter().map(|v| v.to_string()).collect();
            out.push(
                meta.finding(format!(
                    "{} má v různých targetech nebo konfiguracích deployment target {}.",
                    app_label(app),
                    list.join(", ")
                ))
                .fix("Nastav IPHONEOS_DEPLOYMENT_TARGET jen jednou na úrovni projektu a v targetech ho smaž, nebo ho všude sjednoť.")
                .at(path.clone(), values.first().map(|s| s.line)),
            );
        }
    }
    out
}

fn deployment_target_too_low(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for app in &p.ios_apps {
        let (Some(x), Some(path)) = (&app.pbxproj, &app.pbxproj_path) else {
            continue;
        };
        let low = x
            .setting_values("IPHONEOS_DEPLOYMENT_TARGET")
            .filter_map(|s| Version::parse(&s.value).map(|v| (v, s.line)))
            .filter(|(v, _)| !v.at_least(MIN_SUPPORTED_IOS))
            .min_by(|a, b| a.0.cmp(&b.0));
        if let Some((v, line)) = low {
            out.push(
                meta.finding(format!(
                    "{} má deployment target iOS {v}, Xcode podporuje nejméně iOS {MIN_SUPPORTED_IOS}.",
                    app_label(app)
                ))
                .fix("Zvyš IPHONEOS_DEPLOYMENT_TARGET aspoň na 12.0 (většina knihoven dnes chce 15.0 a víc).")
                .at(path.clone(), Some(line)),
            );
        }
    }
    out
}

fn old_swift(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for app in &p.ios_apps {
        if let (Some(x), Some(path)) = (&app.pbxproj, &app.pbxproj_path) {
            let old = x
                .setting_values("SWIFT_VERSION")
                .filter_map(|s| Version::parse(&s.value).map(|v| (v, s.line)))
                .filter(|(v, _)| v.major() < 5)
                .min_by(|a, b| a.0.cmp(&b.0));
            if let Some((v, line)) = old {
                out.push(
                    meta.finding(format!("{} používá Swift {v}.", app_label(app)))
                        .fix("V Build Settings nastav Swift Language Version aspoň na Swift 5 (Xcode nabídne migraci).")
                        .at(path.clone(), Some(line)),
                );
            }
        }
        if let Some(pk) = &app.package {
            if let Some(v) = pk.tools_version().filter(|v| !v.at_least("5.5")) {
                out.push(
                    meta.finding(format!("Package.swift má swift-tools-version {v}."))
                        .fix("Zvyš první řádek na `// swift-tools-version: 5.9` (nebo novější podle Xcode).")
                        .at(pk.path.clone(), Some(1)),
                );
            }
        }
    }
    out
}

fn script_sandboxing(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for app in &p.ios_apps {
        let (Some(x), Some(path)) = (&app.pbxproj, &app.pbxproj_path) else {
            continue;
        };
        let Some(sandbox) = x
            .setting_values("ENABLE_USER_SCRIPT_SANDBOXING")
            .find(|s| s.value == "YES")
        else {
            continue;
        };
        let gradle_phase = x
            .scripts
            .iter()
            .find(|s| s.script.contains("gradlew") || s.script.contains("embedAndSign"));
        if let Some(phase) = gradle_phase {
            out.push(
                meta.finding(format!(
                    "{}: build fáze {} volá Gradle, ale ENABLE_USER_SCRIPT_SANDBOXING je YES.",
                    app_label(app),
                    phase
                        .name
                        .as_deref()
                        .map(|n| format!("„{n}“"))
                        .unwrap_or_else(|| "se skriptem".into())
                ))
                .fix("V Build Settings nastav User Script Sandboxing na No (ENABLE_USER_SCRIPT_SANDBOXING = NO).")
                .at(path.clone(), Some(sandbox.line)),
            );
        }
    }
    out
}

fn shared_scheme(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for app in &p.ios_apps {
        let Some(proj) = &app.xcodeproj else { continue };
        if !app.schemes.is_empty() {
            continue;
        }
        out.push(
            meta.finding(format!("{} nemá žádné sdílené schéma.", app_label(app)))
                .fix("V Xcode otevři Product > Scheme > Manage Schemes, u schématu aplikace zaškrtni Shared a commitni složku xcshareddata/xcschemes.")
                .at(proj.clone(), None),
        );
    }
    out
}

fn bitcode(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for app in &p.ios_apps {
        let (Some(x), Some(path)) = (&app.pbxproj, &app.pbxproj_path) else {
            continue;
        };
        if let Some(s) = x
            .setting_values("ENABLE_BITCODE")
            .find(|s| s.value == "YES")
        {
            out.push(
                meta.finding(format!("{} má ENABLE_BITCODE = YES.", app_label(app)))
                    .fix("V Build Settings nastav Enable Bitcode na No, nebo řádek smaž (výchozí je No).")
                    .at(path.clone(), Some(s.line)),
            );
        }
    }
    out
}

fn excluded_archs(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for app in &p.ios_apps {
        let (Some(x), Some(path)) = (&app.pbxproj, &app.pbxproj_path) else {
            continue;
        };
        let excluded = x.settings.iter().find(|s| {
            s.key.starts_with("EXCLUDED_ARCHS")
                && s.value.split_whitespace().any(|a| a == "arm64")
                && (s.key == "EXCLUDED_ARCHS" || s.key.contains("iphonesimulator"))
        });
        if let Some(s) = excluded {
            out.push(
                meta.finding(format!(
                    "{} vyřazuje arm64 ({} = {}).",
                    app_label(app),
                    s.key,
                    s.value
                ))
                .fix("Nastavení smaž. Když ho potřebuje nějaká závislost, aktualizuj ji na verzi s podporou arm64 simulátoru (XCFramework).")
                .at(path.clone(), Some(s.line)),
            );
        }
        if let Some(s) = x.setting_values("VALID_ARCHS").next() {
            out.push(
                meta.finding(format!(
                    "{} nastavuje deprecated VALID_ARCHS.",
                    app_label(app)
                ))
                .fix("VALID_ARCHS smaž. Architektury řídí ARCHS (výchozí hodnota stačí).")
                .at(path.clone(), Some(s.line)),
            );
        }
    }
    out
}

static ARBITRARY_LOADS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<key>\s*NSAllowsArbitraryLoads\s*</key>\s*<true\s*/>").unwrap());

fn arbitrary_loads(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for app in &p.ios_apps {
        for plist in &app.info_plists {
            let Some(text) = p.read_to_string(plist) else {
                continue;
            };
            if let Some(m) = ARBITRARY_LOADS.find(&text) {
                let line = text[..m.start()].matches('\n').count() as u32 + 1;
                out.push(
                    meta.finding(format!("{} povoluje NSAllowsArbitraryLoads.", plist.display()))
                        .fix("Klíč smaž a výjimku povol jen pro konkrétní domény přes NSExceptionDomains (nejlépe jen v Debug konfiguraci).")
                        .at(plist.clone(), Some(line)),
                );
            }
        }
    }
    out
}

static POD_PLATFORM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^\s*platform\s+:ios\s*(?:,\s*['"]([\d.]+)['"])?"#).unwrap());

fn podfile_platform(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for app in &p.ios_apps {
        let Some(podfile) = &app.podfile else {
            continue;
        };
        let Some(text) = p.read_to_string(podfile) else {
            continue;
        };
        let Some(c) = POD_PLATFORM.captures(&text) else {
            out.push(
                meta.finding(format!("{} nemá `platform :ios`.", podfile.display()))
                    .fix("Na začátek Podfile přidej `platform :ios, '<deployment target aplikace>'`.")
                    .at(podfile.clone(), Some(1)),
            );
            continue;
        };
        let line = text[..c.get(0).unwrap().start()].matches('\n').count() as u32 + 1;
        let pod_v = c.get(1).and_then(|v| Version::parse(v.as_str()));
        let app_v = app
            .pbxproj
            .as_ref()
            .and_then(|x| xcode::min_version(x.setting_values("IPHONEOS_DEPLOYMENT_TARGET")));
        if let (Some(pv), Some(av)) = (pod_v, app_v) {
            if pv < av {
                out.push(
                    meta.finding(format!(
                        "Podfile má platform :ios {pv}, aplikace ale cílí na iOS {av}."
                    ))
                    .fix(format!(
                        "Nastav `platform :ios, '{av}'` a spusť `pod install`."
                    ))
                    .at(podfile.clone(), Some(line)),
                );
            }
        }
    }
    out
}

fn gitignore_xcuserdata(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for app in &p.ios_apps {
        if app.xcodeproj.is_none() && app.workspace.is_none() {
            continue;
        }
        let mut candidates = vec![std::path::PathBuf::from(".gitignore")];
        if !app.dir.as_os_str().is_empty() {
            candidates.push(app.dir.join(".gitignore"));
        }
        let texts: Vec<String> = candidates
            .iter()
            .filter_map(|c| p.read_to_string(c))
            .collect();
        // Bez .gitignore neví Vitals, jestli projekt git vůbec používá.
        if texts.is_empty() {
            continue;
        }
        if texts.iter().any(|t| t.contains("xcuserdata")) {
            continue;
        }
        out.push(
            meta.finding(format!("{}: .gitignore nevyřazuje xcuserdata.", app_label(app)))
                .fix("Do .gitignore přidej `xcuserdata/` (a `DerivedData/`, `*.xcuserstate`). Už commitnuté soubory odeber přes `git rm -r --cached`.")
                .at(".gitignore", None),
        );
    }
    out
}

fn carthage(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    p.ios_apps
        .iter()
        .filter_map(|app| {
            let c = app.cartfile.as_ref()?;
            Some(
                meta.finding(format!("{} používá Carthage.", app_label(app)))
                    .fix("Přejdi u knihoven, které to umí, na Swift Package Manager (File > Add Package Dependencies).")
                    .at(c.clone(), None),
            )
        })
        .collect()
}

const COCOAPODS_PLUGIN: &str = "org.jetbrains.kotlin.native.cocoapods";

/// KMP moduly s Apple targety.
fn apple_modules(p: &Project) -> Vec<&crate::project::Module> {
    p.multiplatform_modules()
        .filter(|m| {
            m.script.as_ref().is_some_and(|s| {
                s.targets.iter().any(|t| {
                    t.kind.starts_with("ios")
                        || t.kind.starts_with("macos")
                        || t.kind.starts_with("tvos")
                        || t.kind.starts_with("watchos")
                })
            })
        })
        .collect()
}

static FRAMEWORK_DECL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:framework\s*[({]|XCFramework\s*\(|cocoapods\s*\{)").unwrap()
});

fn kmp_framework_integration(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let modules = apple_modules(p);
    if modules.is_empty() || p.ios_apps.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let declares_framework = modules.iter().any(|m| {
        m.has_plugin(COCOAPODS_PLUGIN)
            || m.script
                .as_ref()
                .is_some_and(|s| FRAMEWORK_DECL.is_match(&s.code))
    });
    if !declares_framework {
        let m = modules[0];
        let mut f = meta
            .finding(format!(
                "{} má iOS targety, ale nedeklaruje žádný framework (binaries.framework, XCFramework ani cocoapods).",
                m.display_name()
            ))
            .fix("K iOS targetům přidej `binaries.framework { baseName = \"Shared\"; isStatic = true }`.");
        if let Some(b) = &m.build_file {
            f = f.at(b.clone(), None);
        }
        out.push(f);
    }
    let cocoapods = modules.iter().any(|m| m.has_plugin(COCOAPODS_PLUGIN));
    for app in &p.ios_apps {
        let pbx_text = app
            .pbxproj_path
            .as_ref()
            .and_then(|x| p.read_to_string(x))
            .unwrap_or_default();
        let direct = app.pbxproj.as_ref().is_some_and(|x| {
            x.scripts
                .iter()
                .any(|s| s.script.contains("gradlew") || s.script.contains("embedAndSign"))
        });
        // Framework jako XCFramework, lokální nebo vzdálený SPM balíček (KMMBridge):
        // u vzdáleného balíčku Vitals nepozná, jestli je to KMP, takže nic nehlásí.
        let packaged = pbx_text.contains(".xcframework")
            || pbx_text.contains("XCLocalSwiftPackageReference")
            || app.pbxproj.as_ref().is_some_and(|x| !x.packages.is_empty());
        let pods = cocoapods
            || app
                .podfile
                .as_ref()
                .and_then(|f| p.read_to_string(f))
                .is_some_and(|t| t.contains(":path"));
        if direct || packaged || pods || app.pbxproj.is_none() {
            continue;
        }
        let mut f = meta
            .finding(format!(
                "{}: Xcode projekt nevolá Gradle a nelinkuje žádný framework z KMP.",
                app_label(app)
            ))
            .fix("Přidej do targetu aplikace build fázi Run Script (před Compile Sources): `cd \"$SRCROOT/..\" && ./gradlew :shared:embedAndSignAppleFrameworkForXcode`.");
        if let Some(x) = &app.pbxproj_path {
            f = f.at(x.clone(), None);
        }
        out.push(f);
    }
    out
}

static EMBED_TASK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(:[A-Za-z0-9_\-:]*?):(?:embedAndSignAppleFrameworkForXcode|syncFramework|embedAndSignPodAppleFrameworkForXcode|assemble\w*XCFramework)\b").unwrap()
});

fn embed_task_module(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for app in &p.ios_apps {
        let (Some(x), Some(path)) = (&app.pbxproj, &app.pbxproj_path) else {
            continue;
        };
        for script in &x.scripts {
            for c in EMBED_TASK.captures_iter(&script.script) {
                let module = &c[1];
                if p.module(module).is_some() {
                    continue;
                }
                let known: Vec<&str> = p.multiplatform_modules().map(|m| m.path.as_str()).collect();
                out.push(
                    meta.finding(format!(
                        "{}: build fáze volá modul {module}, který v projektu není.",
                        app_label(app)
                    ))
                    .fix(if known.is_empty() {
                        "Oprav cestu k modulu v build fázi Xcode projektu.".to_string()
                    } else {
                        format!(
                            "Oprav cestu v build fázi na {} (KMP moduly: {}).",
                            known[0],
                            known.join(", ")
                        )
                    })
                    .at(path.clone(), Some(script.line)),
                );
            }
        }
    }
    out
}

static POD_DEPLOYMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\bios\.deploymentTarget\s*=\s*"([\d.]+)""#).unwrap());

fn cocoapods_deployment_target(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    let app_min = p
        .ios_apps
        .iter()
        .filter_map(|a| a.pbxproj.as_ref())
        .filter_map(|x| xcode::min_version(x.setting_values("IPHONEOS_DEPLOYMENT_TARGET")))
        .min();
    let Some(app_min) = app_min else {
        return out;
    };
    for m in p.multiplatform_modules() {
        let (Some(s), Some(b)) = (&m.script, &m.build_file) else {
            continue;
        };
        let Some(c) = POD_DEPLOYMENT.captures(&s.code) else {
            continue;
        };
        let Some(fw) = Version::parse(&c[1]) else {
            continue;
        };
        if fw > app_min {
            out.push(
                meta.finding(format!(
                    "{} staví framework pro iOS {fw}, aplikace ale podporuje už iOS {app_min}.",
                    m.display_name()
                ))
                .fix(format!("Nastav `ios.deploymentTarget = \"{app_min}\"`, nebo zvyš deployment target aplikace."))
                .at(b.clone(), Some(s.line_at(c.get(0).unwrap().start()))),
            );
        }
    }
    out
}
