//! Databáze známých chyb buildu. Každý vzor je pravidlo s ID (`RUN-001`) a radou,
//! stejně jako pravidla kontroly zdraví, takže se přidává stejně.

use std::sync::LazyLock;

use regex::Regex;
use vitals_core::{Area, Finding, Severity};

pub struct KnownFailure {
    pub id: &'static str,
    pub title: &'static str,
    /// Regex nad jedním řádkem logu. Pojmenované skupiny jde použít v `fix` jako `{název}`.
    pub pattern: &'static str,
    pub why: &'static str,
    pub fix: &'static str,
    pub docs: Option<&'static str>,
}

pub const KNOWN_FAILURES: &[KnownFailure] = &[
    KnownFailure {
        id: "RUN-001",
        title: "Gradle nebo Kotlin daemonu došla paměť",
        pattern: r"java\.lang\.OutOfMemoryError|Java heap space|GC overhead limit exceeded|OutOfMemoryError: Metaspace|Not enough memory to run compilation",
        why: "Halda Gradle daemonu nebo Kotlin daemonu je na tento build malá. Kotlin/Native linkování potřebuje hodně paměti.",
        fix: "V gradle.properties zvyš paměť, např. `org.gradle.jvmargs=-Xmx4g -Dfile.encoding=UTF-8` a `kotlin.daemon.jvmOptions=-Xmx4g`. Pak spusť `vitals gradle --stop` a build zopakuj.",
        docs: Some("https://kotlinlang.org/docs/gradle-compilation-and-caches.html#setting-kotlin-daemon-s-jvm-arguments"),
    },
    KnownFailure {
        id: "RUN-002",
        title: "Compose compiler nesedí s verzí Kotlinu",
        pattern: r"This version \((?P<cc>[^)]+)\) of the Compose Compiler requires Kotlin version (?P<kotlin>[\w.\-]+)",
        why: "Před Kotlinem 2.0 měl každý Compose compiler pevně danou verzi Kotlinu.",
        fix: "Compose compiler {cc} potřebuje Kotlin {kotlin}. Nejlepší je přejít na Kotlin 2.x a plugin org.jetbrains.kotlin.plugin.compose se stejnou verzí jako Kotlin.",
        docs: Some("https://developer.android.com/jetpack/androidx/releases/compose-kotlin"),
    },
    KnownFailure {
        id: "RUN-003",
        title: "Knihovna je zkompilovaná novějším Kotlinem",
        pattern: r"(?:compiled with an incompatible version of Kotlin|was compiled with an incompatible version).*?binary version of its metadata is (?P<lib>[\d.]+), expected version is (?P<project>[\d.]+)",
        why: "Některá závislost vyžaduje novější Kotlin, než projekt používá.",
        fix: "Knihovna má metadata Kotlinu {lib}, projekt umí {project}. Aktualizuj Kotlin, nebo použij starší verzi knihovny (`vitals gradle :modul:dependencies` ukáže, odkud se bere).",
        docs: None,
    },
    KnownFailure {
        id: "RUN-004",
        title: "Chybí actual pro expect deklaraci",
        pattern: r"Expected (?:class|function|property|object|interface|enum class|typealias|declaration) '(?P<name>[^']+)' has no actual declaration in module (?P<module>\S+?)(?: for (?P<target>\w+))?\.?$",
        why: "Každá expect deklarace ve commonMain musí mít actual implementaci pro všechny targety.",
        fix: "Doplň `actual` pro `{name}` v platformním source setu (např. iosMain nebo jvmMain), který chybí ({target}).",
        docs: Some("https://kotlinlang.org/docs/multiplatform-expect-actual.html"),
    },
    KnownFailure {
        id: "RUN-005",
        title: "Závislost nepodporuje target",
        pattern: r"No matching variant of (?P<dep>\S+) was found|Could not resolve (?P<dep2>[\w.\-]+:[\w.\-]+(?::[\w.\-]+)?)\.?$|doesn't support (?:iosArm64|iosX64|iosSimulatorArm64|js|wasmJs)",
        why: "Knihovna nemá variantu pro jeden z targetů (typicky iOS), nebo se ji nepodařilo stáhnout.",
        fix: "Zkontroluj, že knihovna podporuje všechny targety (`vitals check --area deps`, klibs.io). Pokud je JVM-only, přesuň ji do androidMain/jvmMain.",
        docs: Some("https://klibs.io"),
    },
    KnownFailure {
        id: "RUN-006",
        title: "Chybí Xcode nebo command line tools",
        pattern: r"xcrun: error|xcode-select: error|unable to find utility \S+, not a developer tool|Xcode (?:is )?not (?:found|installed)|requires Xcode, but active developer directory",
        why: "Kotlin/Native pro iOS potřebuje nainstalovaný Xcode a vybraný developer directory.",
        fix: "Nainstaluj Xcode z App Store, pak spusť `sudo xcode-select --switch /Applications/Xcode.app` a `xcodebuild -runFirstLaunch`. Stav stroje ukáže `kdoctor`.",
        docs: Some("https://github.com/Kotlin/kdoctor"),
    },
    KnownFailure {
        id: "RUN-007",
        title: "Nenalezené Android SDK",
        pattern: r"SDK location not found|ANDROID_HOME (?:is not set|environment variable)|Failed to find target with hash string",
        why: "Gradle neví, kde je Android SDK.",
        fix: "Nastav proměnnou ANDROID_HOME, nebo vytvoř local.properties se `sdk.dir=<cesta k SDK>` (Windows: `sdk.dir=C\\:\\\\Users\\\\<jméno>\\\\AppData\\\\Local\\\\Android\\\\Sdk`).",
        docs: Some("https://developer.android.com/tools/variables"),
    },
    KnownFailure {
        id: "RUN-008",
        title: "Špatná verze JDK",
        pattern: r"Android Gradle plugin requires Java (?P<java>\d+) to run|Unsupported class file major version (?P<major>\d+)|Unsupported Java\. Your build is currently configured to use Java (?P<cur>\d+)|invalid source release: (?P<rel>\d+)",
        why: "Gradle běží s JDK, které neodpovídá verzi AGP nebo Gradle.",
        fix: "Nastav JDK 17 nebo 21: proměnnou JAVA_HOME, nebo `org.gradle.java.home=<cesta>` v gradle.properties. V Android Studiu: Settings → Build Tools → Gradle → Gradle JDK.",
        docs: Some("https://developer.android.com/build/jdks"),
    },
    KnownFailure {
        id: "RUN-009",
        title: "Kotlin daemon selhal",
        pattern: r"Could not connect to Kotlin compile daemon|Daemon compilation failed|Failed to compile with Kotlin daemon",
        why: "Kotlin compile daemon spadl nebo se nespustil (často kvůli paměti nebo poškozené cache).",
        fix: "Spusť `vitals gradle --stop`, smaž složku `.kotlin` v kořeni projektu a build zopakuj. Pokud se to opakuje, zvyš `kotlin.daemon.jvmOptions`.",
        docs: None,
    },
    KnownFailure {
        id: "RUN-010",
        title: "Framework není v Xcode správně připojený",
        pattern: r"No such module '(?P<module>\w+)'|framework not found (?P<fw>\w+)|embedAndSignAppleFrameworkForXcode.*(?:failed|error)",
        why: "Xcode nenašel KMP framework. Chybí build fáze s embedAndSignAppleFrameworkForXcode nebo cesta ve FRAMEWORK_SEARCH_PATHS.",
        fix: "V Xcode přidej do Build Phases (před Compile Sources) skript `cd \"$SRCROOT/..\" && ./gradlew :shared:embedAndSignAppleFrameworkForXcode` a do Framework Search Paths `$(SRCROOT)/../shared/build/xcode-frameworks/$(CONFIGURATION)/$(SDK_NAME)`.",
        docs: Some("https://kotlinlang.org/docs/multiplatform-direct-integration.html"),
    },
    KnownFailure {
        id: "RUN-011",
        title: "Žádné připojené Android zařízení",
        pattern: r"No connected devices!|INSTALL_FAILED_\w+|error: no devices/emulators found|DeviceException: No online devices found",
        why: "Pro instalaci aplikace musí běžet emulátor nebo být připojený telefon s povoleným USB laděním.",
        fix: "Spusť emulátor (Android Studio → Device Manager, nebo `emulator -avd <název>`) nebo připoj telefon. `adb devices` ukáže, co je připojené.",
        docs: Some("https://developer.android.com/studio/run/emulator"),
    },
    KnownFailure {
        id: "RUN-012",
        title: "Simulátor pro tento cíl není k dispozici",
        pattern: r"Unable to find a destination matching the provided destination specifier|iOS \d+(?:\.\d+)* is not installed|Unable to boot the Simulator",
        why: "xcodebuild nenašel simulátor nebo runtime iOS, pro který má stavět.",
        fix: "V Xcode → Settings → Components doinstaluj runtime iOS. `xcrun simctl list devices available` ukáže dostupné simulátory, vybrat jde přes `--simulator`.",
        docs: Some("https://developer.apple.com/documentation/xcode/installing-additional-simulator-runtimes"),
    },
    KnownFailure {
        id: "RUN-013",
        title: "Chybí podepisování",
        pattern: r#"Signing for "(?P<target>[^"]+)" requires a development team|No signing certificate|No profiles for '[^']+' were found"#,
        why: "Target potřebuje podepsat, ale v projektu není vybraný tým nebo certifikát.",
        fix: "V Xcode → target → Signing & Capabilities vyber tým. Pro simulátor stačí `vitals build` (staví s CODE_SIGNING_ALLOWED=NO).",
        docs: Some("https://developer.apple.com/documentation/xcode/sharing-your-teams-signing-certificates"),
    },
    KnownFailure {
        id: "RUN-014",
        title: "Sandbox zablokoval skript v build fázi",
        pattern: r"Sandbox: \S+\(\d+\) deny\(1\) file-(?:read|write)",
        why: "Se zapnutým User Script Sandboxing smí skript v build fázi sahat jen na deklarované vstupy a výstupy. Typicky to shodí fázi s ./gradlew nebo SwiftLintem.",
        fix: "V Build Settings nastav User Script Sandboxing na No (ENABLE_USER_SCRIPT_SANDBOXING = NO), nebo skriptu doplň Input/Output Files.",
        docs: Some("https://developer.apple.com/documentation/xcode/build-settings-reference#User-Script-Sandboxing"),
    },
    KnownFailure {
        id: "RUN-015",
        title: "CocoaPods nejsou nainstalované",
        pattern: r"The sandbox is not in sync with the Podfile\.lock|Unable to open base configuration reference file .*Pods-|pod: command not found",
        why: "Složka Pods neodpovídá Podfile.lock, nebo CocoaPods vůbec neproběhly.",
        fix: "Spusť `pod install` ve složce s Podfile (CocoaPods se instalují `brew install cocoapods`) a projekt pak otevírej přes .xcworkspace.",
        docs: Some("https://guides.cocoapods.org/using/using-cocoapods.html"),
    },
    KnownFailure {
        id: "RUN-016",
        title: "SPM balíčky nejdou vyřešit",
        pattern: r"Could not resolve package dependencies|Failed to resolve dependencies|package .* is required using a revision-based requirement",
        why: "Swift Package Manager nestáhl nebo nesladil závislosti (síť, smazaná verze, konflikt verzí).",
        fix: "Spusť `xcodebuild -resolvePackageDependencies`, případně smaž cache `vitals clean spm-cache` a Package.resolved nech vytvořit znovu.",
        docs: Some("https://developer.apple.com/documentation/xcode/adding-package-dependencies-to-your-app"),
    },
    KnownFailure {
        id: "RUN-017",
        title: "Schéma neexistuje",
        pattern: r#"does not contain a scheme named "(?P<scheme>[^"]+)"|scheme "(?P<scheme2>[^"]+)" is not currently configured"#,
        why: "Vitals bere jako výchozí schéma název Xcode projektu. Projekt ale má jiné, nebo není sdílené.",
        fix: "Zadej schéma přes `--scheme <název>` nebo `[run] ios-scheme` ve vitals.toml. `xcodebuild -list` vypíše dostupná. Ať ho vidí i CI, zaškrtni u něj v Xcode Manage Schemes → Shared.",
        docs: None,
    },
];

