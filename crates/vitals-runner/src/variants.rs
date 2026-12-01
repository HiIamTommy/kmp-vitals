//! Android build varianty (build typy × product flavors) ze statického čtení build skriptu.
//!
//! Gradle varianty zná přesně až po konfiguraci projektu. Tady stačí najít bloky
//! `buildTypes { }` a `productFlavors { }` v build skriptu aplikačního modulu, aby
//! `vitals run android` vybral debug variantu a ukázal, jaké další existují. Build typy
//! a flavors z convention pluginů (`build-logic`) tu vidět nejsou.

use std::sync::LazyLock;

use regex::Regex;
use vitals_core::gradle::buildscript::{Block, BuildScript};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildType {
    pub name: String,
    pub app_id_suffix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flavor {
    pub name: String,
    pub dimension: Option<String>,
    /// `isDefault = true`: Android Studio i Vitals ho vyberou jako výchozí.
    pub is_default: bool,
    pub app_id: Option<String>,
    pub app_id_suffix: Option<String>,
}

/// Jedna varianta, např. `freeStagingDebug`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub name: String,
    /// Flavors v pořadí dimenzí.
    pub flavors: Vec<String>,
    pub build_type: String,
    /// Výsledné applicationId (se suffixy), pokud jde zjistit.
    pub app_id: Option<String>,
}

impl Variant {
    /// Gradle task, který variantu nainstaluje (`installFreeDebug`).
    pub fn install_task(&self) -> String {
        format!("install{}", capitalize(&self.name))
    }

    pub fn is_debug(&self) -> bool {
        self.build_type == "debug"
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AndroidVariants {
    /// Build typy, `debug` a `release` jsou vždy (AGP je vytváří sám).
    pub build_types: Vec<BuildType>,
    pub dimensions: Vec<String>,
    pub flavors: Vec<Flavor>,
    /// `applicationId` z `defaultConfig`.
    pub base_app_id: Option<String>,
}

static NAMED_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"^(?:(?:create|register|maybeCreate|getByName|named)\s*\(\s*["']([A-Za-z]\w*)["']\s*\)(?:\.apply)?|val\s+([A-Za-z]\w*)\s+by\s+(?:creating|getting|registering)|([A-Za-z]\w*))$"#,
    )
    .unwrap()
});
static APP_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\bapplicationId\s*(?:=|\()?\s*["']([^"']+)["']"#).unwrap());
static APP_ID_SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\bapplicationIdSuffix\s*(?:=|\()?\s*["']([^"']*)["']"#).unwrap()
});
static DIMENSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\bdimension\s*(?:=|\()?\s*["']([^"']+)["']"#).unwrap());
static IS_DEFAULT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(?:isDefault\s*(?:=\s*|\s)true|setDefault\s*\(\s*true|isDefault\.set\s*\(\s*true)",
    )
    .unwrap()
});
static FLAVOR_DIMENSIONS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bflavorDimensions\b([^\n]*)").unwrap());
static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"["']([^"']+)["']"#).unwrap());

/// Volání, která v `buildTypes { }` nejsou názvy build typů.
const NOT_NAMES: &[&str] = &[
    "all",
    "configureEach",
    "forEach",
    "each",
    "matching",
    "whenObjectAdded",
    "withType",
    "apply",
    "also",
    "run",
    "with",
    "if",
    "else",
    "when",
];

fn header_is(header: &str, name: &str) -> bool {
    header == name || header.ends_with(&format!(".{name}"))
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Bloky přímo uvnitř `parent` (ne vnořené hlouběji).
fn children<'a>(blocks: &'a [Block], parent: &Block) -> Vec<&'a Block> {
    let inside: Vec<&Block> = blocks
        .iter()
        .filter(|b| b.start > parent.start && b.end <= parent.end)
        .collect();
    inside
        .iter()
        .filter(|b| {
            !inside
                .iter()
                .any(|o| o.start < b.start && b.end <= o.end && o.start != b.start)
        })
        .copied()
        .collect()
}

fn block_name(header: &str) -> Option<String> {
    let c = NAMED_HEADER.captures(header.trim())?;
    let name = c.get(1).or(c.get(2)).or(c.get(3))?.as_str();
    (!NOT_NAMES.contains(&name)).then(|| name.to_string())
}

