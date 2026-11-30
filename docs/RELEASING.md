# Vydávání verzí

## Jak se vydává

1. V `Cargo.toml` (`[workspace.package]`) zvedni `version` a přesuň položky z `## [Unreleased]` v `CHANGELOG.md` pod novou sekci `## [X.Y.Z]`.
2. Mergni to do `main`.
3. Workflow `Release` si všimne, že pro novou verzi ještě není tag, vytvoří `vX.Y.Z`, postaví binárky, vytvoří GitHub Release s textem z `CHANGELOG.md` a aktualizuje formuli v `HiIamTommy/homebrew-tap`.

Push na `main` bez změny verze nic nevydá (tag už existuje). Tag lze pushnout i ručně (`git tag v0.2.0 && git push origin v0.2.0`), musí ale sedět s `Cargo.toml`.
Tag s pomlčkou (`v0.2.0-rc.1`) se vydá jako pre-release a do Homebrew nejde.
Když workflow spadne, lze ho pustit znovu ručně (Actions → Release → Run workflow, zadat existující tag).

Číslování: dokud jsme pod 1.0, nová funkce zvedá minor (0.1 → 0.2), oprava patch (0.2.0 → 0.2.1).

## Binárky

| Platforma | Soubor |
|---|---|
| macOS Apple Silicon | `vitals-aarch64-apple-darwin.tar.gz` |
| macOS Intel | `vitals-x86_64-apple-darwin.tar.gz` |
| Linux x86_64 (statická, musl) | `vitals-x86_64-unknown-linux-musl.tar.gz` |
| Linux ARM64 (statická, musl) | `vitals-aarch64-unknown-linux-musl.tar.gz` |
| Windows x86_64 | `vitals-x86_64-pc-windows-msvc.zip` |

Ke každému archivu je `.sha256`.

## Homebrew tap (jednorázové nastavení)

1. Vytvoř **veřejný** repozitář `HiIamTommy/homebrew-tap` (stačí prázdný s README). Název musí začínat `homebrew-`.
2. Vytvoř fine-grained token: GitHub → Settings → Developer settings → Personal access tokens → Fine-grained tokens → Generate new token.
   Repository access: *Only select repositories* → `homebrew-tap`. Permissions: *Contents: Read and write*.
3. V `kmp-vitals` → Settings → Secrets and variables → Actions → New repository secret, název `HOMEBREW_TAP_TOKEN`, hodnota token z kroku 2.

Bez tokenu se release vydá normálně, jen se přeskočí aktualizace formule (ve workflow bude varování).
Pokud tap vznikne až po vydání, stačí workflow pustit ručně pro poslední tag.

Instalace pro uživatele:

```sh
brew install hiiamtommy/tap/vitals
```

Formule se generuje skriptem `packaging/render-formula.sh` a stahuje hotové binárky z GitHub Release, takže se u uživatele nic nekompiluje.
