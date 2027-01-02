<p align="center"><img src=".github/readme/banner.pl.svg" alt="eos-pkgutils: Menedżer pakietów E-OS" width="100%"></p>

![fork of: redox-os/pkgutils](.github/readme/fork.svg) ![license: MIT](.github/readme/license.svg) ![branch: eos](.github/readme/branch.svg)

[**E-OS**](https://gitlab.com/E-ForgeDev/e-os) · [**Upstream**](https://gitlab.redox-os.org/redox-os/pkgutils) · [**English**](README.md)

Polecenie `pkg` i jego biblioteka: instalacja, usuwanie, aktualizacja, wyszukiwanie.

## Miejsce w systemie

```text
eos-pkg-* → eos-pkgutils → eos-pkgar
```

## Co zmieniliśmy i dlaczego

| Obszar | Zmiana | Po co |
|---|---|---|
| Podpisany spis | Spis pakietów musi mieć poprawny podpis, a każdy plik musi się z nim zgadzać | Podmieniony serwer lub plik zostaje odrzucony |
| Aktualność | Przeterminowany lub starszy spis zostaje odrzucony | Nikt nie podsunie starych pakietów ze znanymi lukami |
| Przerwanie | Przerwaną aktualizację można dokończyć lub cofnąć | Zanik prądu nie zostawia połowy programu |
| Pobieranie | Katalog pobierania nie jest już wspólny z innymi osobami | Nikt nie podłoży tam pliku |

To najważniejsze zmiany. Wszystko, co dodaliśmy, jest w [historii gałęzi `eos`](https://gitlab.com/E-ForgeDev/eos-pkgutils/-/commits/eos).

## Budowa

Buduje je główne repozytorium jako część systemu, według [`recipes/core/pkgutils/recipe.toml`](https://gitlab.com/E-ForgeDev/e-os/-/blob/main/recipes/core/pkgutils/recipe.toml):

```sh
git clone https://gitlab.com/E-ForgeDev/e-os.git && cd e-os
bash scripts/eos-build.sh x86_64
```

## Testy

```sh
cargo test -p redox-pkg --features indicatif -- --nocapture --test-threads=1
```

---

[Zgłoś lukę w zabezpieczeniach](https://gitlab.com/E-ForgeDev/e-os/-/blob/main/SECURITY.md) · MIT, jak upstream · Rozwijane na GitLabie, kopia na GitHubie
