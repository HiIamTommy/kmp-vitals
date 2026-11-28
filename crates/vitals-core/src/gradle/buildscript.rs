//! Heuristické statické čtení `build.gradle.kts` (a `build.gradle`).
//!
//! Build skript je Kotlin kód a spolehlivě ho staticky rozparsovat nejde. Tady stačí
//! rozpoznat bloky (`kotlin { }`, `sourceSets { }`, `commonMain.dependencies { }`),
//! pluginy, targety a závislosti. Přesný model dodá později Gradle init script.

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

/// Jeden blok `název { ... }` v build skriptu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// Text před `{` (např. `commonMain.dependencies`, `val iosMain by getting`).
    pub header: String,
    /// Bajtový offset `{`.
    pub start: usize,
    /// Bajtový offset odpovídající `}` (nebo konec souboru).
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PluginRef {
    /// ID pluginu, pokud je známé přímo (`id("...")`, `kotlin("...")`).
    pub id: Option<String>,
    /// Accessor do catalogu (`libs.plugins.kotlin.multiplatform` → `kotlin.multiplatform`).
    pub catalog_accessor: Option<String>,
    /// `false` pro `apply false` (typicky v kořenovém build skriptu).
    pub applied: bool,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DependencyNotation {
    /// `libs.ktor.client.core` (accessor bez `libs.`).
    Catalog {
        accessor: String,
    },
    /// `libs.bundles.ktor`.
    Bundle {
        accessor: String,
    },
    /// `"group:name:version"`.
    Coordinates {
        group: String,
        name: String,
        version: Option<String>,
    },
    /// `project(":shared")` nebo `projects.shared`.
    Project {
        path: String,
    },
    /// `compose.runtime`, `compose.material3` (accessory pluginu Compose Multiplatform).
    Compose {
        accessor: String,
    },
    Other {
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeclaredDependency {
    /// `implementation`, `api`, `testImplementation`, ...
    pub configuration: String,
    pub notation: DependencyNotation,
    /// Source set, do kterého závislost patří (`commonMain`, `iosMain`), nebo `None`
    /// pro klasický blok `dependencies { }` mimo `kotlin { }`.
    pub source_set: Option<String>,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TargetDecl {
    /// Funkce, kterou je target deklarovaný (`androidTarget`, `iosArm64`, `jvm`, ...).
    pub kind: String,
    /// Vlastní název (`jvm("desktop")` → `desktop`), jinak stejný jako `kind`.
    pub name: String,
    pub line: u32,
}

#[derive(Debug, Clone, Default)]
pub struct BuildScript {
    /// Původní text.
    pub text: String,
    /// Text s komentáři nahrazenými mezerami (offsety i řádky sedí s originálem).
    pub code: String,
    pub is_kotlin_dsl: bool,
    pub blocks: Vec<Block>,
    pub plugins: Vec<PluginRef>,
    pub dependencies: Vec<DeclaredDependency>,
    pub targets: Vec<TargetDecl>,
    line_starts: Vec<usize>,
}

static DEP_CALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(implementation|api|compileOnly|runtimeOnly|testImplementation|testApi|androidTestImplementation|debugImplementation|releaseImplementation|testCompileOnly|kapt|ksp|coreLibraryDesugaring)\s*\(",
    )
    .unwrap()
});
static PLUGIN_ALIAS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\balias\s*\(\s*libs\.plugins\.([A-Za-z0-9_.]+)\s*\)").unwrap());
static PLUGIN_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\bid\s*\(?\s*["']([A-Za-z0-9_.\-]+)["']\s*\)?"#).unwrap());
static PLUGIN_KOTLIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\bkotlin\s*\(\s*["']([A-Za-z0-9_.\-]+)["']\s*\)"#).unwrap());
static PLUGIN_BACKTICK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"`([a-z][a-z0-9\-]*)`").unwrap());
static APPLY_FALSE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:version\s+\S+\s+)?apply\s*\(?\s*false").unwrap());
static TARGET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?:^|[^.\w])(androidTarget|android|jvm|js|wasmJs|wasmWasi|iosX64|iosArm64|iosSimulatorArm64|macosX64|macosArm64|watchosArm32|watchosArm64|watchosX64|watchosSimulatorArm64|watchosDeviceArm64|tvosArm64|tvosX64|tvosSimulatorArm64|linuxX64|linuxArm64|mingwX64|androidNativeArm32|androidNativeArm64|androidNativeX86|androidNativeX64)\s*(\(\s*(?:"([^"]*)")?|\{)"#,
    )
    .unwrap()
});
static SOURCE_SET_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b([a-z][A-Za-z0-9]*(?:Main|Test))\b").unwrap());
static SOURCE_SET_QUOTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"["']([a-z][A-Za-z0-9]*(?:Main|Test))["']"#).unwrap());
static COORDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^["']([^:"'\s]+):([^:"'\s]+)(?::([^"'\s]+))?["']$"#).unwrap());

impl BuildScript {
    pub fn parse(text: &str, is_kotlin_dsl: bool) -> BuildScript {
        let code = strip_comments(text);
        let line_starts = std::iter::once(0)
            .chain(code.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let mut script = BuildScript {
            text: text.to_string(),
            blocks: scan_blocks(&code),
            code,
            is_kotlin_dsl,
            line_starts,
            ..Default::default()
        };
        script.plugins = script.find_plugins();
        script.dependencies = script.find_dependencies();
        script.targets = script.find_targets();
        script
    }

    /// Číslo řádku (od 1) pro bajtový offset.
    pub fn line_at(&self, offset: usize) -> u32 {
        match self.line_starts.binary_search(&offset) {
            Ok(i) => i as u32 + 1,
            Err(i) => i as u32,
        }
    }

    /// Řádky, na kterých regex najde shodu (v kódu bez komentářů).
    pub fn find_lines(&self, re: &Regex) -> Vec<u32> {
        let mut lines: Vec<u32> = re
            .find_iter(&self.code)
            .map(|m| self.line_at(m.start()))
            .collect();
        lines.dedup();
        lines
    }

    /// Bloky, které obsahují daný offset, od vnějšího po nejvnitřnější.
    pub fn enclosing_blocks(&self, offset: usize) -> Vec<&Block> {
        let mut v: Vec<&Block> = self
            .blocks
            .iter()
            .filter(|b| b.start < offset && offset < b.end)
            .collect();
        v.sort_by_key(|b| b.start);
        v
    }

    /// `true`, když je offset uvnitř bloku, jehož hlavička je přesně `name`
    /// (nebo končí na `.name`, např. `kotlin.sourceSets`).
    pub fn is_inside(&self, offset: usize, name: &str) -> bool {
        self.enclosing_blocks(offset)
            .iter()
            .any(|b| header_is(&b.header, name))
    }

    /// Source set pro daný offset podle nejvnitřnějšího bloku, který nějaký pojmenovává.
    pub fn source_set_at(&self, offset: usize) -> Option<String> {
        self.enclosing_blocks(offset)
            .iter()
            .rev()
            .find_map(|b| source_set_of_header(&b.header))
    }

    /// Je v build skriptu blok `kotlin { }` (multiplatform/JVM/Android Kotlin extension)?
    pub fn has_block(&self, name: &str) -> bool {
        self.blocks.iter().any(|b| header_is(&b.header, name))
    }

    fn find_plugins(&self) -> Vec<PluginRef> {
        let mut out = Vec::new();
        for block in self.blocks.iter().filter(|b| b.header == "plugins") {
            let body = &self.code[block.start + 1..block.end.min(self.code.len())];
            let base = block.start + 1;
            let applied_after = |end: usize| !APPLY_FALSE.is_match(rest_of_line(body, end));
            for c in PLUGIN_ALIAS.captures_iter(body) {
                let m = c.get(0).unwrap();
                out.push(PluginRef {
                    id: None,
                    catalog_accessor: Some(c[1].to_string()),
                    applied: applied_after(m.end()),
                    line: self.line_at(base + m.start()),
                });
            }
            for c in PLUGIN_ID.captures_iter(body) {
                let m = c.get(0).unwrap();
                out.push(PluginRef {
                    id: Some(c[1].to_string()),
                    catalog_accessor: None,
                    applied: applied_after(m.end()),
                    line: self.line_at(base + m.start()),
                });
            }
            for c in PLUGIN_KOTLIN.captures_iter(body) {
                let m = c.get(0).unwrap();
                out.push(PluginRef {
                    id: Some(format!("org.jetbrains.kotlin.{}", &c[1])),
                    catalog_accessor: None,
                    applied: applied_after(m.end()),
                    line: self.line_at(base + m.start()),
                });
            }
            for c in PLUGIN_BACKTICK.captures_iter(body) {
                let m = c.get(0).unwrap();
                out.push(PluginRef {
                    id: Some(c[1].to_string()),
                    catalog_accessor: None,
                    applied: applied_after(m.end()),
                    line: self.line_at(base + m.start()),
                });
            }
        }
        out.sort_by_key(|p| p.line);
        out
    }

    fn find_dependencies(&self) -> Vec<DeclaredDependency> {
        let mut out = Vec::new();
        for c in DEP_CALL.captures_iter(&self.code) {
            let m = c.get(0).unwrap();
            // Musí být uvnitř nějakého `dependencies { }` bloku.
            let blocks = self.enclosing_blocks(m.start());
            if !blocks.iter().any(|b| b.header.ends_with("dependencies")) {
                continue;
            }
            let Some(arg) = call_argument(&self.code, m.end()) else {
                continue;
            };
            out.push(DeclaredDependency {
                configuration: c[1].to_string(),
                notation: parse_notation(arg),
                source_set: self.source_set_at(m.start()),
                line: self.line_at(m.start()),
            });
        }
        out
    }

    fn find_targets(&self) -> Vec<TargetDecl> {
        let mut out: Vec<TargetDecl> = Vec::new();
        for c in TARGET.captures_iter(&self.code) {
            let kind_m = c.get(1).unwrap();
            let blocks = self.enclosing_blocks(kind_m.start());
            // Targety se deklarují přímo v `kotlin { }`, ne v `android { }` apod.
            let Some(kotlin_idx) = blocks.iter().position(|b| header_is(&b.header, "kotlin"))
            else {
                continue;
            };
            // `android { }` jako blok je AGP extension, ne target.
            let opener = c.get(2).unwrap().as_str();
            let kind = kind_m.as_str();
            if kind == "android" && opener == "{" {
                continue;
            }
            // Ignoruj volání uvnitř `sourceSets { }` (tam jsou jen source sety).
            if blocks[kotlin_idx..]
                .iter()
                .any(|b| header_is(&b.header, "sourceSets"))
            {
                continue;
            }
            let name = c
                .get(3)
                .map(|n| n.as_str())
                .filter(|n| !n.is_empty())
                .unwrap_or(kind)
                .to_string();
            if out.iter().any(|t| t.name == name) {
                continue;
            }
            out.push(TargetDecl {
                kind: kind.to_string(),
                name,
                line: self.line_at(kind_m.start()),
            });
        }
        out
    }
}

fn header_is(header: &str, name: &str) -> bool {
    header == name || header.ends_with(&format!(".{name}"))
}

/// Název source setu z hlavičky bloku (`commonMain.dependencies`, `val iosMain by getting`,
/// `getByName("jvmTest")`, `named("androidMain")`).
pub fn source_set_of_header(header: &str) -> Option<String> {
    if let Some(c) = SOURCE_SET_QUOTED.captures(header) {
        return Some(c[1].to_string());
    }
    SOURCE_SET_NAME
        .captures(header)
        .map(|c| c[1].to_string())
        .filter(|s| s != "main" && s != "test")
}

fn rest_of_line(s: &str, from: usize) -> &str {
    let tail = &s[from.min(s.len())..];
    match tail.find('\n') {
        Some(i) => &tail[..i],
        None => tail,
    }
}

/// Vrátí text argumentu volání (vše mezi `(` těsně před `open_end` a odpovídající `)`).
fn call_argument(code: &str, open_end: usize) -> Option<&str> {
    let bytes = code.as_bytes();
    let mut depth = 1usize;
    let mut i = open_end;
    let mut in_str: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match in_str {
            Some(q) => {
                if b == b'\\' {
                    i += 1;
                } else if b == q {
                    in_str = None;
                }
            }
            None => match b {
                b'"' | b'\'' => in_str = Some(b),
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(code[open_end..i].trim());
                    }
                }
                _ => {}
            },
        }
        i += 1;
    }
    None
}

static PROJECT_CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^project\s*\(\s*(?:path\s*=\s*)?["']([^"']+)["']"#).unwrap());
static KOTLIN_CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^kotlin\s*\(\s*["']([^"']+)["']"#).unwrap());
static WRAPPER_CALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:platform|enforcedPlatform|testFixtures)\s*\((.*)\)$").unwrap()
});

