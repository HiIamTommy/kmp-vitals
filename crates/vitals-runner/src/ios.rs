//! iOS přes `xcodebuild` (jen macOS): `vitals run ios`, a u čistého iOS projektu také
//! `vitals test` a `vitals build`.
//!
//! V KMP projektu postaví framework z Kotlinu build fáze Xcode projektu
//! (`embedAndSignAppleFrameworkForXcode`), takže `xcodebuild` s cílem simulátoru postaví
//! i Kotlin část, a to jen pro jeho architekturu.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;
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

/// Xcode projekt, workspace (CocoaPods) nebo Swift package iOS aplikace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XcodeContainer {
    Project(PathBuf),
    Workspace(PathBuf),
    /// Složka s `Package.swift` (relativně ke kořeni). `xcodebuild` se spouští v ní.
    Package {
        dir: PathBuf,
        name: Option<String>,
    },
}

impl XcodeContainer {
    pub fn args(&self) -> Vec<String> {
        match self {
            XcodeContainer::Project(p) => vec!["-project".into(), p.display().to_string()],
            XcodeContainer::Workspace(p) => vec!["-workspace".into(), p.display().to_string()],
            XcodeContainer::Package { .. } => Vec::new(),
        }
    }

    /// Složka, ve které se `xcodebuild` spouští.
    pub fn workdir(&self, root: &Path) -> PathBuf {
        match self {
            XcodeContainer::Package { dir, .. } => root.join(dir),
            _ => root.to_path_buf(),
        }
    }

    /// Výchozí schéma: název projektu/workspace bez přípony (tak ho pojmenuje KMP wizard
    /// i nový projekt v Xcode), u Swift package jeho název.
    pub fn default_scheme(&self) -> String {
        let stem = |p: &Path| {
            p.file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "iosApp".into())
        };
        match self {
            XcodeContainer::Project(p) | XcodeContainer::Workspace(p) => stem(p),
            XcodeContainer::Package { dir, name } => name.clone().unwrap_or_else(|| stem(dir)),
        }
    }
}

/// Najde Xcode projekt. Workspace má přednost (CocoaPods ho vyžaduje), Swift package
/// se použije, jen když Xcode projekt chybí.
pub fn find_container(project: &Project) -> Result<XcodeContainer, String> {
    for app in &project.ios_apps {
        if let Some(ws) = &app.workspace {
            return Ok(XcodeContainer::Workspace(ws.clone()));
        }
        if let Some(p) = &app.xcodeproj {
            return Ok(XcodeContainer::Project(p.clone()));
        }
        if let Some(pk) = &app.package {
            return Ok(XcodeContainer::Package {
                dir: app.dir.clone(),
                name: pk.name.clone(),
            });
        }
    }
    Err("projekt nemá iOS aplikaci (složku s .xcodeproj, .xcworkspace nebo Package.swift)".into())
}

/// Co má `xcodebuild` udělat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XcodeAction {
    /// Build pro konkrétní simulátor (před spuštěním aplikace).
    Run,
    /// `xcodebuild test` na simulátoru.
    Test,
    /// Build pro obecný simulátor (bez spouštění a bez podepisování).
    Build,
}

/// Cíl `-destination`.
pub fn destination(action: XcodeAction, sim: Option<&Simulator>) -> String {
    match (action, sim) {
        (XcodeAction::Build, _) | (_, None) => "generic/platform=iOS Simulator".into(),
        (_, Some(s)) => format!("id={}", s.udid),
    }
}