struct Compiled {
    known: &'static KnownFailure,
    re: Regex,
}

static COMPILED: LazyLock<Vec<Compiled>> = LazyLock::new(|| {
    KNOWN_FAILURES
        .iter()
        .map(|k| Compiled {
            known: k,
            re: Regex::new(k.pattern).expect("platný regex vzoru známé chyby"),
        })
        .collect()
});

/// Projde řádky logu a vrátí nálezy pro známé chyby (každé pravidlo nejvýš jednou).
pub fn match_known_failures<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<Finding> {
    let mut out: Vec<Finding> = Vec::new();
    for line in lines {
        for c in COMPILED.iter() {
            if out.iter().any(|f| f.rule == c.known.id) {
                continue;
            }
            if let Some(caps) = c.re.captures(line) {
                let mut fix = c.known.fix.to_string();
                for name in c.re.capture_names().flatten() {
                    let value = caps.name(name).map_or("?", |m| m.as_str());
                    fix = fix.replace(&format!("{{{name}}}"), value);
                }
                out.push(Finding {
                    rule: c.known.id.to_string(),
                    area: Area::Run,
                    severity: Severity::Error,
                    message: format!("{}: {}", c.known.title, line.trim()),
                    why: Some(c.known.why.to_string()),
                    fix: Some(fix),
                    docs: c.known.docs.map(str::to_string),
                    location: None,
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<_> = KNOWN_FAILURES.iter().map(|k| k.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), KNOWN_FAILURES.len());
        assert_eq!(COMPILED.len(), KNOWN_FAILURES.len());
    }

    fn first(line: &str) -> Option<Finding> {
        match_known_failures([line]).into_iter().next()
    }

    #[test]
    fn matches_examples() {
        let cases = [
            ("RUN-001", "Exception in thread \"main\" java.lang.OutOfMemoryError: Java heap space"),
            ("RUN-002", "This version (1.5.3) of the Compose Compiler requires Kotlin version 1.9.10 but you appear to be using Kotlin version 1.9.22 which is not known to be compatible."),
            ("RUN-003", "Module was compiled with an incompatible version of Kotlin. The binary version of its metadata is 2.1.0, expected version is 1.9.0."),
            ("RUN-004", "e: file:///p/A.kt:3:1 Expected class 'Platform' has no actual declaration in module <shared> for Native"),
            ("RUN-005", "     > No matching variant of com.squareup.retrofit2:retrofit:2.11.0 was found."),
            ("RUN-006", "xcrun: error: unable to find utility \"xcodebuild\", not a developer tool or in PATH"),
            ("RUN-007", "SDK location not found. Define a valid SDK location with an ANDROID_HOME environment variable"),
            ("RUN-008", "Android Gradle plugin requires Java 17 to run. You are currently using Java 11."),
            ("RUN-009", "Could not connect to Kotlin compile daemon"),
            ("RUN-010", "ContentView.swift:2:8: error: No such module 'Shared'"),
            ("RUN-011", "com.android.builder.testing.api.DeviceException: No connected devices!"),
            ("RUN-012", "xcodebuild: error: Unable to find a destination matching the provided destination specifier:"),
            ("RUN-013", "error: Signing for \"Notes\" requires a development team. Select a development team in the Signing & Capabilities editor."),
            ("RUN-014", "Sandbox: rsync.samba(1234) deny(1) file-write-create /Users/me/App/build"),
            ("RUN-015", "error: The sandbox is not in sync with the Podfile.lock. Run 'pod install' or update your CocoaPods installation."),
            ("RUN-016", "xcodebuild: error: Could not resolve package dependencies:"),
            ("RUN-017", "xcodebuild: error: The project named \"Notes\" does not contain a scheme named \"Foo\"."),
        ];
        for (id, line) in cases {
            let f = first(line).unwrap_or_else(|| panic!("{id} nenašel: {line}"));
            assert_eq!(f.rule, id, "{line}");
        }
    }

    #[test]
    fn fills_placeholders() {
        let f = first(
            "This version (1.5.3) of the Compose Compiler requires Kotlin version 1.9.10 but",
        )
        .unwrap();
        assert!(f
            .fix
            .unwrap()
            .starts_with("Compose compiler 1.5.3 potřebuje Kotlin 1.9.10."));
    }

    #[test]
    fn ignores_ordinary_lines() {
        assert!(match_known_failures([
            "> Task :shared:compileKotlinMetadata",
            "BUILD SUCCESSFUL in 3s"
        ])
        .is_empty());
    }
}