fn parse_notation(arg: &str) -> DependencyNotation {
    // Zbav se trailing lambdy / dalších argumentů: `libs.x) { exclude(...) }` sem nedojde,
    // ale `libs.x, { ... }` nebo `"a:b:c") {` ano.
    let first = arg.split(',').next().unwrap_or(arg).trim();
    if let Some(c) = WRAPPER_CALL.captures(first) {
        return parse_notation(c[1].trim());
    }
    if let Some(c) = COORDS.captures(first) {
        return DependencyNotation::Coordinates {
            group: c[1].to_string(),
            name: c[2].to_string(),
            version: c.get(3).map(|v| v.as_str().to_string()),
        };
    }
    if let Some(c) = PROJECT_CALL.captures(first) {
        return DependencyNotation::Project {
            path: c[1].to_string(),
        };
    }
    if let Some(c) = KOTLIN_CALL.captures(first) {
        return DependencyNotation::Coordinates {
            group: "org.jetbrains.kotlin".to_string(),
            name: format!("kotlin-{}", &c[1]),
            version: None,
        };
    }
    let accessor = first.trim_end_matches(".get()");
    if let Some(rest) = accessor.strip_prefix("libs.bundles.") {
        return DependencyNotation::Bundle {
            accessor: rest.to_string(),
        };
    }
    if let Some(rest) = accessor.strip_prefix("libs.") {
        return DependencyNotation::Catalog {
            accessor: rest.to_string(),
        };
    }
    if let Some(rest) = accessor.strip_prefix("projects.") {
        return DependencyNotation::Project {
            path: format!(":{}", rest.replace('.', ":")),
        };
    }
    if let Some(rest) = accessor.strip_prefix("compose.") {
        return DependencyNotation::Compose {
            accessor: rest.to_string(),
        };
    }
    DependencyNotation::Other {
        text: first.to_string(),
    }
}

