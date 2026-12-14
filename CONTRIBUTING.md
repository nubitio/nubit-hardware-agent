# Contributing

Issues and pull requests are welcome, especially reports from real hardware: a printer or
scale model that works, one that does not, or a scale frame the parsers get wrong.

## Build and run

```bash
cargo run            # tray icon + API on 127.0.0.1:8765
cargo run -- --panel # same, and open the panel
cargo test
cargo fmt
```

A recent stable Rust toolchain is enough on macOS and Windows. On Linux install
`libudev-dev libgtk-3-dev libayatana-appindicator3-dev libxdo-dev pkg-config`.

To try changes without touching your installed agent, put a `config.toml` with another
`port` next to the built binary (`target/debug/config.toml`); that file takes priority.

## Layout

| Path | What it holds |
|------|---------------|
| `src/main.rs` | HTTP server and the public API handlers |
| `src/panel/mod.rs` | The panel window: egui hosted in the tray's event loop, wgpu rendering |
| `src/panel/app.rs` | The panel's sections and what they do |
| `src/panel/theme.rs`, `src/panel/widgets.rs` | Nubit Labs colors, fonts, and the panel's controls |
| `src/logs.rs` | Incremental reading of the log file |
| `src/tray.rs` | Tray icon, menu, event loop, restart |
| `src/printer.rs`, `src/system_printer.rs` | USB HID and OS spooler printing |
| `src/scale/` | Serial reader (`manager.rs`) and frame parsers (`protocols.rs`) |
| `src/config.rs`, `src/config_store.rs`, `src/paths.rs` | Settings, their file, and where files live |
| `assets/` | Logos, icons and the Lexend typeface (SIL OFL), compiled into the binary |
| `docs/`, `examples/` | Documentation and integration examples |

## Ground rules

- **The public API is a contract.** Apps in production call it. Add fields and endpoints;
  do not rename or remove them, and keep the default port.
- **Panel-only actions stay out of the HTTP API.** Anything that reads logs, restarts the
  agent or touches the file system is done in-process by the panel, never through an
  endpoint a web page could call.
- **No network access.** The agent talks to local devices only.
- Keep the binary small and dependency-light; it runs on old point-of-sale machines.
- Add a test when you add a parser or fix a parsing bug. Use frames captured from the device.

## Common contributions

- **A scale protocol:** see [docs/scales.md](docs/scales.md#add-a-protocol).
- **A printer vendor for USB auto-detection:** add its USB vendor ID to `KNOWN_VENDOR_IDS`
  in `src/printer.rs`, with the brand in a comment.
- **Documentation:** if an API response changes, update `docs/api.md` in the same change.

## Releases

Releases are semantic and nobody tags or bumps `Cargo.toml` by hand. When CI passes on `main`, the
Conventional Commits since the last tag decide the version (`feat` → minor, `fix`/`perf`/`revert` → patch, `!` →
major, minor while 0.x; docs, chore, ci, test, refactor alone release nothing). CI creates the tag `vX.Y.Z` and runs
the release workflow on it, which sets that version in `Cargo.toml`, builds the binaries for Linux, macOS and Windows
and publishes a GitHub release. Forcing a version: Actions → CI → Run workflow on `main` with `version`. The install scripts download the assets of the latest release, so asset
names in `.github/workflows/release.yml` and in `install.sh` / `install.ps1` must match.

### Update signing key

Running agents install a release only if `update.json` is signed with the project's
Ed25519 key. The release workflow signs it with the `UPDATE_SIGNING_KEY` repository secret
(a PEM private key); the public half is `TRUSTED_KEYS` in `src/update.rs`.

- Keep a copy of the private key outside GitHub: secrets cannot be read back, and without
  the key no installed agent accepts a new release.
- To replace the key, add the new public key to `TRUSTED_KEYS`, publish that release
  signed with the old key, and only then switch the secret. Remove the old public key a
  few releases later.
- To check a release by hand:
  `openssl pkeyutl -verify -pubin -inkey pub.pem -rawin -in update.json -sigfile update.json.sig`