fn body<'a>(code: &'a str, b: &Block) -> &'a str {
    &code[(b.start + 1).min(code.len())..b.end.min(code.len())]
}

fn capture(re: &Regex, text: &str) -> Option<String> {
    re.captures(text).map(|c| c[1].to_string())
}

impl AndroidVariants {
    pub fn parse(script: &BuildScript) -> AndroidVariants {
        let code = &script.code;
        let blocks = &script.blocks;
        let mut out = AndroidVariants {
            build_types: vec![
                BuildType {
                    name: "debug".into(),
                    app_id_suffix: None,
                },
                BuildType {
                    name: "release".into(),
                    app_id_suffix: None,
                },
            ],
            ..Default::default()
        };

        for parent in blocks.iter().filter(|b| header_is(&b.header, "buildTypes")) {
            for child in children(blocks, parent) {
                let Some(name) = block_name(&child.header) else {
                    continue;
                };
                let suffix = capture(&APP_ID_SUFFIX, body(code, child));
                match out.build_types.iter_mut().find(|t| t.name == name) {
                    Some(t) => t.app_id_suffix = suffix.or(t.app_id_suffix.take()),
                    None => out.build_types.push(BuildType {
                        name,
                        app_id_suffix: suffix,
                    }),
                }
            }
        }

        for parent in blocks
            .iter()
            .filter(|b| header_is(&b.header, "productFlavors"))
        {
            for child in children(blocks, parent) {
                let Some(name) = block_name(&child.header) else {
                    continue;
                };
                if out.flavors.iter().any(|f| f.name == name) {
                    continue;
                }
                let text = body(code, child);
                out.flavors.push(Flavor {
                    name,
                    dimension: capture(&DIMENSION, text),
                    is_default: IS_DEFAULT.is_match(text),
                    app_id: capture(&APP_ID, text),
                    app_id_suffix: capture(&APP_ID_SUFFIX, text),
                });
            }
        }

        for c in FLAVOR_DIMENSIONS.captures_iter(code) {
            for q in QUOTED.captures_iter(&c[1]) {
                let d = q[1].to_string();
                if !out.dimensions.contains(&d) {
                    out.dimensions.push(d);
                }
            }
        }
        // Dimenze nastavené jinde (convention plugin): pořadí podle prvního výskytu.
        for f in &out.flavors {
            if let Some(d) = &f.dimension {
                if !out.dimensions.contains(d) {
                    out.dimensions.push(d.clone());
                }
            }
        }

        out.base_app_id = blocks
            .iter()
            .filter(|b| header_is(&b.header, "defaultConfig"))
            .find_map(|b| capture(&APP_ID, body(code, b)));
        out
    }

    /// Flavors rozdělené podle dimenzí (v pořadí dimenzí). Bez dimenzí jedna skupina.
    fn flavor_groups(&self) -> Vec<Vec<&Flavor>> {
        if self.flavors.is_empty() {
            return Vec::new();
        }
        if self.dimensions.len() <= 1 {
            return vec![self.flavors.iter().collect()];
        }
        self.dimensions
            .iter()
            .map(|d| {
                self.flavors
                    .iter()
                    .filter(|f| f.dimension.as_deref() == Some(d))
                    .collect::<Vec<_>>()
            })
            .filter(|g| !g.is_empty())
            .collect()
    }

    fn make(&self, flavors: &[&Flavor], build_type: &BuildType) -> Variant {
        let mut name = String::new();
        for (i, f) in flavors.iter().enumerate() {
            if i == 0 {
                name.push_str(&lower_first(&f.name));
            } else {
                name.push_str(&capitalize(&f.name));
            }
        }
        if name.is_empty() {
            name = build_type.name.clone();
        } else {
            name.push_str(&capitalize(&build_type.name));
        }
        // applicationId: flavor s vyšší prioritou (první dimenze) přebíjí defaultConfig,
        // suffixy flavors a build typu se skládají za sebe.
        let app_id = flavors
            .iter()
            .find_map(|f| f.app_id.clone())
            .or_else(|| self.base_app_id.clone())
            .map(|mut id| {
                for f in flavors {
                    if let Some(s) = &f.app_id_suffix {
                        id.push_str(s);
                    }
                }
                if let Some(s) = &build_type.app_id_suffix {
                    id.push_str(s);
                }
                id
            });
        Variant {
            name,
            flavors: flavors.iter().map(|f| f.name.clone()).collect(),
            build_type: build_type.name.clone(),
            app_id,
        }
    }

