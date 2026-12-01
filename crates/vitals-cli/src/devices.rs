//! `vitals devices`: seznam zařízení, emulátorů a simulátorů, `vitals devices boot`.

use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use vitals_runner::devices::{self, Device, DeviceKind, Platform};

use crate::style;

fn root_of(path: &Path) -> std::path::PathBuf {
    vitals_core::Project::find_root(path).unwrap_or_else(|| path.to_path_buf())
}

fn kind_label(d: &Device) -> &'static str {
    match d.kind {
        DeviceKind::Physical => "zařízení",
        DeviceKind::Emulator => "emulátor",
        DeviceKind::Simulator => "simulátor",
    }
}

pub fn list(path: &Path, json: bool, all: bool) -> Result<i32> {
    let root = root_of(path);
    let devices = devices::list_all(&root);
    if json {
        println!("{}", serde_json::to_string_pretty(&devices)?);
        return Ok(0);
    }
    let android: Vec<&Device> = devices
        .iter()
        .filter(|d| d.platform == Platform::Android)
        .collect();
    println!("{}", style::bold("Android"));
    if android.is_empty() {
        println!(
            "  {}",
            style::dim("adb nenašel nic (nebo není nainstalovaný: nastav ANDROID_HOME). Emulátor vytvoříš v Android Studiu → Device Manager.")
        );
    }
    for d in &android {
        print_device(d);
    }
    println!();
    println!("{}", style::bold("iOS"));
    if !cfg!(target_os = "macos") {
        println!(
            "  {}",
            style::dim("iOS simulátory a iPhony jsou vidět jen na macOS.")
        );
    } else {
        let ios: Vec<&Device> = devices
            .iter()
            .filter(|d| d.platform == Platform::Ios)
            .collect();
        let mut hidden = 0;
        for d in &ios {
            // Vypnutých simulátorů bývají desítky: bez --all jen iPhony nejnovějšího runtime.
            if !all && d.kind == DeviceKind::Simulator && !d.online {
                let newest = ios
                    .iter()
                    .filter(|x| x.kind == DeviceKind::Simulator)
                    .filter_map(|x| x.os.clone())
                    .max_by_key(|o| runtime_key(o));
                if d.os != newest || !d.name.starts_with("iPhone") {
                    hidden += 1;
                    continue;
                }
            }
            print_device(d);
        }
        if ios.is_empty() {
            println!("  {}", style::dim("žádný simulátor ani připojený iPhone"));
        }
        if hidden > 0 {
            println!(
                "  {}",
                style::dim(&format!(
                    "… a {hidden} dalších vypnutých simulátorů (`vitals devices --all`)"
                ))
            );
        }
    }
    println!();
    println!(
        "{}",
        style::dim("Spuštění na vybraném: `vitals run --device <název nebo id>`, nastartování: `vitals devices boot <název>`.")
    );
    Ok(0)
}

fn runtime_key(os: &str) -> Vec<u64> {
    os.split(|c: char| !c.is_ascii_digit())
        .filter_map(|p| p.parse().ok())
        .collect()
}

fn print_device(d: &Device) {
    let status = if d.online {
        style::green("●")
    } else {
        style::dim("○")
    };
    let extra = [d.os.clone(), d.state.clone()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
    println!(
        "  {status} {:<28} {:<10} {}  {}",
        d.name,
        kind_label(d),
        style::dim(&d.id),
        style::dim(&extra)
    );
}

/// Najde zařízení podle zadání, nebo vrátí srozumitelnou chybu se seznamem.
pub fn resolve(root: &Path, query: &str) -> Result<Device> {
    let all = devices::list_all(root);
    if let Some(d) = devices::find(&all, query) {
        return Ok(d.clone());
    }
    let names: Vec<String> = all
        .iter()
        .filter(|d| d.online || d.kind != DeviceKind::Simulator)
        .map(|d| d.name.clone())
        .collect();
    if names.is_empty() {
        bail!("zařízení `{query}` jsem nenašel (a žádné jiné taky ne). Seznam ukáže `vitals devices`.");
    }
    bail!(
        "zařízení `{query}` jsem nenašel. Dostupná: {}. Všechno ukáže `vitals devices`.",
        names.join(", ")
    )
}

/// Připraví Android zařízení: vypnutý emulátor nastartuje. Vrátí serial.
pub fn prepare_android(root: &Path, d: &Device) -> Result<String> {
    if d.online {
        return Ok(d.id.clone());
    }
    if d.kind == DeviceKind::Emulator && d.state.as_deref() == Some("vypnutý") {
        eprintln!(
            "{} {}…",
            style::dim("Startuji emulátor"),
            style::bold(&d.name)
        );
        let serial = devices::start_avd(root, &d.id, Duration::from_secs(240))
            .map_err(anyhow::Error::msg)?;
        eprintln!("{} emulátor {} běží ({serial})", style::green("✓"), d.name);
        return Ok(serial);
    }
    let state = d.state.as_deref().unwrap_or("nepřipravené");
    let hint = if state == "unauthorized" {
        " Na telefonu potvrď povolení ladění přes USB."
    } else {
        ""
    };
    Err(anyhow!("zařízení {} je {state}.{hint}", d.name))
}

pub fn boot(path: &Path, query: &str) -> Result<i32> {
    let root = root_of(path);
    let d = resolve(&root, query)?;
    if d.online {
        println!("{} {} už běží.", style::green("✓"), d.name);
        return Ok(0);
    }
    match (d.platform, d.kind) {
        (Platform::Android, _) => {
            prepare_android(&root, &d)?;
        }
        (Platform::Ios, DeviceKind::Simulator) => {
            devices::boot_simulator(&d.id).map_err(anyhow::Error::msg)?;
            println!("{} simulátor {} běží.", style::green("✓"), d.name);
        }
        (Platform::Ios, _) => bail!(
            "iPhone {} se nastartovat nedá, připoj ho a odemkni.",
            d.name
        ),
    }
    Ok(0)
}
