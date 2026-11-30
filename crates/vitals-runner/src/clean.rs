//! `vitals clean`: úrovně úklidu s velikostí a cenou za další build.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use vitals_core::Project;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CleanLevel {
    /// `./gradlew clean`.
    Project,
    /// Smazání `build/` všech modulů a cache projektu (`.gradle/`, `.kotlin/`).
    BuildDirs,
    /// `~/.konan`: toolchain a cache Kotlin/Native.
    Konan,
    /// `~/.gradle/caches`: stažené závislosti a cache Gradle.
    GradleCache,
}

impl CleanLevel {
    pub const ALL: [CleanLevel; 4] = [
        CleanLevel::Project,
        CleanLevel::BuildDirs,
        CleanLevel::Konan,
        CleanLevel::GradleCache,
    ];

    pub fn name(self) -> &'static str {
        match self {
            CleanLevel::Project => "project",
            CleanLevel::BuildDirs => "build-dirs",
            CleanLevel::Konan => "konan",
            CleanLevel::GradleCache => "gradle-cache",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            CleanLevel::Project => "./gradlew clean (výstupy buildu projektu)",
            CleanLevel::BuildDirs => "build/ všech modulů, .gradle/ a .kotlin/ v projektu",
            CleanLevel::Konan => "~/.konan: Kotlin/Native toolchain a cache pro iOS",
            CleanLevel::GradleCache => {
                "~/.gradle/caches: stažené závislosti a cache Gradle (pro všechny projekty)"
            }
        }
    }

    /// Co to bude stát při dalším buildu.
    pub fn cost(self) -> &'static str {
        match self {
            CleanLevel::Project => "další build zkompiluje projekt znovu (závislosti zůstanou)",
            CleanLevel::BuildDirs => {
                "jako project, navíc Gradle znovu nakonfiguruje projekt; pomáhá, když clean nestačí"
            }
            CleanLevel::Konan => {
                "Kotlin/Native se znovu stáhne (~1 GB) a první iOS build bude o několik minut delší"
            }
            CleanLevel::GradleCache => {
                "všechny závislosti se znovu stáhnou a první build každého projektu bude pomalý"
            }
        }
    }
}

impl std::str::FromStr for CleanLevel {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        CleanLevel::ALL
            .into_iter()
            .find(|l| l.name() == s)
            .ok_or_else(|| {
                format!("neznámá úroveň `{s}` (povolené: project, build-dirs, konan, gradle-cache)")
            })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CleanTarget {
    pub level: CleanLevel,
    /// Složky, které úroveň smaže (pro `project` jen informativně).
    pub paths: Vec<PathBuf>,
    pub bytes: u64,
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// `~/.gradle`, nebo `GRADLE_USER_HOME`.
pub fn gradle_user_home() -> Option<PathBuf> {
    std::env::var_os("GRADLE_USER_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".gradle")))
}

/// `~/.konan`, nebo `KONAN_DATA_DIR`.
pub fn konan_home() -> Option<PathBuf> {
    std::env::var_os("KONAN_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".konan")))
}

/// Velikost složky v bajtech (symlinky se nesledují).
pub fn dir_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries.flatten().map(|e| dir_size(&e.path())).sum()
}

fn project_build_dirs(project: &Project) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = project
        .modules
        .iter()
        .map(|m| project.root.join(&m.dir).join("build"))
        .collect();
    dirs.push(project.root.join(".gradle"));
    dirs.push(project.root.join(".kotlin"));
    // buildSrc a build-logic mají vlastní build/ složky.
    for extra in ["buildSrc", "build-logic"] {
        dirs.push(project.root.join(extra).join("build"));
        dirs.push(project.root.join(extra).join(".gradle"));
    }
    dirs.sort();
    dirs.dedup();
    dirs.into_iter().filter(|d| d.is_dir()).collect()
}

/// Spočítá, co by která úroveň smazala.
pub fn plan(project: &Project, level: CleanLevel) -> CleanTarget {
    let paths = match level {
        CleanLevel::Project => project
            .modules
            .iter()
            .map(|m| project.root.join(&m.dir).join("build"))
            .filter(|d| d.is_dir())
            .collect(),
        CleanLevel::BuildDirs => project_build_dirs(project),
        CleanLevel::Konan => konan_home().into_iter().filter(|d| d.is_dir()).collect(),
        CleanLevel::GradleCache => gradle_user_home()
            .map(|g| g.join("caches"))
            .into_iter()
            .filter(|d| d.is_dir())
            .collect(),
    };
    let bytes = paths.iter().map(|p| dir_size(p)).sum();
    CleanTarget {
        level,
        paths,
        bytes,
    }
}

/// Smaže složky cíle. `project` se nemaže tady, ale přes `./gradlew clean`.
pub fn delete(target: &CleanTarget) -> Result<(), String> {
    for p in &target.paths {
        if let Err(e) = fs::remove_dir_all(p) {
            if p.exists() {
                return Err(format!(
                    "nejde smazat {}: {e}. Na Windows soubory často drží běžící daemon, zkus nejdřív `vitals daemons stop --all`.",
                    p.display()
                ));
            }
        }
    }
    Ok(())
}

/// `1.4 GB`, `320 MB`, `12 kB`.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "kB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 10.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 kB");
        assert_eq!(human_size(300 * 1024 * 1024), "300 MB");
        assert_eq!(human_size(3 * 1024 * 1024 * 1024 / 2), "1.5 GB");
    }

    #[test]
    fn plans_and_deletes_build_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("settings.gradle.kts"), "include(\":shared\")\n").unwrap();
        fs::create_dir_all(root.join("shared/build/classes")).unwrap();
        fs::write(root.join("shared/build/classes/A.class"), vec![0u8; 1000]).unwrap();
        fs::create_dir_all(root.join(".gradle")).unwrap();
        fs::write(root.join(".gradle/x"), vec![0u8; 24]).unwrap();
        let project = Project::load(root).unwrap();

        let t = plan(&project, CleanLevel::Project);
        assert_eq!(t.paths.len(), 1);
        assert_eq!(t.bytes, 1000);

        let t = plan(&project, CleanLevel::BuildDirs);
        assert_eq!(t.paths.len(), 2);
        assert_eq!(t.bytes, 1024);
        delete(&t).unwrap();
        assert!(!root.join("shared/build").exists());
        assert!(!root.join(".gradle").exists());
        assert!(root.join("settings.gradle.kts").exists());
    }

    #[test]
    fn level_names_roundtrip() {
        for l in CleanLevel::ALL {
            assert_eq!(l.name().parse::<CleanLevel>().unwrap(), l);
        }
        assert!("everything".parse::<CleanLevel>().is_err());
    }
}