    /// Všechny varianty: nejdřív podle flavors, v každé kombinaci build typy (debug první).
    pub fn variants(&self) -> Vec<Variant> {
        let mut combos: Vec<Vec<&Flavor>> = vec![Vec::new()];
        for group in self.flavor_groups() {
            combos = combos
                .into_iter()
                .flat_map(|c| {
                    group.iter().map(move |f| {
                        let mut n = c.clone();
                        n.push(*f);
                        n
                    })
                })
                .collect();
        }
        let mut out = Vec::new();
        for combo in &combos {
            for bt in &self.build_types {
                out.push(self.make(combo, bt));
            }
        }
        out
    }

    /// Výchozí flavor v každé dimenzi: `isDefault`, jinak abecedně první (jako Android Studio).
    fn default_flavors(&self) -> Vec<&Flavor> {
        self.flavor_groups()
            .into_iter()
            .filter_map(|g| {
                g.iter()
                    .find(|f| f.is_default)
                    .or_else(|| g.iter().min_by_key(|f| f.name.to_lowercase()))
                    .copied()
            })
            .collect()
    }

    /// Výchozí varianta pro daný build typ (`debug`, s `--release` `release`).
    pub fn default_variant(&self, build_type: &str) -> Variant {
        let bt = self
            .build_types
            .iter()
            .find(|t| t.name == build_type)
            .cloned()
            .unwrap_or(BuildType {
                name: build_type.to_string(),
                app_id_suffix: None,
            });
        self.make(&self.default_flavors(), &bt)
    }

    /// Najde variantu podle názvu (bez ohledu na velikost písmen). Samotný název build typu
    /// (`staging`) vybere výchozí flavors s tím build typem, samotný flavor (`pro`) nebo
    /// kombinace flavors (`proDev`) variantu s build typem `debug`.
    pub fn find(&self, name: &str) -> Option<Variant> {
        self.find_for(name, "debug")
    }

    /// Jako [`find`](Self::find), jen flavor bez build typu doplní `build_type`
    /// (`--variant pro --release` → `proRelease`).
    pub fn find_for(&self, name: &str, build_type: &str) -> Option<Variant> {
        let lower = name.to_lowercase();
        let all = self.variants();
        if let Some(v) = all.iter().find(|v| v.name.to_lowercase() == lower) {
            return Some(v.clone());
        }
        if let Some(t) = self
            .build_types
            .iter()
            .find(|t| t.name.to_lowercase() == lower)
        {
            return Some(self.default_variant(&t.name));
        }
        // Celá kombinace flavors bez build typu.
        let with_type = format!("{lower}{}", build_type.to_lowercase());
        if let Some(v) = all.iter().find(|v| v.name.to_lowercase() == with_type) {
            return Some(v.clone());
        }
        // Jeden flavor: v ostatních dimenzích výchozí flavors.
        let groups = self.flavor_groups();
        let defaults = self.default_flavors();
        let (gi, flavor) = groups.iter().enumerate().find_map(|(i, g)| {
            g.iter()
                .find(|f| f.name.to_lowercase() == lower)
                .map(|f| (i, *f))
        })?;
        let mut combo: Vec<&Flavor> = defaults;
        if gi < combo.len() {
            combo[gi] = flavor;
        }
        let bt = self
            .build_types
            .iter()
            .find(|t| t.name == build_type)
            .cloned()
            .unwrap_or(BuildType {
                name: build_type.to_string(),
                app_id_suffix: None,
            });
        Some(self.make(&combo, &bt))
    }

