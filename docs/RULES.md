# Pravidla `vitals check`

Seznam vygenerovaný z `vitals rules --json`. Rozsah říká, pro jaké projekty pravidlo platí: mimo něj se nespouští a jeho oblast se nehodnotí. Všechna pravidla čtou jen statické soubory, takže běží na macOS, Linuxu i Windows (iOS pravidla nepotřebují Xcode).

Pravidla označená 🔧 umí opravit `vitals check --fix`: BUILD-005, BUILD-008, BUILD-011, BUILD-012, BUILD-013, BUILD-017, BUILD-019, DEPS-007, IOS-009, IOS-013 a UI-001.

## Build a konfigurace (`build`)

| ID | Závažnost | Rozsah | Co hlídá |
| --- | --- | --- | --- |
| BUILD-001 | error | Gradle | Chybí Gradle wrapper |
| BUILD-002 | error | Gradle | Gradle je příliš starý pro Android Gradle Plugin |
| BUILD-003 | warning | Gradle | Zastaralá verze Kotlinu |
| BUILD-004 | error | Gradle | Chybí Compose compiler plugin |
| BUILD-005 🔧 | error | Gradle | Compose compiler plugin má jinou verzi než Kotlin |
| BUILD-006 | error | KMP | Compose Multiplatform nepodporuje tuto verzi Kotlinu |
| BUILD-007 | warning | Gradle | Zastaralé kotlinOptions |
| BUILD-008 🔧 | warning | KMP | Zastaralý target android() |
| BUILD-009 | warning | KMP | Ručně skládaná hierarchie source setů |
| BUILD-010 | warning | KMP | Chybí target iosSimulatorArm64 |
| BUILD-011 🔧 | warning | Gradle | Málo paměti pro Gradle daemon |
| BUILD-012 🔧 | info | Gradle | Nejsou zapnuté zrychlení buildu |
| BUILD-013 🔧 | warning | Gradle | Vypnutá cache Kotlin/Native |
| BUILD-014 | info | Gradle | Verze napsaná natvrdo mimo version catalog |
| BUILD-015 | info | Gradle | Nepoužitá položka version catalogu |
| BUILD-016 | info | Gradle | Prázdný source set |
| BUILD-017 🔧 | warning | Gradle | Zastaralá vlastnost v gradle.properties |
| BUILD-018 | info | Gradle | Starý způsob aplikace pluginů (buildscript, apply plugin) |
| BUILD-019 🔧 | warning | Gradle | Repozitář JCenter |
| BUILD-020 | warning | Gradle | Zastaralá verze Gradle |

## Závislosti (`deps`)

| ID | Závažnost | Rozsah | Co hlídá |
| --- | --- | --- | --- |
| DEPS-001 | error | KMP | JVM/Android knihovna ve sdíleném source setu |
| DEPS-002 | error | KMP | JVM nebo Android API ve commonMain |
| DEPS-003 | warning | KMP | JUnit nebo MockK ve sdílených testech |
| DEPS-004 | error | KMP | AndroidX knihovna bez KMP verze ve sdíleném kódu |
| DEPS-005 | warning | Gradle | Dynamická verze závislosti |
| DEPS-006 | warning | Gradle | SNAPSHOT závislost |
| DEPS-007 🔧 | warning | Gradle | Stejná knihovna v různých verzích |

## Android (`android`)

| ID | Závažnost | Rozsah | Co hlídá |
| --- | --- | --- | --- |
| AND-001 | error | Android (čistý i v KMP) | targetSdk pod požadavkem Google Play |
| AND-002 | error | Android (čistý i v KMP) | compileSdk je nižší než targetSdk |
| AND-003 | warning | Android (čistý i v KMP) | Příliš nízký minSdk |
| AND-004 | warning | Android (čistý i v KMP) | kapt místo KSP |
| AND-005 | info | Android (čistý i v KMP) | Release build bez R8 (minifikace) |
| AND-006 | error | Android (čistý i v KMP) | Chybí namespace (package v manifestu) |
| AND-007 | warning | Android (čistý i v KMP) | Zastaralá Android vlastnost v gradle.properties |
| AND-008 | warning | Android (čistý i v KMP) | Rizikové nastavení v AndroidManifest.xml |
| AND-009 | error | Android (čistý i v KMP) | Komponenta s intent-filter nemá android:exported |
| AND-010 | error | Android (čistý i v KMP) | Heslo k podpisovému klíči v build skriptu |

## iOS a Xcode (`ios`)

| ID | Závažnost | Rozsah | Co hlídá |
| --- | --- | --- | --- |
| IOS-001 | warning | Xcode (iOS i iosApp v KMP) | SPM závislosti nemají zamčené verze (Package.resolved) |
| IOS-002 | warning | Xcode (iOS i iosApp v KMP) | SPM závislost na větvi |
| IOS-003 | warning | Xcode (iOS i iosApp v KMP) | CocoaPods nejsou zamčené nebo nainstalované |
| IOS-004 | warning | Xcode (iOS i iosApp v KMP) | Rozdílný deployment target |
| IOS-005 | warning | Xcode (iOS i iosApp v KMP) | Deployment target pod minimem Xcode |
| IOS-006 | warning | Xcode (iOS i iosApp v KMP) | Zastaralá verze Swiftu |
| IOS-007 | error | Xcode (iOS i iosApp v KMP) | User script sandboxing blokuje build fázi s Gradle |
| IOS-008 | info | Xcode (iOS i iosApp v KMP) | Xcode projekt nemá sdílené schéma |
| IOS-009 🔧 | warning | Xcode (iOS i iosApp v KMP) | Zapnutý bitcode |
| IOS-010 | warning | Xcode (iOS i iosApp v KMP) | Vyřazená architektura arm64 (EXCLUDED_ARCHS, VALID_ARCHS) |
| IOS-011 | warning | Xcode (iOS i iosApp v KMP) | App Transport Security je vypnutá |
| IOS-012 | warning | Xcode (iOS i iosApp v KMP) | Podfile nemá platformu nebo nesedí s deployment targetem |
| IOS-013 🔧 | info | Xcode (iOS i iosApp v KMP) | .gitignore nevyřazuje xcuserdata |
| IOS-014 | info | Xcode (iOS i iosApp v KMP) | Závislosti přes Carthage |
| IOS-015 | warning | KMP | KMP framework není napojený na iOS aplikaci |
| IOS-016 | error | KMP | Build fáze v Xcode volá neexistující Gradle modul |
| IOS-017 | warning | KMP | Framework má vyšší deployment target než aplikace |

## Sdílené UI (Compose Multiplatform) (`ui`)

| ID | Závažnost | Rozsah | Co hlídá |
| --- | --- | --- | --- |
| UI-001 🔧 | error | Compose MP | Info.plist nemá CADisableMinimumFrameDurationOnPhone |
| UI-002 | error | Compose MP | Android-only Compose API ve sdíleném UI |
| UI-003 | warning | Compose MP | Chybějící překlady v composeResources |
| UI-004 | warning | Compose MP | composeResources bez knihovny components-resources |

## Testy (`tests`)

| ID | Závažnost | Rozsah | Co hlídá |
| --- | --- | --- | --- |
| TEST-001 | info | KMP | Sdílený kód bez testů v commonTest |
| TEST-002 | warning | KMP | commonTest nemá kotlin("test") |
| TEST-003 | info | Android (čistý i v KMP) | Android modul bez testů |
| TEST-004 | info | čistý iOS | iOS aplikace bez testovacího targetu |
