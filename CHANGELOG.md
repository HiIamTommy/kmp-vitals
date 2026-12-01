# Changelog

Všechny podstatné změny Vitals. Formát podle [Keep a Changelog](https://keepachangelog.com/cs/1.1.0/), verze podle [SemVer](https://semver.org/lang/cs/).
Sekce s číslem verze se při vydání použije jako text GitHub Release.

## [Unreleased]

## [0.1.1]

### Opraveno

- `vitals run ios` na Xcode 27: okno simulátoru se otevírá přes Device Hub (nástupce aplikace Simulator). Aplikace se hledá v aktivním Xcode (`xcode-select -p`), pak podle bundle ID a nakonec podle názvu (Device Hub, Simulator). Když se okno otevřít nepodaří, `vitals` vypíše varování a aplikaci v simulátoru přesto nainstaluje a spustí.

## [0.1.0]

První vydání.

- `vitals check`: kontrola zdraví KMP projektu (pravidla BUILD a DEPS), výstup jako tabulka nebo JSON, `vitals.toml`, `--fail-on` pro CI.
- `vitals rules`: seznam pravidel.
- `vitals run android | ios | desktop | web`, `vitals test`, `vitals build`, `vitals gradle`: jednodušší `./gradlew` s čitelnými chybami a radami ke známým selháním.
- `vitals lint [android|ios]`: Android Lint, SwiftLint, detekt, ktlint a Spotless dohromady.
- `vitals daemons` a `vitals clean`: přehled a úklid Gradle/Kotlin daemonů a cache.
- Automatická detekce sdíleného UI (Compose Multiplatform).
- Podpora čistě androidích projektů (bez KMP).
