//! `vitals devices`: Android zařízení a emulátory, iOS simulátory a připojené iPhony.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::android::find_adb;
use crate::ios::{self, Simulator};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Platform {
    Android,
    Ios,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeviceKind {
    /// Telefon nebo tablet.
    Physical,
    Emulator,
    Simulator,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Device {
    pub platform: Platform,
    pub kind: DeviceKind,
    /// Android serial, UDID simulátoru nebo iPhonu, u nespuštěného AVD jeho název.
    pub id: String,
    pub name: String,
    /// Android verze / iOS runtime, pokud je známá.
    pub os: Option<String>,
    /// Běží / je připojené a připravené.
    pub online: bool,
    /// Stav, když zařízení připravené není (`unauthorized`, `offline`, `Shutdown`).
    pub state: Option<String>,
}

impl Device {
    /// Odpovídá zadání uživatele (id, název, název AVD; bez ohledu na velikost písmen
    /// a podtržítka místo mezer).
    pub fn matches(&self, query: &str) -> bool {
        let norm = |s: &str| s.to_lowercase().replace(['_', ' '], "");
        self.id == query || norm(&self.name) == norm(query)
    }
}

/// Řádky `adb devices -l`: (serial, stav, model).
pub fn parse_adb_devices(text: &str) -> Vec<(String, String, Option<String>)> {
    text.lines()
        .skip_while(|l| !l.starts_with("List of devices"))
        .skip(1)
        .filter_map(|l| {
            let mut parts = l.split_whitespace();
            let serial = parts.next()?.to_string();
            let state = parts.next()?.to_string();
            let model = l
                .split_whitespace()
                .find_map(|p| p.strip_prefix("model:"))
                .map(|m| m.replace('_', " "));
            Some((serial, state, model))
        })
        .collect()
}

fn adb(root: &Path) -> Command {
    Command::new(find_adb(root))
}

fn output(cmd: &mut Command) -> Option<String> {
    let out = cmd.stderr(Stdio::null()).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `emulator` z Android SDK (vedle platform-tools, nebo z ANDROID_HOME).
pub fn find_emulator(root: &Path) -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        "emulator.exe"
    } else {
        "emulator"
    };
    let adb = find_adb(root);
    let mut sdks: Vec<PathBuf> = Vec::new();
    if let Some(sdk) = adb.parent().and_then(|p| p.parent()) {
        if !sdk.as_os_str().is_empty() {
            sdks.push(sdk.to_path_buf());
        }
    }
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(v) = std::env::var_os(var) {
            sdks.push(PathBuf::from(v));
        }
    }
    sdks.into_iter()
        .map(|s| s.join("emulator").join(exe))
        .find(|p| p.is_file())
}

/// Připojená Android zařízení a běžící emulátory. `None`, když adb nejde spustit.
pub fn android_connected(root: &Path) -> Option<Vec<Device>> {
    let text = output(adb(root).args(["devices", "-l"]))?;
    Some(
        parse_adb_devices(&text)
            .into_iter()
            .map(|(serial, state, model)| {
                let emulator = serial.starts_with("emulator-");
                let online = state == "device";
                let name = if emulator && online {
                    output(adb(root).args(["-s", &serial, "emu", "avd", "name"]))
                        .and_then(|t| t.lines().next().map(|l| l.trim().to_string()))
                        .filter(|n| !n.is_empty() && n != "OK")
                        .or(model.clone())
                        .unwrap_or_else(|| serial.clone())
                } else {
                    model.clone().unwrap_or_else(|| serial.clone())
                };
                let os = online
                    .then(|| {
                        output(adb(root).args([
                            "-s",
                            &serial,
                            "shell",
                            "getprop",
                            "ro.build.version.release",
                        ]))
                        .map(|v| format!("Android {}", v.trim()))
                    })
                    .flatten();
                Device {
                    platform: Platform::Android,
                    kind: if emulator {
                        DeviceKind::Emulator
                    } else {
                        DeviceKind::Physical
                    },
                    id: serial,
                    name,
                    os,
                    online,
                    state: (!online).then_some(state),
                }
            })
            .collect(),
    )
}

/// Emulátory (AVD), které nejsou spuštěné.
pub fn android_avds(root: &Path, running: &[Device]) -> Vec<Device> {
    let Some(emulator) = find_emulator(root) else {
        return Vec::new();
    };
    let Some(text) = output(Command::new(emulator).arg("-list-avds")) else {
        return Vec::new();
    };
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("INFO") && !l.contains(' '))
        .filter(|avd| {
            !running
                .iter()
                .any(|d| d.kind == DeviceKind::Emulator && d.name == *avd)
        })
        .map(|avd| Device {
            platform: Platform::Android,
            kind: DeviceKind::Emulator,
            id: avd.to_string(),
            name: avd.to_string(),
            os: None,
            online: false,
            state: Some("vypnutý".into()),
        })
        .collect()
}

