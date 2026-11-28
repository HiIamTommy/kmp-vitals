//! Gradle version catalog (`gradle/libs.versions.toml`).

use std::collections::BTreeMap;

use serde::Serialize;

use crate::version::Version;

#[derive(Debug, Clone, Default, Serialize)]
pub struct VersionCatalog {
    pub versions: BTreeMap<String, String>,
    pub libraries: BTreeMap<String, CatalogLibrary>,
    pub plugins: BTreeMap<String, CatalogPlugin>,
    pub bundles: BTreeMap<String, Vec<String>>,
    /// Řádek, na kterém je daný alias (verze, knihovna, plugin) definovaný.
    #[serde(skip)]
    pub lines: BTreeMap<String, u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogLibrary {
    pub group: String,
    pub name: String,
    pub version: Option<String>,
    pub version_ref: Option<String>,
}

impl CatalogLibrary {
    pub fn coordinates(&self) -> String {
        format!("{}:{}", self.group, self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogPlugin {
    pub id: String,
    pub version: Option<String>,
    pub version_ref: Option<String>,
}

#[derive(Debug, thiserror::Error)]
#[error("neplatný version catalog: {0}")]
pub struct CatalogError(Box<toml::de::Error>);

impl From<toml::de::Error> for CatalogError {
    fn from(e: toml::de::Error) -> Self {
        CatalogError(Box::new(e))
    }
}

impl VersionCatalog {
    pub fn parse(text: &str) -> Result<VersionCatalog, CatalogError> {
        let doc: toml::Table = text.parse()?;
        let mut catalog = VersionCatalog::default();

        if let Some(versions) = doc.get("versions").and_then(|v| v.as_table()) {
            for (k, v) in versions {
                if let Some(s) = version_value(v) {
                    catalog.versions.insert(k.clone(), s);
                }
            }
        }

        if let Some(libs) = doc.get("libraries").and_then(|v| v.as_table()) {
            for (alias, v) in libs {
                if let Some(lib) = parse_library(v) {
                    catalog.libraries.insert(alias.clone(), lib);
                }
            }
        }

        if let Some(plugins) = doc.get("plugins").and_then(|v| v.as_table()) {
            for (alias, v) in plugins {
                let plugin = match v {
                    toml::Value::String(s) => {
                        let (id, ver) = split_once_opt(s, ':');
                        CatalogPlugin {
                            id: id.to_string(),
                            version: ver.map(str::to_string),
                            version_ref: None,
                        }
                    }
                    toml::Value::Table(t) => {
                        let Some(id) = t.get("id").and_then(|v| v.as_str()) else {
                            continue;
                        };
                        let (version, version_ref) = version_fields(t);
                        CatalogPlugin {
                            id: id.to_string(),
                            version,
                            version_ref,
                        }
                    }
                    _ => continue,
                };
                catalog.plugins.insert(alias.clone(), plugin);
            }
        }

        if let Some(bundles) = doc.get("bundles").and_then(|v| v.as_table()) {
            for (alias, v) in bundles {
                if let Some(arr) = v.as_array() {
                    let items = arr
                        .iter()
                        .filter_map(|i| i.as_str().map(str::to_string))
                        .collect();
                    catalog.bundles.insert(alias.clone(), items);
                }
            }
        }

        catalog.lines = alias_lines(text);
        Ok(catalog)
    }

    /// Najde knihovnu podle accessoru z build skriptu (`libs.ktor.client.core`
    /// odpovídá aliasům `ktor-client-core`, `ktor_client_core` i `ktor.client.core`).
    pub fn library_by_accessor(&self, accessor: &str) -> Option<(&str, &CatalogLibrary)> {
        let wanted = normalize_alias(accessor);
        self.libraries
            .iter()
            .find(|(alias, _)| normalize_alias(alias) == wanted)
            .map(|(a, l)| (a.as_str(), l))
    }

    pub fn plugin_by_accessor(&self, accessor: &str) -> Option<(&str, &CatalogPlugin)> {
        let wanted = normalize_alias(accessor);
        self.plugins
            .iter()
            .find(|(alias, _)| normalize_alias(alias) == wanted)
            .map(|(a, p)| (a.as_str(), p))
    }

    pub fn bundle_by_accessor(&self, accessor: &str) -> Option<(&str, &Vec<String>)> {
        let wanted = normalize_alias(accessor);
        self.bundles
            .iter()
            .find(|(alias, _)| normalize_alias(alias) == wanted)
            .map(|(a, b)| (a.as_str(), b))
    }

    /// Výsledná verze knihovny (přímo, nebo přes `version.ref`).
    pub fn library_version(&self, lib: &CatalogLibrary) -> Option<Version> {
        let raw = lib.version.as_deref().or_else(|| {
            self.versions
                .get(lib.version_ref.as_deref()?)
                .map(String::as_str)
        })?;
        Version::parse(raw)
    }

    pub fn plugin_version(&self, plugin: &CatalogPlugin) -> Option<Version> {
        let raw = plugin.version.as_deref().or_else(|| {
            self.versions
                .get(plugin.version_ref.as_deref()?)
                .map(String::as_str)
        })?;
        Version::parse(raw)
    }

    /// Verze pluginu podle jeho ID (`org.jetbrains.kotlin.multiplatform`).
    pub fn plugin_version_by_id(&self, id: &str) -> Option<Version> {
        self.plugins
            .values()
            .find(|p| p.id == id)
            .and_then(|p| self.plugin_version(p))
    }

    pub fn has_plugin_id(&self, id: &str) -> bool {
        self.plugins.values().any(|p| p.id == id)
    }
}

/// Gradle accessory nerozlišují `-`, `_` a `.` a ignorují velikost písmen.
pub fn normalize_alias(alias: &str) -> String {
    alias
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | '.'))
        .flat_map(char::to_lowercase)
        .collect()
}

fn version_value(v: &toml::Value) -> Option<String> {
    match v {
        toml::Value::String(s) => Some(s.clone()),
        toml::Value::Table(t) => ["strictly", "require", "prefer"]
            .iter()
            .find_map(|k| t.get(*k).and_then(|v| v.as_str()).map(str::to_string)),
        _ => None,
    }
}

fn version_fields(t: &toml::Table) -> (Option<String>, Option<String>) {
    match t.get("version") {
        Some(toml::Value::String(s)) => (Some(s.clone()), None),
        Some(toml::Value::Table(vt)) => {
            let r = vt.get("ref").and_then(|v| v.as_str()).map(str::to_string);
            let direct = version_value(&toml::Value::Table(vt.clone()));
            (direct, r)
        }
        _ => (
            None,
            t.get("version.ref")
                .and_then(|v| v.as_str())
                .map(str::to_string),
        ),
    }
}

fn parse_library(v: &toml::Value) -> Option<CatalogLibrary> {
    match v {
        toml::Value::String(s) => {
            let mut parts = s.splitn(3, ':');
            let group = parts.next()?.to_string();
            let name = parts.next()?.to_string();
            Some(CatalogLibrary {
                group,
                name,
                version: parts.next().map(str::to_string),
                version_ref: None,
            })
        }
        toml::Value::Table(t) => {
            let (group, name) = if let Some(module) = t.get("module").and_then(|v| v.as_str()) {
                let (g, n) = module.split_once(':')?;
                (g.to_string(), n.to_string())
            } else {
                (
                    t.get("group")?.as_str()?.to_string(),
                    t.get("name")?.as_str()?.to_string(),
                )
            };
            let (version, version_ref) = version_fields(t);
            Some(CatalogLibrary {
                group,
                name,
                version,
                version_ref,
            })
        }
        _ => None,
    }
}

fn split_once_opt(s: &str, sep: char) -> (&str, Option<&str>) {
    match s.split_once(sep) {
        Some((a, b)) => (a, Some(b)),
        None => (s, None),
    }
}

/// Hrubé mapování `alias = ...` na číslo řádku, aby nálezy mohly ukazovat do souboru.
fn alias_lines(text: &str) -> BTreeMap<String, u32> {
    let mut map = BTreeMap::new();
    let mut section = String::new();
    for (i, line) in text.lines().enumerate() {
        let t = line.trim();
        if let Some(s) = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = s.trim().to_string();
            continue;
        }
        if let Some((key, _)) = t.split_once('=') {
            let key = key.trim().trim_matches('"');
            if !key.is_empty() && !key.starts_with('#') {
                map.insert(format!("{section}.{key}"), i as u32 + 1);
            }
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOML: &str = r#"
[versions]
kotlin = "2.0.21"
ktor = "3.0.1"

[libraries]
ktor-client-core = { module = "io.ktor:ktor-client-core", version.ref = "ktor" }
gson = "com.google.code.gson:gson:2.11.0"
junit = { group = "junit", name = "junit", version = "4.13.2" }

[plugins]
kotlinMultiplatform = { id = "org.jetbrains.kotlin.multiplatform", version.ref = "kotlin" }
compose-compiler = { id = "org.jetbrains.kotlin.plugin.compose", version = "2.0.20" }

[bundles]
ktor = ["ktor-client-core"]
"#;

    #[test]
    fn parses_catalog() {
        let c = VersionCatalog::parse(TOML).unwrap();
        let (alias, lib) = c.library_by_accessor("ktor.client.core").unwrap();
        assert_eq!(alias, "ktor-client-core");
        assert_eq!(lib.coordinates(), "io.ktor:ktor-client-core");
        assert_eq!(c.library_version(lib).unwrap().to_string(), "3.0.1");
        let (_, gson) = c.library_by_accessor("gson").unwrap();
        assert_eq!(gson.version.as_deref(), Some("2.11.0"));
        assert_eq!(
            c.plugin_version_by_id("org.jetbrains.kotlin.multiplatform")
                .unwrap()
                .to_string(),
            "2.0.21"
        );
        assert_eq!(
            c.plugin_version_by_id("org.jetbrains.kotlin.plugin.compose")
                .unwrap()
                .to_string(),
            "2.0.20"
        );
        assert!(c.plugin_by_accessor("kotlin.multiplatform").is_some());
        assert_eq!(c.bundles["ktor"], vec!["ktor-client-core"]);
        assert_eq!(c.lines.get("libraries.gson"), Some(&8));
    }
}
