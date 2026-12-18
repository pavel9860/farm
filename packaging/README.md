# Packaging templates

Templates only: nothing here is published, and every URL and checksum is a
placeholder. Fill them in from a tagged release whose artifacts were built
by `.github/workflows/release.yml`.

| Placeholder | Value |
|---|---|
| `{{VERSION}}` | release version without the `v`, e.g. `1.0.0` |
| `{{SOURCE_URL}}` | URL of the source tarball of the tag |
| `{{SOURCE_SHA256}}` | SHA-256 of that tarball |
| `{{WINDOWS_ZIP_URL}}` | URL of `farm-{{VERSION}}-x86_64-pc-windows-msvc.zip` |
| `{{WINDOWS_ZIP_SHA256}}` | its SHA-256 (the release workflow writes `.sha256` files) |
| `{{HOMEPAGE}}` | project home page |
| `{{LICENSE}}` | SPDX id of the license, once one is chosen |
| `{{PUBLISHER}}` | name shown as the publisher (winget) |

Files:

- `homebrew/farm.rb` — Homebrew formula that builds from source with cargo
  and installs the man page and completions. The name `farm` may already be
  taken in homebrew-core; check before submitting or use a tap.
- `scoop/farm.json` — Scoop manifest for the Windows zip, with `checkver`
  and `autoupdate` against GitHub releases.
- `winget/` — winget manifests (version, installer, default locale; schema
  1.6) for the Windows zip as a portable app. The identifier
  `FarmProject.Farm` is a placeholder too.
- Debian: `[package.metadata.deb]` in `tui/Cargo.toml`; build with
  `cargo build --release -p farm-tui && cargo deb -p farm-tui --no-build`.
  Its `maintainer` is a placeholder and there is no license field yet, so
  the generated `copyright` file says `License: UNLICENSED`. (Checked with
  cargo-deb 3.8.0: it builds `farm_1.0.0~rc.1-1_amd64.deb` with the binary,
  the man page, the three completions, README and CHANGELOG.)

Other channels: `cargo install --path tui` builds and installs the `farm`
binary from a checkout (the crates are marked `publish = false`, so not from
crates.io until that is decided). Generated documentation for packagers:
`doc/farm.1` (man page) and `doc/completions/` (`farm.bash`, `_farm` for
zsh, `farm.fish`); `farm --completions SHELL` prints the same scripts.

Building from a source archive without `.git`: set `FARM_BUILD_COMMIT` to
the commit hash so `farm --version` shows it.
