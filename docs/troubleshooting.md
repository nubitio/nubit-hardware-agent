# Troubleshooting

Start with the panel: **Registros** shows what the agent is doing, and **Resumen** shows
what it thinks is connected. From a terminal:

```bash
curl http://127.0.0.1:8765/health
```

## The app says the agent is not running

- **No tray icon.** Run `nubit-hardware-agent` from a terminal, or run the installer
  again. On Linux, `systemctl --user status nubit-hardware-agent` shows why it stopped.
- **`curl` works but the app does not.** The browser is blocking the call. Check the
  browser console: a Content-Security-Policy error means the app must allow
  `http://127.0.0.1:8765` in `connect-src`; a permission prompt for local network access
  must be accepted; extensions that block local requests must be off for the site.
- **`curl` returns something that is not the agent** (an HTML page, a 404). Another
  program uses port 8765. The tray menu and the panel show "API detenida: El puerto 8765
  está ocupado por otro programa". Stop the other program or change `port` in the agent
  and in the app.
- **The agent closes right after starting.** It is already running: a second copy sees
  the first one on the port and exits.

## Nothing prints

1. Panel → Impresora → **Imprimir prueba**. The message says where it failed.
2. "No USB thermal printer found": the printer is not a USB HID device from a known
   vendor. Install it in the OS and choose **Cola del sistema**, or set its Vendor ID and
   Product ID.
3. The test succeeds but no paper comes out: the job is in the OS print queue. Open the
   queue; the printer is offline, paused, or the wrong one is selected.
4. Garbage or a very long blank ticket: the OS driver is rewriting the job. Use a
   "Generic / Text Only" (Windows) or raw queue for that printer.
5. Wrong accents: the app must encode text for the printer's code page
   ([integration guide](integration.md#2-print)).

## The scale shows no weight

See [the raw-frame table](scales.md#diagnose-with-the-raw-frame).

## A setting does not apply

- Edited `config.toml` by hand: tray icon → Recargar configuración.
- Changed `port` or `tray_icon`: tray icon → Reiniciar agente.
- Settings went back to defaults after editing by hand: the file had a syntax error. The
  log says where, and your version is kept next to it as `config.toml.invalid`.
- The panel shows the path of the file in use (Agente → Archivos). A `config.toml` next
  to the binary takes priority over the one in the user folder.

## Report a problem

Open an issue with the agent version, the OS, the device model, and the relevant lines
from `agent.log` (panel → Registros → Copiar). For scales, include a few raw frames.
