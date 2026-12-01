# Changelog

Všechny podstatné změny Vitals. Formát podle [Keep a Changelog](https://keepachangelog.com/cs/1.1.0/), verze podle [SemVer](https://semver.org/lang/cs/).
Sekce s číslem verze se při vydání použije jako text GitHub Release.

## [Unreleased]

## [0.10.0]

### Přidáno

- `vitals ci`: vygeneruje `.gitlab-ci.yml` podle projektu (KMP, čistý Android, čistý iOS). Joby `check`, `android:lint`, `android:test` (JUnit report v merge requestu), `android:build` (APK jako artefakt) na Linuxu v image s Android SDK podle `compileSdk`, `ios:test` a `ios:build` na macOS runneru, SwiftLint v Linux kontejneru, když projekt má `.swiftlint.yml`. Cache Gradle a Kotlin/Native, Vitals se v CI stáhne ve stejné verzi.
- `vitals ci --github`: totéž pro GitHub Actions (`.github/workflows/vitals.yml`).
- Existující soubor `vitals ci` nepřepíše bez ukázání rozdílu a potvrzení (`--yes`), `--dry-run` jen ukáže rozdíl, `--print` vypíše konfiguraci.

## [0.9.0]

### Přidáno

- `vitals build --profile`: build s měřením, kolik trvala konfigurace a každý task. Ukáže nejpomalejší tasky (`--top N`), čas podle druhu práce (Kotlin, Kotlin/Native, Android resources, dex, testy…), kolik tasků šlo z cache, a tipy (zapnout build cache, configuration cache, paralelní build, víc paměti pro Gradle). Porovná s minulým profilem stejného buildu, profily ukládá do `.vitals/profile/`. Funguje i se zapnutou configuration cache.

## [0.8.0]

### Přidáno

- `vitals devices`: Android zařízení a emulátory (i vypnuté AVD), na macOS iOS simulátory a připojené iPhony. `--json`, `--all`.
- `vitals devices boot <název>`: nastartuje emulátor nebo simulátor a počká, než naběhne.
- `vitals run --device <název nebo id>`: spustí aplikaci na vybraném zařízení, platformu pozná podle něj a vypnutý emulátor nastartuje.

### Změněno

- `vitals run android` s víc připojenými zařízeními skončí ještě před buildem a vypíše je. Když není připojené nic a existuje emulátor, nastartuje ho.

## [0.7.0]

### Přidáno

- `vitals clean all`: jedním příkazem smaže build složky projektu, `~/.konan`, Gradle cache, DerivedData a SPM cache (podle typu projektu), před mazáním zastaví daemony a ukáže, kolik místa uvolnil.
- `vitals cache`: přehled, kolik na stroji zabírají cache Gradle, Kotlin/Native, Androidu, Xcode, SPM a CocoaPods.
- `vitals cache prune [--days 30]`: smaže jen staré verze Gradle a Kotlin/Native, DerivedData smazaných nebo dlouho neotevřených projektů a staré iOS DeviceSupport. Verze aktuálního projektu nechá.

### Změněno

- `vitals clean <úroveň>` ukazuje velikost každé mazané složky.

## [0.6.0]

### Přidáno

- `vitals logs [android|ios]`: živé logy jen tvé aplikace. Android filtruje `adb logcat` podle PID aplikace (i po restartu) a přidá systémové hlášky o jejím ukončení. iOS čte log ze spuštěného simulátoru, `--console` ukáže stdout (println, print). Filtry `--level`, `--grep`, `--clear`, výběr zařízení `--device`.
- Pády jsou v logu zvýrazněné, řádky z kódu aplikace tučně.
- `vitals crash [android|ios]`: poslední pád se stack trace (Android crash buffer, iOS crash report `.ips` včetně Kotlin/Native rámců), `--all` a `--json`.

## [0.5.0]

### Přidáno

- `vitals deps` ukáže zastaralé knihovny, Gradle pluginy, Gradle wrapper, SPM balíčky (Package.resolved) a pody (Podfile.lock) s nejnovější stabilní verzí a typem změny (patch, minor, major). Verze čte z version catalogu i z build skriptů.
- Kompatibilita: s Kotlinem se hlídá Compose compiler plugin a KSP (Kotlin se nezvedne na verzi, pro kterou ještě nevyšlo KSP), AGP zvedne Gradle na minimální podporovanou verzi a u nové major verze Gradle nebo u SKIE Vitals upozorní, co ověřit.
- `vitals deps --update [názvy]` aktualizuje catalog, build skripty a wrapper. Ukáže diff a zeptá se (`--yes`, `--dry-run`), `--no-major` jen minor a patch verze.
- `vitals.toml`: `[deps] repositories` (vlastní Maven repozitáře) a `ignore`.

## [0.4.0]

### Přidáno

- `vitals check --fix` opraví nálezy, u kterých je jedna bezpečná úprava: halda Gradle daemonu (BUILD-011), build cache, paralelní build a configuration cache (BUILD-012), `kotlin.native.cacheKind=none` (BUILD-013), zastaralé vlastnosti v gradle.properties (BUILD-017), `jcenter()` (BUILD-019), `android()` → `androidTarget()` (BUILD-008), verze Compose compiler pluginu (BUILD-005), stejná knihovna v různých verzích se sjednotí na nejvyšší (DEPS-007), bitcode (IOS-009), `xcuserdata` v .gitignore (IOS-013) a `CADisableMinimumFrameDurationOnPhone` v Info.plist (UI-001).
- Před zápisem ukáže změny jako diff a zeptá se. `--yes` zapíše bez ptaní, `--dry-run` jen ukáže. Po zápisu ukáže nové skóre.
- `vitals doctor` jako jiný název pro `vitals check` (`vitals doctor --fix`).
- `vitals check` na konci řekne, kolik nálezů opraví `--fix`.

## [0.3.0]

### Přidáno

- Samotné `vitals run` pozná typ projektu a spustí jeho aplikaci: v čistém Androidu Android, v čistém iOS iOS. V KMP projektu s Androidem i iOS spustí Android a vypíše, jak spustit iOS; výchozí platformu jde změnit ve `vitals.toml` (`[run] target = "ios"`).
- `vitals run` spouští debug a vypíše, jaké další build varianty (Android) nebo schémata a konfigurace (iOS) projekt má, u každé s příkladem příkazu.
- `vitals run android --variant <název>`: build varianta včetně product flavors (`freeStagingDebug`), nebo jen build typ (`--variant staging`). V projektu s flavors se spouští varianta s flavor `isDefault = true`, jinak abecedně první.
- `vitals run ios --configuration <název>`. Bez něj se použije konfigurace z Run akce schématu, stejně jako Product → Run v Xcode.
- `vitals run --list` vypíše všechny platformy, varianty, schémata a konfigurace bez spouštění.
- `vitals.toml`: `[run] target`, `android-variant` a `ios-configuration`.

### Opraveno

- `vitals run android` spouští aplikaci se správným applicationId, i když build typ nebo flavor přidává `applicationIdSuffix` (typicky `.debug`).
- `vitals run ios` vidí i nesdílená schémata z `xcuserdata` a když schéma s názvem projektu neexistuje, ale aplikace má jediné jiné, použije to.

## [0.2.0]

### Přidáno

- `vitals check` je výrazně důkladnější: 34 nových pravidel (celkem 62), přehled v [docs/RULES.md](docs/RULES.md). Všechna čtou jen statické soubory, takže běží i na Windows a Linuxu.
- Nová oblast `android` (čistý Android i Android část KMP): targetSdk pod požadavkem Google Play (AND-001), compileSdk nižší než targetSdk (AND-002), příliš nízký minSdk (AND-003), kapt místo KSP (AND-004), release bez R8 (AND-005), chybějící namespace (AND-006), zastaralé Android vlastnosti v gradle.properties (AND-007), rizikový manifest: usesCleartextTraffic, debuggable (AND-008), komponenta s intent-filter bez android:exported (AND-009) a heslo k podpisovému klíči v build skriptu (AND-010).
- Oblast `ui` pro Compose Multiplatform (spouští se jen se sdíleným UI): chybějící CADisableMinimumFrameDurationOnPhone v Info.plist (UI-001), Android-only API ve sdíleném UI (UI-002), chybějící překlady v composeResources (UI-003) a composeResources bez compose.components.resources (UI-004).
- Oblast `tests`: commonMain bez testů (TEST-001), commonTest bez kotlin("test") (TEST-002), Android moduly bez testů (TEST-003) a čistý iOS projekt bez testovacího targetu (TEST-004).
- Oblast `ios`: chybějící sdílené schéma (IOS-008), bitcode (IOS-009), vyřazená arm64 / VALID_ARCHS (IOS-010), vypnutá App Transport Security (IOS-011), Podfile bez platformy nebo s nižší platformou (IOS-012), .gitignore bez xcuserdata (IOS-013), Carthage (IOS-014). V KMP navíc framework nenapojený na Xcode (IOS-015), build fáze volající neexistující Gradle modul (IOS-016) a CocoaPods framework s vyšším deployment targetem než aplikace (IOS-017).
- Oblast `build`: buildscript/apply plugin (BUILD-018), jcenter() (BUILD-019), zastaralý Gradle a Gradle příliš starý pro Kotlin 2 (BUILD-020).
- Oblast `deps` i pro čistý Android: dynamické verze jako `1.+` (DEPS-005), SNAPSHOT závislosti (DEPS-006) a stejná knihovna v různých verzích (DEPS-007).

### Změněno

- Typ modulu se pozná i podle convention pluginů z `build-logic` (`myapp.android.application`, `myapp.kmp.library`) a podle složek (`src/commonMain`, `AndroidManifest.xml`). Projekty jako Now in Android se tak správně berou jako Android projekt.
- `vitals check --area` zná oblast `android`.

## [0.1.2]

### Opraveno

- `vitals test`, `vitals build` a `vitals run ios` v čistém iOS projektu (xcodebuild) už na konci nevypisují počty Gradle tasků („spuštěno 0 tasků, beze změny 0“), které tu nedávaly smysl.
- `vitals test` v čistém iOS projektu vypíše, kolik testů prošlo, selhalo a bylo přeskočeno, a vyjmenuje selhané testy (XCTest i Swift Testing). Když xcodebuild neprovede žádný test, upozorní, že schéma nejspíš nemá test target.

## [0.1.1]

### Opraveno

- `vitals run ios` na Xcode 27: okno simulátoru se otevírá přes Device Hub (nástupce aplikace Simulator). Aplikace se hledá v aktivním Xcode (`xcode-select -p`), pak podle bundle ID a nakonec podle názvu (Device Hub, Simulator). Když se okno otevřít nepodaří, `vitals` vypíše varování a aplikaci v simulátoru přesto nainstaluje a spustí.
- `vitals lint ios` už nehlásí nálezy SwiftLintu v cizím a vygenerovaném kódu: Pods, Carthage, `build`, `DerivedData`, složky `Generated`, soubory `*.graphql.swift` a `*.generated.swift` a soubory s hlavičkou typu `@generated` nebo `Generated by` (Apollo GraphQL, SwiftGen, Sourcery). Projekt bez vlastního `.swiftlint.yml` dostane vygenerovanou konfiguraci, která tyhle složky vůbec nelintuje.

## [0.1.0]

První vydání.

- `vitals check`: kontrola zdraví KMP projektu (pravidla BUILD a DEPS), výstup jako tabulka nebo JSON, `vitals.toml`, `--fail-on` pro CI.
- `vitals rules`: seznam pravidel.
- `vitals run android | ios | desktop | web`, `vitals test`, `vitals build`, `vitals gradle`: jednodušší `./gradlew` s čitelnými chybami a radami ke známým selháním.
- `vitals lint [android|ios]`: Android Lint, SwiftLint, detekt, ktlint a Spotless dohromady.
- `vitals daemons` a `vitals clean`: přehled a úklid Gradle/Kotlin daemonů a cache.
- Automatická detekce sdíleného UI (Compose Multiplatform).
- Podpora čistě androidích projektů (bez KMP).
