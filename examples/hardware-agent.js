// Minimal client for nubit-hardware-agent. No dependencies; copy it into your project.
// Works in browsers and in Node 18+. API reference: ../docs/api.md

export class HardwareAgentError extends Error {
  constructor(message, status) {
    super(message);
    this.name = 'HardwareAgentError';
    /** HTTP status, or 0 when the agent could not be reached. */
    this.status = status;
  }
}

export class HardwareAgent {
  /** @param {string} [baseUrl] Use 127.0.0.1 rather than localhost. */
  constructor(baseUrl = 'http://127.0.0.1:8765') {
    this.baseUrl = baseUrl.replace(/\/$/, '');
  }

  async #request(path, { method = 'GET', json, bytes, timeoutMs = 5000 } = {}) {
    const init = { method, headers: {}, signal: AbortSignal.timeout(timeoutMs) };
    if (json !== undefined) {
      init.headers['Content-Type'] = 'application/json';
      init.body = JSON.stringify(json);
    }
    if (bytes !== undefined) {
      init.headers['Content-Type'] = 'application/octet-stream';
      init.body = bytes;
    }

    let res;
    try {
      res = await fetch(this.baseUrl + path, init);
    } catch {
      throw new HardwareAgentError('The hardware agent is not reachable on this computer.', 0);
    }

    const text = await res.text();
    let data = null;
    try { data = text ? JSON.parse(text) : null; } catch { /* plain-text error */ }
    if (!res.ok) {
      throw new HardwareAgentError((data && data.error) || text || `HTTP ${res.status}`, res.status);
    }
    return data;
  }

  /** Health document, or null when the agent is not running or is blocked. */
  async health() {
    try {
      return await this.#request('/health', { timeoutMs: 1500 });
    } catch {
      return null;
    }
  }

  /** @returns {Promise<string[]>} USB HID entries end in "(VID:xxxx PID:xxxx)". */
  async printers() {
    return (await this.#request('/printers', { timeoutMs: 15000 })).printers;
  }

  /** Sends raw ESC/POS bytes. @param {Uint8Array} bytes */
  async print(bytes) {
    await this.#request('/print', { method: 'POST', bytes, timeoutMs: 20000 });
  }

  /** Latest reading. `kg` is null until the scale has sent a frame the agent can parse. */
  async weight() {
    return this.#request('/scale/weight');
  }

  /** Resolves with kilograms once the reading is stable and recent. */
  async stableWeight({ timeoutMs = 8000, intervalMs = 250, maxAgeMs = 2000 } = {}) {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      const reading = await this.weight();
      const fresh = Date.now() - reading.updated_at_ms < maxAgeMs;
      if (reading.kg != null && reading.stable && fresh) return reading.kg;
      await new Promise((resolve) => setTimeout(resolve, intervalMs));
    }
    throw new HardwareAgentError('The weight did not settle in time.', 0);
  }

  scaleStatus() {
    return this.#request('/scale/status');
  }

  async serialPorts() {
    return (await this.#request('/scale/ports')).ports;
  }

  async scaleProtocols() {
    return (await this.#request('/scale/protocols')).protocols;
  }

  /** Current configuration. Printer fields are at the top level of the object. */
  async config() {
    return (await this.#request('/config')).config;
  }

  /** Changes printer fields; only the ones given. */
  async setPrinter(printer) {
    return (await this.#request('/config', { method: 'PUT', json: { printer } })).config;
  }

  /** Changes scale fields. Reads the current ones first, because the API replaces the whole object. */
  async setScale(changes) {
    const { scale } = await this.config();
    const json = { scale: { ...scale, ...changes } };
    return (await this.#request('/config', { method: 'PUT', json })).config;
  }
}
