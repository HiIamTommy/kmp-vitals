//! `settings.gradle.kts` / `settings.gradle`: název projektu a zahrnuté moduly.

use regex::Regex;
use std::sync::LazyLock;

use super::buildscript::strip_comments;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    pub root_project_name: Option<String>,
    /// Gradle cesty modulů, např. `:shared`, `:composeApp`, `:feature:login`.
    pub includes: Vec<String>,
}

static ROOT_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"rootProject\.name\s*=\s*["']([^"']+)["']"#).unwrap());
static INCLUDE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\binclude\s*\(([^)]*)\)|\binclude\s+(["'][^\n]*)"#).unwrap());
static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"["']([^"']+)["']"#).unwrap());

impl Settings {
    pub fn parse(text: &str) -> Settings {
        let text = strip_comments(text);
        let root_project_name = ROOT_NAME.captures(&text).map(|c| c[1].to_string());
        let mut includes = Vec::new();
        for cap in INCLUDE.captures_iter(&text) {
            let args = cap.get(1).or_else(|| cap.get(2)).map_or("", |m| m.as_str());
            for q in QUOTED.captures_iter(args) {
                let mut path = q[1].trim().to_string();
                if !path.starts_with(':') {
                    path.insert(0, ':');
                }
                if !includes.contains(&path) {
                    includes.push(path);
                }
            }
        }
        Settings {
            root_project_name,
            includes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_includes() {
        let s = Settings::parse(
            r#"
rootProject.name = "MyApp"
enableFeaturePreview("TYPESAFE_PROJECT_ACCESSORS")
include(":composeApp")
include(":shared", ":feature:login")
// include(":disabled")
include 'legacy'
"#,
        );
        assert_eq!(s.root_project_name.as_deref(), Some("MyApp"));
        assert_eq!(
            s.includes,
            vec![":composeApp", ":shared", ":feature:login", ":legacy"]
        );
    }
}
