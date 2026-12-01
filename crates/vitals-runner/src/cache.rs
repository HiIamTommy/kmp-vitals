//! `vitals cache`: přehled cache vývojových nástrojů na stroji a úklid starých verzí.
//!
//! Na rozdíl od `vitals clean` nemaže `prune` nic, co aktuální projekty potřebují: jen staré
//! verze Gradle a Kotlin/Native, které se dlouho nepoužily, DerivedData projektů, které už
//! neexistují nebo se dlouho neotevřely, a staré iOS DeviceSupport.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Serialize;
use vitals_core::version::Version;
use vitals_core::Project;

use crate::clean::{derived_data_home, dir_size, gradle_user_home, konan_home, spm_cache_home};

fn home_dir() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// Jedna cache v přehledu.
#[derive(Debug, Clone, Serialize)]
pub struct CacheEntry {
    pub tool: &'static str,
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    /// Co obsahuje / k čemu je.
    pub note: &'static str,
}

/// Přehled cache na stroji (jen ty, které existují).
pub fn overview() -> Vec<CacheEntry> {
    let mut out = Vec::new();
    let mut add = |tool: &'static str, name: &str, path: Option<PathBuf>, note: &'static str| {
        if let Some(p) = path.filter(|p| p.exists()) {
            out.push(CacheEntry {
                tool,
                name: name.to_string(),
                bytes: dir_size(&p),
                path: p,
                note,
            });
        }
    };
    let gradle = gradle_user_home();
    let g = |sub: &str| gradle.as_ref().map(|g| g.join(sub));
    add(
        "Gradle",
        "caches",
        g("caches"),
        "závislosti, transformace, build cache",
    );
    add(
        "Gradle",
        "distribuce",
        g("wrapper/dists"),
        "stažené verze Gradle (wrapper)",
    );
    add("Gradle", "daemon logy", g("daemon"), "logy Gradle daemonů");
    add("Gradle", "jdks", g("jdks"), "JDK stažené přes toolchains");
    let konan = konan_home();
    add(
        "Kotlin/Native",
        "toolchain",
        konan.clone(),
        "kompilátor a knihovny pro iOS (~/.konan)",
    );
    let home = home_dir();
    let h = |sub: &str| home.as_ref().map(|h| h.join(sub));
    add(
        "Android",
        "build-cache",
        h(".android/build-cache"),
        "stará cache AGP (dnes nepoužívaná)",
    );
    add(
        "Android",
        "emulátory",
        h(".android/avd"),
        "obrazy emulátorů (mazat v Device Manageru)",
    );
    add(
        "Xcode",
        "DerivedData",
        derived_data_home(),
        "výstupy a indexy Xcode",
    );
    add(
        "Xcode",
        "iOS DeviceSupport",
        h("Library/Developer/Xcode/iOS DeviceSupport"),
        "symboly pro ladění na fyzických zařízeních",
    );
    add(
        "Xcode",
        "Archives",
        h("Library/Developer/Xcode/Archives"),
        "archivy z Product → Archive (mazat v Organizeru)",
    );
    add(
        "Xcode",
        "simulátory",
        h("Library/Developer/CoreSimulator/Devices"),
        "data simulátorů",
    );
    add("Xcode", "SPM", spm_cache_home(), "stažené Swift balíčky");
    add(
        "CocoaPods",
        "cache",
        h("Library/Caches/CocoaPods"),
        "stažené pody",
    );
    out
}