/// Co přesně `vitals run ios` udělá.
#[derive(Debug, Clone)]
pub struct IosPlan {
    pub container: XcodeContainer,
    pub scheme: String,
    pub configuration: String,
    /// Kam xcodebuild ukládá výstupy (`.vitals/ios-build`).
    pub derived_data: PathBuf,
    /// Schémata projektu (sdílená i uživatelská, bez `Pods-*`).
    pub schemes: Vec<String>,
    /// Build konfigurace z `project.pbxproj` (`Debug`, `Release`, ...).
    pub configurations: Vec<String>,
    /// Odkud je konfigurace: argument/vitals.toml, `--release`, Run akce schématu, výchozí.
    pub configuration_source: ConfigurationSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigurationSource {
    /// `--configuration` nebo `[run] ios-configuration`.
    Explicit,
    Release,
    /// Run akce schématu (to, co spustí Product → Run v Xcode).
    Scheme,
    Default,
}

/// Schémata a konfigurace iOS aplikace (pro výběr a pro výpis možností).
fn app_schemes(project: &Project) -> (Vec<PathBuf>, Vec<String>, Vec<String>) {
    let Some(app) = project
        .ios_apps
        .iter()
        .find(|a| a.workspace.is_some() || a.xcodeproj.is_some() || a.package.is_some())
    else {
        return Default::default();
    };
    let containers: Vec<PathBuf> = app
        .xcodeproj
        .iter()
        .chain(app.workspace.iter())
        .map(|c| project.root.join(c))
        .collect();
    let mut schemes: Vec<String> = app.schemes.clone();
    for c in &containers {
        schemes.extend(vitals_core::xcode::user_schemes(c));
    }
    schemes.retain(|s| !s.starts_with("Pods-") && s != "Pods");
    schemes.sort();
    schemes.dedup();
    let configurations = app
        .pbxproj
        .as_ref()
        .map(|p| p.configurations.clone())
        .unwrap_or_default();
    (containers, schemes, configurations)
}

pub fn plan_ios(
    project: &Project,
    config: &Config,
    scheme: Option<&str>,
    configuration: Option<&str>,
    release: bool,
) -> Result<IosPlan, String> {
    let container = find_container(project)?;
    let (containers, schemes, configurations) = app_schemes(project);
    let scheme = scheme
        .map(str::to_string)
        .or_else(|| config.run.ios_scheme.clone())
        .unwrap_or_else(|| {
            let stem = container.default_scheme();
            // Když schéma s názvem projektu není, ale aplikace má jediné jiné, vezmi to.
            let apps: Vec<&String> = schemes
                .iter()
                .filter(|s| !s.ends_with("Tests") && !s.ends_with("UITests"))
                .collect();
            if schemes.is_empty() || schemes.contains(&stem) || apps.len() != 1 {
                stem
            } else {
                apps[0].clone()
            }
        });
    let explicit = configuration.map(str::to_string).or_else(|| {
        (!release)
            .then(|| config.run.ios_configuration.clone())
            .flatten()
    });
    let (configuration, configuration_source) = if let Some(c) = explicit {
        (c, ConfigurationSource::Explicit)
    } else if release {
        ("Release".to_string(), ConfigurationSource::Release)
    } else if let Some(c) = containers
        .iter()
        .find_map(|c| vitals_core::xcode::find_scheme_file(c, &scheme))
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| vitals_core::xcode::scheme_launch_configuration(&t))
    {
        (c, ConfigurationSource::Scheme)
    } else {
        ("Debug".to_string(), ConfigurationSource::Default)
    };
    Ok(IosPlan {
        container,
        scheme,
        configuration,
        derived_data: PathBuf::from(".vitals").join("ios-build"),
        schemes,
        configurations,
        configuration_source,
    })
}

impl IosPlan {
    /// Argumenty pro `xcodebuild ... build` se simulátorem jako cílem.
    pub fn xcodebuild_args(&self, sim: &Simulator) -> Vec<String> {
        self.args_for(XcodeAction::Run, Some(sim))
    }