fn simulator_device(s: &Simulator) -> Device {
    Device {
        platform: Platform::Ios,
        kind: DeviceKind::Simulator,
        id: s.udid.clone(),
        name: s.name.clone(),
        os: Some(s.runtime.replacen('-', " ", 1).replace('-', ".")),
        online: s.booted,
        state: (!s.booted).then(|| "vypnutý".into()),
    }
}

/// iPhony a iPady z `xcrun devicectl list devices --json-output`.
pub fn parse_devicectl(json: &str) -> Vec<Device> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let devices = v
        .pointer("/result/devices")
        .and_then(|d| d.as_array())
        .cloned()
        .unwrap_or_default();
    devices
        .iter()
        .filter_map(|d| {
            let hw = d.get("hardwareProperties")?;
            let platform = hw.get("platform").and_then(|p| p.as_str()).unwrap_or("");
            if platform != "iOS" && platform != "iPadOS" {
                return None;
            }
            let props = d.get("deviceProperties");
            let name = props
                .and_then(|p| p.get("name"))
                .and_then(|n| n.as_str())
                .or_else(|| hw.get("marketingName").and_then(|n| n.as_str()))?
                .to_string();
            let id = hw
                .get("udid")
                .and_then(|u| u.as_str())
                .or_else(|| d.get("identifier").and_then(|u| u.as_str()))?
                .to_string();
            let os = props
                .and_then(|p| p.get("osVersionNumber"))
                .and_then(|o| o.as_str())
                .map(|o| format!("iOS {o}"));
            let conn = d.get("connectionProperties");
            let tunnel = conn
                .and_then(|c| c.get("tunnelState"))
                .and_then(|t| t.as_str())
                .unwrap_or("");
            let paired = conn
                .and_then(|c| c.get("pairingState"))
                .and_then(|t| t.as_str())
                .unwrap_or("");
            let online = tunnel == "connected" || (paired == "paired" && tunnel != "unavailable");
            Some(Device {
                platform: Platform::Ios,
                kind: DeviceKind::Physical,
                id,
                name,
                os,
                online,
                state: (!online).then(|| {
                    if paired == "paired" {
                        "nepřipojený".to_string()
                    } else {
                        "nespárovaný".to_string()
                    }
                }),
            })
        })
        .collect()
}

fn ios_physical() -> Vec<Device> {
    let file = std::env::temp_dir().join(format!("vitals-devicectl-{}.json", std::process::id()));
    let ok = Command::new("xcrun")
        .args(["devicectl", "list", "devices", "--quiet", "--json-output"])
        .arg(&file)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let text = if ok {
        std::fs::read_to_string(&file).unwrap_or_default()
    } else {
        String::new()
    };
    let _ = std::fs::remove_file(&file);
    parse_devicectl(&text)
}

/// Všechna zařízení. iOS jen na macOS.
pub fn list_all(root: &Path) -> Vec<Device> {
    let mut out = Vec::new();
    // Vypnuté emulátory ukaž, i když adb nejde spustit (např. chybí platform-tools v PATH).
    let connected = android_connected(root).unwrap_or_default();
    let avds = android_avds(root, &connected);
    out.extend(connected);
    out.extend(avds);
    if cfg!(target_os = "macos") {
        out.extend(ios_physical());
        if let Ok(sims) = ios::list_simulators() {
            out.extend(sims.iter().map(simulator_device));
        }
    }
    out
}

/// Najde zařízení podle zadání. Přednost má běžící.
pub fn find<'a>(devices: &'a [Device], query: &str) -> Option<&'a Device> {
    devices
        .iter()
        .filter(|d| d.matches(query))
        .max_by_key(|d| d.online)
}

