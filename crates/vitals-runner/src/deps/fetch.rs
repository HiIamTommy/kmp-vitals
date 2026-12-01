//! Zjišťování dostupných verzí. HTTP jde přes `curl` (je na macOS, Windows 10+ i Linuxu
//! a sám použije systémové certifikáty a proxy), SPM přes `git ls-remote`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use vitals_core::version::Version;

use super::{md5, Artifact, VersionMap};

pub const GOOGLE_MAVEN: &str = "https://dl.google.com/dl/android/maven2/";
pub const MAVEN_CENTRAL: &str = "https://repo1.maven.org/maven2/";
pub const PLUGIN_PORTAL: &str = "https://plugins.gradle.org/m2/";
const GRADLE_CURRENT: &str = "https://services.gradle.org/versions/current";
const COCOAPODS_CDN: &str = "https://cdn.cocoapods.org/";
/// Jak dlouho platí uložené verze.
const CACHE_TTL: Duration = Duration::from_secs(6 * 3600);

#[derive(Debug, Clone, Default)]
pub struct FetcherOptions {
    /// Vlastní Maven repozitáře (z vitals.toml). Prázdné = Google, Central, Plugin Portal.
    pub repositories: Vec<String>,
    /// Složka pro cache (`.vitals/cache`). `None` = bez cache.
    pub cache_dir: Option<PathBuf>,
    /// Ignorovat cache.
    pub refresh: bool,
}

pub struct Fetcher {
    repos: Vec<String>,
    custom_repos: bool,
    gradle_url: String,
    pods_cdn: String,
    cache_file: Option<PathBuf>,
    refresh: bool,
}

