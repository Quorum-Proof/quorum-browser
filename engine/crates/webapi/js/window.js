(() => {
  "use strict";

  const I = globalThis.__anvil_i;
  const anvil = globalThis.__anvil;
  const define = I.define.bind(I);
  function applyDocumentInfo(doc, info) {
    if (!doc || !Array.isArray(info) || typeof I.getMeta !== "function") return;
    const meta = I.getMeta(doc);
    [meta.quirks, meta.characterSet, meta.scriptingEnabled] = info;
  }
  if (typeof anvil.document_info === "function") applyDocumentInfo(globalThis.document, anvil.document_info());

  const enqueue =
    typeof globalThis.queueMicrotask === "function"
      ? (fn) => globalThis.queueMicrotask(fn)
      : (fn) => Promise.resolve().then(fn);

  const cloneValue =
    typeof I.clone === "function"
      ? I.clone
      : (v) => (v === undefined ? undefined : JSON.parse(JSON.stringify(v)));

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
          constructor(type, init = {}) {
            this.type = String(type);
            this.bubbles = Boolean(init.bubbles);
            this.cancelable = Boolean(init.cancelable);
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
            this.source = init.source !== undefined ? init.source : null;
            this.ports = init.ports ? Array.from(init.ports) : [];
          }
        };

  const PopStateEvent =
    typeof globalThis.PopStateEvent === "function"
      ? globalThis.PopStateEvent
      : class PopStateEvent extends BaseEvent {
          constructor(type, init = {}) {
            super(type, init);
            this.state = init.state !== undefined ? init.state : null;
          }
        };
  if (typeof globalThis.PopStateEvent !== "function") {
    define("PopStateEvent", PopStateEvent);
  }

  const HashChangeEvent =
    typeof globalThis.HashChangeEvent === "function"
      ? globalThis.HashChangeEvent
      : class HashChangeEvent extends BaseEvent {
          constructor(type, init = {}) {
            super(type, init);
            this.oldURL = init.oldURL !== undefined ? String(init.oldURL) : "";
            this.newURL = init.newURL !== undefined ? String(init.newURL) : "";
          }
        };
  if (typeof globalThis.HashChangeEvent !== "function") {
    define("HashChangeEvent", HashChangeEvent);
  }

  // --- Window event methods (reuse events.js if already installed) ---

  if (typeof globalThis.addEventListener !== "function") {
    const windowTarget = new BaseEventTarget();
    globalThis.addEventListener = windowTarget.addEventListener.bind(windowTarget);
    globalThis.removeEventListener = windowTarget.removeEventListener.bind(windowTarget);
    globalThis.dispatchEvent = windowTarget.dispatchEvent.bind(windowTarget);
  }

  function dispatchWindowEvent(ev) {
    if (typeof globalThis.dispatchEvent === "function") {
      return globalThis.dispatchEvent(ev);
    }
    return true;
  }

  // --- Self-references & basic window state ---

  let windowClosed = false;
  let windowName = "";

  for (const alias of ["window", "self", "top", "parent", "frames"]) {
    Object.defineProperty(globalThis, alias, {
      value: globalThis,
      writable: true,
      configurable: true,
      enumerable: false,
    });
  }

  Object.defineProperty(globalThis, "length", {
    value: 0,
    writable: true,
    configurable: true,
    enumerable: true,
  });

  Object.defineProperty(globalThis, "opener", {
    value: null,
    writable: true,
    configurable: true,
    enumerable: true,
  });

  Object.defineProperty(globalThis, "frameElement", {
    value: null,
    writable: false,
    configurable: true,
    enumerable: true,
  });

  Object.defineProperty(globalThis, "closed", {
    get: () => windowClosed,
    configurable: true,
    enumerable: true,
  });

  Object.defineProperty(globalThis, "name", {
    get: () => windowName,
    set: (v) => {
      windowName = String(v);
    },
    configurable: true,
    enumerable: true,
  });

  // --- Location ---

  function currentHref() {
    return String(anvil.location() || "about:blank");
  }

  function parsedLocation() {
    const href = currentHref();
    const p = anvil.url_parse(href, null);
    if (p) return p;
    return {
      href,
      protocol: "",
      username: "",
      password: "",
      host: "",
      hostname: "",
      port: "",
      pathname: "",
      search: "",
      hash: "",
      origin: "null",
    };
  }

  function stripHash(url) {
    const idx = url.indexOf("#");
    return idx === -1 ? url : url.slice(0, idx);
  }

  function applyUrlNavigation(newHref) {
    const oldHref = currentHref();
    if (newHref === oldHref) return;
    if (stripHash(newHref) === stripHash(oldHref)) {
      historyStack.length = historyIndex + 1;
      historyStack.push({ url: newHref, state: null });
      historyIndex = historyStack.length - 1;
      anvil.history_set(newHref, "push", historyIndex);
      enqueue(() => {
        dispatchWindowEvent(new HashChangeEvent("hashchange", { oldURL: oldHref, newURL: newHref }));
      });
    } else {
      anvil.navigate(newHref);
    }
  }

  function setUrlPart(part, value) {
    const oldHref = currentHref();
    const updated = anvil.url_set(oldHref, part, String(value));
    if (updated && updated.href) {
      applyUrlNavigation(updated.href);
    }
  }

  const ancestorOrigins = Object.freeze({
    length: 0,
    item: () => null,
    contains: () => false,
    [Symbol.iterator]: function* () {},
  });

  class Location {
    get href() {
      return parsedLocation().href;
    }
    set href(v) {
      const parsed = anvil.url_parse(String(v), currentHref());
      if (!parsed) throw makeDOMException("Invalid location URL", "SyntaxError");
      applyUrlNavigation(parsed.href);
    }

    get protocol() {
      return parsedLocation().protocol;
    }
    set protocol(v) {
      setUrlPart("protocol", v);
    }

    get host() {
      return parsedLocation().host;
    }
    set host(v) {
      setUrlPart("host", v);
    }

    get hostname() {
      return parsedLocation().hostname;
    }
    set hostname(v) {
      setUrlPart("hostname", v);
    }

    get port() {
      return parsedLocation().port;
    }
    set port(v) {
      setUrlPart("port", v);
    }

    get pathname() {
      return parsedLocation().pathname;
    }
    set pathname(v) {
      setUrlPart("pathname", v);
    }

    get search() {
      return parsedLocation().search;
    }
    set search(v) {
      setUrlPart("search", v);
    }

    get hash() {
      return parsedLocation().hash;
    }
    set hash(v) {
      setUrlPart("hash", v);
    }

    get origin() {
      return parsedLocation().origin;
    }

    get ancestorOrigins() {
      return ancestorOrigins;
    }

    assign(url) {
      const parsed = anvil.url_parse(String(url), currentHref());
      if (!parsed) throw makeDOMException(`Invalid URL: ${url}`, "SyntaxError");
      anvil.navigate(parsed.href);
    }

    replace(url) {
      const parsed = anvil.url_parse(String(url), currentHref());
      if (!parsed) throw makeDOMException(`Invalid URL: ${url}`, "SyntaxError");
      anvil.navigate(parsed.href);
    }

    reload() {
      anvil.navigate(currentHref());
    }

    toString() {
      return this.href;
    }
  }
  define("Location", Location);

  const locationObj = new Location();
  Object.defineProperty(globalThis, "location", {
    get: () => locationObj,
    set: (v) => {
      locationObj.href = v;
    },
    configurable: true,
    enumerable: true,
  });

  if (globalThis.document && !Object.getOwnPropertyDescriptor(globalThis.document, "location")) {
    Object.defineProperty(globalThis.document, "location", {
      get: () => locationObj,
      set: (v) => {
        locationObj.href = v;
      },
      configurable: true,
      enumerable: true,
    });
  }

  // --- History ---

  const historyStack = [{ url: currentHref(), state: null }];
  let historyIndex = 0;
  let scrollRestoration = "auto";

  function resolveHistoryUrl(url) {
    const cur = currentHref();
    if (url === undefined || url === null) return cur;
    const parsed = anvil.url_parse(String(url), cur);
    if (!parsed) {
      throw makeDOMException(`Failed to resolve history URL: ${url}`, "SecurityError");
    }
    const curParsed = anvil.url_parse(cur, null);
    if (curParsed && curParsed.origin && parsed.origin && curParsed.origin !== "null" && parsed.origin !== curParsed.origin) {
      throw makeDOMException(
        `A history state object with URL '${parsed.href}' cannot be created in a document with origin '${curParsed.origin}'.`,
        "SecurityError"
      );
    }
    return parsed.href;
  }

  class History {
    get length() {
      return historyStack.length;
    }

    get state() {
      const entry = historyStack[historyIndex];
      return entry ? cloneValue(entry.state) : null;
    }

    get scrollRestoration() {
      return scrollRestoration;
    }

    set scrollRestoration(val) {
      if (val === "auto" || val === "manual") {
        scrollRestoration = val;
      }
    }

    pushState(state, unused, url) {
      const targetUrl = resolveHistoryUrl(url);
      historyStack.length = historyIndex + 1;
      historyStack.push({ url: targetUrl, state: cloneValue(state) });
      historyIndex = historyStack.length - 1;
      anvil.history_set(targetUrl, "push", historyIndex);
    }

    replaceState(state, unused, url) {
      const targetUrl = resolveHistoryUrl(url);
      historyStack[historyIndex] = { url: targetUrl, state: cloneValue(state) };
      anvil.history_set(targetUrl, "replace", historyIndex);
    }

    go(delta = 0) {
      const d = Number(delta) | 0;
      if (d === 0) {
        locationObj.reload();
        return;
      }
      // The page owns the session history across documents; it answers through the "history" hook.
      if (typeof anvil.history_go === "function") {
        anvil.history_go(d);
        return;
      }
      const next = historyIndex + d;
      if (next < 0 || next >= historyStack.length) return;
      const oldHref = currentHref();
      historyIndex = next;
      const entry = historyStack[historyIndex];
      anvil.history_set(entry.url);
      enqueue(() => {
        dispatchWindowEvent(
          new PopStateEvent("popstate", { state: cloneValue(entry.state) })
        );
        if (entry.url !== oldHref && stripHash(entry.url) === stripHash(oldHref)) {
          dispatchWindowEvent(
            new HashChangeEvent("hashchange", { oldURL: oldHref, newURL: entry.url })
          );
        }
      });
    }

    back() {
      this.go(-1);
    }

    forward() {
      this.go(1);
    }
  }
  define("History", History);

  // A new fragment entry has null state and truncates any forward history.
  onDispatch("fragment_entry", (index) => {
    if (!Number.isInteger(index) || index < 0 || index > 10000) return;
    historyStack.length = index;
    historyStack.push({ url: currentHref(), state: null });
    historyIndex = index;
  });

  // The page moved to entry `index` of this document's stack; it has already set the URL.
  onDispatch("history", (index, oldHref) => {
    const i = Number(index) | 0;
    if (i < 0 || i > 10000) return;
    if (!historyStack[i]) historyStack[i] = { url: currentHref(), state: null };
    historyStack[i].url = currentHref();
    historyIndex = i;
    const entry = historyStack[i];
    dispatchWindowEvent(new PopStateEvent("popstate", { state: cloneValue(entry.state) }));
    const old = String(oldHref || "");
    if (old && entry.url !== old && stripHash(entry.url) === stripHash(old)) {
      dispatchWindowEvent(new HashChangeEvent("hashchange", { oldURL: old, newURL: entry.url }));
    }
  });

  const historyObj = new History();
  Object.defineProperty(globalThis, "history", {
    value: historyObj,
    writable: true,
    configurable: true,
    enumerable: true,
  });

  // --- Navigator, Clipboard, Permissions ---

  let pageClipboard = "";

  class Clipboard {
    writeText(text) {
      pageClipboard = String(text);
      return Promise.resolve();
    }

    readText() {
      return Promise.reject(
        makeDOMException("Clipboard read permission denied in Anvil.", "NotAllowedError")
      );
    }
  }
  define("Clipboard", Clipboard);

  class PermissionStatus extends BaseEventTarget {
    constructor(name, state) {
      super();
      this.name = String(name);
      this.state = String(state);
      this.onchange = null;
    }
  }
  define("PermissionStatus", PermissionStatus);

  class Permissions {
    query(descriptor) {
      if (!descriptor || typeof descriptor !== "object" || !descriptor.name) {
        return Promise.reject(new TypeError("Permission descriptor must have a 'name' property."));
      }
      const name = String(descriptor.name);
      return Promise.resolve(new PermissionStatus(name, "denied"));
    }
  }
  define("Permissions", Permissions);

  const clipboardObj = new Clipboard();
  const permissionsObj = new Permissions();

  class Navigator {
    get userAgent() {
      return "Anvil/0.1.0-preview.1";
    }
    get appName() {
      return "Anvil";
    }
    get appVersion() {
      return "0.1";
    }
    get product() {
      return "Anvil";
    }
    get vendor() {
      return "";
    }
    get platform() {
      return "Anvil";
    }
    get webdriver() {
      return true;
    }
    get language() {
      return "en-US";
    }
    get languages() {
      return Object.freeze(["en-US", "en"]);
    }
    get onLine() {
      return true;
    }
    get cookieEnabled() {
      return true;
    }
    get hardwareConcurrency() {
      return 1;
    }
    get maxTouchPoints() {
      return 0;
    }
    get pdfViewerEnabled() {
      return false;
    }
    get doNotTrack() {
      return null;
    }
    get clipboard() {
      return clipboardObj;
    }
    get permissions() {
      return permissionsObj;
    }
    javaEnabled() {
      return false;
    }
    sendBeacon(url, data) {
      if (typeof I.sendBeacon === "function") return I.sendBeacon(...arguments);
      if (typeof globalThis.fetch !== "function") return false;
      try {
        globalThis.fetch(String(url), { method: "POST", body: data, keepalive: true });
        return true;
      } catch (_) {
        return false;
      }
    }
  }
  define("Navigator", Navigator);

  const navigatorObj = new Navigator();
  Object.defineProperty(globalThis, "navigator", {
    value: navigatorObj,
    writable: true,
    configurable: true,
    enumerable: true,
  });

  // --- Screen & viewport sizes ---

  function readViewport() {
    const v = anvil.viewport();
    if (!v) return { width: 0, height: 0, scale: 1 };
    return {
      width: Number(v.width) || 0,
      height: Number(v.height) || 0,
      scale: Number(v.scale) || 1,
    };
  }

  function readScroll() {
    const s = anvil.scroll();
    if (!s) return { x: 0, y: 0 };
    if (Array.isArray(s)) return { x: Number(s[0]) || 0, y: Number(s[1]) || 0 };
    return { x: Number(s.x) || 0, y: Number(s.y) || 0 };
  }

  class Screen {
    get width() {
      return readViewport().width;
    }
    get height() {
      return readViewport().height;
    }
    get availWidth() {
      return readViewport().width;
    }
    get availHeight() {
      return readViewport().height;
    }
    get availLeft() {
      return 0;
    }
    get availTop() {
      return 0;
    }
    get colorDepth() {
      return 24;
    }
    get pixelDepth() {
      return 24;
    }
    get orientation() {
      const vp = readViewport();
      return {
        type: vp.width >= vp.height ? "landscape-primary" : "portrait-primary",
        angle: 0,
        addEventListener() {},
        removeEventListener() {},
        dispatchEvent: () => true,
      };
    }
  }
  define("Screen", Screen);

  Object.defineProperty(globalThis, "screen", {
    value: new Screen(),
    writable: true,
    configurable: true,
    enumerable: true,
  });

  Object.defineProperties(globalThis, {
    innerWidth: { get: () => readViewport().width, configurable: true, enumerable: true },
    innerHeight: { get: () => readViewport().height, configurable: true, enumerable: true },
    outerWidth: { get: () => readViewport().width, configurable: true, enumerable: true },
    outerHeight: { get: () => readViewport().height, configurable: true, enumerable: true },
    devicePixelRatio: { get: () => readViewport().scale || 1, configurable: true, enumerable: true },
    screenX: { value: 0, writable: true, configurable: true, enumerable: true },
    screenY: { value: 0, writable: true, configurable: true, enumerable: true },
    screenLeft: { value: 0, writable: true, configurable: true, enumerable: true },
    screenTop: { value: 0, writable: true, configurable: true, enumerable: true },
    scrollX: { get: () => readScroll().x, configurable: true, enumerable: true },
    scrollY: { get: () => readScroll().y, configurable: true, enumerable: true },
    pageXOffset: { get: () => readScroll().x, configurable: true, enumerable: true },
    pageYOffset: { get: () => readScroll().y, configurable: true, enumerable: true },
  });

  // --- Scroll functions ---

  function finiteOr(v, fallback) {
    const n = Number(v);
    return Number.isFinite(n) ? n : fallback;
  }

  function parseScrollArgs(a, b, isRelative) {
    const cur = readScroll();
    if (a !== null && typeof a === "object") {
      const dx = a.left !== undefined ? finiteOr(a.left, 0) : isRelative ? 0 : cur.x;
      const dy = a.top !== undefined ? finiteOr(a.top, 0) : isRelative ? 0 : cur.y;
      return isRelative ? { x: cur.x + dx, y: cur.y + dy } : { x: dx, y: dy };
    }
    if (isRelative) {
      return { x: cur.x + finiteOr(a, 0), y: cur.y + finiteOr(b, 0) };
    }
    return { x: finiteOr(a, 0), y: finiteOr(b, 0) };
  }

  function scrollTo(a, b) {
    const pos = parseScrollArgs(a, b, false);
    anvil.scroll_to(pos.x, pos.y);
  }

  function scrollBy(a, b) {
    const pos = parseScrollArgs(a, b, true);
    anvil.scroll_to(pos.x, pos.y);
  }

  globalThis.scroll = scrollTo;
  globalThis.scrollTo = scrollTo;
  globalThis.scrollBy = scrollBy;

  // --- Dialogs, open, close ---

  // A user's submit of a `method=dialog` form closes its dialog instead of navigating. The page
  // asks through the "submit" hook (html.js) and would then try to send the form, so finish here.
  const submitHook = I.hooks.dispatch.submit;
  if (typeof submitHook === "function") {
    I.hooks.dispatch.submit = (formId, subId) => {
      const ok = submitHook(formId, subId);
      if (ok !== true) return ok;
      const form = I.wrap(formId);
      const sub = subId === null || subId === undefined ? null : I.wrap(subId);
      const method = sub && sub.getAttribute && sub.getAttribute("formmethod") ? sub.formMethod : form && form.method;
      if (method !== "dialog") return ok;
      for (let cur = form.parentElement; cur; cur = cur.parentElement) {
        if (typeof globalThis.HTMLDialogElement === "function" && cur instanceof globalThis.HTMLDialogElement) {
          cur.close(sub && "value" in sub ? String(sub.value) : "");
          break;
        }
      }
      return false;
    };
  }

  // The script waits here until whoever drives the page answers, as in a real browser.
  const nativeDialog = typeof anvil.dialog === "function";

  globalThis.alert = function alert(message = "") {
    if (nativeDialog) { anvil.dialog("alert", String(message), ""); return; }
    anvil.console("info", `[alert] ${String(message)}`);
  };

  globalThis.confirm = function confirm(message = "") {
    if (nativeDialog) return anvil.dialog("confirm", String(message), "") === true;
    anvil.console("info", `[confirm] ${String(message)}`);
    return false;
  };

  globalThis.prompt = function prompt(message = "", defaultValue = "") {
    if (nativeDialog) {
      const v = anvil.dialog("prompt", String(message), String(defaultValue));
      return typeof v === "string" ? v : null;
    }
    anvil.console("info", `[prompt] ${String(message)} (default: ${String(defaultValue)})`);
    return null;
  };

  globalThis.open = function open(url = "" /*, target, features */) {
    if (url !== "" && !anvil.url_parse(String(url), currentHref())) {
      throw makeDOMException("Invalid window URL", "SyntaxError");
    }
    anvil.console("warn", `[window.open] not supported in Anvil: ${String(url)}`);
    return null;
  };

  globalThis.close = function close() {
    windowClosed = true;
    anvil.console("info", "[window.close]");
  };

  // --- postMessage ---

  globalThis.postMessage = function postMessage(message, targetOriginOrOptions /*, transfer */) {
    let targetOrigin = "/";
    if (typeof targetOriginOrOptions === "string") {
      targetOrigin = targetOriginOrOptions;
    } else if (targetOriginOrOptions && typeof targetOriginOrOptions === "object" && targetOriginOrOptions.targetOrigin !== undefined) {
      targetOrigin = String(targetOriginOrOptions.targetOrigin);
    }

    const origin = locationObj.origin;
    if (targetOrigin !== "*" && targetOrigin !== "/") {
      const parsedTarget = anvil.url_parse(targetOrigin, null);
      if (!parsedTarget) {
        throw makeDOMException(`Invalid target origin '${targetOrigin}'.`, "SyntaxError");
      }
      if (parsedTarget.origin && origin && parsedTarget.origin !== origin) {
        anvil.console("warn", `[postMessage] origin mismatch: target=${parsedTarget.origin} actual=${origin}`);
        return;
      }
    }

    const cloned = cloneValue(message);
    enqueue(() => {
      dispatchWindowEvent(
        new BaseMessageEvent("message", {
          data: cloned,
          origin,
          source: globalThis,
        })
      );
    });
  };

  // --- on* window handlers ---

  const ON_HANDLERS = [
    "abort", "afterprint", "beforeprint", "beforeunload", "blur", "canplay",
    "canplaythrough", "change", "click", "close", "contextmenu", "copy", "cut",
    "dblclick", "drag", "dragend", "dragenter", "dragleave", "dragover",
    "dragstart", "drop", "durationchange", "ended", "error", "focus",
    "formdata", "hashchange", "input", "invalid", "keydown", "keypress",
    "keyup", "languagechange", "load", "loadeddata", "loadedmetadata",
    "loadstart", "message", "messageerror", "mousedown", "mouseenter",
    "mouseleave", "mousemove", "mouseout", "mouseover", "mouseup", "offline",
    "online", "pagehide", "pageshow", "paste", "pause", "play", "playing",
    "popstate", "progress", "ratechange", "rejectionhandled", "reset",
    "resize", "scroll", "securitypolicyviolation", "seeked", "seeking",
    "select", "storage", "submit", "suspend", "timeupdate", "toggle",
    "unhandledrejection", "unload", "volumechange", "waiting", "wheel",
  ];

  const handlerStore = new Map();

  for (let i = 0; i < ON_HANDLERS.length; i++) {
    const type = ON_HANDLERS[i];
    const prop = "on" + type;
    if (Object.getOwnPropertyDescriptor(globalThis, prop)) continue;
    Object.defineProperty(globalThis, prop, {
      get() {
        const entry = handlerStore.get(type);
        return entry ? entry.fn : null;
      },
      set(val) {
        const prev = handlerStore.get(type);
        if (prev && typeof globalThis.removeEventListener === "function") {
          globalThis.removeEventListener(type, prev.wrapper);
        }
        if (typeof val !== "function") {
          handlerStore.delete(type);
          return;
        }
        const wrapper =
          type === "error"
            ? function (ev) {
                const res = val.call(
                  globalThis,
                  ev && ev.message !== undefined ? ev.message : ev,
                  ev && ev.filename !== undefined ? ev.filename : "",
                  ev && ev.lineno !== undefined ? ev.lineno : 0,
                  ev && ev.colno !== undefined ? ev.colno : 0,
                  ev && ev.error !== undefined ? ev.error : null
                );
                if (res === true && ev && typeof ev.preventDefault === "function") {
                  ev.preventDefault();
                }
              }
            : function (ev) {
                return val.call(globalThis, ev);
              };
        handlerStore.set(type, { fn: val, wrapper });
        if (typeof globalThis.addEventListener === "function") {
          globalThis.addEventListener(type, wrapper);
        }
      },
      configurable: true,
      enumerable: true,
    });
  }

  // Legacy Window named access is lower priority than existing APIs and
  // explicit assignments. Resolve IDs again on read so detached nodes vanish.
  const installedNames = new Set();
  function exposeName(name, frame = false) {
    if (!name || name.startsWith("__") || name in globalThis || installedNames.size >= 1024) return;
    installedNames.add(name);
    Object.defineProperty(globalThis, name, {
      configurable:true,
      get() {
        if (frame) {
          for (const el of document.getElementsByName(name)) {
            if (el.localName === "iframe" && el.contentWindow) return el.contentWindow;
          }
        }
        return document.getElementById(name) || undefined;
      },
      set(value) {
        Object.defineProperty(globalThis, name, { configurable:true, writable:true, enumerable:true, value });
      }
    });
  }

  function exposeElement(el) {
    if (el.localName === "iframe") exposeName(el.getAttribute("name"), true);
    exposeName(el.id);
  }
  I.exposeNamed = exposeElement;

  // Initial same-origin inline documents. HTTP frames stay with the CDP
  // loader. The owner and any queued load both refer to a single generation.
  let localFrameOpen = null;
  let localFrameClose = null;
  if (globalThis.HTMLIFrameElement && typeof anvil.blank_window === "function") {
    const proto = HTMLIFrameElement.prototype;
    const original = Object.getOwnPropertyDescriptor(proto, "contentWindow").get;
    const frames = new WeakMap();
    const blankCache = new WeakMap();
    const sandboxState = new WeakMap();
    const decorated = new WeakSet();
    let scriptsAllowed = false;
    // Bound simultaneous local frames. Retired elements release their slot
    // without making their document or queued callbacks current again.
    const liveFrames = new WeakSet();
    let remaining = 64;
    function reserveFrame(el) {
      if (liveFrames.has(el)) return true;
      if (!remaining) return false;
      liveFrames.add(el);
      remaining--;
      return true;
    }
    function releaseFrame(el) {
      if (liveFrames.delete(el)) remaining++;
      frames.delete(el);
      blankCache.delete(el);
      I.forgetBlankFrame(el);
    }
    let scriptDepth = 0;
    const permitted = el => el.isConnected && el.ownerDocument === document &&
      I.frameCanShareOrigin(el) && !el.hasAttribute("credentialless");
    const canRunScripts = el => scriptsAllowed && !el.hasAttribute("sandbox");
    const isBlankUrl = url => !url || /^about:blank(?:#.*)?$/i.test(url);
    const isLocalBlank = el => permitted(el) && !el.hasAttribute("srcdoc") &&
      isBlankUrl((el.getAttribute("src") || "").trim());

    function decorateWindow(el, child) {
      if (decorated.has(child)) return;
      decorated.add(child);
      for (const name of ["Node","Element","Document","HTMLElement","Event","EventTarget","CustomEvent",
                          "Text","NodeFilter","NodeIterator","TreeWalker","DOMParser","XMLSerializer",
                          "MutationObserver","URL","URLSearchParams","DOMException"]) {
        if (!child[name] && globalThis[name]) child[name] = globalThis[name];
      }
      if (!child.AbortSignal && globalThis.AbortController && globalThis.AbortSignal) {
        child.AbortController = globalThis.AbortController;
        child.AbortSignal = class extends globalThis.AbortSignal {
          static timeout(ms) {
            const delay = Number(ms);
            if (!Number.isFinite(delay) || delay < 0) throw new TypeError("Invalid timeout");
            const controller = new AbortController();
            setTimeout(() => {
              if (frames.get(el)?.window === child && permitted(el)) {
                controller.abort(new DOMException("signal timed out", "TimeoutError"));
              }
            }, delay);
            return controller.signal;
          }
        };
      }
      if (!child.addEventListener) {
        const target = typeof globalThis.EventTarget === "function" ? child : new BaseEventTarget();
        for (const method of ["addEventListener", "removeEventListener", "dispatchEvent"]) {
          child[method] = BaseEventTarget.prototype[method].bind(target);
        }
        let onloadFn = null;
        let onloadWrap = null;
        Object.defineProperty(child, "onload", {
          get() { return onloadFn; },
          set(val) {
            if (onloadWrap) {
              child.removeEventListener("load", onloadWrap);
              onloadWrap = null;
            }
            if (typeof val !== "function") {
              onloadFn = null;
              return;
            }
            onloadFn = val;
            onloadWrap = (ev) => val.call(child, ev);
            child.addEventListener("load", onloadWrap);
          },
          configurable: true,
          enumerable: true,
        });
      }
    }

    function ensureBlankFrame(el) {
      if (!isLocalBlank(el)) return null;
      const existing = frames.get(el);
      if (existing && !existing.remote && existing.html === null) return existing;
      let child = blankCache.get(el);
      if (!child) {
        if (!reserveFrame(el)) return null;
        child = original.call(el);
        if (!child) { releaseFrame(el); return null; }
        I.getMeta(child.document).scriptingEnabled = canRunScripts(el);
        blankCache.set(el, child);
        decorateWindow(el, child);
      }
      const state = { html: null, window: child, scheduled: false };
      frames.set(el, state);
      return state;
    }

    function activeLocalFrameForDoc(doc) {
      if (!doc || doc === globalThis.document) return null;
      const win = doc.defaultView;
      if (!win || typeof win !== "object") return null;
      const el = win.frameElement;
      if (!el || !(el instanceof globalThis.HTMLIFrameElement)) return null;
      if (!permitted(el)) return null;
      let state = frames.get(el);
      if (!state && isLocalBlank(el)) state = ensureBlankFrame(el);
      if (!state || state.remote) return null;
      if (state.window !== win || state.window.document !== doc) return null;
      if (state.html === null && !isLocalBlank(el)) return null;
      return { el, state };
    }

    function runFrameScripts(el, state, doc) {
      if (!canRunScripts(el) || scriptDepth >= 8) return;
      scriptDepth++;
      const docMeta = typeof I.getMeta === "function" ? I.getMeta(doc) : null;
      try {
        for (const script of Array.from(doc.querySelectorAll("script"))) {
          if (frames.get(el) !== state || !permitted(el) || !canRunScripts(el)) return;
          const type = (script.getAttribute("type") || "").trim().toLowerCase();
          if (script.hasAttribute("src") || script.hasAttribute("href") || script.hasAttribute("xlink:href") ||
              (type && !/^(application|text)\/(java|ecma)script$/.test(type))) continue;
          if (!doc.contains(script)) continue;
          const prevCurrent = docMeta ? docMeta.currentScript : null;
          const prevAnchor = docMeta ? docMeta.writeAnchor : null;
          if (docMeta) {
            docMeta.currentScript = script;
            docMeta.writeAnchor = script;
          }
          try { state.window.eval(script.textContent); }
          catch (error) { I.reportError(error); }
          finally {
            if (docMeta) {
              docMeta.currentScript = prevCurrent;
              docMeta.writeAnchor = prevAnchor;
            }
          }
        }
      } finally {
        scriptDepth--;
      }
    }

    function current(el) {
      if (!permitted(el)) return null;
      const state = frames.get(el);
      if (state?.remote) {
        if (el.hasAttribute("srcdoc") || el.getAttribute("src") !== state.src) return null;
        return state.window;
      }
      if (state?.blob) return el.getAttribute("src") === state.src && !el.hasAttribute("srcdoc") ? state.window : null;
      if (!el.hasAttribute("srcdoc")) {
        if (!isBlankUrl((el.getAttribute("src") || "").trim())) return null;
        return ensureBlankFrame(el)?.window || null;
      }
      return state?.window || null;
    }
    Object.defineProperties(proto, {
      contentWindow: { configurable: true, get() { return current(this); } },
      contentDocument: { configurable: true, get() { return current(this)?.document || null; } },
    });

    function finish(el, state) {
      if (frames.get(el) !== state || !permitted(el)) return;
      if (state.html !== null) {
        const doc = state.window.document;
        runFrameScripts(el, state, doc);
        if (frames.get(el) !== state || !permitted(el)) return;
        doc.dispatchEvent(lifecycleEvent("DOMContentLoaded", { bubbles:true }));
        if (frames.get(el) !== state || !permitted(el)) return;
        const winLoad = lifecycleEvent("load");
        Object.defineProperty(winLoad, "target", { value: doc, configurable: true });
        state.window.dispatchEvent(winLoad);
      }
      if (frames.get(el) === state && permitted(el)) {
        el.dispatchEvent(lifecycleEvent("load"));
      }
    }

    function finishStream(el, state, doc) {
      if (frames.get(el) !== state || !activeLocalFrameForDoc(doc)) return;
      const docMeta = typeof I.getMeta === "function" ? I.getMeta(doc) : null;
      if (docMeta && docMeta.readyState === "loading") {
        docMeta.readyState = "interactive";
        doc.dispatchEvent(lifecycleEvent("readystatechange"));
      }
      if (frames.get(el) !== state || !activeLocalFrameForDoc(doc)) return;
      doc.dispatchEvent(lifecycleEvent("DOMContentLoaded", { bubbles: true }));
      if (frames.get(el) !== state || !activeLocalFrameForDoc(doc)) return;
      if (docMeta && docMeta.readyState !== "complete") {
        docMeta.readyState = "complete";
        doc.dispatchEvent(lifecycleEvent("readystatechange"));
      }
      if (frames.get(el) !== state || !activeLocalFrameForDoc(doc)) return;
      if (canRunScripts(el) && !state.window.onload) {
        const code = doc.body?.getAttribute?.("onload");
        if (code && typeof state.window.Function === "function") {
          try {
            const fn = state.window.Function("event", code);
            state.bodyOnload = fn;
            state.window.onload = fn;
          } catch (error) { I.reportError(error); }
        }
      }
      const winLoad = lifecycleEvent("load");
      Object.defineProperty(winLoad, "target", { value: doc, configurable: true });
      state.window.dispatchEvent(winLoad);
      if (frames.get(el) === state && activeLocalFrameForDoc(doc)) {
        el.dispatchEvent(lifecycleEvent("load"));
      }
    }

    localFrameOpen = (doc) => {
      const found = activeLocalFrameForDoc(doc);
      if (!found) return;
      const { el, state } = found;
      if (state.bodyOnload && state.window.onload === state.bodyOnload) {
        state.window.onload = null;
      }
      frames.set(el, { ...state, scheduled: true });
    };

    localFrameClose = (doc) => {
      const found = activeLocalFrameForDoc(doc);
      if (!found) return false;
      const { el, state } = found;
      const next = { ...state, scheduled: true };
      frames.set(el, next);
      const docMeta = typeof I.getMeta === "function" ? I.getMeta(doc) : null;
      if (docMeta && docMeta.readyState !== "interactive") {
        docMeta.readyState = "interactive";
        doc.dispatchEvent(lifecycleEvent("readystatechange"));
      }
      if (frames.get(el) !== next || !activeLocalFrameForDoc(doc)) return true;
      runFrameScripts(el, next, doc);
      if (frames.get(el) === next && activeLocalFrameForDoc(doc)) {
        enqueue(() => finishStream(el, next, doc));
      }
      return true;
    };

    function connect(el) {
      const sandbox = el.getAttribute("sandbox");
      if (sandboxState.has(el) && sandboxState.get(el) !== sandbox) {
        releaseFrame(el);
      }
      sandboxState.set(el, sandbox);
      if (!permitted(el)) { releaseFrame(el); return; }
      let html = el.getAttribute("srcdoc");
      const url = (el.getAttribute("src") || "").trim();
      let blob = false;
      if (html == null && /^blob:/i.test(url)) {
        if (frames.get(el)?.blob && frames.get(el).src === el.getAttribute("src")) return;
        releaseFrame(el);
        let target;
        try { target = new URL(url); } catch { return; }
        if (target.origin === "null" || target.origin !== locationObj.origin) return;
        const object = I.blobUrls?.get(target.href.split("#", 1)[0]);
        const bytes = object && I.blobBytes?.(object);
        if (!bytes || bytes.byteLength > 1048576 || object.type.split(";", 1)[0].trim() !== "text/html") return;
        html = I.utf8Decode(bytes);
        blob = true;
      }
      if (html == null && !isBlankUrl(url)) {
        // Expose only an empty initial document until CDP supplies the
        // approved response. This code never fetches or replays the page.
        const src = el.getAttribute("src");
        if (frames.get(el)?.src === src) return;
        releaseFrame(el);
        let target;
        try { target = new URL(url, document.baseURI); } catch { return; }
        if (!/^https?:$/.test(target.protocol) || target.origin !== locationObj.origin ||
            target.username || target.password || !reserveFrame(el)) return;
        const doc = document.implementation.createHTMLDocument();
        const initial = {document:doc, frameElement:el, parent:globalThis, name:el.name};
        Object.defineProperty(doc, "defaultView", {value:initial});
        frames.set(el, {remote:true, src, window:initial});
        return;
      }
      if (html == null) {
        const prev = frames.get(el);
        if (prev && !prev.remote && prev.html === null) {
          if (prev.scheduled) return;
          prev.scheduled = true;
          enqueue(() => finish(el, prev));
          return;
        }
        frames.delete(el);
        const state = ensureBlankFrame(el);
        if (!state) {
          el.dispatchEvent(new BaseEvent("error"));
          return;
        }
        state.scheduled = true;
        enqueue(() => finish(el, state));
        return;
      }
      if (!blob && !frames.get(el)?.blob && frames.get(el)?.html === html) return;
      releaseFrame(el);
      if (html.length > 1048576 || !reserveFrame(el)) {
        el.dispatchEvent(new BaseEvent("error"));
        return;
      }
      const doc = I.parseFrameDocument(html, canRunScripts(el));
      const child = anvil.blank_window();
      if (!child) { releaseFrame(el); return; }
      Object.defineProperties(child, {
        window: {value:child}, self:{value:child}, document:{value:doc},
        parent:{value:globalThis}, top:{value:globalThis.top},
        frameElement:{value:el}, name:{value:el.name, writable:true},
        origin:{value:locationObj.origin}
      });
      const address = blob ? url : "about:srcdoc";
      Object.defineProperties(doc, {
        defaultView:{value:child}, URL:{value:address},
        documentURI:{value:address}, baseURI:{value:blob ? url : document.baseURI}
      });
      decorateWindow(el, child);
      const state = { html, window:child, scheduled:true, blob, src:blob ? el.getAttribute("src") : undefined };
      frames.set(el, state);
      enqueue(() => finish(el, state));
    }

    // The attached frame owns its live runtime. The synchronous view is
    // a parsed copy at commit time. It must not run the child scripts again.
    I.commitFrameView = (el, proxy, url, markup, info) => {
      if (!permitted(el) || el.hasAttribute("srcdoc")) return false;
      const target = new URL(url);
      if (!/^https?:$/.test(target.protocol) || target.origin !== locationObj.origin) return false;
      const doc = markup == null ? null : I.parseFrameDocument(markup, info?.[2] === true && !el.hasAttribute("sandbox"));
      applyDocumentInfo(doc, info);
      if (doc) Object.defineProperties(doc, {
        defaultView:{value:proxy}, URL:{value:url}, documentURI:{value:url}
      });
      Object.defineProperties(proxy, {
        document:{value:doc, configurable:true}, frameElement:{value:el, configurable:true},
        name:{value:el.name, configurable:true}, parent:{value:globalThis, configurable:true}
      });
      frames.set(el, {remote:true, src:el.getAttribute("src"), window:proxy});
      return true;
    };
    I.localFrame = connect;
    I.removeLocalFrame = releaseFrame;
    let indexedBody = false;
    onDispatch("script", node => {
      if (node == null) return;
      scriptsAllowed = true;
      // One early pass for inline parser scripts, then a final pass at
      // interactive. Never rescan the entire tree for every script.
      if (!indexedBody && document.body) {
        indexedBody = true;
        for (const el of document.querySelectorAll("[id], iframe[name]")) exposeElement(el);
      }
    });
    onDispatch("lifecycle", (phase, scripts) => {
      scriptsAllowed = !!scripts;
      if (phase === "interactive") {
        for (const el of document.querySelectorAll("[id], iframe")) {
          exposeElement(el);
          if (el.localName === "iframe") connect(el);
        }
      }
    });
  }

  function lifecycleEvent(type, init = {}) {
    return I.createTrustedEvent ? I.createTrustedEvent(BaseEvent, type, init) : new BaseEvent(type, init);
  }

  // --- document.readyState & lifecycle dispatch ---

  let readyState = "loading";
  I.readyState = readyState;

  function setReadyState(next) {
    if (readyState === next) return;
    readyState = next;
    I.readyState = next;
    if (globalThis.document && typeof globalThis.document.dispatchEvent === "function") {
      globalThis.document.dispatchEvent(lifecycleEvent("readystatechange"));
    }
  }

  const docTarget = globalThis.Document?.prototype || globalThis.document;
  if (docTarget) {
    const desc = Object.getOwnPropertyDescriptor(docTarget, "readyState");
    if (!desc || desc.configurable) {
      Object.defineProperty(docTarget, "readyState", {
        get() {
          if (this && this !== globalThis.document && typeof I.getMeta === "function") {
            return I.getMeta(this).readyState || "complete";
          }
          return readyState;
        },
        configurable: true,
        enumerable: true,
      });
    }
  }

  let mainStreamGen = 0;
  I.onDocumentOpen = (doc) => {
    if (doc === globalThis.document) {
      mainStreamGen++;
      setReadyState("loading");
      return;
    }
    if (localFrameOpen) localFrameOpen(doc);
  };
  I.onDocumentClose = (doc) => {
    if (doc === globalThis.document) {
      const gen = ++mainStreamGen;
      setReadyState("interactive");
      enqueue(() => {
        if (mainStreamGen !== gen) return;
        globalThis.document.dispatchEvent(lifecycleEvent("DOMContentLoaded", { bubbles: true }));
        if (mainStreamGen !== gen) return;
        setReadyState("complete");
        const load = lifecycleEvent("load");
        Object.defineProperty(load, "target", { value: globalThis.document, configurable: true });
        dispatchWindowEvent(load);
      });
      return;
    }
    if (localFrameClose && localFrameClose(doc)) return;
    if (doc && typeof I.getMeta === "function") {
      const m = I.getMeta(doc);
      if (m.readyState !== "complete") {
        m.readyState = "complete";
        doc.dispatchEvent(lifecycleEvent("readystatechange"));
      }
    }
  };

  // Initial document font readiness. Rust completes the stylesheet and
  // font queue before dispatching load, including failed font requests.
  let finishFonts;
  const fontReady = new Promise(resolve => { finishFonts = resolve; });
  const fonts = Object.freeze({
    get status() { return readyState === "complete" ? "loaded" : "loading"; },
    get ready() { return fontReady; }
  });
  if (globalThis.document && !("fonts" in globalThis.document)) {
    Object.defineProperty(globalThis.document, "fonts", { value: fonts, configurable: true });
  }

  onDispatch("lifecycle", (phase, scriptsEnabled) => {
    if (phase === "interactive") {
      setReadyState("interactive");
      return true;
    }
    if (phase === "DOMContentLoaded") {
      if (readyState === "loading") setReadyState("interactive");
      if (globalThis.document && typeof globalThis.document.dispatchEvent === "function") {
        globalThis.document.dispatchEvent(lifecycleEvent("DOMContentLoaded", { bubbles: true }));
      }
      return true;
    }
    if (phase === "load") {
      if (readyState === "loading") setReadyState("interactive");
      setReadyState("complete");
      finishFonts(fonts);
      // The body's load content attribute is a handler for the window.
      if (scriptsEnabled && !globalThis.onload) {
        const code = globalThis.document?.body?.getAttribute?.("onload");
        if (code) {
          try { globalThis.onload = new Function("event", code); }
          catch (e) { I.reportError(e); }
        }
      }
      const load = lifecycleEvent("load");
      Object.defineProperty(load, "target", { value:document, configurable:true });
      dispatchWindowEvent(load);
      if (typeof globalThis.PageTransitionEvent === "function" && I.createTrustedEvent) {
        const show = I.createTrustedEvent(PageTransitionEvent, "pageshow",
          { bubbles:true, cancelable:true, persisted:false });
        Object.defineProperty(show, "target", { value:document, configurable:true });
        dispatchWindowEvent(show);
      }
      if (typeof I.emitPerfEntry === "function") {
        I.emitPerfEntry({
          name: locationObj.href,
          entryType: "navigation",
          startTime: 0,
          duration: typeof anvil.now === "function" ? anvil.now() : 0,
        });
      }
      return true;
    }
    if (phase === "beforeunload") {
      const ev = new BaseEvent("beforeunload", { cancelable: true });
      return dispatchWindowEvent(ev);
    }
    return true;
  });

  onDispatch("resize", () => {
    dispatchWindowEvent(new BaseEvent("resize"));
  });

  onDispatch("scroll", () => {
    if (globalThis.document && typeof globalThis.document.dispatchEvent === "function") {
      // Bubbles from document to window, so window hears it once.
      globalThis.document.dispatchEvent(new BaseEvent("scroll", { bubbles: true }));
    } else {
      dispatchWindowEvent(new BaseEvent("scroll"));
    }
  });
})();
