# Configuration

The agent keeps its settings in one file, `config.toml`. You can change them three ways:

- the **panel** (tray icon → Abrir panel),
- the **API** (`PUT /config`, see [API reference](api.md#put-config)),
- **by hand**, then tray icon → Recargar configuración.

Saving from the panel or the API rewrites the file, so comments in it are lost.
`config.toml.example` in the same folder is a commented copy of every field that is never
overwritten.

## Where the file is

The first one that exists wins:

1. `config.toml` next to the binary
2. `~/.config/nubit-hardware-agent/config.toml` (Linux, macOS)
   or `%APPDATA%\nubit-hardware-agent\config.toml` (Windows)
3. The same paths under the older names `efact-hardware-agent` and `efact-printer-agent`

With no file, the agent runs on defaults and creates (2) the first time something is saved.
A file that cannot be parsed is copied to `config.toml.invalid` and the agent runs on
defaults; the reason is in the log.

## Fields

### Agent

| Key | Default | Meaning |
|-----|---------|---------|
| `port` | `8765` | HTTP port on `127.0.0.1`. Needs a restart |
| `tray_icon` | `"auto"` | `auto`, `color`, `dark` or `light`. Needs a restart |
| `panel_theme` | `"auto"` | Panel colors: `auto` (follow the system), `dark` or `light`. Set by the theme button in the panel |
| `auto_update` | `"auto"` | New versions: `auto` installs them when the agent is not in use, `notify` only shows them in the panel, `off` never looks. See [Updates](#updates). Set in the panel or the file, never through `PUT /config` |
| `allowed_origins` | `[]` | Web origins that may call the API, e.g. `["https://app.example.com"]`. Empty allows any site. Set in the panel (Agente → Seguridad) or in the file, never through `PUT /config` |

An origin is scheme, host and port exactly as the browser shows them, without a path:
`https://app.example.com`, `http://localhost:5173`. `https://*.example.com` allows every
subdomain of `example.com` (at any depth, same scheme and port) but not `example.com`
itself; list that one too if you need it. The `*` is only accepted as the first label. Requests without an `Origin` header
(`curl`, native programs on the machine) are not affected.

### Printer (top level of the file)

| Key | Default | Meaning |
|-----|---------|---------|
| `prefer_system_backend` | `false` | `false`: try USB HID first, then the OS spooler. `true`: the reverse |
| `system_printer_name` | not set | Spooler printer to use. Not set means the OS default printer |
| `usb_vendor_id` | not set | Hex, e.g. `"04b8"`. Limits USB detection to this vendor |
| `usb_product_id` | not set | Hex. With `usb_vendor_id`, opens exactly that device |
| `chunk_size` | `4096` | Bytes per USB write |

Without `usb_vendor_id`, the agent picks the first USB HID device from a vendor it knows:
Epson, Star Micronics, Bixolon, Citizen, Custom/Sewoo, Rongta and Xprinter.

### Extra printers (`[[printers]]` tables)

For a second or third printer (labels, kitchen). A job reaches one with
`POST /print?printer=<name>`; jobs that name none use the printer above. Up to 16.

| Key | Meaning |
|-----|---------|
| `name` | What the app asks for: letters, digits, `-` and `_`, up to 32. Stored in lowercase |
| `system_printer_name` | The printer's name in the OS spooler. Required; there is no fallback |

```toml
[[printers]]
name = "etiquetas"
system_printer_name = "ZDesigner ZD220"
```

These tables go at the end of the file, after `[scale]`.

### Scale (`[scale]` table)

| Key | Default | Meaning |
|-----|---------|---------|
| `enabled` | `false` | Open the serial port and read weight |
| `serial_port` | not set | `COM3`, `/dev/ttyUSB0`, `/dev/cu.usbserial-1410`… |
| `protocol` | `"generic"` | See [scales](scales.md#protocols) |
| `baud_rate` | `9600` | |
| `data_bits` | `8` | 5 to 8 |
| `parity` | `"none"` | `none`, `odd` or `even` |
| `stop_bits` | `1` | 1 or 2 |
| `stable_reads` | `3` | Equal readings in a row before `stable` is `true` |
| `stable_window_ms` | `200` | Minimum time the weight must hold before equal readings count |
| `max_age_ms` | `3000` | A reading older than this is no longer reported. `0` keeps the last one forever, for scales that only transmit when a key is pressed |

## Updates

The agent looks for a new version 15 seconds after it starts and every 6 hours.

- It downloads `update.json` from the latest GitHub release and checks its signature
  against a key built into the agent. A release that is not signed by Nubit Labs, or a
  download that was altered, is refused. Pre-releases are never installed.
- With `auto_update = "auto"` it downloads the new binary, checks its hash, runs it once
  with `--version`, and installs it when there has been no print or weight request for
  10 minutes (or none since the agent started). The agent restarts, which takes a few
  seconds; the configuration is kept.
- With `"notify"` nothing is downloaded: the panel (Agente → Actualizaciones) shows the
  new version and an **Instalar ahora** button. `"off"` makes no network requests.
- The agent must be able to write to the folder it runs from. That is the case on
  Windows. On Linux and macOS a copy installed in `/usr/local/bin` with `sudo` cannot
  replace itself: the panel says so, and the update is done by running the installer again.

Self-update exists since 0.6.1; earlier versions are updated with the installer.

## Example

```toml
port = 8765
prefer_system_backend = true
system_printer_name = "POS_D_BASIC_230"

[scale]
enabled = true
serial_port = "COM3"
protocol = "excell"
baud_rate = 9600
```

## Logs

One file, `agent.log`. At 5 MB it is renamed to `agent.log.1` (replacing the previous
one) and a new file is started:

| OS | Folder |
|----|--------|
| macOS | `~/Library/Logs/nubit-hardware-agent/` |
| Linux | `~/.local/share/nubit-hardware-agent/` |
| Windows | `%LOCALAPPDATA%\nubit-hardware-agent\` |

Set the `RUST_LOG` environment variable to change the detail, for example
`RUST_LOG=nubit_hardware_agent=debug`.