type Fetched = (Artifact, Result<Vec<String>, String>);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Cache {
    entries: BTreeMap<String, CacheEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheEntry {
    fetched: u64,
    versions: Vec<String>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn with_slash(s: &str) -> String {
    if s.ends_with('/') {
        s.to_string()
    } else {
        format!("{s}/")
    }
}

impl Fetcher {
    pub fn new(opts: FetcherOptions) -> Fetcher {
        // VITALS_MAVEN_REPOS přebije vitals.toml (testy, CI s mirrorem).
        let env_repos: Vec<String> = std::env::var("VITALS_MAVEN_REPOS")
            .ok()
            .map(|s| {
                s.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(with_slash)
                    .collect()
            })
            .unwrap_or_default();
        let custom: Vec<String> = if !env_repos.is_empty() {
            env_repos
        } else {
            opts.repositories.iter().map(|r| with_slash(r)).collect()
        };
        let custom_repos = !custom.is_empty();
        let repos = if custom_repos {
            custom
        } else {
            vec![
                GOOGLE_MAVEN.to_string(),
                MAVEN_CENTRAL.to_string(),
                PLUGIN_PORTAL.to_string(),
            ]
        };
        Fetcher {
            repos,
            custom_repos,
            gradle_url: std::env::var("VITALS_GRADLE_VERSIONS_URL")
                .unwrap_or_else(|_| GRADLE_CURRENT.to_string()),
            pods_cdn: std::env::var("VITALS_COCOAPODS_CDN")
                .map(|s| with_slash(&s))
                .unwrap_or_else(|_| COCOAPODS_CDN.to_string()),
            cache_file: opts.cache_dir.map(|d| d.join("versions.json")),
            refresh: opts.refresh,
        }
    }

    /// Repozitáře v pořadí, ve kterém je zkusit (Google pro androidx a spol., Portal pro pluginy).
    fn repos_for(&self, group: &str, plugin: bool) -> Vec<String> {
        if self.custom_repos {
            return self.repos.clone();
        }
        let google = [
            "androidx.",
            "com.android.",
            "com.google.android.",
            "com.google.firebase",
            "com.google.gms",
            "com.google.mlkit",
            "com.google.ar",
        ]
        .iter()
        .any(|p| group.starts_with(p) || group == p.trim_end_matches('.'));
        // Zbytečné dotazy navíc vedou k HTTP 429 (Plugin Portal omezuje počet požadavků).
        let order: &[&str] = if google {
            &[GOOGLE_MAVEN, MAVEN_CENTRAL]
        } else if plugin {
            &[PLUGIN_PORTAL, MAVEN_CENTRAL]
        } else {
            &[MAVEN_CENTRAL, PLUGIN_PORTAL]
        };
        order.iter().map(|s| s.to_string()).collect()
    }

    fn cache_key(a: &Artifact) -> String {
        match a {
            Artifact::Maven { group, name } => format!("maven:{group}:{name}"),
            Artifact::Plugin { id } => format!("plugin:{id}"),
            Artifact::Gradle => "gradle".into(),
            Artifact::Git { url } => format!("git:{url}"),
            Artifact::Pod { name } => format!("pod:{name}"),
        }
    }

    fn load_cache(&self) -> Cache {
        let Some(f) = &self.cache_file else {
            return Cache::default();
        };
        std::fs::read_to_string(f)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn save_cache(&self, cache: &Cache) {
        let Some(f) = &self.cache_file else { return };
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(t) = serde_json::to_string(cache) {
            let _ = std::fs::write(f, t);
        }
    }

    /// Zjistí verze všech artefaktů (paralelně, s cache).
    pub fn fetch_all(&self, artifacts: &[Artifact]) -> VersionMap {
        let mut cache = self.load_cache();
        let mut out = VersionMap::new();
        let mut todo = Vec::new();
        let fresh_after = now().saturating_sub(CACHE_TTL.as_secs());
        for a in artifacts {
            if out.contains_key(a) {
                continue;
            }
            match cache.entries.get(&Self::cache_key(a)) {
                Some(e) if !self.refresh && e.fetched >= fresh_after => {
                    out.insert(
                        a.clone(),
                        Ok(e.versions
                            .iter()
                            .filter_map(|v| Version::parse(v))
                            .collect()),
                    );
                }
                _ => {
                    if !todo.contains(a) {
                        todo.push(a.clone());
                    }
                }
            }
        }
        let results: Mutex<Vec<Fetched>> = Mutex::new(Vec::new());
        let queue = Mutex::new(todo);
        std::thread::scope(|s| {
            for _ in 0..6 {
                s.spawn(|| loop {
                    let Some(a) = queue.lock().unwrap().pop() else {
                        break;
                    };
                    let r = self.fetch(&a);
                    results.lock().unwrap().push((a, r));
                });
            }
        });
        for (a, r) in results.into_inner().unwrap() {
            if let Ok(list) = &r {
                cache.entries.insert(
                    Self::cache_key(&a),
                    CacheEntry {
                        fetched: now(),
                        versions: list.clone(),
                    },
                );
            }
            out.insert(
                a,
                r.map(|l| l.iter().filter_map(|v| Version::parse(v)).collect()),
            );
        }
        self.save_cache(&cache);
        out
    }

    fn fetch(&self, a: &Artifact) -> Result<Vec<String>, String> {
        match a {
            Artifact::Maven { group, name } => self.maven(group, name, false),
            Artifact::Plugin { id } => self.maven(id, &format!("{id}.gradle.plugin"), true),
            Artifact::Gradle => {
                let body = curl(&self.gradle_url)?.ok_or("services.gradle.org nevrátil verzi")?;
                let v: serde_json::Value =
                    serde_json::from_str(&body).map_err(|e| format!("neplatná odpověď: {e}"))?;
                let version = v
                    .get("version")
                    .and_then(|v| v.as_str())
                    .ok_or("odpověď bez verze")?;
                Ok(vec![version.to_string()])
            }
            Artifact::Git { url } => git_tags(url),
            Artifact::Pod { name } => {
                let h = md5::hex(name.as_bytes());
                let shard: Vec<String> = h.chars().take(3).map(String::from).collect();
                let url = format!("{}all_pods_versions_{}.txt", self.pods_cdn, shard.join("_"));
                let body = curl(&url)?.ok_or("CDN CocoaPods nevrátil seznam")?;
                body.lines()
                    .find_map(|l| {
                        let mut parts = l.split('/');
                        (parts.next() == Some(name.as_str()))
                            .then(|| parts.map(str::to_string).collect::<Vec<_>>())
                    })
                    .ok_or_else(|| format!("pod {name} v CocoaPods trunk není"))
            }
        }
    }

    fn maven(&self, group: &str, name: &str, plugin: bool) -> Result<Vec<String>, String> {
        let mut last_err = None;
        for repo in self.repos_for(group, plugin) {
            let url = format!(
                "{repo}{}/{name}/maven-metadata.xml",
                group.replace('.', "/")
            );
            match curl(&url) {
                Ok(Some(body)) => {
                    let versions = parse_maven_metadata(&body);
                    if !versions.is_empty() {
                        return Ok(versions);
                    }
                }
                Ok(None) => {}
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| "není v žádném repozitáři".to_string()))
    }
}

/// `<version>` z maven-metadata.xml.
pub fn parse_maven_metadata(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<version>") {
        rest = &rest[i + 9..];
        let Some(j) = rest.find("</version>") else {
            break;
        };
        out.push(rest[..j].trim().to_string());
        rest = &rest[j..];
    }
    out
}

/// GET přes curl. `Ok(None)` = 404 (zkusit jiný repozitář), `Err` = síť nebo odepřený přístup.
fn curl(url: &str) -> Result<Option<String>, String> {
    let out = Command::new("curl")
        .args([
            "-sSL",
            "--retry",
            "2",
            "--retry-delay",
            "1",
            "--connect-timeout",
            "10",
            "--max-time",
            "30",
            "-w",
            "\n%{http_code}",
            url,
        ])
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "vitals deps potřebuje curl, ten tu není".to_string()
            } else {
                format!("curl nejde spustit: {e}")
            }
        })?;
    if !out.status.success() {
        return Err(match out.status.code() {
            Some(6) => "nejde přeložit adresu (jsi online?)".into(),
            Some(7) => "nejde se připojit".into(),
            Some(28) => "vypršel čas".into(),
            Some(35) | Some(60) => "chyba TLS/certifikátu".into(),
            Some(56) => format!("spojení s {} selhalo (proxy nebo firewall?)", host(url)),
            _ => String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let (body, code) = text.rsplit_once('\n').unwrap_or(("", text.as_ref()));
    match code.trim() {
        "200" => Ok(Some(body.to_string())),
        "404" | "410" => Ok(None),
        c => Err(format!("HTTP {c} z {}", host(url))),
    }
}

fn host(url: &str) -> &str {
    url.split("://")
        .nth(1)
        .and_then(|r| r.split('/').next())
        .unwrap_or(url)
}

/// Tagy git repozitáře (bez `v` na začátku), které vypadají jako verze.
fn git_tags(url: &str) -> Result<Vec<String>, String> {
    let out = Command::new("git")
        .args(["ls-remote", "--tags", "--refs", url])
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|e| format!("git nejde spustit: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git ls-remote selhal: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split("refs/tags/").nth(1))
        .map(|t| t.trim_start_matches('v').to_string())
        .filter(|t| Version::parse(t).is_some())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata() {
        let xml = "<metadata><versioning><latest>2.0</latest><versions><version>1.0</version>\n<version> 2.0 </version></versions></versioning></metadata>";
        assert_eq!(parse_maven_metadata(xml), vec!["1.0", "2.0"]);
    }

    #[test]
    fn repo_order() {
        let f = Fetcher::new(FetcherOptions::default());
        if f.custom_repos {
            return;
        }
        assert_eq!(f.repos_for("androidx.core", false)[0], GOOGLE_MAVEN);
        assert_eq!(f.repos_for("io.ktor", false)[0], MAVEN_CENTRAL);
        assert_eq!(
            f.repos_for("org.jetbrains.kotlin.multiplatform", true)[0],
            PLUGIN_PORTAL
        );
        assert_eq!(
            f.repos_for("com.android.application", true)[0],
            GOOGLE_MAVEN
        );
    }
}
