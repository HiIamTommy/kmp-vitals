//! `vitals run ios`: build v Xcode, instalace a spuštění v simulátoru (jen macOS).
//!
//! Framework z KMP modulu postaví build fáze Xcode projektu (`embedAndSignAppleFrameworkForXcode`),
//! takže `xcodebuild` s cílem simulátoru postaví i Kotlin část, a to jen pro jeho architekturu.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;
use vitals_core::{Config, Project};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Simulator {
    pub udid: String,
    pub name: String,
    /// Runtime, např. `iOS-18-1` (z `com.apple.CoreSimulator.SimRuntime.iOS-18-1`).
    pub runtime: String,
    pub booted: bool,
}

#[derive(Deserialize)]
struct SimctlList {
    devices: std::collections::BTreeMap<String, Vec<SimctlDevice>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SimctlDevice {
    udid: String,
    name: String,
    state: String,
    #[serde(default = "default_true")]
    is_available: bool,
}

fn default_true() -> bool {
    true
}

/// Rozparsuje `xcrun simctl list devices available -j`. Vrací jen iOS simulátory.
pub fn parse_simctl(json: &str) -> Result<Vec<Simulator>, String> {
    let list: SimctlList =
        serde_json::from_str(json).map_err(|e| format!("neočekávaný výstup simctl: {e}"))?;
    let mut out = Vec::new();
    for (runtime, devices) in list.devices {
        let short = runtime.rsplit('.').next().unwrap_or(&runtime).to_string();
        if !short.starts_with("iOS") {
            continue;
        }
        for d in devices.into_iter().filter(|d| d.is_available) {
            out.push(Simulator {
                udid: d.udid,
                name: d.name,
                runtime: short.clone(),
                booted: d.state == "Booted",
            });
        }
    }
    Ok(out)
}

/// Číselné části runtime (`iOS-18-1` → [18, 1]) pro výběr nejnovějšího.
fn runtime_key(r: &str) -> Vec<u32> {
    r.split(['-', '.']).filter_map(|p| p.parse().ok()).collect()
}

/// Vybere simulátor: podle jména (z argumentu nebo vitals.toml), jinak běžící iPhone,
/// jinak iPhone s nejnovějším iOS.
pub fn choose_simulator(sims: &[Simulator], wanted: Option<&str>) -> Result<Simulator, String> {
    if let Some(name) = wanted {
        return sims
            .iter()
            .filter(|s| s.name == name || s.udid == name)
            .max_by_key(|s| (s.booted, runtime_key(&s.runtime)))
            .cloned()
            .ok_or_else(|| {
                format!("simulátor `{name}` neexistuje. `xcrun simctl list devices available` ukáže dostupné.")
            });
    }
    if let Some(s) = sims
        .iter()
        .find(|s| s.booted && s.name.starts_with("iPhone"))
    {
        return Ok(s.clone());
    }
    if let Some(s) = sims.iter().find(|s| s.booted) {
        return Ok(s.clone());
    }
    sims.iter()
        .filter(|s| s.name.starts_with("iPhone"))
        .max_by_key(|s| runtime_key(&s.runtime))
        .or_else(|| sims.iter().max_by_key(|s| runtime_key(&s.runtime)))
        .cloned()
        .ok_or_else(|| {
            "není nainstalovaný žádný iOS simulátor. Přidej ho v Xcode → Settings → Components."
                .into()
        })
}

/// Xcode projekt nebo workspace (CocoaPods) iOS aplikace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XcodeContainer {
    Project(PathBuf),
    Workspace(PathBuf),
}

impl XcodeContainer {
    pub fn args(&self) -> [String; 2] {
        match self {
            XcodeContainer::Project(p) => ["-project".into(), p.display().to_string()],
            XcodeContainer::Workspace(p) => ["-workspace".into(), p.display().to_string()],
        }
    }

    fn path(&self) -> &Path {
        match self {
            XcodeContainer::Project(p) | XcodeContainer::Workspace(p) => p,
        }
    }

    /// Výchozí schéma: název projektu/workspace bez přípony (tak ho pojmenuje KMP wizard).
    pub fn default_scheme(&self) -> String {
        self.path()
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "iosApp".into())
    }
}

/// Najde Xcode projekt. Workspace má přednost (CocoaPods ho vyžaduje).
pub fn find_container(project: &Project) -> Result<XcodeContainer, String> {
    for app in &project.ios_apps {
        let dir = project.root.join(&app.dir);
        if let Ok(rd) = std::fs::read_dir(&dir) {
            let mut names: Vec<String> = rd
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            if let Some(ws) = names.iter().find(|n| n.ends_with(".xcworkspace")) {
                return Ok(XcodeContainer::Workspace(app.dir.join(ws)));
            }
        }
        if let Some(p) = &app.xcodeproj {
            return Ok(XcodeContainer::Project(p.clone()));
        }
    }
    Err("projekt nemá iOS aplikaci (složku s .xcodeproj, typicky iosApp)".into())
}

/// Co přesně `vitals run ios` udělá.
#[derive(Debug, Clone)]
pub struct IosPlan {
    pub container: XcodeContainer,
    pub scheme: String,
    pub configuration: String,
    /// Kam xcodebuild ukládá výstupy (`.vitals/ios-build`).
    pub derived_data: PathBuf,
}

pub fn plan_ios(
    project: &Project,
    config: &Config,
    scheme: Option<&str>,
    release: bool,
) -> Result<IosPlan, String> {
    let container = find_container(project)?;
    let scheme = scheme
        .map(str::to_string)
        .or_else(|| config.run.ios_scheme.clone())
        .unwrap_or_else(|| container.default_scheme());
    Ok(IosPlan {
        container,
        scheme,
        configuration: if release { "Release" } else { "Debug" }.into(),
        derived_data: PathBuf::from(".vitals").join("ios-build"),
    })
}