/// Co `prune` smaže a proč.
#[derive(Debug, Clone, Serialize)]
pub struct PruneItem {
    pub path: PathBuf,
    pub bytes: u64,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PrunePlan {
    pub items: Vec<PruneItem>,
    /// Co se nechává a proč (aktuální verze projektu apod.).
    pub kept: Vec<String>,
}

impl PrunePlan {
    pub fn bytes(&self) -> u64 {
        self.items.iter().map(|i| i.bytes).sum()
    }
}

/// Nejnovější změna v prvních dvou úrovních složky (levné přiblížení „naposledy použito“).
fn last_used(path: &Path) -> Option<SystemTime> {
    let mut newest = fs::metadata(path).ok()?.modified().ok();
    let mut bump = |t: Option<SystemTime>| {
        if let Some(t) = t {
            if newest.is_none_or(|n| t > n) {
                newest = Some(t);
            }
        }
    };
    for e in fs::read_dir(path).into_iter().flatten().flatten() {
        bump(e.metadata().ok().and_then(|m| m.modified().ok()));
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            for e2 in fs::read_dir(e.path()).into_iter().flatten().flatten() {
                bump(e2.metadata().ok().and_then(|m| m.modified().ok()));
            }
        }
    }
    newest
}

fn days_ago(t: SystemTime) -> u64 {
    SystemTime::now()
        .duration_since(t)
        .unwrap_or(Duration::ZERO)
        .as_secs()
        / 86_400
}

