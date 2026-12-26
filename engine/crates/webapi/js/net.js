// net: Streams, Blob, File, FileReader, FormData encoding, Headers, Request, Response,
// fetch, XMLHttpRequest, navigator.sendBeacon, EventSource, WebSocket.
(() => {
  'use strict';

  const I = globalThis.__anvil_i;
  const native = globalThis.__anvil;

  const defineClass = (name, cls) => {
    if (I && typeof I.define === 'function') {
      I.define(name, cls);
      return;
    }
    Object.defineProperty(cls.prototype, Symbol.toStringTag, {
      value: name,
      configurable: true,
    });
    Object.defineProperty(globalThis, name, {
      value: cls,
      writable: true,
      configurable: true,
      enumerable: false,
    });
  };

  const makeDOMException = (message, name) => {
    if (typeof globalThis.DOMException === 'function') {
      return new globalThis.DOMException(message, name);
    }
    const err = new Error(message);
    err.name = name;
    return err;
  };

  const reportError = (err) => {
    if (I && typeof I.reportError === 'function') {
      I.reportError(err);
    } else if (globalThis.console && typeof globalThis.console.error === 'function') {
      globalThis.console.error(err);
    }
  };

  // --- Event helpers (use events.js classes when present, never overwrite them) ---
  const BaseEventTarget = typeof globalThis.EventTarget === 'function'
    ? globalThis.EventTarget
    : class FallbackEventTarget {
        constructor() { this._l = new Map(); }
        addEventListener(type, fn) {
          if (typeof fn !== 'function') return;
          let set = this._l.get(type);
          if (!set) { set = new Set(); this._l.set(type, set); }
          set.add(fn);
        }
        removeEventListener(type, fn) {
          const set = this._l.get(type);
          if (set) set.delete(fn);
        }
        dispatchEvent(ev) {
          const set = this._l.get(ev.type);
          if (set) {
            for (const fn of Array.from(set)) {
              try { fn.call(this, ev); } catch (e) { reportError(e); }
            }
          }
          return !ev.defaultPrevented;
        }
      };

  const BaseEvent = typeof globalThis.Event === 'function'
    ? globalThis.Event
    : class FallbackEvent {
        constructor(type, init = {}) {
          this.type = String(type);
          this.bubbles = Boolean(init.bubbles);
          this.cancelable = Boolean(init.cancelable);
          this.defaultPrevented = false;
        }
        preventDefault() { if (this.cancelable) this.defaultPrevented = true; }
      };

  const makeEvent = (type, init) => new BaseEvent(type, init);

  const makeProgressEvent = (type, { lengthComputable = false, loaded = 0, total = 0 } = {}) => {
    if (typeof globalThis.ProgressEvent === 'function') {
      return new globalThis.ProgressEvent(type, { lengthComputable, loaded, total });
    }
    const ev = makeEvent(type);
    ev.lengthComputable = Boolean(lengthComputable);
    ev.loaded = Number(loaded);
    ev.total = Number(total);
    return ev;
  };

  const makeMessageEvent = (type, { data = null, origin = '', lastEventId = '' } = {}) => {
    if (typeof globalThis.MessageEvent === 'function') {
      return new globalThis.MessageEvent(type, { data, origin, lastEventId });
    }
    const ev = makeEvent(type);
    ev.data = data;
    ev.origin = String(origin);
    ev.lastEventId = String(lastEventId);
    return ev;
  };

  const makeErrorEvent = (type, { message = '', error = null } = {}) => {
    if (typeof globalThis.ErrorEvent === 'function') {
      return new globalThis.ErrorEvent(type, { message, error });
    }
    const ev = makeEvent(type);
    ev.message = String(message);
    ev.error = error;
    return ev;
  };

  const makeCloseEvent = (type, { code = 1000, reason = '', wasClean = false } = {}) => {
    if (typeof globalThis.CloseEvent === 'function') {
      return new globalThis.CloseEvent(type, { code, reason, wasClean });
    }
    const ev = makeEvent(type);
    ev.code = Number(code);
    ev.reason = String(reason);
    ev.wasClean = Boolean(wasClean);
    return ev;
  };

  const fireHandlerAndEvent = (target, handlerProp, event) => {
    const fn = target[handlerProp];
    if (typeof fn === 'function') {
      try {
        fn.call(target, event);
      } catch (err) {
        reportError(err);
      }
    }
    target.dispatchEvent(event);
  };

  // --- Byte / UTF-8 / Base64 helpers ---
  const utf8Encode = (str) => {
    if (I && typeof I.utf8Encode === 'function') return I.utf8Encode(str);
    if (native && typeof native.text_encode === 'function') {
      const res = native.text_encode(String(str));
      return res instanceof Uint8Array ? res : new Uint8Array(res);
    }
    const s = String(str);
    const out = [];
    for (let i = 0; i < s.length; i++) {
      let cp = s.charCodeAt(i);
      if (cp >= 0xd800 && cp <= 0xdbff && i + 1 < s.length) {
        const low = s.charCodeAt(i + 1);
        if (low >= 0xdc00 && low <= 0xdfff) {
          cp = 0x10000 + ((cp - 0xd800) << 10) + (low - 0xdc00);
          i++;
        } else {
          cp = 0xfffd;
        }
      } else if (cp >= 0xd800 && cp <= 0xdfff) {
        cp = 0xfffd;
      }
      if (cp <= 0x7f) out.push(cp);
      else if (cp <= 0x7ff) out.push(0xc0 | (cp >> 6), 0x80 | (cp & 0x3f));
      else if (cp <= 0xffff) out.push(0xe0 | (cp >> 12), 0x80 | ((cp >> 6) & 0x3f), 0x80 | (cp & 0x3f));
      else out.push(0xf0 | (cp >> 18), 0x80 | ((cp >> 12) & 0x3f), 0x80 | ((cp >> 6) & 0x3f), 0x80 | (cp & 0x3f));
    }
    return new Uint8Array(out);
  };

  const utf8Decode = (bytes, encoding = 'utf-8') => {
    const label = String(encoding || 'utf-8').trim().toLowerCase();
    if (label && label !== 'utf-8' && label !== 'utf8' && native && typeof native.text_decode === 'function') {
      return String(native.text_decode(bytes, label, false));
    }
    if (I && typeof I.utf8Decode === 'function') {
      const start = bytes.length >= 3 && bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf ? 3 : 0;
      return I.utf8Decode(start ? bytes.subarray(start) : bytes);
    }
    if (native && typeof native.text_decode === 'function') {
      return String(native.text_decode(bytes, label || 'utf-8', false));
    }
    let out = '';
    let i = bytes.length >= 3 && bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf ? 3 : 0;
    while (i < bytes.length) {
      const b0 = bytes[i];
      if (b0 <= 0x7f) { out += String.fromCharCode(b0); i++; }
      else if (b0 >= 0xc2 && b0 <= 0xdf && i + 1 < bytes.length && (bytes[i + 1] & 0xc0) === 0x80) {
        out += String.fromCharCode(((b0 & 0x1f) << 6) | (bytes[i + 1] & 0x3f)); i += 2;
      } else if (b0 >= 0xe0 && b0 <= 0xef && i + 2 < bytes.length && (bytes[i + 1] & 0xc0) === 0x80 && (bytes[i + 2] & 0xc0) === 0x80) {
        out += String.fromCharCode(((b0 & 0x0f) << 12) | ((bytes[i + 1] & 0x3f) << 6) | (bytes[i + 2] & 0x3f)); i += 3;
      } else if (b0 >= 0xf0 && b0 <= 0xf4 && i + 3 < bytes.length && (bytes[i + 1] & 0xc0) === 0x80 && (bytes[i + 2] & 0xc0) === 0x80 && (bytes[i + 3] & 0xc0) === 0x80) {
        const cp = ((b0 & 0x07) << 18) | ((bytes[i + 1] & 0x3f) << 12) | ((bytes[i + 2] & 0x3f) << 6) | (bytes[i + 3] & 0x3f);
        const adj = cp - 0x10000;
        out += String.fromCharCode(0xd800 + (adj >> 10), 0xdc00 + (adj & 0x3ff)); i += 4;
      } else { out += '\ufffd'; i++; }
    }
    return out;
  };

  const toUint8Array = (raw) => {
    if (raw === null || raw === undefined) return new Uint8Array(0);
    if (raw instanceof Uint8Array) return raw.slice();
    if (raw instanceof ArrayBuffer) return new Uint8Array(raw.slice(0));
    if (ArrayBuffer.isView(raw)) {
      return new Uint8Array(raw.buffer.slice(raw.byteOffset, raw.byteOffset + raw.byteLength));
    }
    if (Array.isArray(raw)) return Uint8Array.from(raw);
    if (typeof raw === 'string') return utf8Encode(raw);
    return new Uint8Array(0);
  };

  const concatBytes = (chunks) => {
    let total = 0;
    for (let i = 0; i < chunks.length; i++) total += chunks[i].byteLength;
    const out = new Uint8Array(total);
    let offset = 0;
    for (let i = 0; i < chunks.length; i++) {
      out.set(chunks[i], offset);
      offset += chunks[i].byteLength;
    }
    return out;
  };

  const B64_CHARS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  const base64EncodeBytes = (bytes) => {
    let out = '';
    const len = bytes.length;
    for (let i = 0; i < len; i += 3) {
      const a = bytes[i];
      const b = i + 1 < len ? bytes[i + 1] : 0;
      const c = i + 2 < len ? bytes[i + 2] : 0;
      const triple = (a << 16) | (b << 8) | c;
      out += B64_CHARS[(triple >> 18) & 63];
      out += B64_CHARS[(triple >> 12) & 63];
      out += i + 1 < len ? B64_CHARS[(triple >> 6) & 63] : '=';
      out += i + 2 < len ? B64_CHARS[triple & 63] : '=';
    }
    return out;
  };

  const randomHex = (byteLen) => {
    if (native && typeof native.random_bytes === 'function') {
      try {
        const bytes = native.random_bytes(byteLen);
        let hex = '';
        for (let i = 0; i < bytes.length; i++) hex += bytes[i].toString(16).padStart(2, '0');
        return hex;
      } catch {
        // fall through
      }
    }
    let hex = '';
    for (let i = 0; i < byteLen; i++) {
      hex += Math.floor(Math.random() * 256).toString(16).padStart(2, '0');
    }
    return hex;
  };

  const resolveUrl = (input, request = false) => {
    const s = String(input);
    let base = undefined;
    try {
      if (globalThis.location && typeof globalThis.location.href === 'string' && globalThis.location.href) {
        base = globalThis.location.href;
      }
    } catch {
      base = undefined;
    }
    const parsed = typeof globalThis.URL === 'function'
      ? (base ? new globalThis.URL(s, base) : new globalThis.URL(s))
      : native.url_parse(s, base ?? null);
    if (!parsed) throw new TypeError('Invalid URL');
    if (request && (parsed.username || parsed.password)) {
      throw new TypeError('Request URLs cannot contain credentials.');
    }
    return parsed.href;
  };

  const abortReasonOf = (signal) => {
    if (signal && signal.reason !== undefined) return signal.reason;
    return makeDOMException('The operation was aborted.', 'AbortError');
  };

  // =========================================================================
  // Web Streams: Queuing strategies, ReadableStream, WritableStream, TransformStream
  // =========================================================================
  class CountQueuingStrategy {
    constructor(init = {}) {
      this.highWaterMark = Number(init.highWaterMark);
    }
    size() { return 1; }
  }

  class ByteLengthQueuingStrategy {
    constructor(init = {}) {
      this.highWaterMark = Number(init.highWaterMark);
    }
    size(chunk) { return chunk ? chunk.byteLength : 0; }
  }

  const rsStateMap = new WeakMap();
  const rscStreamMap = new WeakMap();
  const rdrStateMap = new WeakMap();

  const resolveReadQueue = (st, value, done) => {
    const req = st.readRequests.shift();
    if (req) req.resolve({ value, done });
  };

  const rejectAllReadRequests = (st, reason) => {
    while (st.readRequests.length > 0) {
      st.readRequests.shift().reject(reason);
    }
  };

  const settleClosed = (st, ok, reason) => {
    if (!st.reader) return;
    const rs = rdrStateMap.get(st.reader);
    if (!rs || rs.closedSettled) return;
    rs.closedSettled = true;
    if (ok) rs.resolveClosed();
    else rs.rejectClosed(reason);
  };

  const callPullIfNeeded = (st) => {
    if (st.state !== 'readable' || st.closeRequested || !st.pull) return;
    if (st.pulling) { st.pullAgain = true; return; }
    const desired = st.highWaterMark - st.queueTotalSize;
    if (desired <= 0 && st.readRequests.length === 0) return;
    st.pulling = true;
    let p;
    try {
      p = Promise.resolve(st.pull(st.controller));
    } catch (e) {
      p = Promise.reject(e);
    }
    p.then(
      () => {
        st.pulling = false;
        if (st.pullAgain) {
          st.pullAgain = false;
          callPullIfNeeded(st);
        }
      },
      (err) => {
        st.pulling = false;
        st.pullAgain = false;
        errorReadable(st, err);
      }
    );
  };

  const closeReadable = (st) => {
    if (st.state !== 'readable' || st.closeRequested) return;
    st.closeRequested = true;
    if (st.queue.length === 0) {
      st.state = 'closed';
      while (st.readRequests.length > 0) resolveReadQueue(st, undefined, true);
      settleClosed(st, true);
    }
  };

  const errorReadable = (st, err) => {
    if (st.state !== 'readable') return;
    st.state = 'errored';
    st.storedError = err;
    st.queue.length = 0;
    st.queueTotalSize = 0;
    rejectAllReadRequests(st, err);
    settleClosed(st, false, err);
  };

  const enqueueReadable = (st, chunk) => {
    if (st.state !== 'readable' || st.closeRequested) {
      throw new TypeError('ReadableStream is not in a readable state.');
    }
    if (st.readRequests.length > 0) {
      resolveReadQueue(st, chunk, false);
      return;
    }
    let chunkSize = 1;
    if (st.size) {
      try {
        chunkSize = Number(st.size(chunk));
        if (!Number.isFinite(chunkSize) || chunkSize < 0) {
          throw new RangeError('Invalid chunk size.');
        }
      } catch (e) {
        errorReadable(st, e);
        throw e;
      }
    }
    st.queue.push({ value: chunk, size: chunkSize });
    st.queueTotalSize += chunkSize;
  };

  class ReadableStreamDefaultController {
    constructor() {
      throw new TypeError('Illegal constructor');
    }
    get desiredSize() {
      const st = rscStreamMap.get(this);
      if (st.state === 'errored') return null;
      if (st.state === 'closed') return 0;
      return st.highWaterMark - st.queueTotalSize;
    }
    enqueue(chunk) {
      const st = rscStreamMap.get(this);
      enqueueReadable(st, chunk);
    }
    close() {
      const st = rscStreamMap.get(this);
      closeReadable(st);
    }
    error(err) {
      const st = rscStreamMap.get(this);
      errorReadable(st, err);
    }
  }

  class ReadableStreamDefaultReader {
    constructor(stream) {
      if (!(stream instanceof ReadableStream)) {
        throw new TypeError("Failed to construct 'ReadableStreamDefaultReader': parameter 1 is not of type 'ReadableStream'.");
      }
      const st = rsStateMap.get(stream);
      if (st.reader) {
        throw new TypeError('ReadableStream is locked to another reader.');
      }
      let resolveClosed, rejectClosed;
      const closed = new Promise((res, rej) => { resolveClosed = res; rejectClosed = rej; });
      const rs = {
        stream,
        streamState: st,
        closed,
        resolveClosed,
        rejectClosed,
        closedSettled: false,
      };
      rdrStateMap.set(this, rs);
      st.reader = this;

      if (st.state === 'closed') {
        rs.closedSettled = true;
        resolveClosed();
      } else if (st.state === 'errored') {
        rs.closedSettled = true;
        rejectClosed(st.storedError);
      }
    }
    get closed() {
      return rdrStateMap.get(this).closed;
    }
    read() {
      const rs = rdrStateMap.get(this);
      if (!rs.stream) return Promise.reject(new TypeError('Reader has been released.'));
      const st = rs.streamState;
      if (st.queue.length > 0) {
        const item = st.queue.shift();
        st.queueTotalSize -= item.size;
        if (st.closeRequested && st.queue.length === 0) {
          st.state = 'closed';
          settleClosed(st, true);
        } else if (st.started) {
          callPullIfNeeded(st);
        }
        return Promise.resolve({ value: item.value, done: false });
      }
      if (st.state === 'closed') return Promise.resolve({ value: undefined, done: true });
      if (st.state === 'errored') return Promise.reject(st.storedError);
      return new Promise((resolve, reject) => {
        st.readRequests.push({ resolve, reject });
        if (st.started) callPullIfNeeded(st);
      });
    }
    cancel(reason) {
      const rs = rdrStateMap.get(this);
      if (!rs.stream) return Promise.reject(new TypeError('Reader has been released.'));
      return cancelReadable(rs.streamState, reason);
    }
    releaseLock() {
      const rs = rdrStateMap.get(this);
      if (!rs.stream) return;
      const st = rs.streamState;
      if (st.readRequests.length > 0) {
        rejectAllReadRequests(st, new TypeError('Reader lock was released.'));
      }
      st.reader = null;
      rs.stream = null;
      if (!rs.closedSettled) {
        rs.closedSettled = true;
        rs.rejectClosed(new TypeError('Reader lock was released.'));
        rs.closed.catch(() => {});
      }
    }
  }

  const cancelReadable = (st, reason) => {
    st.disturbed = true;
    if (st.state === 'closed') return Promise.resolve();
    if (st.state === 'errored') return Promise.reject(st.storedError);
    st.state = 'closed';
    st.queue.length = 0;
    st.queueTotalSize = 0;
    while (st.readRequests.length > 0) resolveReadQueue(st, undefined, true);
    settleClosed(st, true);
    if (st.cancel) {
      try {
        return Promise.resolve(st.cancel(reason)).then(() => undefined);
      } catch (e) {
        return Promise.reject(e);
      }
    }
    return Promise.resolve();
  };

  class ReadableStream {
    constructor(underlyingSource = {}, strategy = {}) {
      const src = underlyingSource || {};
      const strat = strategy || {};
      const hwm = strat.highWaterMark !== undefined ? Number(strat.highWaterMark) : 1;
      if (Number.isNaN(hwm) || hwm < 0) {
        throw new RangeError('Invalid highWaterMark.');
      }
      const controller = Object.create(ReadableStreamDefaultController.prototype);
      const st = {
        state: 'readable',
        storedError: undefined,
        closeRequested: false,
        started: false,
        pulling: false,
        pullAgain: false,
        disturbed: false,
        reader: null,
        queue: [],
        queueTotalSize: 0,
        readRequests: [],
        highWaterMark: hwm,
        size: typeof strat.size === 'function' ? strat.size : null,
        pull: typeof src.pull === 'function' ? (c) => src.pull(c) : null,
        cancel: typeof src.cancel === 'function' ? (r) => src.cancel(r) : null,
        controller,
      };
      rsStateMap.set(this, st);
      rscStreamMap.set(controller, st);

      if (typeof src.start === 'function') {
        let res;
        try {
          res = src.start(controller);
        } catch (e) {
          errorReadable(st, e);
          throw e;
        }
        Promise.resolve(res).then(
          () => { st.started = true; callPullIfNeeded(st); },
          (e) => { errorReadable(st, e); }
        );
      } else {
        st.started = true;
        callPullIfNeeded(st);
      }
    }

    get locked() {
      return rsStateMap.get(this).reader !== null;
    }

    getReader() {
      return new ReadableStreamDefaultReader(this);
    }

    cancel(reason) {
      const st = rsStateMap.get(this);
      if (st.reader) return Promise.reject(new TypeError('Cannot cancel a locked ReadableStream.'));
      return cancelReadable(st, reason);
    }

    tee() {
      if (this.locked) throw new TypeError('Cannot tee a locked ReadableStream.');
      const reader = this.getReader();
      let reading = false;
      let readAgain = false;
      let canceled1 = false;
      let canceled2 = false;
      let reason1;
      let reason2;
      let c1, c2;

      let resolveCancel, rejectCancel;
      const cancelPromise = new Promise((res, rej) => { resolveCancel = res; rejectCancel = rej; });

      const pullAlgo = () => {
        if (reading) { readAgain = true; return Promise.resolve(); }
        reading = true;
        reader.read().then(
          ({ value, done }) => {
            reading = false;
            if (done) {
              if (!canceled1) { try { c1.close(); } catch {} }
              if (!canceled2) { try { c2.close(); } catch {} }
              return;
            }
            if (!canceled1) c1.enqueue(value);
            if (!canceled2) c2.enqueue(value);
            if (readAgain) { readAgain = false; pullAlgo(); }
          },
          (err) => {
            reading = false;
            if (!canceled1) c1.error(err);
            if (!canceled2) c2.error(err);
          }
        );
        return Promise.resolve();
      };

      const b1 = new ReadableStream({
        start(c) { c1 = c; },
        pull: pullAlgo,
        cancel(reason) {
          canceled1 = true;
          reason1 = reason;
          if (canceled2) {
            reader.cancel([reason1, reason2]).then(resolveCancel, rejectCancel);
            return cancelPromise;
          }
          return cancelPromise;
        },
      });
      const b2 = new ReadableStream({
        start(c) { c2 = c; },
        pull: pullAlgo,
        cancel(reason) {
          canceled2 = true;
          reason2 = reason;
          if (canceled1) {
            reader.cancel([reason1, reason2]).then(resolveCancel, rejectCancel);
            return cancelPromise;
          }
          return cancelPromise;
        },
      });
      return [b1, b2];
    }

    pipeTo(destination, options = {}) {
      if (!(destination instanceof WritableStream)) {
        return Promise.reject(new TypeError('Destination must be a WritableStream.'));
      }
      if (this.locked) return Promise.reject(new TypeError('Source ReadableStream is locked.'));
      if (destination.locked) return Promise.reject(new TypeError('Destination WritableStream is locked.'));

      const opts = options || {};
      const preventClose = Boolean(opts.preventClose);
      const preventAbort = Boolean(opts.preventAbort);
      const preventCancel = Boolean(opts.preventCancel);
      const signal = opts.signal || null;

      const reader = this.getReader();
      const writer = destination.getWriter();

      let aborted = false;
      let abortListener = null;

      const cleanup = () => {
        if (signal && abortListener) {
          signal.removeEventListener('abort', abortListener);
          abortListener = null;
        }
        reader.releaseLock();
        writer.releaseLock();
      };

      return new Promise((resolve, reject) => {
        const fail = async (err, fromDest) => {
          if (aborted) return;
          aborted = true;
          try {
            if (!fromDest && !preventAbort) await writer.abort(err);
            else if (fromDest && !preventCancel) await reader.cancel(err);
          } catch {
            // preserve original error
          } finally {
            cleanup();
            reject(err);
          }
        };

        if (signal) {
          if (signal.aborted) {
            fail(abortReasonOf(signal), false);
            return;
          }
          abortListener = () => fail(abortReasonOf(signal), false);
          signal.addEventListener('abort', abortListener);
        }

        const pump = async () => {
          try {
            while (!aborted) {
              const { value, done } = await reader.read();
              if (aborted) return;
              if (done) {
                if (!preventClose) await writer.close();
                cleanup();
                resolve();
                return;
              }
              try {
                await writer.ready;
                if (aborted) return;
                await writer.write(value);
              } catch (destErr) {
                await fail(destErr, true);
                return;
              }
            }
          } catch (srcErr) {
            await fail(srcErr, false);
          }
        };

        pump();
      });
    }

    pipeThrough(transform, options = {}) {
      if (!transform || !(transform.writable instanceof WritableStream) || !(transform.readable instanceof ReadableStream)) {
        throw new TypeError("Failed to execute 'pipeThrough': transform must have readable and writable streams.");
      }
      const p = this.pipeTo(transform.writable, options);
      p.catch(() => {});
      return transform.readable;
    }

    async *values(options = {}) {
      const preventCancel = Boolean(options && options.preventCancel);
      const reader = this.getReader();
      try {
        while (true) {
          const { value, done } = await reader.read();
          if (done) return;
          yield value;
        }
      } catch (err) {
        if (!preventCancel) {
          try { await reader.cancel(err); } catch {}
        }
        throw err;
      } finally {
        reader.releaseLock();
      }
    }

    [Symbol.asyncIterator]() {
      return this.values();
    }

    static from(asyncIterable) {
      if (asyncIterable === null || asyncIterable === undefined) {
        throw new TypeError("Failed to execute 'from' on 'ReadableStream': parameter 1 is not iterable.");
      }
      const iter = asyncIterable[Symbol.asyncIterator]
        ? asyncIterable[Symbol.asyncIterator]()
        : asyncIterable[Symbol.iterator]();
      return new ReadableStream({
        async pull(controller) {
          const step = await iter.next();
          if (step.done) controller.close();
          else controller.enqueue(step.value);
        },
        async cancel(reason) {
          if (typeof iter.return === 'function') await iter.return(reason);
        },
      });
    }
  }

  // --- WritableStream ---
  const wsStateMap = new WeakMap();
  const wscStreamMap = new WeakMap();
  const wrtStateMap = new WeakMap();

  const resolveReady = (st) => {
    if (!st.writer) return;
    const w = wrtStateMap.get(st.writer);
    if (w && !w.readySettled) {
      w.readySettled = true;
      w.resolveReady();
    }
  };

  const resetReady = (st) => {
    if (!st.writer) return;
    const w = wrtStateMap.get(st.writer);
    if (w && w.readySettled) {
      let res, rej;
      w.ready = new Promise((r, j) => { res = r; rej = j; });
      w.resolveReady = res;
      w.rejectReady = rej;
      w.readySettled = false;
    }
  };

  const rejectReady = (st, err) => {
    if (!st.writer) return;
    const w = wrtStateMap.get(st.writer);
    if (w && !w.readySettled) {
      w.readySettled = true;
      w.rejectReady(err);
      w.ready.catch(() => {});
    }
  };

  const settleWriterClosed = (st, ok, err) => {
    if (!st.writer) return;
    const w = wrtStateMap.get(st.writer);
    if (w && !w.closedSettled) {
      w.closedSettled = true;
      if (ok) w.resolveClosed();
      else {
        w.rejectClosed(err);
        w.closed.catch(() => {});
      }
    }
  };

  const errorWritable = (st, err) => {
    if (st.state === 'closed' || st.state === 'errored') return;
    st.state = 'errored';
    st.storedError = err;
    st.queue.length = 0;
    st.queueTotalSize = 0;
    while (st.writeRequests.length > 0) st.writeRequests.shift().reject(err);
    if (st.closeRequest) { st.closeRequest.reject(err); st.closeRequest = null; }
    rejectReady(st, err);
    settleWriterClosed(st, false, err);
  };

  const processWritableQueue = (st) => {
    if (st.inFlight || st.state === 'errored' || st.state === 'closed') return;
    if (st.queue.length === 0) {
      if (st.closeRequest) {
        st.inFlight = true;
        const req = st.closeRequest;
        st.closeRequest = null;
        let p;
        try {
          p = st.close ? Promise.resolve(st.close()) : Promise.resolve();
        } catch (e) {
          p = Promise.reject(e);
        }
        p.then(
          () => {
            st.inFlight = false;
            if (st.state === 'writable') {
              st.state = 'closed';
              req.resolve();
              settleWriterClosed(st, true);
            }
          },
          (err) => {
            st.inFlight = false;
            errorWritable(st, err);
            req.reject(err);
          }
        );
      }
      return;
    }

    const item = st.queue.shift();
    const req = st.writeRequests.shift();
    st.queueTotalSize -= item.size;
    st.inFlight = true;
    let p;
    try {
      p = st.write ? Promise.resolve(st.write(item.chunk, st.controller)) : Promise.resolve();
    } catch (e) {
      p = Promise.reject(e);
    }
    p.then(
      () => {
        st.inFlight = false;
        req.resolve();
        if (st.state === 'writable' && st.highWaterMark - st.queueTotalSize > 0) {
          resolveReady(st);
        }
        processWritableQueue(st);
      },
      (err) => {
        st.inFlight = false;
        errorWritable(st, err);
        req.reject(err);
      }
    );
  };

  class WritableStreamDefaultController {
    constructor() {
      throw new TypeError('Illegal constructor');
    }
    error(err) {
      const st = wscStreamMap.get(this);
      errorWritable(st, err);
    }
  }

  class WritableStreamDefaultWriter {
    constructor(stream) {
      if (!(stream instanceof WritableStream)) {
        throw new TypeError("Failed to construct 'WritableStreamDefaultWriter': parameter 1 is not of type 'WritableStream'.");
      }
      const st = wsStateMap.get(stream);
      if (st.writer) throw new TypeError('WritableStream is locked to another writer.');
      let resReady, rejReady, resClosed, rejClosed;
      const ready = new Promise((r, j) => { resReady = r; rejReady = j; });
      const closed = new Promise((r, j) => { resClosed = r; rejClosed = j; });
      const w = {
        stream,
        streamState: st,
        ready,
        resolveReady: resReady,
        rejectReady: rejReady,
        readySettled: false,
        closed,
        resolveClosed: resClosed,
        rejectClosed: rejClosed,
        closedSettled: false,
      };
      wrtStateMap.set(this, w);
      st.writer = this;

      if (st.state === 'writable' && st.highWaterMark - st.queueTotalSize > 0) {
        w.readySettled = true;
        resReady();
      } else if (st.state === 'closed') {
        w.readySettled = true;
        resReady();
        w.closedSettled = true;
        resClosed();
      } else if (st.state === 'errored') {
        w.readySettled = true;
        rejReady(st.storedError);
        ready.catch(() => {});
        w.closedSettled = true;
        rejClosed(st.storedError);
        closed.catch(() => {});
      }
    }
    get ready() { return wrtStateMap.get(this).ready; }
    get closed() { return wrtStateMap.get(this).closed; }
    get desiredSize() {
      const w = wrtStateMap.get(this);
      if (!w.stream) throw new TypeError('Writer has been released.');
      const st = w.streamState;
      if (st.state === 'errored') return null;
      if (st.state === 'closed') return 0;
      return st.highWaterMark - st.queueTotalSize;
    }
    write(chunk) {
      const w = wrtStateMap.get(this);
      if (!w.stream) return Promise.reject(new TypeError('Writer has been released.'));
      const st = w.streamState;
      if (st.state === 'errored') return Promise.reject(st.storedError);
      if (st.state === 'closed' || st.closeQueued) {
        return Promise.reject(new TypeError('WritableStream is closing or closed.'));
      }
      let size = 1;
      if (st.size) {
        try {
          size = Number(st.size(chunk));
          if (!Number.isFinite(size) || size < 0) throw new RangeError('Invalid chunk size.');
        } catch (e) {
          errorWritable(st, e);
          return Promise.reject(e);
        }
      }
      return new Promise((resolve, reject) => {
        st.queue.push({ chunk, size });
        st.queueTotalSize += size;
        st.writeRequests.push({ resolve, reject });
        if (st.highWaterMark - st.queueTotalSize <= 0) resetReady(st);
        if (st.started) processWritableQueue(st);
      });
    }
    close() {
      const w = wrtStateMap.get(this);
      if (!w.stream) return Promise.reject(new TypeError('Writer has been released.'));
      const st = w.streamState;
      if (st.state === 'errored') return Promise.reject(st.storedError);
      if (st.state === 'closed' || st.closeQueued) {
        return Promise.reject(new TypeError('WritableStream is already closing or closed.'));
      }
      st.closeQueued = true;
      return new Promise((resolve, reject) => {
        st.closeRequest = { resolve, reject };
        if (st.started) processWritableQueue(st);
      });
    }
    abort(reason) {
      const w = wrtStateMap.get(this);
      if (!w.stream) return Promise.reject(new TypeError('Writer has been released.'));
      return abortWritable(w.streamState, reason);
    }
    releaseLock() {
      const w = wrtStateMap.get(this);
      if (!w.stream) return;
      w.streamState.writer = null;
      w.stream = null;
    }
  }

  const abortWritable = (st, reason) => {
    if (st.state === 'closed' || st.state === 'errored') return Promise.resolve();
    const abortFn = st.abort;
    errorWritable(st, reason);
    if (abortFn) {
      try {
        return Promise.resolve(abortFn(reason)).then(() => undefined);
      } catch (e) {
        return Promise.reject(e);
      }
    }
    return Promise.resolve();
  };

  class WritableStream {
    constructor(underlyingSink = {}, strategy = {}) {
      const sink = underlyingSink || {};
      const strat = strategy || {};
      const hwm = strat.highWaterMark !== undefined ? Number(strat.highWaterMark) : 1;
      if (Number.isNaN(hwm) || hwm < 0) throw new RangeError('Invalid highWaterMark.');
      const controller = Object.create(WritableStreamDefaultController.prototype);
      const st = {
        state: 'writable',
        storedError: undefined,
        started: false,
        inFlight: false,
        closeQueued: false,
        closeRequest: null,
        writer: null,
        queue: [],
        queueTotalSize: 0,
        writeRequests: [],
        highWaterMark: hwm,
        size: typeof strat.size === 'function' ? strat.size : null,
        write: typeof sink.write === 'function' ? (c, ctrl) => sink.write(c, ctrl) : null,
        close: typeof sink.close === 'function' ? () => sink.close() : null,
        abort: typeof sink.abort === 'function' ? (r) => sink.abort(r) : null,
        controller,
      };
      wsStateMap.set(this, st);
      wscStreamMap.set(controller, st);

      if (typeof sink.start === 'function') {
        let res;
        try {
          res = sink.start(controller);
        } catch (e) {
          errorWritable(st, e);
          throw e;
        }
        Promise.resolve(res).then(
          () => { st.started = true; processWritableQueue(st); },
          (e) => { errorWritable(st, e); }
        );
      } else {
        st.started = true;
      }
    }
    get locked() { return wsStateMap.get(this).writer !== null; }
    getWriter() { return new WritableStreamDefaultWriter(this); }
    close() {
      const st = wsStateMap.get(this);
      if (st.writer) return Promise.reject(new TypeError('WritableStream is locked.'));
      const w = this.getWriter();
      return w.close().finally(() => w.releaseLock());
    }
    abort(reason) {
      const st = wsStateMap.get(this);
      if (st.writer) return Promise.reject(new TypeError('WritableStream is locked.'));
      return abortWritable(st, reason);
    }
  }

  // --- TransformStream ---
  const tsCtrlMap = new WeakMap();
  class TransformStreamDefaultController {
    constructor() { throw new TypeError('Illegal constructor'); }
    get desiredSize() { return tsCtrlMap.get(this).readableController.desiredSize; }
    enqueue(chunk) { tsCtrlMap.get(this).readableController.enqueue(chunk); }
    terminate() {
      const t = tsCtrlMap.get(this);
      t.readableController.close();
      t.writableController.error(new TypeError('TransformStream has been terminated.'));
    }
    error(reason) {
      const t = tsCtrlMap.get(this);
      t.readableController.error(reason);
      t.writableController.error(reason);
    }
  }

  class TransformStream {
    #readable;
    #writable;
    constructor(transformer = {}, writableStrategy = {}, readableStrategy = {}) {
      const tr = transformer || {};
      const tState = {
        readableController: null,
        writableController: null,
        controller: Object.create(TransformStreamDefaultController.prototype),
      };
      tsCtrlMap.set(tState.controller, tState);

      const readable = new ReadableStream(
        {
          start(rc) {
            tState.readableController = rc;
          },
          cancel(reason) {
            if (tState.writableController) tState.writableController.error(reason);
          },
        },
        readableStrategy
      );
      this.#readable = readable;

      this.#writable = new WritableStream(
        {
          start(wc) {
            tState.writableController = wc;
            if (typeof tr.start === 'function') {
              return tr.start(tState.controller);
            }
          },
          async write(chunk) {
            if (typeof tr.transform === 'function') {
              await tr.transform(chunk, tState.controller);
            } else {
              tState.controller.enqueue(chunk);
            }
          },
          async close() {
            if (typeof tr.flush === 'function') {
              await tr.flush(tState.controller);
            }
            const rst = rsStateMap.get(readable);
            if (rst && rst.state === 'readable' && !rst.closeRequested) {
              tState.readableController.close();
            }
          },
          abort(reason) {
            tState.readableController.error(reason);
          },
        },
        writableStrategy
      );
    }
    get readable() { return this.#readable; }
    get writable() { return this.#writable; }
  }

  // =========================================================================
  // Blob and File
  // =========================================================================
  const blobBytesMap = new WeakMap();

  const normalizeMimeType = (type) => {
    if (type === undefined || type === null) return '';
    const s = String(type);
    for (let i = 0; i < s.length; i++) {
      const c = s.charCodeAt(i);
      if (c < 0x20 || c > 0x7e) return '';
    }
    return s.toLowerCase();
  };

  class Blob {
    #type;
    constructor(blobParts = [], options = {}) {
      const opts = options === undefined || options === null ? {} : options;
      if (typeof opts !== 'object') {
        throw new TypeError("Failed to construct 'Blob': parameter 2 is not of type 'object'.");
      }
      const endings = opts.endings === undefined ? 'transparent' : String(opts.endings);
      if (endings !== 'transparent' && endings !== 'native') {
        throw new TypeError(`Failed to construct 'Blob': The provided value '${endings}' is not a valid enum value of type EndingType.`);
      }
      const chunks = [];
      if (blobParts !== undefined && blobParts !== null) {
        for (const part of blobParts) {
          if (part instanceof Blob) {
            chunks.push(blobBytesMap.get(part));
          } else if (part instanceof ArrayBuffer) {
            chunks.push(new Uint8Array(part.slice(0)));
          } else if (ArrayBuffer.isView(part)) {
            chunks.push(new Uint8Array(part.buffer.slice(part.byteOffset, part.byteOffset + part.byteLength)));
          } else {
            chunks.push(utf8Encode(String(part)));
          }
        }
      }
      blobBytesMap.set(this, concatBytes(chunks));
      this.#type = normalizeMimeType(opts.type);
    }

    get size() { return blobBytesMap.get(this).byteLength; }
    get type() { return this.#type; }

    slice(start, end, contentType) {
      const bytes = blobBytesMap.get(this);
      const size = bytes.byteLength;
      let relStart = start === undefined ? 0 : Math.trunc(Number(start)) || 0;
      let relEnd = end === undefined ? size : Math.trunc(Number(end)) || 0;
      relStart = relStart < 0 ? Math.max(size + relStart, 0) : Math.min(relStart, size);
      relEnd = relEnd < 0 ? Math.max(size + relEnd, 0) : Math.min(relEnd, size);
      const span = Math.max(relEnd - relStart, 0);
      const sliced = bytes.slice(relStart, relStart + span);
      const blob = new Blob([], { type: contentType === undefined ? '' : contentType });
      blobBytesMap.set(blob, sliced);
      return blob;
    }

    async arrayBuffer() {
      const bytes = blobBytesMap.get(this);
      return bytes.slice().buffer;
    }

    async bytes() {
      return blobBytesMap.get(this).slice();
    }

    async text() {
      return utf8Decode(blobBytesMap.get(this));
    }

    stream() {
      const bytes = blobBytesMap.get(this).slice();
      return new ReadableStream({
        start(controller) {
          if (bytes.byteLength > 0) controller.enqueue(bytes);
          controller.close();
        },
      });
    }
  }

  class File extends Blob {
    #name;
    #lastModified;
    constructor(fileBits, fileName, options = {}) {
      if (arguments.length < 2) {
        throw new TypeError("Failed to construct 'File': 2 arguments required.");
      }
      super(fileBits, options);
      this.#name = String(fileName);
      const lm = options && options.lastModified !== undefined ? Number(options.lastModified) : Date.now();
      this.#lastModified = Number.isNaN(lm) ? 0 : Math.trunc(lm);
    }
    get name() { return this.#name; }
    get lastModified() { return this.#lastModified; }
    get webkitRelativePath() { return ''; }
  }

  if (I) {
    I.blobBytes = (blob) => (blob instanceof Blob ? blobBytesMap.get(blob) : null);
  }

  // =========================================================================
  // FileReader
  // =========================================================================
  class FileReader extends BaseEventTarget {
    static EMPTY = 0;
    static LOADING = 1;
    static DONE = 2;

    #readyState = 0;
    #result = null;
    #error = null;
    #aborted = false;
    #token = 0;

    constructor() {
      super();
      this.onloadstart = null;
      this.onprogress = null;
      this.onload = null;
      this.onabort = null;
      this.onerror = null;
      this.onloadend = null;
    }

    get readyState() { return this.#readyState; }
    get result() { return this.#result; }
    get error() { return this.#error; }

    #startRead(blob, convert) {
      if (!(blob instanceof Blob)) {
        throw new TypeError("Failed to execute read on 'FileReader': parameter 1 is not of type 'Blob'.");
      }
      if (this.#readyState === 1) {
        throw makeDOMException('The object is already busy reading Blobs.', 'InvalidStateError');
      }
      this.#readyState = 1;
      this.#result = null;
      this.#error = null;
      this.#aborted = false;
      const myToken = ++this.#token;
      const bytes = blobBytesMap.get(blob).slice();

      Promise.resolve().then(() => {
        if (this.#token !== myToken || this.#aborted) return;
        fireHandlerAndEvent(this, 'onloadstart', makeProgressEvent('loadstart', { lengthComputable: true, loaded: 0, total: bytes.byteLength }));
        if (this.#token !== myToken || this.#aborted) return;
        try {
          const converted = convert(bytes, blob);
          fireHandlerAndEvent(this, 'onprogress', makeProgressEvent('progress', { lengthComputable: true, loaded: bytes.byteLength, total: bytes.byteLength }));
          if (this.#token !== myToken || this.#aborted) return;
          this.#result = converted;
          this.#readyState = 2;
          fireHandlerAndEvent(this, 'onload', makeProgressEvent('load', { lengthComputable: true, loaded: bytes.byteLength, total: bytes.byteLength }));
          fireHandlerAndEvent(this, 'onloadend', makeProgressEvent('loadend', { lengthComputable: true, loaded: bytes.byteLength, total: bytes.byteLength }));
        } catch (err) {
          this.#error = err;
          this.#result = null;
          this.#readyState = 2;
          fireHandlerAndEvent(this, 'onerror', makeProgressEvent('error'));
          fireHandlerAndEvent(this, 'onloadend', makeProgressEvent('loadend'));
        }
      });
    }

    readAsArrayBuffer(blob) {
      this.#startRead(blob, (bytes) => bytes.buffer);
    }

    readAsBinaryString(blob) {
      this.#startRead(blob, (bytes) => {
        let s = '';
        for (let i = 0; i < bytes.length; i++) s += String.fromCharCode(bytes[i]);
        return s;
      });
    }

    readAsText(blob, encoding = 'utf-8') {
      this.#startRead(blob, (bytes) => utf8Decode(bytes, encoding));
    }

    readAsDataURL(blob) {
      this.#startRead(blob, (bytes, b) => {
        const mime = b.type || 'application/octet-stream';
        return `data:${mime};base64,${base64EncodeBytes(bytes)}`;
      });
    }

    abort() {
      if (this.#readyState === 0 || this.#readyState === 2) {
        this.#result = null;
        return;
      }
      this.#aborted = true;
      this.#token++;
      this.#result = null;
      this.#readyState = 2;
      fireHandlerAndEvent(this, 'onabort', makeProgressEvent('abort'));
      fireHandlerAndEvent(this, 'onloadend', makeProgressEvent('loadend'));
    }
  }
  FileReader.prototype.EMPTY = 0;
  FileReader.prototype.LOADING = 1;
  FileReader.prototype.DONE = 2;

  // =========================================================================
  // FormData encoding (class itself lives in html.js!)
  // =========================================================================
  const isFormData = (val) => (
    typeof globalThis.FormData === 'function' && val instanceof globalThis.FormData
  );

  const escapeMultipartParam = (s) => (
    String(s).replace(/\r/g, '%0D').replace(/\n/g, '%0A').replace(/"/g, '%22')
  );

  const encodeFormData = (formData) => {
    const boundary = '----AnvilFormBoundary' + randomHex(12);
    const chunks = [];
    for (const [rawName, rawVal] of formData.entries()) {
      const name = escapeMultipartParam(rawName);
      if (rawVal instanceof Blob) {
        const filename = escapeMultipartParam(rawVal instanceof File ? rawVal.name : 'blob');
        const mime = rawVal.type || 'application/octet-stream';
        chunks.push(utf8Encode(
          `--${boundary}\r\nContent-Disposition: form-data; name="${name}"; filename="${filename}"\r\nContent-Type: ${mime}\r\n\r\n`
        ));
        chunks.push(blobBytesMap.get(rawVal));
        chunks.push(utf8Encode('\r\n'));
      } else {
        chunks.push(utf8Encode(
          `--${boundary}\r\nContent-Disposition: form-data; name="${name}"\r\n\r\n${String(rawVal)}\r\n`
        ));
      }
    }
    chunks.push(utf8Encode(`--${boundary}--\r\n`));
    return {
      body: concatBytes(chunks),
      contentType: `multipart/form-data; boundary=${boundary}`,
    };
  };

  if (I) I.encodeFormData = encodeFormData;

  // =========================================================================
  // Headers
  // =========================================================================
  const HEADER_NAME_RE = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
  const FORBIDDEN_REQUEST_HEADERS = new Set([
    'accept-charset', 'accept-encoding', 'access-control-request-headers',
    'access-control-request-method', 'connection', 'content-length', 'cookie',
    'cookie2', 'date', 'dnt', 'expect', 'host', 'keep-alive', 'origin',
    'referer', 'set-cookie', 'te', 'trailer', 'transfer-encoding', 'upgrade', 'via',
  ]);

  const validateHeaderName = (name) => {
    const s = String(name);
    if (!HEADER_NAME_RE.test(s)) {
      throw new TypeError(`Invalid header name: '${s}'`);
    }
    return s.toLowerCase();
  };

  const normalizeHeaderValue = (value) => {
    const s = String(value).replace(/^[ \t\r\n]+|[ \t\r\n]+$/g, '');
    if (/[\r\n\0]/.test(s)) {
      throw new TypeError('Invalid header value.');
    }
    for (let i = 0; i < s.length; i++) {
      if (s.charCodeAt(i) > 0xff) {
        throw new TypeError('Invalid header value: must be a ByteString.');
      }
    }
    return s;
  };

  // Split an HTTP list only at commas outside quoted strings.
  const forbiddenOverride = (s) => {
    let quoted = false, start = 0;
    for (let i = 0; i <= s.length; i++) {
      if (quoted && s[i] === '\\') { i++; continue; }
      if (s[i] === '"') quoted = !quoted;
      if (i === s.length || (!quoted && s[i] === ',')) {
        if (/^[\t ]*(?:connect|trace|track)[\t ]*$/i.test(s.slice(start, i))) return true;
        start = i + 1;
      }
    }
    return false;
  };
  const isForbiddenRequestHeader = (lower, value) => (
    FORBIDDEN_REQUEST_HEADERS.has(lower) ||
    lower.startsWith('proxy-') ||
    lower.startsWith('sec-') ||
    (value !== undefined && /^(?:x-http-method(?:-override)?|x-method-override)$/.test(lower)
      && forbiddenOverride(value))
  );
  const noCorsHeader = (name, value) => {
    if (name !== 'accept' && name !== 'accept-language' && name !== 'content-language' && name !== 'content-type') return false;
    if (value === undefined) return true;
    if (value.length > 128) return false;
    if (name.endsWith('-language')) return /^[0-9A-Za-z *,\-.;=]*$/.test(value);
    if (/[\x00-\x08\x0a-\x1f\x7f"():<>?@\[\\\]{}]/.test(value)) return false;
    return name === 'accept' || /^(?:application\/x-www-form-urlencoded|multipart\/form-data|text\/plain)$/i.test(value.split(';', 1)[0].trim());
  };

  const headersGuardMap = new WeakMap();
  const headersListMap = new WeakMap(); // Map<lowerName, string[]> for set-cookie or joined string

  const setHeadersGuard = (headers, guard) => headersGuardMap.set(headers, guard);
  const rawHeaderPairs = (headers) => {
    const list = headersListMap.get(headers);
    const out = [];
    for (const [k, vals] of list.entries()) {
      if (k === 'set-cookie') {
        for (const v of vals) out.push([k, v]);
      } else {
        out.push([k, vals.join(', ')]);
      }
    }
    return out;
  };

  const fillHeaders = (headers, init) => {
      if (init === undefined || init === null) return;
      if (init instanceof Headers) {
        for (const [k, v] of init.entries()) headers.append(k, v);
      } else if (typeof init === 'object' && typeof init[Symbol.iterator] === 'function') {
        for (const pair of init) {
          const arr = Array.from(pair);
          if (arr.length !== 2) {
            throw new TypeError("Failed to construct 'Headers': Each entry must have length 2.");
          }
          headers.append(arr[0], arr[1]);
        }
      } else if (typeof init === 'object') {
        for (const k of Object.keys(init)) headers.append(k, init[k]);
      } else {
        throw new TypeError("Failed to construct 'Headers': Invalid initializer.");
      }
  };

  class Headers {
    constructor(init) {
      headersGuardMap.set(this, 'none');
      headersListMap.set(this, new Map());
      fillHeaders(this, init);
    }

    #checkWritable(lower, value, append = false) {
      const guard = headersGuardMap.get(this);
      if (guard === 'immutable') throw new TypeError('Headers are immutable.');
      if (guard === 'request' && isForbiddenRequestHeader(lower, value)) return false;
      if (guard === 'request-no-cors') {
        const previous = append && headersListMap.get(this).get(lower);
        if (!noCorsHeader(lower, previous ? previous.join(', ') + ', ' + value : value)) return false;
      }
      if (guard === 'response' && (lower === 'set-cookie' || lower === 'set-cookie2')) return false;
      return true;
    }

    append(name, value) {
      const lower = validateHeaderName(name);
      const val = normalizeHeaderValue(value);
      if (!this.#checkWritable(lower, val, true)) return;
      const list = headersListMap.get(this);
      const arr = list.get(lower);
      if (arr) arr.push(val);
      else list.set(lower, [val]);
    }

    delete(name) {
      const lower = validateHeaderName(name);
      if (!this.#checkWritable(lower)) return;
      headersListMap.get(this).delete(lower);
    }

    get(name) {
      const lower = validateHeaderName(name);
      const arr = headersListMap.get(this).get(lower);
      return arr ? arr.join(', ') : null;
    }

    getSetCookie() {
      const arr = headersListMap.get(this).get('set-cookie');
      return arr ? arr.slice() : [];
    }

    has(name) {
      const lower = validateHeaderName(name);
      return headersListMap.get(this).has(lower);
    }

    set(name, value) {
      const lower = validateHeaderName(name);
      const val = normalizeHeaderValue(value);
      if (!this.#checkWritable(lower, val)) return;
      headersListMap.get(this).set(lower, [val]);
    }

    *entries() {
      const list = headersListMap.get(this);
      const keys = Array.from(list.keys()).sort();
      for (const k of keys) {
        const vals = list.get(k);
        if (k === 'set-cookie') {
          for (const v of vals) yield [k, v];
        } else {
          yield [k, vals.join(', ')];
        }
      }
    }

    *keys() {
      for (const [k] of this.entries()) yield k;
    }

    *values() {
      for (const [, v] of this.entries()) yield v;
    }

    forEach(cb, thisArg) {
      if (typeof cb !== 'function') {
        throw new TypeError("Failed to execute 'forEach' on 'Headers': parameter 1 is not of type 'Function'.");
      }
      for (const [k, v] of this.entries()) cb.call(thisArg, v, k, this);
    }

    [Symbol.iterator]() { return this.entries(); }
  }

  // =========================================================================
  // Body extraction / mixin for Request and Response
  // =========================================================================
  const extractBody = (bodyInit) => {
    if (bodyInit === undefined || bodyInit === null) {
      return { stream: null, bytes: null, contentType: null };
    }
    if (bodyInit instanceof ReadableStream) {
      return { stream: bodyInit, bytes: null, contentType: null };
    }
    if (bodyInit instanceof Blob) {
      const bytes = blobBytesMap.get(bodyInit).slice();
      return { stream: null, bytes, contentType: bodyInit.type || null };
    }
    if (typeof globalThis.URLSearchParams === 'function' && bodyInit instanceof globalThis.URLSearchParams) {
      return {
        stream: null,
        bytes: utf8Encode(bodyInit.toString()),
        contentType: 'application/x-www-form-urlencoded;charset=UTF-8',
      };
    }
    if (isFormData(bodyInit)) {
      const enc = encodeFormData(bodyInit);
      return { stream: null, bytes: enc.body, contentType: enc.contentType };
    }
    if (bodyInit instanceof ArrayBuffer) {
      return { stream: null, bytes: new Uint8Array(bodyInit.slice(0)), contentType: null };
    }
    if (ArrayBuffer.isView(bodyInit)) {
      return {
        stream: null,
        bytes: new Uint8Array(bodyInit.buffer.slice(bodyInit.byteOffset, bodyInit.byteOffset + bodyInit.byteLength)),
        contentType: null,
      };
    }
    return { stream: null, bytes: utf8Encode(String(bodyInit)), contentType: 'text/plain;charset=UTF-8' };
  };

  const bodyMetaMap = new WeakMap();

  const initBodyMeta = (obj, extracted) => {
    let stream = extracted.stream;
    const bytes = extracted.bytes;
    bodyMetaMap.set(obj, {
      stream,
      bytes,
      used: false,
    });
  };

  const getBodyStream = (obj) => {
    const meta = bodyMetaMap.get(obj);
    if (!meta) return null;
    if (meta.stream) return meta.stream;
    if (meta.bytes === null) return null;
    const data = meta.bytes;
    meta.stream = new ReadableStream({
      start(controller) {
        if (data.byteLength > 0) controller.enqueue(data.slice());
        controller.close();
      },
    });
    return meta.stream;
  };

  const isBodyUsed = (obj) => {
    const meta = bodyMetaMap.get(obj);
    if (!meta) return false;
    if (meta.used) return true;
    if (meta.stream && rsStateMap.get(meta.stream).disturbed) return true;
    return false;
  };

  const consumeBodyBytes = async (obj) => {
    const meta = bodyMetaMap.get(obj);
    if (!meta) return new Uint8Array(0);
    if (isBodyUsed(obj)) {
      throw new TypeError('Body has already been consumed.');
    }
    if (meta.stream && meta.stream.locked) {
      throw new TypeError('Body stream is locked.');
    }
    if (!meta.stream && meta.bytes === null) return new Uint8Array(0);
    meta.used = true;
    if (!meta.stream) {
      return meta.bytes ? meta.bytes.slice() : new Uint8Array(0);
    }
    const reader = meta.stream.getReader();
    const chunks = [];
    try {
      while (true) {
        const { value, done } = await reader.read();
        if (done) break;
        if (!(value instanceof Uint8Array)) throw new TypeError('Body stream chunks must be Uint8Array.');
        chunks.push(value.slice());
      }
    } finally {
      reader.releaseLock();
    }
    return concatBytes(chunks);
  };

  const cloneBodyMeta = (src) => {
    const meta = bodyMetaMap.get(src);
    if (!meta) return { stream: null, bytes: null, contentType: null };
    if (isBodyUsed(src) || (meta.stream && meta.stream.locked)) {
      throw new TypeError('Cannot clone a body that is already used or locked.');
    }
    if (meta.stream) {
      const [s1, s2] = meta.stream.tee();
      meta.stream = s1;
      return { stream: s2, bytes: null, contentType: null };
    }
    return { stream: null, bytes: meta.bytes ? meta.bytes.slice() : null, contentType: null };
  };

  const readFormDataFromBytes = (bytes, contentType) => {
    if (typeof globalThis.FormData !== 'function') {
      throw makeDOMException('FormData class is not available.', 'NotSupportedError');
    }
    const ct = String(contentType || '');
    const lower = ct.toLowerCase();
    if (lower.includes('application/x-www-form-urlencoded')) {
      const fd = new globalThis.FormData();
      // Form bodies keep a leading BOM and a literal leading question mark.
      // Shield both from the string decoder and URLSearchParams constructor.
      const sp = new globalThis.URLSearchParams(utf8Decode(concatBytes([new Uint8Array([63]), bytes])));
      for (const [k, v] of sp.entries()) fd.append(k, v);
      return fd;
    }
    if (lower.includes('multipart/form-data')) {
      const m = /boundary=(?:"([^"]+)"|([^;\s]+))/i.exec(ct);
      if (!m) throw new TypeError('Missing multipart boundary.');
      const boundary = '--' + (m[1] || m[2]);
      const fd = new globalThis.FormData();
      const text = utf8Decode(bytes);
      const parts = text.split(boundary);
      for (let i = 1; i < parts.length; i++) {
        let part = parts[i];
        if (part.startsWith('--')) break;
        if (part.startsWith('\r\n')) part = part.slice(2);
        else if (part.startsWith('\n')) part = part.slice(1);
        const sep = part.indexOf('\r\n\r\n');
        const sepLen = sep >= 0 ? 4 : 2;
        const idx = sep >= 0 ? sep : part.indexOf('\n\n');
        if (idx < 0) continue;
        const head = part.slice(0, idx);
        let val = part.slice(idx + sepLen);
        if (val.endsWith('\r\n')) val = val.slice(0, -2);
        else if (val.endsWith('\n')) val = val.slice(0, -1);
        const dispName = /name="([^"]*)"/i.exec(head);
        if (!dispName) continue;
        const fileName = /filename="([^"]*)"/i.exec(head);
        if (fileName) {
          const partMime = /content-type:\s*([^\r\n;]+)/i.exec(head);
          fd.append(dispName[1], new File([val], fileName[1], { type: partMime ? partMime[1].trim() : '' }));
        } else {
          fd.append(dispName[1], val);
        }
      }
      return fd;
    }
    throw new TypeError('Could not parse content as FormData.');
  };

  // =========================================================================
  // Request
  // =========================================================================
  const STANDARD_METHODS = new Set(['DELETE', 'GET', 'HEAD', 'OPTIONS', 'POST', 'PUT']);
  const FORBIDDEN_METHODS = new Set(['CONNECT', 'TRACE', 'TRACK']);

  const normalizeMethod = (m) => {
    const s = String(m);
    if (!HEADER_NAME_RE.test(s)) throw new TypeError(`Invalid HTTP method: '${s}'`);
    const upper = s.toUpperCase();
    if (FORBIDDEN_METHODS.has(upper)) throw new TypeError(`Forbidden HTTP method: '${s}'`);
    return STANDARD_METHODS.has(upper) ? upper : s;
  };

  const reqStateMap = new WeakMap();
  const requestEnum = (opts, base, name, allowed) => {
    const option = opts[name];
    if (option === undefined) return base ? base[name] : allowed[0];
    const value = String(option);
    if (!allowed.includes(value)) throw new TypeError('Invalid Request ' + name);
    return value;
  };
  const referrerForRequest = (value) => {
    const raw = String(value);
    if (raw === '' || raw === 'about:client') return raw;
    const url = new globalThis.URL(resolveUrl(raw));
    return url.origin !== 'null' && url.origin === globalThis.location?.origin ? url.href : 'about:client';
  };

  class Request {
    constructor(input, init = {}) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to construct 'Request': 1 argument required.");
      }
      const opts = init === undefined || init === null ? {} : init;
      let baseReq = null;
      let baseState = null;
      let url;
      if (input instanceof Request) {
        if (input.bodyUsed) {
          throw new TypeError("Failed to construct 'Request': Cannot construct a Request with a Request object that has already been used.");
        }
        baseReq = input;
        baseState = reqStateMap.get(input);
        url = baseState.url;
      } else {
        url = resolveUrl(input, true);
      }

      const method = normalizeMethod(opts.method !== undefined ? opts.method : (baseState ? baseState.method : 'GET'));
      const mode = requestEnum(opts, baseState, 'mode', ['cors', 'same-origin', 'no-cors']);
      const credentials = requestEnum(opts, baseState, 'credentials', ['same-origin', 'omit', 'include']);
      const cache = requestEnum(opts, baseState, 'cache', ['default', 'no-store', 'reload', 'no-cache', 'force-cache', 'only-if-cached']);
      const redirect = requestEnum(opts, baseState, 'redirect', ['follow', 'error', 'manual']);
      const referrerPolicy = requestEnum(opts, baseState, 'referrerPolicy', [
        '', 'no-referrer', 'origin', 'strict-origin', 'same-origin', 'origin-when-cross-origin',
        'strict-origin-when-cross-origin', 'no-referrer-when-downgrade', 'unsafe-url',
      ]);
      const referrer = opts.referrer !== undefined ? referrerForRequest(opts.referrer)
        : (baseState ? baseState.referrer : 'about:client');
      const keepalive = opts.keepalive !== undefined ? Boolean(opts.keepalive) : !!baseState?.keepalive;
      if (mode === 'no-cors' && !['GET', 'HEAD', 'POST'].includes(method)) {
        throw new TypeError('Method is unavailable in no-cors mode.');
      }
      if (cache === 'only-if-cached' && mode !== 'same-origin') {
        throw new TypeError('only-if-cached requires same-origin mode.');
      }
      if (opts.duplex !== undefined && String(opts.duplex) !== 'half') throw new TypeError('Invalid duplex mode.');
      const h = new Headers();
      setHeadersGuard(h, mode === 'no-cors' ? 'request-no-cors' : 'request');
      fillHeaders(h, opts.headers !== undefined ? opts.headers : baseState?.headers);

      let extracted;
      if (opts.body !== undefined) {
        if (opts.body !== null && (method === 'GET' || method === 'HEAD')) {
          throw new TypeError(`Request with ${method} method cannot have body.`);
        }
        extracted = extractBody(opts.body);
        if (extracted.stream && (opts.duplex === undefined || keepalive || mode === 'no-cors'
            || extracted.stream.locked || rsStateMap.get(extracted.stream).disturbed)) {
          throw new TypeError('Invalid streaming request body or options.');
        }
      } else if (baseReq) {
        if (method === 'GET' || method === 'HEAD') {
          if (baseReq.body !== null) throw new TypeError('GET/HEAD requests cannot have a body.');
          extracted = { stream: null, bytes: null, contentType: null };
        } else {
          extracted = cloneBodyMeta(baseReq);
        }
      } else {
        extracted = { stream: null, bytes: null, contentType: null };
      }

      if (extracted.contentType && !h.has('content-type')) {
        h.set('content-type', extracted.contentType);
      }

      reqStateMap.set(this, {
        url,
        method,
        headers: h,
        mode, credentials, cache, redirect, referrer, referrerPolicy, keepalive,
        integrity: opts.integrity !== undefined ? String(opts.integrity) : (baseState ? baseState.integrity : ''),
        signal: opts.signal !== undefined ? opts.signal : (baseState ? baseState.signal : null),
      });
      initBodyMeta(this, extracted);
    }

    get url() { return reqStateMap.get(this).url; }
    get method() { return reqStateMap.get(this).method; }
    get headers() { return reqStateMap.get(this).headers; }
    get mode() { return reqStateMap.get(this).mode; }
    get credentials() { return reqStateMap.get(this).credentials; }
    get cache() { return reqStateMap.get(this).cache; }
    get redirect() { return reqStateMap.get(this).redirect; }
    get referrer() { return reqStateMap.get(this).referrer; }
    get referrerPolicy() { return reqStateMap.get(this).referrerPolicy; }
    get integrity() { return reqStateMap.get(this).integrity; }
    get keepalive() { return reqStateMap.get(this).keepalive; }
    get duplex() { return 'half'; }
    get signal() { return reqStateMap.get(this).signal; }
    get body() { return getBodyStream(this); }
    get bodyUsed() { return isBodyUsed(this); }

    async arrayBuffer() { return (await consumeBodyBytes(this)).buffer; }
    async bytes() { return await consumeBodyBytes(this); }
    async text() { return utf8Decode(await consumeBodyBytes(this)); }
    async json() { return JSON.parse(utf8Decode(await consumeBodyBytes(this))); }
    async blob() {
      const bytes = await consumeBodyBytes(this);
      return new Blob([bytes], { type: reqStateMap.get(this).headers.get('content-type') || '' });
    }
    async formData() {
      const bytes = await consumeBodyBytes(this);
      return readFormDataFromBytes(bytes, reqStateMap.get(this).headers.get('content-type'));
    }

    clone() {
      if (this.bodyUsed) throw new TypeError('Cannot clone a Request whose body is already used.');
      const st = reqStateMap.get(this);
      const clonedBody = cloneBodyMeta(this);
      const h = new Headers(st.headers);
      setHeadersGuard(h, headersGuardMap.get(st.headers));
      const copy = Object.create(Request.prototype);
      reqStateMap.set(copy, { ...st, headers: h });
      initBodyMeta(copy, clonedBody);
      return copy;
    }
  }

  // =========================================================================
  // Response
  // =========================================================================
  const NULL_BODY_STATUSES = new Set([101, 204, 205, 304]);
  const REDIRECT_STATUSES = new Set([301, 302, 303, 307, 308]);

  const validateStatusText = (s) => {
    const str = String(s);
    if (/[\r\n]/.test(str)) throw new TypeError('Invalid statusText.');
    for (let i = 0; i < str.length; i++) {
      if (str.charCodeAt(i) > 0xff) throw new TypeError('Invalid statusText.');
    }
    return str;
  };

  const resStateMap = new WeakMap();

  const makeResponseInternal = ({ type = 'default', url = '', redirected = false, status = 200, statusText = '', headers = new Headers(), guard = 'default', body = null }) => {
    const res = Object.create(Response.prototype);
    setHeadersGuard(headers, guard);
    resStateMap.set(res, { type, url, redirected, status, statusText, headers });
    initBodyMeta(res, body ? extractBody(body) : { stream: null, bytes: null, contentType: null });
    return res;
  };

  class Response {
    constructor(body = null, init = {}) {
      const opts = init === undefined || init === null ? {} : init;
      const status = opts.status === undefined ? 200 : Number(opts.status);
      if (!Number.isInteger(status) || status < 200 || status > 599) {
        throw new RangeError(`Failed to construct 'Response': The status provided (${status}) is outside the range [200, 599].`);
      }
      const statusText = opts.statusText === undefined ? '' : validateStatusText(opts.statusText);
      if (body !== null && body !== undefined && NULL_BODY_STATUSES.has(status)) {
        throw new TypeError(`Failed to construct 'Response': Response with null body status cannot have body.`);
      }
      const h = new Headers();
      setHeadersGuard(h, 'response');
      fillHeaders(h, opts.headers);
      const extracted = extractBody(body);
      if (extracted.contentType && !h.has('content-type')) {
        h.set('content-type', extracted.contentType);
      }
      resStateMap.set(this, {
        type: 'default',
        url: '',
        redirected: false,
        status,
        statusText,
        headers: h,
      });
      initBodyMeta(this, extracted);
    }

    get type() { return resStateMap.get(this).type; }
    get url() { return resStateMap.get(this).url; }
    get redirected() { return resStateMap.get(this).redirected; }
    get status() { return resStateMap.get(this).status; }
    get ok() {
      const st = resStateMap.get(this).status;
      return st >= 200 && st <= 299;
    }
    get statusText() { return resStateMap.get(this).statusText; }
    get headers() { return resStateMap.get(this).headers; }
    get body() { return getBodyStream(this); }
    get bodyUsed() { return isBodyUsed(this); }

    async arrayBuffer() { return (await consumeBodyBytes(this)).buffer; }
    async bytes() { return await consumeBodyBytes(this); }
    async text() { return utf8Decode(await consumeBodyBytes(this)); }
    async json() { return JSON.parse(utf8Decode(await consumeBodyBytes(this))); }
    async blob() {
      const bytes = await consumeBodyBytes(this);
      return new Blob([bytes], { type: resStateMap.get(this).headers.get('content-type') || '' });
    }
    async formData() {
      const bytes = await consumeBodyBytes(this);
      return readFormDataFromBytes(bytes, resStateMap.get(this).headers.get('content-type'));
    }

    clone() {
      if (this.bodyUsed) throw new TypeError('Cannot clone a Response whose body is already used.');
      const st = resStateMap.get(this);
      const clonedBody = cloneBodyMeta(this);
      const h = new Headers(st.headers);
      setHeadersGuard(h, headersGuardMap.get(st.headers));
      const copy = Object.create(Response.prototype);
      resStateMap.set(copy, { ...st, headers: h });
      initBodyMeta(copy, clonedBody);
      return copy;
    }

    static error() {
      return makeResponseInternal({
        type: 'error',
        status: 0,
        statusText: '',
        headers: new Headers(),
        guard: 'immutable',
        body: null,
      });
    }

    static redirect(url, status = 302) {
      const st = Number(status);
      if (!REDIRECT_STATUSES.has(st)) {
        throw new RangeError(`Failed to execute 'redirect' on 'Response': Invalid status code ${st}`);
      }
      const resolved = resolveUrl(url);
      const h = new Headers({ location: resolved });
      return makeResponseInternal({
        type: 'default',
        status: st,
        statusText: '',
        headers: h,
        guard: 'immutable',
        body: null,
      });
    }

    static json(data, init = {}) {
      const serialized = JSON.stringify(data);
      if (serialized === undefined) {
        throw new TypeError("Failed to execute 'json' on 'Response': Value is not JSON-serializable.");
      }
      const opts = init === undefined || init === null ? {} : init;
      const h = new Headers(opts.headers);
      if (!h.has('content-type')) h.set('content-type', 'application/json');
      return new Response(serialized, { status: opts.status, statusText: opts.statusText, headers: h });
    }
  }

  // =========================================================================
  // Native fetch dispatcher & fetch()
  // =========================================================================
  const pendingFetches = new Map();
  let nextFetchId = 1;

  const dispatchFetchDone = (id, ok, payload) => {
    const rec = pendingFetches.get(id);
    if (!rec) return;
    pendingFetches.delete(id);
    if (rec.cleanup) rec.cleanup();
    if (!ok) {
      rec.onError(String(payload || 'Network request failed'));
      return;
    }
    rec.onSuccess(payload || {});
  };

  if (I && I.hooks && I.hooks.dispatch) {
    const prevFetch = I.hooks.dispatch.fetch;
    I.hooks.dispatch.fetch = (id, ok, payload) => {
      dispatchFetchDone(id, ok, payload);
      if (typeof prevFetch === 'function') prevFetch(id, ok, payload);
    };
  }

  const startNativeFetch = (options, onSuccess, onError) => {
    const id = nextFetchId++;
    pendingFetches.set(id, { onSuccess, onError, cleanup: null });
    try {
      native.fetch(id, options);
    } catch (err) {
      pendingFetches.delete(id);
      onError(err && err.message ? err.message : String(err));
    }
    return id;
  };

  const abortNativeFetch = (id) => {
    const rec = pendingFetches.get(id);
    if (!rec) return;
    pendingFetches.delete(id);
    if (rec.cleanup) rec.cleanup();
    try { native.fetch_abort(id); } catch {}
  };

  const fetch = function fetch(input, init) {
    return new Promise((resolve, reject) => {
      let req;
      try {
        req = input instanceof Request && init === undefined ? input : new Request(input, init);
      } catch (err) {
        reject(err);
        return;
      }

      const signal = req.signal;
      if (signal && signal.aborted) {
        reject(abortReasonOf(signal));
        return;
      }

      // Handle local blob: URLs registered by URL.createObjectURL.
      if (req.url.startsWith('blob:')) {
        const blob = I && I.blobUrls ? I.blobUrls.get(req.url) : undefined;
        if (!blob) {
          reject(new TypeError(`Failed to fetch '${req.url}': Blob URL not found.`));
          return;
        }
        if (req.method !== 'GET' && req.method !== 'HEAD') {
          reject(new TypeError(`Failed to fetch '${req.url}': Only GET/HEAD supported for blob URLs.`));
          return;
        }
        const raw = blobBytesMap.get(blob);
        const h = new Headers();
        if (blob.type) h.set('content-type', blob.type);
        h.set('content-length', String(raw ? raw.byteLength : 0));
        resolve(makeResponseInternal({
          type: 'basic',
          url: req.url.split('#', 1)[0],
          redirected: false,
          status: 200,
          statusText: 'OK',
          headers: h,
          guard: 'immutable',
          body: req.method === 'HEAD' ? null : (raw ? raw.slice() : new Uint8Array(0)),
        }));
        return;
      }

      const sendRequest = (bodyBytes) => {
        if (signal && signal.aborted) {
          reject(abortReasonOf(signal));
          return;
        }
        let id = 0;
        let onAbort = null;
        id = startNativeFetch(
          {
            url: req.url,
            method: req.method,
            headers: rawHeaderPairs(req.headers),
            body: bodyBytes,
            kind: 'fetch',
            mode: req.mode,
            credentials: req.credentials,
            referrer: req.referrer,
            referrerPolicy: req.referrerPolicy,
            redirect: req.redirect,
            cache: req.cache,
          },
          (payload) => {
            const status = typeof payload.status === 'number' ? payload.status : 200;
            const h = new Headers();
            if (Array.isArray(payload.headers)) {
              for (let i = 0; i < payload.headers.length; i++) {
                const pair = payload.headers[i];
                if (pair && pair.length >= 2) {
                  try { h.append(pair[0], pair[1]); } catch {}
                }
              }
            }
            const resUrl = (payload.url || req.url).split('#', 1)[0];
            const manual = status === 0 && req.redirect === 'manual' && !!payload.url;
            const opaque = status === 0 && !manual;
            const crossOrigin = /^https?:/.test(resUrl) && new globalThis.URL(resUrl).origin !== globalThis.location?.origin;
            const body = status === 0 || NULL_BODY_STATUSES.has(status) || req.method === 'HEAD'
              ? null
              : toUint8Array(payload.body);
            resolve(makeResponseInternal({
              type: manual ? 'opaqueredirect' : opaque ? 'opaque' : crossOrigin ? 'cors' : 'basic',
              url: opaque ? '' : resUrl,
              redirected: status !== 0 && resUrl !== req.url.split('#', 1)[0],
              status,
              statusText: payload.statusText ? String(payload.statusText) : status === 200 ? 'OK' : '',
              headers: status === 0 ? new Headers() : h,
              guard: 'immutable',
              body,
            }));
          },
          (message) => {
            reject(new TypeError(message));
          }
        );

        const rec = pendingFetches.get(id);
        if (rec && signal) {
          onAbort = () => {
            abortNativeFetch(id);
            reject(abortReasonOf(signal));
          };
          rec.cleanup = () => {
            signal.removeEventListener('abort', onAbort);
          };
          signal.addEventListener('abort', onAbort);
        }
      };

      const meta = bodyMetaMap.get(req);
      if (meta && (meta.stream || meta.bytes !== null)) {
        consumeBodyBytes(req).then(sendRequest, reject);
      } else {
        sendRequest(null);
      }
    });
  };

  // =========================================================================
  // XMLHttpRequest
  // =========================================================================
  class XMLHttpRequestEventTarget extends BaseEventTarget {
    constructor() {
      super();
      this.onloadstart = null;
      this.onprogress = null;
      this.onabort = null;
      this.onerror = null;
      this.onload = null;
      this.ontimeout = null;
      this.onloadend = null;
    }
  }

  class XMLHttpRequestUpload extends XMLHttpRequestEventTarget {}

  const VALID_XHR_RESPONSE_TYPES = new Set(['', 'arraybuffer', 'blob', 'document', 'json', 'text']);

  class XMLHttpRequest extends XMLHttpRequestEventTarget {
    static UNSENT = 0;
    static OPENED = 1;
    static HEADERS_RECEIVED = 2;
    static LOADING = 3;
    static DONE = 4;

    #readyState = 0;
    #method = '';
    #url = '';
    #reqHeaders = new Headers();
    #resHeaders = new Headers();
    #overrideMime = null;
    #sent = false;
    #fetchId = 0;
    #timeoutTimer = null;
    #timeout = 0;
    #withCredentials = false;
    #responseType = '';
    #status = 0;
    #statusText = '';
    #responseURL = '';
    #response = null;
    #responseText = '';
    #upload = new XMLHttpRequestUpload();

    constructor() {
      super();
      this.onreadystatechange = null;
    }

    get readyState() { return this.#readyState; }
    get status() { return this.#status; }
    get statusText() { return this.#statusText; }
    get responseURL() { return this.#responseURL; }
    get upload() { return this.#upload; }
    get withCredentials() { return this.#withCredentials; }
    set withCredentials(v) {
      if (this.#readyState !== 0 && this.#readyState !== 1) {
        throw makeDOMException('Invalid state for withCredentials.', 'InvalidStateError');
      }
      this.#withCredentials = Boolean(v);
    }
    get timeout() { return this.#timeout; }
    set timeout(v) {
      const n = Number(v);
      this.#timeout = Number.isFinite(n) && n > 0 ? Math.trunc(n) : 0;
    }
    get responseType() { return this.#responseType; }
    set responseType(v) {
      if (this.#readyState === 3 || this.#readyState === 4) {
        throw makeDOMException('Cannot set responseType when LOADING or DONE.', 'InvalidStateError');
      }
      const s = String(v);
      if (VALID_XHR_RESPONSE_TYPES.has(s)) this.#responseType = s;
    }
    get response() {
      if (this.#responseType === '' || this.#responseType === 'text') return this.#responseText;
      return this.#response;
    }
    get responseText() {
      if (this.#responseType !== '' && this.#responseType !== 'text') {
        throw makeDOMException(`Failed to read 'responseText' from 'XMLHttpRequest': The value is only accessible if the object's 'responseType' is '' or 'text'.`, 'InvalidStateError');
      }
      return this.#responseText;
    }
    get responseXML() {
      if (this.#responseType !== '' && this.#responseType !== 'document') {
        throw makeDOMException('responseXML is only accessible for document responseType.', 'InvalidStateError');
      }
      return this.#responseType === 'document' ? this.#response : null;
    }

    #setState(next) {
      this.#readyState = next;
      fireHandlerAndEvent(this, 'onreadystatechange', makeEvent('readystatechange'));
    }

    #clearTimeoutTimer() {
      if (this.#timeoutTimer !== null && typeof globalThis.clearTimeout === 'function') {
        globalThis.clearTimeout(this.#timeoutTimer);
      }
      this.#timeoutTimer = null;
    }

    open(method, url, async = true, user, password) {
      void user;
      void password;
      if (arguments.length < 2) {
        throw new TypeError("Failed to execute 'open' on 'XMLHttpRequest': 2 arguments required.");
      }
      if (!async) {
        throw makeDOMException('Synchronous XMLHttpRequest is not supported in Anvil.', 'NotSupportedError');
      }
      this.#method = normalizeMethod(method);
      try { this.#url = resolveUrl(url); }
      catch { throw makeDOMException('Invalid XMLHttpRequest URL.', 'SyntaxError'); }
      this.#abortActive();
      this.#reqHeaders = new Headers();
      setHeadersGuard(this.#reqHeaders, 'request');
      this.#resHeaders = new Headers();
      this.#sent = false;
      this.#status = 0;
      this.#statusText = '';
      this.#responseURL = '';
      this.#response = null;
      this.#responseText = '';
      this.#setState(1);
    }

    setRequestHeader(name, value) {
      if (this.#readyState !== 1 || this.#sent) {
        throw makeDOMException('Cannot set request header unless OPENED and unsent.', 'InvalidStateError');
      }
      this.#reqHeaders.append(name, value);
    }

    overrideMimeType(mime) {
      if (this.#readyState === 3 || this.#readyState === 4) {
        throw makeDOMException('Cannot override MIME type while LOADING or DONE.', 'InvalidStateError');
      }
      this.#overrideMime = String(mime);
    }

    getResponseHeader(name) {
      if (this.#readyState < 2) return null;
      return this.#resHeaders.get(name);
    }

    getAllResponseHeaders() {
      if (this.#readyState < 2) return '';
      let out = '';
      for (const [k, v] of this.#resHeaders.entries()) {
        out += `${k}: ${v}\r\n`;
      }
      return out;
    }

    #abortActive() {
      this.#clearTimeoutTimer();
      if (this.#fetchId) {
        const id = this.#fetchId;
        this.#fetchId = 0;
        abortNativeFetch(id);
      }
    }

    #buildResponse(bytes) {
      const mime = this.#overrideMime || this.#resHeaders.get('content-type') || '';
      if (this.#responseType === '' || this.#responseType === 'text') {
        this.#responseText = utf8Decode(bytes);
        this.#response = this.#responseText;
      } else if (this.#responseType === 'arraybuffer') {
        this.#responseText = '';
        this.#response = bytes.slice().buffer;
      } else if (this.#responseType === 'blob') {
        this.#responseText = '';
        this.#response = new Blob([bytes], { type: mime.split(';')[0].trim() });
      } else if (this.#responseType === 'json') {
        this.#responseText = '';
        try {
          this.#response = JSON.parse(utf8Decode(bytes));
        } catch {
          this.#response = null;
        }
      } else if (this.#responseType === 'document') {
        this.#responseText = '';
        if (typeof globalThis.DOMParser === 'function') {
          try {
            const parser = new globalThis.DOMParser();
            const type = mime.includes('xml') ? 'application/xml' : 'text/html';
            this.#response = parser.parseFromString(utf8Decode(bytes), type);
          } catch {
            this.#response = null;
          }
        } else {
          this.#response = null;
        }
      }
    }

    send(body = null) {
      if (this.#readyState !== 1 || this.#sent) {
        throw makeDOMException('XMLHttpRequest must be OPENED and not already sent.', 'InvalidStateError');
      }
      this.#sent = true;
      let bodyBytes = null;
      if (body !== null && body !== undefined && this.#method !== 'GET' && this.#method !== 'HEAD') {
        const extracted = extractBody(body);
        bodyBytes = extracted.bytes;
        if (extracted.contentType && !this.#reqHeaders.has('content-type')) {
          this.#reqHeaders.set('content-type', extracted.contentType);
        }
      }

      fireHandlerAndEvent(this, 'onloadstart', makeProgressEvent('loadstart'));

      if (this.#timeout > 0 && typeof globalThis.setTimeout === 'function') {
        this.#timeoutTimer = globalThis.setTimeout(() => {
          this.#timeoutTimer = null;
          if (!this.#sent || this.#readyState === 4) return;
          this.#abortActive();
          this.#status = 0;
          this.#statusText = '';
          this.#response = null;
          this.#responseText = '';
          this.#setState(4);
          fireHandlerAndEvent(this, 'ontimeout', makeProgressEvent('timeout'));
          fireHandlerAndEvent(this, 'onloadend', makeProgressEvent('loadend'));
        }, this.#timeout);
      }

      if (this.#url.startsWith('blob:')) {
        const blob = I && I.blobUrls ? I.blobUrls.get(this.#url) : undefined;
        Promise.resolve().then(() => {
          if (!this.#sent || this.#readyState === 4) return;
          this.#clearTimeoutTimer();
          if (!blob) {
            this.#status = 0;
            this.#statusText = '';
            this.#setState(4);
            fireHandlerAndEvent(this, 'onerror', makeProgressEvent('error'));
            fireHandlerAndEvent(this, 'onloadend', makeProgressEvent('loadend'));
            return;
          }
          const bytes = blobBytesMap.get(blob).slice();
          this.#resHeaders = new Headers();
          if (blob.type) this.#resHeaders.set('content-type', blob.type);
          this.#status = 200;
          this.#statusText = 'OK';
          this.#responseURL = this.#url;
          this.#setState(2);
          this.#setState(3);
          fireHandlerAndEvent(this, 'onprogress', makeProgressEvent('progress', { lengthComputable: true, loaded: bytes.byteLength, total: bytes.byteLength }));
          this.#buildResponse(bytes);
          this.#setState(4);
          fireHandlerAndEvent(this, 'onload', makeProgressEvent('load', { lengthComputable: true, loaded: bytes.byteLength, total: bytes.byteLength }));
          fireHandlerAndEvent(this, 'onloadend', makeProgressEvent('loadend', { lengthComputable: true, loaded: bytes.byteLength, total: bytes.byteLength }));
        });
        return;
      }

      this.#fetchId = startNativeFetch(
        {
          url: this.#url,
          method: this.#method,
          headers: rawHeaderPairs(this.#reqHeaders),
          body: bodyBytes,
          kind: 'fetch',
          credentials: this.withCredentials ? 'include' : 'same-origin',
        },
        (payload) => {
          this.#fetchId = 0;
          this.#clearTimeoutTimer();
          this.#resHeaders = new Headers();
          if (Array.isArray(payload.headers)) {
            for (const pair of payload.headers) {
              if (pair && pair.length >= 2) {
                try { this.#resHeaders.append(pair[0], pair[1]); } catch {}
              }
            }
          }
          this.#status = typeof payload.status === 'number' ? payload.status : 200;
          this.#statusText = payload.statusText ? String(payload.statusText) : '';
          this.#responseURL = payload.url || this.#url;
          const bytes = toUint8Array(payload.body);
          this.#setState(2);
          this.#setState(3);
          fireHandlerAndEvent(this, 'onprogress', makeProgressEvent('progress', {
            lengthComputable: true,
            loaded: bytes.byteLength,
            total: bytes.byteLength,
          }));
          this.#buildResponse(bytes);
          this.#setState(4);
          fireHandlerAndEvent(this, 'onload', makeProgressEvent('load', {
            lengthComputable: true,
            loaded: bytes.byteLength,
            total: bytes.byteLength,
          }));
          fireHandlerAndEvent(this, 'onloadend', makeProgressEvent('loadend', {
            lengthComputable: true,
            loaded: bytes.byteLength,
            total: bytes.byteLength,
          }));
        },
        () => {
          this.#fetchId = 0;
          this.#clearTimeoutTimer();
          this.#status = 0;
          this.#statusText = '';
          this.#response = null;
          this.#responseText = '';
          this.#setState(4);
          fireHandlerAndEvent(this, 'onerror', makeProgressEvent('error'));
          fireHandlerAndEvent(this, 'onloadend', makeProgressEvent('loadend'));
        }
      );
    }

    abort() {
      const wasActive = this.#sent && this.#readyState !== 4;
      this.#abortActive();
      this.#status = 0;
      this.#statusText = '';
      this.#response = null;
      this.#responseText = '';
      if (wasActive || this.#readyState === 2 || this.#readyState === 3) {
        this.#sent = false;
        this.#setState(4);
        fireHandlerAndEvent(this, 'onabort', makeProgressEvent('abort'));
        fireHandlerAndEvent(this, 'onloadend', makeProgressEvent('loadend'));
      }
      this.#readyState = 0;
      this.#sent = false;
    }
  }
  XMLHttpRequest.prototype.UNSENT = 0;
  XMLHttpRequest.prototype.OPENED = 1;
  XMLHttpRequest.prototype.HEADERS_RECEIVED = 2;
  XMLHttpRequest.prototype.LOADING = 3;
  XMLHttpRequest.prototype.DONE = 4;

  // =========================================================================
  // navigator.sendBeacon
  // =========================================================================
  const MAX_BEACON_BYTES = 65536;

  const sendBeacon = function sendBeacon(url, data = null) {
    if (arguments.length < 1) {
      throw new TypeError("Failed to execute 'sendBeacon' on 'Navigator': 1 argument required.");
    }
    const resolved = resolveUrl(url);
    if (!resolved.startsWith('http://') && !resolved.startsWith('https://')) {
      throw new TypeError("Failed to execute 'sendBeacon' on 'Navigator': URL scheme must be http or https.");
    }
    const headers = [];
    let bodyBytes = null;
    if (data !== null && data !== undefined) {
      const extracted = extractBody(data);
      if (extracted.stream) {
        throw new TypeError("Failed to execute 'sendBeacon' on 'Navigator': ReadableStream is not supported.");
      }
      bodyBytes = extracted.bytes;
      if (bodyBytes && bodyBytes.byteLength > MAX_BEACON_BYTES) {
        return false;
      }
      if (extracted.contentType) headers.push(['content-type', extracted.contentType]);
    }
    startNativeFetch(
      { url: resolved, method: 'POST', headers, body: bodyBytes, kind: 'fetch' },
      () => {},
      () => {}
    );
    return true;
  };

  if (I) I.sendBeacon = sendBeacon;
  if (globalThis.Navigator && globalThis.Navigator.prototype && !('sendBeacon' in globalThis.Navigator.prototype)) {
    Object.defineProperty(globalThis.Navigator.prototype, 'sendBeacon', {
      value: sendBeacon,
      writable: true,
      configurable: true,
      enumerable: true,
    });
  } else if (globalThis.navigator && typeof globalThis.navigator === 'object') {
    try {
      Object.defineProperty(globalThis.navigator, 'sendBeacon', {
        value: sendBeacon,
        writable: true,
        configurable: true,
        enumerable: true,
      });
    } catch {
      // ignore if navigator is sealed
    }
  }

  // =========================================================================
  // EventSource (over fetch)
  // =========================================================================
  const makeLocalAbortController = () => {
    if (typeof globalThis.AbortController === 'function') return new globalThis.AbortController();
    const target = new BaseEventTarget();
    let aborted = false;
    let reason = undefined;
    const signal = Object.defineProperties(target, {
      aborted: { get: () => aborted },
      reason: { get: () => reason },
    });
    return {
      signal,
      abort(r) {
        if (aborted) return;
        aborted = true;
        reason = r === undefined ? makeDOMException('The operation was aborted.', 'AbortError') : r;
        signal.dispatchEvent(makeEvent('abort'));
      },
    };
  };

  class EventSource extends BaseEventTarget {
    static CONNECTING = 0;
    static OPEN = 1;
    static CLOSED = 2;

    #url;
    #origin;
    #withCredentials;
    #readyState = 0;
    #lastEventId = '';
    #retryMs = 3000;
    #controller = null;
    #reconnectTimer = null;

    constructor(url, init = {}) {
      super();
      if (arguments.length < 1) {
        throw new TypeError("Failed to construct 'EventSource': 1 argument required.");
      }
      let resolved;
      try {
        resolved = resolveUrl(url);
      } catch {
        throw makeDOMException(`Failed to construct 'EventSource': Cannot open an EventSource to '${url}'. The URL is invalid.`, 'SyntaxError');
      }
      this.#url = resolved;
      try {
        this.#origin = new globalThis.URL(resolved).origin;
      } catch {
        this.#origin = '';
      }
      this.#withCredentials = Boolean(init && init.withCredentials);
      this.onopen = null;
      this.onmessage = null;
      this.onerror = null;

      Promise.resolve().then(() => this.#connect());
    }

    get url() { return this.#url; }
    get withCredentials() { return this.#withCredentials; }
    get readyState() { return this.#readyState; }

    #scheduleReconnect() {
      if (this.#readyState === 2) return;
      this.#readyState = 0;
      fireHandlerAndEvent(this, 'onerror', makeEvent('error'));
      if (this.#readyState === 2) return;
      if (typeof globalThis.setTimeout === 'function') {
        this.#reconnectTimer = globalThis.setTimeout(() => {
          this.#reconnectTimer = null;
          this.#connect();
        }, this.#retryMs);
      }
    }

    async #connect() {
      if (this.#readyState === 2) return;
      const ctrl = makeLocalAbortController();
      this.#controller = ctrl;

      const headers = { accept: 'text/event-stream' };
      if (this.#lastEventId) headers['last-event-id'] = this.#lastEventId;

      let res;
      try {
        res = await fetch(this.#url, {
          method: 'GET',
          headers,
          credentials: this.#withCredentials ? 'include' : 'same-origin',
          signal: ctrl.signal,
        });
      } catch {
        if (this.#readyState === 2 || ctrl.signal.aborted) return;
        this.#scheduleReconnect();
        return;
      }

      if (this.#readyState === 2 || ctrl.signal.aborted) return;
      const ct = (res.headers.get('content-type') || '').toLowerCase();
      if (res.status !== 200 || !ct.startsWith('text/event-stream')) {
        this.#readyState = 2;
        fireHandlerAndEvent(this, 'onerror', makeEvent('error'));
        return;
      }

      this.#readyState = 1;
      fireHandlerAndEvent(this, 'onopen', makeEvent('open'));
      if (this.#readyState === 2 || !res.body) return;

      const reader = res.body.getReader();
      let buffer = '';
      let dataBuf = '';
      let eventType = '';
      let pendingId = null;
      let sawBom = false;

      const dispatchSSE = () => {
        if (pendingId !== null) {
          this.#lastEventId = pendingId;
          pendingId = null;
        }
        if (dataBuf === '') {
          eventType = '';
          return;
        }
        if (dataBuf.endsWith('\n')) dataBuf = dataBuf.slice(0, -1);
        const type = eventType || 'message';
        const data = dataBuf;
        dataBuf = '';
        eventType = '';
        const ev = makeMessageEvent(type, { data, origin: this.#origin, lastEventId: this.#lastEventId });
        if (type === 'message') {
          fireHandlerAndEvent(this, 'onmessage', ev);
        } else {
          this.dispatchEvent(ev);
        }
      };

      const processLine = (line) => {
        if (line === '') {
          dispatchSSE();
          return;
        }
        if (line.charCodeAt(0) === 0x3a) return; // comment
        const colon = line.indexOf(':');
        let field, value;
        if (colon < 0) {
          field = line;
          value = '';
        } else {
          field = line.slice(0, colon);
          value = line.slice(colon + 1);
          if (value.charCodeAt(0) === 0x20) value = value.slice(1);
        }
        if (field === 'data') {
          dataBuf += value + '\n';
        } else if (field === 'event') {
          eventType = value;
        } else if (field === 'id') {
          if (value.indexOf('\0') < 0) pendingId = value;
        } else if (field === 'retry') {
          if (/^[0-9]+$/.test(value)) this.#retryMs = Number(value);
        }
      };

      try {
        while (this.#readyState !== 2 && !ctrl.signal.aborted) {
          const { value, done } = await reader.read();
          if (done) break;
          let text = typeof value === 'string' ? value : utf8Decode(toUint8Array(value));
          if (!sawBom) {
            sawBom = true;
            if (text.charCodeAt(0) === 0xfeff) text = text.slice(1);
          }
          buffer += text;
          // Split on CRLF, LF, or CR, keeping trailing partial line (and trailing lone CR).
          let start = 0;
          for (let i = 0; i < buffer.length; i++) {
            const c = buffer.charCodeAt(i);
            if (c === 0x0a) {
              processLine(buffer.slice(start, i));
              start = i + 1;
            } else if (c === 0x0d) {
              if (i + 1 === buffer.length) break; // wait for possible LF
              processLine(buffer.slice(start, i));
              if (buffer.charCodeAt(i + 1) === 0x0a) i++;
              start = i + 1;
            }
          }
          buffer = buffer.slice(start);
        }
        if (this.#readyState !== 2 && !ctrl.signal.aborted) {
          this.#scheduleReconnect();
        }
      } catch {
        if (this.#readyState !== 2 && !ctrl.signal.aborted) {
          this.#scheduleReconnect();
        }
      } finally {
        reader.releaseLock();
      }
    }

    close() {
      this.#readyState = 2;
      if (this.#reconnectTimer !== null && typeof globalThis.clearTimeout === 'function') {
        globalThis.clearTimeout(this.#reconnectTimer);
        this.#reconnectTimer = null;
      }
      if (this.#controller) {
        const ctrl = this.#controller;
        this.#controller = null;
        ctrl.abort();
      }
    }
  }
  EventSource.prototype.CONNECTING = 0;
  EventSource.prototype.OPEN = 1;
  EventSource.prototype.CLOSED = 2;

  // =========================================================================
  // WebSocket (clean error event stub until native WS transport lands)
  // =========================================================================
  class WebSocket extends BaseEventTarget {
    static CONNECTING = 0;
    static OPEN = 1;
    static CLOSING = 2;
    static CLOSED = 3;

    #url;
    #readyState = 0;
    #protocol = '';
    #extensions = '';
    #binaryType = 'blob';
    #closedEmitted = false;

    constructor(url, protocols) {
      super();
      if (arguments.length < 1) {
        throw new TypeError("Failed to construct 'WebSocket': 1 argument required.");
      }
      let parsed;
      try {
        parsed = new globalThis.URL(String(url));
      } catch {
        throw makeDOMException(`Failed to construct 'WebSocket': The URL '${url}' is invalid.`, 'SyntaxError');
      }
      if (parsed.protocol !== 'ws:' && parsed.protocol !== 'wss:') {
        throw makeDOMException(`Failed to construct 'WebSocket': The URL's scheme must be either 'ws' or 'wss'.`, 'SyntaxError');
      }
      if (parsed.hash) {
        throw makeDOMException(`Failed to construct 'WebSocket': The URL contains a fragment identifier.`, 'SyntaxError');
      }
      if (protocols !== undefined) {
        const list = Array.isArray(protocols) ? protocols : [protocols];
        const seen = new Set();
        for (const p of list) {
          const s = String(p);
          if (!HEADER_NAME_RE.test(s) || seen.has(s)) {
            throw makeDOMException(`Failed to construct 'WebSocket': The subprotocol '${s}' is invalid or duplicated.`, 'SyntaxError');
          }
          seen.add(s);
        }
      }
      this.#url = parsed.href;
      this.onopen = null;
      this.onerror = null;
      this.onclose = null;
      this.onmessage = null;

      Promise.resolve().then(() => {
        if (this.#closedEmitted) return;
        this.#readyState = 3;
        this.#closedEmitted = true;
        const msg = 'WebSocket is not supported in Anvil yet.';
        fireHandlerAndEvent(this, 'onerror', makeErrorEvent('error', { message: msg, error: makeDOMException(msg, 'NotSupportedError') }));
        fireHandlerAndEvent(this, 'onclose', makeCloseEvent('close', { code: 1006, reason: msg, wasClean: false }));
      });
    }

    get url() { return this.#url; }
    get readyState() { return this.#readyState; }
    get bufferedAmount() { return 0; }
    get extensions() { return this.#extensions; }
    get protocol() { return this.#protocol; }
    get binaryType() { return this.#binaryType; }
    set binaryType(v) {
      if (v === 'blob' || v === 'arraybuffer') this.#binaryType = v;
    }

    send() {
      if (this.#readyState === 0) {
        throw makeDOMException('Still in CONNECTING state.', 'InvalidStateError');
      }
    }

    close(code, reason) {
      if (code !== undefined) {
        const c = Number(code);
        if (c !== 1000 && !(c >= 3000 && c <= 4999)) {
          throw makeDOMException(`Failed to execute 'close' on 'WebSocket': The code must be either 1000, or between 3000 and 4999.`, 'InvalidAccessError');
        }
      }
      if (reason !== undefined && utf8Encode(String(reason)).byteLength > 123) {
        throw makeDOMException(`Failed to execute 'close' on 'WebSocket': The message must not be greater than 123 bytes.`, 'SyntaxError');
      }
      if (this.#closedEmitted) return;
      this.#closedEmitted = true;
      this.#readyState = 3;
      const closeCode = code === undefined ? 1000 : Number(code);
      const closeReason = reason === undefined ? '' : String(reason);
      Promise.resolve().then(() => {
        fireHandlerAndEvent(this, 'onclose', makeCloseEvent('close', { code: closeCode, reason: closeReason, wasClean: true }));
      });
    }
  }
  WebSocket.prototype.CONNECTING = 0;
  WebSocket.prototype.OPEN = 1;
  WebSocket.prototype.CLOSING = 2;
  WebSocket.prototype.CLOSED = 3;

  // =========================================================================
  // Expose classes and fetch
  // =========================================================================
  defineClass('CountQueuingStrategy', CountQueuingStrategy);
  defineClass('ByteLengthQueuingStrategy', ByteLengthQueuingStrategy);
  defineClass('ReadableStreamDefaultController', ReadableStreamDefaultController);
  defineClass('ReadableStreamDefaultReader', ReadableStreamDefaultReader);
  defineClass('ReadableStream', ReadableStream);
  defineClass('WritableStreamDefaultController', WritableStreamDefaultController);
  defineClass('WritableStreamDefaultWriter', WritableStreamDefaultWriter);
  defineClass('WritableStream', WritableStream);
  defineClass('TransformStreamDefaultController', TransformStreamDefaultController);
  defineClass('TransformStream', TransformStream);
  defineClass('Blob', Blob);
  defineClass('File', File);
  defineClass('FileReader', FileReader);
  defineClass('Headers', Headers);
  defineClass('Request', Request);
  defineClass('Response', Response);
  defineClass('XMLHttpRequestEventTarget', XMLHttpRequestEventTarget);
  defineClass('XMLHttpRequestUpload', XMLHttpRequestUpload);
  defineClass('XMLHttpRequest', XMLHttpRequest);
  defineClass('EventSource', EventSource);
  defineClass('WebSocket', WebSocket);

  Object.defineProperty(globalThis, 'fetch', {
    value: fetch,
    writable: true,
    configurable: true,
    enumerable: true,
  });
})();
