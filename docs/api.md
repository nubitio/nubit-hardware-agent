# HTTP API reference

Base URL: `http://127.0.0.1:8765` (the port is configurable, see [configuration](configuration.md)).

- The agent listens on the loopback interface only.
- Request and response bodies are JSON unless noted. Errors are `{ "error": "message" }`.
- Every response carries `Access-Control-Allow-Origin` and
  `Access-Control-Allow-Private-Network: true`. Preflight (`OPTIONS`) requests get `204`
  and allow `GET, PUT, POST, OPTIONS` with any header.
- There is no authentication. With `allowed_origins` empty (the default) any origin is
  accepted. With a list, a request from another origin gets `403`, and the allowed one is
  echoed in `Access-Control-Allow-Origin`. That `403` is readable by the page (since
  0.6.1), so an app can tell "this site is not allowed in the agent" from "the agent is
  not running": check the status of `GET /health`. See [Security](../README.md#security).
- A request whose `Host` header is not `127.0.0.1`, `localhost` or `[::1]` gets `403`.

| Method | Path | Purpose |
|--------|------|---------|
| GET | [`/health`](#get-health) | Is the agent running, and what is connected |
| GET | [`/printers`](#get-printers) | Printers the agent can see |
| POST | [`/print`](#post-print) | Send raw ESC/POS bytes to the printer |
| GET | [`/scale/weight`](#get-scaleweight) | Current weight |
| GET | [`/scale/status`](#get-scalestatus) | Scale connection state |
| GET | [`/scale/ports`](#get-scaleports) | Serial ports on the machine |
| GET | [`/scale/protocols`](#get-scaleprotocols) | Supported scale protocols |
| GET | [`/config`](#get-config) | Current configuration |
| PUT | [`/config`](#put-config) | Change configuration |

## GET /health

```json
{
  "status": "ok",
  "version": "0.5.0",
  "config_path": "/home/ana/.config/nubit-hardware-agent/config.toml",
  "services": {
    "printer": { "available": true },
    "scale": { "enabled": true, "connected": true, "protocol": "excell", "port": "/dev/ttyUSB0" }
  }
}
```

`services.printer.available` is always `true`: it means the print service is up, not that a
printer is plugged in. Use `GET /printers` to see devices.

## GET /printers

```json
{
  "printers": ["TM-T20III (VID:04B8 PID:0E28)", "POS_D_BASIC_230", "ZDesigner ZD220"],
  "named": [{ "name": "etiquetas", "system_printer_name": "ZDesigner ZD220" }]
}
```

`named` (since 0.6.2) lists the [extra printers](#extra-printers) a job can ask for by name.

`printers` is one list with two kinds of entries:

- **USB HID printers** end in `(VID:xxxx PID:xxxx)`. Only devices from known thermal
  printer vendors are listed, or from `usb_vendor_id` when it is set.
- **System printers** are the names the OS spooler knows (`lpstat -p` on Linux and macOS,
  `Get-Printer` on Windows). Virtual printers such as "Microsoft Print to PDF" are left out.

The system part of this call runs an OS command and can take a second on Windows. Call it
when the user opens a settings screen, not on every page load.

## POST /print

Sends the request body to the printer unchanged.

- `Content-Type: application/octet-stream`
- Body: the printer's own language (ESC/POS for receipts; ZPL, TSPL or EPL for labels),
  up to 2 MB. The agent does not read or convert it.
- `?printer=<name>` (optional, since 0.6.2): send the job to that
  [extra printer](#extra-printers) instead of the main one.

| Status | Meaning |
|--------|---------|
| `204` | The bytes were written to the printer, or accepted by the spooler |
| `400` | Empty body |
| `404` | `?printer=` names a printer that is not configured in the agent |
| `500` | No printer found, or the write failed. `error` has the reason |

Which printer receives the job:

1. With `prefer_system_backend = false` (default): the first matching USB HID printer; if
   there is none, the system spooler.
2. With `prefer_system_backend = true`: the system spooler; if it has no printer, USB HID.

The spooler target is `system_printer_name`, or the OS default printer when it is not set.
Jobs are sent raw (`lp -o raw` / `RAW` datatype), so the printer driver does not alter them.

`204` from the spooler path means the job was queued, not that paper came out.

### Extra printers

A till often has more than one printer: receipts, labels, a kitchen printer. The main
printer (the rules above) receives every job that names none. Each extra printer has a
short name and one spooler queue, set in the panel (Impresora → Impresoras adicionales),
in the file (`[[printers]]`) or through `PUT /config`:

```
POST /print?printer=etiquetas
```

- The name is matched without regard to case.
- A named job goes to that queue only. If the queue is missing the job fails; it never
  falls back to another printer, so a label cannot come out as a receipt.
- Extra printers use the OS spooler, not USB HID. Install the printer in the OS first
  (label printers usually need the vendor's driver or a raw queue).
- An agent older than 0.6.2 ignores `?printer=` and prints on the main printer. Check
  `version` in `GET /health`, or that `GET /printers` has `named`, before sending labels.

## GET /scale/weight

With a reading:

```json
{
  "kg": 1.285,
  "value": 1.285,
  "unit": "kg",
  "stable": true,
  "connected": true,
  "protocol": "excell",
  "port": "/dev/ttyUSB0",
  "raw": "ST,GS,+001.285kg",
  "updated_at_ms": 1796479483605
}
```

| Field | Notes |
|-------|-------|
| `kg` | Weight converted to kilograms. Use this one |
| `value`, `unit` | What the scale sent. `unit` is `kg`, `g`, `lb`, `oz` or `unknown` (treated as kg). The unit is the one written right after the number |
| `stable` | The same weight (±1 g) arrived `stable_reads` times in a row, and the scale does not flag the frame as unstable (`US,…`). An overload frame (`OL,…`) clears the reading |
| `raw` | The last line received, for diagnostics |
| `updated_at_ms` | Unix time in milliseconds of the last parsed line |

Scale enabled but no current weight: `200` with `kg`, `value` and `raw` set to `null`,
`stable: false`, `updated_at_ms: 0`, plus `last_error` when the port could not be opened.
This is the answer while the scale is still connecting, when its frames do not match the
protocol, and when the last frame is older than `max_age_ms` (3 seconds by default): a
scale that is switched off, unplugged or showing an overload stops being reported.

Scale disabled: `503` with `{ "error": "Scale integration is disabled in config.toml" }`.

The agent reads the serial port continuously in the background; this endpoint only returns
the latest value, so polling it every 200–500 ms is cheap. `updated_at_ms` tells how recent
the value is within the `max_age_ms` limit.

## GET /scale/status

```json
{ "enabled": true, "connected": false, "protocol": "excell", "port": "COM3",
  "last_error": "Scale reader error on COM3: Serial port error: Access is denied." }
```

## GET /scale/ports

```json
{ "ports": [ { "name": "/dev/ttyUSB0", "description": "USB Prolific USB-Serial (VID:067B PID:2303)" } ] }
```

`description` is a label to show next to the name, not a stable format. It never includes
the device serial number.

## GET /scale/protocols

```json
{ "protocols": [ { "id": "cas", "name": "CAS", "description": "CAS CI/LP/ER …", "default_baud_rate": 9600 } ] }
```

`name` and `description` are in Spanish. `id` is the value for `scale.protocol`.

## GET /config

```json
{
  "path": "/home/ana/.config/nubit-hardware-agent/config.toml",
  "config": {
    "port": 8765,
    "tray_icon": "auto",
    "panel_theme": "auto",
    "auto_update": "auto",
    "allowed_origins": [],
    "usb_vendor_id": null,
    "usb_product_id": null,
    "chunk_size": 4096,
    "system_printer_name": null,
    "prefer_system_backend": false,
    "scale": {
      "enabled": false, "serial_port": null, "protocol": "generic",
      "baud_rate": 9600, "data_bits": 8, "parity": "none", "stop_bits": 1,
      "stable_reads": 3, "stable_window_ms": 200, "max_age_ms": 3000
    }
  }
}
```

Printer fields sit at the top level of `config`. Field meanings are in
[configuration](configuration.md).

## PUT /config

Saves to `config.toml` and applies the change: the scale reconnects with the new
parameters, and the next print job uses the new printer settings.

```json
{
  "printer": { "prefer_system_backend": true, "system_printer_name": "POS_D_BASIC_230" },
  "scale": { "enabled": true, "serial_port": "COM3", "protocol": "excell", "baud_rate": 9600,
             "data_bits": 8, "parity": "none", "stop_bits": 1,
             "stable_reads": 3, "stable_window_ms": 200 }
}
```

All top-level keys are optional: `port`, `tray_icon`, `printer`, `scale`, `printers`.
`allowed_origins` and `auto_update` cannot be changed here.

The result is checked like the panel does (port range, known protocol, a serial port when
the scale is enabled…). A value that fails gets `400` with the reason in `error`, and
nothing is saved.

Two rules to know:

- **`printer` merges.** Only the fields you send change. Note the request nests printer
  fields under `printer`, while `GET /config` returns them at the top level. A printer
  field cannot be cleared back to "not set" through this endpoint; the panel can.
- **`printers` replaces.** The array you send becomes the whole list of
  [extra printers](#extra-printers): `[{ "name": "etiquetas", "system_printer_name": "…" }]`.
  Send `[]` to remove them all.
- **`scale` replaces.** The object you send becomes the whole scale configuration, and
  missing fields go back to their defaults. Read the current `scale` object, change what
  you need, and send it back complete.

A new `port` or `tray_icon` is saved but only takes effect when the agent restarts.

Response: `200` with `{ "ok": true, "path": "…", "config": { … }, "message": "…" }`.
A body that is not valid JSON for this shape gets a `4xx` with a plain-text reason.