fn subdirs(path: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    v.sort();
    v
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Verze Gradle ze složky (`8.10.2`, `gradle-8.10.2-bin`).
fn gradle_dir_version(name: &str) -> Option<String> {
    let n = name.strip_prefix("gradle-").unwrap_or(name);
    let n = n
        .strip_suffix("-bin")
        .or_else(|| n.strip_suffix("-all"))
        .unwrap_or(n);
    Version::parse(n)
        .filter(|v| v.suffix.is_none() || n.contains("rc") || n.contains("milestone"))?;
    Some(n.to_string())
}

/// Naplánuje úklid starých verzí, které se `days` dní nepoužily.
///
/// `project` (pokud je) chrání verze Gradle a Kotlinu, které aktuální projekt používá.
pub fn plan_prune(project: Option<&Project>, days: u64) -> PrunePlan {
    let mut plan = PrunePlan::default();
    let keep_gradle = project
        .and_then(|p| p.gradle_version())
        .map(|v| v.to_string());
    let keep_kotlin = project
        .and_then(|p| p.kotlin_version())
        .map(|v| v.to_string());
    let age = |p: &Path| last_used(p).map(days_ago).unwrap_or(0);
    let old = |p: &Path| age(p) >= days;
    let ago = |p: &Path| match age(p) {
        0 => "naposledy použito dnes".to_string(),
        1 => "naposledy použito včera".to_string(),
        n => format!("naposledy použito před {n} dny"),
    };

    if let Some(g) = gradle_user_home() {
        // caches/<verze>, daemon/<verze>, wrapper/dists/gradle-<verze>-bin.
        let mut versions_seen: Vec<String> = Vec::new();
        for (dir, what) in [
            (g.join("caches"), "cache Gradle"),
            (g.join("daemon"), "logy daemonu Gradle"),
            (g.join("wrapper/dists"), "distribuce Gradle"),
        ] {
            for d in subdirs(&dir) {
                let Some(v) = gradle_dir_version(&file_name(&d)) else {
                    continue;
                };
                if keep_gradle.as_deref() == Some(v.as_str()) {
                    if !versions_seen.contains(&v) {
                        plan.kept
                            .push(format!("Gradle {v} (používá ho tento projekt)"));
                        versions_seen.push(v);
                    }
                    continue;
                }
                if old(&d) {
                    plan.items.push(PruneItem {
                        bytes: dir_size(&d),
                        reason: format!("{what} {v}, {}", ago(&d)),
                        path: d,
                    });
                }
            }
        }
    }

    if let Some(k) = konan_home() {
        // kotlin-native-prebuilt-macos-aarch64-2.1.0
        for d in subdirs(&k) {
            let name = file_name(&d);
            if !name.starts_with("kotlin-native-prebuilt-") && !name.starts_with("kotlin-native-") {
                continue;
            }
            let Some(v) = name.rsplit('-').next().map(str::to_string) else {
                continue;
            };
            if Version::parse(&v).is_none() {
                continue;
            }
            if keep_kotlin.as_deref() == Some(v.as_str()) {
                plan.kept
                    .push(format!("Kotlin/Native {v} (používá ho tento projekt)"));
                continue;
            }
            if old(&d) {
                plan.items.push(PruneItem {
                    bytes: dir_size(&d),
                    reason: format!("Kotlin/Native {v}, {}", ago(&d)),
                    path: d,
                });
            }
        }
    }

    if let Some(dd) = derived_data_home() {
        for d in subdirs(&dd) {
            if file_name(&d) == "ModuleCache.noindex" {
                continue;
            }
            let workspace = workspace_path(&d);
            let orphan = workspace.as_ref().is_some_and(|w| !w.exists());
            if orphan {
                plan.items.push(PruneItem {
                    bytes: dir_size(&d),
                    reason: format!(
                        "DerivedData projektu, který už neexistuje ({})",
                        workspace.unwrap().display()
                    ),
                    path: d,
                });
            } else if old(&d) {
                plan.items.push(PruneItem {
                    bytes: dir_size(&d),
                    reason: format!(
                        "DerivedData {}, {}",
                        file_name(&d)
                            .rsplit_once('-')
                            .map(|x| x.0.to_string())
                            .unwrap_or_default(),
                        ago(&d)
                    ),
                    path: d,
                });
            }
        }
    }

    if let Some(ds) = home_dir().map(|h| h.join("Library/Developer/Xcode/iOS DeviceSupport")) {
        for d in subdirs(&ds) {
            if old(&d) {
                plan.items.push(PruneItem {
                    bytes: dir_size(&d),
                    reason: format!(
                        "iOS DeviceSupport {}, {} (při dalším připojení zařízení se vytvoří znovu)",
                        file_name(&d),
                        ago(&d)
                    ),
                    path: d,
                });
            }
        }
    }
    plan.items.sort_by_key(|i| std::cmp::Reverse(i.bytes));
    plan
}

/// `WorkspacePath` z `DerivedData/<projekt>/info.plist` (XML plist).
fn workspace_path(dd_project: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(dd_project.join("info.plist")).ok()?;
    let i = text.find("<key>WorkspacePath</key>")?;
    let rest = &text[i..];
    let s = rest.find("<string>")? + 8;
    let e = rest[s..].find("</string>")?;
    Some(PathBuf::from(&rest[s..s + e]))
}

pub fn delete(plan: &PrunePlan) -> Result<u64, String> {
    let mut freed = 0;
    for i in &plan.items {
        match fs::remove_dir_all(&i.path) {
            Ok(()) => freed += i.bytes,
            Err(e) if i.path.exists() => {
                return Err(format!(
                    "nejde smazat {}: {e}. Soubory nejspíš drží běžící proces (`vitals daemons stop --all`).",
                    i.path.display()
                ))
            }
            Err(_) => {}
        }
    }
    Ok(freed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradle_versions_from_dirs() {
        assert_eq!(gradle_dir_version("8.10.2").as_deref(), Some("8.10.2"));
        assert_eq!(
            gradle_dir_version("gradle-8.10.2-bin").as_deref(),
            Some("8.10.2")
        );
        assert_eq!(gradle_dir_version("gradle-9.0-all").as_deref(), Some("9.0"));
        assert_eq!(gradle_dir_version("modules-2"), None);
        assert_eq!(gradle_dir_version("transforms-4"), None);
        assert_eq!(gradle_dir_version("jars-9"), None);
    }

    #[test]
    fn workspace_from_info_plist() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("info.plist"),
            "<plist><dict><key>LastAccessedDate</key><date>x</date><key>WorkspacePath</key><string>/Users/t/App/App.xcodeproj</string></dict></plist>",
        )
        .unwrap();
        assert_eq!(
            workspace_path(dir.path()),
            Some(PathBuf::from("/Users/t/App/App.xcodeproj"))
        );
    }
}