impl IosPlan {
    /// Argumenty pro `xcodebuild ... build` se simulátorem jako cílem.
    pub fn xcodebuild_args(&self, sim: &Simulator) -> Vec<String> {
        let mut args: Vec<String> = self.container.args().to_vec();
        args.extend([
            "-scheme".into(),
            self.scheme.clone(),
            "-configuration".into(),
            self.configuration.clone(),
            "-destination".into(),
            format!("id={}", sim.udid),
            "-derivedDataPath".into(),
            self.derived_data.display().to_string(),
            "build".into(),
        ]);
        args
    }

    /// Složka s postavenou `.app`.
    pub fn products_dir(&self, root: &Path) -> PathBuf {
        root.join(&self.derived_data)
            .join("Build/Products")
            .join(format!("{}-iphonesimulator", self.configuration))
    }
}

fn run_ok(cmd: &mut Command, what: &str) -> Result<String, String> {
    let out = cmd
        .output()
        .map_err(|e| format!("nejde spustit {what}: {e}. Je nainstalovaný Xcode?"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "{what} selhal: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

pub fn list_simulators() -> Result<Vec<Simulator>, String> {
    let json = run_ok(
        Command::new("xcrun").args(["simctl", "list", "devices", "available", "-j"]),
        "xcrun simctl",
    )?;
    parse_simctl(&json)
}

/// Nastartuje simulátor (pokud neběží) a otevře aplikaci Simulator.
pub fn boot(sim: &Simulator) -> Result<(), String> {
    if !sim.booted {
        run_ok(
            Command::new("xcrun").args(["simctl", "boot", &sim.udid]),
            "xcrun simctl boot",
        )?;
    }
    let _ = Command::new("open").args(["-a", "Simulator"]).status();
    Ok(())
}

/// Najde postavenou `.app` ve složce s výstupy.
pub fn find_app(products: &Path) -> Result<PathBuf, String> {
    std::fs::read_dir(products)
        .ok()
        .and_then(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .find(|p| p.extension().is_some_and(|e| e == "app"))
        })
        .ok_or_else(|| format!("v {} není žádná .app", products.display()))
}

/// Bundle ID z Info.plist v `.app`.
pub fn bundle_id(app: &Path) -> Result<String, String> {
    let plist = app.join("Info.plist");
    let id = run_ok(
        Command::new("/usr/bin/plutil").args([
            "-extract",
            "CFBundleIdentifier",
            "raw",
            "-o",
            "-",
            &plist.display().to_string(),
        ]),
        "plutil",
    )?;
    Ok(id.trim().to_string())
}

pub fn install_and_launch(sim: &Simulator, app: &Path, bundle_id: &str) -> Result<(), String> {
    run_ok(
        Command::new("xcrun").args(["simctl", "install", &sim.udid, &app.display().to_string()]),
        "xcrun simctl install",
    )?;
    run_ok(
        Command::new("xcrun").args(["simctl", "launch", &sim.udid, bundle_id]),
        "xcrun simctl launch",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIMCTL: &str = r#"{
  "devices": {
    "com.apple.CoreSimulator.SimRuntime.iOS-17-5": [
      {"udid": "A", "name": "iPhone 15", "state": "Shutdown", "isAvailable": true}
    ],
    "com.apple.CoreSimulator.SimRuntime.iOS-18-1": [
      {"udid": "B", "name": "iPhone 16 Pro", "state": "Shutdown", "isAvailable": true},
      {"udid": "C", "name": "iPad Air 11-inch (M2)", "state": "Shutdown", "isAvailable": true},
      {"udid": "D", "name": "iPhone 16", "state": "Shutdown", "isAvailable": false}
    ],
    "com.apple.CoreSimulator.SimRuntime.watchOS-11-1": [
      {"udid": "W", "name": "Apple Watch", "state": "Booted", "isAvailable": true}
    ]
  }
}"#;

    #[test]
    fn parses_and_chooses_simulator() {
        let sims = parse_simctl(SIMCTL).unwrap();
        assert_eq!(sims.len(), 3);
        assert_eq!(choose_simulator(&sims, None).unwrap().udid, "B");
        assert_eq!(
            choose_simulator(&sims, Some("iPhone 15")).unwrap().udid,
            "A"
        );
        assert!(choose_simulator(&sims, Some("iPhone 99")).is_err());

        let mut booted = sims.clone();
        booted[0].booted = true;
        assert_eq!(choose_simulator(&booted, None).unwrap().udid, "A");
        assert!(choose_simulator(&[], None).is_err());
    }

    #[test]
    fn plans_xcodebuild_for_fixture() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/compose-mp");
        let project = Project::load(&root).unwrap();
        let plan = plan_ios(&project, &Config::default(), None, false).unwrap();
        assert_eq!(
            plan.container,
            XcodeContainer::Project(PathBuf::from("iosApp/iosApp.xcodeproj"))
        );
        assert_eq!(plan.scheme, "iosApp");
        let sim = Simulator {
            udid: "B".into(),
            name: "iPhone 16 Pro".into(),
            runtime: "iOS-18-1".into(),
            booted: false,
        };
        let args = plan.xcodebuild_args(&sim);
        assert_eq!(args[0], "-project");
        assert!(args.contains(&"id=B".to_string()));
        assert_eq!(args.last().unwrap(), "build");
        assert!(plan
            .products_dir(&project.root)
            .ends_with("Build/Products/Debug-iphonesimulator"));
    }
}
