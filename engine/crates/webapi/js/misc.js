(() => {
  "use strict";

  const I = globalThis.__anvil_i;
  const anvil = globalThis.__anvil;
  const define = I.define.bind(I);

  const enqueue =
    typeof globalThis.queueMicrotask === "function"
      ? (fn) => globalThis.queueMicrotask(fn)
      : (fn) => Promise.resolve().then(fn);

  function makeDOMException(message, name) {
    if (typeof globalThis.DOMException === "function") {
      try {
        return new globalThis.DOMException(message, name);
      } catch (_) {}
    }
    const err = new Error(message);
    err.name = name || "Error";
    return err;
  }

  function toUint8Array(data) {
    if (data instanceof Uint8Array) return data;
    if (ArrayBuffer.isView(data)) {
      return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    }
    if (
      data instanceof ArrayBuffer ||
      Object.prototype.toString.call(data) === "[object ArrayBuffer]"
    ) {
      return new Uint8Array(data);
    }
    if (Array.isArray(data)) {
      return Uint8Array.from(data);
    }
    throw new TypeError("Expected an ArrayBuffer or ArrayBufferView.");
  }

  function toFreshArrayBuffer(data) {
    const view = toUint8Array(data);
    const out = new ArrayBuffer(view.byteLength);
    new Uint8Array(out).set(view);
    return out;
  }

  function clonePayload(value, seen = new WeakMap()) {
    if (value === null || typeof value !== "object") return value;
    if (seen.has(value)) return seen.get(value);
    if (value instanceof Date) return new Date(value.getTime());
    if (value instanceof RegExp) return new RegExp(value.source, value.flags);
    if (value instanceof ArrayBuffer) {
      return value.slice(0);
    }
    if (ArrayBuffer.isView(value)) {
      const buf = value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength);
      if (value instanceof DataView) return new DataView(buf);
      return new value.constructor(buf);
    }
    if (value instanceof Map) {
      const out = new Map();
      seen.set(value, out);
      for (const [k, v] of value.entries()) {
        out.set(clonePayload(k, seen), clonePayload(v, seen));
      }
      return out;
    }
    if (value instanceof Set) {
      const out = new Set();
      seen.set(value, out);
      for (const v of value.values()) {
        out.add(clonePayload(v, seen));
      }
      return out;
    }
    if (Array.isArray(value)) {
      const out = new Array(value.length);
      seen.set(value, out);
      for (let i = 0; i < value.length; i++) {
        out[i] = clonePayload(value[i], seen);
      }
      return out;
    }
    const out = {};
    seen.set(value, out);
    const keys = Object.keys(value);
    for (let i = 0; i < keys.length; i++) {
      const k = keys[i];
      out[k] = clonePayload(value[k], seen);
    }
    return out;
  }

  // Export clone helper for window.js postMessage / history state
  I.clone = clonePayload;

  const BaseEventTarget =
    typeof globalThis.EventTarget === "function"
      ? globalThis.EventTarget
      : class FallbackEventTarget {
          constructor() {
            this._listeners = new Map();
          }
          addEventListener(type, fn) {
            if (typeof fn !== "function") return;
            let set = this._listeners.get(type);
            if (!set) {
              set = new Set();
              this._listeners.set(type, set);
            }
            set.add(fn);
          }
          removeEventListener(type, fn) {
            const set = this._listeners.get(type);
            if (set) set.delete(fn);
          }
          dispatchEvent(ev) {
            const set = this._listeners.get(ev.type);
            if (set) {
              for (const fn of Array.from(set)) {
                try {
                  fn.call(this, ev);
                } catch (e) {
                  I.reportError(e);
                }
              }
            }
            return !ev.defaultPrevented;
          }
        };

  const BaseEvent =
    typeof globalThis.Event === "function"
      ? globalThis.Event
      : class FallbackEvent {
          constructor(type, init) {
            this.type = String(type);
            this.bubbles = Boolean(init && init.bubbles);
            this.cancelable = Boolean(init && init.cancelable);
            this.defaultPrevented = false;
            this.target = null;
          }
          preventDefault() {
            if (this.cancelable) this.defaultPrevented = true;
          }
        };

  const BaseMessageEvent =
    typeof globalThis.MessageEvent === "function"
      ? globalThis.MessageEvent
      : class MessageEvent extends BaseEvent {
          constructor(type, init = {}) {
            super(type, init);
            this.data = init.data !== undefined ? init.data : null;
            this.origin = init.origin !== undefined ? String(init.origin) : "";
            this.lastEventId = init.lastEventId !== undefined ? String(init.lastEventId) : "";
            this.source = init.source !== undefined ? init.source : null;
            this.ports = init.ports ? Array.from(init.ports) : [];
          }
        };

  if (typeof globalThis.MessageEvent !== "function") {
    define("MessageEvent", BaseMessageEvent);
  }

  const BaseErrorEvent =
    typeof globalThis.ErrorEvent === "function"
      ? globalThis.ErrorEvent
      : class ErrorEvent extends BaseEvent {
          constructor(type, init = {}) {
            super(type, init);
            this.message = init.message !== undefined ? String(init.message) : "";
            this.filename = init.filename !== undefined ? String(init.filename) : "";
            this.lineno = init.lineno !== undefined ? Number(init.lineno) : 0;
            this.colno = init.colno !== undefined ? Number(init.colno) : 0;
            this.error = init.error !== undefined ? init.error : null;
          }
        };

  if (typeof globalThis.ErrorEvent !== "function") {
    define("ErrorEvent", BaseErrorEvent);
  }

  // --- TextEncoder & TextDecoder ---

  const ENCODING_LABELS = {
    "utf-8": "utf-8",
    utf8: "utf-8",
    "unicode-1-1-utf-8": "utf-8",
    "unicode11utf8": "utf-8",
    "unicode20utf8": "utf-8",
    "x-unicode20utf8": "utf-8",
    ascii: "windows-1252",
    "us-ascii": "windows-1252",
    "iso-8859-1": "windows-1252",
    latin1: "windows-1252",
    "windows-1252": "windows-1252",
    "utf-16": "utf-16le",
    "utf-16le": "utf-16le",
    "utf-16be": "utf-16be",
  };

  class TextEncoder {
    get encoding() {
      return "utf-8";
    }

    encode(input = "") {
      const res = anvil.text_encode(String(input));
      if (res instanceof Uint8Array) return res;
      if (res instanceof ArrayBuffer) return new Uint8Array(res);
      if (ArrayBuffer.isView(res)) {
        const out = new Uint8Array(res.byteLength);
        out.set(new Uint8Array(res.buffer, res.byteOffset, res.byteLength));
        return out;
      }
      return Uint8Array.from(res);
    }

    encodeInto(source, destination) {
      if (!(destination instanceof Uint8Array)) {
        throw new TypeError("destination must be a Uint8Array.");
      }
      const src = String(source);
      let read = 0;
      let written = 0;
      const destLen = destination.length;
      while (read < src.length) {
        const cp = src.codePointAt(read);
        const unitLen = cp > 0xffff ? 2 : 1;
        let byteLen;
        if (cp <= 0x7f) byteLen = 1;
        else if (cp <= 0x7ff) byteLen = 2;
        else if (cp <= 0xffff) byteLen = 3;
        else byteLen = 4;
        if (written + byteLen > destLen) break;
        if (byteLen === 1) {
          destination[written++] = cp;
        } else if (byteLen === 2) {
          destination[written++] = 0xc0 | (cp >> 6);
          destination[written++] = 0x80 | (cp & 0x3f);
        } else if (byteLen === 3) {
          destination[written++] = 0xe0 | (cp >> 12);
          destination[written++] = 0x80 | ((cp >> 6) & 0x3f);
          destination[written++] = 0x80 | (cp & 0x3f);
        } else {
          destination[written++] = 0xf0 | (cp >> 18);
          destination[written++] = 0x80 | ((cp >> 12) & 0x3f);
          destination[written++] = 0x80 | ((cp >> 6) & 0x3f);
          destination[written++] = 0x80 | (cp & 0x3f);
        }
        read += unitLen;
      }
      return { read, written };
    }
  }
  define("TextEncoder", TextEncoder);

  class TextDecoder {
    constructor(label = "utf-8", options = {}) {
      const key = String(label).trim().toLowerCase();
      const canonical = ENCODING_LABELS[key] || key;
      this._encoding = canonical;
      this._fatal = Boolean(options && options.fatal);
      this._ignoreBOM = Boolean(options && options.ignoreBOM);
    }

    get encoding() {
      return this._encoding;
    }

    get fatal() {
      return this._fatal;
    }

    get ignoreBOM() {
      return this._ignoreBOM;
    }

    decode(input /*, options */) {
      if (input === undefined || input === null) return "";
      const view = toUint8Array(input);
      const copy = new Uint8Array(view.byteLength);
      copy.set(view);
      const out = anvil.text_decode(copy, this._encoding, this._fatal);
      return String(out);
    }
  }
  define("TextDecoder", TextDecoder);

  // --- atob & btoa ---

  function atob(data) {
    if (arguments.length === 0) {
      throw new TypeError("Failed to execute 'atob': 1 argument required.");
    }
    return String(anvil.atob(String(data)));
  }

  function btoa(data) {
    if (arguments.length === 0) {
      throw new TypeError("Failed to execute 'btoa': 1 argument required.");
    }
    return String(anvil.btoa(String(data)));
  }

  Object.defineProperty(globalThis, "atob", { value: atob, writable: true, configurable: true, enumerable: true });
  Object.defineProperty(globalThis, "btoa", { value: btoa, writable: true, configurable: true, enumerable: true });

  // --- crypto ---

  const INT_TYPED_ARRAYS = [
    Int8Array,
    Uint8Array,
    Uint8ClampedArray,
    Int16Array,
    Uint16Array,
    Int32Array,
    Uint32Array,
    typeof BigInt64Array === "function" ? BigInt64Array : null,
    typeof BigUint64Array === "function" ? BigUint64Array : null,
  ].filter(Boolean);

  function isIntTypedArray(v) {
    for (let i = 0; i < INT_TYPED_ARRAYS.length; i++) {
      if (v instanceof INT_TYPED_ARRAYS[i]) return true;
    }
    return false;
  }

  const HEX = Array.from({ length: 256 }, (_, i) => i.toString(16).padStart(2, "0"));

  class SubtleCrypto {
    digest(algorithm, data) {
      return Promise.resolve().then(() => {
        const algName =
          typeof algorithm === "string"
            ? algorithm
            : algorithm && typeof algorithm === "object" && algorithm.name
            ? String(algorithm.name)
            : "";
        if (!algName) {
          throw new TypeError("Invalid digest algorithm.");
        }
        const bytes = toUint8Array(data);
        const copy = new Uint8Array(bytes.byteLength);
        copy.set(bytes);
        const out = anvil.digest(algName, copy);
        return toFreshArrayBuffer(out);
      });
    }
  }
  define("SubtleCrypto", SubtleCrypto);

  const subtleInstance = new SubtleCrypto();

  class Crypto {
    get subtle() {
      return subtleInstance;
    }

    getRandomValues(typedArray) {
      if (!isIntTypedArray(typedArray)) {
        throw new TypeError("Failed to execute 'getRandomValues' on 'Crypto': parameter 1 is not an integer TypedArray.");
      }
      if (typedArray.byteLength > 65536) {
        throw makeDOMException(
          `Requested ${typedArray.byteLength} bytes exceeds quota of 65536.`,
          "QuotaExceededError"
        );
      }
      if (typedArray.byteLength === 0) return typedArray;
      const rand = toUint8Array(anvil.random_bytes(typedArray.byteLength));
      new Uint8Array(typedArray.buffer, typedArray.byteOffset, typedArray.byteLength).set(
        rand.subarray(0, typedArray.byteLength)
      );
      return typedArray;
    }

    randomUUID() {
      const b = toUint8Array(anvil.random_bytes(16));
      b[6] = (b[6] & 0x0f) | 0x40;
      b[8] = (b[8] & 0x3f) | 0x80;
      return (
        HEX[b[0]] + HEX[b[1]] + HEX[b[2]] + HEX[b[3]] + "-" +
        HEX[b[4]] + HEX[b[5]] + "-" +
        HEX[b[6]] + HEX[b[7]] + "-" +
        HEX[b[8]] + HEX[b[9]] + "-" +
        HEX[b[10]] + HEX[b[11]] + HEX[b[12]] + HEX[b[13]] + HEX[b[14]] + HEX[b[15]]
      );
    }
  }
  define("Crypto", Crypto);

  const cryptoInstance = new Crypto();
  Object.defineProperty(globalThis, "crypto", {
    value: cryptoInstance,
    writable: false,
    configurable: true,
    enumerable: true,
  });

  // --- console with formatting ---

  function safeInspect(val, depth = 0, seen = new WeakSet()) {
    if (val === null) return "null";
    const t = typeof val;
    if (t === "undefined") return "undefined";
    if (t === "string") return depth === 0 ? val : JSON.stringify(val);
    if (t === "number" || t === "boolean") return String(val);
    if (t === "bigint") return `${val}n`;
    if (t === "symbol") return val.toString();
    if (t === "function") return `[Function: ${val.name || "anonymous"}]`;
    if (val instanceof Error) {
      return val.stack ? String(val.stack) : `${val.name}: ${val.message}`;
    }
    if (val instanceof Date) return Number.isNaN(val.getTime()) ? "Invalid Date" : val.toISOString();
    if (val instanceof RegExp) return val.toString();
    if (seen.has(val)) return "[Circular]";
    if (depth >= 6) return Array.isArray(val) ? "[Array]" : "[Object]";
    seen.add(val);
    try {
      if (Array.isArray(val)) {
        const items = val.slice(0, 50).map((x) => safeInspect(x, depth + 1, seen));
        if (val.length > 50) items.push(`... ${val.length - 50} more`);
        return `[ ${items.join(", ")} ]`;
      }
      const keys = Object.keys(val);
      const parts = [];
      const limit = Math.min(keys.length, 50);
      for (let i = 0; i < limit; i++) {
        const k = keys[i];
        let v;
        try {
          v = val[k];
        } catch (err) {
          parts.push(`${k}: [Throws: ${err && err.message}]`);
          continue;
        }
        parts.push(`${k}: ${safeInspect(v, depth + 1, seen)}`);
      }
      if (keys.length > limit) parts.push(`... ${keys.length - limit} more`);
      return parts.length ? `{ ${parts.join(", ")} }` : "{}";
    } catch (_) {
      return "[Object]";
    } finally {
      seen.delete(val);
    }
  }

  function formatConsoleArgs(args) {
    if (args.length === 0) return "";
    let idx = 0;
    const parts = [];
    const first = args[0];
    if (typeof first === "string" && first.includes("%")) {
      idx = 1;
      const formatted = first.replace(/%%|%\.\d+f|%[sdifoOc]/g, (spec) => {
        if (spec === "%%") return "%";
        if (idx >= args.length) return spec;
        const val = args[idx++];
        if (spec.startsWith("%.") && spec.endsWith("f")) {
          if (typeof val === "symbol") return "NaN";
          const prec = Math.min(20, Math.max(0, Number(spec.slice(2, -1))));
          const num = parseFloat(val);
          return Number.isFinite(num) ? num.toFixed(prec) : String(num);
        }
        switch (spec) {
          case "%s":
            return typeof val === "symbol" ? val.toString() : String(val);
          case "%d":
          case "%i":
            return typeof val === "symbol" ? "NaN" : String(parseInt(val, 10));
          case "%f":
            return typeof val === "symbol" ? "NaN" : String(parseFloat(val));
          case "%o":
          case "%O":
            return safeInspect(val, 1);
          case "%c":
            return "";
          default:
            return spec;
        }
      });
      parts.push(formatted);
    }
    while (idx < args.length) {
      parts.push(safeInspect(args[idx++], 0));
    }
    return parts.join(" ");
  }

  const consoleCounts = new Map();
  const consoleTimers = new Map();
  let groupDepth = 0;

  function emitConsole(level, args) {
    const indent = groupDepth > 0 ? "  ".repeat(Math.min(groupDepth, 20)) : "";
    let text = "";
    try {
      text = indent + formatConsoleArgs(args);
    } catch (_) {
      text = indent + "[unformattable console message]";
    }
    try {
      anvil.console(level, text);
    } catch (_) {}
  }

  const consoleObj = {
    log(...args) {
      emitConsole("log", args);
    },
    info(...args) {
      emitConsole("info", args);
    },
    warn(...args) {
      emitConsole("warn", args);
    },
    error(...args) {
      emitConsole("error", args);
    },
    debug(...args) {
      emitConsole("debug", args);
    },
    trace(...args) {
      const err = new Error(formatConsoleArgs(args) || "console.trace");
      err.name = "Trace";
      emitConsole("debug", [err.stack || err.message]);
    },
    dir(obj) {
      emitConsole("log", [safeInspect(obj, 1)]);
    },
    dirxml(...args) {
      emitConsole("log", args);
    },
    table(data) {
      emitConsole("log", [data]);
    },
    assert(condition, ...args) {
      if (!condition) {
        emitConsole("error", args.length ? ["Assertion failed:", ...args] : ["Assertion failed"]);
      }
    },
    count(label = "default") {
      const key = String(label);
      const next = (consoleCounts.get(key) || 0) + 1;
      consoleCounts.set(key, next);
      emitConsole("log", [`${key}: ${next}`]);
    },
    countReset(label = "default") {
      consoleCounts.delete(String(label));
    },
    group(...args) {
      if (args.length) emitConsole("log", args);
      groupDepth++;
    },
    groupCollapsed(...args) {
      if (args.length) emitConsole("log", args);
      groupDepth++;
    },
    groupEnd() {
      if (groupDepth > 0) groupDepth--;
    },
    time(label = "default") {
      const key = String(label);
      if (!consoleTimers.has(key)) {
        consoleTimers.set(key, typeof anvil.now === "function" ? anvil.now() : 0);
      }
    },
    timeLog(label = "default", ...args) {
      const key = String(label);
      if (!consoleTimers.has(key)) {
        emitConsole("warn", [`Timer '${key}' does not exist`]);
        return;
      }
      const elapsed = (typeof anvil.now === "function" ? anvil.now() : 0) - consoleTimers.get(key);
      emitConsole("log", [`${key}: ${elapsed.toFixed(2)} ms`, ...args]);
    },
    timeEnd(label = "default") {
      const key = String(label);
      if (!consoleTimers.has(key)) {
        emitConsole("warn", [`Timer '${key}' does not exist`]);
        return;
      }
      const elapsed = (typeof anvil.now === "function" ? anvil.now() : 0) - consoleTimers.get(key);
      consoleTimers.delete(key);
      emitConsole("log", [`${key}: ${elapsed.toFixed(2)} ms`]);
    },
    clear() {
      groupDepth = 0;
    },
  };

  Object.defineProperty(globalThis, "console", {
    value: consoleObj,
    writable: true,
    configurable: true,
    enumerable: true,
  });

  // --- BroadcastChannel (in-page) ---

  const broadcastRegistry = new Map();

  function currentOrigin() {
    if (globalThis.location && typeof globalThis.location.origin === "string") {
      return globalThis.location.origin;
    }
    if (typeof anvil.location === "function" && typeof anvil.url_parse === "function") {
      const parsed = anvil.url_parse(anvil.location(), null);
      if (parsed && parsed.origin) return parsed.origin;
    }
    return "";
  }

  class BroadcastChannel extends BaseEventTarget {
    constructor(name) {
      super();
      if (arguments.length === 0) {
        throw new TypeError("Failed to construct 'BroadcastChannel': 1 argument required.");
      }
      this._name = String(name);
      this._closed = false;
      this._onmessage = null;
      this._onmessageerror = null;
      let set = broadcastRegistry.get(this._name);
      if (!set) {
        set = new Set();
        broadcastRegistry.set(this._name, set);
      }
      set.add(this);
    }

    get name() {
      return this._name;
    }

    get onmessage() {
      return this._onmessage;
    }

    set onmessage(fn) {
      if (this._onmessage) this.removeEventListener("message", this._onmessage);
      this._onmessage = typeof fn === "function" ? fn : null;
      if (this._onmessage) this.addEventListener("message", this._onmessage);
    }

    get onmessageerror() {
      return this._onmessageerror;
    }

    set onmessageerror(fn) {
      if (this._onmessageerror) this.removeEventListener("messageerror", this._onmessageerror);
      this._onmessageerror = typeof fn === "function" ? fn : null;
      if (this._onmessageerror) this.addEventListener("messageerror", this._onmessageerror);
    }

    postMessage(message) {
      if (this._closed) {
        throw makeDOMException("Channel is closed.", "InvalidStateError");
      }
      const set = broadcastRegistry.get(this._name);
      if (!set || set.size <= 1) return;
      const snapshot = clonePayload(message);
      const origin = currentOrigin();
      const targets = Array.from(set).filter((ch) => ch !== this && !ch._closed);
      enqueue(() => {
        for (let i = 0; i < targets.length; i++) {
          const target = targets[i];
          if (target._closed) continue;
          const ev = new BaseMessageEvent("message", {
            data: clonePayload(snapshot),
            origin,
          });
          target.dispatchEvent(ev);
        }
      });
    }

    close() {
      if (this._closed) return;
      this._closed = true;
      const set = broadcastRegistry.get(this._name);
      if (set) {
        set.delete(this);
        if (set.size === 0) broadcastRegistry.delete(this._name);
      }
    }
  }
  define("BroadcastChannel", BroadcastChannel);

  // --- MessageChannel & MessagePort (in-page) ---

  class MessagePort extends BaseEventTarget {
    constructor() {
      super();
      this._peer = null;
      this._started = false;
      this._closed = false;
      this._queue = [];
      this._onmessage = null;
      this._onmessageerror = null;
    }

    get onmessage() {
      return this._onmessage;
    }

    set onmessage(fn) {
      if (this._onmessage) this.removeEventListener("message", this._onmessage);
      this._onmessage = typeof fn === "function" ? fn : null;
      if (this._onmessage) {
        this.addEventListener("message", this._onmessage);
        this.start();
      }
    }

    get onmessageerror() {
      return this._onmessageerror;
    }

    set onmessageerror(fn) {
      if (this._onmessageerror) this.removeEventListener("messageerror", this._onmessageerror);
      this._onmessageerror = typeof fn === "function" ? fn : null;
      if (this._onmessageerror) this.addEventListener("messageerror", this._onmessageerror);
    }

    postMessage(message /*, transfer */) {
      if (this._closed || !this._peer || this._peer._closed) return;
      const cloned = clonePayload(message);
      const peer = this._peer;
      enqueue(() => {
        if (peer._closed) return;
        const ev = new BaseMessageEvent("message", { data: cloned });
        if (peer._started) {
          peer.dispatchEvent(ev);
        } else {
          peer._queue.push(ev);
        }
      });
    }

    start() {
      if (this._started || this._closed) return;
      this._started = true;
      if (this._queue.length === 0) return;
      const pending = this._queue.splice(0);
      enqueue(() => {
        if (this._closed) return;
        for (let i = 0; i < pending.length; i++) {
          this.dispatchEvent(pending[i]);
        }
      });
    }

    close() {
      this._closed = true;
      this._queue.length = 0;
      if (this._peer) {
        this._peer._peer = null;
        this._peer = null;
      }
    }
  }
  define("MessagePort", MessagePort);

  class MessageChannel {
    constructor() {
      const p1 = new MessagePort();
      const p2 = new MessagePort();
      p1._peer = p2;
      p2._peer = p1;
      this.port1 = p1;
      this.port2 = p2;
    }
  }
  define("MessageChannel", MessageChannel);

  // --- Notification (denied) ---

  class Notification extends BaseEventTarget {
    static get permission() {
      return "denied";
    }

    static get maxActions() {
      return 0;
    }

    static requestPermission(deprecatedCallback) {
      if (typeof deprecatedCallback === "function") {
        enqueue(() => deprecatedCallback("denied"));
      }
      return Promise.resolve("denied");
    }

    constructor(title, options = {}) {
      super();
      this.title = String(title);
      this.body = options && options.body != null ? String(options.body) : "";
      this.tag = options && options.tag != null ? String(options.tag) : "";
      this.onerror = null;
      emitConsole("warn", [`[Notification] Permission denied: ${this.title}`]);
      enqueue(() => {
        const ev = new BaseEvent("error");
        if (typeof this.onerror === "function") {
          try {
            this.onerror.call(this, ev);
          } catch (e) {
            I.reportError(e);
          }
        }
        this.dispatchEvent(ev);
      });
    }

    close() {}
  }
  define("Notification", Notification);

  // --- Worker (clean error) ---

  class Worker extends BaseEventTarget {
    constructor(scriptURL, options = {}) {
      super();
      this._url = String(scriptURL);
      this._options = options || {};
      this._terminated = false;
      this._onmessage = null;
      this._onmessageerror = null;
      this._onerror = null;
      const msg = `Worker is not supported in Anvil: ${this._url}`;
      emitConsole("error", [msg]);
      enqueue(() => {
        if (this._terminated) return;
        const ev = new BaseErrorEvent("error", {
          message: msg,
          filename: this._url,
          error: makeDOMException(msg, "NotSupportedError"),
        });
        this.dispatchEvent(ev);
      });
    }

    get onmessage() {
      return this._onmessage;
    }
    set onmessage(fn) {
      if (this._onmessage) this.removeEventListener("message", this._onmessage);
      this._onmessage = typeof fn === "function" ? fn : null;
      if (this._onmessage) this.addEventListener("message", this._onmessage);
    }

    get onmessageerror() {
      return this._onmessageerror;
    }
    set onmessageerror(fn) {
      if (this._onmessageerror) this.removeEventListener("messageerror", this._onmessageerror);
      this._onmessageerror = typeof fn === "function" ? fn : null;
      if (this._onmessageerror) this.addEventListener("messageerror", this._onmessageerror);
    }

    get onerror() {
      return this._onerror;
    }
    set onerror(fn) {
      if (this._onerror) this.removeEventListener("error", this._onerror);
      this._onerror = typeof fn === "function" ? fn : null;
      if (this._onerror) this.addEventListener("error", this._onerror);
    }

    postMessage() {
      if (this._terminated) return;
      emitConsole("error", [`Worker.postMessage failed: workers are not supported in Anvil (${this._url})`]);
    }

    terminate() {
      this._terminated = true;
    }
  }
  define("Worker", Worker);

  // --- Image & Audio constructors ---

  function makeElement(tag) {
    if (globalThis.document && typeof globalThis.document.createElement === "function") {
      return globalThis.document.createElement(tag);
    }
    return I.wrap(anvil.create_element(tag, "http://www.w3.org/1999/xhtml"));
  }

  function Image(width, height) {
    const img = makeElement("img");
    if (width !== undefined) {
      if ("width" in img) img.width = width;
      else if (typeof img.setAttribute === "function") img.setAttribute("width", String(width));
    }
    if (height !== undefined) {
      if ("height" in img) img.height = height;
      else if (typeof img.setAttribute === "function") img.setAttribute("height", String(height));
    }
    return img;
  }
  define("Image", Image);

  function Audio(src) {
    const el = makeElement("audio");
    if (typeof el.setAttribute === "function") el.setAttribute("preload", "auto");
    else if ("preload" in el) el.preload = "auto";
    if (src !== undefined) {
      if ("src" in el) el.src = String(src);
      else if (typeof el.setAttribute === "function") el.setAttribute("src", String(src));
    }
    return el;
  }
  define("Audio", Audio);

  // Note: Intl is intentionally left to the JS engine.
})();
