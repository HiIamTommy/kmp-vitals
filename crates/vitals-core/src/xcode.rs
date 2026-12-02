//! Statické čtení Xcode projektu: `project.pbxproj`, schémata a soubory správců
//! závislostí (SPM, CocoaPods, Carthage).
//!
//! `project.pbxproj` je textový „old-style plist“. Vitals z něj potřebuje jen pár
//! věcí (build settings, build fáze se skripty, SPM balíčky, typy targetů), takže ho
//! čte po řádcích a nestaví celý strom objektů. Funguje na Windows i na macOS.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::version::Version;

/// Hodnota build settingu s řádkem v `project.pbxproj`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    pub key: String,
    pub value: String,
    pub line: u32,
}

/// SPM balíček z `XCRemoteSwiftPackageReference`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RemotePackage {
    pub url: String,
    /// `upToNextMajorVersion`, `exactVersion`, `branch`, `revision`, ...
    pub kind: Option<String>,
    pub line: u32,
}

/// Build fáze se shell skriptem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellScript {
    pub name: Option<String>,
    pub script: String,
    pub line: u32,
}

#[derive(Debug, Clone, Default)]
pub struct PbxProj {
    pub settings: Vec<Setting>,
    pub packages: Vec<RemotePackage>,
    pub scripts: Vec<ShellScript>,
    /// `productType` všech targetů (`com.apple.product-type.application`, ...).
    pub product_types: Vec<String>,
    /// Názvy build konfigurací (`Debug`, `Release`, `Staging`), v pořadí z projektu.
    pub configurations: Vec<String>,
}

static SETTING: LazyLock<Regex> = LazyLock::new(|| {
    // Klíče jsou i se smíšenou velikostí písmen (INFOPLIST_KEY_UILaunchScreen_Generation).
    Regex::new(
        r#"^\s*"?([A-Za-z_][A-Za-z0-9_]*(?:\[[^\]]*\])?)"?\s*=\s*("(?:[^"\\]|\\.)*"|[^;]*);"#,
    )
    .unwrap()
});
static ISA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bisa\s*=\s*(\w+)\s*;").unwrap());
static FIELD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\s*(\w+)\s*=\s*("(?:[^"\\]|\\.)*"|[^;{]*);"#).unwrap());

fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        v[1..v.len() - 1]
            .replace("\\n", "\n")
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
    } else {
        v.to_string()
    }
}

impl PbxProj {
    pub fn parse(text: &str) -> PbxProj {
        let mut out = PbxProj::default();
        // Objekt, ve kterém právě jsme (podle `isa`), a jeho začátek.
        let mut current_isa: Option<String> = None;
        let mut depth_at_isa = 0usize;
        let mut depth = 0usize;
        let mut in_build_settings = false;
        let mut build_settings_depth = 0usize;
        let mut pending_script: Option<ShellScript> = None;
        let mut pending_package: Option<RemotePackage> = None;

        for (i, line) in text.lines().enumerate() {
            let line_no = i as u32 + 1;
            let trimmed = line.trim();

            if let Some(c) = ISA.captures(trimmed) {
                current_isa = Some(c[1].to_string());
                depth_at_isa = depth;
                match &c[1] {
                    "PBXShellScriptBuildPhase" => {
                        pending_script = Some(ShellScript {
                            name: None,
                            script: String::new(),
                            line: line_no,
                        })
                    }
                    "XCRemoteSwiftPackageReference" => {
                        pending_package = Some(RemotePackage {
                            url: String::new(),
                            kind: None,
                            line: line_no,
                        })
                    }
                    _ => {}
                }
            }

            if trimmed.starts_with("buildSettings") && trimmed.contains('{') {
                in_build_settings = true;
                build_settings_depth = depth;
            } else if in_build_settings {
                if let Some(c) = SETTING.captures(line) {
                    out.settings.push(Setting {
                        key: c[1].to_string(),
                        value: unquote(&c[2]),
                        line: line_no,
                    });
                }
            } else if let Some(c) = FIELD.captures(line) {
                let (key, value) = (&c[1], unquote(&c[2]));
                match (current_isa.as_deref(), key) {
                    (Some("PBXShellScriptBuildPhase"), "shellScript") => {
                        if let Some(s) = pending_script.as_mut() {
                            s.script = value;
                        }
                    }
                    (Some("PBXShellScriptBuildPhase"), "name") => {
                        if let Some(s) = pending_script.as_mut() {
                            s.name = Some(value);
                        }
                    }
                    (Some("XCRemoteSwiftPackageReference"), "repositoryURL") => {
                        if let Some(p) = pending_package.as_mut() {
                            p.url = value;
                        }
                    }
                    (Some("XCRemoteSwiftPackageReference"), "kind") => {
                        if let Some(p) = pending_package.as_mut() {
                            p.kind = Some(value);
                        }
                    }
                    (Some("PBXNativeTarget"), "productType") => out.product_types.push(value),
                    (Some("XCBuildConfiguration"), "name")
                        if !out.configurations.contains(&value) =>
                    {
                        out.configurations.push(value);
                    }
                    _ => {}
                }
            }

            depth += line.matches('{').count();
            depth = depth.saturating_sub(line.matches('}').count());

            if in_build_settings && depth <= build_settings_depth {
                in_build_settings = false;
            }
            if current_isa.is_some() && depth < depth_at_isa {
                if let Some(s) = pending_script.take() {
                    out.scripts.push(s);
                }
                if let Some(p) = pending_package.take() {
                    out.packages.push(p);
                }
                current_isa = None;
            }
        }
        out
    }

