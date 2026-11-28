//! Spuštění nainstalované aplikace přes `adb`.

use std::path::{Path, PathBuf};
use std::process::Command;

use vitals_core::gradle::Properties;

/// Najde `adb`: ANDROID_HOME, ANDROID_SDK_ROOT, `sdk.dir` z local.properties, jinak PATH.
pub fn find_adb(project_root: &Path) -> PathBuf {
    let exe = if cfg!(windows) { "adb.exe" } else { "adb" };
    let mut sdks: Vec<PathBuf> = Vec::new();
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(v) = std::env::var_os(var) {
            sdks.push(PathBuf::from(v));
        }
    }
    if let Ok(text) = std::fs::read_to_string(project_root.join("local.properties")) {
        if let Some(dir) = Properties::parse(&text).get("sdk.dir") {
            sdks.push(PathBuf::from(dir));
        }
    }
    sdks.into_iter()
        .map(|sdk| sdk.join("platform-tools").join(exe))
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(exe))
}

/// Spustí aplikaci (launcher activity) na připojeném zařízení.
pub fn launch_app(project_root: &Path, application_id: &str) -> Result<(), String> {
    let adb = find_adb(project_root);
    let out = Command::new(&adb)
        .args([
            "shell",
            "monkey",
            "-p",
            application_id,
            "-c",
            "android.intent.category.LAUNCHER",
            "1",
        ])
        .output()
        .map_err(|e| {
            format!(
                "nejde spustit {}: {e}. Nastav ANDROID_HOME nebo přidej platform-tools do PATH.",
                adb.display()
            )
        })?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if !out.status.success()
        || text.contains("No activities found")
        || text.contains("monkey aborted")
    {
        return Err(format!(
            "aplikaci {application_id} nejde spustit: {}",
            text.trim()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adb_from_local_properties() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = dir.path().join("sdk");
        let tools = sdk.join("platform-tools");
        std::fs::create_dir_all(&tools).unwrap();
        let exe = if cfg!(windows) { "adb.exe" } else { "adb" };
        std::fs::write(tools.join(exe), "").unwrap();
        let escaped = sdk
            .display()
            .to_string()
            .replace('\\', "\\\\")
            .replace(':', "\\:");
        std::fs::write(
            dir.path().join("local.properties"),
            format!("sdk.dir={escaped}\n"),
        )
        .unwrap();
        // Proměnné prostředí můžou na stroji existovat, proto jen ověř, že výsledek je platný soubor.
        let adb = find_adb(dir.path());
        assert!(adb.is_file() || adb.as_os_str() == exe);
        if std::env::var_os("ANDROID_HOME").is_none()
            && std::env::var_os("ANDROID_SDK_ROOT").is_none()
        {
            assert_eq!(adb, tools.join(exe));
        }
    }
}
