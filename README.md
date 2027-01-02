<p align="center"><img src=".github/readme/banner.svg" alt="eos-pkgutils: The package manager of E-OS" width="100%"></p>

![fork of: redox-os/pkgutils](.github/readme/fork.svg) ![license: MIT](.github/readme/license.svg) ![branch: eos](.github/readme/branch.svg)

[**E-OS**](https://gitlab.com/E-ForgeDev/e-os) · [**Upstream**](https://gitlab.redox-os.org/redox-os/pkgutils) · [**Polski**](README.pl.md)

The `pkg` command and its library: install, remove, update, search.

## Place in the system

```text
eos-pkg-* → eos-pkgutils → eos-pkgar
```

## What we changed and why

| Area | Change | Why |
|---|---|---|
| Signed index | The list of packages must carry a valid signature, and each file must match it | A swapped server or file is refused |
| Freshness | An expired or older list is refused | Nobody can feed you old packages with known holes |
| Interruption | An interrupted update can be finished or undone | A power cut does not leave half a program |
| Downloads | The download folder is no longer shared with other users | Nobody can slip a file in |

These are the main ones. Everything we added is in the [history of `eos`](https://gitlab.com/E-ForgeDev/eos-pkgutils/-/commits/eos).

## Build

The main repository builds it as part of the system, from [`recipes/core/pkgutils/recipe.toml`](https://gitlab.com/E-ForgeDev/e-os/-/blob/main/recipes/core/pkgutils/recipe.toml):

```sh
git clone https://gitlab.com/E-ForgeDev/e-os.git && cd e-os
bash scripts/eos-build.sh x86_64
```

## Test

```sh
cargo test -p redox-pkg --features indicatif -- --nocapture --test-threads=1
```

---

[Report a vulnerability](https://gitlab.com/E-ForgeDev/e-os/-/blob/main/SECURITY.md) · MIT, as upstream · Developed on GitLab, copied to GitHub
