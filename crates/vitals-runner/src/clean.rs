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
    /// `~/Library/Developer/Xcode/DerivedData`: výstupy a indexy Xcode všech projektů.
    DerivedData,
    /// `~/Library/Caches/org.swift.swiftpm`: stažené Swift balíčky.
    SpmCache,
    /// Všechno najednou: build složky projektu, Kotlin/Native, Gradle cache, DerivedData, SPM.
    All,
}

impl CleanLevel {
    pub const ALL: [CleanLevel; 7] = [
        CleanLevel::Project,
        CleanLevel::BuildDirs,
        CleanLevel::Konan,
        CleanLevel::GradleCache,
        CleanLevel::DerivedData,
        CleanLevel::SpmCache,
        CleanLevel::All,
    ];

    /// Úrovně, ze kterých se skládá `all` v daném projektu.
    pub fn parts_of_all(project: &Project) -> Vec<CleanLevel> {
        CleanLevel::for_project(project)
            .into_iter()
            .filter(|l| *l != CleanLevel::All)
            // `project` je v Gradle projektu podmnožina `build-dirs`.
            .filter(|l| !(*l == CleanLevel::Project && project.is_gradle()))
            .collect()
    }

    /// Úrovně, které v daném projektu dávají smysl. Čistý iOS nemá Gradle,
    /// čistý Android nemá Kotlin/Native ani Xcode.
    pub fn for_project(project: &Project) -> Vec<CleanLevel> {
        let ios = !project.ios_apps.is_empty();
        CleanLevel::ALL
            .into_iter()
            .filter(|l| match l {
                CleanLevel::Project => true,
                CleanLevel::BuildDirs | CleanLevel::GradleCache => project.is_gradle(),
                CleanLevel::Konan => project.is_multiplatform(),
                CleanLevel::DerivedData | CleanLevel::SpmCache => ios,
                CleanLevel::All => true,
            })
            .collect()
    }

    /// Maže se přes `./gradlew clean` (ne smazáním složek)?
    pub fn uses_gradle(self, project: &Project) -> bool {
        self == CleanLevel::Project && project.is_gradle()
    }

    pub fn name(self) -> &'static str {
        match self {
            CleanLevel::Project => "project",
            CleanLevel::BuildDirs => "build-dirs",
            CleanLevel::Konan => "konan",
            CleanLevel::GradleCache => "gradle-cache",
            CleanLevel::DerivedData => "derived-data",
            CleanLevel::SpmCache => "spm-cache",
            CleanLevel::All => "all",
        }
    }

    /// Popis pro daný projekt (`project` znamená u čistého iOS něco jiného).
    pub fn description_for(self, project: &Project) -> &'static str {
        if self == CleanLevel::Project && !project.is_gradle() {
            return ".vitals/ios-build a DerivedData tohoto projektu (výstupy xcodebuild a Xcode)";
        }
        self.description()
    }

    pub fn description(self) -> &'static str {
        match self {
            CleanLevel::Project => "./gradlew clean (výstupy buildu projektu)",
            CleanLevel::BuildDirs => "build/ všech modulů, .gradle/, .kotlin/ a .vitals/ios-build v projektu",
            CleanLevel::Konan => "~/.konan: Kotlin/Native toolchain a cache pro iOS",
            CleanLevel::GradleCache => {
                "~/.gradle/caches: stažené závislosti a cache Gradle (pro všechny projekty)"
            }
            CleanLevel::DerivedData => {
                "~/Library/Developer/Xcode/DerivedData: výstupy a indexy Xcode (pro všechny projekty) a .vitals/ios-build projektu"
            }
            CleanLevel::SpmCache => {
                "~/Library/Caches/org.swift.swiftpm: stažené Swift balíčky (pro všechny projekty)"
            }
            CleanLevel::All => "všechno výše najednou (build složky, Kotlin/Native, Gradle cache, DerivedData, SPM)",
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
            CleanLevel::DerivedData => {
                "Xcode znovu postaví a zaindexuje každý projekt; pomáhá u podivných chyb buildu a indexu"
            }
            CleanLevel::SpmCache => "Swift balíčky se znovu stáhnou při dalším buildu",
            CleanLevel::All => "první build potom stáhne všechno znovu a potrvá výrazně déle; použij, když nic jiného nepomohlo nebo chybí místo",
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
                format!("neznámá úroveň `{s}` (povolené: project, build-dirs, konan, gradle-cache, derived-data, spm-cache, all)")
            })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CleanTarget {
    pub level: CleanLevel,
    /// Složky, které úroveň smaže (pro `project` jen informativně).
    pub paths: Vec<PathBuf>,
    /// Velikost každé složky z `paths` (ve stejném pořadí).
    pub sizes: Vec<u64>,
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

/// `~/Library/Developer/Xcode/DerivedData` (existuje jen na macOS).
pub fn derived_data_home() -> Option<PathBuf> {
    home_dir().map(|h| h.join("Library/Developer/Xcode/DerivedData"))
}

pub fn spm_cache_home() -> Option<PathBuf> {
    home_dir().map(|h| h.join("Library/Caches/org.swift.swiftpm"))
}

/// Výstupy xcodebuild a Xcode pro iOS aplikace projektu: `.vitals/ios-build` a
/// `DerivedData/<Název>-<hash>`.
fn ios_build_dirs(project: &Project) -> Vec<PathBuf> {
    let mut dirs = vec![vitals_ios_build(project)];
    let names: Vec<String> = project.ios_apps.iter().filter_map(|a| a.name()).collect();
    if let Some(dd) = derived_data_home() {
        if let Ok(rd) = fs::read_dir(&dd) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                // Xcode pojmenuje složku `<Název>-<28 znaků hashe>`.
                if names.iter().any(|name| {
                    n.strip_prefix(name.as_str())
                        .and_then(|rest| rest.strip_prefix('-'))
                        .is_some_and(|hash| hash.len() >= 20 && !hash.contains('-'))
                }) {
                    dirs.push(e.path());
                }
            }
        }
    }
    dirs.sort();
    dirs.into_iter().filter(|d| d.is_dir()).collect()
}