    /// Argumenty pro `xcodebuild` pro danou akci.
    pub fn args_for(&self, action: XcodeAction, sim: Option<&Simulator>) -> Vec<String> {
        let mut args: Vec<String> = self.container.args();
        // U Swift package je workdir jeho složka, derived data ale patří do kořene projektu.
        let derived = match &self.container {
            XcodeContainer::Package { dir, .. } if !dir.as_os_str().is_empty() => {
                let up: PathBuf = dir.components().map(|_| "..").collect();
                up.join(&self.derived_data)
            }
            _ => self.derived_data.clone(),
        };
        args.extend([
            "-scheme".into(),
            self.scheme.clone(),
            "-configuration".into(),
            self.configuration.clone(),
            "-destination".into(),
            destination(action, sim),
            "-derivedDataPath".into(),
            derived.display().to_string(),
        ]);
        match action {
            XcodeAction::Run => args.push("build".into()),
            XcodeAction::Test => args.push("test".into()),
            XcodeAction::Build => {
                // Pro simulátor se podepisovat nemusí a bez týmu by build spadl.
                args.push("CODE_SIGNING_ALLOWED=NO".into());
                args.push("build".into());
            }
        }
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

/// Nastartuje simulátor (pokud neběží) a zkusí ukázat jeho okno.
///
/// Bootování, instalace i spuštění jdou přes `xcrun simctl` a okno k nim není potřeba.
/// Okno je jen pro pohodlí, takže když se ho nepodaří otevřít, vrátí se varování
/// (`Ok(Some(..))`) a běh pokračuje.
pub fn boot(sim: &Simulator) -> Result<Option<String>, String> {
    if !sim.booted {
        run_ok(
            Command::new("xcrun").args(["simctl", "boot", &sim.udid]),
            "xcrun simctl boot",
        )?;
    }
    Ok(open_simulator_ui(&sim.udid).err())
}

/// Názvy aplikace, která ukazuje okno simulátoru. Od Xcode 27 je to Device Hub,
/// do Xcode 26 Simulator.
pub const SIMULATOR_APP_NAMES: [&str; 2] = ["Device Hub", "Simulator"];

/// Bundle ID staré aplikace Simulator (Xcode 26 a starší).
const SIMULATOR_BUNDLE_ID: &str = "com.apple.iphonesimulator";

/// Způsob, jak otevřít okno simulátoru, v pořadí, v jakém se zkouší.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiLauncher {
    /// `open <cesta k .app>`, aplikace nalezená v aktivním Xcode.
    Path(PathBuf),
    /// `open -b <bundle id>`.
    BundleId(&'static str),
    /// `open -a <název>`.
    Name(&'static str),
}

impl UiLauncher {
    fn open_args(&self, udid: &str) -> Vec<String> {
        let mut args = match self {
            UiLauncher::Path(p) => vec![p.display().to_string()],
            UiLauncher::BundleId(id) => vec!["-b".into(), id.to_string()],
            UiLauncher::Name(n) => vec!["-a".into(), n.to_string()],
        };
        // Stará aplikace Simulator přijímá UDID zařízení, které má ukázat.
        let is_old_simulator = match self {
            UiLauncher::Path(p) => p.file_stem().is_some_and(|s| s == "Simulator"),
            UiLauncher::BundleId(_) => true,
            UiLauncher::Name(n) => *n == "Simulator",
        };
        if is_old_simulator {
            args.extend(["--args".into(), "-CurrentDeviceUDID".into(), udid.into()]);
        }
        args
    }
}

/// Seznam pokusů o otevření okna simulátoru. `apps` jsou `.app` balíčky nalezené
/// v `<developer dir>/Applications` aktivního Xcode (podle `xcode-select -p`).
pub fn ui_launchers(apps: &[PathBuf]) -> Vec<UiLauncher> {
    let mut out = Vec::new();
    for name in SIMULATOR_APP_NAMES {
        if let Some(p) = apps
            .iter()
            .find(|p| p.file_stem().is_some_and(|s| s == name))
        {
            out.push(UiLauncher::Path(p.clone()));
        }
    }
    out.push(UiLauncher::BundleId(SIMULATOR_BUNDLE_ID));
    out.extend(SIMULATOR_APP_NAMES.map(UiLauncher::Name));
    out
}

/// `.app` balíčky ve složce `Applications` aktivního Xcode.
fn developer_apps() -> Vec<PathBuf> {
    let Ok(dev) = run_ok(Command::new("xcode-select").arg("-p"), "xcode-select") else {
        return Vec::new();
    };
    std::fs::read_dir(Path::new(dev.trim()).join("Applications"))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "app"))
                .collect()
        })
        .unwrap_or_default()
}

/// Otevře okno simulátoru (Device Hub nebo Simulator, podle verze Xcode).
pub fn open_simulator_ui(udid: &str) -> Result<(), String> {
    let launchers = ui_launchers(&developer_apps());
    for l in &launchers {
        let ok = Command::new("open")
            .args(l.open_args(udid))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            return Ok(());
        }
    }
    Err(format!(
        "nepodařilo se otevřít okno simulátoru (zkoušel jsem {}). Simulátor běží, \
         aplikaci uvidíš po otevření Device Hub (Xcode 27+) nebo Simulator ručně.",
        SIMULATOR_APP_NAMES.join(" a ")
    ))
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

/// Výsledky testů z výstupu `xcodebuild test`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XcodeTestSummary {
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    /// Názvy selhaných testů.
    pub failures: Vec<String>,
}

