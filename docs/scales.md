# Scales

The agent reads RS-232 scales that send their weight continuously as text lines. USB
scales work when they appear as a serial port (most do, through a USB-serial adapter or a
built-in one).

## Set one up

1. Connect the scale and find its port: panel → Balanza → Puerto serie, or
   `GET /scale/ports`. Typical names: `COM3` (Windows), `/dev/ttyUSB0` (Linux),
   `/dev/cu.usbserial-1410` (macOS).
2. Put the scale in **continuous output** mode. Many ship in "print on key press" mode;
   the scale's manual has the setting.
3. Match the serial parameters the scale uses. `9600 8N1` is the most common.
4. Turn it on (panel → Leer la balanza) and watch the live reading.

On Linux the user needs access to the port: `sudo usermod -aG dialout $USER`, then log
out and in.

## Protocols

A protocol is the parser for the lines the scale sends. Start with `generic`; pick a
specific one when the generic parser reads the wrong number.

| ID | Hardware | What it expects |
|----|----------|-----------------|
| `generic` | Anything line-based | The number followed by a unit (`kg`, `g`, `lb`, `oz`); without a unit, the first number with decimals, read as kg |
| `excell` | Excell | Continuous ASCII stream |
| `cas` | CAS CI / LP / ER | `WGT:` and `WT` prefixed lines |
| `toledo` | Mettler Toledo Prix, PS, Tiger | Line with weight and unit. Not verified on a real unit |
| `toledo_stx` | Toledo | Frames between STX and ETX with the weight as text. Not verified on a real unit |
| `dibal` | Dibal G / M / L | Fixed-width weight |
| `kretz` | Kretz ARS / eKO | Numeric stream |
| `avery` | Avery Berkel FX / XI | Continuous stream with separators |
| `rahul` | Low-cost fixed-width scales | `+00000.000kg` and similar |

Every specific protocol falls back to the generic parser when its own format does not
match. Weights in grams, pounds or ounces are converted to kilograms.

The agent only listens: the scale must be set to send its weight continuously. Scales
that answer only when asked (MT-SICS, Magellan / Datalogic scanner-scales) are not
supported. `mettler_sics` and `magellan` were listed until 0.5.3; a configuration that
names them is read as `generic`.

## Stable weight

`stable` in `GET /scale/weight` becomes `true` when the same weight (within 1 g) has been
received `stable_reads` times and has held for at least `stable_window_ms`. Raise
`stable_reads` on a scale that flickers; lower it for a faster response.

## Diagnose with the raw frame

The panel (Balanza) and the `raw` field of `GET /scale/weight` show the last line received.

| What you see | Likely cause |
|--------------|--------------|
| No frame at all | Wrong port, cable, or the scale is not in continuous mode |
| Unreadable characters | Wrong speed or parity. Try 4800 and 2400, then 7 data bits with even parity |
| A readable line but no weight | The format needs a specific protocol. Open an issue with the raw line |
| A weight that is 10× or 1000× off | The scale sends grams without a unit, or a fixed-width format: try `rahul` or the vendor protocol |
| "Access is denied" / "Permission denied" | Another program has the port open, or (Linux) the user is not in `dialout` |

## Add a protocol

Parsers live in [`src/scale/protocols.rs`](../src/scale/protocols.rs). To add one:

1. Add an entry to `SUPPORTED_PROTOCOLS` and a variant to `ScaleProtocol`.
2. Map its ID in `parse_id` and call your parser from `parse_line`.
3. Write the parser as a function from one line to `Option<ParsedWeight>`.
4. Add tests with real lines captured from the scale; the `raw` field is the easiest way
   to capture them.

A pull request with a few raw lines from real hardware is enough for us to help with the
parser.