/// Najde všechny bloky `hlavička { ... }`. Řetězce přeskakuje, komentáře už musí být pryč.
fn scan_blocks(code: &str) -> Vec<Block> {
    let bytes = code.as_bytes();
    let mut blocks = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => i = skip_string(bytes, i),
            b'{' => {
                blocks.push(Block {
                    header: block_header(code, i),
                    start: i,
                    end: code.len(),
                });
                stack.push(blocks.len() - 1);
                i += 1;
            }
            b'}' => {
                if let Some(idx) = stack.pop() {
                    blocks[idx].end = i;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    blocks
}

/// Text před `{` až k začátku příkazu (nový řádek, `;`, `{`, `}`).
fn block_header(code: &str, brace: usize) -> String {
    let before = &code[..brace];
    let mut start = before.rfind(['\n', ';', '{', '}']).map_or(0, |i| i + 1);
    // Hlavička může začínat na předchozím řádku, když řádek začíná `.` nebo `)`:
    // `kotlin.sourceSets\n    .commonMain {` je vzácné, stačí jeden krok zpět.
    if before[start..].trim().is_empty() && start > 0 {
        let prev = &before[..start - 1];
        start = prev.rfind(['\n', ';', '{', '}']).map_or(0, |i| i + 1);
    }
    before[start..].trim().to_string()
}

/// Vrátí index za koncem řetězce začínajícího na `start` (podporuje i `"""`).
fn skip_string(bytes: &[u8], start: usize) -> usize {
    let q = bytes[start];
    if q == b'"' && bytes.get(start + 1) == Some(&b'"') && bytes.get(start + 2) == Some(&b'"') {
        let mut i = start + 3;
        while i + 2 < bytes.len() {
            if &bytes[i..i + 3] == b"\"\"\"" {
                return i + 3;
            }
            i += 1;
        }
        return bytes.len();
    }
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'\n' => return i, // neukončený řetězec, nepokračuj přes řádek
            b if b == q => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// Nahradí `//` a `/* */` komentáře mezerami. Délka, offsety i konce řádků zůstanou stejné.
pub fn strip_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => i = skip_string(bytes, i),
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    out[i] = b' ';
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                while i < bytes.len() {
                    let end = bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/');
                    if bytes[i] != b'\n' {
                        out[i] = b' ';
                    }
                    if end {
                        out[i + 1] = b' ';
                        i += 2;
                        break;
                    }
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    // Nahrazovaly se jen ASCII bajty komentářů celými, ale multibajtové znaky
    // uvnitř komentáře se mohly rozbít jen částečně, proto se nahrazuje vždy celý komentář.
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KTS: &str = r#"
plugins {
    alias(libs.plugins.kotlinMultiplatform)
    alias(libs.plugins.androidLibrary)
    id("com.google.devtools.ksp") version "2.0.21-1.0.27"
    kotlin("plugin.serialization")
}

kotlin {
    androidTarget {
        compilerOptions { jvmTarget.set(JvmTarget.JVM_17) }
    }
    // iosX64()
    listOf(iosArm64(), iosSimulatorArm64()).forEach { it.binaries.framework { baseName = "shared" } }
    jvm("desktop")

    sourceSets {
        commonMain.dependencies {
            implementation(libs.ktor.client.core)
            implementation("com.squareup.retrofit2:retrofit:2.11.0") // url: https://x
            api(project(":core"))
            implementation(compose.runtime)
        }
        val iosMain by getting {
            dependencies {
                implementation(libs.ktor.client.darwin)
            }
        }
        commonTest.dependencies {
            implementation(kotlin("test"))
        }
    }
}

android {
    namespace = "com.example.shared"
}

dependencies {
    debugImplementation(libs.compose.ui.tooling)
}
"#;

    #[test]
    fn parses_plugins_targets_and_dependencies() {
        let s = BuildScript::parse(KTS, true);
        let ids: Vec<_> = s
            .plugins
            .iter()
            .map(|p| p.id.clone().or(p.catalog_accessor.clone()).unwrap())
            .collect();
        assert_eq!(
            ids,
            vec![
                "kotlinMultiplatform",
                "androidLibrary",
                "com.google.devtools.ksp",
                "org.jetbrains.kotlin.plugin.serialization"
            ]
        );

        let targets: Vec<_> = s.targets.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            targets,
            vec!["androidTarget", "iosArm64", "iosSimulatorArm64", "desktop"]
        );

        let deps: Vec<_> = s
            .dependencies
            .iter()
            .map(|d| (d.source_set.clone(), d.notation.clone()))
            .collect();
        assert_eq!(deps.len(), 7);
        assert_eq!(
            deps[0],
            (
                Some("commonMain".into()),
                DependencyNotation::Catalog {
                    accessor: "ktor.client.core".into()
                }
            )
        );
        assert_eq!(
            deps[1].1,
            DependencyNotation::Coordinates {
                group: "com.squareup.retrofit2".into(),
                name: "retrofit".into(),
                version: Some("2.11.0".into())
            }
        );
        assert_eq!(
            deps[2].1,
            DependencyNotation::Project {
                path: ":core".into()
            }
        );
        assert_eq!(
            deps[3].1,
            DependencyNotation::Compose {
                accessor: "runtime".into()
            }
        );
        assert_eq!(deps[4].0.as_deref(), Some("iosMain"));
        assert_eq!(deps[5].0.as_deref(), Some("commonTest"));
        assert_eq!(deps[6].0, None);
        assert_eq!(
            deps[6].1,
            DependencyNotation::Catalog {
                accessor: "compose.ui.tooling".into()
            }
        );
    }

    #[test]
    fn strips_comments_but_keeps_urls_in_strings() {
        let s = strip_comments("val a = \"https://x\" // c\n/* b\n */ val b = 1");
        assert_eq!(s, "val a = \"https://x\"     \n    \n    val b = 1");
    }

    #[test]
    fn root_plugins_apply_false() {
        let s = BuildScript::parse(
            "plugins {\n  alias(libs.plugins.kotlinMultiplatform) apply false\n  id(\"com.android.application\") version \"8.7.0\" apply false\n}\n",
            true,
        );
        assert!(s.plugins.iter().all(|p| !p.applied));
    }
}