impl XcodeTestSummary {
    pub fn total(&self) -> usize {
        self.passed + self.failed + self.skipped
    }
}

// XCTest: `Test Case '-[App.Tests testX]' passed (0.001 seconds).`
// Xcode 15+: `Test case 'Tests.testX()' failed on 'Clone 1 of iPhone 16' (0.002 seconds)`
static XC_CASE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*Test [Cc]ase '(.+?)' (passed|failed|skipped)\b").unwrap());
// Swift Testing: `✔ Test example() passed after 0.001 seconds.`
static ST_CASE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\S+ Test (.+?) (passed|failed|skipped)\b").unwrap());
// XCTest souhrn sady: `Executed 3 tests, with 1 failure (0 unexpected) in ...`
static XC_EXECUTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Executed (\d+) tests?, with (\d+) failures?").unwrap());

/// Spočítá testy ve výstupu `xcodebuild test`. Řádky `Test case` mají přednost,
/// Swift Testing (`✔ Test x() passed`) se počítá, jen když žádné nejsou, a souhrn
/// `Executed N tests` je poslední záchrana.
pub fn parse_xcode_tests(log: &str) -> XcodeTestSummary {
    fn count(log: &str, re: &Regex) -> XcodeTestSummary {
        let mut s = XcodeTestSummary::default();
        for c in log.lines().filter_map(|l| re.captures(l)) {
            let name = c[1].to_string();
            if name.starts_with("run with ") {
                continue;
            }
            match &c[2] {
                "passed" => s.passed += 1,
                "failed" => {
                    s.failed += 1;
                    if !s.failures.contains(&name) {
                        s.failures.push(name);
                    }
                }
                _ => s.skipped += 1,
            }
        }
        s
    }
    let s = count(log, &XC_CASE);
    if s.total() > 0 {
        return s;
    }
    let s = count(log, &ST_CASE);
    if s.total() > 0 {
        return s;
    }
    // Souhrny sad jsou vnořené, největší je ten za všechny testy.
    log.lines()
        .filter_map(|l| XC_EXECUTED.captures(l))
        .map(|c| {
            let total: usize = c[1].parse().unwrap_or(0);
            let failed: usize = c[2].parse().unwrap_or(0);
            XcodeTestSummary {
                passed: total.saturating_sub(failed),
                failed,
                ..Default::default()
            }
        })
        .max_by_key(|s| s.total())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Project {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(name);
        Project::load(&root).unwrap()
    }

    #[test]
    fn plans_pure_ios_project() {
        let project = fixture("ios-only");
        let plan = plan_ios(&project, &Config::default(), None, None, true).unwrap();
        assert_eq!(
            plan.container,
            XcodeContainer::Project(PathBuf::from("Notes.xcodeproj"))
        );
        assert_eq!(plan.scheme, "Notes");
        assert_eq!(plan.configuration_source, ConfigurationSource::Release);
        assert_eq!(plan.configurations, ["Debug", "Release"]);
        assert_eq!(plan.schemes, ["Notes"]);
        let debug = plan_ios(&project, &Config::default(), None, None, false).unwrap();
        assert_eq!(debug.configuration, "Debug");
        assert_eq!(debug.configuration_source, ConfigurationSource::Scheme);
        let custom = plan_ios(&project, &Config::default(), None, Some("Staging"), true).unwrap();
        assert_eq!(custom.configuration, "Staging");
        assert!(custom
            .products_dir(&project.root)
            .ends_with("Build/Products/Staging-iphonesimulator"));
        let mut args = plan.args_for(XcodeAction::Build, None);
        // xcodebuild běží jen na macOS; na Windows má cesta v testu zpětná lomítka.
        args[9] = args[9].replace('\\', "/");
        assert_eq!(
            args,
            [
                "-project",
                "Notes.xcodeproj",
                "-scheme",
                "Notes",
                "-configuration",
                "Release",
                "-destination",
                "generic/platform=iOS Simulator",
                "-derivedDataPath",
                ".vitals/ios-build",
                "CODE_SIGNING_ALLOWED=NO",
                "build"
            ]
            .map(String::from)
        );
    }

    #[test]
    fn swift_package_container() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("Package.swift"),
            "// swift-tools-version:5.9\nlet package = Package(\n    name: \"Kit\"\n)\n",
        )
        .unwrap();
        let project = Project::load(dir.path()).unwrap();
        let plan = plan_ios(&project, &Config::default(), None, None, false).unwrap();
        assert_eq!(plan.scheme, "Kit");
        assert_eq!(plan.container.workdir(&project.root), project.root);
        assert_eq!(plan.args_for(XcodeAction::Test, None)[0], "-scheme");
    }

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
    fn ui_launchers_prefer_app_from_active_xcode() {
        let dev = PathBuf::from("/Applications/Xcode.app/Contents/Developer/Applications");
        let apps = [dev.join("Instruments.app"), dev.join("Device Hub.app")];
        let l = ui_launchers(&apps);
        assert_eq!(l[0], UiLauncher::Path(dev.join("Device Hub.app")));
        assert_eq!(l[1], UiLauncher::BundleId("com.apple.iphonesimulator"));
        assert_eq!(l[2], UiLauncher::Name("Device Hub"));
        assert_eq!(l[3], UiLauncher::Name("Simulator"));
        // Device Hub nedostává argumenty staré aplikace Simulator.
        assert_eq!(l[0].open_args("X").len(), 1);
    }

    #[test]
    fn ui_launchers_old_simulator_gets_device() {
        let dev = PathBuf::from("/Applications/Xcode.app/Contents/Developer/Applications");
        let l = ui_launchers(&[dev.join("Simulator.app")]);
        assert_eq!(l[0], UiLauncher::Path(dev.join("Simulator.app")));
        assert_eq!(
            l[0].open_args("U")[1..],
            ["--args", "-CurrentDeviceUDID", "U"].map(String::from)
        );
        // Bez Xcode (nic nenalezeno) se pořád zkouší bundle ID a názvy.
        assert_eq!(ui_launchers(&[]).len(), 3);
    }

    #[test]
    fn parses_xctest_output() {
        let log = "Test Suite 'All tests' started at 2026-12-01\n\
Test Case '-[NotesTests.NotesTests testA]' started.\n\
Test Case '-[NotesTests.NotesTests testA]' passed (0.001 seconds).\n\
Test Case '-[NotesTests.NotesTests testB]' failed (0.002 seconds).\n\
\t Executed 2 tests, with 1 failure (0 unexpected) in 0.003 (0.004) seconds\n\
** TEST FAILED **\n";
        let s = parse_xcode_tests(log);
        assert_eq!((s.passed, s.failed), (1, 1));
        assert_eq!(s.failures, ["-[NotesTests.NotesTests testB]"]);
    }

    #[test]
    fn parses_new_xcode_and_swift_testing_output() {
        let log = "Test case 'NotesTests.testA()' passed on 'Clone 1 of iPhone 16 Pro - Notes (1)' (0.001 seconds)\n\
Test case 'NotesTests.testB()' skipped on 'Clone 1 of iPhone 16 Pro - Notes (1)' (0.000 seconds)\n";
        let s = parse_xcode_tests(log);
        assert_eq!((s.passed, s.skipped), (1, 1));

        let st = "◇ Test run started.\n✔ Test example() passed after 0.001 seconds.\n\
✘ Test broken() failed after 0.002 seconds with 1 issue.\n\
✘ Test run with 2 tests in 1 suite failed after 0.003 seconds with 1 issue.\n";
        let s = parse_xcode_tests(st);
        assert_eq!((s.passed, s.failed), (1, 1));
        assert_eq!(s.failures, ["broken()"]);
    }

    #[test]
    fn no_tests_in_output() {
        let log = "** BUILD SUCCEEDED **\n** TEST SUCCEEDED **\n";
        assert_eq!(parse_xcode_tests(log).total(), 0);
        let only_summary = "Executed 1 test, with 0 failures (0 unexpected)\nExecuted 4 tests, with 0 failures (0 unexpected)\n";
        assert_eq!(parse_xcode_tests(only_summary).passed, 4);
    }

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
        let plan = plan_ios(&project, &Config::default(), None, None, false).unwrap();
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

        let test = plan.args_for(XcodeAction::Test, Some(&sim));
        assert_eq!(test.last().unwrap(), "test");
        let build = plan.args_for(XcodeAction::Build, None);
        assert!(build.contains(&"generic/platform=iOS Simulator".to_string()));
        assert!(build.contains(&"CODE_SIGNING_ALLOWED=NO".to_string()));
        assert!(plan
            .products_dir(&project.root)
            .ends_with("Build/Products/Debug-iphonesimulator"));
    }
}
