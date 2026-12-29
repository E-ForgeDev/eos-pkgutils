# Changelog

Changes E-OS makes on top of upstream pkgutils.

## Unreleased

- `pkg update` replaces changed files; before, it only recorded the new version.
- `packages.toml` is written in one step, and an empty or damaged list is an error.
- Package descriptions come from `catalog.toml`, bound to the signed index.
- `pkg` refuses to work without a pinned key and refuses older package versions.
- Stalled downloads end with an error, broken ones are resumed.
- `pkg` exits with a non-zero code on failure.