    /// Všechny výskyty build settingu (v každé konfiguraci a targetu).
    pub fn setting_values<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a Setting> {
        self.settings.iter().filter(move |s| s.key == key)
    }

    pub fn has_test_target(&self) -> bool {
        self.product_types
            .iter()
            .any(|t| t.contains("unit-test") || t.contains("ui-testing"))
    }
}

/// Jak iOS aplikace získává závislosti.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DependencyManager {
    Spm,
    CocoaPods,
    Carthage,
}

impl DependencyManager {
    pub fn label(self) -> &'static str {
        match self {
            DependencyManager::Spm => "SPM",
            DependencyManager::CocoaPods => "CocoaPods",
            DependencyManager::Carthage => "Carthage",
        }
    }
}

/// Swift package (`Package.swift`).
#[derive(Debug, Clone, Default, Serialize)]
pub struct SwiftPackage {
    pub path: PathBuf,
    pub name: Option<String>,
    pub tools_version: Option<String>,
    /// Řádky s `.package(...)` (závislosti).
    pub dependency_lines: Vec<u32>,
    /// Řádky se závislostí na větvi (`branch:` / `.branch(`).
    pub branch_lines: Vec<u32>,
}

static TOOLS_VERSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"swift-tools-version\s*:\s*([\d.]+)").unwrap());
static PACKAGE_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"Package\s*\(\s*name\s*:\s*"([^"]+)""#).unwrap());

impl SwiftPackage {
    pub fn parse(path: PathBuf, text: &str) -> SwiftPackage {
        let mut p = SwiftPackage {
            path,
            name: PACKAGE_NAME.captures(text).map(|c| c[1].to_string()),
            tools_version: TOOLS_VERSION.captures(text).map(|c| c[1].to_string()),
            ..Default::default()
        };
        for (i, line) in text.lines().enumerate() {
            // Zakomentované řádky se nepočítají (`//` uvnitř URL ano).
            if line.trim_start().starts_with("//") {
                continue;
            }
            let code = line;
            if code.contains(".package(") {
                p.dependency_lines.push(i as u32 + 1);
            }
            if code.contains(".package(") && (code.contains("branch:") || code.contains(".branch("))
            {
                p.branch_lines.push(i as u32 + 1);
            }
        }
        p
    }

    pub fn tools_version(&self) -> Option<Version> {
        self.tools_version.as_deref().and_then(Version::parse)
    }
}

/// Najde `Package.resolved` pro Xcode projekt nebo workspace ve složce `dir` (absolutní).
/// Vrací cestu relativně k `dir`.
pub fn find_package_resolved(dir: &Path) -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("Package.resolved")];
    if let Ok(rd) = fs::read_dir(dir) {
        let mut names: Vec<String> = rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for n in names {
            if n.ends_with(".xcworkspace") {
                candidates.push(PathBuf::from(&n).join("xcshareddata/swiftpm/Package.resolved"));
            } else if n.ends_with(".xcodeproj") {
                candidates.push(
                    PathBuf::from(&n)
                        .join("project.xcworkspace/xcshareddata/swiftpm/Package.resolved"),
                );
            }
        }
    }
    candidates.into_iter().find(|c| dir.join(c).is_file())
}