/// Spustí emulátor (AVD) a počká, až nastartuje. Vrátí jeho serial.
pub fn start_avd(root: &Path, avd: &str, timeout: Duration) -> Result<String, String> {
    let emulator = find_emulator(root)
        .ok_or("nenašel jsem Android emulátor (SDK/emulator), nastav ANDROID_HOME")?;
    let before: Vec<String> = android_connected(root)
        .unwrap_or_default()
        .into_iter()
        .map(|d| d.id)
        .collect();
    let extra = emulator_args(
        std::env::var("VITALS_EMULATOR_ARGS").ok().as_deref(),
        is_headless(),
    );
    let mut child = Command::new(emulator)
        .args(["-avd", avd])
        .args(&extra)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("emulátor nejde spustit: {e}"))?;
    let start = Instant::now();
    let mut serial: Option<String> = None;
    while start.elapsed() < timeout {
        std::thread::sleep(Duration::from_secs(2));
        // Emulátor, který hned skončí (chybí KVM/HAXM, displej, poškozené AVD), nemá smysl čekat.
        if serial.is_none() {
            if let Ok(Some(status)) = child.try_wait() {
                let args = if extra.is_empty() {
                    String::new()
                } else {
                    format!(" Argumenty navíc: {}.", extra.join(" "))
                };
                return Err(format!(
                    "emulátor {avd} hned skončil ({status}).{args} Spusť `emulator -avd {avd}` ručně a podívej se na chybu (chybí akcelerace KVM/HAXM, displej, místo na disku?)."
                ));
            }
        }
        if serial.is_none() {
            serial = android_connected(root)
                .unwrap_or_default()
                .into_iter()
                .find(|d| d.kind == DeviceKind::Emulator && !before.contains(&d.id))
                .map(|d| d.id);
        }
        if let Some(s) = &serial {
            let booted =
                output(adb(root).args(["-s", s, "shell", "getprop", "sys.boot_completed"]))
                    .is_some_and(|v| v.trim() == "1");
            if booted {
                return Ok(s.clone());
            }
        }
    }
    Err(format!(
        "emulátor {avd} nenastartoval do {} s",
        timeout.as_secs()
    ))
}

/// Bez grafického prostředí (Linux bez DISPLAY/WAYLAND_DISPLAY, typicky CI) se emulátor
/// s oknem nespustí.
fn is_headless() -> bool {
    cfg!(target_os = "linux")
        && std::env::var_os("DISPLAY").is_none()
        && std::env::var_os("WAYLAND_DISPLAY").is_none()
}

/// Argumenty emulátoru navíc: `VITALS_EMULATOR_ARGS` (oddělené mezerami) a `-no-window`
/// bez displeje.
pub fn emulator_args(env: Option<&str>, headless: bool) -> Vec<String> {
    let mut args: Vec<String> = env
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    if headless && !args.iter().any(|a| a == "-no-window") {
        args.push("-no-window".into());
    }
    args
}

/// Nastartuje simulátor (bez čekání na okno).
pub fn boot_simulator(udid: &str) -> Result<(), String> {
    let sims = ios::list_simulators()?;
    let sim = sims
        .iter()
        .find(|s| s.udid == udid)
        .ok_or_else(|| format!("simulátor {udid} neexistuje"))?;
    ios::boot(sim).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adb_devices() {
        let t = "* daemon started successfully\nList of devices attached\nemulator-5554          device product:sdk_gphone64_arm64 model:sdk_gphone64_arm64 device:emu64a transport_id:1\nR58M123ABC             unauthorized usb:1-1 transport_id:2\n\n";
        let d = parse_adb_devices(t);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].0, "emulator-5554");
        assert_eq!(d[0].1, "device");
        assert_eq!(d[0].2.as_deref(), Some("sdk gphone64 arm64"));
        assert_eq!(d[1].1, "unauthorized");
    }

    #[test]
    fn devicectl_json() {
        let j = r#"{"result":{"devices":[
            {"identifier":"X","deviceProperties":{"name":"Tomášův iPhone","osVersionNumber":"18.1"},
             "hardwareProperties":{"platform":"iOS","udid":"00008110-001","marketingName":"iPhone 15"},
             "connectionProperties":{"pairingState":"paired","tunnelState":"connected"}},
            {"identifier":"Y","deviceProperties":{"name":"Watch"},"hardwareProperties":{"platform":"watchOS","udid":"w"}}
        ]}}"#;
        let d = parse_devicectl(j);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].name, "Tomášův iPhone");
        assert_eq!(d[0].id, "00008110-001");
        assert!(d[0].online);
        assert_eq!(d[0].os.as_deref(), Some("iOS 18.1"));
    }

    #[test]
    fn extra_emulator_args() {
        assert!(emulator_args(None, false).is_empty());
        assert_eq!(emulator_args(None, true), ["-no-window"]);
        assert_eq!(
            emulator_args(Some(" -gpu  swiftshader_indirect -no-window "), true),
            ["-gpu", "swiftshader_indirect", "-no-window"]
        );
        assert_eq!(emulator_args(Some("-no-snapshot"), false), ["-no-snapshot"]);
    }

    #[test]
    fn matching() {
        let d = Device {
            platform: Platform::Android,
            kind: DeviceKind::Emulator,
            id: "emulator-5554".into(),
            name: "Pixel_8_API_35".into(),
            os: None,
            online: true,
            state: None,
        };
        assert!(d.matches("emulator-5554"));
        assert!(d.matches("pixel 8 api 35"));
        assert!(!d.matches("Pixel 9"));
    }
}
