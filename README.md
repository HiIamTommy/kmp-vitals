# Vitals

**Vitals** (příkaz `vitals`) je CLI nástroj v Rustu pro každodenní práci s Kotlin Multiplatform projekty.

- **Kontrola zdraví projektu:** najde, co je v KMP projektu špatně nastavené, zastaralé, rizikové nebo pomalé (build, závislosti, sdílený kód, API pro Swift, integrace do iOS, sdílené UI v Compose Multiplatform, testy). U každého nálezu vysvětlí proč a jak ho opravit. Kód sám nepřesouvá ani nepřepisuje.
- **Jednodušší `./gradlew`:** krátké příkazy jako `vitals run android`, `vitals run ios` nebo `vitals test`, čitelné chyby buildu s radou a správa daemonů a cache. Gradle nenahrazuje, jen ho obaluje.

Vitals doplňuje [KDoctor](https://github.com/Kotlin/kdoctor): KDoctor kontroluje stroj, Vitals kontroluje projekt.

## Stav

Projekt je ve fázi návrhu, kód zatím neexistuje. Podrobný plán funkcí, architektury a MVP je v [docs/PLAN.md](docs/PLAN.md).

## Platformy

Windows a macOS. Spouštění na iOS simulátoru a kontroly vyžadující Xcode fungují jen na macOS.
