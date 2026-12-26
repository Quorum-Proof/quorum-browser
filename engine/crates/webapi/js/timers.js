// timers: timers, animation frames, idle callbacks, microtasks, structuredClone, performance.
(() => {
  'use strict';

  const I = globalThis.__anvil_i;
  const native = globalThis.__anvil;

  const defineGlobal = (name, value, enumerable = false) => {
    if (I && typeof I.define === 'function' && typeof value === 'function') {
      I.define(name, value);
      return;
    }
    if (typeof value === 'function' && !(Symbol.toStringTag in value.prototype)) {
      Object.defineProperty(value.prototype, Symbol.toStringTag, {
        value: name,
        configurable: true,
      });
    }
    Object.defineProperty(globalThis, name, {
      value,
      writable: true,
      configurable: true,
      enumerable,
    });
  };

  const reportError = (err) => {
    if (I && typeof I.reportError === 'function') {
      I.reportError(err);
    } else if (globalThis.console && typeof globalThis.console.error === 'function') {
      globalThis.console.error(err);
    }
  };

  const makeDOMException = (message, name) => {
    if (typeof globalThis.DOMException === 'function') {
      return new globalThis.DOMException(message, name);
    }
    const err = new Error(message);
    err.name = name;
    return err;
  };

  // --- Timers (shared pool per HTML spec) ---
  const MAX_DELAY_MS = 2147483647;
  const timers = new Map();
  let nextTimerId = 1;
  let nestingLevel = 0;

  const normalizeDelay = (delay) => {
    let ms = Number(delay);
    if (!Number.isFinite(ms) || ms < 0) ms = 0;
    if (ms > MAX_DELAY_MS) ms = 0;
    if (nestingLevel > 5 && ms < 4) ms = 4;
    return ms;
  };

  const scheduleTimer = (fn, delay, args, repeat) => {
    const isFunc = typeof fn === 'function';
    const handler = isFunc ? fn : String(fn);
    const ms = normalizeDelay(delay);
    const id = nextTimerId++;
    const entry = {
      id,
      handler,
      isFunc,
      args,
      repeat,
      nesting: nestingLevel + 1,
      active: true,
    };
    timers.set(id, entry);
    native.timer_start(id, ms, repeat);
    return id;
  };

  const fireTimer = (id) => {
    const entry = timers.get(id);
    if (!entry || !entry.active) return;
    if (!entry.repeat) {
      entry.active = false;
      timers.delete(id);
    }
    const prevNesting = nestingLevel;
    nestingLevel = entry.nesting;
    try {
      if (entry.isFunc) {
        entry.handler.apply(globalThis, entry.args);
      } else {
        (0, eval)(entry.handler);
      }
    } catch (err) {
      reportError(err);
    } finally {
      nestingLevel = prevNesting;
    }
  };

  const setTimeout = function setTimeout(fn, delay, ...args) {
    if (arguments.length === 0) {
      throw new TypeError("Failed to execute 'setTimeout': 1 argument required, but only 0 present.");
    }
    return scheduleTimer(fn, delay, args, false);
  };

  const setInterval = function setInterval(fn, delay, ...args) {
    if (arguments.length === 0) {
      throw new TypeError("Failed to execute 'setInterval': 1 argument required, but only 0 present.");
    }
    return scheduleTimer(fn, delay, args, true);
  };

  const clearTimer = (id) => {
    if (id === undefined || id === null) return;
    const num = Number(id) | 0;
    const entry = timers.get(num);
    if (!entry) return;
    entry.active = false;
    timers.delete(num);
    native.timer_stop(num);
  };

  const clearTimeout = function clearTimeout(id) {
    clearTimer(id);
  };

  const clearInterval = function clearInterval(id) {
    clearTimer(id);
  };

  // --- Animation Frames ---
  let nextFrameId = 1;
  const frameCallbacks = new Map();
  let activeCancelledFrames = null;

  const requestAnimationFrame = function requestAnimationFrame(cb) {
    if (typeof cb !== 'function') {
      throw new TypeError("Failed to execute 'requestAnimationFrame': parameter 1 is not of type 'Function'.");
    }
    const id = nextFrameId++;
    frameCallbacks.set(id, cb);
    return id;
  };

  const cancelAnimationFrame = function cancelAnimationFrame(id) {
    const num = Number(id) | 0;
    frameCallbacks.delete(num);
    if (activeCancelledFrames) activeCancelledFrames.add(num);
  };

  const fireFrame = (now) => {
    const ts = typeof now === 'number' && Number.isFinite(now) ? now : performanceNow();
    if (frameCallbacks.size === 0) return;
    const snapshot = Array.from(frameCallbacks.entries());
    frameCallbacks.clear();
    const prevCancelled = activeCancelledFrames;
    const cancelled = new Set();
    activeCancelledFrames = cancelled;
    try {
      for (const [id, cb] of snapshot) {
        if (cancelled.has(id)) continue;
        try {
          cb(ts);
        } catch (err) {
          reportError(err);
        }
      }
    } finally {
      activeCancelledFrames = prevCancelled;
    }
  };

  // --- Idle Callbacks ---
  let nextIdleId = 1;
  const idleCallbacks = new Map();
  const IDLE_BUDGET_MS = 50;

  class IdleDeadline {
    #end;
    #didTimeout;
    constructor(end, didTimeout) {
      this.#end = end;
      this.#didTimeout = didTimeout;
    }
    get didTimeout() {
      return this.#didTimeout;
    }
    timeRemaining() {
      const rem = this.#end - performanceNow();
      return rem > 0 ? rem : 0;
    }
  }

  const requestIdleCallback = function requestIdleCallback(cb, options) {
    if (typeof cb !== 'function') {
      throw new TypeError("Failed to execute 'requestIdleCallback': parameter 1 is not of type 'Function'.");
    }
    const id = nextIdleId++;
    let timeout = undefined;
    if (options && typeof options === 'object' && options.timeout !== undefined) {
      timeout = Number(options.timeout);
      if (!Number.isFinite(timeout) || timeout < 0) timeout = 0;
    }
    const requestedAt = performanceNow();
    const timerId = setTimeout(() => {
      const entry = idleCallbacks.get(id);
      if (!entry) return;
      idleCallbacks.delete(id);
      const start = performanceNow();
      const didTimeout = timeout !== undefined && (start - requestedAt) >= timeout;
      const deadline = new IdleDeadline(start + IDLE_BUDGET_MS, didTimeout);
      try {
        cb(deadline);
      } catch (err) {
        reportError(err);
      }
    }, timeout !== undefined && timeout < 16 ? timeout : 1);
    idleCallbacks.set(id, { timerId });
    return id;
  };

  const cancelIdleCallback = function cancelIdleCallback(id) {
    const num = Number(id) | 0;
    const entry = idleCallbacks.get(num);
    if (!entry) return;
    idleCallbacks.delete(num);
    clearTimer(entry.timerId);
  };

  // --- Microtasks ---
  const queueMicrotask = function queueMicrotask(cb) {
    if (typeof cb !== 'function') {
      throw new TypeError("Failed to execute 'queueMicrotask': parameter 1 is not of type 'Function'.");
    }
    Promise.resolve().then(() => {
      try {
        cb();
      } catch (err) {
        reportError(err);
      }
    });
  };

  // --- Wire dispatch hooks (preserving any earlier listener) ---
  if (I && I.hooks && I.hooks.dispatch) {
    const prevTimer = I.hooks.dispatch.timer;
    I.hooks.dispatch.timer = (id) => {
      fireTimer(id);
      if (typeof prevTimer === 'function') prevTimer(id);
    };
    const prevFrame = I.hooks.dispatch.frame;
    I.hooks.dispatch.frame = (now) => {
      fireFrame(now);
      if (typeof prevFrame === 'function') prevFrame(now);
    };
  }

  // --- structuredClone (installed only if engine lacks it) ---
  const isTypedArray = (v) => ArrayBuffer.isView(v) && !(v instanceof DataView);

  const errorConstructors = {
    Error,
    EvalError,
    RangeError,
    ReferenceError,
    SyntaxError,
    TypeError,
    URIError,
  };

  const cloneValue = (value, seen) => {
    if (value === null || typeof value !== 'object') {
      if (typeof value === 'function' || typeof value === 'symbol') {
        throw makeDOMException(`${typeof value} could not be cloned.`, 'DataCloneError');
      }
      return value;
    }

    if (seen.has(value)) return seen.get(value);

    // Non-cloneable built-ins
    if (
      value instanceof Promise ||
      value instanceof WeakMap ||
      value instanceof WeakSet ||
      (typeof WeakRef === 'function' && value instanceof WeakRef)
    ) {
      throw makeDOMException('Object could not be cloned.', 'DataCloneError');
    }

    if (value instanceof Date) {
      const copy = new Date(value.getTime());
      seen.set(value, copy);
      return copy;
    }

    if (value instanceof RegExp) {
      const copy = new RegExp(value.source, value.flags);
      copy.lastIndex = value.lastIndex;
      seen.set(value, copy);
      return copy;
    }

    if (value instanceof Boolean) {
      const copy = new Boolean(value.valueOf());
      seen.set(value, copy);
      return copy;
    }
    if (value instanceof Number) {
      const copy = new Number(value.valueOf());
      seen.set(value, copy);
      return copy;
    }
    if (value instanceof String) {
      const copy = new String(value.valueOf());
      seen.set(value, copy);
      return copy;
    }

    if (value instanceof ArrayBuffer) {
      const copy = value.slice(0);
      seen.set(value, copy);
      return copy;
    }

    if (value instanceof DataView) {
      const bufCopy = value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength);
      const copy = new DataView(bufCopy);
      seen.set(value, copy);
      return copy;
    }

    if (isTypedArray(value)) {
      const bufCopy = value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength);
      const Ctor = value.constructor;
      const copy = new Ctor(bufCopy, 0, value.length);
      seen.set(value, copy);
      return copy;
    }

    if (typeof globalThis.File === 'function' && value instanceof globalThis.File) {
      const raw = I && typeof I.blobBytes === 'function' ? I.blobBytes(value) : null;
      if (raw) {
        const copy = new globalThis.File([raw.slice()], value.name, {
          type: value.type,
          lastModified: value.lastModified,
        });
        seen.set(value, copy);
        return copy;
      }
    }

    if (typeof globalThis.Blob === 'function' && value instanceof globalThis.Blob) {
      const raw = I && typeof I.blobBytes === 'function' ? I.blobBytes(value) : null;
      if (raw) {
        const copy = new globalThis.Blob([raw.slice()], { type: value.type });
        seen.set(value, copy);
        return copy;
      }
    }

    if (typeof globalThis.DOMException === 'function' && value instanceof globalThis.DOMException) {
      const copy = new globalThis.DOMException(value.message, value.name);
      seen.set(value, copy);
      return copy;
    }

    if (value instanceof Error) {
      const Ctor = errorConstructors[value.name] || Error;
      const copy = new Ctor(value.message);
      if (value.name && !errorConstructors[value.name]) {
        Object.defineProperty(copy, 'name', { value: value.name, configurable: true, writable: true });
      }
      if (value.stack !== undefined) {
        Object.defineProperty(copy, 'stack', { value: value.stack, configurable: true, writable: true });
      }
      seen.set(value, copy);
      if (Object.prototype.hasOwnProperty.call(value, 'cause')) {
        Object.defineProperty(copy, 'cause', {
          value: cloneValue(value.cause, seen),
          configurable: true,
          writable: true,
          enumerable: false,
        });
      }
      return copy;
    }

    if (value instanceof Map) {
      const copy = new Map();
      seen.set(value, copy);
      for (const [k, v] of value.entries()) {
        copy.set(cloneValue(k, seen), cloneValue(v, seen));
      }
      return copy;
    }

    if (value instanceof Set) {
      const copy = new Set();
      seen.set(value, copy);
      for (const v of value.values()) {
        copy.add(cloneValue(v, seen));
      }
      return copy;
    }

    if (Array.isArray(value)) {
      const copy = new Array(value.length);
      seen.set(value, copy);
      for (let i = 0; i < value.length; i++) {
        if (Object.prototype.hasOwnProperty.call(value, i)) {
          copy[i] = cloneValue(value[i], seen);
        }
      }
      return copy;
    }

    const proto = Object.getPrototypeOf(value);
    if (proto !== null && proto !== Object.prototype) {
      // Only plain objects, arrays, and explicitly supported built-ins are cloneable.
      throw makeDOMException('Object could not be cloned.', 'DataCloneError');
    }

    const copy = proto === null ? Object.create(null) : {};
    seen.set(value, copy);
    for (const key of Object.keys(value)) {
      copy[key] = cloneValue(value[key], seen);
    }
    return copy;
  };

  const structuredCloneFallback = function structuredClone(value, options) {
    if (arguments.length === 0) {
      throw new TypeError("Failed to execute 'structuredClone': 1 argument required, but only 0 present.");
    }
    if (options !== undefined && options !== null) {
      if (typeof options !== 'object') {
        throw new TypeError("Failed to execute 'structuredClone': parameter 2 is not of type 'object'.");
      }
      if (options.transfer !== undefined) {
        const list = Array.from(options.transfer);
        const seenTransfer = new Set();
        for (const item of list) {
          if (seenTransfer.has(item)) {
            throw makeDOMException('Duplicate entry in transfer list.', 'DataCloneError');
          }
          seenTransfer.add(item);
          if (!(item instanceof ArrayBuffer)) {
            throw makeDOMException('Value in transfer list is not transferable.', 'DataCloneError');
          }
        }
      }
    }
    return cloneValue(value, new Map());
  };

  // --- Performance API ---
  const MAX_PERF_ENTRIES = 100000;

  const performanceNow = () => Number(native.now());

  class PerformanceEntry {
    #name;
    #entryType;
    #startTime;
    #duration;
    constructor(name, entryType, startTime, duration) {
      this.#name = String(name);
      this.#entryType = String(entryType);
      this.#startTime = Number(startTime);
      this.#duration = Number(duration);
    }
    get name() { return this.#name; }
    get entryType() { return this.#entryType; }
    get startTime() { return this.#startTime; }
    get duration() { return this.#duration; }
    toJSON() {
      return {
        name: this.#name,
        entryType: this.#entryType,
        startTime: this.#startTime,
        duration: this.#duration,
      };
    }
  }

  class PerformanceMark extends PerformanceEntry {
    #detail;
    constructor(name, markOptions = {}) {
      if (arguments.length === 0) {
        throw new TypeError("Failed to construct 'PerformanceMark': 1 argument required, but only 0 present.");
      }
      let startTime = performanceNow();
      let detail = null;
      if (markOptions !== undefined && markOptions !== null) {
        if (typeof markOptions !== 'object') {
          throw new TypeError("Failed to construct 'PerformanceMark': parameter 2 is not of type 'object'.");
        }
        if (markOptions.startTime !== undefined) {
          startTime = Number(markOptions.startTime);
          if (!Number.isFinite(startTime) || startTime < 0) {
            throw new TypeError("Failed to construct 'PerformanceMark': 'startTime' cannot be negative.");
          }
        }
        if (markOptions.detail !== undefined) {
          detail = globalThis.structuredClone(markOptions.detail);
        }
      }
      super(name, 'mark', startTime, 0);
      this.#detail = detail;
    }
    get detail() { return this.#detail; }
    toJSON() {
      const json = super.toJSON();
      json.detail = this.#detail;
      return json;
    }
  }

  class PerformanceMeasure extends PerformanceEntry {
    #detail;
    constructor(name, startTime, duration, detail = null) {
      super(name, 'measure', startTime, duration);
      this.#detail = detail;
    }
    get detail() { return this.#detail; }
    toJSON() {
      const json = super.toJSON();
      json.detail = this.#detail;
      return json;
    }
  }

  const perfEntries = [];
  let entrySeq = 0;

  const pushEntry = (entry) => {
    if (perfEntries.length >= MAX_PERF_ENTRIES) {
      perfEntries.shift();
    }
    perfEntries.push({ entry, seq: entrySeq++ });
  };

  const findLastMark = (name) => {
    const target = String(name);
    for (let i = perfEntries.length - 1; i >= 0; i--) {
      const e = perfEntries[i].entry;
      if (e.entryType === 'mark' && e.name === target) return e;
    }
    return null;
  };

  // The old performance.timing. Analytics scripts still read it, and measure() takes its names.
  const TIMING_NAMES = ['navigationStart', 'unloadEventStart', 'unloadEventEnd', 'redirectStart', 'redirectEnd', 'fetchStart', 'domainLookupStart', 'domainLookupEnd', 'connectStart', 'connectEnd', 'secureConnectionStart', 'requestStart', 'responseStart', 'responseEnd', 'domLoading', 'domInteractive', 'domContentLoadedEventStart', 'domContentLoadedEventEnd', 'domComplete', 'loadEventStart', 'loadEventEnd'];
  const LATE = { domInteractive: 'interactive', domContentLoadedEventStart: 'DOMContentLoaded', domContentLoadedEventEnd: 'DOMContentLoaded', domComplete: 'load', loadEventStart: 'load', loadEventEnd: 'load' };
  const NEVER = new Set(['unloadEventStart', 'unloadEventEnd', 'redirectStart', 'redirectEnd']);
  const reached = Object.create(null);
  class PerformanceTiming {
    toJSON() { return Object.fromEntries(TIMING_NAMES.map((n) => [n, this[n]])); }
  }
  for (const name of TIMING_NAMES) {
    Object.defineProperty(PerformanceTiming.prototype, name, {
      enumerable: true, configurable: true,
      get() {
        const start = Math.round(Number(native.time_origin()));
        if (NEVER.has(name)) return 0;
        if (name in LATE) return LATE[name] in reached ? Math.round(start + reached[LATE[name]]) : 0;
        return start;
      },
    });
  }
  const timing = new PerformanceTiming();
  const PHASES = I.hooks.dispatch.lifecycle;
  I.hooks.dispatch.lifecycle = (phase, ...rest) => {
    if (!(phase in reached)) reached[phase] = performanceNow();
    return PHASES ? PHASES(phase, ...rest) : true;
  };

  const resolveTimestamp = (value) => {
    if (typeof value === 'string') {
      const mark = findLastMark(value);
      if (!mark && TIMING_NAMES.includes(value)) return Math.max(0, timing[value] - timing.navigationStart);
      if (!mark) {
        throw makeDOMException(`Failed to execute 'measure' on 'Performance': The mark '${value}' does not exist.`, 'SyntaxError');
      }
      return mark.startTime;
    }
    const num = Number(value);
    if (!Number.isFinite(num) || num < 0) {
      throw new TypeError("Failed to execute 'measure' on 'Performance': timestamp cannot be negative.");
    }
    return num;
  };

  const sortEntries = (list) => {
    list.sort((a, b) => (a.entry.startTime - b.entry.startTime) || (a.seq - b.seq));
    return list.map((x) => x.entry);
  };

  class Performance {
    get timing() {
      return timing;
    }
    get timeOrigin() {
      return Number(native.time_origin());
    }
    now() {
      return performanceNow();
    }
    mark(markName, markOptions) {
      if (arguments.length === 0) {
        throw new TypeError("Failed to execute 'mark' on 'Performance': 1 argument required, but only 0 present.");
      }
      const entry = new PerformanceMark(markName, markOptions);
      pushEntry(entry);
      return entry;
    }
    measure(measureName, startOrMeasureOptions, endMark) {
      if (arguments.length === 0) {
        throw new TypeError("Failed to execute 'measure' on 'Performance': 1 argument required, but only 0 present.");
      }
      const name = String(measureName);
      let startTime = 0;
      let endTime = performanceNow();
      let detail = null;

      if (startOrMeasureOptions && typeof startOrMeasureOptions === 'object') {
        if (endMark !== undefined) {
          throw new TypeError("Failed to execute 'measure' on 'Performance': cannot supply both options object and endMark.");
        }
        const opts = startOrMeasureOptions;
        const hasStart = opts.start !== undefined;
        const hasEnd = opts.end !== undefined;
        const hasDuration = opts.duration !== undefined;
        if (!hasStart && !hasEnd && !hasDuration) {
          throw new TypeError("Failed to execute 'measure' on 'Performance': options must include 'start', 'end', or 'duration'.");
        }
        if (hasStart && hasEnd && hasDuration) {
          throw new TypeError("Failed to execute 'measure' on 'Performance': cannot supply 'start', 'end', and 'duration' together.");
        }
        if (opts.detail !== undefined) {
          detail = globalThis.structuredClone(opts.detail);
        }
        if (hasStart) {
          startTime = resolveTimestamp(opts.start);
        }
        if (hasEnd) {
          endTime = resolveTimestamp(opts.end);
        }
        if (hasDuration) {
          const dur = Number(opts.duration);
          if (!Number.isFinite(dur) || dur < 0) {
            throw new TypeError("Failed to execute 'measure' on 'Performance': 'duration' cannot be negative.");
          }
          if (hasStart) {
            endTime = startTime + dur;
          } else if (hasEnd) {
            startTime = endTime - dur;
          } else {
            endTime = performanceNow();
            startTime = endTime - dur;
          }
        } else if (hasStart && !hasEnd) {
          endTime = performanceNow();
        } else if (!hasStart && hasEnd) {
          startTime = 0;
        }
      } else {
        if (startOrMeasureOptions !== undefined) {
          startTime = resolveTimestamp(startOrMeasureOptions);
        }
        if (endMark !== undefined) {
          endTime = resolveTimestamp(endMark);
        }
      }

      const entry = new PerformanceMeasure(name, startTime, endTime - startTime, detail);
      pushEntry(entry);
      return entry;
    }
    getEntries() {
      return sortEntries(perfEntries.slice());
    }
    getEntriesByType(type) {
      const t = String(type);
      return sortEntries(perfEntries.filter((x) => x.entry.entryType === t));
    }
    getEntriesByName(name, type) {
      const n = String(name);
      const hasType = type !== undefined;
      const t = hasType ? String(type) : '';
      return sortEntries(
        perfEntries.filter((x) => x.entry.name === n && (!hasType || x.entry.entryType === t))
      );
    }
    clearMarks(markName) {
      const hasName = markName !== undefined;
      const n = hasName ? String(markName) : '';
      for (let i = perfEntries.length - 1; i >= 0; i--) {
        const e = perfEntries[i].entry;
        if (e.entryType === 'mark' && (!hasName || e.name === n)) {
          perfEntries.splice(i, 1);
        }
      }
    }
    clearMeasures(measureName) {
      const hasName = measureName !== undefined;
      const n = hasName ? String(measureName) : '';
      for (let i = perfEntries.length - 1; i >= 0; i--) {
        const e = perfEntries[i].entry;
        if (e.entryType === 'measure' && (!hasName || e.name === n)) {
          perfEntries.splice(i, 1);
        }
      }
    }
    clearResourceTimings() {
      for (let i = perfEntries.length - 1; i >= 0; i--) {
        if (perfEntries[i].entry.entryType === 'resource') {
          perfEntries.splice(i, 1);
        }
      }
    }
    toJSON() {
      return { timeOrigin: this.timeOrigin };
    }
  }

  defineGlobal('IdleDeadline', IdleDeadline);
  defineGlobal('PerformanceEntry', PerformanceEntry);
  defineGlobal('PerformanceMark', PerformanceMark);
  defineGlobal('PerformanceMeasure', PerformanceMeasure);
  defineGlobal('Performance', Performance);

  Object.defineProperty(globalThis, 'setTimeout', { value: setTimeout, writable: true, configurable: true, enumerable: true });
  Object.defineProperty(globalThis, 'setInterval', { value: setInterval, writable: true, configurable: true, enumerable: true });
  Object.defineProperty(globalThis, 'clearTimeout', { value: clearTimeout, writable: true, configurable: true, enumerable: true });
  Object.defineProperty(globalThis, 'clearInterval', { value: clearInterval, writable: true, configurable: true, enumerable: true });
  Object.defineProperty(globalThis, 'requestAnimationFrame', { value: requestAnimationFrame, writable: true, configurable: true, enumerable: true });
  Object.defineProperty(globalThis, 'cancelAnimationFrame', { value: cancelAnimationFrame, writable: true, configurable: true, enumerable: true });
  Object.defineProperty(globalThis, 'requestIdleCallback', { value: requestIdleCallback, writable: true, configurable: true, enumerable: true });
  Object.defineProperty(globalThis, 'cancelIdleCallback', { value: cancelIdleCallback, writable: true, configurable: true, enumerable: true });
  Object.defineProperty(globalThis, 'queueMicrotask', { value: queueMicrotask, writable: true, configurable: true, enumerable: true });

  if (typeof globalThis.structuredClone !== 'function') {
    Object.defineProperty(globalThis, 'structuredClone', {
      value: structuredCloneFallback,
      writable: true,
      configurable: true,
      enumerable: true,
    });
  }

  // Note: setImmediate is intentionally left out.

  Object.defineProperty(globalThis, 'performance', {
    value: new Performance(),
    writable: true,
    configurable: true,
    enumerable: true,
  });
})();
