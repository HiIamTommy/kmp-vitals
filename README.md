# Vitals

**Vitals** (příkaz `vitals`) je CLI nástroj v Rustu pro každodenní práci s Kotlin Multiplatform projekty.

- **Kontrola zdraví projektu:** najde, co je v KMP projektu špatně nastavené, zastaralé, rizikové nebo pomalé (build, závislosti, sdílený kód, API pro Swift, integrace do iOS, sdílené UI v Compose Multiplatform, testy). U každého nálezu vysvětlí proč a jak ho opravit. Kód sám nepřesouvá ani nepřepisuje.
- **Jednodušší `./gradlew`:** krátké příkazy jako `vitals run android`, `vitals run ios` nebo `vitals test`, čitelné chyby buildu s radou a správa daemonů a cache. Gradle nenahrazuje, jen ho obaluje.

Vitals doplňuje [KDoctor](https://github.com/Kotlin/kdoctor): KDoctor kontroluje stroj, Vitals kontroluje projekt.

## Stav

Hotový je první krok MVP z [docs/PLAN.md](docs/PLAN.md): kontrola oblastí `build` a `deps` (21 pravidel) a jednodušší spouštění Gradle (`run android`, `test`, `build`, `gradle`). Na řadě je `run ios`, `daemons` a `clean`.

## Instalace

Potřebuješ Rust (stable, 1.85+):

```sh
cargo install --path crates/vitals-cli
```

## Použití

```sh
vitals check                  # kontrola zdraví projektu v aktuální složce
vitals -C ../MojeApp check    # jiná složka
vitals check --json           # výstup pro skripty a budoucí GUI
vitals check --area deps      # jen vybrané oblasti
vitals check --fail-on warning  # pro CI: nenulový exit code už při varování
vitals rules                  # seznam všech pravidel

vitals run android            # installDebug + spuštění aplikace přes adb
vitals run desktop | web      # Compose desktop / wasmJs, pokud je projekt má
vitals test                   # rychlé testy commonTest na JVM
vitals test android | ios | all
vitals build [--release]
vitals gradle <cokoli>        # libovolné argumenty přímo do ./gradlew
```

Před `run`, `test` a `build` proběhne rychlá kontrola projektu (jen statické soubory, pár ms); vypíná se přes `--no-check`. Přepínač `--verbose` ukáže celý výstup Gradle, další argumenty pro Gradle jdou za `--` (`vitals build -- --scan`). Celý log každého běhu je v `.vitals/logs/`, doby buildů v `.vitals/history/`. Složka `.vitals/` má vlastní `.gitignore`.

## Konfigurace (`vitals.toml`)

```toml
[rules]
disable = ["BUILD-015"]

[rules.severity]
"DEPS-003" = "error"

[paths]
exclude = ["legacy/**"]

[run]
android-module = ":composeApp"
test-module = ":shared"
```

## Vývoj

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo run -p vitals-cli -- -C fixtures/no-ui check
```

Testovací projekty jsou ve `fixtures/`: `no-ui` (sdílená logika, nativní UI, spousta problémů) a `compose-mp` (zdravý projekt se sdíleným UI, nesmí mít žádný nález).

## Platformy

Windows a macOS. Spouštění na iOS simulátoru a kontroly vyžadující Xcode fungují jen na macOS.