    /// Unit testy výchozí debug varianty (`testDebugUnitTest`, s flavory `testFreeDebugUnitTest`).
    /// Samotné `testDebugUnitTest` je s flavory nejednoznačné a Gradle ho odmítne.
    pub fn unit_test_task(&self) -> String {
        format!(
            "test{}UnitTest",
            capitalize(&self.default_variant("debug").name)
        )
    }

    pub fn has_flavors(&self) -> bool {
        !self.flavors.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> AndroidVariants {
        AndroidVariants::parse(&BuildScript::parse(text, true))
    }

    #[test]
    fn no_flavors() {
        let v = parse(
            r#"
android {
    defaultConfig { applicationId = "com.example.app" }
    buildTypes {
        debug { applicationIdSuffix = ".debug" }
        release { isMinifyEnabled = true }
    }
}
"#,
        );
        let names: Vec<String> = v.variants().into_iter().map(|v| v.name).collect();
        assert_eq!(names, ["debug", "release"]);
        let d = v.default_variant("debug");
        assert_eq!(d.install_task(), "installDebug");
        assert_eq!(v.unit_test_task(), "testDebugUnitTest");
        assert_eq!(d.app_id.as_deref(), Some("com.example.app.debug"));
        assert_eq!(
            v.default_variant("release").app_id.as_deref(),
            Some("com.example.app")
        );
    }

    #[test]
    fn flavors_with_dimensions_kts() {
        let v = parse(
            r#"
android {
    defaultConfig {
        applicationId = "com.example.app"
    }
    buildTypes {
        getByName("release") { isMinifyEnabled = true }
        create("staging") {
            initWith(getByName("debug"))
            applicationIdSuffix = ".staging"
        }
        all { }
    }
    flavorDimensions += listOf("tier", "env")
    productFlavors {
        create("paid") { dimension = "tier" }
        create("free") {
            dimension = "tier"
            applicationIdSuffix = ".free"
        }
        create("prod") { dimension = "env"; isDefault = true }
        create("dev") { dimension = "env" }
    }
}
"#,
        );
        assert_eq!(v.dimensions, ["tier", "env"]);
        let names: Vec<String> = v.variants().into_iter().map(|v| v.name).collect();
        assert_eq!(names.len(), 2 * 2 * 3);
        assert_eq!(names[0], "paidProdDebug");
        assert!(names.contains(&"freeDevStaging".to_string()));
        // free (abecedně první) a prod (isDefault)
        let d = v.default_variant("debug");
        assert_eq!(d.name, "freeProdDebug");
        assert_eq!(d.install_task(), "installFreeProdDebug");
        assert_eq!(d.app_id.as_deref(), Some("com.example.app.free"));
        assert_eq!(
            v.find("FREEDEVSTAGING").unwrap().app_id.as_deref(),
            Some("com.example.app.free.staging")
        );
        assert_eq!(v.find("staging").unwrap().name, "freeProdStaging");
        assert!(v.find("nope").is_none());
        // Flavor bez build typu: ostatní dimenze výchozí, build typ debug nebo zadaný.
        assert_eq!(v.find("paid").unwrap().name, "paidProdDebug");
        assert_eq!(v.find("dev").unwrap().name, "freeDevDebug");
        assert_eq!(v.find("paidDev").unwrap().name, "paidDevDebug");
        assert_eq!(
            v.find_for("paid", "release").unwrap().name,
            "paidProdRelease"
        );
        assert_eq!(
            v.find_for("dev", "staging").unwrap().app_id.as_deref(),
            Some("com.example.app.free.staging")
        );
        assert_eq!(v.unit_test_task(), "testFreeProdDebugUnitTest");
    }

    #[test]
    fn flavors_groovy() {
        let v = parse(
            r#"
android {
    defaultConfig {
        applicationId "com.example.g"
    }
    flavorDimensions "store"
    productFlavors {
        google {
            dimension "store"
        }
        amazon {
            dimension "store"
            applicationId "com.example.amazon"
        }
    }
}
"#,
        );
        let d = v.default_variant("debug");
        assert_eq!(d.name, "amazonDebug");
        assert_eq!(d.app_id.as_deref(), Some("com.example.amazon"));
        assert_eq!(
            v.find("googleRelease").unwrap().app_id.as_deref(),
            Some("com.example.g")
        );
    }
}
