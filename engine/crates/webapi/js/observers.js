(() => {
  "use strict";

  const I = globalThis.__anvil_i;
  const anvil = globalThis.__anvil;
  const define = I.define.bind(I);

  const enqueue =
    typeof globalThis.queueMicrotask === "function"
      ? (fn) => globalThis.queueMicrotask(fn)
      : (fn) => Promise.resolve().then(fn);

  function onDispatch(kind, fn) {
    const d = I.hooks.dispatch;
    const prev = d[kind];
    d[kind] = prev
      ? (...args) => {
          prev(...args);
          return fn(...args);
        }
      : fn;
  }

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

  function makeRect(x, y, width, height) {
    const rx = Number(x) || 0;
    const ry = Number(y) || 0;
    const rw = Number(width) || 0;
    const rh = Number(height) || 0;
    const obj = {
      x: rx,
      y: ry,
      width: rw,
      height: rh,
      top: rh < 0 ? ry + rh : ry,
      left: rw < 0 ? rx + rw : rx,
      right: rw < 0 ? rx : rx + rw,
      bottom: rh < 0 ? ry : ry + rh,
      toJSON() {
        return {
          x: this.x,
          y: this.y,
          width: this.width,
          height: this.height,
          top: this.top,
          right: this.right,
          bottom: this.bottom,
          left: this.left,
        };
      },
    };
    if (typeof globalThis.DOMRectReadOnly === "function") {
      try {
        return new globalThis.DOMRectReadOnly(rx, ry, rw, rh);
      } catch (_) {}
    }
    return obj;
  }

  function readScroll() {
    const s = anvil.scroll();
    if (!s) return { x: 0, y: 0 };
    if (Array.isArray(s)) return { x: Number(s[0]) || 0, y: Number(s[1]) || 0 };
    return { x: Number(s.x) || 0, y: Number(s.y) || 0 };
  }

  function readViewport() {
    const v = anvil.viewport();
    if (!v) return { width: 0, height: 0, scale: 1 };
    return {
      width: Number(v.width) || 0,
      height: Number(v.height) || 0,
      scale: Number(v.scale) || 1,
    };
  }

  function nowMs() {
    return typeof anvil.now === "function" ? Number(anvil.now()) || 0 : 0;
  }

  // --- IntersectionObserver ---

  function parseRootMargin(marginStr) {
    const s = marginStr === undefined ? "0px" : String(marginStr).trim();
    if (!s) return { parsed: [0, 0, 0, 0].map(() => ({ value: 0, unit: "px" })), normalized: "0px 0px 0px 0px" };
    const tokens = s.split(/\s+/);
    if (tokens.length < 1 || tokens.length > 4) {
      throw makeDOMException(
        `rootMargin must have 1 to 4 values, got "${s}".`,
        "SyntaxError"
      );
    }
    const vals = tokens.map((tok) => {
      const m = /^(-?(?:\d+\.?\d*|\.\d+))(px|%)$/.exec(tok);
      if (!m) {
        throw makeDOMException(
          `rootMargin must be specified in pixels or percent, got "${tok}".`,
          "SyntaxError"
        );
      }
      return { value: Number(m[1]), unit: m[2] };
    });
    const top = vals[0];
    const right = vals[1] !== undefined ? vals[1] : vals[0];
    const bottom = vals[2] !== undefined ? vals[2] : vals[0];
    const left = vals[3] !== undefined ? vals[3] : right;
    const fmt = (o) => `${o.value}${o.unit}`;
    return {
      parsed: [top, right, bottom, left],
      normalized: `${fmt(top)} ${fmt(right)} ${fmt(bottom)} ${fmt(left)}`,
    };
  }

  function parseThresholds(raw) {
    let arr;
    if (raw === undefined || raw === null) {
      arr = [0];
    } else if (typeof raw === "number") {
      arr = [raw];
    } else if (typeof raw[Symbol.iterator] === "function") {
      arr = Array.from(raw, Number);
      if (arr.length === 0) arr = [0];
    } else {
      throw new TypeError("threshold must be a number or iterable of numbers.");
    }
    for (let i = 0; i < arr.length; i++) {
      const t = arr[i];
      if (!Number.isFinite(t) || t < 0 || t > 1) {
        throw new RangeError("Threshold values must be numbers between 0 and 1.");
      }
    }
    const unique = Array.from(new Set(arr)).sort((a, b) => a - b);
    return Object.freeze(unique);
  }

  function expandRootRect(rootRect, margins) {
    const [top, right, bottom, left] = margins;
    const topPx = top.unit === "%" ? (top.value / 100) * rootRect.h : top.value;
    const rightPx = right.unit === "%" ? (right.value / 100) * rootRect.w : right.value;
    const bottomPx = bottom.unit === "%" ? (bottom.value / 100) * rootRect.h : bottom.value;
    const leftPx = left.unit === "%" ? (left.value / 100) * rootRect.w : left.value;
    return {
      x: rootRect.x - leftPx,
      y: rootRect.y - topPx,
      w: rootRect.w + leftPx + rightPx,
      h: rootRect.h + topPx + bottomPx,
    };
  }

  function thresholdIndex(ratio, thresholds) {
    let idx = 0;
    for (let i = 0; i < thresholds.length; i++) {
      if (ratio >= thresholds[i]) idx = i + 1;
    }
    return idx;
  }

  class IntersectionObserverEntry {
    constructor(init) {
      this.time = init.time;
      this.rootBounds = init.rootBounds;
      this.boundingClientRect = init.boundingClientRect;
      this.intersectionRect = init.intersectionRect;
      this.isIntersecting = init.isIntersecting;
      this.intersectionRatio = init.intersectionRatio;
      this.target = init.target;
    }
  }
  define("IntersectionObserverEntry", IntersectionObserverEntry);

  const intersectionObservers = new Set();

  class IntersectionObserver {
    constructor(callback, options = {}) {
      if (typeof callback !== "function") {
        throw new TypeError("Failed to construct 'IntersectionObserver': callback must be a function.");
      }
      const opts = options || {};
      const root = opts.root === undefined ? null : opts.root;
      if (root !== null && I.id(root) == null) {
        throw new TypeError("Failed to construct 'IntersectionObserver': root must be an Element, Document, or null.");
      }
      const margin = parseRootMargin(opts.rootMargin);
      this._callback = callback;
      this._root = root;
      this._marginParsed = margin.parsed;
      this._rootMargin = margin.normalized;
      this._thresholds = parseThresholds(opts.threshold);
      this._targets = new Map(); // node -> { id, seen, lastIntersecting, lastThresholdIdx }
      this._queued = [];
      this._scheduled = false;
    }

    get root() {
      return this._root;
    }

    get rootMargin() {
      return this._rootMargin;
    }

    get thresholds() {
      return this._thresholds;
    }

    observe(target) {
      const nodeId = I.id(target);
      if (nodeId == null) {
        throw new TypeError("Failed to execute 'observe' on 'IntersectionObserver': parameter 1 is not an Element.");
      }
      if (this._targets.has(target)) return;
      this._targets.set(target, {
        id: nodeId,
        seen: false,
        lastIntersecting: false,
        lastThresholdIdx: -1,
      });
      intersectionObservers.add(this);
      this._schedule();
    }

    unobserve(target) {
      this._targets.delete(target);
      this._queued = this._queued.filter((e) => e.target !== target);
      if (this._targets.size === 0) {
        intersectionObservers.delete(this);
      }
    }

    disconnect() {
      this._targets.clear();
      this._queued.length = 0;
      intersectionObservers.delete(this);
    }

    takeRecords() {
      const out = this._queued.slice();
      this._queued.length = 0;
      return out;
    }

    _schedule() {
      if (this._scheduled) return;
      this._scheduled = true;
      enqueue(() => {
        this._scheduled = false;
        this._check();
      });
    }

    _check() {
      if (this._targets.size === 0) return;
      const scroll = readScroll();
      const vp = readViewport();
      let rawRoot = null;
      if (this._root === null) {
        rawRoot = { x: scroll.x, y: scroll.y, w: vp.width, h: vp.height };
      } else {
        const rootId = I.id(this._root);
        rawRoot = rootId != null ? anvil.rect(rootId) : null;
      }

      const expanded = rawRoot ? expandRootRect(rawRoot, this._marginParsed) : null;
      const rootBounds = expanded
        ? makeRect(expanded.x - scroll.x, expanded.y - scroll.y, Math.max(0, expanded.w), Math.max(0, expanded.h))
        : null;
      const time = nowMs();

      for (const [target, state] of this._targets.entries()) {
        const tRect = anvil.rect(state.id);
        let isIntersecting = false;
        let ratio = 0;
        let ixRect = makeRect(0, 0, 0, 0);
        let boundRect = makeRect(0, 0, 0, 0);

        if (tRect) {
          boundRect = makeRect(tRect.x - scroll.x, tRect.y - scroll.y, tRect.w, tRect.h);
          if (expanded && expanded.w >= 0 && expanded.h >= 0) {
            const x1 = Math.max(tRect.x, expanded.x);
            const y1 = Math.max(tRect.y, expanded.y);
            const x2 = Math.min(tRect.x + tRect.w, expanded.x + expanded.w);
            const y2 = Math.min(tRect.y + tRect.h, expanded.y + expanded.h);
            const iw = x2 - x1;
            const ih = y2 - y1;
            if (iw >= 0 && ih >= 0 && (iw > 0 && ih > 0 || (tRect.w === 0 || tRect.h === 0))) {
              isIntersecting = true;
              const area = tRect.w * tRect.h;
              const iArea = iw * ih;
              ratio = area > 0 ? Math.min(1, Math.max(0, iArea / area)) : 1;
              ixRect = makeRect(x1 - scroll.x, y1 - scroll.y, iw, ih);
            }
          }
        }

        const tIdx = isIntersecting ? thresholdIndex(ratio, this._thresholds) : 0;
        const shouldNotify =
          !state.seen ||
          isIntersecting !== state.lastIntersecting ||
          tIdx !== state.lastThresholdIdx;

        if (shouldNotify) {
          state.seen = true;
          state.lastIntersecting = isIntersecting;
          state.lastThresholdIdx = tIdx;
          this._queued.push(
            new IntersectionObserverEntry({
              time,
              rootBounds,
              boundingClientRect: boundRect,
              intersectionRect: ixRect,
              isIntersecting,
              intersectionRatio: ratio,
              target,
            })
          );
        }
      }

      if (this._queued.length > 0) {
        const records = this.takeRecords();
        try {
          this._callback.call(this, records, this);
        } catch (e) {
          I.reportError(e);
        }
      }
    }
  }
  define("IntersectionObserver", IntersectionObserver);

  // --- ResizeObserver ---

  class ResizeObserverSize {
    constructor(inlineSize, blockSize) {
      this.inlineSize = inlineSize;
      this.blockSize = blockSize;
    }
  }
  define("ResizeObserverSize", ResizeObserverSize);

  class ResizeObserverEntry {
    constructor(target, width, height, dpr) {
      this.target = target;
      this.contentRect = makeRect(0, 0, width, height);
      const sz = Object.freeze([new ResizeObserverSize(width, height)]);
      this.borderBoxSize = sz;
      this.contentBoxSize = sz;
      this.devicePixelContentBoxSize = Object.freeze([
        new ResizeObserverSize(Math.round(width * dpr), Math.round(height * dpr)),
      ]);
    }
  }
  define("ResizeObserverEntry", ResizeObserverEntry);

  const resizeObservers = new Set();

  class ResizeObserver {
    constructor(callback) {
      if (typeof callback !== "function") {
        throw new TypeError("Failed to construct 'ResizeObserver': callback must be a function.");
      }
      this._callback = callback;
      this._targets = new Map(); // node -> { id, seen, lastW, lastH }
      this._scheduled = false;
    }

    observe(target /*, options */) {
      const nodeId = I.id(target);
      if (nodeId == null) {
        throw new TypeError("Failed to execute 'observe' on 'ResizeObserver': parameter 1 is not an Element.");
      }
      if (this._targets.has(target)) return;
      this._targets.set(target, { id: nodeId, seen: false, lastW: NaN, lastH: NaN });
      resizeObservers.add(this);
      this._schedule();
    }

    unobserve(target) {
      this._targets.delete(target);
      if (this._targets.size === 0) {
        resizeObservers.delete(this);
      }
    }

    disconnect() {
      this._targets.clear();
      resizeObservers.delete(this);
    }

    _schedule() {
      if (this._scheduled) return;
      this._scheduled = true;
      enqueue(() => {
        this._scheduled = false;
        this._check();
      });
    }

    _check() {
      if (this._targets.size === 0) return;
      const dpr = readViewport().scale || 1;
      const entries = [];
      for (const [target, state] of this._targets.entries()) {
        const rect = anvil.rect(state.id);
        if (!rect && !state.seen) continue;
        const w = rect ? Number(rect.w) || 0 : 0;
        const h = rect ? Number(rect.h) || 0 : 0;
        if (!state.seen || w !== state.lastW || h !== state.lastH) {
          state.seen = true;
          state.lastW = w;
          state.lastH = h;
          entries.push(new ResizeObserverEntry(target, w, h, dpr));
        }
      }
      if (entries.length > 0) {
        try {
          this._callback.call(this, entries, this);
        } catch (e) {
          I.reportError(e);
        }
      }
    }
  }
  define("ResizeObserver", ResizeObserver);

  // --- PerformanceObserver & PerformanceEntry ---

  class PerformanceEntry {
    constructor(name, entryType, startTime, duration) {
      this.name = String(name || "");
      this.entryType = String(entryType || "");
      this.startTime = Number(startTime) || 0;
      this.duration = Number(duration) || 0;
    }
    toJSON() {
      return {
        name: this.name,
        entryType: this.entryType,
        startTime: this.startTime,
        duration: this.duration,
      };
    }
  }
  define("PerformanceEntry", PerformanceEntry);

  class PerformanceObserverEntryList {
    constructor(entries) {
      this._entries = entries.slice();
    }
    getEntries() {
      return this._entries.slice();
    }
    getEntriesByType(type) {
      return this._entries.filter((e) => e.entryType === type);
    }
    getEntriesByName(name, type) {
      return this._entries.filter(
        (e) => e.name === name && (type === undefined || e.entryType === type)
      );
    }
  }
  define("PerformanceObserverEntryList", PerformanceObserverEntryList);

  const SUPPORTED_ENTRY_TYPES = Object.freeze([
    "mark",
    "measure",
    "navigation",
    "resource",
  ]);
  const MAX_PERF_BUFFER = 1000;
  const perfBuffer = [];
  const perfObservers = new Set();

  function emitPerfEntry(entry) {
    const pe =
      entry instanceof PerformanceEntry
        ? entry
        : new PerformanceEntry(entry.name, entry.entryType, entry.startTime, entry.duration);
    if (perfBuffer.length >= MAX_PERF_BUFFER) perfBuffer.shift();
    perfBuffer.push(pe);
    for (const obs of Array.from(perfObservers)) {
      obs._receive(pe);
    }
    return pe;
  }

  I.perfBuffer = perfBuffer;
  I.emitPerfEntry = emitPerfEntry;

  class PerformanceObserver {
    static get supportedEntryTypes() {
      return SUPPORTED_ENTRY_TYPES;
    }

    constructor(callback) {
      if (typeof callback !== "function") {
        throw new TypeError("Failed to construct 'PerformanceObserver': callback must be a function.");
      }
      this._callback = callback;
      this._types = new Set();
      this._queued = [];
      this._scheduled = false;
    }

    observe(options) {
      if (!options || typeof options !== "object") {
        throw new TypeError("Failed to execute 'observe' on 'PerformanceObserver': options must be an object.");
      }
      const hasEntryTypes = options.entryTypes !== undefined;
      const hasType = options.type !== undefined;
      if (hasEntryTypes === hasType) {
        throw new TypeError("Specify either 'entryTypes' or 'type', not both or neither.");
      }
      if (hasEntryTypes) {
        if (!Array.isArray(options.entryTypes) && typeof options.entryTypes[Symbol.iterator] !== "function") {
          throw new TypeError("'entryTypes' must be a sequence.");
        }
        this._types.clear();
        for (const t of options.entryTypes) {
          if (SUPPORTED_ENTRY_TYPES.includes(t)) {
            this._types.add(t);
          }
        }
      } else {
        const t = String(options.type);
        if (SUPPORTED_ENTRY_TYPES.includes(t)) {
          this._types.add(t);
          if (options.buffered) {
            for (let i = 0; i < perfBuffer.length; i++) {
              if (perfBuffer[i].entryType === t) {
                this._queued.push(perfBuffer[i]);
              }
            }
            if (this._queued.length > 0) this._schedule();
          }
        }
      }
      if (this._types.size > 0) {
        perfObservers.add(this);
      }
    }

    disconnect() {
      this._types.clear();
      this._queued.length = 0;
      perfObservers.delete(this);
    }

    takeRecords() {
      const out = this._queued.slice();
      this._queued.length = 0;
      return out;
    }

    _receive(entry) {
      if (!this._types.has(entry.entryType)) return;
      this._queued.push(entry);
      this._schedule();
    }

    _schedule() {
      if (this._scheduled) return;
      this._scheduled = true;
      enqueue(() => {
        this._scheduled = false;
        if (this._queued.length === 0) return;
        const list = new PerformanceObserverEntryList(this.takeRecords());
        try {
          this._callback.call(this, list, this);
        } catch (e) {
          I.reportError(e);
        }
      });
    }
  }
  define("PerformanceObserver", PerformanceObserver);

  // Augment existing global `performance` (from timers.js) without clobbering it.
  if (!globalThis.performance) {
    Object.defineProperty(globalThis, "performance", {
      value: {
        timeOrigin: typeof anvil.time_origin === "function" ? anvil.time_origin() : 0,
        now: () => nowMs(),
      },
      writable: true,
      configurable: true,
      enumerable: true,
    });
  }
  const perf = globalThis.performance;
  if (typeof perf.mark !== "function") {
    perf.mark = function mark(name, options) {
      const startTime = options && options.startTime != null ? Number(options.startTime) : nowMs();
      return emitPerfEntry(new PerformanceEntry(name, "mark", startTime, 0));
    };
  }
  if (typeof perf.measure !== "function") {
    perf.measure = function measure(name, startOrOptions, endMark) {
      let start = 0;
      let end = nowMs();
      const lookup = (label) => {
        for (let i = perfBuffer.length - 1; i >= 0; i--) {
          if (perfBuffer[i].name === label) return perfBuffer[i].startTime;
        }
        return 0;
      };
      if (startOrOptions && typeof startOrOptions === "object") {
        start =
          typeof startOrOptions.start === "number"
            ? startOrOptions.start
            : typeof startOrOptions.start === "string"
            ? lookup(startOrOptions.start)
            : 0;
        if (typeof startOrOptions.duration === "number") {
          end = start + startOrOptions.duration;
        } else if (typeof startOrOptions.end === "number") {
          end = startOrOptions.end;
        } else if (typeof startOrOptions.end === "string") {
          end = lookup(startOrOptions.end);
        }
      } else {
        if (typeof startOrOptions === "string") start = lookup(startOrOptions);
        if (typeof endMark === "string") end = lookup(endMark);
      }
      return emitPerfEntry(new PerformanceEntry(name, "measure", start, Math.max(0, end - start)));
    };
  }
  if (typeof perf.getEntries !== "function") {
    perf.getEntries = () => perfBuffer.slice();
  }
  if (typeof perf.getEntriesByType !== "function") {
    perf.getEntriesByType = (type) => perfBuffer.filter((e) => e.entryType === type);
  }
  if (typeof perf.getEntriesByName !== "function") {
    perf.getEntriesByName = (name, type) =>
      perfBuffer.filter((e) => e.name === name && (type === undefined || e.entryType === type));
  }
  if (typeof perf.clearMarks !== "function") {
    perf.clearMarks = (name) => {
      for (let i = perfBuffer.length - 1; i >= 0; i--) {
        if (perfBuffer[i].entryType === "mark" && (name === undefined || perfBuffer[i].name === name)) {
          perfBuffer.splice(i, 1);
        }
      }
    };
  }
  if (typeof perf.clearMeasures !== "function") {
    perf.clearMeasures = (name) => {
      for (let i = perfBuffer.length - 1; i >= 0; i--) {
        if (perfBuffer[i].entryType === "measure" && (name === undefined || perfBuffer[i].name === name)) {
          perfBuffer.splice(i, 1);
        }
      }
    };
  }

  // --- Wire layout, scroll, and resize dispatches ---

  function checkAllIntersectionObservers() {
    for (const obs of Array.from(intersectionObservers)) {
      obs._check();
    }
  }

  function checkAllResizeObservers() {
    for (const obs of Array.from(resizeObservers)) {
      obs._check();
    }
  }

  // Runs after animation callbacks, which may themselves register observers.
  onDispatch("frame", () => resizeObservers.size > 0 || intersectionObservers.size > 0);

  onDispatch("layout", () => {
    checkAllResizeObservers();
    checkAllIntersectionObservers();
  });

  onDispatch("scroll", () => {
    checkAllIntersectionObservers();
  });

  onDispatch("resize", () => {
    checkAllResizeObservers();
    checkAllIntersectionObservers();
  });
})();
