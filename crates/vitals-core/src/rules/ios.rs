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
