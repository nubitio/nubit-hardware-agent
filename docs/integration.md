# Integration guide

How to print receipts and read a scale from a web app through the agent. For every
endpoint and field, see the [API reference](api.md).

## How it fits together

Your app runs in the browser. The agent runs on the same computer and owns the devices.
The page talks to it with `fetch`:

```
browser tab (https://your-app.example)
        │  fetch("http://127.0.0.1:8765/print")
        ▼
nubit-hardware-agent ──► USB printer / OS spooler
        │
        └──────────────► RS-232 scale
```

Nothing goes through your server, so it works the same for a hosted app and for one on
the local network. Each computer that has devices needs its own agent.

## 1. Check that the agent is there

```js
const AGENT = 'http://127.0.0.1:8765';

async function agentHealth() {
  try {
    const res = await fetch(`${AGENT}/health`, { signal: AbortSignal.timeout(1500) });
    return res.ok ? await res.json() : null;
  } catch {
    return null; // not installed, not running, or blocked by the browser
  }
}
```

When this returns `null`, show the user how to install the agent instead of failing at
print time. A short timeout matters: a closed port fails fast, but a firewall can make the
request hang.

Use `127.0.0.1`, not `localhost`. On some systems `localhost` resolves to IPv6 first and
reaches whatever else is mapped to that port (a Docker container, a dev server).

## 2. Print

`POST /print` takes raw ESC/POS bytes. The agent does not render HTML, PDF or images: your
app builds the bytes, with a library such as
[`esc-pos-encoder`](https://www.npmjs.com/package/esc-pos-encoder) or by hand.

```js
function receiptBytes(lines) {
  const ESC = 0x1b, GS = 0x1d;
  const text = (s) => [...new TextEncoder().encode(s)];
  return new Uint8Array([
    ESC, 0x40,                 // reset
    ESC, 0x61, 0x01,           // centre
    ...text('MY STORE\n\n'),
    ESC, 0x61, 0x00,           // left
    ...lines.flatMap((line) => text(line + '\n')),
    ...text('\n\n\n'),
    GS, 0x56, 0x42, 0x00,      // feed and cut
  ]);
}

async function print(bytes) {
  const res = await fetch(`${AGENT}/print`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/octet-stream' },
    body: bytes,
  });
  if (!res.ok) {
    const { error } = await res.json().catch(() => ({ error: `HTTP ${res.status}` }));
    throw new Error(error);
  }
}

await print(receiptBytes(['2 x Coffee        7.00', 'TOTAL             7.00']));
```

Things that catch people out:

- **Accents and ñ.** `TextEncoder` produces UTF-8, and most thermal printers expect a
  single-byte code page (CP437, CP850, CP858…). Select the code page with `ESC t n` and
  encode the text for it, or let an ESC/POS library do it.
- **Cash drawer.** It is one more ESC/POS command in the same job: `ESC p 0 25 250`
  (`0x1b 0x70 0x00 0x19 0xfa`).
- **Success is not proof of paper.** Through the OS spooler, `204` means the job was
  queued. A printer that is off shows up in the spooler, not in the response.
- **Size.** A job can be up to 2 MB, enough for receipts with a raster logo.

## 3. Read the scale

The agent reads the scale all the time and keeps the last value. Ask for it when you need it:

```js
async function readWeight() {
  const res = await fetch(`${AGENT}/scale/weight`);
  if (res.status === 503) throw new Error('The scale is turned off in the agent');
  return res.json(); // { kg, stable, connected, raw, updated_at_ms, … }
}
```

A point of sale usually wants the weight once it has settled:

```js
async function stableWeight({ timeoutMs = 8000, intervalMs = 250 } = {}) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const reading = await readWeight();
    const fresh = Date.now() - reading.updated_at_ms < 2000;
    if (reading.kg != null && reading.stable && fresh) return reading.kg;
    await new Promise((resolve) => setTimeout(resolve, intervalMs));
  }
  throw new Error('The weight did not settle. Is there something on the scale?');
}
```

For a live display, poll every 200–500 ms while the screen is visible and stop when it is
not. `kg` is `null` until the first frame is parsed; show a dash, not zero.

## 4. Let users configure devices from your app

Optional. The agent has its own panel, so you can simply point users to it. If you prefer
a settings screen inside your app, build it on these calls:

```js
const { printers } = await (await fetch(`${AGENT}/printers`)).json();
const { ports } = await (await fetch(`${AGENT}/scale/ports`)).json();
const { config } = await (await fetch(`${AGENT}/config`)).json();

await fetch(`${AGENT}/config`, {
  method: 'PUT',
  headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({
    printer: { prefer_system_backend: true, system_printer_name: printers[0] },
    scale: { ...config.scale, enabled: true, serial_port: ports[0].name },
  }),
});
```

Send the whole `scale` object: fields you leave out go back to their defaults
([details](api.md#put-config)).

## Browser rules that affect you

**HTTPS pages calling `http://127.0.0.1`.** Browsers treat loopback as a secure origin, so
this is not blocked as mixed content in Chrome, Edge and Firefox. Safari has been stricter
here; test it if your users are on Safari.

**Private Network Access (Chromium).** A public site calling a loopback address triggers a
preflight with `Access-Control-Request-Private-Network`. The agent answers it. Newer
Chrome versions may also ask the user for permission to reach devices on the local
network the first time; if they decline, requests fail as if the agent were not running.

**Your Content-Security-Policy.** If your app sends a CSP, allow the agent:
`connect-src 'self' http://127.0.0.1:8765`.

**Ad blockers and privacy extensions** sometimes block requests to loopback. If
`/health` fails only for one user, try a private window with extensions off.

## A ready-made client

[`examples/hardware-agent.js`](../examples/hardware-agent.js) wraps the calls above in a
small dependency-free module you can copy into your project, and
[`examples/demo.html`](../examples/demo.html) is a page you can open from disk to try the
agent without writing code.

## Other languages

It is plain HTTP on loopback, so anything on the same machine can use it:

```bash
curl http://127.0.0.1:8765/scale/weight
printf '\x1b@Hello\n\n\n\x1dVB\x00' | curl -X POST --data-binary @- \
  -H 'Content-Type: application/octet-stream' http://127.0.0.1:8765/print
```

A server-side app can only call it if it runs on the computer that has the devices.