/// Názvy sdílených schémat (`xcshareddata/xcschemes/*.xcscheme`) v projektu nebo workspace.
pub fn shared_schemes(container: &Path) -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(container.join("xcshareddata/xcschemes"))
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    n.strip_suffix(".xcscheme").map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// Schémata, která si Xcode vytvořil jen pro uživatele (`xcuserdata/*/xcschemes`).
/// Nesdílená schémata nejsou v gitu, ale lokálně `xcodebuild` vidí i je.
pub fn user_schemes(container: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for user in fs::read_dir(container.join("xcuserdata"))
        .into_iter()
        .flatten()
        .flatten()
    {
        for e in fs::read_dir(user.path().join("xcschemes"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let n = e.file_name().to_string_lossy().into_owned();
            if let Some(name) = n.strip_suffix(".xcscheme") {
                out.push(name.to_string());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Soubor schématu (sdíleného nebo uživatelského) v projektu nebo workspace.
pub fn find_scheme_file(container: &Path, scheme: &str) -> Option<std::path::PathBuf> {
    let file = format!("{scheme}.xcscheme");
    let shared = container.join("xcshareddata/xcschemes").join(&file);
    if shared.is_file() {
        return Some(shared);
    }
    fs::read_dir(container.join("xcuserdata"))
        .ok()?
        .flatten()
        .map(|u| u.path().join("xcschemes").join(&file))
        .find(|p| p.is_file())
}

static LAUNCH_CONFIG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<LaunchAction\b[^>]*?\bbuildConfiguration\s*=\s*"([^"]+)""#).unwrap()
});

/// Konfigurace, se kterou schéma spouští aplikaci (Run akce, v Xcode Product → Run).
pub fn scheme_launch_configuration(xcscheme: &str) -> Option<String> {
    LAUNCH_CONFIG.captures(xcscheme).map(|c| c[1].to_string())
}

/// Nejnižší verze z hodnot build settingu (`15.0`, `"17.2"`).
pub fn min_version<'a>(values: impl Iterator<Item = &'a Setting>) -> Option<Version> {
    values.filter_map(|s| Version::parse(&s.value)).min()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PBX: &str = r#"// !$*UTF8*$!
{
	objects = {
/* Begin PBXNativeTarget section */
		A1 /* App */ = {
			isa = PBXNativeTarget;
			name = App;
			productType = "com.apple.product-type.application";
		};
		A2 /* AppTests */ = {
			isa = PBXNativeTarget;
			productType = "com.apple.product-type.bundle.unit-test";
		};
/* Begin PBXShellScriptBuildPhase section */
		B1 /* Compile Kotlin Framework */ = {
			isa = PBXShellScriptBuildPhase;
			name = "Compile Kotlin Framework";
			shellScript = "cd \"$SRCROOT/..\"\n./gradlew :shared:embedAndSignAppleFrameworkForXcode\n";
		};
/* Begin XCBuildConfiguration section */
		C1 /* Debug */ = {
			isa = XCBuildConfiguration;
			buildSettings = {
				IPHONEOS_DEPLOYMENT_TARGET = 15.0;
				"OTHER_LDFLAGS[sdk=iphonesimulator*]" = "-ObjC";
				SWIFT_VERSION = 5.0;
				ENABLE_USER_SCRIPT_SANDBOXING = YES;
				INFOPLIST_KEY_CADisableMinimumFrameDurationOnPhone = YES;
				INFOPLIST_KEY_UILaunchScreen_Generation = YES;
			};
			name = Debug;
		};
/* Begin XCRemoteSwiftPackageReference section */
		D1 /* XCRemoteSwiftPackageReference "Alamofire" */ = {
			isa = XCRemoteSwiftPackageReference;
			repositoryURL = "https://github.com/Alamofire/Alamofire";
			requirement = {
				kind = upToNextMajorVersion;
				minimumVersion = 5.9.0;
			};
		};
	};
}
"#;

    #[test]
    fn parses_pbxproj() {
        let p = PbxProj::parse(PBX);
        let dt: Vec<_> = p.setting_values("IPHONEOS_DEPLOYMENT_TARGET").collect();
        assert_eq!(dt.len(), 1);
        assert_eq!(dt[0].value, "15.0");
        assert_eq!(dt[0].line, 24);
        assert_eq!(
            p.setting_values("OTHER_LDFLAGS[sdk=iphonesimulator*]")
                .next()
                .unwrap()
                .value,
            "-ObjC"
        );
        assert_eq!(p.scripts.len(), 1);
        assert!(p.scripts[0]
            .script
            .contains("embedAndSignAppleFrameworkForXcode"));
        assert_eq!(
            p.scripts[0].name.as_deref(),
            Some("Compile Kotlin Framework")
        );
        assert_eq!(p.packages.len(), 1);
        assert_eq!(p.packages[0].url, "https://github.com/Alamofire/Alamofire");
        assert_eq!(p.packages[0].kind.as_deref(), Some("upToNextMajorVersion"));
        assert!(p.has_test_target());
        assert_eq!(p.product_types.len(), 2);
        assert_eq!(p.configurations, ["Debug"]);
        // Klíče se smíšenou velikostí písmen (dřív je parser přeskočil).
        assert_eq!(
            p.setting_values("INFOPLIST_KEY_CADisableMinimumFrameDurationOnPhone")
                .next()
                .unwrap()
                .value,
            "YES"
        );
        assert!(p
            .setting_values("INFOPLIST_KEY_UILaunchScreen_Generation")
            .next()
            .is_some());
    }

    #[test]
    fn scheme_files_and_launch_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let c = dir.path().join("App.xcodeproj");
        fs::create_dir_all(c.join("xcshareddata/xcschemes")).unwrap();
        fs::create_dir_all(c.join("xcuserdata/tom.xcuserdatad/xcschemes")).unwrap();
        fs::write(c.join("xcshareddata/xcschemes/App.xcscheme"), "").unwrap();
        fs::write(
            c.join("xcuserdata/tom.xcuserdatad/xcschemes/App Staging.xcscheme"),
            "<Scheme>\n   <LaunchAction\n      buildConfiguration = \"Staging\"\n      launchStyle = \"0\">\n</Scheme>",
        )
        .unwrap();
        assert_eq!(shared_schemes(&c), ["App"]);
        assert_eq!(user_schemes(&c), ["App Staging"]);
        let f = find_scheme_file(&c, "App Staging").unwrap();
        assert_eq!(
            scheme_launch_configuration(&fs::read_to_string(f).unwrap()).as_deref(),
            Some("Staging")
        );
        assert!(find_scheme_file(&c, "Nope").is_none());
    }

    #[test]
    fn parses_package_swift() {
        let text = r#"// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "Kit",
    dependencies: [
        .package(url: "https://github.com/a/b", from: "1.0.0"),
        .package(url: "https://github.com/c/d", branch: "main"),
        // .package(url: "https://github.com/e/f", branch: "dev"),
    ]
)
"#;
        let p = SwiftPackage::parse("Package.swift".into(), text);
        assert_eq!(p.name.as_deref(), Some("Kit"));
        assert_eq!(p.tools_version.as_deref(), Some("5.9"));
        assert_eq!(p.dependency_lines, [7, 8]);
        assert_eq!(p.branch_lines, [8]);
    }
}
