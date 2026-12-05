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

## Fields

### Agent

| Key | Default | Meaning |
|-----|---------|---------|
| `port` | `8765` | HTTP port on `127.0.0.1`. Needs a restart |
| `tray_icon` | `"auto"` | `auto`, `color`, `dark` or `light`. Needs a restart |
| `panel_theme` | `"auto"` | Panel colors: `auto` (follow the system), `dark` or `light`. Set by the theme button in the panel |

### Printer (top level of the file)

| Key | Default | Meaning |
|-----|---------|---------|
| `prefer_system_backend` | `false` | `false`: try USB HID first, then the OS spooler. `true`: the reverse |
| `system_printer_name` | not set | Spooler printer to use. Not set means the OS default printer |
| `usb_vendor_id` | not set | Hex, e.g. `"04b8"`. Limits USB detection to this vendor |
| `usb_product_id` | not set | Hex. With `usb_vendor_id`, opens exactly that device |
| `usb_endpoint` | `1` | USB output endpoint |
| `chunk_size` | `4096` | Bytes per USB write |

Without `usb_vendor_id`, the agent picks the first USB HID device from a vendor it knows:
Epson, Star Micronics, Bixolon, Citizen, Custom/Sewoo, Rongta and Xprinter.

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

One file, `agent.log`:

| OS | Folder |
|----|--------|
| macOS | `~/Library/Logs/nubit-hardware-agent/` |
| Linux | `~/.local/share/nubit-hardware-agent/` |
| Windows | `%LOCALAPPDATA%\nubit-hardware-agent\` |

Set the `RUST_LOG` environment variable to change the detail, for example
`RUST_LOG=nubit_hardware_agent=debug`.
