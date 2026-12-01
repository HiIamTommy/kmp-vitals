# Vitals: kontrola zdraví a jednodušší build KMP projektů v Rustu – návrh funkcí

28. 11. 2026

**Vitals** (příkaz `vitals`) je CLI v Rustu pro každodenní práci s Kotlin Multiplatform projektem. Má dvě role:

1. **Kontrola zdraví:** řekne, co je v projektu špatně nastavené, zastaralé, rizikové nebo pomalé, a u každého nálezu vysvětlí proč a jak ho opravit. Kód sám nepřesouvá ani nepřepisuje.
2. **Jednodušší `./gradlew`:** krátké příkazy (`vitals run android`, `vitals run ios`, `vitals test`) místo dlouhých názvů tasků, čitelné chyby buildu s radou, jak je opravit, a správa daemonů a cache.

GUI přijde později nad stejným jádrem.

**Vztah ke KDoctoru:** [KDoctor](https://github.com/Kotlin/kdoctor) od JetBrains kontroluje **stroj** (Xcode, JDK, CocoaPods, Android Studio). Vitals kontroluje **projekt**. Pokud je KDoctor nainstalovaný, `vitals check --env` ho spustí a jeho výsledek zařadí do reportu, takže je všechno na jednom místě.

## Platformy

- Vývoj probíhá na Windows i na macOS (MacBook je k dispozici).
- **Windows i macOS:** všechny kontroly konfigurace, závislostí, kódu, testů a sdíleného UI.
- **Jen macOS:** `vitals run ios` (simulátor přes `xcrun simctl`) a kontroly, které potřebují Xcode (nastavení Xcode projektu přes `xcodebuild`, čerstvě vygenerovaný framework pro `swift-api`). Na Windows je Vitals přeskočí s jasnou hláškou, nebo použije header zkopírovaný z Macu nebo z CI.

## Jak report vypadá

- Každá kontrola je **pravidlo** s ID (třeba `BUILD-003`), závažností (`error`, `warning`, `info`), vysvětlením a návrhem opravy, ideálně s odkazem do dokumentace.
- Pravidla jsou rozdělená do **oblastí** (viz níže). Každá oblast i celý projekt dostanou **skóre zdraví** 0–100.
- Výstup jako tabulka v terminálu, `--json` (pro GUI) a `--sarif` (pro GitHub code scanning a IDE).
- **CI režim:** nenulový exit code při chybě, `--fail-on warning` pro přísnější nastavení.
- **Baseline:** `vitals baseline` uloží současné nálezy, další běhy pak ukazují jen nové. Díky tomu jde Vitals nasadit i do starého projektu s mnoha problémy.
- **Konfigurace:** `vitals.toml` v kořeni projektu umí vypnout pravidla, změnit závažnost nebo vyjmout cesty.

## Oblasti kontrol

### 1. Build a konfigurace (`build`)

- Verze Kotlinu, AGP, Gradle (wrapper), Compose Multiplatform a Compose compiler pluginu k sobě sedí.
- Zastaralé nebo deprecated konstrukce: `kotlinOptions` místo `compilerOptions`, starý `android()` target, ruční nastavení source set hierarchie místo default hierarchy template, `kotlin-multiplatform-mobile` plugin apod.
- `gradle.properties`: cache Kotlin/Native, paralelní build, configuration cache, build cache, dostatek paměti pro Gradle daemon a Kotlin daemon.
- Targety a source sety: deklarované targety, které nemají žádný kód, prázdné nebo nepoužité source sety, chybějící `iosSimulatorArm64`.
- Version catalog: verze napsané natvrdo v `build.gradle.kts` místo catalogu, nepoužité položky catalogu.

### 2. Závislosti (`deps`)

- U každé závislosti v `commonMain` ověří přes Gradle module metadata (`.module`), jestli opravdu podporuje všechny deklarované targety (iOS, JS, wasm…).
- JVM-only knihovny ve sdíleném source setu nebo knihovny, které mají KMP alternativu:

| JVM/Android knihovna | KMP alternativa |
| --- | --- |
| Retrofit, OkHttp | Ktor |
| Gson, Moshi | kotlinx.serialization |
| `java.time` | kotlinx-datetime |
| Room (stará verze) | Room KMP nebo SQLDelight |
| MockK | Mokkery |
| Dagger, Hilt | Koin nebo kotlin-inject |

- Zastaralé verze a známé nekompatibility (třeba knihovna zkompilovaná novějším Kotlinem, než má projekt).
- Prohledává Maven Central i Google Maven (androidx, Room KMP), výsledky ukládá do lokální cache a umí běžet offline z cache.

### 3. Struktura sdíleného kódu (`code`)

Diagnostika, ne přesouvání. Vitals jen ukáže, kde je sdílený kód nezdravý.

- `expect`/`actual`: počet deklarací, `actual` implementace s `TODO()` nebo prázdným tělem, `expect class` tam, kde by stačil interface.
- Kód v `androidMain` nebo `iosMain`, který nepoužívá žádné platformní API, a mohl by tedy být ve `commonMain`. Jen jako `info`, rozhodnutí je na vývojáři.
- Duplicitní logika mezi `androidMain` a `iosMain` (stejné názvy a podobná struktura).
- Duplicity mezi sdíleným kódem a iOS aplikací: Swift modely, které kopírují sdílené DTO (často s rozdílnou nullabilitou, třeba `userId: String?` vs `userId: String`).
- Velikost a podíl kódu v jednotlivých source setech jako metrika do přehledu.

### 4. API pro Swift (`swift-api`)

Funkce, kterou jinak nikdo pořádně neřeší. Rozparsuje vygenerovaný Obj-C header z frameworku a upozorní na API, které se do Swiftu přeloží špatně:

- sealed třídy bez exhaustivního `switch`,
- `suspend` funkce a `Flow` bez SKIE nebo KMP-NativeCoroutines,
- generika, která se ztratí,
- defaultní argumenty,
- kolize názvů (`name_`, `description_`),
- `Int` → `Int32`,
- příliš velké veřejné API (všechno `public`, i interní třídy).

Umí také porovnat API mezi dvěma verzemi, aby PR rovnou ukázal, co se pro iOS změnilo nebo rozbilo.

Kotlin postupně zavádí **Swift export** (přímý export do Swiftu bez Obj-C). Čtení API proto bude za vlastním rozhraním (`ApiSource`: Obj-C header teď, Swift export později) a každé pravidlo ví, pro který export platí.

### 5. Integrace do iOS (`ios`)

- Rozpozná způsob distribuce (SPM, CocoaPods, přímo framework v Xcode přes `embedAndSignAppleFrameworkForXcode`) a zkontroluje jeho nastavení.
- Statický vs. dynamický framework, `isStatic`, `baseName`, export závislostí do frameworku.
- Na macOS: build fáze v Xcode projektu, nastavení `FRAMEWORK_SEARCH_PATHS`, `ENABLE_USER_SCRIPT_SANDBOXING`, velikost výsledného frameworku.

### 6. Sdílené UI (`ui`)

Vitals sám rozpozná, jestli projekt sdílené UI (Compose Multiplatform) používá, a podle toho se chová. Když ho projekt nepoužívá, oblast se přeskočí a nic se nemění.

**Detekce** (výsledek je v reportu i v `--json`):

- plugin `org.jetbrains.compose` nebo `org.jetbrains.kotlin.plugin.compose` v catalogu a buildu,
- závislosti `compose.*` / `org.jetbrains.compose.*` v `commonMain`,
- složka `composeResources` a vstupní bod `ComposeUIViewController` v `iosMain`.

Výsledek je jeden ze stavů: **žádné sdílené UI**, **částečně sdílené** (jen některé obrazovky) nebo **plně sdílené**.

**Kontroly, když je sdílené UI zapnuté:**

- Verze Compose Multiplatform, Kotlinu a Compose compiler pluginu k sobě sedí.
- Android-only API v `@Composable` v `commonMain` nebo knihovny bez KMP verze (Accompanist, Coil 2, Hilt navigace) s návrhem náhrady (Coil 3, Navigation Compose KMP, lifecycle ViewModel KMP).
- Resources: míchání `R.*` a `Res.*`, chybějící překlady v `composeResources`.
- Vstupní bod pro iOS: správně vytvořený `UIViewController`, předávání parametrů a callbacků do Swiftu.

### 7. Testy (`tests`)

- Existuje `commonTest` a jsou v něm testy? Kolik testů je ve sdíleném kódu vs. v platformních source setech.
- JUnit nebo MockK v `commonTest` místo `kotlin.test` a Mokkery.
- Spouští se testy i pro iOS target (`iosSimulatorArm64Test`)?

## Spouštění buildu (`vitals run`, `vitals test`, `vitals build`)

Vitals **nenahrazuje Gradle**. Kotlin compiler, KMP plugin a AGP běží jen uvnitř Gradle, takže Vitals pod kapotou vždy volá `./gradlew` (na Windows `gradlew.bat`). Přidává nad ním jednodušší ovládání a lepší výstup.

### Krátké příkazy

| Vitals | Co spustí v Gradle (příklad) |
| --- | --- |
| `vitals run android` | `:composeApp:installDebug` a spuštění aplikace přes `adb` na připojeném zařízení nebo emulátoru |
| `vitals run ios` | build frameworku jen pro architekturu simulátoru, build Xcode projektu a spuštění v simulátoru (jen macOS) |
| `vitals run desktop` / `web` | `:composeApp:run` / `wasmJsBrowserDevelopmentRun`, pokud projekt ty targety má |
| `vitals test` | testy ve `commonTest` pro JVM, `vitals test --all` i pro iOS simulátor a další targety |
| `vitals test android` / `ios` | `testDebugUnitTest` / `iosSimulatorArm64Test` |
| `vitals build` | sestaví všechny targety, `--release` pro release varianty |

- Názvy modulů a tasků Vitals zjistí z modelu projektu (Gradle init script), takže fungují i v projektech, kde se modul nejmenuje `composeApp` nebo `shared`.
- Když projekt má víc aplikačních modulů nebo zařízení, Vitals se zeptá, nebo si vezme výchozí hodnotu z `vitals.toml`.
- `vitals tasks` vypíše jen užitečné tasky s krátkým popisem, ne stovky tasků z `./gradlew tasks --all`.
- Jakékoli jiné argumenty jde vždy poslat přímo: `vitals gradle <cokoli>`.

### Čitelné chyby buildu

- Výstup Gradle se zpracovává průběžně. Místo stovek řádků Vitals ukáže krátký průběh (fáze, aktuální task, čas) a na konci jen chyby a varování seskupené podle souboru. Celý log se ukládá do `.vitals/logs/` a přepínač `--verbose` ho ukáže celý.
- Pro **známé chyby** má databázi vzorů s vysvětlením a radou, jak je opravit. Například:
  - nekompatibilní verze Kotlinu a Compose compiler pluginu nebo knihovny zkompilované novějším Kotlinem,
  - chybějící `actual` pro `expect` deklaraci,
  - závislost bez podpory iOS targetu,
  - `OutOfMemoryError` v Gradle nebo Kotlin daemonu (s návrhem úpravy `gradle.properties`),
  - chyby Kotlin/Native linkování a chybějící Xcode command line tools,
  - nepodepsaný framework nebo chybějící `embedAndSign` krok v Xcode.
- Databáze vzorů je stejný systém pravidel jako u kontroly zdraví, takže nová pravidla se přidávají stejně.

### Rychlost a údržba buildu

- `vitals daemons` ukáže běžící Gradle a Kotlin daemony (paměť, verze) a `vitals daemons stop` je ukončí.
- `vitals clean` nabídne úrovně: čistý build projektu, smazání `build/` složek, smazání cache Kotlin/Native (`~/.konan`) nebo Gradle cache. U každé ukáže, kolik místa uvolní a co to bude stát při dalším buildu.
- `vitals why-slow` spustí build s Gradle build scanem nebo `--profile` a shrne, co zdržuje: konfigurační fázi, tasky bez cache, Kotlin/Native linkování, zbytečné targety, vypnutou configuration cache. U každé položky odkáže na odpovídající pravidlo z oblasti `build`.
- Doba každého buildu se ukládá do `.vitals/history/`, takže jde vidět, jestli se build v čase zrychluje nebo zpomaluje.

### Rychlá kontrola před buildem

Před `run`, `test` a `build` Vitals spustí jen rychlá pravidla (statické soubory bez spouštění Gradle, do zhruba 200 ms). Problémy, které by build stejně shodily, ukáže hned i s radou, jak je opravit. Například nekompatibilní verze nebo chybějící Xcode na iOS buildu. Ostatní nálezy jen připomene jedním řádkem. Kontrola se vypíná přes `--no-check`.

## Typy projektů

Vitals vzniklo pro KMP, ale velká část funkcí (kontroly Gradle, `run`, `test`, `lint`, daemony, cache) dává smysl i v projektu, který je jen pro jednu platformu. Proto si Vitals při načtení projektu nejdřív zjistí jeho **typ** a podle něj vybere pravidla a příkazy.

| Typ | Jak se pozná | Backend | Stav |
| --- | --- | --- | --- |
| Kotlin Multiplatform | aspoň jeden modul s `org.jetbrains.kotlin.multiplatform` | Gradle | hotové |
| Čistý Android | Android moduly (`com.android.application`/`library`), žádný KMP modul | Gradle | hotové |
| Jiný Gradle projekt | Gradle bez Androidu i KMP (JVM knihovna, backend) | Gradle | jen obecné Gradle kontroly |
| Čistý iOS | žádný `settings.gradle(.kts)`, ale `.xcodeproj`, `.xcworkspace` nebo `Package.swift` (ve složce nebo nad ní) | Xcode (`xcodebuild`, SPM, CocoaPods) | hotové (statické kontroly, `run`/`test`/`build`, `lint`, `clean`) |

Typ je v reportu (`Typ projektu: čistý Android`) i v `--json` (`project.kind`: `multiplatform`, `android`, `gradle`, `ios`).

Každé pravidlo má **rozsah** (`scope` v `vitals rules --json`): `gradle` (každý Gradle projekt), `kmp` (jen KMP) nebo `xcode` (projekt s iOS aplikací, tedy čistý iOS i `iosApp` v KMP). Pravidla mimo svůj rozsah se nespouští a jejich oblast se nehodnotí.

### Čistý Android

Je to pořád Gradle, takže runner, známé chyby, `daemons` a `clean` fungují beze změny. Rozdíly:

- **Pravidla:** pravidla s rozsahem `kmp` (targety, hierarchie source setů, Compose Multiplatform, všechna pravidla `deps` o sdíleném kódu) se v čistém Androidu nespouští a jejich oblast se nehodnotí, takže skóre nezkreslují. `vitals rules` je označí „(jen KMP)“. Obecná pravidla (wrapper, verze Gradle/AGP/Kotlinu, Compose compiler plugin pro Jetpack Compose, `kotlinOptions`, paměť a cache Gradle, catalog, prázdné source sety) běží dál.
- **Sdílené UI:** řádek „Sdílené UI“ se nevypisuje. Jetpack Compose v Android modulu je normální Android UI, ne sdílené.
- **`vitals test`:** bez argumentu spustí `testDebugUnitTest` ve všech Android modulech (a `test` v JVM modulech), `vitals test all` spustí `test` (unit testy všech variant). `vitals test ios` řekne, že projekt nemá iOS část.
- **`vitals run android`:** stejné jako u KMP (`installDebug` + spuštění přes `adb`). `run ios`, `run desktop` a `run web` vrátí srozumitelnou chybu.
- **`vitals lint`:** bez argumentu Android Lint + Kotlin lintery (detekt, ktlint, Spotless), bez hlášky o SwiftLintu. `vitals lint ios` jen oznámí, že projekt nemá iOS část.
- **Pravidla pro Android** (oblast `android`, hotové): targetSdk pod požadavkem Google Play, compileSdk vs. targetSdk, minSdk, `kapt` místo KSP, R8 v release, `namespace`, manifest (`exported`, cleartext, debuggable), hesla k podpisu. Zastaralé `buildscript {}` a `apply plugin:` hlídá BUILD-018. Platí pro KMP i čistý Android. Úplný seznam pravidel je v [RULES.md](RULES.md).

### Čistý iOS

Tady chybí Gradle, takže jde o **druhý backend** vedle Gradle. Model projektu, report, skóre, `vitals.toml` a výstup zůstávají stejné, mění se zdroj dat a nástroje, které Vitals spouští.

**Detekce a model.** Když Vitals nenajde `settings.gradle(.kts)`, hledá ve složce a nad ní `.xcodeproj`, `.xcworkspace` nebo `Package.swift`. Kořen je pak jedna iOS aplikace. Gradle části modelu (`settings`, `modules`, wrapper) zůstanou prázdné. Ze souborů se čte (modul `vitals_core::xcode`, funguje i na Windows):

- `project.pbxproj` po řádcích: build settings s čísly řádků, build fáze se skripty, SPM balíčky (`XCRemoteSwiftPackageReference` s pravidlem verze) a typy targetů,
- sdílená schémata z `xcshareddata/xcschemes`,
- `Package.swift` (název, `swift-tools-version`, závislosti), `Package.resolved`, `Podfile`, `Podfile.lock`, `Cartfile`.

Report ukáže v hlavičce nejnižší deployment target, verzi Swiftu a správce závislostí (`Notes (iOS 16.0+, Swift 5.0, SPM)`), JSON má `ios_deployment_target`, `swift` a `ios_dependencies`.

**Příkazy.** Všechno, co potřebuje Xcode, běží jen na macOS. Jinde Vitals vypíše informační hlášku (ne chybu), nic nespustí a skončí s kódem 1.

| Vitals | Co spustí |
| --- | --- |
| `vitals run ios` | `xcodebuild build` pro vybraný simulátor, instalace a spuštění přes `simctl` (stejné jako u KMP) |
| `vitals test` (i `test ios`, `test all`) | `xcodebuild test` na simulátoru (`--simulator`, `--scheme`) |
| `vitals build [--release]` | `xcodebuild build` pro `generic/platform=iOS Simulator` s `CODE_SIGNING_ALLOWED=NO` |
| `vitals lint` / `lint ios` | SwiftLint (běží i mimo macOS, když je nainstalovaný). `lint android` oznámí, že Android část chybí |
| `vitals clean` | `project` (`.vitals/ios-build` a `DerivedData/<Název>-*`), `derived-data` (celé DerivedData), `spm-cache` |
| `vitals run android`, `test android` | srozumitelná chyba, projekt nemá Gradle ani Android |

Workspace má přednost před projektem (CocoaPods), Swift package bez Xcode projektu se staví přímo ve své složce. Výchozí schéma je název projektu, u balíčku jeho název, jinak `--scheme` nebo `[run] ios-scheme`. Úrovně `clean` se teď vybírají podle typu projektu (čistý Android nemá `konan` ani Xcode, KMP s `iosApp` má i `derived-data` a `spm-cache`).

Výstup `xcodebuild` čte stávající parser (chyby kompilátoru i selhané XCTesty `soubor:řádek: error:`) a známé chyby mají nové vzory RUN-012 až RUN-017: chybějící simulátor nebo runtime, podepisování, sandbox skriptu, nenainstalované CocoaPods, nevyřešené SPM balíčky a neexistující schéma.

**Pravidla (oblast `ios`, rozsah `xcode`, platí i pro `iosApp` v KMP):**

| ID | Co hlídá |
| --- | --- |
| IOS-001 | SPM závislosti bez `Package.resolved`, nebo `.gitignore`, který ho vyřazuje (u samotné knihovny v `Package.swift` se nehlásí) |
| IOS-002 | SPM balíček závislý na větvi (`kind = branch` v projektu, `branch:` v `Package.swift`) |
| IOS-003 | `Podfile` bez `Podfile.lock` nebo bez `.xcworkspace` |
| IOS-004 | rozdílný `IPHONEOS_DEPLOYMENT_TARGET` mezi targety a konfiguracemi |
| IOS-005 | deployment target pod iOS 12 (minimum Xcode 15+) |
| IOS-006 | Swift 4 a starší, `swift-tools-version` pod 5.5 |
| IOS-007 | `ENABLE_USER_SCRIPT_SANDBOXING = YES` s build fází, která volá `./gradlew` (typicky KMP) |

Další pravidla (IOS-008 až IOS-017, TEST-004) jsou v [RULES.md](RULES.md): sdílené schéma, bitcode, `EXCLUDED_ARCHS`, App Transport Security, platforma v Podfile, `xcuserdata` v gitu, Carthage, napojení KMP frameworku na Xcode a chybějící testovací target.

**Dál:** `.xcresult` přes `xcrun xcresulttool` (přehled testů), `xcodebuild -list -json` a `-showBuildSettings -json` pro přesnější model na macOS, SwiftFormat `--lint`, `SWIFT_STRICT_CONCURRENCY` a CocoaPods vedle SPM pro stejnou knihovnu.

## Přehled (`vitals status`)

Jedna obrazovka se skóre zdraví celého projektu a jednotlivých oblastí, počtem nálezů podle závažnosti, stavem sdíleného UI a dobou posledních buildů. Výsledky každého běhu se ukládají do `.vitals/history/`, takže jde ukázat i trend v čase. V GUI se to hodí nejvíc, protože jsou to přesně ta čísla, která chce vidět manažer.

## Architektura v Rustu

```
 Kotlin zdrojáky   Swift zdrojáky   Framework (Obj-C header / Swift export)   Gradle (catalog + init script)   Xcode projekt
        \               |                  |                                   |                          /
         +--------------+------------------+-----------------------------------+-------------------------+
                                                   |
                                             vitals-core
          model projektu, tree-sitter parsování, tabulka symbolů, pravidla, skóre
                         výstup: tabulka v terminálu, JSON, SARIF
                 /                       |                          \ (volitelně)
          vitals-cli                vitals-gui                    Kotlin helper
       (clap, první verze)     (Tauri/egui, později)          (Analysis API pro typy)
```

Všechna logika žije ve `vitals-core` a CLI i GUI nad ním jen zobrazují výsledky.

- **Workspace:** `vitals-core` (model projektu, pravidla a skóre), `vitals-runner` (spouštění `./gradlew`, `adb`, `xcrun`, zpracování výstupu), `vitals-cli` (clap), později `vitals-gui`.
- **Runner:** `./gradlew` běží jako podproces a jeho výstup se čte průběžně (`tokio::process`). Přesnější informace o průběhu (který task běží, který selhal, jak dlouho trval) dodá malý Gradle init script, který posílá události jako JSON řádky. Na chyby se aplikují vzory z databáze známých chyb. Ctrl+C se korektně předá Gradlu.
- **Model projektu:** nejdřív se sestaví jeden model (moduly, targety, source sety, závislosti, soubory, způsob distribuce do iOS, stav sdíleného UI) a všechna pravidla nad ním jen čtou. Nová pravidla se tak přidávají snadno a každé je samostatně testovatelné.
- **Pravidla:** trait `Rule` (ID, oblast, závažnost, `check(&Project) -> Vec<Finding>`), registrovaná v jednom seznamu.
- **Gradle:** `libs.versions.toml`, `gradle.properties` a `gradle-wrapper.properties` se parsují přímo (crate `toml`). `build.gradle.kts` je Kotlin kód a staticky spolehlivě parsovat nejde, takže moduly, targety, source sety a závislosti se zjistí přes malý Gradle init script, který Vitals spustí a přečte z něj JSON. Rychlý režim `--no-gradle` jede jen ze statických souborů.
- **Parsování kódu:** `tree-sitter-kotlin` a `tree-sitter-swift`, procházení souborů přes `ignore` (respektuje `.gitignore`), paralelně přes `rayon`.
- **Tabulka symbolů:** tree-sitter vidí jen jeden soubor, ale Kotlin vidí třídy ze stejného balíčku bez importu a používá star importy a typealiasy. `vitals-core` si proto posbírá deklarace ze všech souborů a reference resolvuje proti nim.
- **Limit:** tree-sitter typy neresolvuje. Na importy, názvy a strukturu to s tabulkou symbolů stačí; pro přesnou analýzu typů může přibýt malý helper v Kotlinu (Kotlin Analysis API), který Rust spustí a přečte z něj JSON.
- **GUI:** Tauri (jádro v Rustu, webový frontend, snadné grafy), nebo egui pro čistý Rust. Mezikrokem může být TUI v `ratatui`.

## Testování

- Testovací projekty ve `fixtures/`: malé syntetické KMP projekty se známými problémy (jeden bez sdíleného UI, jeden s Compose Multiplatform, jeden s CocoaPods a jeden se SPM) pro snapshot testy (`insta`) a 1 až 2 reálné open-source KMP aplikace na kalibraci skóre.
- Každé pravidlo má minimální ukázku, která ho spustí, a ukázku, která ho spustit nesmí.

## Návrh MVP

1. **`build` + `deps`:** model projektu ze statických souborů a Gradle init scriptu, prvních 10–15 pravidel, tabulka a `--json`. Rychlý a hned užitečný výsledek, který doplňuje KDoctor.
2. **`run android`, `test`, `build`:** runner nad `./gradlew`, krátký průběh, uložený log, prvních 5–10 vzorů známých chyb a rychlá kontrola před buildem. Je to věc, kterou člověk použije každý den.
3. **`run ios`, `daemons`, `clean`.**
4. **`code` + `ui`:** tree-sitter, tabulka symbolů, detekce sdíleného UI a pravidla pro sdílený kód.
5. **`swift-api`:** odliší nástroj od toho, co už existuje.

Potom `why-slow`, `ios`, `tests`, SARIF, baseline, `status` s historií a nakonec GUI.

## Otevřené otázky

- [x] Má Vitals řešit i sdílené UI? Ano: rozpozná, jestli ho projekt používá, a podle toho se chová (oblast 6). Bez sdíleného UI se nic nemění.
- [x] Má nástroj přesouvat kód do shared modulu? Ne. Vitals jen kontroluje zdraví projektu a navrhuje opravy.
- [x] Má Vitals umět spouštět build? Ano, jako jednodušší front-end nad `./gradlew`, ne jako náhrada Gradle.
- [ ] Jak se shared modul v tvých projektech distribuuje do iOS: SPM, CocoaPods, nebo přímo framework v Xcode? Podle toho se začne s pravidly v oblasti `ios`.
- [ ] Které problémy v KMP projektech tě dnes trápí nejvíc? Ty budou mezi prvními pravidly.
- [ ] Poběží Vitals i v CI (GitHub Actions)? Pokud ano, SARIF a baseline se posunou dopředu.
- [x] Má Vitals umět i čisté Android a iOS projekty? Ano (30. 11. 2026). Obojí je hotové, čistý iOS jako druhý backend nad `xcodebuild` (část Typy projektů). iOS příkazy mimo macOS jen vypíšou informační hlášku a skončí.
