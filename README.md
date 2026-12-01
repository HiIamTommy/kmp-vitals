# Vitals

**Vitals** (příkaz `vitals`) je CLI nástroj v Rustu pro každodenní práci s Kotlin Multiplatform projekty. Umí i čisté Android a čisté iOS projekty.

- **Kontrola zdraví projektu:** najde, co je v KMP projektu špatně nastavené, zastaralé, rizikové nebo pomalé (build, závislosti, sdílený kód, API pro Swift, integrace do iOS, sdílené UI v Compose Multiplatform, testy). U každého nálezu vysvětlí proč a jak ho opravit a jednoduché věci v konfiguraci umí opravit sám (`vitals check --fix`). Kotlin a Swift kód nepřesouvá ani nepřepisuje.
- **Jednodušší `./gradlew`:** krátké příkazy jako `vitals run android`, `vitals run ios` nebo `vitals test`, čitelné chyby buildu s radou a správa daemonů a cache. Gradle nenahrazuje, jen ho obaluje.

Vitals doplňuje [KDoctor](https://github.com/Kotlin/kdoctor): KDoctor kontroluje stroj, Vitals kontroluje projekt.

## Stav

Hotové jsou první tři kroky MVP z [docs/PLAN.md](docs/PLAN.md): kontrola oblastí `build`, `deps`, `android`, `ios`, `ui` a `tests` (62 pravidel, seznam v [docs/RULES.md](docs/RULES.md)), jednodušší spouštění Gradle a xcodebuild (`run android`, `run ios`, `test`, `build`, `gradle`), `lint` a údržba (`daemons`, `clean`). Vitals umí KMP, čisté Android i čisté iOS projekty. Na řadě je oblast `code` (tree-sitter) a `swift-api`.

## Instalace

Homebrew (macOS, Linux):

```sh
brew install hiiamtommy/tap/vitals
```

Hotové binárky pro macOS, Linux a Windows jsou u každého [vydání](https://github.com/HiIamTommy/kmp-vitals/releases). Ze zdrojáků (Rust stable, 1.85+):

```sh
cargo install --git https://github.com/HiIamTommy/kmp-vitals vitals-cli
```

Jak se vydávají nové verze: [docs/RELEASING.md](docs/RELEASING.md).

## Použití

```sh
vitals check                  # kontrola zdraví projektu v aktuální složce
vitals -C ../MojeApp check    # jiná složka
vitals check --json           # výstup pro skripty a budoucí GUI
vitals check --area deps      # jen vybrané oblasti
vitals check --fail-on warning  # pro CI: nenulový exit code už při varování
vitals check --fix            # opraví, co jde opravit automaticky (ukáže změny a zeptá se)
vitals doctor --fix --dry-run # totéž, jen ukáže změny (doctor = check)
vitals rules                  # seznam všech pravidel

vitals deps                   # zastaralé knihovny, pluginy, Gradle, SPM a CocoaPods + kompatibilita
vitals deps --update          # aktualizuje všechno (ukáže diff a zeptá se)
vitals deps --update kotlin ktor   # jen vybrané položky
vitals deps --update --no-major    # jen minor a patch verze

vitals run                    # pozná typ projektu a spustí jeho aplikaci (debug)
vitals run --list             # co jde spustit: platformy, varianty, schémata, konfigurace
vitals run android            # debug varianta + spuštění aplikace přes adb
vitals run android --variant freeStaging   # jiná build varianta (nebo jen build typ: --variant staging)
vitals run ios                # jen macOS: xcodebuild pro simulátor, instalace a spuštění
vitals run ios --scheme "App Staging" --configuration Staging
vitals run ios --simulator "iPhone 16 Pro"
vitals run --device Pixel_8_API_35   # vybrané zařízení/emulátor/simulátor; vypnutý emulátor nastartuje
vitals devices                # Android zařízení a emulátory, iOS simulátory a iPhony
vitals devices boot "iPhone 16 Pro"
vitals run desktop | web      # Compose desktop / wasmJs, pokud je projekt má
vitals test                   # rychlé testy commonTest na JVM
vitals test android | ios | all
vitals build [--release]
vitals build --profile        # nejpomalejší tasky, čas podle druhu práce, tipy na zrychlení
vitals gradle <cokoli>        # libovolné argumenty přímo do ./gradlew

vitals ci                     # vygeneruje .gitlab-ci.yml podle projektu
vitals ci --github            # GitHub Actions workflow místo GitLabu
vitals ci --dry-run | --print # jen ukázat rozdíl / celý obsah

vitals lint                   # lintery pro Android i iOS
vitals lint android | ios     # jen jedna platforma
vitals lint --fix             # opraví, co jde (lintFix, ktlintFormat, spotlessApply, swiftlint --fix)
vitals lint --json            # nálezy pro CI

vitals logs                   # živé logy jen tvé aplikace (pozná Android/iOS), pády zvýrazní
vitals logs android --level w --grep network
vitals logs ios --console     # jen macOS: stdout aplikace v simulátoru (println, print)
vitals crash                  # poslední pád se stack trace, tvůj kód tučně
vitals crash android --all

vitals daemons                # běžící Gradle a Kotlin daemony (paměť, verze)
vitals daemons stop [--all]   # gradlew --stop, s --all i daemony jiných verzí
vitals clean                  # ukáže úrovně úklidu a kolik místa uvolní, nic nemaže
vitals clean build-dirs       # smaže build/, .gradle/ a .kotlin/ (zeptá se, --yes bez ptaní)
vitals clean konan | gradle-cache | derived-data | spm-cache
vitals clean all              # všechno najednou: build složky, ~/.konan, Gradle cache, DerivedData, SPM
vitals cache                  # kolik zabírají cache Gradle, Kotlin/Native, Androidu a Xcode na stroji
vitals cache prune            # smaže staré verze a opuštěné projekty (aktuální nechá), --days 30
```

Samotné `vitals run` spustí jedinou aplikaci projektu (čistý Android, čistý iOS). V KMP projektu s Androidem i iOS spustí Android, protože jde na každém systému a nepotřebuje simulátor; jinou výchozí platformu nastavíš ve `vitals.toml` (`[run] target = "ios"`) a vždy jde napsat `vitals run ios`. Spouští se debug: u Androidu varianta s build typem `debug` (s product flavors ta s `isDefault = true`, jinak abecedně první, stejně jako Android Studio), u iOS konfigurace z Run akce schématu (obvykle Debug). Před buildem `vitals run` vypíše zvolenou variantu nebo schéma a konfiguraci a pod tím ostatní, každou s příkazem, kterým se spustí. Varianty se čtou z `buildTypes` a `productFlavors` v build skriptu aplikace, schémata z `xcshareddata` i `xcuserdata` a konfigurace z `project.pbxproj`. Build typy a flavors z convention pluginů Vitals nevidí; `--variant` s neznámým názvem se přesto zkusí.

`vitals check --fix` (nebo `vitals doctor --fix`) opraví nálezy, u kterých existuje jedna bezpečná úprava: halda Gradle daemonu, build cache, paralelní build a configuration cache v `gradle.properties`, smazání zastaralých vlastností a `kotlin.native.cacheKind=none`, `jcenter()` → `mavenCentral()`, `android()` → `androidTarget()`, verze Compose compiler pluginu podle Kotlinu, sjednocení stejné knihovny na nejvyšší použitou verzi (stejnou verzi by stejně vybral Gradle), `ENABLE_BITCODE = NO`, `xcuserdata/` v `.gitignore` a `CADisableMinimumFrameDurationOnPhone` v Info.plist. Seznam je i v [docs/RULES.md](docs/RULES.md). Nejdřív vypíše, co a kde změní (jako diff), a zapíše až po potvrzení; `--yes` zapíše bez ptaní, `--dry-run` nic nezapíše. Co vypadá jako úmyslné nastavení (`org.gradle.parallel=false`, `android.enableJetifier=true`), nechá být a řekne proč. Konce řádků (Windows `\r\n`) zůstanou. Po zápisu znovu spustí kontrolu a ukáže nové skóre. S `--json` vypíše změny jako JSON a zapisuje jen s `--yes`.

`vitals deps` přečte verze z version catalogu (`[versions]` i verze přímo u knihoven a pluginů), z build skriptů (`"group:name:1.0"`, `id("…") version "…"`), z Gradle wrapperu, z `Package.resolved` (SPM) a z `Podfile.lock` (CocoaPods). Nejnovější stabilní verze hledá v Google Maven, Maven Central a Gradle Plugin Portal (alpha, beta, RC a dev verze vynechá), Gradle na services.gradle.org, SPM balíčky přes `git ls-remote` a pody v CDN CocoaPods. Na síť jde přes `curl`, takže použije systémové certifikáty a proxy; výsledky si na 6 hodin uloží do `.vitals/cache` (`--refresh` je načte znovu). Klíč v `[versions]`, který sdílí víc knihoven, se aktualizuje jen na verzi, kterou mají všechny. Kompatibilita: s Kotlinem se aktualizuje i Compose compiler plugin a KSP (u starého číslování `2.1.0-1.0.29` se Kotlin zvedne jen na verzi, pro kterou KSP existuje), AGP zvedne Gradle na minimální podporovanou verzi a u nové major verze Gradle nebo u SKIE upozorní, co ověřit. `--update` mění catalog, build skripty a wrapper (wrapper s `distributionSha256Sum` nechá na `./gradlew wrapper --gradle-version`); iOS závislosti jen vypíše, protože jejich verze určuje Xcode nebo `pod update`. Vlastní repozitáře (Nexus, Artifactory) a ignorované položky jdou do `vitals.toml`.

`vitals logs android` najde applicationId stejně jako `vitals run` (varianta, `applicationIdSuffix`) a z `adb logcat` vypíše jen řádky procesu aplikace. PID sleduje průběžně, takže výpis pokračuje i po restartu aplikace, a k tomu přidá systémové hlášky o jejím ukončení nebo ANR. Pád (`FATAL EXCEPTION`, nativní signál) je červeně a řádky z tvého balíčku tučně. `vitals crash android` přečte crash buffer zařízení (`logcat -b crash`) a ukáže poslední pád aplikace. Na iOS (jen macOS) čte `vitals logs ios` unified log ze spuštěného simulátoru pro proces aplikace; `println` z Kotlinu a `print` ze Swiftu tam nejsou, ty ukáže `--console` (aplikaci restartuje přes `simctl launch --console-pty`). `vitals crash ios` najde nejnovější crash report aplikace (`.ips` v `~/Library/Logs/DiagnosticReports`) a ukáže výjimku, důvod a rámce s kódem aplikace a KMP frameworku tučně. Fyzická iOS zařízení zatím Vitals neumí, na ně použij Console.app.

`vitals clean all` sloučí všechny úrovně, které v projektu dávají smysl, ukáže velikost každé složky a celkem, před mazáním zastaví Gradle a Kotlin daemony (drží soubory) a nakonec vypíše, kolik místa uvolnil. Je to nejsilnější úklid: další build stáhne všechno znovu. Šetrnější je `vitals cache prune`: maže jen verze Gradle (`caches/<verze>`, `daemon/<verze>`, `wrapper/dists`) a Kotlin/Native (`kotlin-native-prebuilt-*`), které se `--days` dní (výchozí 30) nepoužily, DerivedData projektů, které už neexistují (podle `WorkspacePath`) nebo se dlouho neotevřely, a staré iOS DeviceSupport. Verze Gradle a Kotlinu, které používá aktuální projekt, nechá vždy.

`vitals devices` vypíše připojená Android zařízení a běžící emulátory (`adb devices`), vypnuté emulátory (AVD z `emulator -list-avds`), na macOS i iOS simulátory a připojené iPhony (`xcrun devicectl`). `vitals run --device <název nebo id>` podle zařízení sám pozná platformu: Androidu předá zařízení přes `ANDROID_SERIAL` (Gradle i adb), vypnutý emulátor nejdřív nastartuje a počká, než naběhne; u iOS vybere simulátor. Názvy se porovnávají bez ohledu na velikost písmen a podtržítka (`--device "pixel 8 api 35"`). Bez `--device` a s víc připojenými Android zařízeními `vitals run` skončí s jejich seznamem ještě před buildem; když není připojené nic a existuje emulátor, nastartuje ho. Fyzické iPhony Vitals zobrazí, ale spouštět na nich zatím neumí (potřebují podepisování).

`vitals build --profile` pustí build s malým init skriptem, který změří konfiguraci a každý task (bez Build Scanu, nic neposílá ven, funguje i s configuration cache). Vypíše nejpomalejší tasky, čas rozdělený podle druhu práce (kompilace Kotlinu, Kotlin/Native a linkování frameworku, Android resources, dex, testy), kolik tasků bylo up-to-date nebo z cache, a konkrétní tipy podle `gradle.properties` (build cache, configuration cache, paralelní build, paměť Gradle). Profil se uloží do `.vitals/profile/` a při dalším běhu se stejnými argumenty Vitals ukáže, o kolik je build rychlejší nebo pomalejší. Jen pro Gradle; u čistě iOS projektu použijte Xcode Build Timeline.

`vitals ci` vygeneruje `.gitlab-ci.yml` podle toho, co projekt má. Joby volají Vitals, takže CI dělá totéž co `vitals check`, `vitals lint`, `vitals test` a `vitals build` na počítači (Vitals si stáhne z GitHub Releases ve stejné verzi). Android a Gradle běží na Linuxu v image `ghcr.io/cirruslabs/android-sdk` s API levelem podle `compileSdk`, výsledky testů se ukážou v merge requestu a APK se uloží jako artefakt. iOS (testy sdíleného kódu na simulátoru, build aplikace přes `xcodebuild` bez podepisování, u čistého iOS `vitals test` a `vitals build`) běží na macOS runneru: na gitlab.com jsou hosted macOS runnery jen v Premium/Ultimate (tag `saas-macos-medium-m1`), pro vlastní Mac runner stačí upravit `tags` a `image` v šabloně `.macos`. SwiftLint běží v levném Linux kontejneru, pokud projekt má `.swiftlint.yml`. Cache Gradle a Kotlin/Native se ukládá mezi běhy. Soubor je běžný YAML na úpravy; když ho později upravíte, `vitals ci` ukáže rozdíl a bez potvrzení nic nepřepíše. `vitals ci --github` vytvoří ekvivalent pro GitHub Actions (`.github/workflows/vitals.yml`).

Před `run`, `test` a `build` proběhne rychlá kontrola projektu (jen statické soubory, pár ms); vypíná se přes `--no-check`. Přepínač `--verbose` ukáže celý výstup Gradle, další argumenty pro Gradle jdou za `--` (`vitals build -- --scan`). Celý log každého běhu je v `.vitals/logs/`, doby buildů v `.vitals/history/`. Složka `.vitals/` má vlastní `.gitignore`.

`vitals lint` sám zjistí, které lintery projekt má. Android Lint (moduly s `com.android.application`/`com.android.library`) patří k `android`, SwiftLint (iOS aplikace ve Swiftu, když je nainstalovaný) k `ios`. detekt, ktlint a Spotless kontrolují sdílený Kotlin, takže běží u obou platforem. Gradle tasky běží s `--continue`, nálezy se čtou z reportů v `build/reports` (fungují i při `UP-TO-DATE`) a vypíšou se dohromady podle souborů. Exit code je 1, když lint najde chybu nebo nedoběhne.

## Čisté Android projekty

Vitals pozná, jestli jde o KMP, nebo čistý Android projekt (`Typ projektu` v reportu, `project.kind` v JSON), i když moduly používají convention pluginy z `build-logic` (`alias(libs.plugins.myapp.android.application)`). Oblast `android` (targetSdk pro Google Play, compileSdk, minSdk, kapt, R8, namespace, manifest, hesla k podpisu) platí pro čistý Android i Android část KMP. V čistém Androidu se nespouští pravidla jen pro KMP (v `vitals rules` označená „(jen KMP)“), `vitals test` spustí `testDebugUnitTest` ve všech Android modulech a `vitals lint` jen Android Lint a Kotlin lintery. Příkazy pro iOS řeknou, že projekt nemá iOS část.

## Čisté iOS projekty

Složku bez Gradle, ale s `.xcodeproj`, `.xcworkspace` nebo `Package.swift`, Vitals bere jako čistý iOS projekt:

```sh
vitals check                  # oblast ios (SPM, CocoaPods, deployment target, Swift, bitcode, architektury, ATS, schémata) a tests
vitals run ios                # xcodebuild + simulátor
vitals test [--scheme X] [--simulator "iPhone 16"]   # xcodebuild test
vitals build [--release]      # xcodebuild build pro simulátor, bez podepisování
vitals lint                   # SwiftLint
vitals clean [project | derived-data | spm-cache]
```

`vitals check` a `vitals lint` (se SwiftLintem) fungují všude. Příkazy, které potřebují Xcode (`run ios`, `test`, `build`, `clean derived-data`, `clean spm-cache`, v KMP i `test ios`), na Windows a Linuxu jen vypíšou informační hlášku a skončí s kódem 1. Pravidla oblasti `ios` platí i pro `iosApp` v KMP projektech. Tam se navíc kontroluje, jestli je KMP framework na Xcode projekt opravdu napojený (build fáze s `embedAndSignAppleFrameworkForXcode` volá existující modul, CocoaPods, XCFramework).

## Sdílené UI (Compose Multiplatform)

Když Vitals najde Compose Multiplatform, spustí i oblast `ui`: `CADisableMinimumFrameDurationOnPhone` v Info.plist (bez něj Compose na iOS spadne), Android-only API ve sdíleném UI (`R.*`, `LocalContext`, Hilt), chybějící překlady v `composeResources` a závislost `compose.components.resources`. Bez Compose MP se oblast přeskočí.

## Konfigurace (`vitals.toml`)

```toml
[rules]
disable = ["BUILD-015"]

[rules.severity]
"DEPS-003" = "error"

[paths]
exclude = ["legacy/**"]

[run]
target = "ios"                 # co spustí samotné `vitals run` v KMP projektu (výchozí android)
android-module = ":composeApp"
android-variant = "freeDebug"  # výchozí varianta pro `vitals run android`
test-module = ":shared"
ios-scheme = "iosApp"
ios-configuration = "Debug"
ios-simulator = "iPhone 16 Pro"

[deps]
repositories = ["https://nexus.firma.cz/repository/maven-public/"]  # místo Google, Central a Plugin Portal
ignore = ["compose-multiplatform", "com.squareup.okhttp3:okhttp"]   # nehlásit a neaktualizovat
```

## Vývoj

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo run -p vitals-cli -- -C fixtures/no-ui check
```

Testovací projekty jsou ve `fixtures/`: `no-ui` (sdílená logika, nativní UI, spousta problémů) `compose-mp` (zdravý projekt se sdíleným UI, nesmí mít žádný nález) `android-only` (zdravý čistý Android projekt s Jetpack Compose) a `ios-only` (zdravý čistý iOS projekt se SwiftUI a SPM). Poslední dva taky nesmí mít žádný nález.

## Platformy

Windows a macOS. Spouštění na iOS simulátoru a kontroly vyžadující Xcode fungují jen na macOS.
