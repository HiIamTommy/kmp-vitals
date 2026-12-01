//! Model projektu (KMP, čistý Android nebo čistý iOS) sestavený ze statických souborů.
//!
//! Model se sestaví jednou a všechna pravidla nad ním jen čtou.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::gradle::{self, BuildScript, Properties, Settings, VersionCatalog};
use crate::ui::{detect_shared_ui, SharedUi};
use crate::version::Version;
use crate::xcode::{self, DependencyManager, PbxProj, SwiftPackage};

pub const WRAPPER_JAR: &str = "gradle/wrapper/gradle-wrapper.jar";
pub const KMP_PLUGIN: &str = "org.jetbrains.kotlin.multiplatform";
pub const ANDROID_APP_PLUGIN: &str = "com.android.application";
pub const ANDROID_LIB_PLUGIN: &str = "com.android.library";
/// Nový Android KMP library plugin (AGP 8.8+).
pub const ANDROID_KMP_LIB_PLUGIN: &str = "com.android.kotlin.multiplatform.library";
pub const COMPOSE_MP_PLUGIN: &str = "org.jetbrains.compose";
pub const COMPOSE_COMPILER_PLUGIN: &str = "org.jetbrains.kotlin.plugin.compose";
pub const KOTLIN_ANDROID_PLUGIN: &str = "org.jetbrains.kotlin.android";
pub const KOTLIN_JVM_PLUGIN: &str = "org.jetbrains.kotlin.jvm";

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("{0} není adresář")]
    NotADirectory(PathBuf),
    #[error("v {0} ani v nadřazených složkách není Gradle projekt (settings.gradle(.kts)) ani iOS projekt (.xcodeproj, .xcworkspace nebo Package.swift)")]
    NotGradleProject(PathBuf),
    #[error("nejde přečíst {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path}: {source}")]
    Catalog {
        path: PathBuf,
        source: gradle::catalog::CatalogError,
    },
}

/// Soubor načtený z projektu (cesta relativně ke kořeni projektu).
#[derive(Debug, Clone)]
pub struct ProjectFile<T> {
    pub path: PathBuf,
    pub value: T,
}

#[derive(Debug, Clone)]
pub struct Project {
    pub root: PathBuf,
    pub settings: Option<ProjectFile<Settings>>,
    pub gradle_properties: Option<ProjectFile<Properties>>,
    pub wrapper_properties: Option<ProjectFile<Properties>>,
    pub catalog: Option<ProjectFile<VersionCatalog>>,
    pub has_gradlew: bool,
    pub has_gradlew_bat: bool,
    /// `gradle/wrapper/gradle-wrapper.jar`, bez kterého gradlew nic nespustí.
    pub has_wrapper_jar: bool,
    /// Kořenový build skript (`:`) je v seznamu modulů jako první.
    pub modules: Vec<Module>,
    /// Složky s Xcode projektem (typicky `iosApp`).
    pub ios_apps: Vec<IosApp>,
    pub shared_ui: SharedUi,
    pub kind: ProjectKind,
}

/// Typ projektu podle pluginů v modulech. Podle něj se vybírají pravidla a příkazy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectKind {
    /// Aspoň jeden modul má plugin `org.jetbrains.kotlin.multiplatform`.
    #[default]
    Multiplatform,
    /// Čistý Android: Android moduly (AGP), žádný KMP modul.
    Android,
    /// Jiný Gradle projekt (JVM knihovna, backend). Vitals umí jen obecné Gradle kontroly.
    Gradle,
    /// Čistý iOS: bez Gradle, jen Xcode projekt, workspace nebo Swift package.
    Ios,
}