/// `.vitals/ios-build`: derived data, do kterých staví `vitals run ios` a `vitals test`.
fn vitals_ios_build(project: &Project) -> PathBuf {
    project.root.join(".vitals").join("ios-build")
}

fn project_build_dirs(project: &Project) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = project
        .modules
        .iter()
        .map(|m| project.root.join(&m.dir).join("build"))
        .collect();
    // KMP s iOS aplikací: výstupy xcodebuild z `vitals run ios`.
    dirs.push(vitals_ios_build(project));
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
        CleanLevel::Project if !project.is_gradle() => ios_build_dirs(project),
        CleanLevel::Project => project
            .modules
            .iter()
            .map(|m| project.root.join(&m.dir).join("build"))
            .filter(|d| d.is_dir())
            .collect(),
        // Výstupy `vitals run ios` (vlastní -derivedDataPath) jsou taky DerivedData.
        CleanLevel::DerivedData => [Some(vitals_ios_build(project)), derived_data_home()]
            .into_iter()
            .flatten()
            .filter(|d| d.is_dir())
            .collect(),
        CleanLevel::SpmCache => spm_cache_home()
            .into_iter()
            .filter(|d| d.is_dir())
            .collect(),
        CleanLevel::BuildDirs => project_build_dirs(project),
        CleanLevel::All => {
            let mut all: Vec<PathBuf> = CleanLevel::parts_of_all(project)
                .into_iter()
                .flat_map(|l| plan(project, l).paths)
                .collect();
            if project.is_gradle() && !project.ios_apps.is_empty() {
                all.extend(ios_build_dirs(project));
            }
            all.sort();
            all.dedup();
            // Složka uvnitř jiné mazané složky by se počítala dvakrát.
            let snapshot = all.clone();
            all.retain(|p| !snapshot.iter().any(|q| q != p && p.starts_with(q)));
            all
        }
        CleanLevel::Konan => konan_home().into_iter().filter(|d| d.is_dir()).collect(),
        CleanLevel::GradleCache => gradle_user_home()
            .map(|g| g.join("caches"))
            .into_iter()
            .filter(|d| d.is_dir())
            .collect(),
    };
    let sizes: Vec<u64> = paths.iter().map(|p| dir_size(p)).collect();
    CleanTarget {
        level,
        bytes: sizes.iter().sum(),
        paths,
        sizes,
    }
}

/// Smaže složky cíle. `project` v Gradle projektu se nemaže tady, ale přes `./gradlew clean`.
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
    fn kmp_ios_build_output_is_cleaned() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("settings.gradle.kts"), "include(\":shared\")\n").unwrap();
        fs::create_dir_all(root.join(".vitals/ios-build/Build")).unwrap();
        fs::write(root.join(".vitals/ios-build/Build/x"), vec![0u8; 10]).unwrap();
        let project = Project::load(root).unwrap();
        // Project.root je kanonická cesta (na Windows se liší od cesty tempdir).
        let ios_build = project.root.join(".vitals").join("ios-build");
        assert!(plan(&project, CleanLevel::DerivedData)
            .paths
            .contains(&ios_build));
        let t = plan(&project, CleanLevel::BuildDirs);
        assert!(t.paths.contains(&ios_build));
        delete(&t).unwrap();
        assert!(!ios_build.exists());
    }

    #[test]
    fn levels_per_project_kind() {
        let fixture = |n: &str| {
            Project::load(
                &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../fixtures")
                    .join(n),
            )
            .unwrap()
        };
        let names = |p: &Project| -> Vec<&str> {
            CleanLevel::for_project(p)
                .iter()
                .map(|l| l.name())
                .collect()
        };
        assert_eq!(
            names(&fixture("compose-mp")),
            [
                "project",
                "build-dirs",
                "konan",
                "gradle-cache",
                "derived-data",
                "spm-cache",
                "all"
            ]
        );
        assert_eq!(
            names(&fixture("android-only")),
            ["project", "build-dirs", "gradle-cache", "all"]
        );
        let ios = fixture("ios-only");
        assert_eq!(names(&ios), ["project", "derived-data", "spm-cache", "all"]);
        let parts: Vec<&str> = CleanLevel::parts_of_all(&fixture("android-only"))
            .iter()
            .map(|l| l.name())
            .collect();
        assert_eq!(parts, ["build-dirs", "gradle-cache"]);
        assert!(!CleanLevel::Project.uses_gradle(&ios));
        assert!(CleanLevel::Project
            .description_for(&ios)
            .contains("ios-build"));
    }

    #[test]
    fn ios_project_level_deletes_vitals_ios_build() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("App.xcodeproj")).unwrap();
        fs::create_dir_all(root.join(".vitals/ios-build/Build")).unwrap();
        fs::write(root.join(".vitals/ios-build/Build/x"), vec![0u8; 10]).unwrap();
        let project = Project::load(root).unwrap();
        let t = plan(&project, CleanLevel::Project);
        assert_eq!(t.bytes, 10);
        delete(&t).unwrap();
        assert!(!root.join(".vitals/ios-build").exists());
        assert!(root.join("App.xcodeproj").exists());
    }

    #[test]
    fn level_names_roundtrip() {
        for l in CleanLevel::ALL {
            assert_eq!(l.name().parse::<CleanLevel>().unwrap(), l);
        }
        assert!("everything".parse::<CleanLevel>().is_err());
    }
}
