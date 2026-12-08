# nubit-hardware-agent

A small local agent that lets web apps use hardware the browser cannot reach on its own:

- **Thermal printers** — ESC/POS over USB HID or the OS print spooler
- **Label and extra printers** — several named printers per machine; ZPL, TSPL or any raw language
- **RS-232 scales** — continuous weight stream, with parsers for the common vendors

It runs in the system tray, listens on `127.0.0.1:8765` only, and comes with a panel to
watch its logs and change its settings. It is not tied to any product: any web POS, ERP or
kiosk app can call it. Built by [Nubit Labs](https://nubit.io), MIT licensed.

```
your web app  →  http://127.0.0.1:8765  →  nubit-hardware-agent  →  printer / serial port
```

## Install

### Linux / macOS

```bash
curl -fsSL https://raw.githubusercontent.com/nubitio/nubit-hardware-agent/main/install.sh | bash
```

### Windows (PowerShell)

```powershell
iwr -useb https://raw.githubusercontent.com/nubitio/nubit-hardware-agent/main/install.ps1 | iex
```

The installer downloads the binary, writes `config.toml`, copies `config.toml.example`
(a commented reference, never overwritten on save), and registers autostart. On macOS the
agent shows no Dock icon.

## Panel

Tray icon → **Abrir panel**.

| Section | What it does |
|---------|--------------|
| Resumen | Live weight, device status, recent activity |
| Impresora | Send order (USB first or spooler first), system printer, USB IDs, extra printers (labels, kitchen), test print |
| Balanza | Port, protocol, serial parameters, stability, live reading with the raw frame |
| Registros | Live log with level filter, search, follow and copy |
| Agente | HTTP port, tray icon, config and log folders, reload, restart |

The panel is a native window on Windows, macOS and Linux, drawn with
[egui](https://github.com/emilk/egui) on the GPU. It needs no browser and no webview
runtime, and it is part of the same binary. The window and the graphics device exist only
while the panel is open; closed, the agent is just the tray icon and the local API.

It follows the system's light or dark theme until you pick one with the button at the
bottom of the sidebar. Its interface is in Spanish.

## Use it from your app

```js
const AGENT = 'http://127.0.0.1:8765';

// Print a receipt (raw ESC/POS bytes)
await fetch(`${AGENT}/print`, {
  method: 'POST',
  headers: { 'Content-Type': 'application/octet-stream' },
  body: escposBytes, // Uint8Array
});

// Read the scale
const { kg, stable } = await (await fetch(`${AGENT}/scale/weight`)).json();
```

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/health` | Agent and service status |
| GET | `/printers` | USB HID and system printers |
| POST | `/print` | Raw bytes (`application/octet-stream`); `?printer=name` picks an extra printer |
| GET | `/scale/weight` | `{ kg, stable, raw, … }` |
| GET | `/scale/status` | Connection, protocol, last error |
| GET | `/scale/ports` | Serial ports |
| GET | `/scale/protocols` | Supported scale protocols |
| GET, PUT | `/config` | Read and change settings |

## Documentation

| | |
|---|---|
| [Integration guide](docs/integration.md) | Detecting the agent, printing, reading weight, browser rules (CORS, CSP, local network access) |
| [API reference](docs/api.md) | Every endpoint, with request and response examples and status codes |
| [Configuration](docs/configuration.md) | `config.toml` fields, file locations, logs |
| [Scales](docs/scales.md) | Setup, protocols, reading the raw frame, adding a protocol |
| [Troubleshooting](docs/troubleshooting.md) | Agent not found, nothing prints, no weight |
| [Examples](examples/) | A copy-paste JavaScript client and a demo page you can open from disk |
| [Contributing](CONTRIBUTING.md) | Build, code layout, ground rules, releases |

## Security

- The agent binds to `127.0.0.1` only. It is not reachable from other machines.
- By default the hardware API is open to any page running in a browser on the same
  machine, without authentication. That is what lets a hosted web app print, and it means
  any site the user visits could also send a print job, read the weight or change the
  device settings. Set `allowed_origins` to the addresses of your app to close that:
  requests from any other site get `403`. See [configuration](docs/configuration.md#agent).
- Requests whose `Host` is not `127.0.0.1`, `localhost` or `[::1]` are refused, so another
  domain cannot reach the agent by resolving to the loopback address.
- `PUT /config` applies the same validation as the panel.
- The agent updates itself only from releases whose manifest is signed with the project's
  Ed25519 key. See [Updates](docs/configuration.md#updates).
- The panel is a native window, not a web page. Reading the log, restarting the agent
  and opening folders are done inside the process and are not exposed over HTTP.

## Build

```bash
cargo build --release
# binary: target/release/nubit-hardware-agent
```

**Requirements:** a recent stable Rust toolchain. On Linux: `libudev-dev`, `libgtk-3-dev`,
`libayatana-appindicator3-dev`, `libxdo-dev`.

`nubit-hardware-agent --panel` opens the panel on start; `--panel=balanza` (or
`impresora`, `registros`, `agente`) opens it on that section. The panel needs a GPU driver
with Vulkan, Metal, DirectX 12 or OpenGL; if none is found the agent logs the error and
keeps running from the tray.

## Upgrading from efact-hardware-agent

This project was previously released as `efact-hardware-agent` (and before that,
`efact-printer-agent`). The HTTP API and the default port are unchanged, so existing
clients keep working.

- The installer stops and removes the old autostart entry and copies the old `config.toml`.
- Without the installer, old config locations are still read if no new one exists.

## License

The source code is [MIT](LICENSE) licensed.

Release archives include `THIRD-PARTY-NOTICES.html`, the licenses of the libraries and
fonts built into the binary. It is generated with
[`cargo-about`](https://github.com/EmbarkStudios/cargo-about) from `about.toml`.

The Nubit name, logo and isotype (`assets/brand`, `assets/tray`, the app icon) are
trademarks of Nubit Labs and are not covered by the MIT license. A fork that is
distributed must use its own name and artwork.