impl ProjectKind {
    pub fn label(self) -> &'static str {
        match self {
            ProjectKind::Multiplatform => "Kotlin Multiplatform",
            ProjectKind::Android => "čistý Android",
            ProjectKind::Gradle => "Gradle (bez Androidu a KMP)",
            ProjectKind::Ios => "čistý iOS",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleKind {
    /// Kotlin Multiplatform modul.
    Multiplatform,
    AndroidApp,
    AndroidLibrary,
    Jvm,
    /// Kořenový projekt nebo modul bez známého pluginu.
    Other,
}

#[derive(Debug, Clone)]
pub struct Module {
    /// Gradle cesta (`:`, `:shared`, `:feature:login`).
    pub path: String,
    /// Složka modulu relativně ke kořeni projektu.
    pub dir: PathBuf,
    /// Build skript relativně ke kořeni projektu.
    pub build_file: Option<PathBuf>,
    pub script: Option<BuildScript>,
    /// ID použitých (applied) pluginů, aliasy z catalogu jsou přeložené na ID.
    pub plugin_ids: Vec<String>,
    pub kind: ModuleKind,
    /// Source sety nalezené na disku (`src/commonMain`, `src/iosMain`, ...).
    pub source_sets: BTreeMap<String, SourceSet>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SourceSet {
    pub name: String,
    /// Složka relativně ke kořeni projektu.
    pub dir: PathBuf,
    /// Kotlin/Java soubory relativně ke kořeni projektu.
    pub kotlin_files: Vec<PathBuf>,
    pub java_files: Vec<PathBuf>,
    pub has_compose_resources: bool,
}

impl SourceSet {
    pub fn code_file_count(&self) -> usize {
        self.kotlin_files.len() + self.java_files.len()
    }
}

/// iOS aplikace: složka s Xcode projektem (v KMP typicky `iosApp`, v čistém iOS kořen).
#[derive(Debug, Clone, Serialize)]
pub struct IosApp {
    /// Složka relativně ke kořeni projektu (prázdná cesta = kořen).
    pub dir: PathBuf,
    pub xcodeproj: Option<PathBuf>,
    /// `.xcworkspace` (CocoaPods ho vyžaduje). Workspace uvnitř `.xcodeproj` se nepočítá.
    pub workspace: Option<PathBuf>,
    pub swift_files: Vec<PathBuf>,
    /// `Info.plist` soubory aplikace a jejích targetů (relativně ke kořeni).
    pub info_plists: Vec<PathBuf>,
    #[serde(skip)]
    pub pbxproj: Option<PbxProj>,
    /// `project.pbxproj` relativně ke kořeni.
    pub pbxproj_path: Option<PathBuf>,
    pub package: Option<SwiftPackage>,
    pub package_resolved: Option<PathBuf>,
    pub podfile: Option<PathBuf>,
    pub podfile_lock: Option<PathBuf>,
    pub cartfile: Option<PathBuf>,
    /// Sdílená schémata z projektu i workspace.
    pub schemes: Vec<String>,
}

impl IosApp {
    pub fn dependency_managers(&self) -> Vec<DependencyManager> {
        let mut out = Vec::new();
        let spm = self
            .pbxproj
            .as_ref()
            .is_some_and(|p| !p.packages.is_empty())
            || self
                .package
                .as_ref()
                .is_some_and(|p| !p.dependency_lines.is_empty())
            || self.package_resolved.is_some();
        if spm {
            out.push(DependencyManager::Spm);
        }
        if self.podfile.is_some() {
            out.push(DependencyManager::CocoaPods);
        }
        if self.cartfile.is_some() {
            out.push(DependencyManager::Carthage);
        }
        out
    }

    /// Název aplikace: Xcode projekt, workspace, nebo název Swift package.
    pub fn name(&self) -> Option<String> {
        self.xcodeproj
            .as_ref()
            .or(self.workspace.as_ref())
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .or_else(|| self.package.as_ref().and_then(|p| p.name.clone()))
    }
}

impl Module {
    pub fn has_plugin(&self, id: &str) -> bool {
        self.plugin_ids.iter().any(|p| p == id)
    }

    pub fn is_multiplatform(&self) -> bool {
        self.kind == ModuleKind::Multiplatform
    }

    /// Modul s klasickým AGP pluginem (aplikace nebo knihovna).
    pub fn is_android(&self) -> bool {
        matches!(
            self.kind,
            ModuleKind::AndroidApp | ModuleKind::AndroidLibrary
        )
    }

    /// Modul s Android částí: AGP plugin (i nový KMP library plugin) nebo target `androidTarget()`.
    pub fn has_android_part(&self) -> bool {
        self.is_android()
            || self.has_plugin(ANDROID_KMP_LIB_PLUGIN)
            || self.script.as_ref().is_some_and(|s| {
                s.targets
                    .iter()
                    .any(|t| t.kind == "androidTarget" || t.kind == "android")
            })
    }

    /// Je modul Android aplikace (AGP `com.android.application`, i v KMP modulu)?
    pub fn is_android_app(&self) -> bool {
        self.kind == ModuleKind::AndroidApp || self.has_plugin(ANDROID_APP_PLUGIN)
    }

    /// `AndroidManifest.xml` modulu (`src/main`, v KMP `src/androidMain`), relativně ke kořeni.
    pub fn android_manifests(&self, root: &Path) -> Vec<PathBuf> {
        ["main", "androidMain"]
            .iter()
            .map(|s| self.dir.join("src").join(s).join("AndroidManifest.xml"))
            .filter(|p| root.join(p).is_file())
            .collect()
    }

    /// Celočíselná vlastnost Android DSL (`targetSdk = 35`, `targetSdkVersion 35`,
    /// `compileSdk = libs.versions.android.compileSdk.get().toInt()`). Vrací hodnotu a řádek.
    pub fn android_int(
        &self,
        names: &[&str],
        catalog: Option<&VersionCatalog>,
    ) -> Option<(u32, u32)> {
        let script = self.script.as_ref()?;
        for name in names {
            let re = regex::Regex::new(&format!(
                r#"\b{name}\s*(?:=|\()?\s*(?:(\d+)|libs\.versions\.([A-Za-z0-9_.]+?)\.get\(\)|["'](\d+)["'])"#
            ))
            .ok()?;
            for c in re.captures_iter(&script.code) {
                let line = script.line_at(c.get(0).unwrap().start());
                let value = if let Some(n) = c.get(1).or(c.get(3)) {
                    n.as_str().parse().ok()
                } else {
                    let alias = gradle::catalog::normalize_alias(&c[2]);
                    catalog.and_then(|cat| {
                        cat.versions
                            .iter()
                            .find(|(k, _)| gradle::catalog::normalize_alias(k) == alias)
                            .and_then(|(_, v)| v.trim().parse().ok())
                    })
                };
                if let Some(v) = value {
                    return Some((v, line));
                }
            }
        }
        None
    }

    pub fn display_name(&self) -> &str {
        if self.path == ":" {
            "(root)"
        } else {
            &self.path
        }
    }

    /// Hodnota `applicationId = "..."` z build skriptu, pokud je napsaná jako literál.
    pub fn application_id(&self) -> Option<String> {
        self.string_property("applicationId")
    }

    pub fn namespace(&self) -> Option<String> {
        self.string_property("namespace")
    }

    fn string_property(&self, name: &str) -> Option<String> {
        let script = self.script.as_ref()?;
        let re = regex::Regex::new(&format!(r#"\b{name}\s*=?\s*["']([^"']+)["']"#)).ok()?;
        re.captures(&script.code).map(|c| c[1].to_string())
    }
}

impl Project {
    /// Najde kořen Gradle projektu (složku se `settings.gradle(.kts)`) od `start` nahoru.
    pub fn find_root(start: &Path) -> Option<PathBuf> {
        let mut dir = simplify_path(start.canonicalize().ok()?);
        loop {
            if dir.join("settings.gradle.kts").is_file() || dir.join("settings.gradle").is_file() {
                return Some(dir);
            }
            if !dir.pop() {
                return None;
            }
        }
    }

    /// Načte projekt. `start` může být kořen nebo kterákoli složka uvnitř.
    pub fn load(start: &Path) -> Result<Project, LoadError> {
        if !start.is_dir() {
            return Err(LoadError::NotADirectory(start.to_path_buf()));
        }
        let root = match Self::find_root(start) {
            Some(root) => root,
            None => {
                return match find_ios_root(start) {
                    Some(root) => Ok(Self::load_ios(root)),
                    None => Err(LoadError::NotGradleProject(start.to_path_buf())),
                }
            }
        };

        let settings =
            read_first(&root, &["settings.gradle.kts", "settings.gradle"])?.map(|(path, text)| {
                ProjectFile {
                    value: Settings::parse(&text),
                    path,
                }
            });
        let gradle_properties =
            read_first(&root, &["gradle.properties"])?.map(|(path, text)| ProjectFile {
                value: Properties::parse(&text),
                path,
            });
        let wrapper_properties = read_first(&root, &["gradle/wrapper/gradle-wrapper.properties"])?
            .map(|(path, text)| ProjectFile {
                value: Properties::parse(&text),
                path,
            });
        let catalog = match read_first(&root, &["gradle/libs.versions.toml"])? {
            Some((path, text)) => Some(ProjectFile {
                value: VersionCatalog::parse(&text).map_err(|source| LoadError::Catalog {
                    path: path.clone(),
                    source,
                })?,
                path,
            }),
            None => None,
        };

        let mut module_paths = vec![":".to_string()];
        if let Some(s) = &settings {
            module_paths.extend(s.value.includes.iter().cloned());
        }
        let mut modules = Vec::new();
        for path in module_paths {
            modules.push(load_module(
                &root,
                &path,
                catalog.as_ref().map(|c| &c.value),
            )?);
        }

        let ios_apps = find_ios_apps(&root, false);
        let mut project = Project {
            has_gradlew: root.join("gradlew").is_file(),
            has_gradlew_bat: root.join("gradlew.bat").is_file(),
            has_wrapper_jar: root.join(WRAPPER_JAR).is_file(),
            root,
            settings,
            gradle_properties,
            wrapper_properties,
            catalog,
            modules,
            ios_apps,
            shared_ui: SharedUi::default(),
            kind: ProjectKind::default(),
        };
        project.kind = detect_kind(&project.modules);
        project.shared_ui = detect_shared_ui(&project);
        Ok(project)
    }

    /// Čistý iOS projekt: žádný Gradle, jen iOS aplikace v kořeni.
    fn load_ios(root: PathBuf) -> Project {
        let ios_apps = find_ios_apps(&root, true);
        Project {
            root,
            settings: None,
            gradle_properties: None,
            wrapper_properties: None,
            catalog: None,
            has_gradlew: false,
            has_gradlew_bat: false,
            has_wrapper_jar: false,
            modules: Vec::new(),
            ios_apps,
            shared_ui: SharedUi::default(),
            kind: ProjectKind::Ios,
        }
    }

    /// Jde o Gradle projekt (KMP, Android, jiný)? Čistý iOS ne.
    pub fn is_gradle(&self) -> bool {
        self.kind != ProjectKind::Ios
    }

    /// Název projektu: `rootProject.name`, u čistého iOS název Xcode projektu.
    pub fn name(&self) -> Option<String> {
        self.settings
            .as_ref()
            .and_then(|s| s.value.root_project_name.clone())
            .or_else(|| self.ios_apps.first().and_then(IosApp::name))
    }

    pub fn module(&self, path: &str) -> Option<&Module> {
        self.modules.iter().find(|m| m.path == path)
    }

    pub fn multiplatform_modules(&self) -> impl Iterator<Item = &Module> {
        self.modules.iter().filter(|m| m.is_multiplatform())
    }

    pub fn is_multiplatform(&self) -> bool {
        self.kind == ProjectKind::Multiplatform
    }

    /// Android moduly (AGP aplikace a knihovny).
    pub fn android_modules(&self) -> impl Iterator<Item = &Module> {
        self.modules.iter().filter(|m| m.is_android())
    }

    /// Má projekt Android část: AGP modul, nebo KMP modul s Android targetem.
    pub fn has_android(&self) -> bool {
        self.modules.iter().any(Module::has_android_part)
    }

    /// Má projekt iOS část: Xcode aplikaci, nebo KMP modul s Apple targetem.
    pub fn has_ios(&self) -> bool {
        !self.ios_apps.is_empty()
            || self.multiplatform_modules().any(|m| {
                m.script.as_ref().is_some_and(|s| {
                    s.targets.iter().any(|t| {
                        t.kind.starts_with("ios")
                            || t.kind.starts_with("macos")
                            || t.kind.starts_with("tvos")
                            || t.kind.starts_with("watchos")
                    })
                })
            })
    }

    pub fn gradle_version(&self) -> Option<Version> {
        gradle::wrapper_gradle_version(&self.wrapper_properties.as_ref()?.value)
    }

    /// Verze Kotlinu: z catalogu (plugin nebo `versions.kotlin`), jinak z build skriptů.
    pub fn kotlin_version(&self) -> Option<Version> {
        if let Some(c) = &self.catalog {
            let c = &c.value;
            for id in [KMP_PLUGIN, KOTLIN_ANDROID_PLUGIN, KOTLIN_JVM_PLUGIN] {
                if let Some(v) = c.plugin_version_by_id(id) {
                    return Some(v);
                }
            }
            if let Some(v) = c.versions.get("kotlin").and_then(|v| Version::parse(v)) {
                return Some(v);
            }
        }
        let re = regex::Regex::new(
            r#"(?:kotlin\(\s*"multiplatform"\s*\)|id\(\s*"org\.jetbrains\.kotlin\.(?:multiplatform|android|jvm)"\s*\))\s*version\s*"([^"]+)""#,
        )
        .expect("platný regex");
        self.modules.iter().find_map(|m| {
            let s = m.script.as_ref()?;
            Version::parse(&re.captures(&s.code)?[1])
        })
    }

    /// Verze pluginu podle ID z catalogu, jinak z `id("...") version "..."` v build skriptech.
    pub fn plugin_version(&self, id: &str) -> Option<Version> {
        if let Some(v) = self
            .catalog
            .as_ref()
            .and_then(|c| c.value.plugin_version_by_id(id))
        {
            return Some(v);
        }
        let re = regex::Regex::new(&format!(
            r#"id\(\s*"{}"\s*\)\s*version\s*"([^"]+)""#,
            regex::escape(id)
        ))
        .ok()?;
        self.modules.iter().find_map(|m| {
            let s = m.script.as_ref()?;
            Version::parse(&re.captures(&s.code)?[1])
        })
    }

    pub fn agp_version(&self) -> Option<Version> {
        self.plugin_version(ANDROID_APP_PLUGIN)
            .or_else(|| self.plugin_version(ANDROID_LIB_PLUGIN))
            .or_else(|| self.plugin_version(ANDROID_KMP_LIB_PLUGIN))
    }

    pub fn compose_mp_version(&self) -> Option<Version> {
        self.plugin_version(COMPOSE_MP_PLUGIN)
    }

    /// Absolutní cesta k souboru v projektu.
    pub fn abs(&self, rel: &Path) -> PathBuf {
        self.root.join(rel)
    }

    /// Načte textový soubor z projektu (relativní cesta). Chyby čtení vrací jako `None`.
    pub fn read_to_string(&self, rel: &Path) -> Option<String> {
        fs::read_to_string(self.abs(rel)).ok()
    }
}

/// Na Windows vrací `canonicalize` cesty s prefixem `\\?\` (`\\?\D:\proj`), které
/// v hláškách matou a některé nástroje je neumí. Prefix se odstraní, když to jde.
pub fn simplify_path(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        let b = rest.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            return PathBuf::from(rest);
        }
    }
    path
}

fn read_first(root: &Path, names: &[&str]) -> Result<Option<(PathBuf, String)>, LoadError> {
    for name in names {
        let abs = root.join(name);
        if abs.is_file() {
            let text = fs::read_to_string(&abs).map_err(|source| LoadError::Io {
                path: abs.clone(),
                source,
            })?;
            return Ok(Some((PathBuf::from(name), text)));
        }
    }
    Ok(None)
}

fn load_module(
    root: &Path,
    path: &str,
    catalog: Option<&VersionCatalog>,
) -> Result<Module, LoadError> {
    let dir: PathBuf = path
        .trim_start_matches(':')
        .split(':')
        .filter(|s| !s.is_empty())
        .collect();
    let mut build_file = None;
    let mut script = None;
    for (name, kts) in [("build.gradle.kts", true), ("build.gradle", false)] {
        let rel = dir.join(name);
        let abs = root.join(&rel);
        if abs.is_file() {
            let text = fs::read_to_string(&abs).map_err(|source| LoadError::Io {
                path: abs.clone(),
                source,
            })?;
            script = Some(BuildScript::parse(&text, kts));
            build_file = Some(rel);
            break;
        }
    }

    let mut plugin_ids = Vec::new();
    if let Some(s) = &script {
        for p in s.plugins.iter().filter(|p| p.applied) {
            let id = match (&p.id, &p.catalog_accessor) {
                (Some(id), _) => Some(normalize_plugin_id(id)),
                (None, Some(acc)) => catalog
                    .and_then(|c| c.plugin_by_accessor(acc))
                    .map(|(_, p)| p.id.clone()),
                _ => None,
            };
            if let Some(id) = id {
                if !plugin_ids.contains(&id) {
                    plugin_ids.push(id);
                }
            }
        }
    }

    let has = |id: &str| plugin_ids.iter().any(|p| p == id);
    let kind = if has(KMP_PLUGIN) {
        ModuleKind::Multiplatform
    } else if has(ANDROID_APP_PLUGIN) {
        ModuleKind::AndroidApp
    } else if has(ANDROID_LIB_PLUGIN) {
        ModuleKind::AndroidLibrary
    } else if let Some(kind) = convention_kind(&plugin_ids) {
        kind
    } else if has(KOTLIN_JVM_PLUGIN) || has("java-library") || has("java") {
        ModuleKind::Jvm
    } else if path != ":" {
        layout_kind(root, &dir, script.as_ref())
    } else {
        ModuleKind::Other
    };

    let source_sets = if path == ":" && kind == ModuleKind::Other {
        BTreeMap::new()
    } else {
        find_source_sets(root, &dir)
    };

    Ok(Module {
        path: path.to_string(),
        dir,
        build_file,
        script,
        plugin_ids,
        kind,
        source_sets,
    })
}

/// Druh modulu podle názvu convention pluginu z `build-logic`
/// (`nowinandroid.android.application`, `myapp.kmp.library`).
fn convention_kind(plugin_ids: &[String]) -> Option<ModuleKind> {
    for id in plugin_ids {
        let id = id.to_ascii_lowercase();
        // Pluginy JetBrains, Googlu a Gradlu jsou známé, convention pluginy mají vlastní ID.
        if id.starts_with("org.jetbrains.")
            || id.starts_with("com.android.")
            || id.starts_with("com.google.")
            || !id.contains('.')
        {
            continue;
        }
        let parts: Vec<&str> = id.split(['.', '-', '_']).collect();
        if parts
            .iter()
            .any(|p| *p == "multiplatform" || *p == "kmp" || *p == "kmm")
        {
            return Some(ModuleKind::Multiplatform);
        }
        if parts.contains(&"android") {
            return Some(
                if parts.contains(&"application") || parts.contains(&"app") {
                    ModuleKind::AndroidApp
                } else {
                    ModuleKind::AndroidLibrary
                },
            );
        }
    }
    None
}

/// Druh modulu podle složek a bloků, když plugin neprozradí nic (convention plugin
/// s neobvyklým názvem, `apply plugin:` v Groovy).
fn layout_kind(root: &Path, dir: &Path, script: Option<&BuildScript>) -> ModuleKind {
    let src = root.join(dir).join("src");
    if src.join("commonMain").is_dir() {
        return ModuleKind::Multiplatform;
    }
    let android_block = script.is_some_and(|s| s.has_block("android"));
    if android_block || src.join("main/AndroidManifest.xml").is_file() {
        let is_app = script.is_some_and(|s| s.code.contains("applicationId"));
        return if is_app {
            ModuleKind::AndroidApp
        } else {
            ModuleKind::AndroidLibrary
        };
    }
    ModuleKind::Other
}

fn detect_kind(modules: &[Module]) -> ProjectKind {
    if modules.iter().any(Module::is_multiplatform) {
        ProjectKind::Multiplatform
    } else if modules
        .iter()
        .any(|m| m.is_android() || m.has_plugin(ANDROID_KMP_LIB_PLUGIN))
    {
        ProjectKind::Android
    } else {
        ProjectKind::Gradle
    }
}

/// Je ve složce iOS projekt (Xcode projekt, workspace nebo Swift package)?
fn is_ios_dir(dir: &Path) -> bool {
    dir.join("Package.swift").is_file()
        || fs::read_dir(dir).is_ok_and(|rd| {
            rd.flatten().any(|e| {
                let n = e.file_name();
                let n = n.to_string_lossy();
                n.ends_with(".xcodeproj") || n.ends_with(".xcworkspace")
            })
        })
}

/// Kořen čistého iOS projektu: `start` nebo nejbližší nadřazená složka s Xcode
/// projektem nebo `Package.swift`.
fn find_ios_root(start: &Path) -> Option<PathBuf> {
    let mut dir = simplify_path(start.canonicalize().ok()?);
    loop {
        if is_ios_dir(&dir) {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// Zkratky pluginů (`kotlin-android`, `com.android.application`) na plné ID.
fn normalize_plugin_id(id: &str) -> String {
    match id {
        "kotlin-multiplatform" => KMP_PLUGIN.to_string(),
        "kotlin-android" => KOTLIN_ANDROID_PLUGIN.to_string(),
        "kotlin" | "kotlin-jvm" => KOTLIN_JVM_PLUGIN.to_string(),
        other => other.to_string(),
    }
}

/// Složky, které se nikdy neprocházejí.
pub const SKIP_DIRS: &[&str] = &[
    "build",
    ".gradle",
    ".git",
    ".idea",
    "node_modules",
    ".kotlin",
    ".vitals",
    "Pods",
    "DerivedData",
    // SPM a Carthage si sem stahují závislosti.
    ".build",
    "Carthage",
    ".swiftpm",
];

fn find_source_sets(root: &Path, module_dir: &Path) -> BTreeMap<String, SourceSet> {
    let mut out = BTreeMap::new();
    let src = root.join(module_dir).join("src");
    let Ok(entries) = fs::read_dir(&src) else {
        return out;
    };
    for entry in entries.flatten() {
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let dir_rel = module_dir.join("src").join(&name);
        let mut set = SourceSet {
            name: name.clone(),
            dir: dir_rel.clone(),
            has_compose_resources: root.join(&dir_rel).join("composeResources").is_dir(),
            ..Default::default()
        };
        walk_files(
            root,
            &dir_rel,
            &mut |rel| match rel.extension().and_then(|e| e.to_str()) {
                Some("kt") => set.kotlin_files.push(rel.to_path_buf()),
                Some("java") => set.java_files.push(rel.to_path_buf()),
                _ => {}
            },
        );
        set.kotlin_files.sort();
        set.java_files.sort();
        out.insert(name, set);
    }
    out
}

/// Projde soubory pod `rel_dir` (relativně ke `root`) a vynechá build/cache složky.
pub fn walk_files(root: &Path, rel_dir: &Path, f: &mut dyn FnMut(&Path)) {
    let Ok(entries) = fs::read_dir(root.join(rel_dir)) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        let rel = rel_dir.join(&name);
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            if SKIP_DIRS.iter().any(|s| name == *s) {
                continue;
            }
            walk_files(root, &rel, f);
        } else if ft.is_file() {
            f(&rel);
        }
    }
}

fn find_ios_apps(root: &Path, include_root: bool) -> Vec<IosApp> {
    let mut apps = Vec::new();
    if include_root {
        apps.push(load_ios_app(root, PathBuf::new()));
        return apps;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return apps;
    };
    let mut dirs: Vec<_> = entries
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .collect();
    dirs.sort_by_key(|e| e.file_name());
    for entry in dirs {
        let name = entry.file_name().to_string_lossy().into_owned();
        if SKIP_DIRS.contains(&name.as_str()) || name.starts_with('.') {
            continue;
        }
        let looks_like_ios = name.eq_ignore_ascii_case("iosApp") || {
            let abs = root.join(&name);
            fs::read_dir(&abs).is_ok_and(|rd| {
                rd.flatten().any(|e| {
                    let n = e.file_name();
                    let n = n.to_string_lossy();
                    n.ends_with(".xcodeproj") || n.ends_with(".xcworkspace")
                })
            })
        };
        if looks_like_ios {
            apps.push(load_ios_app(root, PathBuf::from(&name)));
        }
    }
    apps
}

fn load_ios_app(root: &Path, rel: PathBuf) -> IosApp {
    let abs = root.join(&rel);
    let mut names: Vec<String> = fs::read_dir(&abs)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    // Pods.xcodeproj leží v Pods/, takže sem nepatří.
    let xcodeproj = names
        .iter()
        .find(|n| n.ends_with(".xcodeproj"))
        .map(|n| rel.join(n));
    let workspace = names
        .iter()
        .find(|n| n.ends_with(".xcworkspace"))
        .map(|n| rel.join(n));
    let file = |name: &str| {
        let p = rel.join(name);
        root.join(&p).is_file().then_some(p)
    };

    let pbxproj_path = xcodeproj
        .as_ref()
        .map(|x| x.join("project.pbxproj"))
        .filter(|p| root.join(p).is_file());
    let pbxproj = pbxproj_path
        .as_ref()
        .and_then(|p| fs::read_to_string(root.join(p)).ok())
        .map(|t| PbxProj::parse(&t));
    let package = file("Package.swift").and_then(|p| {
        let text = fs::read_to_string(root.join(&p)).ok()?;
        Some(SwiftPackage::parse(p, &text))
    });
    let mut schemes = Vec::new();
    for c in xcodeproj.iter().chain(workspace.iter()) {
        schemes.extend(xcode::shared_schemes(&root.join(c)));
    }
    schemes.sort();
    schemes.dedup();

    let mut swift_files = Vec::new();
    let mut info_plists = Vec::new();
    walk_files(root, &rel, &mut |p| {
        if p.extension().is_some_and(|e| e == "swift") {
            swift_files.push(p.to_path_buf());
        } else if p
            .file_name()
            .is_some_and(|n| n.to_string_lossy().ends_with("Info.plist"))
        {
            info_plists.push(p.to_path_buf());
        }
    });
    IosApp {
        package_resolved: xcode::find_package_resolved(&abs).map(|p| rel.join(p)),
        podfile: file("Podfile"),
        podfile_lock: file("Podfile.lock"),
        cartfile: file("Cartfile"),
        dir: rel,
        xcodeproj,
        workspace,
        swift_files,
        info_plists,
        pbxproj,
        pbxproj_path,
        package,
        schemes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convention_plugin_kinds() {
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            convention_kind(&ids(&["nowinandroid.android.application"])),
            Some(ModuleKind::AndroidApp)
        );
        assert_eq!(
            convention_kind(&ids(&["nowinandroid.android.feature.impl"])),
            Some(ModuleKind::AndroidLibrary)
        );
        assert_eq!(
            convention_kind(&ids(&["myapp.kmp.library"])),
            Some(ModuleKind::Multiplatform)
        );
        assert_eq!(
            convention_kind(&ids(&["org.jetbrains.kotlin.plugin.serialization"])),
            None
        );
        assert_eq!(convention_kind(&ids(&["com.google.devtools.ksp"])), None);
    }

    #[test]
    fn strips_windows_verbatim_prefix() {
        assert_eq!(
            simplify_path(PathBuf::from(r"\\?\D:\Programing\proj")),
            PathBuf::from(r"D:\Programing\proj")
        );
        assert_eq!(
            simplify_path(PathBuf::from(r"\\?\UNC\server\share\proj")),
            PathBuf::from(r"\\server\share\proj")
        );
        assert_eq!(
            simplify_path(PathBuf::from("/home/me/proj")),
            PathBuf::from("/home/me/proj")
        );
    }
}
