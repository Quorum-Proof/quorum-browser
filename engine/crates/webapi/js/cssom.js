(() => {
  "use strict";

  const I = globalThis.__anvil_i || (globalThis.__anvil_i = {
    wrap: (id) => (id == null ? null : { __id: id }),
    id: (obj) => (obj && typeof obj === "object" ? obj.__id ?? null : null),
    classes: {},
    define(name, cls) {
      if (cls && cls.prototype && !(Symbol.toStringTag in cls.prototype)) {
        Object.defineProperty(cls.prototype, Symbol.toStringTag, {
          value: name,
          configurable: true,
        });
      }
      Object.defineProperty(globalThis, name, {
        value: cls,
        writable: true,
        configurable: true,
        enumerable: false,
      });
    },
    hooks: { dispatch: {} },
    reportError(e) {
      if (typeof globalThis.console?.error === "function") {
        globalThis.console.error(e);
      }
    },
  });

  const anvil = globalThis.__anvil;
  const define = I.define.bind(I);

  function onDispatch(kind, fn) {
    const d = (I.hooks && I.hooks.dispatch) || (I.hooks = { dispatch: {} }).dispatch;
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

  const MAX_CSS_LENGTH = 1024 * 1024;
  const MAX_DECLS = 4096;
  const MAX_RULES = 4096;
  const MAX_PARSE_DEPTH = 64;

  // --- Property name helpers ---

  const KNOWN_VENDOR_PREFIXES = /^-(webkit|moz|ms|o)-/i;
  const CAMEL_VENDOR_PREFIXES = /^(Webkit|Moz|Ms|O)([A-Z])/;

  function toDashed(prop) {
    const s = String(prop);
    if (s.startsWith("--")) return s;
    if (s === "cssFloat" || s === "float") return "float";
    return s
      .replace(CAMEL_VENDOR_PREFIXES, "-$1-$2")
      .replace(/[A-Z]/g, (m) => "-" + m.toLowerCase());
  }

  function toCamel(prop) {
    const s = String(prop);
    if (s.startsWith("--")) return s;
    if (s === "float") return "cssFloat";
    return s.toLowerCase().replace(/-([a-z])/g, (_, ch) => ch.toUpperCase());
  }

  function normalizePropName(prop) {
    const s = String(prop).trim();
    if (!s) return "";
    if (s.startsWith("--")) return s;
    const alias = I.flexAlias?.(s);
    if (alias) return alias;
    if (s.includes("-") || s === s.toUpperCase()) return s.toLowerCase();
    return toDashed(s).toLowerCase();
  }

  // --- Iterative CSS declaration & rule parsers ---

  function stripComments(css) {
    let out = "";
    let i = 0;
    const len = css.length;
    let quote = null;
    while (i < len) {
      const ch = css[i];
      if (quote) {
        out += ch;
        if (ch === "\\" && i + 1 < len) {
          out += css[++i];
        } else if (ch === quote) {
          quote = null;
        }
        i++;
        continue;
      }
      if (ch === '"' || ch === "'") {
        quote = ch;
        out += ch;
        i++;
        continue;
      }
      if (ch === "/" && css[i + 1] === "*") {
        const end = css.indexOf("*/", i + 2);
        if (end === -1) break;
        i = end + 2;
        continue;
      }
      out += ch;
      i++;
    }
    return out;
  }

  function splitDeclarations(text) {
    const parts = [];
    let start = 0;
    let depth = 0;
    let quote = null;
    const len = Math.min(text.length, MAX_CSS_LENGTH);
    for (let i = 0; i < len; i++) {
      const ch = text[i];
      if (quote) {
        if (ch === "\\" && i + 1 < len) {
          i++;
        } else if (ch === quote) {
          quote = null;
        }
        continue;
      }
      if (ch === '"' || ch === "'") {
        quote = ch;
      } else if (ch === "(") {
        depth++;
      } else if (ch === ")") {
        if (depth > 0) depth--;
      } else if (ch === ";" && depth === 0) {
        parts.push(text.slice(start, i));
        start = i + 1;
        if (parts.length >= MAX_DECLS) return parts;
      }
    }
    if (start < len && parts.length < MAX_DECLS) {
      parts.push(text.slice(start, len));
    }
    return parts;
  }

  function splitImportant(rawValue) {
    let val = rawValue.trim();
    // Search backwards ignoring trailing whitespace for !important outside quotes/parens.
    const match = /\s*!\s*important\s*$/i.exec(val);
    if (!match) return { value: val, priority: "" };
    // Ensure the match isn't inside a quoted string or parenthesis.
    const prefix = val.slice(0, match.index);
    let quote = null;
    let depth = 0;
    for (let i = 0; i < prefix.length; i++) {
      const ch = prefix[i];
      if (quote) {
        if (ch === "\\" && i + 1 < prefix.length) i++;
        else if (ch === quote) quote = null;
      } else if (ch === '"' || ch === "'") {
        quote = ch;
      } else if (ch === "(") {
        depth++;
      } else if (ch === ")" && depth > 0) {
        depth--;
      }
    }
    if (quote || depth !== 0) return { value: val, priority: "" };
    return { value: prefix.trim(), priority: "important" };
  }

  // Share the property grammar across style assignment, cssText, rules
  // and feature queries. Unsupported families keep the existing fallback.
  function specifiedValue(name, raw) {
    if (name.startsWith("--")) return raw;
    if (raw.length > MAX_CSS_LENGTH) return null;
    const value = (raw.includes("/*") ? stripComments(raw) : raw).trim();
    if (!value || value.length > MAX_CSS_LENGTH || !hasBalancedSyntax(value)) return null;
    const lower = value.toLowerCase();
    if (GLOBAL_KEYWORDS.has(lower)) return lower;
    if (/\b(?:var|env)\(/i.test(value)) return value;
    if (name.startsWith("grid")) {
      const grid = I.gridValue?.(name, value);
      if (grid !== undefined) return grid;
    }
    if (/^(?:flex|align-|justify-|place-|order$|(?:row-|column-)?gap$)/.test(name)) {
      const flex = I.flexValue?.(name, value);
      if (flex !== undefined) return flex;
    }
    if (Object.prototype.hasOwnProperty.call(ENUM_VALUES, name)) {
      return ENUM_VALUES[name].has(lower) ? lower : null;
    }
    return value;
  }

  const LONGHANDS = new Map([
    ["flex", ["flex-grow", "flex-shrink", "flex-basis"]],
    ["flex-flow", ["flex-direction", "flex-wrap"]],
    ["place-self", ["align-self", "justify-self"]],
    ["place-items", ["align-items", "justify-items"]],
    ["place-content", ["align-content", "justify-content"]],
    ["gap", ["row-gap", "column-gap"]],
  ]);
  function longhands(name) {
    if (name.startsWith("grid")) return I.gridLonghands?.(name);
    return LONGHANDS.get(name);
  }

  function expandValue(name, value, names) {
    if (/\b(?:var|env)\(/i.test(value)) return null;
    const parts = name.startsWith("grid") ? I.gridExpand?.(name, value) : I.flexExpand?.(name, value);
    return parts && names.every(k => typeof parts[k] === "string") ? names.map(k => parts[k]) : null;
  }

  function writeDeclaration(map, name, value, priority, cascading = false) {
    const names = longhands(name);
    const values = names && expandValue(name, value, names);
    const source = values ? { name, value, priority } : null;
    function put(key, val) {
      if (cascading && !priority && map.get(key)?.priority === "important") return;
      map.set(key, { value: val, priority, source });
    }
    if (!values) {
      if (names) {
        for (const key of names) {
          if (!cascading || priority || map.get(key)?.priority !== "important") map.delete(key);
        }
      }
      put(name, value);
    } else {
      if (cascading && !priority && map.get(name)?.priority === "important") return;
      map.delete(name);
      for (let i = 0; i < names.length; i++) put(names[i], values[i]);
    }
  }

  function readDeclaration(map, name) {
    const names = longhands(name);
    const direct = map.get(name);
    if (!names || direct) return direct;
    const parts = names.map(key => map.get(key));
    if (parts.some(p => !p || p.priority !== parts[0].priority)) return undefined;
    const { source, priority } = parts[0];
    if (source?.name === name && parts.every(p => p.source === source)) return source;
    const values = Object.fromEntries(names.map((key, i) => [key, parts[i].value]));
    const value = name.startsWith("grid") ? I.gridCompose(name, values) :
      I.flexSerializeShorthand(name, values);
    return value ? { value, priority } : undefined;
  }

  function deleteDeclaration(map, name) {
    const before = readDeclaration(map, name);
    map.delete(name);
    for (const key of longhands(name) || []) map.delete(key);
    return before?.value || "";
  }

  function parseStyleText(text) {
    const map = new Map();
    if (!text) return map;
    const cleaned = stripComments(String(text));
    const parts = splitDeclarations(cleaned);
    for (let i = 0; i < parts.length; i++) {
      const part = parts[i].trim();
      if (!part) continue;
      const colon = part.indexOf(":");
      if (colon <= 0) continue;
      const rawName = part.slice(0, colon).trim();
      if (!rawName) continue;
      const name = rawName.startsWith("--") ? rawName : normalizePropName(rawName.toLowerCase());
      if (!/^--[\w-]+$|^-?[a-zA-Z][\w-]*$/.test(name)) continue;
      const rawVal = part.slice(colon + 1);
      const declaration = splitImportant(rawVal);
      const priority = declaration.priority;
      const value = specifiedValue(name, declaration.value);
      if (value === null) continue;
      writeDeclaration(map, name, value, priority, true);
    }
    return map;
  }

  function serializeStyleMap(map) {
    if (map.size === 0) return "";
    const out = [];
    const emitted = new Set();
    const combined = new Set();
    for (let [name, entry] of map.entries()) {
      if (combined.has(name)) continue;
      // Rebuild the longest lossless Grid shorthand after individual
      // longhand edits, preserving priorities and pending substitutions.
      if (name.startsWith("grid-") && !map.has("all")) {
        for (const shorthand of ["grid", "grid-template"]) {
          const keys = longhands(shorthand);
          if (!keys?.includes(name) || map.has(shorthand) || keys.some(k => combined.has(k))) continue;
          const candidate = readDeclaration(map, shorthand);
          if (!candidate) continue;
          const parts = expandValue(shorthand, candidate.value, keys);
          if (!parts || !keys.every((key, i) => parts[i] === map.get(key)?.value)) continue;
          for (const key of keys) combined.add(key);
          name = shorthand;
          entry = candidate;
          break;
        }
      }
      const source = entry.source;
      if (source && longhands(source.name).every(key => map.get(key)?.source === source)) {
        if (emitted.has(source)) continue;
        emitted.add(source);
        name = source.name;
        entry = source;
      }
      out.push(
        entry.priority === "important"
          ? `${name}: ${entry.value} !important;`
          : `${name}: ${entry.value};`
      );
    }
    return out.join(" ");
  }

  function hasBalancedSyntax(value) {
    let quote = null;
    let parens = 0;
    let braces = 0;
    let brackets = 0;
    for (let i = 0; i < value.length; i++) {
      const ch = value[i];
      if (quote) {
        if (ch === "\\" && i + 1 < value.length) i++;
        else if (ch === quote) quote = null;
        continue;
      }
      if (ch === '"' || ch === "'") quote = ch;
      else if (ch === "(") parens++;
      else if (ch === ")") {
        if (--parens < 0) return false;
      } else if (ch === "{") braces++;
      else if (ch === "}") {
        if (--braces < 0) return false;
      } else if (ch === "[") brackets++;
      else if (ch === "]") {
        if (--brackets < 0) return false;
      }
    }
    return !quote && parens === 0 && braces === 0 && brackets === 0;
  }

  // --- CSSStyleDeclaration ---

  const DECL_INTERNAL = Symbol("anvil.decl");
  const STYLE_METHODS = new Set([
    "getPropertyValue",
    "getPropertyPriority",
    "setProperty",
    "removeProperty",
    "item",
    "toString",
  ]);
  const STYLE_PROPS = new Set(["cssText", "length", "parentRule", "cssFloat"]);

  function makeStyleProxy(target) {
    return new Proxy(target, {
      get(t, prop, receiver) {
        if (typeof prop === "symbol" || prop in t) {
          const val = Reflect.get(t, prop, receiver);
          if (typeof val === "function" && prop !== "constructor") {
            return val.bind(t);
          }
          return val;
        }
        if (typeof prop === "string") {
          if (/^\d+$/.test(prop)) {
            return t.item(Number(prop)) || undefined;
          }
          if (prop === "cssFloat" || prop === "float") {
            return t.getPropertyValue("float");
          }
          if (prop.startsWith("--") || /^[a-zA-Z-]+$/.test(prop)) {
            return t.getPropertyValue(prop);
          }
        }
        return undefined;
      },
      set(t, prop, value, receiver) {
        if (typeof prop === "symbol" || prop === "cssText" || prop === "parentRule") {
          return Reflect.set(t, prop, value, receiver);
        }
        if (prop === "length" || STYLE_METHODS.has(prop)) {
          return false;
        }
        if (typeof prop === "string") {
          if (prop === "cssFloat" || prop === "float") {
            t.setProperty("float", value == null ? "" : String(value));
            return true;
          }
          if (prop.startsWith("--") || /^[a-zA-Z-]+$/.test(prop)) {
            t.setProperty(prop, value == null ? "" : String(value));
            return true;
          }
        }
        return Reflect.set(t, prop, value, receiver);
      },
      deleteProperty(t, prop) {
        if (typeof prop === "string" && !STYLE_METHODS.has(prop) && !STYLE_PROPS.has(prop)) {
          t.removeProperty(prop);
          return true;
        }
        return false;
      },
      has(t, prop) {
        if (prop in t) return true;
        if (typeof prop === "string") {
          if (/^\d+$/.test(prop)) return Number(prop) < t.length;
          return t[DECL_INTERNAL].hasProp(prop);
        }
        return false;
      },
      ownKeys(t) {
        const keys = new Set(Reflect.ownKeys(t));
        const names = t[DECL_INTERNAL].keys();
        for (let i = 0; i < names.length; i++) {
          keys.add(String(i));
          keys.add(names[i]);
          if (!names[i].startsWith("--")) {
            keys.add(toCamel(names[i]));
          }
        }
        return Array.from(keys);
      },
      getOwnPropertyDescriptor(t, prop) {
        const desc = Reflect.getOwnPropertyDescriptor(t, prop);
        if (desc) return desc;
        if (typeof prop === "string") {
          if (/^\d+$/.test(prop)) {
            const idx = Number(prop);
            if (idx < t.length) {
              return { value: t.item(idx), enumerable: true, configurable: true, writable: false };
            }
          } else if (t[DECL_INTERNAL].hasProp(prop)) {
            return {
              value: t.getPropertyValue(prop),
              enumerable: true,
              configurable: true,
              writable: !t[DECL_INTERNAL].readOnly,
            };
          }
        }
        return undefined;
      },
    });
  }

  class CSSStyleDeclaration {
    constructor(backend) {
      if (!backend) {
        throw new TypeError("Illegal constructor");
      }
      this[DECL_INTERNAL] = backend;
      this._parentRule = backend.parentRule || null;
      return makeStyleProxy(this);
    }

    get cssText() {
      return this[DECL_INTERNAL].getCssText();
    }

    set cssText(value) {
      this[DECL_INTERNAL].setCssText(value == null ? "" : String(value));
    }

    get length() {
      return this[DECL_INTERNAL].keys().length;
    }

    get parentRule() {
      return this._parentRule;
    }

    get cssFloat() {
      return this.getPropertyValue("float");
    }

    set cssFloat(v) {
      this.setProperty("float", v == null ? "" : String(v));
    }

    item(index) {
      const i = Number(index) >>> 0;
      const keys = this[DECL_INTERNAL].keys();
      return i < keys.length ? keys[i] : "";
    }

    getPropertyValue(prop) {
      const name = normalizePropName(prop);
      if (!name) return "";
      return this[DECL_INTERNAL].getValue(name);
    }

    getPropertyPriority(prop) {
      const name = normalizePropName(prop);
      if (!name) return "";
      return this[DECL_INTERNAL].getPriority(name);
    }

    setProperty(prop, value, priority = "") {
      if (this[DECL_INTERNAL].readOnly) {
        throw makeDOMException("Computed styles are read-only.", "NoModificationAllowedError");
      }
      const name = normalizePropName(prop);
      if (!name || !/^--[\w-]+$|^-?[a-zA-Z][\w-]*$/.test(name)) return;
      const prio = priority == null ? "" : String(priority).toLowerCase();
      if (prio !== "" && prio !== "important") return;
      if (value === null || value === undefined) {
        this[DECL_INTERNAL].remove(name);
        return;
      }
      const str = String(value);
      if (str === "") {
        this[DECL_INTERNAL].remove(name);
        return;
      }
      // CSSOM: !important inside value argument causes setProperty to be ignored.
      if (/!\s*important\s*$/i.test(str) && !name.startsWith("--")) {
        const parsed = splitImportant(str);
        if (parsed.priority === "important") return;
      }
      const parsed = specifiedValue(name, str.trim());
      if (parsed !== null) this[DECL_INTERNAL].set(name, parsed, prio);
    }

    removeProperty(prop) {
      if (this[DECL_INTERNAL].readOnly) {
        throw makeDOMException("Computed styles are read-only.", "NoModificationAllowedError");
      }
      const name = normalizePropName(prop);
      if (!name) return "";
      return this[DECL_INTERNAL].remove(name);
    }

    toString() {
      return this.cssText;
    }

    [Symbol.iterator]() {
      const keys = this[DECL_INTERNAL].keys().slice();
      let i = 0;
      return {
        next() {
          if (i < keys.length) return { value: keys[i++], done: false };
          return { value: undefined, done: true };
        },
      };
    }
  }

  define("CSSStyleDeclaration", CSSStyleDeclaration);

  function createMapBackend(initialText, parentRule, onChange) {
    let map = parseStyleText(initialText);
    function publish(next) {
      const before = map;
      map = next;
      // A native rejection must leave both the rule and the cascade intact.
      try { onChange?.(); }
      catch (err) { map = before; throw err; }
    }
    return {
      readOnly: false,
      parentRule: parentRule || null,
      getValue(name) {
        const entry = readDeclaration(map, name);
        return entry ? entry.value : "";
      },
      getPriority(name) {
        const entry = readDeclaration(map, name);
        return entry ? entry.priority : "";
      },
      set(name, value, priority) {
        const next = new Map(map);
        writeDeclaration(next, name, value, priority);
        publish(next);
      },
      remove(name) {
        const next = new Map(map);
        const prev = deleteDeclaration(next, name);
        if (next.size !== map.size) publish(next);
        return prev;
      },
      keys() {
        return Array.from(map.keys());
      },
      hasProp(prop) {
        const name = normalizePropName(prop);
        return map.has(name) || KNOWN_PROPERTIES.has(name);
      },
      getCssText() {
        return serializeStyleMap(map);
      },
      setCssText(text) {
        publish(parseStyleText(text));
      },
    };
  }

  const elementStyleCache = new WeakMap();

  function createElementStyle(element) {
    const nodeId = I.id(element);
    if (nodeId == null) {
      throw new TypeError("createStyleDeclaration requires a DOM Element node");
    }
    if (elementStyleCache.has(element)) {
      return elementStyleCache.get(element);
    }

    let lastAttr = null;
    let map = new Map();

    function syncFromAttr() {
      const current = anvil.attr(nodeId, "style");
      const norm = current == null ? null : String(current);
      if (norm !== lastAttr) {
        lastAttr = norm;
        map = parseStyleText(norm || "");
      }
    }

    function syncToAttr() {
      const serialized = serializeStyleMap(map);
      lastAttr = serialized;
      anvil.set_attr(nodeId, "style", serialized);
    }

    const backend = {
      readOnly: false,
      parentRule: null,
      getValue(name) {
        syncFromAttr();
        const entry = readDeclaration(map, name);
        return entry ? entry.value : "";
      },
      getPriority(name) {
        syncFromAttr();
        const entry = readDeclaration(map, name);
        return entry ? entry.priority : "";
      },
      set(name, value, priority) {
        syncFromAttr();
        writeDeclaration(map, name, value, priority);
        syncToAttr();
      },
      remove(name) {
        syncFromAttr();
        const size = map.size;
        const prev = deleteDeclaration(map, name);
        if (size !== map.size) syncToAttr();
        return prev;
      },
      keys() {
        syncFromAttr();
        return Array.from(map.keys());
      },
      hasProp(prop) {
        syncFromAttr();
        const name = normalizePropName(prop);
        return KNOWN_PROPERTIES.has(name) || map.has(name);
      },
      getCssText() {
        syncFromAttr();
        return serializeStyleMap(map);
      },
      setCssText(text) {
        map = parseStyleText(text);
        syncToAttr();
      },
    };

    const decl = new CSSStyleDeclaration(backend);
    elementStyleCache.set(element, decl);
    return decl;
  }

  I.createStyleDeclaration = createElementStyle;

  // Attach lazy `style` accessor on Element.prototype if dom.js did not already define one.
  if (globalThis.Element && globalThis.Element.prototype) {
    const desc = Object.getOwnPropertyDescriptor(globalThis.Element.prototype, "style");
    if (!desc) {
      Object.defineProperty(globalThis.Element.prototype, "style", {
        get() {
          return createElementStyle(this);
        },
        set(value) {
          createElementStyle(this).cssText = value == null ? "" : String(value);
        },
        configurable: true,
        enumerable: true,
      });
    }
  }

  // --- getComputedStyle ---

  function getComputedStyle(element /*, pseudoElt */) {
    const nodeId = I.id(element);
    if (nodeId == null) {
      throw new TypeError("Failed to execute 'getComputedStyle': parameter 1 is not of type 'Element'.");
    }
    const backend = {
      readOnly: true,
      parentRule: null,
      getValue(name) {
        const v = anvil.computed(nodeId, name);
        return v == null ? "" : String(v);
      },
      getPriority() {
        return "";
      },
      set() {
        throw makeDOMException("Computed styles are read-only.", "NoModificationAllowedError");
      },
      remove() {
        throw makeDOMException("Computed styles are read-only.", "NoModificationAllowedError");
      },
      keys() {
        return [];
      },
      hasProp(prop) {
        const v = anvil.computed(nodeId, normalizePropName(prop));
        return v != null && v !== "";
      },
      getCssText() {
        return "";
      },
      setCssText() {
        throw makeDOMException("Computed styles are read-only.", "NoModificationAllowedError");
      },
    };
    return new CSSStyleDeclaration(backend);
  }

  Object.defineProperty(globalThis, "getComputedStyle", {
    value: getComputedStyle,
    writable: true,
    configurable: true,
    enumerable: true,
  });

  // --- CSS.escape and CSS.supports ---

  function cssEscape(value) {
    if (arguments.length === 0) {
      throw new TypeError("`CSS.escape` requires an argument.");
    }
    const str = String(value);
    const len = str.length;
    let index = -1;
    let result = "";
    const firstCodeUnit = str.charCodeAt(0);

    if (len === 1 && firstCodeUnit === 0x002d) {
      return "\\" + str;
    }

    while (++index < len) {
      const codeUnit = str.charCodeAt(index);
      if (codeUnit === 0x0000) {
        result += "\uFFFD";
        continue;
      }
      if (
        (codeUnit >= 0x0001 && codeUnit <= 0x001f) ||
        codeUnit === 0x007f ||
        (index === 0 && codeUnit >= 0x0030 && codeUnit <= 0x0039) ||
        (index === 1 && codeUnit >= 0x0030 && codeUnit <= 0x0039 && firstCodeUnit === 0x002d)
      ) {
        result += "\\" + codeUnit.toString(16) + " ";
        continue;
      }
      if (
        codeUnit >= 0x0080 ||
        codeUnit === 0x002d ||
        codeUnit === 0x005f ||
        (codeUnit >= 0x0030 && codeUnit <= 0x0039) ||
        (codeUnit >= 0x0041 && codeUnit <= 0x005a) ||
        (codeUnit >= 0x0061 && codeUnit <= 0x007a)
      ) {
        result += str.charAt(index);
        continue;
      }
      result += "\\" + str.charAt(index);
    }
    return result;
  }

  const KNOWN_PROPERTIES = new Set([
    "accent-color", "align-content", "align-items", "align-self", "all",
    "animation", "animation-delay", "animation-direction", "animation-duration",
    "animation-fill-mode", "animation-iteration-count", "animation-name",
    "animation-play-state", "animation-timing-function", "appearance",
    "aspect-ratio", "backdrop-filter", "backface-visibility", "background",
    "background-attachment", "background-blend-mode", "background-clip",
    "background-color", "background-image", "background-origin",
    "background-position", "background-position-x", "background-position-y",
    "background-repeat", "background-size", "block-size", "border",
    "border-block", "border-block-color", "border-block-end",
    "border-block-start", "border-block-style", "border-block-width",
    "border-bottom", "border-bottom-color", "border-bottom-left-radius",
    "border-bottom-right-radius", "border-bottom-style", "border-bottom-width",
    "border-collapse", "border-color", "border-image", "border-inline",
    "border-left", "border-left-color", "border-left-style", "border-left-width",
    "border-radius", "border-right", "border-right-color", "border-right-style",
    "border-right-width", "border-spacing", "border-style", "border-top",
    "border-top-color", "border-top-left-radius", "border-top-right-radius",
    "border-top-style", "border-top-width", "border-width", "bottom",
    "box-decoration-break", "box-shadow", "box-sizing", "break-after",
    "break-before", "break-inside", "caption-side", "caret-color", "clear",
    "clip", "clip-path", "color", "color-scheme", "column-count", "column-gap",
    "column-rule", "column-span", "column-width", "columns", "contain",
    "container", "container-name", "container-type", "content",
    "counter-increment", "counter-reset", "counter-set", "cursor", "direction",
    "display", "empty-cells", "fill", "filter", "flex", "flex-basis",
    "flex-direction", "flex-flow", "flex-grow", "flex-shrink", "flex-wrap",
    "float", "font", "font-family", "font-feature-settings", "font-kerning",
    "font-optical-sizing", "font-size", "font-stretch", "font-style",
    "font-variant", "font-variation-settings", "font-weight", "forced-color-adjust",
    "gap", "grid", "grid-area", "grid-auto-columns", "grid-auto-flow",
    "grid-auto-rows", "grid-column", "grid-column-end", "grid-column-start",
    "grid-row", "grid-row-end", "grid-row-start", "grid-template",
    "grid-template-areas", "grid-template-columns", "grid-template-rows",
    "height", "hyphens", "image-rendering", "inline-size", "inset",
    "inset-block", "inset-block-end", "inset-block-start", "inset-inline",
    "inset-inline-end", "inset-inline-start", "isolation", "justify-content",
    "justify-items", "justify-self", "left", "letter-spacing", "line-break",
    "line-height", "list-style", "list-style-image", "list-style-position",
    "list-style-type", "margin", "margin-block", "margin-block-end",
    "margin-block-start", "margin-bottom", "margin-inline", "margin-inline-end",
    "margin-inline-start", "margin-left", "margin-right", "margin-top",
    "mask", "mask-image", "mask-mode", "mask-position", "mask-repeat",
    "mask-size", "max-block-size", "max-height", "max-inline-size", "max-width",
    "min-block-size", "min-height", "min-inline-size", "min-width",
    "mix-blend-mode", "object-fit", "object-position", "opacity", "order",
    "orphans", "outline", "outline-color", "outline-offset", "outline-style",
    "outline-width", "overflow", "overflow-anchor", "overflow-wrap",
    "overflow-x", "overflow-y", "overscroll-behavior", "overscroll-behavior-x",
    "overscroll-behavior-y", "padding", "padding-block", "padding-block-end",
    "padding-block-start", "padding-bottom", "padding-inline",
    "padding-inline-end", "padding-inline-start", "padding-left",
    "padding-right", "padding-top", "page-break-after", "page-break-before",
    "page-break-inside", "perspective", "perspective-origin", "place-content",
    "place-items", "place-self", "pointer-events", "position", "quotes",
    "resize", "right", "rotate", "row-gap", "scale", "scroll-behavior",
    "scroll-margin", "scroll-padding", "scroll-snap-align", "scroll-snap-stop",
    "scroll-snap-type", "scrollbar-color", "scrollbar-gutter", "scrollbar-width",
    "stroke", "stroke-dasharray", "stroke-dashoffset", "stroke-linecap",
    "stroke-linejoin", "stroke-width", "tab-size", "table-layout", "text-align",
    "text-align-last", "text-decoration", "text-decoration-color",
    "text-decoration-line", "text-decoration-style", "text-decoration-thickness",
    "text-indent", "text-justify", "text-orientation", "text-overflow",
    "text-rendering", "text-shadow", "text-transform", "text-underline-offset",
    "top", "touch-action", "transform", "transform-origin", "transform-style",
    "transition", "transition-delay", "transition-duration",
    "transition-property", "transition-timing-function", "translate",
    "unicode-bidi", "user-select", "vertical-align", "visibility",
    "white-space", "widows", "width", "will-change", "word-break",
    "word-spacing", "word-wrap", "writing-mode", "z-index", "zoom",
  ]);

  const ENUM_VALUES = {
    display: new Set([
      "none", "block", "inline", "inline-block", "flex", "inline-flex",
      "inline flow-root", "block flow-root", "block flow", "inline flow",
      "block flex", "inline flex", "block grid", "inline grid",
      "grid", "inline-grid", "table", "inline-table", "table-row",
      "table-cell", "table-caption", "table-column", "table-column-group",
      "table-footer-group", "table-header-group", "table-row-group",
      "list-item", "contents", "flow-root", "run-in",
    ]),
    position: new Set(["static", "relative", "absolute", "fixed", "sticky"]),
    visibility: new Set(["visible", "hidden", "collapse"]),
    "box-sizing": new Set(["content-box", "border-box"]),
    overflow: new Set(["visible", "hidden", "clip", "scroll", "auto"]),
    "flex-direction": new Set(["row", "row-reverse", "column", "column-reverse"]),
    "flex-wrap": new Set(["nowrap", "wrap", "wrap-reverse"]),
    float: new Set(["none", "left", "right", "inline-start", "inline-end"]),
  };

  const GLOBAL_KEYWORDS = new Set(["inherit", "initial", "unset", "revert", "revert-layer"]);

  function supportsPair(prop, value) {
    const p = String(prop).trim();
    const v = String(value).trim();
    if (!p || !v || v.length > MAX_CSS_LENGTH) return false;
    if (!hasBalancedSyntax(v)) return false;
    if (/[;{}]/.test(v)) return false;

    // Custom property
    if (p.startsWith("--")) {
      return /^--[^\s:;,{}()]+$/.test(p);
    }

    const lowerProp = p.toLowerCase();
    const unprefixed = I.flexAlias?.(lowerProp) || lowerProp.replace(KNOWN_VENDOR_PREFIXES, "");
    if (!KNOWN_PROPERTIES.has(lowerProp) && !KNOWN_PROPERTIES.has(unprefixed)) {
      return false;
    }

    // Disallow !important in CSS.supports declaration values
    if (/!\s*important\s*$/i.test(v)) return false;

    return specifiedValue(unprefixed, v) !== null;
  }

  function findMatchingParen(str, openIdx) {
    let depth = 0;
    let quote = null;
    for (let i = openIdx; i < str.length; i++) {
      const ch = str[i];
      if (quote) {
        if (ch === "\\" && i + 1 < str.length) i++;
        else if (ch === quote) quote = null;
        continue;
      }
      if (ch === '"' || ch === "'") quote = ch;
      else if (ch === "(") depth++;
      else if (ch === ")") {
        depth--;
        if (depth === 0) return i;
      }
    }
    return -1;
  }

  function evalSupportsCondition(raw, depth) {
    if (depth > MAX_PARSE_DEPTH || raw.length > MAX_CSS_LENGTH) return false;
    const s = stripComments(raw).trim();
    if (!s) return false;

    if (/^selector\(/i.test(s) && findMatchingParen(s, 8) === s.length - 1) {
      const selector = s.slice(9, -1).trim();
      return !!selector && I.supportsSelector?.(selector) === true;
    }
    if (/^not\s+/i.test(s)) {
      const operand = s.slice(3).trim();
      const open = /^selector\(/i.test(operand) ? 8 : 0;
      if (operand[open] !== "(" || findMatchingParen(operand, open) !== operand.length - 1) return false;
      return !evalSupportsCondition(operand, depth + 1);
    }

    // Split top-level `and` / `or`
    let i = 0;
    let pDepth = 0;
    let quote = null;
    let parts = [];
    let ops = [];
    let segStart = 0;
    while (i < s.length) {
      const ch = s[i];
      if (quote) {
        if (ch === "\\" && i + 1 < s.length) i++;
        else if (ch === quote) quote = null;
      } else if (ch === '"' || ch === "'") {
        quote = ch;
      } else if (ch === "(") {
        pDepth++;
      } else if (ch === ")") {
        if (--pDepth < 0) return false;
      } else if (pDepth === 0) {
        const rest = s.slice(i);
        const m = /^\s+(and|or)\s+/i.exec(rest);
        if (m) {
          parts.push(s.slice(segStart, i).trim());
          ops.push(m[1].toLowerCase());
          i += m[0].length;
          segStart = i;
          continue;
        }
      }
      i++;
    }
    if (quote || pDepth !== 0) return false;
    parts.push(s.slice(segStart).trim());

    if (ops.length > 0) {
      // Spec forbids mixing `and` and `or` at the same level.
      const firstOp = ops[0];
      for (let j = 1; j < ops.length; j++) {
        if (ops[j] !== firstOp) return false;
      }
      if (!parts.every(p => {
        const open = /^selector\(/i.test(p) ? 8 : 0;
        return p[open] === "(" && findMatchingParen(p, open) === p.length - 1;
      })) return false;
      if (firstOp === "and") {
        return parts.every((p) => evalSupportsCondition(p, depth + 1));
      }
      return parts.some((p) => evalSupportsCondition(p, depth + 1));
    }

    if (s.startsWith("(") && findMatchingParen(s, 0) === s.length - 1) {
      return evalSupportsCondition(s.slice(1, -1), depth + 1);
    }

    // Declaration form: `prop: value`
    const colon = s.indexOf(":");
    if (colon <= 0) return false;
    return supportsPair(s.slice(0, colon), s.slice(colon + 1));
  }

  function cssSupports(a, b) {
    if (arguments.length === 0) {
      throw new TypeError("Failed to execute 'supports' on 'CSS': 1 argument required.");
    }
    if (arguments.length >= 2) {
      return supportsPair(a, b);
    }
    return evalSupportsCondition(String(a), 0);
  }

  const CSSNamespace = {
    escape: cssEscape,
    supports: cssSupports,
  };
  Object.defineProperty(CSSNamespace, Symbol.toStringTag, { value: "CSS" });
  Object.defineProperty(globalThis, "CSS", {
    value: CSSNamespace,
    writable: true,
    configurable: true,
    enumerable: false,
  });

  // --- CSS Rules & StyleSheets ---

  class CSSRuleList {
    constructor(rules) {
      this._rules = rules || [];
    }
    get length() {
      return this._rules.length;
    }
    item(index) {
      const i = Number(index) >>> 0;
      return i < this._rules.length ? this._rules[i] : null;
    }
    [Symbol.iterator]() {
      return this._rules[Symbol.iterator]();
    }
  }

  function makeRuleListProxy(list) {
    return new Proxy(list, {
      get(t, prop, receiver) {
        if (typeof prop === "string" && /^\d+$/.test(prop)) {
          return t._rules[Number(prop)];
        }
        const v = Reflect.get(t, prop, receiver);
        return typeof v === "function" ? v.bind(t) : v;
      },
      has(t, prop) {
        if (typeof prop === "string" && /^\d+$/.test(prop)) {
          return Number(prop) < t._rules.length;
        }
        return prop in t;
      },
      ownKeys(t) {
        const keys = Reflect.ownKeys(t);
        for (let i = 0; i < t._rules.length; i++) keys.push(String(i));
        return keys;
      },
      getOwnPropertyDescriptor(t, prop) {
        if (typeof prop === "string" && /^\d+$/.test(prop)) {
          const i = Number(prop);
          if (i < t._rules.length) {
            return { value: t._rules[i], enumerable: true, configurable: true, writable: false };
          }
        }
        return Reflect.getOwnPropertyDescriptor(t, prop);
      },
    });
  }

  define("CSSRuleList", CSSRuleList);

  class CSSRule {
    constructor(type, parentStyleSheet, parentRule) {
      this.type = type;
      this.parentStyleSheet = parentStyleSheet || null;
      this.parentRule = parentRule || null;
    }
    get cssText() {
      return "";
    }
  }
  CSSRule.STYLE_RULE = 1;
  CSSRule.IMPORT_RULE = 3;
  CSSRule.MEDIA_RULE = 4;
  CSSRule.FONT_FACE_RULE = 5;
  CSSRule.KEYFRAMES_RULE = 7;
  CSSRule.KEYFRAME_RULE = 8;
  CSSRule.NAMESPACE_RULE = 10;
  CSSRule.SUPPORTS_RULE = 12;
  CSSRule.prototype.STYLE_RULE = 1;
  CSSRule.prototype.IMPORT_RULE = 3;
  CSSRule.prototype.MEDIA_RULE = 4;
  CSSRule.prototype.FONT_FACE_RULE = 5;
  CSSRule.prototype.KEYFRAMES_RULE = 7;
  CSSRule.prototype.KEYFRAME_RULE = 8;
  CSSRule.prototype.NAMESPACE_RULE = 10;
  CSSRule.prototype.SUPPORTS_RULE = 12;
  define("CSSRule", CSSRule);

  class CSSStyleRule extends CSSRule {
    constructor(selectorText, styleBody, parentStyleSheet, parentRule) {
      super(CSSRule.STYLE_RULE, parentStyleSheet, parentRule);
      this._selector = selectorText.trim();
      this.style = new CSSStyleDeclaration(createMapBackend(styleBody, this, () => {
        if (this.parentStyleSheet) syncStyleRules(this.parentStyleSheet);
      }));
    }
    get selectorText() { return this._selector; }
    set selectorText(value) {
      const selector = normalizeSelector(value);
      if (selector === null) return;
      const old = this._selector;
      this._selector = selector;
      try {
        if (this.parentStyleSheet) syncStyleRules(this.parentStyleSheet);
      } catch (e) {
        this._selector = old;
        throw e;
      }
    }
    get cssText() {
      const body = this.style.cssText;
      return body ? `${this.selectorText} { ${body} }` : `${this.selectorText} { }`;
    }
  }
  define("CSSStyleRule", CSSStyleRule);

  class CSSGroupingRule extends CSSRule {
    constructor(type, header, body, parentStyleSheet, parentRule, depth) {
      super(type, parentStyleSheet, parentRule);
      this._header = header.trim();
      this._rules = [];
      this._cssRules = makeRuleListProxy(new CSSRuleList(this._rules));
      if (body) {
        const parsed = parseRules(body, parentStyleSheet, this, (depth || 0) + 1);
        for (let i = 0; i < parsed.length; i++) this._rules.push(parsed[i]);
      }
    }
    get cssRules() {
      return this._cssRules;
    }
    insertRule(ruleText, index = 0) {
      const idx = Number(index) >>> 0;
      if (idx > this._rules.length) {
        throw makeDOMException(`Index ${idx} is out of range.`, "IndexSizeError");
      }
      const rule = parseSingleRule(String(ruleText), this.parentStyleSheet, this, 1);
      if (!rule) {
        throw makeDOMException(`Failed to parse rule: ${ruleText}`, "SyntaxError");
      }
      this._rules.splice(idx, 0, rule);
      return idx;
    }
    deleteRule(index) {
      const idx = Number(index) >>> 0;
      if (idx >= this._rules.length) {
        throw makeDOMException(`Index ${idx} is out of range.`, "IndexSizeError");
      }
      this._rules.splice(idx, 1);
    }
  }

  class CSSMediaRule extends CSSGroupingRule {
    constructor(conditionText, body, parentStyleSheet, parentRule, depth) {
      super(CSSRule.MEDIA_RULE, conditionText, body, parentStyleSheet, parentRule, depth);
      this.conditionText = conditionText.trim();
      this.media = { mediaText: this.conditionText };
    }
    get cssText() {
      const inner = this._rules.map((r) => r.cssText).join(" ");
      return `@media ${this.conditionText} { ${inner} }`;
    }
  }
  define("CSSMediaRule", CSSMediaRule);

  class CSSSupportsRule extends CSSGroupingRule {
    constructor(conditionText, body, parentStyleSheet, parentRule, depth) {
      super(CSSRule.SUPPORTS_RULE, conditionText, body, parentStyleSheet, parentRule, depth);
      this.conditionText = conditionText.trim();
    }
    get cssText() {
      const inner = this._rules.map((r) => r.cssText).join(" ");
      return `@supports ${this.conditionText} { ${inner} }`;
    }
  }
  define("CSSSupportsRule", CSSSupportsRule);

  class CSSGenericAtRule extends CSSRule {
    constructor(type, rawText, parentStyleSheet, parentRule) {
      super(type, parentStyleSheet, parentRule);
      this._raw = rawText.trim();
    }
    get cssText() {
      return this._raw;
    }
  }

  function findMatchingBrace(str, openIdx) {
    let depth = 0;
    let quote = null;
    for (let i = openIdx; i < str.length; i++) {
      const ch = str[i];
      if (quote) {
        if (ch === "\\" && i + 1 < str.length) i++;
        else if (ch === quote) quote = null;
        continue;
      }
      if (ch === '"' || ch === "'") quote = ch;
      else if (ch === "{") depth++;
      else if (ch === "}") {
        depth--;
        if (depth === 0) return i;
      }
    }
    return -1;
  }

  function normalizeSelector(text) {
    const selector = String(text).trim();
    if (!selector || selector.length > MAX_CSS_LENGTH || !hasBalancedSyntax(selector)) return null;
    return I.selectorValue(selector);
  }

  function parseRuleFromHeaderAndBody(header, body, sheet, parentRule, depth) {
    const h = header.trim();
    if (!h) return null;
    if (h.startsWith("@")) {
      const mediaMatch = /^@media\b([\s\S]*)$/i.exec(h);
      if (mediaMatch) {
        return new CSSMediaRule(mediaMatch[1], body, sheet, parentRule, depth);
      }
      const supMatch = /^@supports\b([\s\S]*)$/i.exec(h);
      if (supMatch) {
        return new CSSSupportsRule(supMatch[1], body, sheet, parentRule, depth);
      }
      if (/^@font-face\b/i.test(h)) {
        return new CSSGenericAtRule(CSSRule.FONT_FACE_RULE, `${h} { ${body} }`, sheet, parentRule);
      }
      if (/^@keyframes\b/i.test(h)) {
        return new CSSGenericAtRule(CSSRule.KEYFRAMES_RULE, `${h} { ${body} }`, sheet, parentRule);
      }
      return new CSSGenericAtRule(0, `${h} { ${body} }`, sheet, parentRule);
    }
    const selector = normalizeSelector(h);
    return selector == null ? null : new CSSStyleRule(selector, body, sheet, parentRule);
  }

  function parseRules(cssText, sheet, parentRule, depth = 0) {
    const rules = [];
    if (!cssText || depth > MAX_PARSE_DEPTH) return rules;
    const text = stripComments(String(cssText).slice(0, MAX_CSS_LENGTH));
    let i = 0;
    const len = text.length;
    let quote = null;
    let headerStart = 0;

    while (i < len && rules.length < MAX_RULES) {
      const ch = text[i];
      if (quote) {
        if (ch === "\\" && i + 1 < len) i++;
        else if (ch === quote) quote = null;
        i++;
        continue;
      }
      if (ch === '"' || ch === "'") {
        quote = ch;
        i++;
        continue;
      }
      if (ch === ";" && text.slice(headerStart, i).trim().startsWith("@")) {
        const stmt = text.slice(headerStart, i + 1).trim();
        const type = /^@import\b/i.test(stmt)
          ? CSSRule.IMPORT_RULE
          : /^@namespace\b/i.test(stmt)
          ? CSSRule.NAMESPACE_RULE
          : 0;
        rules.push(new CSSGenericAtRule(type, stmt, sheet, parentRule));
        headerStart = i + 1;
        i++;
        continue;
      }
      if (ch === "{") {
        const close = findMatchingBrace(text, i);
        if (close === -1) break;
        const header = text.slice(headerStart, i);
        const body = text.slice(i + 1, close);
        const rule = parseRuleFromHeaderAndBody(header, body, sheet, parentRule, depth);
        if (rule) rules.push(rule);
        i = close + 1;
        headerStart = i;
        continue;
      }
      i++;
    }
    return rules;
  }

  function parseSingleRule(ruleText, sheet, parentRule, depth) {
    const trimmed = stripComments(String(ruleText)).trim();
    if (!trimmed) return null;
    const rules = parseRules(trimmed, sheet, parentRule, depth || 0);
    return rules.length === 1 ? rules[0] : null;
  }

  class StyleSheet {
    constructor() {
      this.disabled = false;
      this.href = null;
      this.media = { mediaText: "" };
      this.ownerNode = null;
      this.parentStyleSheet = null;
      this.title = null;
      this.type = "text/css";
    }
  }
  define("StyleSheet", StyleSheet);

  class CSSStyleSheet extends StyleSheet {
    constructor(options) {
      super();
      this._rules = [];
      this._cssRules = makeRuleListProxy(new CSSRuleList(this._rules));
      if (options && typeof options === "object") {
        if (options.media != null) this.media = { mediaText: String(options.media) };
        if (options.disabled != null) this.disabled = Boolean(options.disabled);
        if (options.baseURL != null) this.href = String(options.baseURL);
      }
    }

    get cssRules() {
      return this._cssRules;
    }

    get rules() {
      return this._cssRules;
    }

    insertRule(ruleText, index = 0) {
      const idx = Number(index);
      if (!Number.isInteger(idx) || idx < 0 || idx > this._rules.length) {
        throw makeDOMException(`Index ${index} is out of range.`, "IndexSizeError");
      }
      const rule = parseSingleRule(String(ruleText), this, null, 0);
      if (!rule) {
        throw makeDOMException(`Failed to execute 'insertRule': Invalid CSS rule.`, "SyntaxError");
      }
      this._rules.splice(idx, 0, rule);
      try { syncStyleRules(this); } catch (e) { this._rules.splice(idx, 1); throw e; }
      return idx;
    }

    deleteRule(index) {
      const idx = Number(index);
      if (!Number.isInteger(idx) || idx < 0 || idx >= this._rules.length) {
        throw makeDOMException(`Index ${index} is out of range.`, "IndexSizeError");
      }
      const old = this._rules.splice(idx, 1);
      try { syncStyleRules(this); } catch (e) { this._rules.splice(idx, 0, ...old); throw e; }
    }

    addRule(selector = "", style = "", index) {
      const idx = index === undefined ? this._rules.length : Number(index);
      return this.insertRule(`${selector} { ${style} }`, idx) >= 0 ? -1 : -1;
    }

    removeRule(index = 0) {
      this.deleteRule(index);
    }

    replaceSync(text) {
      this._rules.length = 0;
      const parsed = parseRules(String(text), this, null, 0);
      for (let i = 0; i < parsed.length; i++) {
        this._rules.push(parsed[i]);
      }
    }

    replace(text) {
      try {
        this.replaceSync(text);
        return Promise.resolve(this);
      } catch (e) {
        return Promise.reject(e);
      }
    }
  }
  define("CSSStyleSheet", CSSStyleSheet);

  class StyleSheetList {
    constructor(sheets) {
      this._sheets = sheets || [];
    }
    get length() {
      return this._sheets.length;
    }
    item(index) {
      const i = Number(index) >>> 0;
      return i < this._sheets.length ? this._sheets[i] : null;
    }
    [Symbol.iterator]() {
      return this._sheets[Symbol.iterator]();
    }
  }

  function makeStyleSheetListProxy(sheets) {
    const list = new StyleSheetList(sheets);
    return new Proxy(list, {
      get(t, prop, receiver) {
        if (typeof prop === "string" && /^\d+$/.test(prop)) {
          return t._sheets[Number(prop)];
        }
        const v = Reflect.get(t, prop, receiver);
        return typeof v === "function" ? v.bind(t) : v;
      },
      has(t, prop) {
        if (typeof prop === "string" && /^\d+$/.test(prop)) {
          return Number(prop) < t._sheets.length;
        }
        return prop in t;
      },
      ownKeys(t) {
        const keys = Reflect.ownKeys(t);
        for (let i = 0; i < t._sheets.length; i++) keys.push(String(i));
        return keys;
      },
      getOwnPropertyDescriptor(t, prop) {
        if (typeof prop === "string" && /^\d+$/.test(prop)) {
          const i = Number(prop);
          if (i < t._sheets.length) {
            return { value: t._sheets[i], enumerable: true, configurable: true, writable: false };
          }
        }
        return Reflect.getOwnPropertyDescriptor(t, prop);
      },
    });
  }
  define("StyleSheetList", StyleSheetList);

  // Dynamic document.styleSheets + adoptedStyleSheets
  const nodeSheetCache = new WeakMap();
  const nodeSheetTextCache = new WeakMap();
  const adoptedSheetsMap = new WeakMap();

  function syncStyleRules(sheet) {
    const el = sheet.ownerNode;
    if (!el || nodeSheetCache.get(el) !== sheet || !anvil?.set_style_rules || el.localName !== "style") return;
    const text = sheet._rules.map(rule => rule.cssText).join("\n");
    if (!anvil.set_style_rules(I.id(el), text)) throw makeDOMException("Stylesheet limit exceeded", "QuotaExceededError");
  }

  function sheetForNode(node, nodeId) {
      let sheet = nodeSheetCache.get(node);
      const tag = String(anvil.tag(nodeId) || "").toLowerCase();
      if (tag === "style") {
        const type = (anvil.attr(nodeId, "type") || "").trim().toLowerCase();
        if (type && type !== "text/css") return null;
      } else if (tag !== "link" || !/(^|\s)stylesheet(\s|$)/i.test(anvil.attr(nodeId, "rel") || "")) return null;
      if (!sheet) {
        sheet = new CSSStyleSheet();
        sheet.ownerNode = node;
        sheet.title = anvil.attr(nodeId, "title") || null;
        const mediaAttr = anvil.attr(nodeId, "media");
        if (mediaAttr) sheet.media = { mediaText: mediaAttr };
        if (tag === "link") {
          sheet.href = anvil.attr(nodeId, "href") || null;
        }
        nodeSheetCache.set(node, sheet);
      }
      if (tag === "style") {
        const cssText = String(anvil.text(nodeId) || "");
        if (nodeSheetTextCache.get(node) !== cssText) {
          nodeSheetTextCache.set(node, cssText);
          sheet.replaceSync(cssText);
        }
      }
      return sheet;
  }

  I.sheetFor = node => node.isConnected ? sheetForNode(node, I.id(node)) : null;

  function getDocumentStyleSheets(doc) {
    const sheets = [];
    if (!anvil || typeof anvil.query !== "function") {
      return makeStyleSheetListProxy(sheets);
    }
    const docId = I.id(doc);
    if (docId == null) return makeStyleSheetListProxy(sheets);
    let ids = [];
    try {
      ids = anvil.query(docId, "style, link[rel~='stylesheet']") || [];
    } catch (_) {
      ids = [];
    }
    for (let i = 0; i < ids.length; i++) {
      const nodeId = ids[i];
      const node = I.wrap(nodeId);
      if (!node) continue;
      const sheet = sheetForNode(node, nodeId);
      if (!sheet) continue;
      sheets.push(sheet);
    }
    return makeStyleSheetListProxy(sheets);
  }

  function installStyleSheetProps(proto) {
    if (!proto) return;
    if (!Object.getOwnPropertyDescriptor(proto, "styleSheets")) {
      Object.defineProperty(proto, "styleSheets", {
        get() {
          return getDocumentStyleSheets(this);
        },
        configurable: true,
        enumerable: true,
      });
    }
    if (!Object.getOwnPropertyDescriptor(proto, "adoptedStyleSheets")) {
      Object.defineProperty(proto, "adoptedStyleSheets", {
        get() {
          let arr = adoptedSheetsMap.get(this);
          if (!arr) {
            arr = [];
            adoptedSheetsMap.set(this, arr);
          }
          return arr;
        },
        set(value) {
          if (value == null || typeof value[Symbol.iterator] !== "function") {
            throw new TypeError("adoptedStyleSheets must be an iterable of CSSStyleSheet objects.");
          }
          const next = [];
          for (const item of value) {
            if (!(item instanceof CSSStyleSheet)) {
              throw new TypeError("All items in adoptedStyleSheets must be CSSStyleSheet instances.");
            }
            next.push(item);
          }
          adoptedSheetsMap.set(this, next);
        },
        configurable: true,
        enumerable: true,
      });
    }
  }

  if (globalThis.Document && globalThis.Document.prototype) {
    installStyleSheetProps(globalThis.Document.prototype);
  } else if (globalThis.document) {
    installStyleSheetProps(globalThis.document);
  }
  if (globalThis.ShadowRoot && globalThis.ShadowRoot.prototype) {
    installStyleSheetProps(globalThis.ShadowRoot.prototype);
  }

  // --- matchMedia ---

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

  class MediaQueryListEvent extends BaseEvent {
    constructor(type, init) {
      super(type, init);
      this.media = init && init.media != null ? String(init.media) : "";
      this.matches = Boolean(init && init.matches);
    }
  }
  define("MediaQueryListEvent", MediaQueryListEvent);

  const activeMediaQueries = new Set();

  function trackMql(mql) {
    if (mql._changeCount > 0 || typeof mql._onchange === "function") {
      activeMediaQueries.add(mql);
    } else {
      activeMediaQueries.delete(mql);
    }
  }

  class MediaQueryList extends BaseEventTarget {
    constructor(query) {
      super();
      this._media = String(query);
      this._onchange = null;
      this._changeCount = 0;
      this._lastMatches = Boolean(anvil.media(this._media));
      this._legacyMap = new Map();
    }

    get media() {
      return this._media;
    }

    get matches() {
      const m = Boolean(anvil.media(this._media));
      this._lastMatches = m;
      return m;
    }

    get onchange() {
      return this._onchange;
    }

    set onchange(fn) {
      if (this._onchange) {
        super.removeEventListener("change", this._onchange);
      }
      this._onchange = typeof fn === "function" ? fn : null;
      if (this._onchange) {
        super.addEventListener("change", this._onchange);
      }
      trackMql(this);
    }

    addEventListener(type, listener, options) {
      super.addEventListener(type, listener, options);
      if (type === "change") {
        this._changeCount++;
        trackMql(this);
      }
    }

    removeEventListener(type, listener, options) {
      super.removeEventListener(type, listener, options);
      if (type === "change" && this._changeCount > 0) {
        this._changeCount--;
        trackMql(this);
      }
    }

    addListener(fn) {
      if (typeof fn !== "function") return;
      if (this._legacyMap.has(fn)) return;
      const wrapper = (ev) => fn.call(this, ev);
      this._legacyMap.set(fn, wrapper);
      this.addEventListener("change", wrapper);
    }

    removeListener(fn) {
      const wrapper = this._legacyMap.get(fn);
      if (!wrapper) return;
      this._legacyMap.delete(fn);
      this.removeEventListener("change", wrapper);
    }

    _checkChange() {
      const now = Boolean(anvil.media(this._media));
      if (now !== this._lastMatches) {
        this._lastMatches = now;
        const ev = new MediaQueryListEvent("change", {
          media: this._media,
          matches: now,
        });
        this.dispatchEvent(ev);
      }
    }
  }
  define("MediaQueryList", MediaQueryList);

  function matchMedia(query) {
    return new MediaQueryList(query);
  }

  Object.defineProperty(globalThis, "matchMedia", {
    value: matchMedia,
    writable: true,
    configurable: true,
    enumerable: true,
  });

  onDispatch("resize", () => {
    for (const mql of Array.from(activeMediaQueries)) {
      try {
        mql._checkChange();
      } catch (e) {
        I.reportError(e);
      }
    }
  });
})();

// CSSOM value modules share the startup snapshot with the declaration API.

// BEGIN grid-values.js
(() => {
  "use strict";

  const I = globalThis.__anvil_i || (globalThis.__anvil_i = {});

  const MAX_CALC_DEPTH = 32;

  const GRID_LONGHANDS = new Set([
    "grid-row-start",
    "grid-row-end",
    "grid-column-start",
    "grid-column-end",
    "grid-auto-flow",
    "grid-auto-rows",
    "grid-auto-columns",
    "grid-template-rows",
    "grid-template-columns",
    "grid-template-areas",
  ]);

  const GRID_SHORTHAND_MAP = Object.freeze({
    "grid-row": Object.freeze(["grid-row-start", "grid-row-end"]),
    "grid-column": Object.freeze(["grid-column-start", "grid-column-end"]),
    "grid-area": Object.freeze([
      "grid-row-start",
      "grid-column-start",
      "grid-row-end",
      "grid-column-end",
    ]),
    "grid-template": Object.freeze([
      "grid-template-rows",
      "grid-template-columns",
      "grid-template-areas",
    ]),
    grid: Object.freeze([
      "grid-template-rows",
      "grid-template-columns",
      "grid-template-areas",
      "grid-auto-rows",
      "grid-auto-columns",
      "grid-auto-flow",
    ]),
  });

  const CSS_WIDE_KEYWORDS = new Set([
    "initial",
    "inherit",
    "unset",
    "revert",
    "revert-layer",
  ]);

  const FORBIDDEN_CUSTOM_IDENTS = new Set([
    "initial",
    "inherit",
    "unset",
    "revert",
    "revert-layer",
    "default",
  ]);

  const LENGTH_UNITS = new Set([
    // Absolute lengths
    "px", "cm", "mm", "q", "in", "pc", "pt",
    // Font-relative lengths
    "em", "rem", "ex", "rex", "cap", "rcap", "ch", "rch", "ic", "ric", "lh", "rlh",
    // Viewport-percentage lengths
    "vw", "vh", "vi", "vb", "vmin", "vmax",
    "svw", "svh", "svi", "svb", "svmin", "svmax",
    "lvw", "lvh", "lvi", "lvb", "lvmin", "lvmax",
    "dvw", "dvh", "dvi", "dvb", "dvmin", "dvmax",
    // Container query lengths
    "cqw", "cqh", "cqi", "cqb", "cqmin", "cqmax",
  ]);

  const ABS_LENGTH_TO_PX = Object.freeze({
    px: 1,
    in: 96,
    cm: 96 / 2.54,
    mm: 96 / 25.4,
    q: 96 / 101.6,
    pt: 96 / 72,
    pc: 16,
  });

  const ANGLE_TO_DEG = Object.freeze({
    deg: 1,
    grad: 0.9,
    rad: 180 / Math.PI,
    turn: 360,
  });

  const TIME_TO_S = Object.freeze({
    s: 1,
    ms: 0.001,
  });

  const CALC_FUNCTIONS = new Set([
    "calc",
    "min",
    "max",
    "clamp",
    "round",
    "mod",
    "rem",
    "abs",
    "sign",
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "atan2",
    "pow",
    "sqrt",
    "hypot",
    "log",
    "exp",
    "sibling-index",
    "sibling-count",
  ]);

  const ROUND_STRATEGIES = new Set(["nearest", "up", "down", "to-zero"]);

  // --- Property Name Normalization ---

  function normalizeProp(prop) {
    if (typeof prop !== "string") return "";
    const s = prop.trim();
    if (!s || s.startsWith("--")) return "";
    if (s.includes("-") || !/[a-z][A-Z]/.test(s)) return s.toLowerCase();
    return s.replace(/[A-Z]/g, (m) => "-" + m.toLowerCase());
  }

  function isGridProperty(name) {
    return GRID_LONGHANDS.has(name) || Object.prototype.hasOwnProperty.call(GRID_SHORTHAND_MAP, name);
  }

  // --- CSSOM Serialization Helpers ---

  function formatNumber(n) {
    if (Number.isNaN(n)) return "NaN";
    if (!Number.isFinite(n)) return n > 0 ? "infinity" : "-infinity";
    if (n === 0) return "0";
    // Strip minor floating-point representation noise (e.g. 0.1 + 0.2)
    const clean = Number(n.toPrecision(12));
    if (clean === 0) return "0";
    return String(clean);
  }

  function serializeIdent(str) {
    const len = str.length;
    if (len === 0) return "";
    if (len === 1 && str.charCodeAt(0) === 0x2d) return "\\-";
    const first = str.charCodeAt(0);
    let out = "";
    let i = 0;
    while (i < len) {
      const cp = str.codePointAt(i);
      const step = cp > 0xffff ? 2 : 1;
      if (cp === 0) {
        out += "\uFFFD";
      } else if (
        (cp >= 0x01 && cp <= 0x1f) ||
        cp === 0x7f ||
        (i === 0 && cp >= 0x30 && cp <= 0x39) ||
        (i === 1 && cp >= 0x30 && cp <= 0x39 && first === 0x2d)
      ) {
        out += "\\" + cp.toString(16) + " ";
      } else if (
        cp >= 0x80 ||
        cp === 0x2d ||
        cp === 0x5f ||
        (cp >= 0x30 && cp <= 0x39) ||
        (cp >= 0x41 && cp <= 0x5a) ||
        (cp >= 0x61 && cp <= 0x7a)
      ) {
        out += step === 2 ? String.fromCodePoint(cp) : str[i];
      } else {
        out += "\\" + (step === 2 ? String.fromCodePoint(cp) : str[i]);
      }
      i += step;
    }
    return out;
  }

  function serializeString(str) {
    let out = '"';
    for (let i = 0; i < str.length; ) {
      const cp = str.codePointAt(i);
      const step = cp > 0xffff ? 2 : 1;
      if (cp === 0) {
        out += "\uFFFD";
      } else if ((cp >= 0x01 && cp <= 0x1f) || cp === 0x7f) {
        out += "\\" + cp.toString(16) + " ";
      } else if (cp === 0x22 || cp === 0x5c) {
        out += "\\" + str[i];
      } else {
        out += step === 2 ? String.fromCodePoint(cp) : str[i];
      }
      i += step;
    }
    return out + '"';
  }

  // --- CSS Syntax Level 3 Streaming Lexer ---

  const TK_EOF = 0;
  const TK_IDENT = 1;
  const TK_FUNC = 2;
  const TK_STR = 3;
  const TK_NUM = 4;
  const TK_DIM = 5;
  const TK_PCT = 6;
  const TK_LBRACK = 7;
  const TK_RBRACK = 8;
  const TK_LPAREN = 9;
  const TK_RPAREN = 10;
  const TK_COMMA = 11;
  const TK_SLASH = 12;
  const TK_DELIM = 13;
  const TK_BAD = 14;

  function isWS(cc) {
    return cc === 0x20 || cc === 0x09 || cc === 0x0a || cc === 0x0d || cc === 0x0c;
  }

  function isNewline(cc) {
    return cc === 0x0a || cc === 0x0d || cc === 0x0c;
  }

  function isDigit(cc) {
    return cc >= 0x30 && cc <= 0x39;
  }

  function isHexDigit(cc) {
    return (
      (cc >= 0x30 && cc <= 0x39) ||
      (cc >= 0x41 && cc <= 0x46) ||
      (cc >= 0x61 && cc <= 0x66)
    );
  }

  function isIdentStart(cp) {
    return (
      (cp >= 0x41 && cp <= 0x5a) ||
      (cp >= 0x61 && cp <= 0x7a) ||
      cp === 0x5f ||
      cp >= 0x80
    );
  }

  function isIdentChar(cp) {
    return isIdentStart(cp) || (cp >= 0x30 && cp <= 0x39) || cp === 0x2d;
  }

  function isValidEscape(src, pos) {
    if (pos >= src.length || src.charCodeAt(pos) !== 0x5c) return false;
    if (pos + 1 >= src.length) return false;
    return !isNewline(src.charCodeAt(pos + 1));
  }

  function startsIdentAt(src, pos) {
    if (pos >= src.length) return false;
    const cc = src.charCodeAt(pos);
    if (cc === 0x2d) {
      if (pos + 1 >= src.length) return false;
      const c1 = src.charCodeAt(pos + 1);
      if (c1 === 0x2d) return true;
      if (c1 === 0x5c) return isValidEscape(src, pos + 1);
      return isIdentStart(src.codePointAt(pos + 1));
    }
    if (cc === 0x5c) return isValidEscape(src, pos);
    return isIdentStart(src.codePointAt(pos));
  }

  function startsNumberAt(src, pos) {
    if (pos >= src.length) return false;
    const c0 = src.charCodeAt(pos);
    if (isDigit(c0)) return true;
    if (c0 === 0x2e) return pos + 1 < src.length && isDigit(src.charCodeAt(pos + 1));
    if (c0 === 0x2b || c0 === 0x2d) {
      if (pos + 1 >= src.length) return false;
      const c1 = src.charCodeAt(pos + 1);
      if (isDigit(c1)) return true;
      if (c1 === 0x2e) return pos + 2 < src.length && isDigit(src.charCodeAt(pos + 2));
    }
    return false;
  }

  class Lexer {
    constructor(src) {
      this.src = src;
      this.len = src.length;
      this.pos = 0;
      this._peeked = null;
    }

    save() {
      return this.pos;
    }

    restore(pos) {
      this.pos = pos;
      this._peeked = null;
    }

    _consumeEscape() {
      // Assumes src[pos] === '\\' and isValidEscape(src, pos)
      this.pos++; // skip '\'
      const src = this.src;
      const len = this.len;
      if (this.pos < len && isHexDigit(src.charCodeAt(this.pos))) {
        const start = this.pos;
        const limit = Math.min(len, start + 6);
        while (this.pos < limit && isHexDigit(src.charCodeAt(this.pos))) {
          this.pos++;
        }
        const cp = parseInt(src.slice(start, this.pos), 16);
        // Optional single whitespace after hex escape
        if (this.pos < len && isWS(src.charCodeAt(this.pos))) {
          if (
            src.charCodeAt(this.pos) === 0x0d &&
            this.pos + 1 < len &&
            src.charCodeAt(this.pos + 1) === 0x0a
          ) {
            this.pos += 2;
          } else {
            this.pos++;
          }
        }
        if (cp === 0 || cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff)) {
          return "\uFFFD";
        }
        return String.fromCodePoint(cp);
      }
      if (this.pos >= len) return "\uFFFD";
      const cp = src.codePointAt(this.pos);
      this.pos += cp > 0xffff ? 2 : 1;
      return String.fromCodePoint(cp);
    }

    _consumeIdent() {
      const src = this.src;
      const len = this.len;
      let out = "";
      let fastStart = this.pos;
      while (this.pos < len) {
        const cc = src.charCodeAt(this.pos);
        if (cc === 0x5c) {
          if (!isValidEscape(src, this.pos)) break;
          if (this.pos > fastStart) out += src.slice(fastStart, this.pos);
          out += this._consumeEscape();
          fastStart = this.pos;
          continue;
        }
        if (cc < 0x80) {
          if (isIdentChar(cc)) {
            this.pos++;
            continue;
          }
          break;
        }
        const cp = src.codePointAt(this.pos);
        this.pos += cp > 0xffff ? 2 : 1;
      }
      if (this.pos > fastStart) out += src.slice(fastStart, this.pos);
      return out;
    }

    _consumeString(quoteCode) {
      this.pos++; // skip opening quote
      const src = this.src;
      const len = this.len;
      let out = "";
      let fastStart = this.pos;
      while (this.pos < len) {
        const cc = src.charCodeAt(this.pos);
        if (cc === quoteCode) {
          if (this.pos > fastStart) out += src.slice(fastStart, this.pos);
          this.pos++;
          return { ok: true, value: out };
        }
        if (isNewline(cc)) {
          return { ok: false };
        }
        if (cc === 0x5c) {
          if (this.pos > fastStart) out += src.slice(fastStart, this.pos);
          if (this.pos + 1 >= len) return { ok: false };
          const next = src.charCodeAt(this.pos + 1);
          if (isNewline(next)) {
            // Escaped newline is a line continuation
            this.pos += next === 0x0d && this.pos + 2 < len && src.charCodeAt(this.pos + 2) === 0x0a ? 3 : 2;
          } else {
            out += this._consumeEscape();
          }
          fastStart = this.pos;
          continue;
        }
        this.pos++;
      }
      // Unclosed string
      return { ok: false };
    }

    _consumeNumber() {
      const src = this.src;
      const len = this.len;
      const start = this.pos;
      let isInt = true;
      const c0 = src.charCodeAt(this.pos);
      if (c0 === 0x2b || c0 === 0x2d) this.pos++;
      while (this.pos < len && isDigit(src.charCodeAt(this.pos))) this.pos++;
      if (
        this.pos + 1 < len &&
        src.charCodeAt(this.pos) === 0x2e &&
        isDigit(src.charCodeAt(this.pos + 1))
      ) {
        isInt = false;
        this.pos += 2;
        while (this.pos < len && isDigit(src.charCodeAt(this.pos))) this.pos++;
      }
      if (this.pos < len) {
        const ce = src.charCodeAt(this.pos);
        if (ce === 0x65 || ce === 0x45) {
          let ePos = this.pos + 1;
          if (ePos < len && (src.charCodeAt(ePos) === 0x2b || src.charCodeAt(ePos) === 0x2d)) {
            ePos++;
          }
          if (ePos < len && isDigit(src.charCodeAt(ePos))) {
            isInt = false;
            this.pos = ePos + 1;
            while (this.pos < len && isDigit(src.charCodeAt(this.pos))) this.pos++;
          }
        }
      }
      const raw = src.slice(start, this.pos);
      const value = Number(raw);
      return { value, isInt };
    }

    _readToken() {
      const src = this.src;
      const len = this.len;
      let wsBefore = false;

      while (this.pos < len) {
        const cc = src.charCodeAt(this.pos);
        if (isWS(cc)) {
          wsBefore = true;
          this.pos++;
          continue;
        }
        if (cc === 0x2f && this.pos + 1 < len && src.charCodeAt(this.pos + 1) === 0x2a) {
          const end = src.indexOf("*/", this.pos + 2);
          if (end === -1) {
            this.pos = len;
            break;
          }
          this.pos = end + 2;
          continue;
        }
        break;
      }

      const start = this.pos;
      if (this.pos >= len) {
        return { type: TK_EOF, wsBefore, start, end: len };
      }

      const cc = src.charCodeAt(this.pos);

      if (cc === 0x22 || cc === 0x27) {
        const res = this._consumeString(cc);
        if (!res.ok) return { type: TK_BAD, wsBefore, start, end: this.pos };
        return { type: TK_STR, value: res.value, wsBefore, start, end: this.pos };
      }

      if (startsNumberAt(src, this.pos)) {
        const num = this._consumeNumber();
        if (startsIdentAt(src, this.pos)) {
          const unit = this._consumeIdent();
          return {
            type: TK_DIM,
            value: num.value,
            isInt: num.isInt,
            unit,
            lower: unit.toLowerCase(),
            wsBefore,
            start,
            end: this.pos,
          };
        }
        if (this.pos < len && src.charCodeAt(this.pos) === 0x25) {
          this.pos++;
          return {
            type: TK_PCT,
            value: num.value,
            isInt: num.isInt,
            wsBefore,
            start,
            end: this.pos,
          };
        }
        return {
          type: TK_NUM,
          value: num.value,
          isInt: num.isInt,
          wsBefore,
          start,
          end: this.pos,
        };
      }

      if (startsIdentAt(src, this.pos)) {
        const val = this._consumeIdent();
        const lower = val.toLowerCase();
        if (this.pos < len && src.charCodeAt(this.pos) === 0x28) {
          this.pos++;
          return {
            type: TK_FUNC,
            value: val,
            lower,
            wsBefore,
            start,
            end: this.pos,
          };
        }
        return {
          type: TK_IDENT,
          value: val,
          lower,
          wsBefore,
          start,
          end: this.pos,
        };
      }

      this.pos++;
      if (cc === 0x5b) return { type: TK_LBRACK, wsBefore, start, end: this.pos };
      if (cc === 0x5d) return { type: TK_RBRACK, wsBefore, start, end: this.pos };
      if (cc === 0x28) return { type: TK_LPAREN, wsBefore, start, end: this.pos };
      if (cc === 0x29) return { type: TK_RPAREN, wsBefore, start, end: this.pos };
      if (cc === 0x2c) return { type: TK_COMMA, wsBefore, start, end: this.pos };
      if (cc === 0x2f) return { type: TK_SLASH, wsBefore, start, end: this.pos };
      return { type: TK_DELIM, value: src[start], wsBefore, start, end: this.pos };
    }

    peek() {
      if (this._peeked === null) {
        const saved = this.pos;
        const tok = this._readToken();
        this._peeked = { tok, nextPos: this.pos };
        this.pos = saved;
      }
      return this._peeked.tok;
    }

    next() {
      if (this._peeked !== null) {
        const { tok, nextPos } = this._peeked;
        this._peeked = null;
        this.pos = nextPos;
        return tok;
      }
      return this._readToken();
    }
  }

  // --- Arbitrary Substitution (`var(...)`) Validation ---

  function stripCommentsOutsideStrings(raw) {
    let out = "";
    let i = 0;
    const len = raw.length;
    let quote = null;
    while (i < len) {
      const ch = raw[i];
      if (quote) {
        out += ch;
        if (ch === "\\" && i + 1 < len) {
          out += raw[++i];
        } else if (ch === quote) {
          quote = null;
        }
        i++;
        continue;
      }
      if (ch === '"' || ch === "'") {
        quote = ch;
        out += ch;
        i++;
        continue;
      }
      if (ch === "/" && raw[i + 1] === "*") {
        const end = raw.indexOf("*/", i + 2);
        if (end === -1) break;
        i = end + 2;
        continue;
      }
      out += ch;
      i++;
    }
    return out;
  }

  function validateVarSubstitution(raw) {
    const lex = new Lexer(raw);
    const stack = []; // expected closing token types
    let foundVar = false;
    let depth = 0;

    function checkVarCall() {
      if (++depth > MAX_CALC_DEPTH) return false;
      const nameTok = lex.next();
      if (
        nameTok.type !== TK_IDENT ||
        !nameTok.value.startsWith("--") ||
        nameTok.value.length < 3
      ) {
        return false;
      }
      const sep = lex.next();
      if (sep.type === TK_RPAREN) {
        depth--;
        return true;
      }
      if (sep.type !== TK_COMMA) return false;
      // Validate balanced fallback tokens until matching ')'
      const innerStack = [];
      while (true) {
        const t = lex.next();
        if (t.type === TK_BAD || t.type === TK_EOF) return false;
        if (t.type === TK_FUNC) {
          if (t.lower === "var") {
            if (!checkVarCall()) return false;
          } else {
            innerStack.push(TK_RPAREN);
          }
        } else if (t.type === TK_LPAREN) {
          innerStack.push(TK_RPAREN);
        } else if (t.type === TK_LBRACK) {
          innerStack.push(TK_RBRACK);
        } else if (t.type === TK_DELIM && t.value === "{") {
          innerStack.push("}");
        } else if (t.type === TK_RPAREN) {
          if (innerStack.length === 0) {
            depth--;
            return true;
          }
          if (innerStack.pop() !== TK_RPAREN) return false;
        } else if (t.type === TK_RBRACK) {
          if (innerStack.pop() !== TK_RBRACK) return false;
        } else if (t.type === TK_DELIM && t.value === "}") {
          if (innerStack.pop() !== "}") return false;
        } else if (t.type === TK_DELIM && t.value === ";" && innerStack.length === 0) {
          return false;
        }
      }
    }

    while (true) {
      const t = lex.next();
      if (t.type === TK_BAD) return null;
      if (t.type === TK_EOF) break;
      if (t.type === TK_FUNC) {
        if (t.lower === "var") {
          foundVar = true;
          if (!checkVarCall()) return null;
        } else {
          stack.push(TK_RPAREN);
        }
      } else if (t.type === TK_LPAREN) {
        stack.push(TK_RPAREN);
      } else if (t.type === TK_LBRACK) {
        stack.push(TK_RBRACK);
      } else if (t.type === TK_DELIM) {
        if (t.value === "{" || t.value === "}" || t.value === ";" || t.value === "!") {
          return null;
        }
      } else if (t.type === TK_RPAREN) {
        if (stack.pop() !== TK_RPAREN) return null;
      } else if (t.type === TK_RBRACK) {
        if (stack.pop() !== TK_RBRACK) return null;
      }
    }

    if (!foundVar || stack.length !== 0) return null;
    const cleaned = stripCommentsOutsideStrings(raw).trim();
    return cleaned || null;
  }

  // --- CSS Values & Units Level 4 Math Functions ---

  function makeType(len = 0, pct = 0, angle = 0, time = 0, flex = 0, pctHint = null) {
    return { len, pct, angle, time, flex, pctHint };
  }

  const TYPE_NUM = makeType();
  const TYPE_LEN = makeType(1, 0, 0, 0, 0, null);
  const TYPE_PCT = makeType(0, 1, 0, 0, 0, null);
  const TYPE_LEN_PCT = makeType(1, 0, 0, 0, 0, "length");
  const TYPE_FLEX = makeType(0, 0, 0, 0, 1, null);
  const TYPE_ANGLE = makeType(0, 0, 1, 0, 0, null);
  const TYPE_TIME = makeType(0, 0, 0, 1, 0, null);

  function isNumType(t) {
    return t && t.len === 0 && t.pct === 0 && t.angle === 0 && t.time === 0 && t.flex === 0;
  }

  function isLenType(t) {
    return t && t.len === 1 && t.pct === 0 && t.angle === 0 && t.time === 0 && t.flex === 0 && !t.pctHint;
  }

  function isPctType(t) {
    return t && t.len === 0 && t.pct === 1 && t.angle === 0 && t.time === 0 && t.flex === 0;
  }

  function isLenPctType(t) {
    if (!t) return false;
    if (isLenType(t) || isPctType(t)) return true;
    return t.len === 1 && t.pct === 0 && t.angle === 0 && t.time === 0 && t.flex === 0 && t.pctHint === "length";
  }

  function isFlexType(t) {
    return t && t.len === 0 && t.pct === 0 && t.angle === 0 && t.time === 0 && t.flex === 1 && !t.pctHint;
  }

  function isAngleType(t) {
    return t && t.len === 0 && t.pct === 0 && t.angle === 1 && t.time === 0 && t.flex === 0 && !t.pctHint;
  }

  function addTypes(a, b) {
    if (!a || !b) return null;
    if (
      a.len === b.len &&
      a.pct === b.pct &&
      a.angle === b.angle &&
      a.time === b.time &&
      a.flex === b.flex
    ) {
      if (a.pctHint && b.pctHint && a.pctHint !== b.pctHint) return null;
      return makeType(a.len, a.pct, a.angle, a.time, a.flex, a.pctHint || b.pctHint);
    }
    // Length + Percentage -> <length-percentage>
    if ((isLenPctType(a) && isLenPctType(b))) {
      return TYPE_LEN_PCT;
    }
    return null;
  }

  function mulTypes(a, b) {
    if (!a || !b) return null;
    if (a.pctHint && b.pctHint && a.pctHint !== b.pctHint) return null;
    return makeType(
      a.len + b.len,
      a.pct + b.pct,
      a.angle + b.angle,
      a.time + b.time,
      a.flex + b.flex,
      a.pctHint || b.pctHint
    );
  }

  function divTypes(a, b) {
    if (!a || !b) return null;
    if (b.pctHint) return null;
    return makeType(
      a.len - b.len,
      a.pct - b.pct,
      a.angle - b.angle,
      a.time - b.time,
      a.flex - b.flex,
      a.pctHint
    );
  }

  function unitToType(unitLower) {
    if (LENGTH_UNITS.has(unitLower)) return TYPE_LEN;
    if (unitLower === "fr") return TYPE_FLEX;
    if (Object.prototype.hasOwnProperty.call(ANGLE_TO_DEG, unitLower)) return TYPE_ANGLE;
    if (Object.prototype.hasOwnProperty.call(TIME_TO_S, unitLower)) return TYPE_TIME;
    return null;
  }

  function canonicalizeDimInCalc(value, unitLower) {
    if (Object.prototype.hasOwnProperty.call(ABS_LENGTH_TO_PX, unitLower)) {
      return { op: "dim", value: value * ABS_LENGTH_TO_PX[unitLower], unit: "px", type: TYPE_LEN };
    }
    if (Object.prototype.hasOwnProperty.call(ANGLE_TO_DEG, unitLower)) {
      return { op: "dim", value: value * ANGLE_TO_DEG[unitLower], unit: "deg", type: TYPE_ANGLE };
    }
    if (Object.prototype.hasOwnProperty.call(TIME_TO_S, unitLower)) {
      return { op: "dim", value: value * TIME_TO_S[unitLower], unit: "s", type: TYPE_TIME };
    }
    return { op: "dim", value, unit: unitLower, type: unitToType(unitLower) };
  }

  function negateCalcNode(node) {
    if (node.op === "num" || node.op === "pct" || node.op === "dim") {
      return { ...node, value: -node.value };
    }
    if (node.op === "neg") return node.child;
    if (node.op === "sum") {
      return simplifySum(node.children.map(negateCalcNode), node.type);
    }
    if (node.op === "mul") {
      const next = node.children.slice();
      if (next.length > 0 && next[0].op === "num") {
        next[0] = { ...next[0], value: -next[0].value };
        return simplifyMul(next, node.type);
      }
      return { op: "neg", child: node, type: node.type };
    }
    return { op: "neg", child: node, type: node.type };
  }

  function scaleCalcNode(node, factor, resultType) {
    if (factor === 1) return { ...node, type: resultType || node.type };
    if (factor === -1) return negateCalcNode({ ...node, type: resultType || node.type });
    if (node.op === "num" || node.op === "pct" || node.op === "dim") {
      return { ...node, value: node.value * factor, type: resultType || node.type };
    }
    if (node.op === "sum") {
      return simplifySum(
        node.children.map((c) => scaleCalcNode(c, factor, c.type)),
        resultType || node.type
      );
    }
    if (node.op === "neg") {
      return scaleCalcNode(node.child, -factor, resultType || node.type);
    }
    return {
      op: "mul",
      children: [{ op: "num", value: factor, type: TYPE_NUM }, node],
      type: resultType || node.type,
    };
  }

  function simplifySum(rawChildren, type) {
    const flat = [];
    for (let i = 0; i < rawChildren.length; i++) {
      const c = rawChildren[i];
      if (c.op === "sum") {
        for (let j = 0; j < c.children.length; j++) flat.push(c.children[j]);
      } else {
        flat.push(c);
      }
    }

    let hasNum = false;
    let numSum = 0;
    let hasPct = false;
    let pctSum = 0;
    const dimMap = new Map();
    const others = [];

    for (let i = 0; i < flat.length; i++) {
      const c = flat[i];
      if (c.op === "num") {
        hasNum = true;
        numSum += c.value;
      } else if (c.op === "pct") {
        hasPct = true;
        pctSum += c.value;
      } else if (c.op === "dim") {
        const prev = dimMap.get(c.unit);
        dimMap.set(c.unit, prev === undefined ? c.value : prev + c.value);
      } else {
        others.push(c);
      }
    }

    const out = [];
    // CSS Values 4 §10.10.1 canonical sum ordering:
    // 1. number, 2. percentage, 3. dimensions sorted ASCII-lexicographically by unit, 4. others
    if (hasNum) {
      out.push({ op: "num", value: numSum, type: TYPE_NUM });
    }
    if (hasPct) {
      out.push({ op: "pct", value: pctSum, type: TYPE_PCT });
    }
    if (dimMap.size > 0) {
      const units = Array.from(dimMap.keys()).sort();
      for (let i = 0; i < units.length; i++) {
        const u = units[i];
        out.push({ op: "dim", value: dimMap.get(u), unit: u, type: unitToType(u) });
      }
    }
    for (let i = 0; i < others.length; i++) {
      out.push(others[i]);
    }

    if (out.length === 1) {
      return out[0];
    }
    return { op: "sum", children: out, type };
  }

  function simplifyMul(rawChildren, type) {
    let scalar = 1;
    const nonNums = [];
    for (let i = 0; i < rawChildren.length; i++) {
      const c = rawChildren[i];
      if (c.op === "num") {
        scalar *= c.value;
      } else if (c.op === "mul") {
        for (let j = 0; j < c.children.length; j++) {
          const inner = c.children[j];
          if (inner.op === "num") scalar *= inner.value;
          else nonNums.push(inner);
        }
      } else {
        nonNums.push(c);
      }
    }

    if (nonNums.length === 0) {
      return { op: "num", value: scalar, type: TYPE_NUM };
    }
    if (nonNums.length === 1) {
      return scaleCalcNode(nonNums[0], scalar, type);
    }
    const children = scalar === 1
      ? nonNums
      : [{ op: "num", value: scalar, type: TYPE_NUM }, ...nonNums];
    return { op: "mul", children, type };
  }

  function simplifyDiv(lhs, rhs, type) {
    if (rhs.op === "num") {
      return scaleCalcNode(lhs, 1 / rhs.value, type);
    }
    if (lhs.op === "dim" && rhs.op === "dim" && lhs.unit === rhs.unit) {
      return { op: "num", value: lhs.value / rhs.value, type: TYPE_NUM };
    }
    if (lhs.op === "pct" && rhs.op === "pct") {
      return { op: "num", value: lhs.value / rhs.value, type: TYPE_NUM };
    }
    return { op: "div", left: lhs, right: rhs, type };
  }

  function comparableValues(nodes) {
    if (nodes.length === 0) return null;
    const first = nodes[0];
    if (first.op !== "num" && first.op !== "pct" && first.op !== "dim") return null;
    const vals = [first.value];
    for (let i = 1; i < nodes.length; i++) {
      const n = nodes[i];
      if (n.op !== first.op) return null;
      if (first.op === "dim" && n.unit !== first.unit) return null;
      vals.push(n.value);
    }
    return { proto: first, vals };
  }

  function makeLikeProto(proto, value) {
    if (proto.op === "dim") return { op: "dim", value, unit: proto.unit, type: proto.type };
    return { op: proto.op, value, type: proto.type };
  }

  function simplifyMathFn(name, args, type, extra) {
    if (name === "calc") {
      return args[0];
    }
    if (name === "min" || name === "max") {
      const cmp = comparableValues(args);
      if (cmp) {
        const res = name === "min" ? Math.min(...cmp.vals) : Math.max(...cmp.vals);
        return makeLikeProto(cmp.proto, res);
      }
      return { op: "fn", name, args, type };
    }
    if (name === "clamp") {
      const cmp = comparableValues(args);
      if (cmp) {
        const res = Math.max(cmp.vals[0], Math.min(cmp.vals[1], cmp.vals[2]));
        return makeLikeProto(cmp.proto, res);
      }
      return { op: "fn", name, args, type };
    }
    if (name === "abs") {
      const a = args[0];
      if (a.op === "num" || a.op === "pct" || a.op === "dim") {
        return makeLikeProto(a, Math.abs(a.value));
      }
      return { op: "fn", name, args, type };
    }
    if (name === "sign") {
      const a = args[0];
      if (a.op === "num" || a.op === "pct" || a.op === "dim") {
        const v = a.value;
        const s = Number.isNaN(v) ? NaN : v > 0 ? 1 : v < 0 ? -1 : v;
        return { op: "num", value: s, type: TYPE_NUM };
      }
      return { op: "fn", name, args, type: TYPE_NUM };
    }
    if (name === "mod" || name === "rem") {
      const cmp = comparableValues(args);
      if (cmp) {
        const [a, b] = cmp.vals;
        let res;
        if (b === 0 || !Number.isFinite(a) || Number.isNaN(a) || Number.isNaN(b)) {
          res = NaN;
        } else if (name === "rem") {
          res = a % b;
        } else {
          res = ((a % b) + b) % b;
          if (b < 0 && res > 0) res += b;
        }
        return makeLikeProto(cmp.proto, res);
      }
      return { op: "fn", name, args, type };
    }
    if (name === "round") {
      const cmp = comparableValues(args);
      if (cmp) {
        const a = cmp.vals[0];
        const b = cmp.vals.length > 1 ? cmp.vals[1] : 1;
        const strat = extra || "nearest";
        let res;
        if (b === 0) {
          res = NaN;
        } else {
          const q = a / b;
          if (strat === "up") res = Math.ceil(q) * b;
          else if (strat === "down") res = Math.floor(q) * b;
          else if (strat === "to-zero") res = Math.trunc(q) * b;
          else res = Math.round(q) * b;
        }
        return makeLikeProto(cmp.proto, res);
      }
      return { op: "fn", name, args, extra, type };
    }
    if (name === "sin" || name === "cos" || name === "tan") {
      const a = args[0];
      if (a.op === "num" || (a.op === "dim" && a.unit === "deg")) {
        const rad = a.op === "dim" ? (a.value * Math.PI) / 180 : a.value;
        const val = name === "sin" ? Math.sin(rad) : name === "cos" ? Math.cos(rad) : Math.tan(rad);
        return { op: "num", value: val, type: TYPE_NUM };
      }
      return { op: "fn", name, args, type: TYPE_NUM };
    }
    if (name === "asin" || name === "acos" || name === "atan") {
      const a = args[0];
      if (a.op === "num") {
        const rad = name === "asin" ? Math.asin(a.value) : name === "acos" ? Math.acos(a.value) : Math.atan(a.value);
        return { op: "dim", value: (rad * 180) / Math.PI, unit: "deg", type: TYPE_ANGLE };
      }
      return { op: "fn", name, args, type: TYPE_ANGLE };
    }
    if (name === "atan2") {
      const cmp = comparableValues(args);
      if (cmp) {
        return {
          op: "dim",
          value: (Math.atan2(cmp.vals[0], cmp.vals[1]) * 180) / Math.PI,
          unit: "deg",
          type: TYPE_ANGLE,
        };
      }
      return { op: "fn", name, args, type: TYPE_ANGLE };
    }
    if (name === "pow" && args[0].op === "num" && args[1].op === "num") {
      return { op: "num", value: Math.pow(args[0].value, args[1].value), type: TYPE_NUM };
    }
    if (name === "sqrt" && args[0].op === "num") {
      return { op: "num", value: Math.sqrt(args[0].value), type: TYPE_NUM };
    }
    if (name === "exp" && args[0].op === "num") {
      return { op: "num", value: Math.exp(args[0].value), type: TYPE_NUM };
    }
    if (name === "log" && args[0].op === "num" && (args.length === 1 || args[1].op === "num")) {
      const v = args.length === 1 ? Math.log(args[0].value) : Math.log(args[0].value) / Math.log(args[1].value);
      return { op: "num", value: v, type: TYPE_NUM };
    }
    if (name === "hypot") {
      const cmp = comparableValues(args);
      if (cmp) {
        return makeLikeProto(cmp.proto, Math.hypot(...cmp.vals));
      }
      return { op: "fn", name, args, type };
    }
    return { op: "fn", name, args, extra, type };
  }

  function parseCalcValue(lex, depth) {
    if (depth > MAX_CALC_DEPTH) return null;
    const t = lex.peek();
    if (t.type === TK_NUM) {
      lex.next();
      return { op: "num", value: t.value, type: TYPE_NUM };
    }
    if (t.type === TK_PCT) {
      lex.next();
      return { op: "pct", value: t.value, type: TYPE_PCT };
    }
    if (t.type === TK_DIM) {
      const ty = unitToType(t.lower);
      if (!ty) return null;
      lex.next();
      return canonicalizeDimInCalc(t.value, t.lower);
    }
    if (t.type === TK_IDENT) {
      if (t.lower === "e") {
        lex.next();
        return { op: "num", value: Math.E, type: TYPE_NUM };
      }
      if (t.lower === "pi") {
        lex.next();
        return { op: "num", value: Math.PI, type: TYPE_NUM };
      }
      if (t.lower === "infinity") {
        lex.next();
        return { op: "num", value: Infinity, type: TYPE_NUM };
      }
      if (t.lower === "-infinity") {
        lex.next();
        return { op: "num", value: -Infinity, type: TYPE_NUM };
      }
      if (t.lower === "nan") {
        lex.next();
        return { op: "num", value: NaN, type: TYPE_NUM };
      }
      return null;
    }
    if (t.type === TK_LPAREN) {
      lex.next();
      const inner = parseCalcSum(lex, depth + 1);
      if (!inner) return null;
      if (lex.next().type !== TK_RPAREN) return null;
      return inner;
    }
    if (t.type === TK_FUNC && CALC_FUNCTIONS.has(t.lower)) {
      return parseMathFunctionNode(lex, depth + 1);
    }
    return null;
  }

  function parseCalcProduct(lex, depth) {
    let left = parseCalcValue(lex, depth);
    if (!left) return null;
    while (true) {
      const t = lex.peek();
      if (t.type === TK_DELIM && t.value === "*") {
        lex.next();
        const right = parseCalcValue(lex, depth);
        if (!right) return null;
        const ty = mulTypes(left.type, right.type);
        if (!ty) return null;
        left = simplifyMul([left, right], ty);
      } else if (t.type === TK_SLASH) {
        lex.next();
        const right = parseCalcValue(lex, depth);
        if (!right) return null;
        const ty = divTypes(left.type, right.type);
        if (!ty) return null;
        left = simplifyDiv(left, right, ty);
      } else {
        break;
      }
    }
    return left;
  }

  function parseCalcSum(lex, depth) {
    const first = parseCalcProduct(lex, depth);
    if (!first) return null;
    const terms = [first];
    let sumType = first.type;

    while (true) {
      const op = lex.peek();
      if (op.type === TK_DELIM && (op.value === "+" || op.value === "-")) {
        // CSS Values 4: '+' and '-' in <calc-sum> MUST have whitespace on both sides.
        if (!op.wsBefore) return null;
        lex.next();
        const nextTok = lex.peek();
        if (!nextTok.wsBefore) return null;
        const rhs = parseCalcProduct(lex, depth);
        if (!rhs) return null;
        const combined = addTypes(sumType, rhs.type);
        if (!combined) return null;
        sumType = combined;
        terms.push(op.value === "-" ? negateCalcNode(rhs) : rhs);
      } else {
        break;
      }
    }

    if (terms.length === 1) return terms[0];
    return simplifySum(terms, sumType);
  }

  function parseMathFunctionNode(lex, depth) {
    if (depth > MAX_CALC_DEPTH) return null;
    const fnTok = lex.next();
    if (fnTok.type !== TK_FUNC) return null;
    const name = fnTok.lower;

    if (name === "sibling-index" || name === "sibling-count") {
      if (lex.next().type !== TK_RPAREN) return null;
      return { op: "fn", name, args: [], type: TYPE_NUM, isTreeCounting: true };
    }

    if (name === "calc") {
      const inner = parseCalcSum(lex, depth + 1);
      if (!inner) return null;
      if (lex.next().type !== TK_RPAREN) return null;
      return inner;
    }

    if (name === "round") {
      let extra = null;
      const firstPeek = lex.peek();
      if (firstPeek.type === TK_IDENT && ROUND_STRATEGIES.has(firstPeek.lower)) {
        lex.next();
        extra = firstPeek.lower;
        if (lex.next().type !== TK_COMMA) return null;
      }
      const a = parseCalcSum(lex, depth + 1);
      if (!a) return null;
      const args = [a];
      let resType = a.type;
      if (lex.peek().type === TK_COMMA) {
        lex.next();
        const b = parseCalcSum(lex, depth + 1);
        if (!b) return null;
        resType = addTypes(a.type, b.type);
        if (!resType) return null;
        args.push(b);
      } else if (!isNumType(a.type)) {
        // Omitting step B is only valid when A is a <number>
        return null;
      }
      if (lex.next().type !== TK_RPAREN) return null;
      return simplifyMathFn("round", args, resType, extra);
    }

    // Parse comma-separated <calc-sum> arguments
    const args = [];
    while (true) {
      const arg = parseCalcSum(lex, depth + 1);
      if (!arg) return null;
      args.push(arg);
      const sep = lex.peek();
      if (sep.type === TK_COMMA) {
        lex.next();
        continue;
      }
      if (sep.type === TK_RPAREN) {
        lex.next();
        break;
      }
      return null;
    }

    if (name === "min" || name === "max" || name === "hypot") {
      let ty = args[0].type;
      for (let i = 1; i < args.length; i++) {
        ty = addTypes(ty, args[i].type);
        if (!ty) return null;
      }
      return simplifyMathFn(name, args, ty);
    }
    if (name === "clamp") {
      if (args.length !== 3) return null;
      let ty = addTypes(args[0].type, args[1].type);
      ty = addTypes(ty, args[2].type);
      if (!ty) return null;
      return simplifyMathFn("clamp", args, ty);
    }
    if (name === "mod" || name === "rem") {
      if (args.length !== 2) return null;
      const ty = addTypes(args[0].type, args[1].type);
      if (!ty) return null;
      return simplifyMathFn(name, args, ty);
    }
    if (name === "abs") {
      if (args.length !== 1) return null;
      return simplifyMathFn("abs", args, args[0].type);
    }
    if (name === "sign") {
      if (args.length !== 1) return null;
      return simplifyMathFn("sign", args, TYPE_NUM);
    }
    if (name === "sin" || name === "cos" || name === "tan") {
      if (args.length !== 1) return null;
      if (!isNumType(args[0].type) && !isAngleType(args[0].type)) return null;
      return simplifyMathFn(name, args, TYPE_NUM);
    }
    if (name === "asin" || name === "acos" || name === "atan") {
      if (args.length !== 1 || !isNumType(args[0].type)) return null;
      return simplifyMathFn(name, args, TYPE_ANGLE);
    }
    if (name === "atan2") {
      if (args.length !== 2) return null;
      const ty = addTypes(args[0].type, args[1].type);
      if (!ty) return null;
      return simplifyMathFn("atan2", args, TYPE_ANGLE);
    }
    if (name === "pow") {
      if (args.length !== 2 || !isNumType(args[0].type) || !isNumType(args[1].type)) return null;
      return simplifyMathFn("pow", args, TYPE_NUM);
    }
    if (name === "sqrt" || name === "exp") {
      if (args.length !== 1 || !isNumType(args[0].type)) return null;
      return simplifyMathFn(name, args, TYPE_NUM);
    }
    if (name === "log") {
      if (args.length < 1 || args.length > 2) return null;
      if (!isNumType(args[0].type)) return null;
      if (args.length === 2 && !isNumType(args[1].type)) return null;
      return simplifyMathFn("log", args, TYPE_NUM);
    }
    return null;
  }

  function serializeCalcLiteral(node, positiveOnly) {
    const val = positiveOnly ? Math.abs(node.value) : node.value;
    if (node.op === "num") return formatNumber(val);
    if (node.op === "pct") {
      if (!Number.isFinite(val)) return `${formatNumber(val)} * 1%`;
      return `${formatNumber(val)}%`;
    }
    if (node.op === "dim") {
      if (!Number.isFinite(val)) return `${formatNumber(val)} * 1${node.unit}`;
      return `${formatNumber(val)}${node.unit}`;
    }
    return "";
  }

  function serializeCalcInner(node) {
    if (node.op === "num" || node.op === "pct" || node.op === "dim") {
      return serializeCalcLiteral(node, false);
    }
    if (node.op === "neg") {
      const inner = serializeCalcInner(node.child);
      return node.child.op === "sum" ? `-1 * (${inner})` : `-1 * ${inner}`;
    }
    if (node.op === "sum") {
      let out = serializeCalcInner(node.children[0]);
      for (let i = 1; i < node.children.length; i++) {
        const c = node.children[i];
        if (c.op === "neg") {
          const inner = serializeCalcInner(c.child);
          out += c.child.op === "sum" ? ` - (${inner})` : ` - ${inner}`;
        } else if (
          (c.op === "num" || c.op === "pct" || c.op === "dim") &&
          c.value < 0
        ) {
          out += " - " + serializeCalcLiteral(c, true);
        } else {
          out += " + " + serializeCalcInner(c);
        }
      }
      return out;
    }
    if (node.op === "mul") {
      return node.children
        .map((c) => (c.op === "sum" ? `(${serializeCalcInner(c)})` : serializeCalcInner(c)))
        .join(" * ");
    }
    if (node.op === "div") {
      const l = node.left.op === "sum" ? `(${serializeCalcInner(node.left)})` : serializeCalcInner(node.left);
      const r =
        node.right.op === "sum" || node.right.op === "mul" || node.right.op === "div"
          ? `(${serializeCalcInner(node.right)})`
          : serializeCalcInner(node.right);
      return `${l} / ${r}`;
    }
    if (node.op === "fn") {
      const parts = [];
      if (node.extra && node.extra !== "nearest") parts.push(node.extra);
      for (let i = 0; i < node.args.length; i++) {
        parts.push(serializeCalcInner(node.args[i]));
      }
      return `${node.name}(${parts.join(", ")})`;
    }
    return "";
  }

  function serializeTopMath(node, outerFnName) {
    if (node.op === "fn") {
      if (node.isTreeCounting && outerFnName === "calc") {
        return `calc(${serializeCalcInner(node)})`;
      }
      return serializeCalcInner(node);
    }
    return `calc(${serializeCalcInner(node)})`;
  }

  function parseMathValue(lex, expectedKind) {
    const t = lex.peek();
    if (t.type !== TK_FUNC || !CALC_FUNCTIONS.has(t.lower)) return null;
    const outerName = t.lower;
    const node = parseMathFunctionNode(lex, 0);
    if (!node) return null;
    if (expectedKind === "int") {
      if (!isNumType(node.type)) return null;
    } else if (expectedKind === "length-percentage") {
      if (!isLenPctType(node.type)) return null;
    } else if (expectedKind === "flex") {
      if (!isFlexType(node.type)) return null;
    } else if (expectedKind === "track-breadth") {
      if (!isLenPctType(node.type) && !isFlexType(node.type)) return null;
    } else {
      return null;
    }
    return {
      kind: "math",
      isFlex: isFlexType(node.type),
      isLenPct: isLenPctType(node.type),
      serialized: serializeTopMath(node, outerName),
    };
  }

  // --- <grid-line> & Placement Properties ---

  const AUTO_LINE = Object.freeze({ kind: "auto" });

  function isValidGridLineIdent(tok) {
    if (tok.type !== TK_IDENT) return false;
    const l = tok.lower;
    if (FORBIDDEN_CUSTOM_IDENTS.has(l) || l === "auto" || l === "span") return false;
    return true;
  }

  function parseGridLine(lex) {
    const t0 = lex.peek();
    if (t0.type === TK_IDENT && t0.lower === "auto") {
      lex.next();
      return AUTO_LINE;
    }

    // Collect up to 3 components (span, int, custom-ident), tracking span position!
    // Valid patterns per CSS Grid §8.3:
    //   <custom-ident>
    //   <int>
    //   <int> <custom-ident>  |  <custom-ident> <int>
    //   span && [ <int> || <custom-ident> ]  (NOTE: span MUST be first OR last, NEVER middle!)
    const parts = [];
    while (parts.length < 4) {
      const t = lex.peek();
      if (t.type === TK_EOF || t.type === TK_SLASH) break;
      if (t.type === TK_IDENT) {
        if (t.lower === "span") {
          lex.next();
          parts.push({ k: "span" });
          continue;
        }
        if (isValidGridLineIdent(t)) {
          lex.next();
          parts.push({ k: "ident", value: t.value });
          continue;
        }
        return null;
      }
      if (t.type === TK_NUM) {
        if (!t.isInt) return null;
        lex.next();
        parts.push({ k: "int", lit: true, value: t.value });
        continue;
      }
      if (t.type === TK_FUNC && CALC_FUNCTIONS.has(t.lower)) {
        const m = parseMathValue(lex, "int");
        if (!m) return null;
        parts.push({ k: "int", lit: false, serialized: m.serialized });
        continue;
      }
      return null;
    }

    if (parts.length === 0 || parts.length > 3) return null;

    let spanIdx = -1;
    let intPart = null;
    let identPart = null;

    for (let i = 0; i < parts.length; i++) {
      const p = parts[i];
      if (p.k === "span") {
        if (spanIdx !== -1) return null;
        spanIdx = i;
      } else if (p.k === "int") {
        if (intPart !== null) return null;
        intPart = p;
      } else if (p.k === "ident") {
        if (identPart !== null) return null;
        identPart = p;
      }
    }

    if (spanIdx !== -1) {
      // `span` alone is invalid
      if (!intPart && !identPart) return null;
      // `span` CANNOT appear between <integer> and <custom-ident>
      if (parts.length === 3 && spanIdx === 1) return null;
      // Literal integer with `span` must be >= 1
      if (intPart && intPart.lit && intPart.value < 1) return null;
      return {
        kind: "span",
        int: intPart,
        ident: identPart ? identPart.value : null,
      };
    }

    if (intPart) {
      // Literal integer without `span` must be non-zero
      if (intPart.lit && intPart.value === 0) return null;
      return {
        kind: "int",
        int: intPart,
        ident: identPart ? identPart.value : null,
      };
    }

    if (identPart) {
      return { kind: "ident", ident: identPart.value };
    }

    return null;
  }

  function serializeGridLine(line) {
    if (line.kind === "auto") return "auto";
    if (line.kind === "ident") return serializeIdent(line.ident);
    if (line.kind === "int") {
      const n = line.int.lit ? formatNumber(line.int.value) : line.int.serialized;
      return line.ident ? `${n} ${serializeIdent(line.ident)}` : n;
    }
    if (line.kind === "span") {
      const hasIdent = line.ident !== null;
      if (hasIdent && (!line.int || (line.int.lit && line.int.value === 1))) {
        return `span ${serializeIdent(line.ident)}`;
      }
      const n = line.int.lit ? formatNumber(line.int.value) : line.int.serialized;
      return hasIdent ? `span ${n} ${serializeIdent(line.ident)}` : `span ${n}`;
    }
    return "";
  }

  function gridLineEquals(a, b) {
    if (a.kind !== b.kind) return false;
    if (a.kind === "auto") return true;
    if (a.kind === "ident") return a.ident === b.ident;
    return serializeGridLine(a) === serializeGridLine(b);
  }

  function parseGridLineList(lex, maxCount) {
    const first = parseGridLine(lex);
    if (!first) return null;
    const list = [first];
    while (lex.peek().type === TK_SLASH) {
      if (list.length >= maxCount) return null;
      lex.next();
      const nextLine = parseGridLine(lex);
      if (!nextLine) return null;
      list.push(nextLine);
    }
    if (lex.peek().type !== TK_EOF) return null;
    return list;
  }

  function expandGridRowOrCol(parts) {
    const start = parts[0];
    const end = parts.length === 2 ? parts[1] : start.kind === "ident" ? start : AUTO_LINE;
    return [start, end];
  }

  function composeGridRowOrCol(start, end) {
    const implicitEnd = start.kind === "ident" ? start : AUTO_LINE;
    if (gridLineEquals(end, implicitEnd)) return serializeGridLine(start);
    return `${serializeGridLine(start)} / ${serializeGridLine(end)}`;
  }

  function expandGridArea(parts) {
    const rs = parts[0];
    const cs = parts.length >= 2 ? parts[1] : rs.kind === "ident" ? rs : AUTO_LINE;
    const re = parts.length >= 3 ? parts[2] : rs.kind === "ident" ? rs : AUTO_LINE;
    const ce = parts.length >= 4 ? parts[3] : cs.kind === "ident" ? cs : AUTO_LINE;
    return [rs, cs, re, ce];
  }

  function composeGridArea(rs, cs, re, ce) {
    const implicitCe = cs.kind === "ident" ? cs : AUTO_LINE;
    if (!gridLineEquals(ce, implicitCe)) {
      return `${serializeGridLine(rs)} / ${serializeGridLine(cs)} / ${serializeGridLine(re)} / ${serializeGridLine(ce)}`;
    }
    const implicitRe = rs.kind === "ident" ? rs : AUTO_LINE;
    if (!gridLineEquals(re, implicitRe)) {
      return `${serializeGridLine(rs)} / ${serializeGridLine(cs)} / ${serializeGridLine(re)}`;
    }
    const implicitCs = rs.kind === "ident" ? rs : AUTO_LINE;
    if (!gridLineEquals(cs, implicitCs)) {
      return `${serializeGridLine(rs)} / ${serializeGridLine(cs)}`;
    }
    return serializeGridLine(rs);
  }

  // --- grid-auto-flow ---

  function parseGridAutoFlow(lex) {
    let dir = null;
    let dense = false;
    let count = 0;
    while (lex.peek().type !== TK_EOF) {
      const t = lex.next();
      if (t.type !== TK_IDENT) return null;
      count++;
      if (t.lower === "row" || t.lower === "column") {
        if (dir !== null) return null;
        dir = t.lower;
      } else if (t.lower === "dense") {
        if (dense) return null;
        dense = true;
      } else {
        return null;
      }
    }
    if (count === 0) return null;
    if (dir === "column") return dense ? "column dense" : "column";
    return dense ? "dense" : "row";
  }

  // --- Track Sizing Primitives ---

  const AUTO_TRACK = Object.freeze({
    kind: "kw",
    value: "auto",
    isFixed: false,
    isIntrinsic: true,
    serialized: "auto",
  });

  function parseLengthPercentage(lex) {
    const t = lex.peek();
    if (t.type === TK_NUM) {
      // Only bare 0 is a valid <length>
      if (t.value !== 0) return null;
      lex.next();
      return { kind: "lenpct", serialized: "0px" };
    }
    if (t.type === TK_DIM) {
      if (!LENGTH_UNITS.has(t.lower) || t.value < 0) return null;
      lex.next();
      return { kind: "lenpct", serialized: `${formatNumber(t.value)}${t.lower}` };
    }
    if (t.type === TK_PCT) {
      if (t.value < 0) return null;
      lex.next();
      return { kind: "lenpct", serialized: `${formatNumber(t.value)}%` };
    }
    if (t.type === TK_FUNC && CALC_FUNCTIONS.has(t.lower)) {
      const m = parseMathValue(lex, "length-percentage");
      if (!m) return null;
      return { kind: "lenpct", serialized: m.serialized };
    }
    return null;
  }

  function parseTrackBreadth(lex, allowFlex) {
    const t = lex.peek();
    if (t.type === TK_IDENT) {
      if (t.lower === "auto" || t.lower === "min-content" || t.lower === "max-content") {
        lex.next();
        return {
          kind: "kw",
          value: t.lower,
          isFixedBreadth: false,
          isInflexible: true,
          serialized: t.lower,
        };
      }
      return null;
    }
    if (t.type === TK_DIM) {
      if (t.lower === "fr") {
        if (!allowFlex || t.value < 0) return null;
        lex.next();
        return {
          kind: "flex",
          isFixedBreadth: false,
          isInflexible: false,
          serialized: `${formatNumber(t.value)}fr`,
        };
      }
      if (!LENGTH_UNITS.has(t.lower) || t.value < 0) return null;
      lex.next();
      return {
        kind: "lenpct",
        isFixedBreadth: true,
        isInflexible: true,
        serialized: `${formatNumber(t.value)}${t.lower}`,
      };
    }
    if (t.type === TK_PCT) {
      if (t.value < 0) return null;
      lex.next();
      return {
        kind: "lenpct",
        isFixedBreadth: true,
        isInflexible: true,
        serialized: `${formatNumber(t.value)}%`,
      };
    }
    if (t.type === TK_NUM) {
      if (t.value !== 0) return null;
      lex.next();
      return {
        kind: "lenpct",
        isFixedBreadth: true,
        isInflexible: true,
        serialized: "0px",
      };
    }
    if (t.type === TK_FUNC && CALC_FUNCTIONS.has(t.lower)) {
      const m = parseMathValue(lex, allowFlex ? "track-breadth" : "length-percentage");
      if (!m) return null;
      return {
        kind: m.isFlex ? "flex" : "lenpct",
        isFixedBreadth: m.isLenPct,
        isInflexible: m.isLenPct,
        serialized: m.serialized,
      };
    }
    return null;
  }

  function parseTrackSize(lex) {
    const t = lex.peek();
    if (t.type === TK_FUNC && t.lower === "minmax") {
      lex.next();
      const minB = parseTrackBreadth(lex, false);
      if (!minB) return null;
      if (lex.next().type !== TK_COMMA) return null;
      const maxB = parseTrackBreadth(lex, true);
      if (!maxB) return null;
      if (lex.next().type !== TK_RPAREN) return null;
      // <fixed-size>: minmax(<fixed-breadth>, <track-breadth>) | minmax(<inflexible-breadth>, <fixed-breadth>)
      const isFixed = minB.isFixedBreadth || maxB.isFixedBreadth;
      // <intrinsic-size> (CSS Grid 3): minmax(<inflexible-breadth>, <inflexible-breadth>)
      const isIntrinsic = !isFixed && minB.isInflexible && maxB.isInflexible;
      return {
        kind: "minmax",
        isFixed,
        isIntrinsic,
        serialized: `minmax(${minB.serialized}, ${maxB.serialized})`,
      };
    }
    if (t.type === TK_FUNC && t.lower === "fit-content") {
      lex.next();
      const arg = parseLengthPercentage(lex);
      if (!arg) return null;
      if (lex.next().type !== TK_RPAREN) return null;
      return {
        kind: "fit-content",
        isFixed: false,
        isIntrinsic: true,
        serialized: `fit-content(${arg.serialized})`,
      };
    }
    const b = parseTrackBreadth(lex, true);
    if (!b) return null;
    if (b.kind === "kw") {
      return {
        kind: "kw",
        value: b.value,
        isFixed: false,
        isIntrinsic: true,
        serialized: b.serialized,
      };
    }
    return {
      kind: b.kind,
      isFixed: b.isFixedBreadth,
      isIntrinsic: false,
      serialized: b.serialized,
    };
  }

  function parseTrackSizeList(lex, stopAtSlash) {
    const tracks = [];
    while (true) {
      const t = lex.peek();
      if (t.type === TK_EOF || (stopAtSlash && t.type === TK_SLASH)) break;
      const ts = parseTrackSize(lex);
      if (!ts) return null;
      tracks.push(ts);
    }
    if (tracks.length === 0) return null;
    return tracks;
  }

  function serializeTrackSizeList(tracks) {
    return tracks.map((t) => t.serialized).join(" ");
  }

  function isInitialAutoTrackList(tracks) {
    return tracks.length === 1 && tracks[0].kind === "kw" && tracks[0].value === "auto";
  }

  // --- <line-names>, repeat(), and Template Track Lists ---

  function parseLineNames(lex) {
    if (lex.next().type !== TK_LBRACK) return null;
    const names = [];
    while (true) {
      const t = lex.peek();
      if (t.type === TK_RBRACK) {
        lex.next();
        return names;
      }
      if (t.type !== TK_IDENT) return null;
      const l = t.lower;
      if (FORBIDDEN_CUSTOM_IDENTS.has(l) || l === "auto" || l === "span") return null;
      lex.next();
      names.push(t.value);
    }
  }

  function serializeLineNames(names) {
    if (!names || names.length === 0) return "";
    return `[${names.map(serializeIdent).join(" ")}]`;
  }

  function parseRepeat(lex) {
    const fn = lex.next();
    if (fn.type !== TK_FUNC || fn.lower !== "repeat") return null;

    let isAuto = false;
    let countStr = "";
    const ct = lex.peek();
    if (ct.type === TK_IDENT && (ct.lower === "auto-fill" || ct.lower === "auto-fit")) {
      lex.next();
      isAuto = true;
      countStr = ct.lower;
    } else if (ct.type === TK_NUM) {
      if (!ct.isInt || ct.value < 1) return null;
      lex.next();
      countStr = formatNumber(ct.value);
    } else if (ct.type === TK_FUNC && CALC_FUNCTIONS.has(ct.lower)) {
      const m = parseMathValue(lex, "int");
      if (!m) return null;
      countStr = m.serialized;
    } else {
      return null;
    }

    if (lex.next().type !== TK_COMMA) return null;

    const items = [];
    let trailingLines = [];
    let allFixed = true;
    let allAutoRepeatValid = true;

    while (true) {
      const t = lex.peek();
      if (t.type === TK_RPAREN) {
        lex.next();
        break;
      }
      let lines = [];
      if (t.type === TK_LBRACK) {
        lines = parseLineNames(lex);
        if (lines === null) return null;
        const afterLn = lex.peek();
        if (afterLn.type === TK_LBRACK) return null; // consecutive <line-names> forbidden
        if (afterLn.type === TK_RPAREN) {
          lex.next();
          trailingLines = lines;
          break;
        }
      }
      const ts = parseTrackSize(lex);
      if (!ts) return null;
      if (!ts.isFixed) allFixed = false;
      if (!ts.isFixed && !ts.isIntrinsic) allAutoRepeatValid = false;
      items.push({ lines, track: ts });
    }

    if (items.length === 0) return null;
    if (isAuto && !allAutoRepeatValid) return null;

    const innerParts = [];
    for (let i = 0; i < items.length; i++) {
      if (items[i].lines.length > 0) innerParts.push(serializeLineNames(items[i].lines));
      innerParts.push(items[i].track.serialized);
    }
    if (trailingLines.length > 0) innerParts.push(serializeLineNames(trailingLines));

    return {
      kind: "repeat",
      isAuto,
      allFixed,
      serialized: `repeat(${countStr}, ${innerParts.join(" ")})`,
    };
  }

  const NONE_TRACK_LIST = Object.freeze({ kind: "none", serialized: "none" });

  function parseTemplateTrackList(lex, opts) {
    const allowNone = Boolean(opts && opts.allowNone);
    const explicitOnly = Boolean(opts && opts.explicitOnly);
    const stopAtSlash = Boolean(opts && opts.stopAtSlash);

    const first = lex.peek();
    if (allowNone && first.type === TK_IDENT && first.lower === "none") {
      lex.next();
      const after = lex.peek();
      if (after.type === TK_EOF || (stopAtSlash && after.type === TK_SLASH)) {
        return NONE_TRACK_LIST;
      }
      return null;
    }

    const items = [];
    let trailingLines = [];
    let hasAutoRepeat = false;
    let hasNonFixedOutsideAuto = false;
    let hasAnyRepeat = false;

    while (true) {
      const t = lex.peek();
      if (t.type === TK_EOF || (stopAtSlash && t.type === TK_SLASH)) break;

      let lines = [];
      if (t.type === TK_LBRACK) {
        lines = parseLineNames(lex);
        if (lines === null) return null;
        const afterLn = lex.peek();
        if (afterLn.type === TK_LBRACK) return null; // consecutive <line-names> forbidden
        if (afterLn.type === TK_EOF || (stopAtSlash && afterLn.type === TK_SLASH)) {
          if (items.length === 0) return null;
          trailingLines = lines;
          break;
        }
      }

      const nextTok = lex.peek();
      if (nextTok.type === TK_FUNC && nextTok.lower === "repeat") {
        if (explicitOnly) return null;
        const rep = parseRepeat(lex);
        if (!rep) return null;
        hasAnyRepeat = true;
        if (rep.isAuto) {
          if (hasAutoRepeat) return null;
          hasAutoRepeat = true;
        } else if (!rep.allFixed) {
          hasNonFixedOutsideAuto = true;
        }
        items.push({ lines, entry: rep });
      } else {
        const ts = parseTrackSize(lex);
        if (!ts) return null;
        if (!ts.isFixed) hasNonFixedOutsideAuto = true;
        items.push({ lines, entry: ts });
      }
    }

    if (items.length === 0) return null;
    if (hasAutoRepeat && hasNonFixedOutsideAuto) return null;

    const parts = [];
    for (let i = 0; i < items.length; i++) {
      if (items[i].lines.length > 0) parts.push(serializeLineNames(items[i].lines));
      parts.push(items[i].entry.serialized);
    }
    if (trailingLines.length > 0) parts.push(serializeLineNames(trailingLines));

    return {
      kind: "tracks",
      items,
      trailingLines,
      hasRepeat: hasAnyRepeat,
      serialized: parts.join(" "),
    };
  }

  // --- grid-template-areas ---

  const NONE_AREAS = Object.freeze({ kind: "none", serialized: "none" });

  function isAreaNameCodePoint(cp) {
    return (
      (cp >= 0x41 && cp <= 0x5a) ||
      (cp >= 0x61 && cp <= 0x7a) ||
      (cp >= 0x30 && cp <= 0x39) ||
      cp === 0x5f ||
      cp === 0x2d ||
      cp >= 0x80
    );
  }

  function tokenizeAreaRow(str) {
    const cells = [];
    let i = 0;
    const len = str.length;
    while (i < len) {
      const cc = str.charCodeAt(i);
      if (isWS(cc)) {
        i++;
        continue;
      }
      if (cc === 0x2e) {
        // Null cell token: one or more '.'
        while (i < len && str.charCodeAt(i) === 0x2e) i++;
        cells.push(".");
        continue;
      }
      const cp = str.codePointAt(i);
      if (isAreaNameCodePoint(cp)) {
        const start = i;
        while (i < len) {
          const c = str.codePointAt(i);
          if (!isAreaNameCodePoint(c)) break;
          i += c > 0xffff ? 2 : 1;
        }
        cells.push(str.slice(start, i));
        continue;
      }
      // Trash token -> invalid!
      return null;
    }
    return cells.length > 0 ? cells : null;
  }

  function validateAreaRows(rowStrings) {
    if (rowStrings.length === 0) return null;
    const rows = [];
    let cols = -1;
    const boxes = new Map(); // name -> { minR, maxR, minC, maxC, count }

    for (let r = 0; r < rowStrings.length; r++) {
      const cells = tokenizeAreaRow(rowStrings[r]);
      if (!cells) return null;
      if (cols === -1) cols = cells.length;
      else if (cells.length !== cols) return null;
      rows.push(cells);

      for (let c = 0; c < cols; c++) {
        const name = cells[c];
        if (name === ".") continue;
        let box = boxes.get(name);
        if (!box) {
          boxes.set(name, { minR: r, maxR: r, minC: c, maxC: c, count: 1 });
        } else {
          if (r < box.minR) box.minR = r;
          if (r > box.maxR) box.maxR = r;
          if (c < box.minC) box.minC = c;
          if (c > box.maxC) box.maxC = c;
          box.count++;
        }
      }
    }

    // Every named area must form a single filled rectangle
    for (const box of boxes.values()) {
      const expected = (box.maxR - box.minR + 1) * (box.maxC - box.minC + 1);
      if (box.count !== expected) return null;
    }

    const serialized = rows.map((row) => serializeString(row.join(" "))).join(" ");
    return { kind: "areas", rows, cols, serialized };
  }

  function parseTemplateAreas(lex) {
    const first = lex.peek();
    if (first.type === TK_IDENT && first.lower === "none") {
      lex.next();
      return lex.peek().type === TK_EOF ? NONE_AREAS : null;
    }
    const rowStrings = [];
    while (lex.peek().type !== TK_EOF) {
      const t = lex.next();
      if (t.type !== TK_STR) return null;
      rowStrings.push(t.value);
    }
    return validateAreaRows(rowStrings);
  }

  // --- grid-template Shorthand ---

  function parseGridTemplateAreasForm(lex) {
    // [ <line-names>? <string> <track-size>? <line-names>? ]+ [ / <explicit-track-list> ]?
    const rowStrings = [];
    const rowItems = []; // { lines, entry }
    let pendingLeadLines = [];

    if (lex.peek().type === TK_LBRACK) {
      pendingLeadLines = parseLineNames(lex);
      if (pendingLeadLines === null) return null;
    }
    if (lex.peek().type !== TK_STR) return null;

    let trailingLines = [];
    while (true) {
      const strTok = lex.next();
      if (strTok.type !== TK_STR) return null;
      rowStrings.push(strTok.value);

      let track = AUTO_TRACK;
      const afterStr = lex.peek();
      if (
        afterStr.type !== TK_EOF &&
        afterStr.type !== TK_SLASH &&
        afterStr.type !== TK_STR &&
        afterStr.type !== TK_LBRACK
      ) {
        const ts = parseTrackSize(lex);
        if (!ts) return null;
        track = ts;
      }

      rowItems.push({ lines: pendingLeadLines, entry: track });
      pendingLeadLines = [];

      const next = lex.peek();
      if (next.type === TK_EOF || next.type === TK_SLASH) {
        break;
      }
      if (next.type === TK_STR) {
        continue;
      }
      if (next.type === TK_LBRACK) {
        const ln1 = parseLineNames(lex);
        if (ln1 === null) return null;
        const afterLn1 = lex.peek();
        if (afterLn1.type === TK_EOF || afterLn1.type === TK_SLASH) {
          trailingLines = ln1;
          break;
        }
        if (afterLn1.type === TK_STR) {
          pendingLeadLines = ln1;
          continue;
        }
        if (afterLn1.type === TK_LBRACK) {
          // Second <line-names> is the leading line names of the NEXT row -> MUST be followed by <string>
          const ln2 = parseLineNames(lex);
          if (ln2 === null) return null;
          if (lex.peek().type !== TK_STR) return null;
          pendingLeadLines = ln1.concat(ln2);
          continue;
        }
        return null;
      }
      return null;
    }

    const areas = validateAreaRows(rowStrings);
    if (!areas) return null;

    let cols = NONE_TRACK_LIST;
    if (lex.peek().type === TK_SLASH) {
      lex.next();
      cols = parseTemplateTrackList(lex, {
        allowNone: false,
        explicitOnly: true,
        stopAtSlash: false,
      });
      if (!cols) return null;
    }
    if (lex.peek().type !== TK_EOF) return null;

    const rowParts = [];
    for (let i = 0; i < rowItems.length; i++) {
      if (rowItems[i].lines.length > 0) rowParts.push(serializeLineNames(rowItems[i].lines));
      rowParts.push(rowItems[i].entry.serialized);
    }
    if (trailingLines.length > 0) rowParts.push(serializeLineNames(trailingLines));

    const rows = {
      kind: "tracks",
      items: rowItems,
      trailingLines,
      hasRepeat: false,
      serialized: rowParts.join(" "),
    };

    return { rows, cols, areas };
  }

  function parseGridTemplate(lex) {
    const save = lex.save();
    const first = lex.peek();

    if (first.type === TK_STR) {
      return parseGridTemplateAreasForm(lex);
    }
    if (first.type === TK_LBRACK) {
      const ln = parseLineNames(lex);
      if (ln === null) return null;
      const afterLn = lex.peek();
      lex.restore(save);
      if (afterLn.type === TK_STR) {
        return parseGridTemplateAreasForm(lex);
      }
    } else if (first.type === TK_IDENT && first.lower === "none") {
      lex.next();
      if (lex.peek().type === TK_EOF) {
        return { rows: NONE_TRACK_LIST, cols: NONE_TRACK_LIST, areas: NONE_AREAS };
      }
      lex.restore(save);
    }

    // <'grid-template-rows'> / <'grid-template-columns'>
    const rows = parseTemplateTrackList(lex, {
      allowNone: true,
      explicitOnly: false,
      stopAtSlash: true,
    });
    if (!rows) return null;
    if (lex.next().type !== TK_SLASH) return null;
    const cols = parseTemplateTrackList(lex, {
      allowNone: true,
      explicitOnly: false,
      stopAtSlash: false,
    });
    if (!cols || lex.peek().type !== TK_EOF) return null;
    return { rows, cols, areas: NONE_AREAS };
  }

  function composeGridTemplate(rows, cols, areas) {
    if (!rows || !cols || !areas) return "";
    if (areas.kind === "none") {
      if (rows.kind === "none" && cols.kind === "none") return "none";
      return `${rows.serialized} / ${cols.serialized}`;
    }
    // areas present: rows must be explicit track list (no repeat) matching row count;
    // cols must be none or explicit track list (no repeat).
    if (rows.kind !== "tracks" || rows.hasRepeat) return "";
    if (rows.items.length !== areas.rows.length) return "";
    if (cols.kind === "tracks" && cols.hasRepeat) return "";

    const parts = [];
    for (let i = 0; i < areas.rows.length; i++) {
      const item = rows.items[i];
      if (item.lines.length > 0) parts.push(serializeLineNames(item.lines));
      parts.push(serializeString(areas.rows[i].join(" ")));
      if (!(item.entry.kind === "kw" && item.entry.value === "auto")) {
        parts.push(item.entry.serialized);
      }
    }
    if (rows.trailingLines.length > 0) {
      parts.push(serializeLineNames(rows.trailingLines));
    }

    const left = parts.join(" ");
    if (cols.kind === "none") return left;
    return `${left} / ${cols.serialized}`;
  }

  // --- grid Shorthand ---

  function parseAutoFlowSpec(lex) {
    let hasAutoFlow = false;
    let hasDense = false;
    for (let i = 0; i < 2; i++) {
      const t = lex.peek();
      if (t.type !== TK_IDENT) break;
      if (t.lower === "auto-flow" && !hasAutoFlow) {
        lex.next();
        hasAutoFlow = true;
      } else if (t.lower === "dense" && !hasDense) {
        lex.next();
        hasDense = true;
      } else {
        break;
      }
    }
    if (!hasAutoFlow) return null;
    return { dense: hasDense };
  }

  function parseGridShorthand(lex) {
    const save = lex.save();
    const first = lex.peek();

    // Form 3: [ auto-flow && dense? ] <'grid-auto-rows'>? / <'grid-template-columns'>
    if (first.type === TK_IDENT && (first.lower === "auto-flow" || first.lower === "dense")) {
      const af = parseAutoFlowSpec(lex);
      if (!af) return null;
      let autoRows = [AUTO_TRACK];
      if (lex.peek().type !== TK_SLASH) {
        autoRows = parseTrackSizeList(lex, true);
        if (!autoRows) return null;
      }
      if (lex.next().type !== TK_SLASH) return null;
      const cols = parseTemplateTrackList(lex, {
        allowNone: true,
        explicitOnly: false,
        stopAtSlash: false,
      });
      if (!cols || lex.peek().type !== TK_EOF) return null;
      return {
        rows: NONE_TRACK_LIST,
        cols,
        areas: NONE_AREAS,
        autoRows,
        autoCols: [AUTO_TRACK],
        autoFlow: af.dense ? "dense" : "row",
      };
    }

    // Check areas form of <'grid-template'>
    if (first.type === TK_STR) {
      const gt = parseGridTemplateAreasForm(lex);
      if (!gt) return null;
      return {
        rows: gt.rows,
        cols: gt.cols,
        areas: gt.areas,
        autoRows: [AUTO_TRACK],
        autoCols: [AUTO_TRACK],
        autoFlow: "row",
      };
    }
    if (first.type === TK_LBRACK) {
      const ln = parseLineNames(lex);
      if (ln === null) return null;
      const afterLn = lex.peek();
      lex.restore(save);
      if (afterLn.type === TK_STR) {
        const gt = parseGridTemplateAreasForm(lex);
        if (!gt) return null;
        return {
          rows: gt.rows,
          cols: gt.cols,
          areas: gt.areas,
          autoRows: [AUTO_TRACK],
          autoCols: [AUTO_TRACK],
          autoFlow: "row",
        };
      }
    } else if (first.type === TK_IDENT && first.lower === "none") {
      lex.next();
      if (lex.peek().type === TK_EOF) {
        return {
          rows: NONE_TRACK_LIST,
          cols: NONE_TRACK_LIST,
          areas: NONE_AREAS,
          autoRows: [AUTO_TRACK],
          autoCols: [AUTO_TRACK],
          autoFlow: "row",
        };
      }
      lex.restore(save);
    }

    // Starts with <'grid-template-rows'> / ...
    const rows = parseTemplateTrackList(lex, {
      allowNone: true,
      explicitOnly: false,
      stopAtSlash: true,
    });
    if (!rows) return null;
    if (lex.next().type !== TK_SLASH) return null;

    const rightFirst = lex.peek();
    // Form 2: <'grid-template-rows'> / [ auto-flow && dense? ] <'grid-auto-columns'>?
    if (
      rightFirst.type === TK_IDENT &&
      (rightFirst.lower === "auto-flow" || rightFirst.lower === "dense")
    ) {
      const af = parseAutoFlowSpec(lex);
      if (!af) return null;
      let autoCols = [AUTO_TRACK];
      if (lex.peek().type !== TK_EOF) {
        autoCols = parseTrackSizeList(lex, false);
        if (!autoCols) return null;
      }
      if (lex.peek().type !== TK_EOF) return null;
      return {
        rows,
        cols: NONE_TRACK_LIST,
        areas: NONE_AREAS,
        autoRows: [AUTO_TRACK],
        autoCols,
        autoFlow: af.dense ? "column dense" : "column",
      };
    }

    // Form 1 (rows / cols): <'grid-template-rows'> / <'grid-template-columns'>
    const cols = parseTemplateTrackList(lex, {
      allowNone: true,
      explicitOnly: false,
      stopAtSlash: false,
    });
    if (!cols || lex.peek().type !== TK_EOF) return null;
    return {
      rows,
      cols,
      areas: NONE_AREAS,
      autoRows: [AUTO_TRACK],
      autoCols: [AUTO_TRACK],
      autoFlow: "row",
    };
  }

  function composeGridShorthand(rows, cols, areas, autoRows, autoCols, autoFlow) {
    if (!rows || !cols || !areas || !autoRows || !autoCols || !autoFlow) return "";
    const autoRowsInit = isInitialAutoTrackList(autoRows);
    const autoColsInit = isInitialAutoTrackList(autoCols);

    // Spec mandates <'grid-template'> form whenever all grid-auto-* are initial
    if (autoFlow === "row" && autoRowsInit && autoColsInit) {
      return composeGridTemplate(rows, cols, areas);
    }

    if (areas.kind !== "none") return "";

    if (autoFlow === "row" || autoFlow === "dense") {
      if (rows.kind !== "none" || !autoColsInit) return "";
      let left = autoFlow === "dense" ? "auto-flow dense" : "auto-flow";
      if (!autoRowsInit) left += " " + serializeTrackSizeList(autoRows);
      return `${left} / ${cols.serialized}`;
    }

    if (autoFlow === "column" || autoFlow === "column dense") {
      if (cols.kind !== "none" || !autoRowsInit) return "";
      let right = autoFlow === "column dense" ? "auto-flow dense" : "auto-flow";
      if (!autoColsInit) right += " " + serializeTrackSizeList(autoCols);
      return `${rows.serialized} / ${right}`;
    }

    return "";
  }

  // --- Shared Value Parsing Helpers ---

  function parseCssWideKeyword(raw) {
    const lex = new Lexer(raw);
    const t = lex.next();
    if (t.type === TK_IDENT && CSS_WIDE_KEYWORDS.has(t.lower) && lex.peek().type === TK_EOF) {
      return t.lower;
    }
    return null;
  }

  function parseLonghandAst(prop, raw) {
    const lex = new Lexer(raw);
    switch (prop) {
      case "grid-row-start":
      case "grid-row-end":
      case "grid-column-start":
      case "grid-column-end": {
        const line = parseGridLine(lex);
        return line && lex.peek().type === TK_EOF ? line : null;
      }
      case "grid-auto-flow":
        return parseGridAutoFlow(lex);
      case "grid-auto-rows":
      case "grid-auto-columns": {
        const list = parseTrackSizeList(lex, false);
        return list && lex.peek().type === TK_EOF ? list : null;
      }
      case "grid-template-rows":
      case "grid-template-columns": {
        const tl = parseTemplateTrackList(lex, {
          allowNone: true,
          explicitOnly: false,
          stopAtSlash: false,
        });
        return tl && lex.peek().type === TK_EOF ? tl : null;
      }
      case "grid-template-areas":
        return parseTemplateAreas(lex);
      default:
        return null;
    }
  }

  function serializeLonghandAst(prop, ast) {
    switch (prop) {
      case "grid-row-start":
      case "grid-row-end":
      case "grid-column-start":
      case "grid-column-end":
        return serializeGridLine(ast);
      case "grid-auto-flow":
        return ast;
      case "grid-auto-rows":
      case "grid-auto-columns":
        return serializeTrackSizeList(ast);
      case "grid-template-rows":
      case "grid-template-columns":
      case "grid-template-areas":
        return ast.serialized;
      default:
        return "";
    }
  }

  function maybeVarValue(raw) {
    // Fast-path skip unless value could contain var( (including CSS-escaped form)
    if (!/var\(|\\[^\r\n\f]*\(/i.test(raw)) return null;
    return validateVarSubstitution(raw);
  }

  // --- Public Internal API ---

  function gridValue(property, value) {
    const prop = normalizeProp(property);
    if (!isGridProperty(prop)) return undefined;
    if (value == null) return null;
    const raw = String(value);

    const wide = parseCssWideKeyword(raw);
    if (wide !== null) return wide;

    const varVal = maybeVarValue(raw);
    if (varVal !== null) return varVal;

    if (GRID_LONGHANDS.has(prop)) {
      const ast = parseLonghandAst(prop, raw);
      return ast === null ? null : serializeLonghandAst(prop, ast);
    }

    const lex = new Lexer(raw);
    if (prop === "grid-row" || prop === "grid-column") {
      const parts = parseGridLineList(lex, 2);
      if (!parts) return null;
      const [start, end] = expandGridRowOrCol(parts);
      return composeGridRowOrCol(start, end);
    }
    if (prop === "grid-area") {
      const parts = parseGridLineList(lex, 4);
      if (!parts) return null;
      const [rs, cs, re, ce] = expandGridArea(parts);
      return composeGridArea(rs, cs, re, ce);
    }
    if (prop === "grid-template") {
      const gt = parseGridTemplate(lex);
      if (!gt) return null;
      return composeGridTemplate(gt.rows, gt.cols, gt.areas);
    }
    if (prop === "grid") {
      const g = parseGridShorthand(lex);
      if (!g) return null;
      return composeGridShorthand(g.rows, g.cols, g.areas, g.autoRows, g.autoCols, g.autoFlow);
    }
    return undefined;
  }

  function gridExpand(property, value) {
    const prop = normalizeProp(property);
    if (!isGridProperty(prop)) return undefined;
    if (value == null) return null;
    const raw = String(value);

    const wide = parseCssWideKeyword(raw);
    if (wide !== null) {
      if (GRID_LONGHANDS.has(prop)) return { [prop]: wide };
      const out = {};
      const lhs = GRID_SHORTHAND_MAP[prop];
      for (let i = 0; i < lhs.length; i++) out[lhs[i]] = wide;
      return out;
    }

    const varVal = maybeVarValue(raw);
    if (varVal !== null) {
      return { [prop]: varVal };
    }

    if (GRID_LONGHANDS.has(prop)) {
      const ast = parseLonghandAst(prop, raw);
      return ast === null ? null : { [prop]: serializeLonghandAst(prop, ast) };
    }

    const lex = new Lexer(raw);
    if (prop === "grid-row") {
      const parts = parseGridLineList(lex, 2);
      if (!parts) return null;
      const [s, e] = expandGridRowOrCol(parts);
      return {
        "grid-row-start": serializeGridLine(s),
        "grid-row-end": serializeGridLine(e),
      };
    }
    if (prop === "grid-column") {
      const parts = parseGridLineList(lex, 2);
      if (!parts) return null;
      const [s, e] = expandGridRowOrCol(parts);
      return {
        "grid-column-start": serializeGridLine(s),
        "grid-column-end": serializeGridLine(e),
      };
    }
    if (prop === "grid-area") {
      const parts = parseGridLineList(lex, 4);
      if (!parts) return null;
      const [rs, cs, re, ce] = expandGridArea(parts);
      return {
        "grid-row-start": serializeGridLine(rs),
        "grid-column-start": serializeGridLine(cs),
        "grid-row-end": serializeGridLine(re),
        "grid-column-end": serializeGridLine(ce),
      };
    }
    if (prop === "grid-template") {
      const gt = parseGridTemplate(lex);
      if (!gt) return null;
      return {
        "grid-template-rows": gt.rows.serialized,
        "grid-template-columns": gt.cols.serialized,
        "grid-template-areas": gt.areas.serialized,
      };
    }
    if (prop === "grid") {
      const g = parseGridShorthand(lex);
      if (!g) return null;
      return {
        "grid-template-rows": g.rows.serialized,
        "grid-template-columns": g.cols.serialized,
        "grid-template-areas": g.areas.serialized,
        "grid-auto-rows": serializeTrackSizeList(g.autoRows),
        "grid-auto-columns": serializeTrackSizeList(g.autoCols),
        "grid-auto-flow": g.autoFlow,
      };
    }
    return undefined;
  }

  function gridCompose(shorthand, longhands) {
    const prop = normalizeProp(shorthand);
    const lhs = GRID_SHORTHAND_MAP[prop];
    if (!lhs) return undefined;
    if (!longhands) return "";

    const getVal =
      typeof longhands === "function"
        ? (k) => longhands(k)
        : typeof longhands.get === "function"
        ? (k) => longhands.get(k)
        : (k) => longhands[k];

    const vals = [];
    for (let i = 0; i < lhs.length; i++) {
      const v = getVal(lhs[i]);
      if (v == null || v === "") return "";
      vals.push(String(v));
    }

    // Check CSS-wide keywords across all longhands
    let firstWide = null;
    let wideCount = 0;
    for (let i = 0; i < vals.length; i++) {
      const w = parseCssWideKeyword(vals[i]);
      if (w !== null) {
        if (firstWide === null) firstWide = w;
        else if (firstWide !== w) return "";
        wideCount++;
      }
    }
    if (wideCount === vals.length) return firstWide;
    if (wideCount > 0) return "";

    const asts = [];
    for (let i = 0; i < lhs.length; i++) {
      const ast = parseLonghandAst(lhs[i], vals[i]);
      if (ast === null) return "";
      asts.push(ast);
    }

    if (prop === "grid-row" || prop === "grid-column") {
      return composeGridRowOrCol(asts[0], asts[1]);
    }
    if (prop === "grid-area") {
      return composeGridArea(asts[0], asts[1], asts[2], asts[3]);
    }
    if (prop === "grid-template") {
      return composeGridTemplate(asts[0], asts[1], asts[2]);
    }
    if (prop === "grid") {
      return composeGridShorthand(asts[0], asts[1], asts[2], asts[3], asts[4], asts[5]);
    }
    return "";
  }

  function gridLonghands(shorthand) {
    const prop = normalizeProp(shorthand);
    const lhs = GRID_SHORTHAND_MAP[prop];
    return lhs ? lhs.slice() : undefined;
  }

  I.gridValue = gridValue;
  I.gridExpand = gridExpand;
  I.gridCompose = gridCompose;
  I.gridLonghands = gridLonghands;
})();
// END grid-values.js

// BEGIN flex-values.js
(() => {
  "use strict";

  const I = globalThis.__anvil_i || (globalThis.__anvil_i = {});

  const MAX_VALUE_LENGTH = 65536;
  const MAX_NESTING_DEPTH = 64;

  // --- Property catalog & legacy aliases ---

  const FLEX_PROPERTIES = new Set([
    // CSS Flexible Box Layout Module Level 1
    "flex-direction",
    "flex-wrap",
    "flex-flow",
    "order",
    "flex-grow",
    "flex-shrink",
    "flex-basis",
    "flex",
    // CSS Box Alignment Module Level 3
    "align-content",
    "justify-content",
    "place-content",
    "align-items",
    "justify-items",
    "place-items",
    "align-self",
    "justify-self",
    "place-self",
    "row-gap",
    "column-gap",
    "gap",
  ]);

  const PROPERTY_ALIASES = Object.freeze({
    // CSS Flexbox 1 legacy -webkit- name aliases
    "-webkit-align-content": "align-content",
    "-webkit-align-items": "align-items",
    "-webkit-align-self": "align-self",
    "-webkit-flex": "flex",
    "-webkit-flex-basis": "flex-basis",
    "-webkit-flex-direction": "flex-direction",
    "-webkit-flex-flow": "flex-flow",
    "-webkit-flex-grow": "flex-grow",
    "-webkit-flex-shrink": "flex-shrink",
    "-webkit-flex-wrap": "flex-wrap",
    "-webkit-justify-content": "justify-content",
    "-webkit-order": "order",
    // CSS Box Alignment 3 legacy grid-*-gap shorthands/aliases
    "grid-row-gap": "row-gap",
    "grid-column-gap": "column-gap",
    "grid-gap": "gap",
  });

  const SHORTHAND_LONGHANDS = Object.freeze({
    "flex-flow": ["flex-direction", "flex-wrap"],
    flex: ["flex-grow", "flex-shrink", "flex-basis"],
    "place-content": ["align-content", "justify-content"],
    "place-items": ["align-items", "justify-items"],
    "place-self": ["align-self", "justify-self"],
    gap: ["row-gap", "column-gap"],
  });

  const GLOBAL_KEYWORDS = new Set([
    "initial",
    "inherit",
    "unset",
    "revert",
    "revert-layer",
  ]);

  const FLEX_DIRECTIONS = new Set([
    "row",
    "row-reverse",
    "column",
    "column-reverse",
  ]);

  const FLEX_WRAPS = new Set(["nowrap", "wrap", "wrap-reverse"]);

  const FLEX_BASIS_KEYWORDS = new Set([
    "auto",
    "content",
    "min-content",
    "max-content",
    "fit-content",
    "stretch",
  ]);

  const OVERFLOW_POSITIONS = new Set(["safe", "unsafe"]);

  const CONTENT_DISTRIBUTION = new Set([
    "space-between",
    "space-around",
    "space-evenly",
    "stretch",
  ]);

  const CONTENT_POSITION = new Set([
    "center",
    "start",
    "end",
    "flex-start",
    "flex-end",
    "flow-start",
    "flow-end",
  ]);

  const JUSTIFY_CONTENT_POSITION = new Set([
    ...CONTENT_POSITION,
    "left",
    "right",
  ]);

  const SELF_POSITION = new Set([
    "center",
    "start",
    "end",
    "self-start",
    "self-end",
    "flex-start",
    "flex-end",
    "flow-start",
    "flow-end",
    "anchor-center",
  ]);

  const JUSTIFY_SELF_POSITION = new Set([
    ...SELF_POSITION,
    "left",
    "right",
  ]);

  const LEGACY_POSITIONS = new Set(["left", "right", "center"]);

  // --- Units & math constants ---

  const ABS_LENGTH_TO_PX = Object.freeze({
    px: 1,
    in: 96,
    cm: 96 / 2.54,
    mm: 96 / 25.4,
    q: 96 / 101.6,
    pt: 96 / 72,
    pc: 16,
  });

  const REL_LENGTH_UNITS = new Set([
    "em", "rem", "ex", "rex", "cap", "rcap", "ch", "rch", "ic", "ric", "lh", "rlh",
    "vw", "vh", "vi", "vb", "vmin", "vmax",
    "svw", "svh", "svi", "svb", "svmin", "svmax",
    "lvw", "lvh", "lvi", "lvb", "lvmin", "lvmax",
    "dvw", "dvh", "dvi", "dvb", "dvmin", "dvmax",
    "cqw", "cqh", "cqi", "cqb", "cqmin", "cqmax",
  ]);

  const ANGLE_TO_DEG = Object.freeze({
    deg: 1,
    grad: 0.9,
    rad: 180 / Math.PI,
    turn: 360,
  });

  const TIME_TO_S = Object.freeze({
    s: 1,
    ms: 0.001,
  });

  const FREQ_TO_HZ = Object.freeze({
    hz: 1,
    khz: 1000,
  });

  const RES_TO_DPPX = Object.freeze({
    dppx: 1,
    x: 1,
    dpi: 1 / 96,
    dpcm: 2.54 / 96,
  });

  const MATH_CONSTANTS = Object.freeze({
    e: Math.E,
    pi: Math.PI,
    infinity: Infinity,
    "-infinity": -Infinity,
    nan: NaN,
  });

  const MATH_FUNCTIONS = new Set([
    "calc", "min", "max", "clamp",
    "round", "mod", "rem",
    "sin", "cos", "tan", "asin", "acos", "atan", "atan2",
    "pow", "sqrt", "hypot", "log", "exp",
    "abs", "sign",
  ]);

  const ROUND_STRATEGIES = new Set(["nearest", "up", "down", "to-zero"]);

  // --- CSS whitespace & character helpers ---

  function isCssWs(code) {
    return code === 0x20 || code === 0x09 || code === 0x0a || code === 0x0c || code === 0x0d;
  }

  function isDigit(code) {
    return code >= 0x30 && code <= 0x39;
  }

  function isHexDigit(code) {
    return (
      (code >= 0x30 && code <= 0x39) ||
      (code >= 0x41 && code <= 0x46) ||
      (code >= 0x61 && code <= 0x66)
    );
  }

  function isIdentStartCode(code) {
    return (
      (code >= 0x41 && code <= 0x5a) ||
      (code >= 0x61 && code <= 0x7a) ||
      code === 0x5f ||
      code >= 0x80
    );
  }

  function isIdentCode(code) {
    return isIdentStartCode(code) || isDigit(code) || code === 0x2d;
  }

  function isNewline(code) {
    return code === 0x0a || code === 0x0c || code === 0x0d;
  }

  function trimCssWs(str) {
    let start = 0;
    let end = str.length;
    while (start < end && isCssWs(str.charCodeAt(start))) start++;
    while (end > start && isCssWs(str.charCodeAt(end - 1))) end--;
    return str.slice(start, end);
  }

  // --- Property name normalization ---

  const CAMEL_VENDOR_PREFIX = /^(Webkit|webkit|Moz|Ms|O)([A-Z])/;

  function normalizePropertyName(prop) {
    if (prop == null) return "";
    const s = trimCssWs(String(prop));
    if (!s || s.startsWith("--")) return "";
    // Dashed CSS names (including ALL-CAPS or mixed case like FLEX-DIRECTION, -WEBKIT-FLEX)
    // and single-word non-camelCase names (FLEX, ORDER, GAP) simply ASCII-lowercase.
    if (s.includes("-") || !(/[a-z]/.test(s) && /[A-Z]/.test(s))) {
      return s.toLowerCase();
    }
    if (CAMEL_VENDOR_PREFIX.test(s)) {
      return s
        .replace(CAMEL_VENDOR_PREFIX, (_, prefix, ch) => `-${prefix.toLowerCase()}-${ch.toLowerCase()}`)
        .replace(/[A-Z]/g, (m) => "-" + m.toLowerCase());
    }
    // Standard JS camelCase starts with lowercase (e.g. flexDirection, rowGap).
    if (s.charCodeAt(0) >= 0x61 && s.charCodeAt(0) <= 0x7a) {
      return s.replace(/[A-Z]/g, (m) => "-" + m.toLowerCase());
    }
    return s.toLowerCase();
  }

  function resolveProperty(rawProp) {
    const norm = normalizePropertyName(rawProp);
    if (!norm) return null;
    if (FLEX_PROPERTIES.has(norm)) return norm;
    if (Object.prototype.hasOwnProperty.call(PROPERTY_ALIASES, norm)) {
      return PROPERTY_ALIASES[norm];
    }
    return null;
  }

  // --- CSS Syntax Level 3 tokenizer ---

  function isValidEscapeAt(src, pos) {
    if (pos >= src.length || src.charCodeAt(pos) !== 0x5c) return false;
    if (pos + 1 >= src.length) return false;
    return !isNewline(src.charCodeAt(pos + 1));
  }

  function wouldStartIdent(src, pos) {
    if (pos >= src.length) return false;
    const c0 = src.charCodeAt(pos);
    if (c0 === 0x2d) {
      if (pos + 1 >= src.length) return false;
      const c1 = src.charCodeAt(pos + 1);
      return isIdentStartCode(c1) || c1 === 0x2d || isValidEscapeAt(src, pos + 1);
    }
    return isIdentStartCode(c0) || isValidEscapeAt(src, pos);
  }

  function wouldStartNumber(src, pos) {
    if (pos >= src.length) return false;
    const c0 = src.charCodeAt(pos);
    if (c0 === 0x2b || c0 === 0x2d) {
      if (pos + 1 >= src.length) return false;
      const c1 = src.charCodeAt(pos + 1);
      if (isDigit(c1)) return true;
      return c1 === 0x2e && pos + 2 < src.length && isDigit(src.charCodeAt(pos + 2));
    }
    if (c0 === 0x2e) {
      return pos + 1 < src.length && isDigit(src.charCodeAt(pos + 1));
    }
    return isDigit(c0);
  }

  function consumeEscape(src, pos) {
    // Assumes src[pos] === '\\' and isValidEscapeAt(src, pos) is true.
    let i = pos + 1;
    if (isHexDigit(src.charCodeAt(i))) {
      let hex = "";
      let count = 0;
      while (i < src.length && count < 6 && isHexDigit(src.charCodeAt(i))) {
        hex += src[i++];
        count++;
      }
      if (i < src.length && isCssWs(src.charCodeAt(i))) {
        if (src.charCodeAt(i) === 0x0d && i + 1 < src.length && src.charCodeAt(i + 1) === 0x0a) {
          i += 2;
        } else {
          i += 1;
        }
      }
      const cp = parseInt(hex, 16);
      if (cp === 0 || (cp >= 0xd800 && cp <= 0xdfff) || cp > 0x10ffff) {
        return { ch: "\uFFFD", next: i };
      }
      return { ch: String.fromCodePoint(cp), next: i };
    }
    return { ch: src[i], next: i + 1 };
  }

  function consumeIdent(src, pos) {
    let i = pos;
    let out = "";
    while (i < src.length) {
      const c = src.charCodeAt(i);
      if (isIdentCode(c)) {
        out += src[i++];
      } else if (isValidEscapeAt(src, i)) {
        const esc = consumeEscape(src, i);
        out += esc.ch;
        i = esc.next;
      } else {
        break;
      }
    }
    return { value: out, next: i };
  }

  function consumeNumber(src, pos) {
    let i = pos;
    let isInt = true;
    const c0 = src.charCodeAt(i);
    if (c0 === 0x2b || c0 === 0x2d) i++;
    while (i < src.length && isDigit(src.charCodeAt(i))) i++;
    if (i + 1 < src.length && src.charCodeAt(i) === 0x2e && isDigit(src.charCodeAt(i + 1))) {
      isInt = false;
      i += 2;
      while (i < src.length && isDigit(src.charCodeAt(i))) i++;
    }
    if (i < src.length && (src.charCodeAt(i) === 0x45 || src.charCodeAt(i) === 0x65)) {
      let eIdx = i + 1;
      if (eIdx < src.length && (src.charCodeAt(eIdx) === 0x2b || src.charCodeAt(eIdx) === 0x2d)) {
        eIdx++;
      }
      if (eIdx < src.length && isDigit(src.charCodeAt(eIdx))) {
        isInt = false;
        i = eIdx + 1;
        while (i < src.length && isDigit(src.charCodeAt(i))) i++;
      }
    }
    const raw = src.slice(pos, i);
    return { raw, value: Number(raw), isInt, next: i };
  }

  function tokenize(src) {
    if (src.length > MAX_VALUE_LENGTH) return null;
    const tokens = [];
    let i = 0;
    const len = src.length;

    while (i < len) {
      const c = src.charCodeAt(i);

      // CSS comments: token boundary, not whitespace. Unclosed comment runs to EOF.
      if (c === 0x2f && i + 1 < len && src.charCodeAt(i + 1) === 0x2a) {
        const end = src.indexOf("*/", i + 2);
        if (end === -1) break;
        i = end + 2;
        continue;
      }

      if (isCssWs(c)) {
        const start = i;
        while (i < len && isCssWs(src.charCodeAt(i))) i++;
        tokens.push({ type: "ws", raw: src.slice(start, i) });
        continue;
      }

      if (c === 0x22 || c === 0x27) {
        const quote = c;
        const start = i;
        i++;
        let val = "";
        let closed = false;
        while (i < len) {
          const ch = src.charCodeAt(i);
          if (ch === quote) {
            i++;
            closed = true;
            break;
          }
          if (isNewline(ch)) return null; // bad-string
          if (ch === 0x5c) {
            if (i + 1 >= len) return null;
            const nextCh = src.charCodeAt(i + 1);
            if (isNewline(nextCh)) {
              i += nextCh === 0x0d && i + 2 < len && src.charCodeAt(i + 2) === 0x0a ? 3 : 2;
            } else {
              const esc = consumeEscape(src, i);
              val += esc.ch;
              i = esc.next;
            }
          } else {
            val += src[i++];
          }
        }
        if (!closed) return null;
        tokens.push({ type: "string", value: val, raw: src.slice(start, i) });
        continue;
      }

      if (wouldStartNumber(src, i)) {
        const start = i;
        const num = consumeNumber(src, i);
        i = num.next;
        if (i < len && src.charCodeAt(i) === 0x25) {
          i++;
          tokens.push({
            type: "percentage",
            value: num.value,
            raw: src.slice(start, i),
          });
        } else if (wouldStartIdent(src, i)) {
          const id = consumeIdent(src, i);
          i = id.next;
          tokens.push({
            type: "dimension",
            value: num.value,
            unit: id.value.toLowerCase(),
            rawUnit: id.value,
            raw: src.slice(start, i),
          });
        } else {
          tokens.push({
            type: "number",
            value: num.value,
            isInt: num.isInt,
            raw: num.raw,
          });
        }
        continue;
      }

      if (wouldStartIdent(src, i)) {
        const start = i;
        const id = consumeIdent(src, i);
        i = id.next;
        if (i < len && src.charCodeAt(i) === 0x28) {
          i++;
          tokens.push({
            type: "function",
            value: id.value,
            lower: id.value.toLowerCase(),
            raw: src.slice(start, i),
          });
        } else {
          tokens.push({
            type: "ident",
            value: id.value,
            lower: id.value.toLowerCase(),
            raw: src.slice(start, i),
          });
        }
        continue;
      }

      // Single-character punctuation / delimiters
      const ch = src[i++];
      if (
        ch === "(" || ch === ")" ||
        ch === "[" || ch === "]" ||
        ch === "{" || ch === "}" ||
        ch === "," || ch === ";" || ch === ":"
      ) {
        tokens.push({ type: ch, raw: ch });
      } else {
        tokens.push({ type: "delim", value: ch, raw: ch });
      }
    }

    return tokens;
  }

  // --- Balanced syntax, !important rejection, and var()/env() validation ---

  function stripTrimmedWs(tokens) {
    let start = 0;
    let end = tokens.length;
    while (start < end && tokens[start].type === "ws") start++;
    while (end > start && tokens[end - 1].type === "ws") end--;
    return tokens.slice(start, end);
  }

  function hasTopLevelTrailingImportant(tokens) {
    let end = tokens.length;
    while (end > 0 && tokens[end - 1].type === "ws") end--;
    if (end === 0) return false;
    const last = tokens[end - 1];
    if (last.type !== "ident" || last.lower !== "important") return false;
    let j = end - 2;
    while (j >= 0 && tokens[j].type === "ws") j--;
    return j >= 0 && tokens[j].type === "delim" && tokens[j].value === "!";
  }

  function validateBalancedAndCheckSubstitution(tokens) {
    const stack = [];
    let hasSubstitution = false;

    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i];
      if (t.type === "function") {
        if (t.lower === "var" || t.lower === "env") hasSubstitution = true;
        stack.push(")");
        if (stack.length > MAX_NESTING_DEPTH) return null;
      } else if (t.type === "(") {
        stack.push(")");
        if (stack.length > MAX_NESTING_DEPTH) return null;
      } else if (t.type === "[") {
        stack.push("]");
        if (stack.length > MAX_NESTING_DEPTH) return null;
      } else if (t.type === "{") {
        if (stack.length === 0) return null;
        stack.push("}");
        if (stack.length > MAX_NESTING_DEPTH) return null;
      } else if (t.type === ")" || t.type === "]" || t.type === "}") {
        if (stack.length === 0 || stack[stack.length - 1] !== t.type) return null;
        stack.pop();
      } else if (stack.length === 0) {
        if (t.type === ";") return null;
      }
    }

    if (stack.length !== 0) return null;
    if (hasTopLevelTrailingImportant(tokens)) return null;

    return { hasSubstitution };
  }

  function findClosingParenIndex(tokens, openIdx) {
    let depth = 1;
    for (let i = openIdx + 1; i < tokens.length; i++) {
      const t = tokens[i].type;
      if (t === "(" || t === "function") depth++;
      else if (t === ")") {
        depth--;
        if (depth === 0) return i;
      }
    }
    return -1;
  }

  function validateSubstitutionTokens(tokens, depth) {
    if (depth > MAX_NESTING_DEPTH) return false;
    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i];
      if (t.type === "function" && (t.lower === "var" || t.lower === "env")) {
        const close = findClosingParenIndex(tokens, i);
        if (close === -1) return false;
        const inner = tokens.slice(i + 1, close);
        let p = 0;
        while (p < inner.length && inner[p].type === "ws") p++;
        if (p >= inner.length || inner[p].type !== "ident") return false;
        const nameTok = inner[p++];
        if (t.lower === "var") {
          // <custom-property-name> is <dashed-ident> excluding bare "--"
          if (!nameTok.value.startsWith("--") || nameTok.value.length < 3) return false;
        } else {
          // env(<custom-ident>, fallback?)
          if (nameTok.value.startsWith("--") || GLOBAL_KEYWORDS.has(nameTok.lower)) return false;
        }
        while (p < inner.length && inner[p].type === "ws") p++;
        if (p < inner.length) {
          if (inner[p].type !== ",") return false;
          const fallback = inner.slice(p + 1);
          // Disallow ; or trailing !important inside fallback
          let innerDepth = 0;
          for (let k = 0; k < fallback.length; k++) {
            const ft = fallback[k].type;
            if (ft === "(" || ft === "function" || ft === "[" || ft === "{") innerDepth++;
            else if (ft === ")" || ft === "]" || ft === "}") innerDepth--;
            else if (innerDepth === 0 && ft === ";") return false;
          }
          if (hasTopLevelTrailingImportant(fallback)) return false;
          if (!validateSubstitutionTokens(fallback, depth + 1)) return false;
        }
        i = close;
      }
    }
    return true;
  }

  function serializeRawTokens(tokens) {
    // Re-serialize tokens cleanly while preserving custom property case and spacing.
    let out = "";
    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i];
      if (i > 0 && tokens[i - 1].type !== "ws" && t.type !== "ws") {
        // Guard against comment-separated adjacent tokens merging into one token.
        const prev = tokens[i - 1];
        const prevWord = prev.type === "ident" || prev.type === "number" || prev.type === "dimension" || prev.type === "percentage";
        const currWord = t.type === "ident" || t.type === "number" || t.type === "dimension" || t.type === "percentage" || t.type === "function";
        if ((prevWord && currWord) || (prev.type === "ident" && t.type === "(")) out += " ";
      }
      out += t.raw;
    }
    return trimCssWs(out);
  }

  // --- Component value grouping (top-level non-ws items) ---

  function groupComponentValues(tokens, depth) {
    if (depth > MAX_NESTING_DEPTH) return null;
    const items = [];
    let i = 0;
    while (i < tokens.length) {
      const t = tokens[i];
      if (t.type === "ws") {
        i++;
        continue;
      }
      if (t.type === "function") {
        const close = findClosingParenIndex(tokens, i);
        if (close === -1) return null;
        items.push({
          type: "function",
          name: t.lower,
          rawName: t.value,
          tokens: tokens.slice(i + 1, close),
        });
        i = close + 1;
        continue;
      }
      if (t.type === "(" || t.type === "[" || t.type === "{") {
        return null; // Bare blocks are never valid at top level of flex/alignment values.
      }
      items.push(t);
      i++;
    }
    return items;
  }

  // --- Number & integer canonical serialization ---

  function cleanFloat(n) {
    if (!Number.isFinite(n)) return n;
    if (n === 0) return 0;
    const rounded = parseFloat(n.toPrecision(12));
    return rounded === 0 ? 0 : rounded;
  }

  function serializeNumber(n) {
    if (Number.isNaN(n)) return "NaN";
    if (n === Infinity) return "infinity";
    if (n === -Infinity) return "-infinity";
    const c = cleanFloat(n);
    if (c === 0) return "0";
    return String(c);
  }

  function serializeLiteralNumber(n) {
    if (!Number.isFinite(n)) return null;
    if (n === 0) return "0";
    return String(n);
  }

  function serializeIntegerRaw(raw) {
    let s = raw;
    let neg = false;
    if (s[0] === "+") s = s.slice(1);
    else if (s[0] === "-") {
      neg = true;
      s = s.slice(1);
    }
    s = s.replace(/^0+(?=\d)/, "");
    if (s === "0") return "0";
    return neg ? "-" + s : s;
  }

  // --- Dimension classification ---

  function classifyUnit(unit) {
    if (Object.prototype.hasOwnProperty.call(ABS_LENGTH_TO_PX, unit)) {
      return { dim: "length", canonicalUnit: "px", factor: ABS_LENGTH_TO_PX[unit], absolute: true };
    }
    if (REL_LENGTH_UNITS.has(unit)) {
      return { dim: "length", canonicalUnit: null, factor: 1, absolute: false };
    }
    if (Object.prototype.hasOwnProperty.call(ANGLE_TO_DEG, unit)) {
      return { dim: "angle", canonicalUnit: "deg", factor: ANGLE_TO_DEG[unit], absolute: true };
    }
    if (Object.prototype.hasOwnProperty.call(TIME_TO_S, unit)) {
      return { dim: "time", canonicalUnit: "s", factor: TIME_TO_S[unit], absolute: true };
    }
    if (Object.prototype.hasOwnProperty.call(FREQ_TO_HZ, unit)) {
      return { dim: "frequency", canonicalUnit: "hz", factor: FREQ_TO_HZ[unit], absolute: true };
    }
    if (Object.prototype.hasOwnProperty.call(RES_TO_DPPX, unit)) {
      return { dim: "resolution", canonicalUnit: "dppx", factor: RES_TO_DPPX[unit], absolute: true };
    }
    return null;
  }

  // --- CSS Values & Units Level 4 Type System for Math Functions ---

  function makeType(dims, percentHint) {
    return {
      length: (dims && dims.length) || 0,
      angle: (dims && dims.angle) || 0,
      time: (dims && dims.time) || 0,
      frequency: (dims && dims.frequency) || 0,
      resolution: (dims && dims.resolution) || 0,
      percent: (dims && dims.percent) || 0,
      percentHint: percentHint || null,
    };
  }

  function isPureNumberType(t) {
    return (
      t.length === 0 &&
      t.angle === 0 &&
      t.time === 0 &&
      t.frequency === 0 &&
      t.resolution === 0 &&
      t.percent === 0 &&
      t.percentHint === null
    );
  }

  function isLengthOrPercentageType(t) {
    if (t.angle !== 0 || t.time !== 0 || t.frequency !== 0 || t.resolution !== 0) return false;
    if (t.length === 1 && t.percent === 0) return true;
    if (t.length === 0 && t.percent === 1) return true;
    return false;
  }

  function isAngleType(t) {
    return (
      t.angle === 1 &&
      t.length === 0 &&
      t.time === 0 &&
      t.frequency === 0 &&
      t.resolution === 0 &&
      t.percent === 0
    );
  }

  function isSingleBaseOrNumberType(t) {
    // Valid input to sign() / abs() / round() / mod() / rem() / hypot() / atan2()
    const nonzero =
      (t.length !== 0 ? 1 : 0) +
      (t.angle !== 0 ? 1 : 0) +
      (t.time !== 0 ? 1 : 0) +
      (t.frequency !== 0 ? 1 : 0) +
      (t.resolution !== 0 ? 1 : 0) +
      (t.percent !== 0 ? 1 : 0);
    if (nonzero === 0) return true;
    if (nonzero > 1) return false;
    return (
      t.length === 1 ||
      t.angle === 1 ||
      t.time === 1 ||
      t.frequency === 1 ||
      t.resolution === 1 ||
      t.percent === 1
    );
  }

  function applyPercentHint(t, hint) {
    const next = makeType(t, hint);
    if (next.percent !== 0) {
      next[hint] += next.percent;
      next.percent = 0;
    }
    return next;
  }

  function typesEqualExponents(a, b) {
    return (
      a.length === b.length &&
      a.angle === b.angle &&
      a.time === b.time &&
      a.frequency === b.frequency &&
      a.resolution === b.resolution &&
      a.percent === b.percent
    );
  }

  function addTypes(a, b, percentHint) {
    let ta = a;
    let tb = b;
    let hint = ta.percentHint || tb.percentHint || null;
    if (ta.percentHint && tb.percentHint && ta.percentHint !== tb.percentHint) return null;

    if (!typesEqualExponents(ta, tb)) {
      const targetHint = hint || percentHint;
      if (!targetHint) return null;
      if (ta.percent !== 0 || tb.percent !== 0 || ta.percentHint || tb.percentHint) {
        ta = applyPercentHint(ta, targetHint);
        tb = applyPercentHint(tb, targetHint);
        hint = targetHint;
      }
      if (!typesEqualExponents(ta, tb)) return null;
    } else if (hint) {
      ta = applyPercentHint(ta, hint);
    }

    return makeType(ta, hint);
  }

  function multiplyTypes(a, b) {
    let ta = a;
    let tb = b;
    let hint = ta.percentHint || tb.percentHint || null;
    if (ta.percentHint && tb.percentHint && ta.percentHint !== tb.percentHint) return null;
    if (hint) {
      ta = applyPercentHint(ta, hint);
      tb = applyPercentHint(tb, hint);
    }
    return makeType(
      {
        length: ta.length + tb.length,
        angle: ta.angle + tb.angle,
        time: ta.time + tb.time,
        frequency: ta.frequency + tb.frequency,
        resolution: ta.resolution + tb.resolution,
        percent: ta.percent + tb.percent,
      },
      hint
    );
  }

  function invertType(t) {
    return makeType(
      {
        length: -t.length,
        angle: -t.angle,
        time: -t.time,
        frequency: -t.frequency,
        resolution: -t.resolution,
        percent: -t.percent,
      },
      t.percentHint
    );
  }

  // --- CSS Values 4 Math Expression Parser ---

  function splitCommaArgs(tokens) {
    const groups = [];
    let start = 0;
    let depth = 0;
    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i].type;
      if (t === "(" || t === "function" || t === "[" || t === "{") depth++;
      else if (t === ")" || t === "]" || t === "}") depth--;
      else if (t === "," && depth === 0) {
        groups.push(tokens.slice(start, i));
        start = i + 1;
      }
    }
    groups.push(tokens.slice(start));
    return groups;
  }

  function parseMathExpression(funcName, innerTokens, percentHint, depth) {
    if (depth > MAX_NESTING_DEPTH) return null;
    const node = parseMathCall(funcName, innerTokens, percentHint, depth);
    if (!node) return null;
    return node;
  }

  function parseMathCall(funcName, innerTokens, percentHint, depth) {
    if (depth > MAX_NESTING_DEPTH) return null;
    if (!MATH_FUNCTIONS.has(funcName)) return null;

    if (funcName === "calc") {
      const expr = parseCalcSumTokens(innerTokens, percentHint, depth + 1);
      if (!expr) return null;
      return { kind: "func", name: "calc", args: [expr], type: expr.type };
    }

    const rawArgs = splitCommaArgs(innerTokens);
    if (rawArgs.length === 0) return null;

    if (funcName === "min" || funcName === "max") {
      const parsed = [];
      let mergedType = null;
      for (let i = 0; i < rawArgs.length; i++) {
        const arg = parseCalcSumTokens(rawArgs[i], percentHint, depth + 1);
        if (!arg || !isSingleBaseOrNumberType(arg.type)) return null;
        mergedType = mergedType ? addTypes(mergedType, arg.type, percentHint) : arg.type;
        if (!mergedType) return null;
        parsed.push(arg);
      }
      return { kind: "func", name: funcName, args: parsed, type: mergedType };
    }

    if (funcName === "clamp") {
      if (rawArgs.length !== 3) return null;
      const parsed = [];
      let mergedType = null;
      let noneCount = 0;
      for (let i = 0; i < 3; i++) {
        const trimmed = stripTrimmedWs(rawArgs[i]);
        if ((i === 0 || i === 2) && trimmed.length === 1 && trimmed[0].type === "ident" && trimmed[0].lower === "none") {
          noneCount++;
          parsed.push({ kind: "keyword", value: "none", type: null });
          continue;
        }
        const arg = parseCalcSumTokens(rawArgs[i], percentHint, depth + 1);
        if (!arg || !isSingleBaseOrNumberType(arg.type)) return null;
        mergedType = mergedType ? addTypes(mergedType, arg.type, percentHint) : arg.type;
        if (!mergedType) return null;
        parsed.push(arg);
      }
      if (noneCount === 2 || !mergedType) return null;
      return { kind: "func", name: "clamp", args: parsed, type: mergedType };
    }

    if (funcName === "abs") {
      if (rawArgs.length !== 1) return null;
      const arg = parseCalcSumTokens(rawArgs[0], percentHint, depth + 1);
      if (!arg || !isSingleBaseOrNumberType(arg.type)) return null;
      return { kind: "func", name: "abs", args: [arg], type: arg.type };
    }

    if (funcName === "sign") {
      if (rawArgs.length !== 1) return null;
      const arg = parseCalcSumTokens(rawArgs[0], percentHint, depth + 1);
      if (!arg || !isSingleBaseOrNumberType(arg.type)) return null;
      return { kind: "func", name: "sign", args: [arg], type: makeType() };
    }

    if (funcName === "round") {
      if (rawArgs.length < 1 || rawArgs.length > 3) return null;
      let idx = 0;
      let strategy = null;
      const firstTrimmed = stripTrimmedWs(rawArgs[0]);
      if (firstTrimmed.length === 1 && firstTrimmed[0].type === "ident" && ROUND_STRATEGIES.has(firstTrimmed[0].lower)) {
        strategy = firstTrimmed[0].lower;
        idx = 1;
      }
      const remaining = rawArgs.length - idx;
      if (remaining < 1 || remaining > 2) return null;
      const a = parseCalcSumTokens(rawArgs[idx], percentHint, depth + 1);
      if (!a || !isSingleBaseOrNumberType(a.type)) return null;
      let b = null;
      let mergedType = a.type;
      if (remaining === 1) {
        if (!isPureNumberType(a.type)) return null;
      } else {
        b = parseCalcSumTokens(rawArgs[idx + 1], percentHint, depth + 1);
        if (!b || !isSingleBaseOrNumberType(b.type)) return null;
        mergedType = addTypes(a.type, b.type, percentHint);
        if (!mergedType) return null;
      }
      const args = [];
      if (strategy && strategy !== "nearest") {
        args.push({ kind: "keyword", value: strategy, type: null });
      }
      args.push(a);
      if (b) args.push(b);
      return { kind: "func", name: "round", strategy: strategy || "nearest", args, type: mergedType };
    }

    if (funcName === "mod" || funcName === "rem") {
      if (rawArgs.length !== 2) return null;
      const a = parseCalcSumTokens(rawArgs[0], percentHint, depth + 1);
      const b = parseCalcSumTokens(rawArgs[1], percentHint, depth + 1);
      if (!a || !b || !isSingleBaseOrNumberType(a.type) || !isSingleBaseOrNumberType(b.type)) return null;
      const merged = addTypes(a.type, b.type, percentHint);
      if (!merged) return null;
      return { kind: "func", name: funcName, args: [a, b], type: merged };
    }

    if (funcName === "sin" || funcName === "cos" || funcName === "tan") {
      if (rawArgs.length !== 1) return null;
      const a = parseCalcSumTokens(rawArgs[0], percentHint, depth + 1);
      if (!a || (!isPureNumberType(a.type) && !isAngleType(a.type))) return null;
      return { kind: "func", name: funcName, args: [a], type: makeType() };
    }

    if (funcName === "asin" || funcName === "acos" || funcName === "atan") {
      if (rawArgs.length !== 1) return null;
      const a = parseCalcSumTokens(rawArgs[0], percentHint, depth + 1);
      if (!a || !isPureNumberType(a.type)) return null;
      return { kind: "func", name: funcName, args: [a], type: makeType({ angle: 1 }) };
    }

    if (funcName === "atan2") {
      if (rawArgs.length !== 2) return null;
      const a = parseCalcSumTokens(rawArgs[0], percentHint, depth + 1);
      const b = parseCalcSumTokens(rawArgs[1], percentHint, depth + 1);
      if (!a || !b || !isSingleBaseOrNumberType(a.type) || !isSingleBaseOrNumberType(b.type)) return null;
      if (!addTypes(a.type, b.type, percentHint)) return null;
      return { kind: "func", name: "atan2", args: [a, b], type: makeType({ angle: 1 }) };
    }

    if (funcName === "pow") {
      if (rawArgs.length !== 2) return null;
      const a = parseCalcSumTokens(rawArgs[0], percentHint, depth + 1);
      const b = parseCalcSumTokens(rawArgs[1], percentHint, depth + 1);
      if (!a || !b || !isPureNumberType(a.type) || !isPureNumberType(b.type)) return null;
      return { kind: "func", name: "pow", args: [a, b], type: makeType() };
    }

    if (funcName === "sqrt" || funcName === "exp") {
      if (rawArgs.length !== 1) return null;
      const a = parseCalcSumTokens(rawArgs[0], percentHint, depth + 1);
      if (!a || !isPureNumberType(a.type)) return null;
      return { kind: "func", name: funcName, args: [a], type: makeType() };
    }

    if (funcName === "log") {
      if (rawArgs.length < 1 || rawArgs.length > 2) return null;
      const a = parseCalcSumTokens(rawArgs[0], percentHint, depth + 1);
      if (!a || !isPureNumberType(a.type)) return null;
      const args = [a];
      if (rawArgs.length === 2) {
        const b = parseCalcSumTokens(rawArgs[1], percentHint, depth + 1);
        if (!b || !isPureNumberType(b.type)) return null;
        args.push(b);
      }
      return { kind: "func", name: "log", args, type: makeType() };
    }

    if (funcName === "hypot") {
      const parsed = [];
      let mergedType = null;
      for (let i = 0; i < rawArgs.length; i++) {
        const arg = parseCalcSumTokens(rawArgs[i], percentHint, depth + 1);
        if (!arg || !isSingleBaseOrNumberType(arg.type)) return null;
        mergedType = mergedType ? addTypes(mergedType, arg.type, percentHint) : arg.type;
        if (!mergedType) return null;
        parsed.push(arg);
      }
      return { kind: "func", name: "hypot", args: parsed, type: mergedType };
    }

    return null;
  }

  function parseCalcSumTokens(tokens, percentHint, depth) {
    if (depth > MAX_NESTING_DEPTH) return null;
    const state = { tokens, pos: 0 };

    function skipWs() {
      let saw = false;
      while (state.pos < state.tokens.length && state.tokens[state.pos].type === "ws") {
        saw = true;
        state.pos++;
      }
      return saw;
    }

    function parseSum() {
      skipWs();
      const first = parseProduct();
      if (!first) return null;
      const children = [first];
      let accType = first.type;

      while (true) {
        const save = state.pos;
        const hadWsBefore = skipWs();
        if (state.pos >= state.tokens.length) break;
        const tok = state.tokens[state.pos];
        if (tok.type === "delim" && (tok.value === "+" || tok.value === "-")) {
          // CSS Values 4 §10.2: whitespace REQUIRED on both sides of binary + and -.
          if (!hadWsBefore) return null;
          state.pos++;
          const hadWsAfter = skipWs();
          if (!hadWsAfter) return null;
          const rhs = parseProduct();
          if (!rhs) return null;
          const nextType = addTypes(accType, rhs.type, percentHint);
          if (!nextType) return null;
          accType = nextType;
          children.push(tok.value === "-" ? { kind: "negate", child: rhs, type: rhs.type } : rhs);
        } else {
          state.pos = save;
          break;
        }
      }

      if (children.length === 1) return first;
      return { kind: "sum", children, type: accType };
    }

    function parseProduct() {
      skipWs();
      const first = parseValue();
      if (!first) return null;
      const children = [first];
      let accType = first.type;

      while (true) {
        const save = state.pos;
        skipWs();
        if (state.pos >= state.tokens.length) break;
        const tok = state.tokens[state.pos];
        if (tok.type === "delim" && (tok.value === "*" || tok.value === "/")) {
          state.pos++;
          skipWs();
          const rhs = parseValue();
          if (!rhs) return null;
          const factorType = tok.value === "/" ? invertType(rhs.type) : rhs.type;
          const nextType = multiplyTypes(accType, factorType);
          if (!nextType) return null;
          accType = nextType;
          children.push(tok.value === "/" ? { kind: "invert", child: rhs, type: factorType } : rhs);
        } else {
          state.pos = save;
          break;
        }
      }

      if (children.length === 1) return first;
      return { kind: "prod", children, type: accType };
    }

    function parseValue() {
      if (state.pos >= state.tokens.length) return null;
      const tok = state.tokens[state.pos];

      if (tok.type === "number") {
        if (!Number.isFinite(tok.value)) return null;
        state.pos++;
        return { kind: "num", value: tok.value, type: makeType() };
      }

      if (tok.type === "percentage") {
        if (!Number.isFinite(tok.value)) return null;
        if (!percentHint) return null;
        state.pos++;
        return { kind: "pct", value: tok.value, type: makeType({ percent: 1 }) };
      }

      if (tok.type === "dimension") {
        if (!Number.isFinite(tok.value)) return null;
        const info = classifyUnit(tok.unit);
        if (!info) return null;
        state.pos++;
        if (info.canonicalUnit && info.canonicalUnit !== tok.unit) {
          return {
            kind: "dim",
            value: tok.value * info.factor,
            unit: info.canonicalUnit,
            dim: info.dim,
            absolute: true,
            type: makeType({ [info.dim]: 1 }),
          };
        }
        return {
          kind: "dim",
          value: tok.value,
          unit: tok.unit,
          dim: info.dim,
          absolute: info.absolute,
          type: makeType({ [info.dim]: 1 }),
        };
      }

      if (tok.type === "ident") {
        if (Object.prototype.hasOwnProperty.call(MATH_CONSTANTS, tok.lower)) {
          state.pos++;
          return { kind: "num", value: MATH_CONSTANTS[tok.lower], type: makeType() };
        }
        return null;
      }

      if (tok.type === "(") {
        const close = findClosingParenIndex(state.tokens, state.pos);
        if (close === -1) return null;
        const inner = state.tokens.slice(state.pos + 1, close);
        state.pos = close + 1;
        return parseCalcSumTokens(inner, percentHint, depth + 1);
      }

      if (tok.type === "function") {
        const close = findClosingParenIndex(state.tokens, state.pos);
        if (close === -1) return null;
        const inner = state.tokens.slice(state.pos + 1, close);
        state.pos = close + 1;
        return parseMathCall(tok.lower, inner, percentHint, depth + 1);
      }

      return null;
    }

    const res = parseSum();
    if (!res) return null;
    skipWs();
    if (state.pos !== state.tokens.length) return null;
    return res;
  }

  // --- CSS Values 4 Simplification (§10.8) & Canonical Serialization (§10.10) ---

  function isNumericLeaf(n) {
    return n.kind === "num" || n.kind === "pct" || n.kind === "dim";
  }

  function sameUnitLeaves(nodes) {
    if (nodes.length === 0 || !isNumericLeaf(nodes[0])) return false;
    const k = nodes[0].kind;
    const u = k === "dim" ? nodes[0].unit : null;
    for (let i = 1; i < nodes.length; i++) {
      if (nodes[i].kind !== k) return false;
      if (k === "dim" && nodes[i].unit !== u) return false;
    }
    return true;
  }

  function makeLeafLike(template, value) {
    if (template.kind === "num") return { kind: "num", value, type: template.type };
    if (template.kind === "pct") return { kind: "pct", value, type: template.type };
    return {
      kind: "dim",
      value,
      unit: template.unit,
      dim: template.dim,
      absolute: template.absolute,
      type: template.type,
    };
  }

  function negateNode(node) {
    if (node.kind === "num") return { kind: "num", value: -node.value, type: node.type };
    if (node.kind === "pct") return { kind: "pct", value: -node.value, type: node.type };
    if (node.kind === "dim") {
      return {
        kind: "dim",
        value: -node.value,
        unit: node.unit,
        dim: node.dim,
        absolute: node.absolute,
        type: node.type,
      };
    }
    if (node.kind === "negate") return node.child;
    if (node.kind === "sum") {
      return simplifyNode({
        kind: "sum",
        children: node.children.map(negateNode),
        type: node.type,
      });
    }
    return { kind: "negate", child: node, type: node.type };
  }

  function evalRound(strategy, a, b) {
    if (!Number.isFinite(a) || !Number.isFinite(b) || b === 0) return NaN;
    const step = Math.abs(b);
    const q = a / step;
    if (strategy === "up") return Math.ceil(q) * step;
    if (strategy === "down") return Math.floor(q) * step;
    if (strategy === "to-zero") return Math.trunc(q) * step;
    // nearest: ties toward +Infinity per CSS Values 4
    return Math.floor(q + 0.5) * step;
  }

  function simplifyNode(node) {
    if (!node) return null;
    if (node.kind === "num" || node.kind === "pct" || node.kind === "dim" || node.kind === "keyword") {
      return node;
    }

    if (node.kind === "negate") {
      return negateNode(simplifyNode(node.child));
    }

    if (node.kind === "invert") {
      const inner = simplifyNode(node.child);
      if (inner.kind === "num") {
        return { kind: "num", value: 1 / inner.value, type: makeType() };
      }
      if (inner.kind === "invert") return inner.child;
      return { kind: "invert", child: inner, type: node.type };
    }

    if (node.kind === "sum") {
      const flat = [];
      for (let i = 0; i < node.children.length; i++) {
        const s = simplifyNode(node.children[i]);
        if (s.kind === "sum") {
          for (let j = 0; j < s.children.length; j++) flat.push(s.children[j]);
        } else {
          flat.push(s);
        }
      }

      let hasNum = false;
      let numSum = 0;
      let hasPct = false;
      let pctSum = 0;
      const dimOrder = [];
      const dimMap = new Map();
      const others = [];

      for (let i = 0; i < flat.length; i++) {
        const c = flat[i];
        if (c.kind === "num") {
          hasNum = true;
          numSum += c.value;
        } else if (c.kind === "pct") {
          hasPct = true;
          pctSum += c.value;
        } else if (c.kind === "dim") {
          const prev = dimMap.get(c.unit);
          if (prev) {
            prev.value += c.value;
          } else {
            const copy = { ...c };
            dimMap.set(c.unit, copy);
            dimOrder.push(c.unit);
          }
        } else {
          others.push(c);
        }
      }

      const out = [];
      if (hasNum) out.push({ kind: "num", value: cleanFloat(numSum), type: makeType() });
      if (hasPct) out.push({ kind: "pct", value: cleanFloat(pctSum), type: makeType({ percent: 1 }) });
      for (let i = 0; i < dimOrder.length; i++) {
        const d = dimMap.get(dimOrder[i]);
        d.value = cleanFloat(d.value);
        out.push(d);
      }
      for (let i = 0; i < others.length; i++) out.push(others[i]);

      if (out.length === 1) return out[0];
      return { kind: "sum", children: out, type: node.type };
    }

    if (node.kind === "prod") {
      const flat = [];
      for (let i = 0; i < node.children.length; i++) {
        const s = simplifyNode(node.children[i]);
        if (s.kind === "prod") {
          for (let j = 0; j < s.children.length; j++) flat.push(s.children[j]);
        } else {
          flat.push(s);
        }
      }

      let coeff = 1;
      let hadCoeff = false;
      const numDims = []; // dim/pct in numerator
      const denDims = []; // dim/pct inside invert(...)
      const others = [];

      for (let i = 0; i < flat.length; i++) {
        const c = flat[i];
        if (c.kind === "num") {
          coeff *= c.value;
          hadCoeff = true;
        } else if (c.kind === "dim" || c.kind === "pct") {
          numDims.push({ ...c });
        } else if (c.kind === "invert" && (c.child.kind === "dim" || c.child.kind === "pct")) {
          denDims.push({ ...c.child });
        } else {
          others.push(c);
        }
      }

      // Cancel matching units between numerator and denominator (e.g. 10px * 2px / 5px -> 4px).
      for (let i = denDims.length - 1; i >= 0; i--) {
        const d = denDims[i];
        const matchIdx = numDims.findIndex(
          (n) => n.kind === d.kind && (n.kind === "pct" || n.unit === d.unit)
        );
        if (matchIdx !== -1) {
          const n = numDims[matchIdx];
          coeff *= n.value / d.value;
          hadCoeff = true;
          numDims.splice(matchIdx, 1);
          denDims.splice(i, 1);
        }
      }

      // Fold numeric coefficient into a single numerator dim/pct when possible.
      const out = [];
      if (numDims.length >= 1) {
        numDims[0].value = cleanFloat(numDims[0].value * coeff);
        coeff = 1;
        hadCoeff = false;
        for (let i = 0; i < numDims.length; i++) out.push(numDims[i]);
      }
      for (let i = 0; i < denDims.length; i++) {
        out.push({ kind: "invert", child: denDims[i], type: invertType(denDims[i].type) });
      }
      for (let i = 0; i < others.length; i++) out.push(others[i]);

      coeff = cleanFloat(coeff);
      if (hadCoeff && (out.length === 0 || coeff !== 1 || !Number.isFinite(coeff))) {
        out.unshift({ kind: "num", value: coeff, type: makeType() });
      }

      if (out.length === 1) return out[0];
      return { kind: "prod", children: out, type: node.type };
    }

    if (node.kind === "func") {
      const name = node.name;
      const args = node.args.map(simplifyNode);

      if (name === "calc") {
        return args[0];
      }

      if (name === "min" || name === "max") {
        if (sameUnitLeaves(args)) {
          const vals = args.map((a) => a.value);
          const v = name === "min" ? Math.min(...vals) : Math.max(...vals);
          return makeLeafLike(args[0], cleanFloat(v));
        }
        return { kind: "func", name, args, type: node.type };
      }

      if (name === "clamp") {
        const [lo, mid, hi] = args;
        if (
          (lo.kind === "keyword" || isNumericLeaf(lo)) &&
          isNumericLeaf(mid) &&
          (hi.kind === "keyword" || isNumericLeaf(hi))
        ) {
          const concrete = [lo, mid, hi].filter((x) => x.kind !== "keyword");
          if (sameUnitLeaves(concrete)) {
            let v = mid.value;
            if (hi.kind !== "keyword") v = Math.min(v, hi.value);
            if (lo.kind !== "keyword") v = Math.max(v, lo.value);
            return makeLeafLike(mid, cleanFloat(v));
          }
        }
        return { kind: "func", name, args, type: node.type };
      }

      if (name === "abs") {
        const a = args[0];
        if (a.kind === "num" || (a.kind === "dim" && a.absolute)) {
          return makeLeafLike(a, cleanFloat(Math.abs(a.value)));
        }
        return { kind: "func", name, args, type: node.type };
      }

      if (name === "sign") {
        const a = args[0];
        if (a.kind === "num" || (a.kind === "dim" && a.absolute)) {
          const v = Number.isNaN(a.value) ? NaN : a.value > 0 ? 1 : a.value < 0 ? -1 : 0;
          return { kind: "num", value: v, type: makeType() };
        }
        return { kind: "func", name, args, type: node.type };
      }

      if (name === "round") {
        const strategy = node.strategy || "nearest";
        const numArgs = args.filter((x) => x.kind !== "keyword");
        if (numArgs.length === 1 && numArgs[0].kind === "num") {
          return { kind: "num", value: cleanFloat(evalRound(strategy, numArgs[0].value, 1)), type: makeType() };
        }
        if (numArgs.length === 2 && sameUnitLeaves(numArgs) && (numArgs[0].kind === "num" || (numArgs[0].kind === "dim" && numArgs[0].absolute))) {
          return makeLeafLike(numArgs[0], cleanFloat(evalRound(strategy, numArgs[0].value, numArgs[1].value)));
        }
        return { kind: "func", name, strategy, args, type: node.type };
      }

      if (name === "mod" || name === "rem") {
        if (sameUnitLeaves(args) && (args[0].kind === "num" || (args[0].kind === "dim" && args[0].absolute))) {
          const a = args[0].value;
          const b = args[1].value;
          let v;
          if (!Number.isFinite(a) || b === 0) v = NaN;
          else if (!Number.isFinite(b)) v = name === "rem" ? a : (Math.sign(a) === Math.sign(b) ? a : NaN);
          else if (name === "rem") v = a % b;
          else v = ((a % b) + b) % b;
          return makeLeafLike(args[0], cleanFloat(v));
        }
        return { kind: "func", name, args, type: node.type };
      }

      if (name === "sin" || name === "cos" || name === "tan") {
        const a = args[0];
        if (a.kind === "num" || (a.kind === "dim" && a.dim === "angle")) {
          const rad = a.kind === "dim" ? (a.value * Math.PI) / 180 : a.value;
          const v = name === "sin" ? Math.sin(rad) : name === "cos" ? Math.cos(rad) : Math.tan(rad);
          return { kind: "num", value: cleanFloat(Math.abs(v) < 1e-15 ? 0 : v), type: makeType() };
        }
        return { kind: "func", name, args, type: node.type };
      }

      if (name === "asin" || name === "acos" || name === "atan") {
        const a = args[0];
        if (a.kind === "num") {
          const rad = name === "asin" ? Math.asin(a.value) : name === "acos" ? Math.acos(a.value) : Math.atan(a.value);
          return { kind: "dim", value: cleanFloat((rad * 180) / Math.PI), unit: "deg", dim: "angle", absolute: true, type: makeType({ angle: 1 }) };
        }
        return { kind: "func", name, args, type: node.type };
      }

      if (name === "atan2") {
        if (sameUnitLeaves(args) && (args[0].kind === "num" || (args[0].kind === "dim" && args[0].absolute))) {
          const rad = Math.atan2(args[0].value, args[1].value);
          return { kind: "dim", value: cleanFloat((rad * 180) / Math.PI), unit: "deg", dim: "angle", absolute: true, type: makeType({ angle: 1 }) };
        }
        return { kind: "func", name, args, type: node.type };
      }

      if (name === "pow" && args[0].kind === "num" && args[1].kind === "num") {
        return { kind: "num", value: cleanFloat(Math.pow(args[0].value, args[1].value)), type: makeType() };
      }

      if (name === "sqrt" && args[0].kind === "num") {
        return { kind: "num", value: cleanFloat(Math.sqrt(args[0].value)), type: makeType() };
      }

      if (name === "exp" && args[0].kind === "num") {
        return { kind: "num", value: cleanFloat(Math.exp(args[0].value)), type: makeType() };
      }

      if (name === "log" && args.every((x) => x.kind === "num")) {
        const v = args.length === 1 ? Math.log(args[0].value) : Math.log(args[0].value) / Math.log(args[1].value);
        return { kind: "num", value: cleanFloat(v), type: makeType() };
      }

      if (name === "hypot" && sameUnitLeaves(args) && (args[0].kind === "num" || (args[0].kind === "dim" && args[0].absolute))) {
        return makeLeafLike(args[0], cleanFloat(Math.hypot(...args.map((a) => a.value))));
      }

      return { kind: "func", name, args, type: node.type };
    }

    return node;
  }

  // CSS Values 4 §10.10.2 child sorting: number < percentage < dimension (alpha unit) < other
  function calcSortOrder(node) {
    if (node.kind === "num") return 0;
    if (node.kind === "pct") return 1;
    if (node.kind === "dim") return 2;
    return 3;
  }

  function sortCalcChildren(children) {
    return children.slice().sort((a, b) => {
      const oa = calcSortOrder(a);
      const ob = calcSortOrder(b);
      if (oa !== ob) return oa - ob;
      if (oa === 2) {
        if (a.unit < b.unit) return -1;
        if (a.unit > b.unit) return 1;
      }
      return 0;
    });
  }

  function serializeLeafNode(node, isTopLevel) {
    if (node.kind === "num") return serializeNumber(node.value);
    if (node.kind === "pct") {
      if (!Number.isFinite(node.value)) {
        const expr = `${serializeNumber(node.value)} * 1%`;
        return isTopLevel ? expr : `(${expr})`;
      }
      return `${serializeNumber(node.value)}%`;
    }
    if (node.kind === "dim") {
      if (!Number.isFinite(node.value)) {
        const expr = `${serializeNumber(node.value)} * 1${node.unit}`;
        return isTopLevel ? expr : `(${expr})`;
      }
      return `${serializeNumber(node.value)}${node.unit}`;
    }
    return "";
  }

  function serializeCalcNode(node, isRoot) {
    if (node.kind === "keyword") return node.value;
    if (node.kind === "num" || node.kind === "pct" || node.kind === "dim") {
      return serializeLeafNode(node, isRoot);
    }

    if (node.kind === "negate") {
      const inner = serializeCalcNode(node.child, false);
      return isRoot ? `-1 * ${inner}` : `(-1 * ${inner})`;
    }

    if (node.kind === "invert") {
      const inner = serializeCalcNode(node.child, false);
      return isRoot ? `1 / ${inner}` : `(1 / ${inner})`;
    }

    if (node.kind === "sum") {
      const sorted = sortCalcChildren(node.children);
      let s = serializeCalcNode(sorted[0], false);
      for (let i = 1; i < sorted.length; i++) {
        const c = sorted[i];
        if (c.kind === "negate") {
          s += " - " + serializeCalcNode(c.child, false);
        } else if (
          (c.kind === "num" || c.kind === "pct" || c.kind === "dim") &&
          Number.isFinite(c.value) &&
          c.value < 0
        ) {
          s += " - " + serializeLeafNode({ ...c, value: -c.value }, false);
        } else {
          s += " + " + serializeCalcNode(c, false);
        }
      }
      return isRoot ? s : `(${s})`;
    }

    if (node.kind === "prod") {
      const sorted = sortCalcChildren(node.children);
      let s = serializeCalcNode(sorted[0], false);
      for (let i = 1; i < sorted.length; i++) {
        const c = sorted[i];
        if (c.kind === "invert") {
          s += " / " + serializeCalcNode(c.child, false);
        } else {
          s += " * " + serializeCalcNode(c, false);
        }
      }
      return isRoot ? s : `(${s})`;
    }

    if (node.kind === "func") {
      const argsStr = node.args.map((a) => serializeCalcNode(a, true)).join(", ");
      return `${node.name}(${argsStr})`;
    }

    return "";
  }

  function parseAndSerializeMath(comp, expectedKind) {
    if (comp.type !== "function" || !MATH_FUNCTIONS.has(comp.name)) return null;
    const percentHint = expectedKind === "length-percentage" ? "length" : null;
    const ast = parseMathExpression(comp.name, comp.tokens, percentHint, 0);
    if (!ast) return null;

    if (expectedKind === "number") {
      if (!isPureNumberType(ast.type)) return null;
    } else if (expectedKind === "length-percentage") {
      if (!isLengthOrPercentageType(ast.type)) return null;
    } else {
      return null;
    }

    const simplified = simplifyNode(ast);
    if (!simplified) return null;

    if (simplified.kind === "func" && simplified.name !== "calc") {
      return serializeCalcNode(simplified, true);
    }
    return `calc(${serializeCalcNode(simplified, true)})`;
  }

  // --- Value component parsers ---

  function parseNonNegativeNumber(comp) {
    if (comp.type === "number") {
      if (!Number.isFinite(comp.value) || comp.value < 0) return null;
      return serializeLiteralNumber(comp.value);
    }
    if (comp.type === "function") {
      return parseAndSerializeMath(comp, "number");
    }
    return null;
  }

  function parseIntegerComp(comp) {
    if (comp.type === "number") {
      if (!comp.isInt || !Number.isFinite(comp.value)) return null;
      return serializeIntegerRaw(comp.raw);
    }
    if (comp.type === "function") {
      return parseAndSerializeMath(comp, "number");
    }
    return null;
  }

  function parseNonNegativeLengthPercentage(comp, allowUnitlessZero) {
    if (comp.type === "number") {
      if (!allowUnitlessZero || comp.value !== 0) return null;
      return "0px";
    }
    if (comp.type === "percentage") {
      if (!Number.isFinite(comp.value) || comp.value < 0) return null;
      return `${serializeLiteralNumber(comp.value)}%`;
    }
    if (comp.type === "dimension") {
      if (!Number.isFinite(comp.value) || comp.value < 0) return null;
      const info = classifyUnit(comp.unit);
      if (!info || info.dim !== "length") return null;
      return `${serializeLiteralNumber(comp.value)}${comp.unit}`;
    }
    if (comp.type === "function") {
      return parseAndSerializeMath(comp, "length-percentage");
    }
    return null;
  }

  function parseFlexBasisComp(comp, allowUnitlessZero) {
    if (comp.type === "ident") {
      return FLEX_BASIS_KEYWORDS.has(comp.lower) ? comp.lower : null;
    }
    if (comp.type === "function" && (comp.name === "fit-content" || comp.name === "stretch")) {
      const innerComps = groupComponentValues(comp.tokens, 1);
      if (!innerComps || innerComps.length !== 1) return null;
      const innerVal = parseNonNegativeLengthPercentage(innerComps[0], true);
      if (innerVal === null) return null;
      return `${comp.name}(${innerVal})`;
    }
    return parseNonNegativeLengthPercentage(comp, allowUnitlessZero);
  }

  // --- Flexbox property parsers ---

  function parseFlexDirection(comps) {
    if (comps.length !== 1 || comps[0].type !== "ident") return null;
    return FLEX_DIRECTIONS.has(comps[0].lower) ? { canonical: comps[0].lower } : null;
  }

  function parseFlexWrap(comps) {
    if (comps.length !== 1 || comps[0].type !== "ident") return null;
    return FLEX_WRAPS.has(comps[0].lower) ? { canonical: comps[0].lower } : null;
  }

  function serializeFlexFlow(dir, wrap) {
    if (dir === "row" && wrap === "nowrap") return "row";
    if (dir === "row") return wrap;
    if (wrap === "nowrap") return dir;
    return `${dir} ${wrap}`;
  }

  function parseFlexFlow(comps) {
    if (comps.length < 1 || comps.length > 2) return null;
    let dir = null;
    let wrap = null;
    for (let i = 0; i < comps.length; i++) {
      const c = comps[i];
      if (c.type !== "ident") return null;
      if (FLEX_DIRECTIONS.has(c.lower)) {
        if (dir !== null) return null;
        dir = c.lower;
      } else if (FLEX_WRAPS.has(c.lower)) {
        if (wrap !== null) return null;
        wrap = c.lower;
      } else {
        return null;
      }
    }
    const finalDir = dir || "row";
    const finalWrap = wrap || "nowrap";
    return {
      canonical: serializeFlexFlow(finalDir, finalWrap),
      longhands: {
        "flex-direction": finalDir,
        "flex-wrap": finalWrap,
      },
    };
  }

  function parseOrder(comps) {
    if (comps.length !== 1) return null;
    const v = parseIntegerComp(comps[0]);
    return v === null ? null : { canonical: v };
  }

  function parseFlexFactor(comps) {
    if (comps.length !== 1) return null;
    const v = parseNonNegativeNumber(comps[0]);
    return v === null ? null : { canonical: v };
  }

  function parseFlexBasis(comps) {
    if (comps.length !== 1) return null;
    const v = parseFlexBasisComp(comps[0], true);
    return v === null ? null : { canonical: v };
  }

  function makeFlexResult(grow, shrink, basis) {
    return {
      canonical: `${grow} ${shrink} ${basis}`,
      longhands: {
        "flex-grow": grow,
        "flex-shrink": shrink,
        "flex-basis": basis,
      },
    };
  }

  function parseFlex(comps) {
    if (comps.length < 1 || comps.length > 3) return null;

    if (comps.length === 1) {
      if (comps[0].type === "ident" && comps[0].lower === "none") {
        return makeFlexResult("0", "0", "auto");
      }
      // Single number (including unitless 0) is <flex-grow>, with shrink=1 and basis=0%.
      const g = parseNonNegativeNumber(comps[0]);
      if (g !== null) return makeFlexResult(g, "1", "0%");
      const b = parseFlexBasisComp(comps[0], false);
      if (b !== null) return makeFlexResult("1", "1", b);
      return null;
    }

    if (comps.length === 2) {
      // 1. <grow> <shrink> -> omitted basis is 0%
      const g0 = parseNonNegativeNumber(comps[0]);
      if (g0 !== null) {
        const s1 = parseNonNegativeNumber(comps[1]);
        if (s1 !== null) return makeFlexResult(g0, s1, "0%");
        const b1 = parseFlexBasisComp(comps[1], false);
        if (b1 !== null) return makeFlexResult(g0, "1", b1);
        return null;
      }
      // 2. <basis> <grow> -> omitted shrink is 1 (unitless 0 cannot lead as basis)
      const b0 = parseFlexBasisComp(comps[0], false);
      if (b0 !== null) {
        const g1 = parseNonNegativeNumber(comps[1]);
        if (g1 !== null) return makeFlexResult(g1, "1", b0);
      }
      return null;
    }

    // comps.length === 3:
    // 1. <grow> <shrink> <basis> (unitless 0 is valid as 3rd token <length> -> 0px)
    const g0 = parseNonNegativeNumber(comps[0]);
    if (g0 !== null) {
      const s1 = parseNonNegativeNumber(comps[1]);
      if (s1 !== null) {
        const b2 = parseFlexBasisComp(comps[2], true);
        if (b2 !== null) return makeFlexResult(g0, s1, b2);
      }
      return null;
    }

    // 2. <basis> <grow> <shrink> (unitless 0 cannot lead as basis)
    const b0 = parseFlexBasisComp(comps[0], false);
    if (b0 !== null) {
      const g1 = parseNonNegativeNumber(comps[1]);
      const s2 = parseNonNegativeNumber(comps[2]);
      if (g1 !== null && s2 !== null) return makeFlexResult(g1, s2, b0);
    }

    return null;
  }

  // --- Box Alignment Level 3 parsers ---

  function consumeBaseline(comps, pos) {
    if (pos >= comps.length || comps[pos].type !== "ident") return null;
    const kw = comps[pos].lower;
    if (kw === "baseline") {
      return { value: "baseline", next: pos + 1 };
    }
    if (
      (kw === "first" || kw === "last") &&
      pos + 1 < comps.length &&
      comps[pos + 1].type === "ident" &&
      comps[pos + 1].lower === "baseline"
    ) {
      return { value: kw === "first" ? "baseline" : "last baseline", next: pos + 2 };
    }
    return null;
  }

  // CSS Box Alignment 3 §4.1. The flex spellings are legacy aliases.
  function canonicalPosition(value) {
    return value === "flex-start" ? "flow-start" : value === "flex-end" ? "flow-end" : value;
  }

  function consumeOverflowPosition(comps, pos, allowedPosSet) {
    if (pos >= comps.length || comps[pos].type !== "ident") return null;
    const kw = comps[pos].lower;
    if (OVERFLOW_POSITIONS.has(kw)) {
      if (pos + 1 < comps.length && comps[pos + 1].type === "ident" && allowedPosSet.has(comps[pos + 1].lower)) {
        return { value: `${kw} ${canonicalPosition(comps[pos + 1].lower)}`, next: pos + 2 };
      }
      return null;
    }
    if (allowedPosSet.has(kw)) {
      return { value: canonicalPosition(kw), next: pos + 1 };
    }
    return null;
  }

  function consumeAlignContent(comps, pos) {
    if (pos >= comps.length || comps[pos].type !== "ident") return null;
    const kw = comps[pos].lower;
    if (kw === "normal" || CONTENT_DISTRIBUTION.has(kw)) {
      return { value: kw, next: pos + 1 };
    }
    const bl = consumeBaseline(comps, pos);
    if (bl) return bl;
    return consumeOverflowPosition(comps, pos, CONTENT_POSITION);
  }

  function consumeJustifyContent(comps, pos) {
    if (pos >= comps.length || comps[pos].type !== "ident") return null;
    const kw = comps[pos].lower;
    if (kw === "normal" || CONTENT_DISTRIBUTION.has(kw)) {
      return { value: kw, next: pos + 1 };
    }
    // justify-content does NOT accept <baseline-position>
    return consumeOverflowPosition(comps, pos, JUSTIFY_CONTENT_POSITION);
  }

  function consumeAlignItems(comps, pos) {
    if (pos >= comps.length || comps[pos].type !== "ident") return null;
    const kw = comps[pos].lower;
    if (kw === "normal" || kw === "stretch") {
      return { value: kw, next: pos + 1 };
    }
    const bl = consumeBaseline(comps, pos);
    if (bl) return bl;
    return consumeOverflowPosition(comps, pos, SELF_POSITION);
  }

  function consumeJustifyItems(comps, pos) {
    if (pos >= comps.length || comps[pos].type !== "ident") return null;
    const kw = comps[pos].lower;
    if (kw === "normal" || kw === "stretch") {
      return { value: kw, next: pos + 1 };
    }
    // [ legacy && [ left | right | center ] ] or standalone legacy
    if (kw === "legacy") {
      if (pos + 1 < comps.length && comps[pos + 1].type === "ident" && LEGACY_POSITIONS.has(comps[pos + 1].lower)) {
        return { value: `legacy ${comps[pos + 1].lower}`, next: pos + 2 };
      }
      return { value: "legacy", next: pos + 1 };
    }
    if (
      LEGACY_POSITIONS.has(kw) &&
      pos + 1 < comps.length &&
      comps[pos + 1].type === "ident" &&
      comps[pos + 1].lower === "legacy"
    ) {
      return { value: `legacy ${kw}`, next: pos + 2 };
    }
    const bl = consumeBaseline(comps, pos);
    if (bl) return bl;
    return consumeOverflowPosition(comps, pos, JUSTIFY_SELF_POSITION);
  }

  function consumeAlignSelf(comps, pos) {
    if (pos >= comps.length || comps[pos].type !== "ident") return null;
    const kw = comps[pos].lower;
    if (kw === "auto" || kw === "normal" || kw === "stretch") {
      return { value: kw, next: pos + 1 };
    }
    const bl = consumeBaseline(comps, pos);
    if (bl) return bl;
    return consumeOverflowPosition(comps, pos, SELF_POSITION);
  }

  function consumeJustifySelf(comps, pos) {
    if (pos >= comps.length || comps[pos].type !== "ident") return null;
    const kw = comps[pos].lower;
    if (kw === "auto" || kw === "normal" || kw === "stretch") {
      return { value: kw, next: pos + 1 };
    }
    const bl = consumeBaseline(comps, pos);
    if (bl) return bl;
    return consumeOverflowPosition(comps, pos, JUSTIFY_SELF_POSITION);
  }

  function parseSingleConsumer(comps, consumeFn) {
    const res = consumeFn(comps, 0);
    if (!res || res.next !== comps.length) return null;
    return { canonical: res.value };
  }

  function serializePair(first, second) {
    return first === second ? first : `${first} ${second}`;
  }

  function parsePlaceContent(comps) {
    const first = consumeAlignContent(comps, 0);
    if (!first) return null;
    let secondVal;
    if (first.next === comps.length) {
      // CSS Box Alignment 3 §5.3: single <baseline-position> defaults justify-content to 'start'.
      secondVal =
        first.value === "baseline" || first.value === "last baseline"
          ? "start"
          : first.value;
    } else {
      const second = consumeJustifyContent(comps, first.next);
      if (!second || second.next !== comps.length) return null;
      secondVal = second.value;
    }
    return {
      canonical: serializePair(first.value, secondVal),
      longhands: {
        "align-content": first.value,
        "justify-content": secondVal,
      },
    };
  }

  function parsePlaceItems(comps) {
    const first = consumeAlignItems(comps, 0);
    if (!first) return null;
    let secondVal;
    if (first.next === comps.length) {
      secondVal = first.value;
    } else {
      const second = consumeJustifyItems(comps, first.next);
      if (!second || second.next !== comps.length) return null;
      secondVal = second.value;
    }
    return {
      canonical: serializePair(first.value, secondVal),
      longhands: {
        "align-items": first.value,
        "justify-items": secondVal,
      },
    };
  }

  function parsePlaceSelf(comps) {
    const first = consumeAlignSelf(comps, 0);
    if (!first) return null;
    let secondVal;
    if (first.next === comps.length) {
      secondVal = first.value;
    } else {
      const second = consumeJustifySelf(comps, first.next);
      if (!second || second.next !== comps.length) return null;
      secondVal = second.value;
    }
    return {
      canonical: serializePair(first.value, secondVal),
      longhands: {
        "align-self": first.value,
        "justify-self": secondVal,
      },
    };
  }

  // --- Gap parsers ---

  function parseGapTrackComp(comp) {
    if (comp.type === "ident") {
      return comp.lower === "normal" ? "normal" : null;
    }
    return parseNonNegativeLengthPercentage(comp, true);
  }

  function parseGapTrack(comps) {
    if (comps.length !== 1) return null;
    const v = parseGapTrackComp(comps[0]);
    return v === null ? null : { canonical: v };
  }

  function parseGap(comps) {
    if (comps.length < 1 || comps.length > 2) return null;
    const row = parseGapTrackComp(comps[0]);
    if (row === null) return null;
    const col = comps.length === 2 ? parseGapTrackComp(comps[1]) : row;
    if (col === null) return null;
    return {
      canonical: serializePair(row, col),
      longhands: {
        "row-gap": row,
        "column-gap": col,
      },
    };
  }

  // --- Dispatch table ---

  const PROPERTY_PARSERS = {
    "flex-direction": parseFlexDirection,
    "flex-wrap": parseFlexWrap,
    "flex-flow": parseFlexFlow,
    order: parseOrder,
    "flex-grow": parseFlexFactor,
    "flex-shrink": parseFlexFactor,
    "flex-basis": parseFlexBasis,
    flex: parseFlex,
    "align-content": (c) => parseSingleConsumer(c, consumeAlignContent),
    "justify-content": (c) => parseSingleConsumer(c, consumeJustifyContent),
    "place-content": parsePlaceContent,
    "align-items": (c) => parseSingleConsumer(c, consumeAlignItems),
    "justify-items": (c) => parseSingleConsumer(c, consumeJustifyItems),
    "place-items": parsePlaceItems,
    "align-self": (c) => parseSingleConsumer(c, consumeAlignSelf),
    "justify-self": (c) => parseSingleConsumer(c, consumeJustifySelf),
    "place-self": parsePlaceSelf,
    "row-gap": parseGapTrack,
    "column-gap": parseGapTrack,
    gap: parseGap,
  };

  function evaluateDeclaration(canonicalProp, rawValue) {
    if (rawValue === null || rawValue === undefined) return null;
    const str = String(rawValue);
    if (!str || str.length > MAX_VALUE_LENGTH) return null;

    const rawTokens = tokenize(str);
    if (!rawTokens) return null;

    const tokens = stripTrimmedWs(rawTokens);
    if (tokens.length === 0) return null;

    const check = validateBalancedAndCheckSubstitution(tokens);
    if (!check) return null;

    if (check.hasSubstitution) {
      if (!validateSubstitutionTokens(tokens, 0)) return null;
      return {
        canonical: serializeRawTokens(tokens),
        substitution: true,
      };
    }

    if (tokens.length === 1 && tokens[0].type === "ident" && GLOBAL_KEYWORDS.has(tokens[0].lower)) {
      const kw = tokens[0].lower;
      const longhandNames = SHORTHAND_LONGHANDS[canonicalProp];
      if (longhandNames) {
        const longhands = {};
        for (let i = 0; i < longhandNames.length; i++) {
          longhands[longhandNames[i]] = kw;
        }
        return { canonical: kw, globalKeyword: true, longhands };
      }
      return { canonical: kw, globalKeyword: true };
    }

    const comps = groupComponentValues(tokens, 0);
    if (!comps || comps.length === 0) return null;

    const parser = PROPERTY_PARSERS[canonicalProp];
    if (!parser) return null;
    return parser(comps);
  }

  // --- Public internal entry points on globalThis.__anvil_i ---

  /**
   * Validate and canonicalize a CSS flexbox or box-alignment declaration value.
   * Returns:
   *  - undefined if `property` is unrelated
   *  - null if `value` is invalid for `property`
   *  - canonical serialized string if valid
   */
  function flexValue(property, value) {
    const canonicalProp = resolveProperty(property);
    if (canonicalProp === null) return undefined;
    const res = evaluateDeclaration(canonicalProp, value);
    return res ? res.canonical : null;
  }

  /**
   * Resolve a legacy flexbox/gap alias to its canonical property name.
   * Returns canonical target string for aliases, undefined otherwise.
   */
  function flexAlias(property) {
    const norm = normalizePropertyName(property);
    if (!norm) return undefined;
    if (Object.prototype.hasOwnProperty.call(PROPERTY_ALIASES, norm)) {
      return PROPERTY_ALIASES[norm];
    }
    return undefined;
  }

  /**
   * Expand a flexbox or box-alignment shorthand declaration into canonical longhand values.
   * Returns:
   *  - undefined if `property` is not a flexbox/alignment shorthand
   *  - null if `value` is invalid
   *  - object mapping longhand property names -> canonical strings (or empty strings for pending var()/env())
   */
  function flexExpand(property, value) {
    const canonicalProp = resolveProperty(property);
    if (canonicalProp === null || !Object.prototype.hasOwnProperty.call(SHORTHAND_LONGHANDS, canonicalProp)) {
      return undefined;
    }
    const res = evaluateDeclaration(canonicalProp, value);
    if (!res) return null;
    if (res.substitution) {
      const out = {};
      const names = SHORTHAND_LONGHANDS[canonicalProp];
      for (let i = 0; i < names.length; i++) out[names[i]] = "";
      return out;
    }
    return res.longhands || null;
  }

  /**
   * Serialize a flexbox or box-alignment shorthand from its longhand values.
   * Returns canonical string, "" if incomplete/incompatible, or undefined if not a handled shorthand.
   */
  function flexSerializeShorthand(shorthand, longhands) {
    const canonicalProp = resolveProperty(shorthand);
    if (canonicalProp === null || !Object.prototype.hasOwnProperty.call(SHORTHAND_LONGHANDS, canonicalProp)) {
      return undefined;
    }
    if (!longhands || typeof longhands !== "object") return "";
    const names = SHORTHAND_LONGHANDS[canonicalProp];
    const parsed = [];
    for (let i = 0; i < names.length; i++) {
      const name = names[i];
      const raw = longhands[name];
      if (raw == null || raw === "") return "";
      const res = evaluateDeclaration(name, raw);
      if (!res || res.substitution) return "";
      parsed.push(res);
    }

    // CSSOM: if any longhand is a CSS-wide keyword, all must be the same keyword.
    if (parsed.some((p) => p.globalKeyword)) {
      const firstKw = parsed[0].canonical;
      return parsed.every((p) => p.globalKeyword && p.canonical === firstKw) ? firstKw : "";
    }

    if (canonicalProp === "flex-flow") {
      return serializeFlexFlow(parsed[0].canonical, parsed[1].canonical);
    }
    if (canonicalProp === "flex") {
      return `${parsed[0].canonical} ${parsed[1].canonical} ${parsed[2].canonical}`;
    }
    // place-content, place-items, place-self, gap
    return serializePair(parsed[0].canonical, parsed[1].canonical);
  }

  I.flexValue = flexValue;
  I.flexAlias = flexAlias;
  I.flexExpand = flexExpand;
  I.flexSerializeShorthand = flexSerializeShorthand;
})();
// END flex-values.js

// BEGIN selector-values.js
(() => {
  "use strict";

  const I = globalThis.__anvil_i || (globalThis.__anvil_i = {});

  const MAX_INPUT_LENGTH = 1024 * 1024;
  const MAX_DEPTH = 64;
  const INT32_MIN = -2147483648;
  const INT32_MAX = 2147483647;
  const BIG_INT32_MIN = -2147483648n;
  const BIG_INT32_MAX = 2147483647n;

  // --- Character classification (CSS Syntax Level 3) ---

  function isWsCode(c) {
    return c === 0x20 || c === 0x09 || c === 0x0a;
  }

  function isDigitCode(c) {
    return c >= 0x30 && c <= 0x39;
  }

  function isHexCode(c) {
    return (
      (c >= 0x30 && c <= 0x39) ||
      (c >= 0x41 && c <= 0x46) ||
      (c >= 0x61 && c <= 0x66)
    );
  }

  function isIdentStartCode(c) {
    return (
      (c >= 0x41 && c <= 0x5a) ||
      (c >= 0x61 && c <= 0x7a) ||
      c === 0x5f ||
      c >= 0x80
    );
  }

  function isIdentCode(c) {
    return isIdentStartCode(c) || isDigitCode(c) || c === 0x2d;
  }

  function isNonPrintableCode(c) {
    return (
      (c >= 0x00 && c <= 0x08) ||
      c === 0x0b ||
      (c >= 0x0e && c <= 0x1f) ||
      c === 0x7f
    );
  }

  function toAsciiLower(str) {
    let out = "";
    for (let i = 0; i < str.length; i++) {
      const c = str.charCodeAt(i);
      out += c >= 0x41 && c <= 0x5a ? String.fromCharCode(c + 32) : str[i];
    }
    return out;
  }

  // --- CSSOM serialization helpers (§2.1 & §6.7.2) ---

  function serializeIdent(str) {
    let out = "";
    const len = str.length;
    if (len === 0) return out;
    const first = str.charCodeAt(0);
    if (len === 1 && first === 0x2d) {
      return "\\-";
    }
    for (let i = 0; i < len; ) {
      const cp = str.codePointAt(i);
      const step = cp > 0xffff ? 2 : 1;
      if (cp === 0x0000) {
        out += "\uFFFD";
      } else if (
        (cp >= 0x0001 && cp <= 0x001f) ||
        cp === 0x007f ||
        (i === 0 && cp >= 0x30 && cp <= 0x39) ||
        (i === 1 && cp >= 0x30 && cp <= 0x39 && first === 0x2d)
      ) {
        out += "\\" + cp.toString(16) + " ";
      } else if (
        cp >= 0x80 ||
        cp === 0x2d ||
        cp === 0x5f ||
        (cp >= 0x30 && cp <= 0x39) ||
        (cp >= 0x41 && cp <= 0x5a) ||
        (cp >= 0x61 && cp <= 0x7a)
      ) {
        out += step === 2 ? String.fromCodePoint(cp) : str[i];
      } else {
        out += "\\" + str[i];
      }
      i += step;
    }
    return out;
  }

  function serializeString(str) {
    let out = '"';
    for (let i = 0; i < str.length; ) {
      const cp = str.codePointAt(i);
      const step = cp > 0xffff ? 2 : 1;
      if (cp === 0x0000) {
        out += "\uFFFD";
      } else if ((cp >= 0x0001 && cp <= 0x001f) || cp === 0x007f) {
        out += "\\" + cp.toString(16) + " ";
      } else if (cp === 0x22 || cp === 0x5c) {
        out += "\\" + str[i];
      } else {
        out += step === 2 ? String.fromCodePoint(cp) : str[i];
      }
      i += step;
    }
    out += '"';
    return out;
  }

  function clampInt32Big(sign, digits) {
    // Strip leading zeros to bound BigInt work on pathological inputs.
    let i = 0;
    while (i < digits.length - 1 && digits.charCodeAt(i) === 0x30) i++;
    const trimmed = digits.slice(i);
    if (trimmed.length > 12) {
      return sign === "-" ? INT32_MIN : INT32_MAX;
    }
    let big = BigInt(trimmed);
    if (sign === "-") big = -big;
    if (big > BIG_INT32_MAX) return INT32_MAX;
    if (big < BIG_INT32_MIN) return INT32_MIN;
    const n = Number(big);
    return n === 0 ? 0 : n;
  }

  function serializeAnPlusB(a, b) {
    const aa = a === 0 ? 0 : a;
    const bb = b === 0 ? 0 : b;
    if (aa === 0) return String(bb);
    let out = aa === 1 ? "n" : aa === -1 ? "-n" : `${aa}n`;
    if (bb > 0) out += `+${bb}`;
    else if (bb < 0) out += String(bb);
    return out;
  }

  // --- CSS Syntax Level 3 Tokenizer ---

  function preprocess(raw) {
    // §3.3: normalize CRLF/CR/FF to LF and NUL to U+FFFD.
    if (!/[\r\f\0]/.test(raw)) return raw;
    return raw.replace(/\r\n|\r|\f/g, "\n").replace(/\0/g, "\uFFFD");
  }

  function tokenize(raw) {
    const src = preprocess(raw);
    const len = src.length;
    const tokens = [];
    let pos = 0;

    function isValidEscapeAt(idx) {
      if (idx >= len || src.charCodeAt(idx) !== 0x5c) return false;
      if (idx + 1 >= len) return false;
      return src.charCodeAt(idx + 1) !== 0x0a;
    }

    function wouldStartIdentAt(idx) {
      if (idx >= len) return false;
      const c0 = src.charCodeAt(idx);
      if (c0 === 0x2d) {
        if (idx + 1 >= len) return false;
        const c1 = src.charCodeAt(idx + 1);
        return isIdentStartCode(c1) || c1 === 0x2d || isValidEscapeAt(idx + 1);
      }
      if (isIdentStartCode(c0)) return true;
      if (c0 === 0x5c) return isValidEscapeAt(idx);
      return false;
    }

    function wouldStartNumberAt(idx) {
      if (idx >= len) return false;
      const c0 = src.charCodeAt(idx);
      if (c0 === 0x2b || c0 === 0x2d) {
        if (idx + 1 >= len) return false;
        const c1 = src.charCodeAt(idx + 1);
        if (isDigitCode(c1)) return true;
        return c1 === 0x2e && idx + 2 < len && isDigitCode(src.charCodeAt(idx + 2));
      }
      if (c0 === 0x2e) {
        return idx + 1 < len && isDigitCode(src.charCodeAt(idx + 1));
      }
      return isDigitCode(c0);
    }

    function consumeEscape() {
      // Caller already verified src[pos] === '\\' and isValidEscapeAt(pos).
      pos++; // skip '\'
      if (pos >= len) return "\uFFFD";
      const c = src.charCodeAt(pos);
      if (isHexCode(c)) {
        let val = 0;
        let count = 0;
        while (pos < len && count < 6 && isHexCode(src.charCodeAt(pos))) {
          const hc = src.charCodeAt(pos);
          const d =
            hc <= 0x39 ? hc - 0x30 : hc <= 0x46 ? hc - 0x37 : hc - 0x57;
          val = (val << 4) | d;
          pos++;
          count++;
        }
        if (pos < len && isWsCode(src.charCodeAt(pos))) {
          pos++;
        }
        if (val === 0 || val > 0x10ffff || (val >= 0xd800 && val <= 0xdfff)) {
          return "\uFFFD";
        }
        return String.fromCodePoint(val);
      }
      const cp = src.codePointAt(pos);
      pos += cp > 0xffff ? 2 : 1;
      return String.fromCodePoint(cp);
    }

    function consumeIdentSequence() {
      let out = "";
      let lastWasUnescapedDash = false;
      while (pos < len) {
        const c = src.charCodeAt(pos);
        if (isIdentCode(c)) {
          const cp = src.codePointAt(pos);
          const step = cp > 0xffff ? 2 : 1;
          out += step === 2 ? String.fromCodePoint(cp) : src[pos];
          lastWasUnescapedDash = c === 0x2d;
          pos += step;
        } else if (c === 0x5c && isValidEscapeAt(pos)) {
          out += consumeEscape();
          lastWasUnescapedDash = false;
        } else {
          break;
        }
      }
      return { value: out, rawEndsDash: lastWasUnescapedDash };
    }

    function consumeNumberParts() {
      let typeFlag = "integer";
      let sign = "";
      let digits = "";
      const start = pos;
      if (pos < len && (src.charCodeAt(pos) === 0x2b || src.charCodeAt(pos) === 0x2d)) {
        sign = src[pos];
        pos++;
      }
      const intStart = pos;
      while (pos < len && isDigitCode(src.charCodeAt(pos))) pos++;
      digits = src.slice(intStart, pos);
      if (
        pos + 1 < len &&
        src.charCodeAt(pos) === 0x2e &&
        isDigitCode(src.charCodeAt(pos + 1))
      ) {
        typeFlag = "number";
        pos += 2;
        while (pos < len && isDigitCode(src.charCodeAt(pos))) pos++;
      }
      if (
        pos < len &&
        (src.charCodeAt(pos) === 0x65 || src.charCodeAt(pos) === 0x45)
      ) {
        let ePos = pos + 1;
        if (
          ePos < len &&
          (src.charCodeAt(ePos) === 0x2b || src.charCodeAt(ePos) === 0x2d)
        ) {
          ePos++;
        }
        if (ePos < len && isDigitCode(src.charCodeAt(ePos))) {
          typeFlag = "number";
          pos = ePos + 1;
          while (pos < len && isDigitCode(src.charCodeAt(pos))) pos++;
        }
      }
      const rawNum = src.slice(start, pos);
      return {
        typeFlag,
        sign,
        digits,
        raw: rawNum,
        value: Number(rawNum),
      };
    }

    function consumeString(quoteCode) {
      const start = pos;
      pos++; // opening quote
      let out = "";
      while (pos < len) {
        const c = src.charCodeAt(pos);
        if (c === quoteCode) {
          pos++;
          return { type: "string", value: out, start, end: pos };
        }
        if (c === 0x0a) {
          // Unescaped newline produces a <bad-string-token>; leave newline unconsumed.
          return { type: "bad-string", value: out, start, end: pos };
        }
        if (c === 0x5c) {
          if (pos + 1 >= len) {
            pos++;
            return { type: "bad-string", value: out, start, end: pos };
          }
          if (src.charCodeAt(pos + 1) === 0x0a) {
            pos += 2;
            continue;
          }
          out += consumeEscape();
          continue;
        }
        const cp = src.codePointAt(pos);
        const step = cp > 0xffff ? 2 : 1;
        out += step === 2 ? String.fromCodePoint(cp) : src[pos];
        pos += step;
      }
      // Unterminated string at EOF is treated as invalid for selector validation.
      return { type: "bad-string", value: out, start, end: pos };
    }

    function consumeBadUrlRemnants(start) {
      while (pos < len) {
        const c = src.charCodeAt(pos);
        if (c === 0x29) {
          pos++;
          return { type: "bad-url", value: "", start, end: pos };
        }
        if (c === 0x5c && isValidEscapeAt(pos)) {
          consumeEscape();
        } else {
          pos++;
        }
      }
      return { type: "bad-url", value: "", start, end: pos };
    }

    function consumeUrlToken(start) {
      // Called after consuming "url(" when next non-ws is not a quote.
      while (pos < len && isWsCode(src.charCodeAt(pos))) pos++;
      let out = "";
      while (pos < len) {
        const c = src.charCodeAt(pos);
        if (c === 0x29) {
          pos++;
          return { type: "url", value: out, start, end: pos };
        }
        if (isWsCode(c)) {
          while (pos < len && isWsCode(src.charCodeAt(pos))) pos++;
          if (pos < len && src.charCodeAt(pos) === 0x29) {
            pos++;
            return { type: "url", value: out, start, end: pos };
          }
          return consumeBadUrlRemnants(start);
        }
        if (c === 0x22 || c === 0x27 || c === 0x28 || isNonPrintableCode(c)) {
          return consumeBadUrlRemnants(start);
        }
        if (c === 0x5c) {
          if (isValidEscapeAt(pos)) {
            out += consumeEscape();
          } else {
            return consumeBadUrlRemnants(start);
          }
          continue;
        }
        const cp = src.codePointAt(pos);
        const step = cp > 0xffff ? 2 : 1;
        out += step === 2 ? String.fromCodePoint(cp) : src[pos];
        pos += step;
      }
      return { type: "bad-url", value: out, start, end: pos };
    }

    while (pos < len) {
      const c = src.charCodeAt(pos);

      // CSS comments are discarded without creating a whitespace token.
      if (c === 0x2f && pos + 1 < len && src.charCodeAt(pos + 1) === 0x2a) {
        pos += 2;
        while (pos < len) {
          if (
            src.charCodeAt(pos) === 0x2a &&
            pos + 1 < len &&
            src.charCodeAt(pos + 1) === 0x2f
          ) {
            pos += 2;
            break;
          }
          pos++;
        }
        continue;
      }

      if (isWsCode(c)) {
        const start = pos;
        while (pos < len && isWsCode(src.charCodeAt(pos))) pos++;
        tokens.push({ type: "ws", start, end: pos });
        continue;
      }

      if (c === 0x22 || c === 0x27) {
        tokens.push(consumeString(c));
        continue;
      }

      if (c === 0x23) {
        // '#'
        const start = pos;
        if (
          pos + 1 < len &&
          (isIdentCode(src.charCodeAt(pos + 1)) || isValidEscapeAt(pos + 1))
        ) {
          const flag = wouldStartIdentAt(pos + 1) ? "id" : "unrestricted";
          pos++;
          const { value } = consumeIdentSequence();
          tokens.push({ type: "hash", value, flag, start, end: pos });
        } else {
          pos++;
          tokens.push({ type: "delim", value: "#", start, end: pos });
        }
        continue;
      }

      // Single-char structural punctuation tokens.
      if (
        c === 0x28 || // (
        c === 0x29 || // )
        c === 0x2c || // ,
        c === 0x3a || // :
        c === 0x3b || // ;
        c === 0x5b || // [
        c === 0x5d || // ]
        c === 0x7b || // {
        c === 0x7d // }
      ) {
        tokens.push({ type: src[pos], start: pos, end: pos + 1 });
        pos++;
        continue;
      }

      if (c === 0x40) {
        // '@'
        const start = pos;
        if (wouldStartIdentAt(pos + 1)) {
          pos++;
          const { value } = consumeIdentSequence();
          tokens.push({ type: "at-keyword", value, start, end: pos });
        } else {
          pos++;
          tokens.push({ type: "delim", value: "@", start, end: pos });
        }
        continue;
      }

      // CDO '<!--'
      if (
        c === 0x3c &&
        pos + 3 < len &&
        src.charCodeAt(pos + 1) === 0x21 &&
        src.charCodeAt(pos + 2) === 0x2d &&
        src.charCodeAt(pos + 3) === 0x2d
      ) {
        tokens.push({ type: "cdo", start: pos, end: pos + 4 });
        pos += 4;
        continue;
      }

      // CDC '-->' (check before number/ident)
      if (
        c === 0x2d &&
        pos + 2 < len &&
        src.charCodeAt(pos + 1) === 0x2d &&
        src.charCodeAt(pos + 2) === 0x3e
      ) {
        tokens.push({ type: "cdc", start: pos, end: pos + 3 });
        pos += 3;
        continue;
      }

      // Numbers, dimensions, percentages
      if (wouldStartNumberAt(pos)) {
        const start = pos;
        const num = consumeNumberParts();
        if (wouldStartIdentAt(pos)) {
          const { value: unit } = consumeIdentSequence();
          tokens.push({
            type: "dimension",
            typeFlag: num.typeFlag,
            sign: num.sign,
            digits: num.digits,
            raw: num.raw,
            value: num.value,
            unit,
            start,
            end: pos,
          });
        } else if (pos < len && src.charCodeAt(pos) === 0x25) {
          pos++;
          tokens.push({
            type: "percentage",
            typeFlag: num.typeFlag,
            sign: num.sign,
            digits: num.digits,
            raw: num.raw,
            value: num.value,
            start,
            end: pos,
          });
        } else {
          tokens.push({
            type: "number",
            typeFlag: num.typeFlag,
            sign: num.sign,
            digits: num.digits,
            raw: num.raw,
            value: num.value,
            start,
            end: pos,
          });
        }
        continue;
      }

      // Identifiers, functions, and url(...)
      if (wouldStartIdentAt(pos)) {
        const start = pos;
        const { value, rawEndsDash } = consumeIdentSequence();
        if (pos < len && src.charCodeAt(pos) === 0x28) {
          pos++; // consume '('
          if (toAsciiLower(value) === "url") {
            let look = pos;
            while (look < len && isWsCode(src.charCodeAt(look))) look++;
            const nextC = look < len ? src.charCodeAt(look) : -1;
            if (nextC === 0x22 || nextC === 0x27) {
              tokens.push({ type: "function", value, start, end: pos });
            } else {
              tokens.push(consumeUrlToken(start));
            }
          } else {
            tokens.push({ type: "function", value, start, end: pos });
          }
        } else {
          tokens.push({ type: "ident", value, rawEndsDash, start, end: pos });
        }
        continue;
      }

      // Delim token (single code point)
      const start = pos;
      const cp = src.codePointAt(pos);
      const step = cp > 0xffff ? 2 : 1;
      pos += step;
      tokens.push({
        type: "delim",
        value: step === 2 ? String.fromCodePoint(cp) : src[start],
        start,
        end: pos,
      });
    }

    return { src, tokens };
  }

  // --- Pseudo-class & pseudo-element tables (Selectors 3/4/5 + Shadow DOM) ---

  const NON_FUNC_PSEUDO_CLASSES = new Set([
    // Location & link
    "link",
    "visited",
    "any-link",
    "target",
    "target-within",
    "scope",
    // User action
    "hover",
    "active",
    "focus",
    "focus-visible",
    "focus-within",
    // Tree-structural
    "root",
    "empty",
    "first-child",
    "last-child",
    "only-child",
    "first-of-type",
    "last-of-type",
    "only-of-type",
    // Form / UI / HTML states
    "enabled",
    "disabled",
    "read-only",
    "read-write",
    "placeholder-shown",
    "default",
    "checked",
    "indeterminate",
    "blank",
    "valid",
    "invalid",
    "in-range",
    "out-of-range",
    "required",
    "optional",
    "user-valid",
    "user-invalid",
    "autofill",
    "modal",
    "fullscreen",
    "popover-open",
    "open",
    "closed",
    "picture-in-picture",
    // Shadow / Custom elements / Selectors 5
    "defined",
    "host",
    "has-slotted",
    "heading",
  ]);

  const USER_ACTION_PSEUDOS = new Set([
    "hover",
    "active",
    "focus",
    "focus-visible",
    "focus-within",
  ]);

  const DISALLOWED_AFTER_PART = new Set([
    "root",
    "empty",
    "first-child",
    "last-child",
    "only-child",
    "first-of-type",
    "last-of-type",
    "only-of-type",
    "nth-child",
    "nth-last-child",
    "nth-of-type",
    "nth-last-of-type",
    "has",
    "host",
    "host-context",
    "scope",
    "has-slotted",
  ]);

  const LEGACY_SINGLE_COLON_PSEUDO_ELEMENTS = new Set([
    "before",
    "after",
    "first-line",
    "first-letter",
  ]);

  const TREE_ABIDING_PSEUDO_ELEMENTS = new Set([
    "before",
    "after",
    "first-line",
    "first-letter",
    "marker",
    "placeholder",
    "selection",
    "backdrop",
    "file-selector-button",
    "details-content",
    "checkmark",
    "picker-icon",
  ]);

  const OTHER_NON_FUNC_PSEUDO_ELEMENTS = new Set([
    "cue",
    "target-text",
    "spelling-error",
    "grammar-error",
    "view-transition",
  ]);

  const VIEW_TRANSITION_FUNC_PSEUDO_ELEMENTS = new Set([
    "view-transition-group",
    "view-transition-image-pair",
    "view-transition-old",
    "view-transition-new",
  ]);

  // --- Balanced group / <any-value> helpers ---

  function findMatchingCloseParen(tokens, start, end, depth) {
    if (depth > MAX_DEPTH) return -1;
    const stack = [")"];
    for (let i = start; i < end; i++) {
      const t = tokens[i];
      const ty = t.type;
      if (ty === "bad-string" || ty === "bad-url") return -1;
      if (ty === "(" || ty === "function") {
        if (stack.length >= MAX_DEPTH) return -1;
        stack.push(")");
      } else if (ty === "[") {
        if (stack.length >= MAX_DEPTH) return -1;
        stack.push("]");
      } else if (ty === "{") {
        if (stack.length >= MAX_DEPTH) return -1;
        stack.push("}");
      } else if (ty === ")" || ty === "]" || ty === "}") {
        if (stack.length === 0 || stack[stack.length - 1] !== ty) return -1;
        stack.pop();
        if (stack.length === 0) return i;
      }
    }
    return -1;
  }

  function splitTopLevelCommas(tokens, start, end) {
    const segments = [];
    let segStart = start;
    let depth = 0;
    for (let i = start; i < end; i++) {
      const ty = tokens[i].type;
      if (ty === "(" || ty === "function" || ty === "[" || ty === "{") {
        depth++;
      } else if (ty === ")" || ty === "]" || ty === "}") {
        if (depth > 0) depth--;
      } else if (ty === "," && depth === 0) {
        segments.push([segStart, i]);
        segStart = i + 1;
      }
    }
    segments.push([segStart, end]);
    return segments;
  }

  function stripCommentsFromSlice(slice) {
    if (slice.indexOf("/*") === -1) return slice;
    let out = "";
    let i = 0;
    const len = slice.length;
    let quote = 0;
    while (i < len) {
      const c = slice.charCodeAt(i);
      if (quote) {
        out += slice[i];
        if (c === 0x5c && i + 1 < len) {
          out += slice[++i];
        } else if (c === quote) {
          quote = 0;
        }
        i++;
        continue;
      }
      if (c === 0x22 || c === 0x27) {
        quote = c;
        out += slice[i++];
        continue;
      }
      if (c === 0x2f && i + 1 < len && slice.charCodeAt(i + 1) === 0x2a) {
        const end = slice.indexOf("*/", i + 2);
        if (end === -1) break;
        i = end + 2;
        continue;
      }
      out += slice[i++];
    }
    return out;
  }

  // --- Recursive-descent CSS Selectors 4 Parser & Canonicalizer ---

  function parseSelectorTokens(src, tokens, options) {
    const forgiving = options.forgiving !== false;
    const single = Boolean(options.single);
    const relative = Boolean(options.relative);
    const namespaces = options.namespaces || null;

    function isDeclaredNs(prefix) {
      if (!namespaces) return false;
      if (typeof namespaces.has === "function") return namespaces.has(prefix);
      return Object.prototype.hasOwnProperty.call(namespaces, prefix);
    }

    function skipWs(cur, end) {
      let saw = false;
      while (cur < end && tokens[cur].type === "ws") {
        saw = true;
        cur++;
      }
      return { pos: cur, saw };
    }

    function isDelim(tok, ch) {
      return tok !== undefined && tok.type === "delim" && tok.value === ch;
    }

    function isAdjacent(a, b) {
      return a.end === b.start;
    }

    // Parse <an+b> per CSS Syntax Level 3 §6.1.
    function parseAnPlusB(start, end) {
      let cur = skipWs(start, end).pos;
      if (cur >= end) return null;

      const t0 = tokens[cur];

      // 1. odd / even
      if (t0.type === "ident") {
        const low = toAsciiLower(t0.value);
        if (low === "odd") return { a: 2, b: 1, next: cur + 1 };
        if (low === "even") return { a: 2, b: 0, next: cur + 1 };
      }

      // 2. <integer>
      if (t0.type === "number") {
        if (t0.typeFlag !== "integer") return null;
        const b = clampInt32Big(t0.sign, t0.digits);
        return { a: 0, b, next: cur + 1 };
      }

      // Helper: consume optional B term after `An` / `n` / `-n` / `+n`.
      function parseOptionalB(afterN) {
        const ws1 = skipWs(afterN, end);
        const p = ws1.pos;
        if (p >= end) return { b: 0, next: afterN };
        const tk = tokens[p];
        // Signed integer directly (e.g. `+3`, `-3`, ` +3`, ` -3`).
        if (tk.type === "number" && tk.typeFlag === "integer" && tk.sign !== "") {
          return { b: clampInt32Big(tk.sign, tk.digits), next: p + 1 };
        }
        // '+' or '-' delim followed by optional ws and UNSIGNED integer.
        if (isDelim(tk, "+") || isDelim(tk, "-")) {
          const bSign = tk.value;
          const p2 = skipWs(p + 1, end).pos;
          if (p2 >= end) return null;
          const tk2 = tokens[p2];
          if (tk2.type === "number" && tk2.typeFlag === "integer" && tk2.sign === "") {
            return { b: clampInt32Big(bSign, tk2.digits), next: p2 + 1 };
          }
          return null;
        }
        return { b: 0, next: afterN };
      }

      // Helper: consume required unsigned integer after `An-` / `n-` / `-n-` / `+n-`.
      function parseUnsignedNegB(afterDash) {
        const p = skipWs(afterDash, end).pos;
        if (p >= end) return null;
        const tk = tokens[p];
        if (tk.type === "number" && tk.typeFlag === "integer" && tk.sign === "") {
          return { b: clampInt32Big("-", tk.digits), next: p + 1 };
        }
        return null;
      }

      // 3. <n-dimension> / <ndash-dimension> / <ndashdigit-dimension>
      if (t0.type === "dimension") {
        if (t0.typeFlag !== "integer") return null;
        const a = clampInt32Big(t0.sign, t0.digits);
        const u = toAsciiLower(t0.unit);
        if (u === "n") {
          const bRes = parseOptionalB(cur + 1);
          if (!bRes) return null;
          return { a, b: bRes.b, next: bRes.next };
        }
        if (u === "n-") {
          const bRes = parseUnsignedNegB(cur + 1);
          if (!bRes) return null;
          return { a, b: bRes.b, next: bRes.next };
        }
        const m = /^n-(\d+)$/.exec(u);
        if (m) {
          const b = clampInt32Big("-", m[1]);
          return { a, b, next: cur + 1 };
        }
        return null;
      }

      // 4. <ident> starting with `n` or `-n`
      if (t0.type === "ident") {
        const low = toAsciiLower(t0.value);
        if (low === "n" || low === "-n") {
          const a = low === "n" ? 1 : -1;
          const bRes = parseOptionalB(cur + 1);
          if (!bRes) return null;
          return { a, b: bRes.b, next: bRes.next };
        }
        if (low === "n-" || low === "-n-") {
          const a = low.startsWith("-") ? -1 : 1;
          const bRes = parseUnsignedNegB(cur + 1);
          if (!bRes) return null;
          return { a, b: bRes.b, next: bRes.next };
        }
        const m = /^(-?)n-(\d+)$/.exec(low);
        if (m) {
          const a = m[1] === "-" ? -1 : 1;
          const b = clampInt32Big("-", m[2]);
          return { a, b, next: cur + 1 };
        }
        return null;
      }

      // 5. '+' immediately adjacent (no ws or comments) to ident starting with `n`
      if (isDelim(t0, "+") && cur + 1 < end) {
        const t1 = tokens[cur + 1];
        if (t1.type === "ident" && isAdjacent(t0, t1)) {
          const low = toAsciiLower(t1.value);
          if (low === "n") {
            const bRes = parseOptionalB(cur + 2);
            if (!bRes) return null;
            return { a: 1, b: bRes.b, next: bRes.next };
          }
          if (low === "n-") {
            const bRes = parseUnsignedNegB(cur + 2);
            if (!bRes) return null;
            return { a: 1, b: bRes.b, next: bRes.next };
          }
          const m = /^n-(\d+)$/.exec(low);
          if (m) {
            const b = clampInt32Big("-", m[1]);
            return { a: 1, b, next: cur + 2 };
          }
        }
      }

      return null;
    }

    // Parse attribute selector `[ ... ]` starting at `[` token.
    function parseAttrSelector(start, end) {
      let cur = start + 1; // skip '['
      cur = skipWs(cur, end).pos;
      if (cur >= end) return null;

      // Optional namespace prefix: `|ident`, `*|ident`, or `<ns>|ident`.
      let nsOut = "";
      let attrName = null;
      const t0 = tokens[cur];

      if (isDelim(t0, "|")) {
        // Explicit empty namespace `[|att]` -> default for attributes, omit `|`.
        if (cur + 1 >= end || tokens[cur + 1].type !== "ident") return null;
        attrName = tokens[cur + 1].value;
        cur += 2;
      } else if (
        isDelim(t0, "*") &&
        cur + 1 < end &&
        isDelim(tokens[cur + 1], "|")
      ) {
        // `[*|att]` -> any namespace, must keep `*|` in serialization.
        if (cur + 2 >= end || tokens[cur + 2].type !== "ident") return null;
        nsOut = "*|";
        attrName = tokens[cur + 2].value;
        cur += 3;
      } else if (t0.type === "ident") {
        // Check for `<prefix>|ident` (must distinguish from `[foo|=bar]` dash-match!).
        if (
          cur + 1 < end &&
          isDelim(tokens[cur + 1], "|") &&
          !(cur + 2 < end && isDelim(tokens[cur + 2], "=") && isAdjacent(tokens[cur + 1], tokens[cur + 2]))
        ) {
          if (!isDeclaredNs(t0.value)) return null;
          if (cur + 2 >= end || tokens[cur + 2].type !== "ident") return null;
          nsOut = serializeIdent(t0.value) + "|";
          attrName = tokens[cur + 2].value;
          cur += 3;
        } else {
          attrName = t0.value;
          cur += 1;
        }
      } else {
        return null;
      }

      const nameOut = nsOut + serializeIdent(attrName);
      cur = skipWs(cur, end).pos;
      if (cur >= end) return null;

      if (tokens[cur].type === "]") {
        return { text: `[${nameOut}]`, next: cur + 1 };
      }

      // Attribute matcher: `=`, `~=`, `|=`, `^=`, `$=`, `*=`
      let op = null;
      const opTok = tokens[cur];
      if (isDelim(opTok, "=")) {
        op = "=";
        cur += 1;
      } else if (
        (isDelim(opTok, "~") ||
          isDelim(opTok, "|") ||
          isDelim(opTok, "^") ||
          isDelim(opTok, "$") ||
          isDelim(opTok, "*")) &&
        cur + 1 < end &&
        isDelim(tokens[cur + 1], "=") &&
        isAdjacent(opTok, tokens[cur + 1])
      ) {
        op = opTok.value + "=";
        cur += 2;
      } else {
        return null;
      }

      cur = skipWs(cur, end).pos;
      if (cur >= end) return null;

      // Attribute value: <string-token> | <ident-token>
      const valTok = tokens[cur];
      if (valTok.type !== "string" && valTok.type !== "ident") return null;
      const valOut = serializeString(valTok.value);
      cur += 1;

      cur = skipWs(cur, end).pos;
      if (cur >= end) return null;

      // Optional case modifier: strictly ASCII `i`/`I` or `s`/`S` ident.
      let flagOut = "";
      if (tokens[cur].type !== "]") {
        const flagTok = tokens[cur];
        if (flagTok.type !== "ident") return null;
        if (flagTok.value === "i" || flagTok.value === "I") {
          flagOut = " i";
        } else if (flagTok.value === "s" || flagTok.value === "S") {
          flagOut = " s";
        } else {
          return null;
        }
        cur += 1;
        cur = skipWs(cur, end).pos;
      }

      if (cur >= end || tokens[cur].type !== "]") return null;
      return { text: `[${nameOut}${op}${valOut}${flagOut}]`, next: cur + 1 };
    }

    // Parse functional pseudo-class starting at `function` token.
    function parseFunctionalPseudoClass(start, end, ctx, depth) {
      if (depth >= MAX_DEPTH) return null;
      const fnTok = tokens[start];
      const lower = toAsciiLower(fnTok.value);
      const closeIdx = findMatchingCloseParen(tokens, start + 1, end, depth);
      if (closeIdx === -1) return null;
      const innerStart = start + 1;
      const innerEnd = closeIdx;

      // Disallow pseudo-classes forbidden after ::part().
      if (ctx.afterPart && DISALLOWED_AFTER_PART.has(lower)) {
        return null;
      }

      if (lower === "is" || lower === "where") {
        const segments = splitTopLevelCommas(tokens, innerStart, innerEnd);
        const innerCtx = {
          forgiving: ctx.forgiving,
          allowPseudoElement: false,
          compoundOnly: ctx.compoundOnly,
          siblingOnly: ctx.siblingOnly,
          inHas: ctx.inHas,
          afterPart: ctx.afterPart,
          afterPseudoEl: ctx.afterPseudoEl,
        };
        const outItems = [];
        for (let i = 0; i < segments.length; i++) {
          let s = segments[i][0];
          let e = segments[i][1];
          while (s < e && tokens[s].type === "ws") s++;
          while (e > s && tokens[e - 1].type === "ws") e--;
          if (s >= e) {
            if (!ctx.forgiving) return null;
            outItems.push("");
            continue;
          }
          const parsed = parseSingleComplexSelector(s, e, innerCtx, depth + 1, false);
          if (parsed !== null) {
            outItems.push(parsed);
          } else {
            if (!ctx.forgiving) return null;
            const rawSlice = src.slice(tokens[s].start, tokens[e - 1].end);
            outItems.push(stripCommentsFromSlice(rawSlice).trim());
          }
        }
        return { text: `:${lower}(${outItems.join(", ")})`, next: closeIdx + 1 };
      }

      if (lower === "not") {
        const innerCtx = {
          forgiving: ctx.forgiving,
          allowPseudoElement: false,
          compoundOnly: ctx.compoundOnly,
          siblingOnly: ctx.siblingOnly,
          inHas: ctx.inHas,
          afterPart: ctx.afterPart,
          afterPseudoEl: ctx.afterPseudoEl,
        };
        const list = parseStrictSelectorList(innerStart, innerEnd, innerCtx, depth + 1, false);
        if (list === null) return null;
        return { text: `:not(${list})`, next: closeIdx + 1 };
      }

      if (lower === "has") {
        if (ctx.inHas) return null;
        const innerCtx = {
          forgiving: ctx.forgiving,
          allowPseudoElement: false,
          compoundOnly: false,
          siblingOnly: false,
          inHas: true,
          afterPart: false,
          afterPseudoEl: false,
        };
        const list = parseStrictSelectorList(innerStart, innerEnd, innerCtx, depth + 1, true);
        if (list === null) return null;
        return { text: `:has(${list})`, next: closeIdx + 1 };
      }

      if (lower === "has-slotted") {
        const innerCtx = {
          forgiving: ctx.forgiving,
          allowPseudoElement: false,
          compoundOnly: false,
          siblingOnly: true,
          inHas: ctx.inHas,
          afterPart: false,
          afterPseudoEl: false,
        };
        const parsed = parseSingleComplexSelector(innerStart, innerEnd, innerCtx, depth + 1, false);
        if (parsed === null) return null;
        return { text: `:has-slotted(${parsed})`, next: closeIdx + 1 };
      }

      if (lower === "host" || lower === "host-context") {
        const innerCtx = {
          forgiving: ctx.forgiving,
          allowPseudoElement: false,
          compoundOnly: true,
          siblingOnly: false,
          inHas: ctx.inHas,
          afterPart: false,
          afterPseudoEl: false,
        };
        const parsed = parseSingleComplexSelector(innerStart, innerEnd, innerCtx, depth + 1, false);
        if (parsed === null) return null;
        return { text: `:${lower}(${parsed})`, next: closeIdx + 1 };
      }

      if (
        lower === "nth-child" ||
        lower === "nth-last-child" ||
        lower === "nth-of-type" ||
        lower === "nth-last-of-type"
      ) {
        const anb = parseAnPlusB(innerStart, innerEnd);
        if (!anb) return null;
        let cur = skipWs(anb.next, innerEnd).pos;
        const anbText = serializeAnPlusB(anb.a, anb.b);
        if (cur >= innerEnd) {
          return { text: `:${lower}(${anbText})`, next: closeIdx + 1 };
        }
        if (
          (lower === "nth-child" || lower === "nth-last-child") &&
          tokens[cur].type === "ident" &&
          toAsciiLower(tokens[cur].value) === "of"
        ) {
          const ofCtx = {
            forgiving: ctx.forgiving,
            allowPseudoElement: false,
            compoundOnly: false,
            siblingOnly: false,
            inHas: ctx.inHas,
            afterPart: false,
            afterPseudoEl: false,
          };
          const list = parseStrictSelectorList(cur + 1, innerEnd, ofCtx, depth + 1, false);
          if (list === null) return null;
          return { text: `:${lower}(${anbText} of ${list})`, next: closeIdx + 1 };
        }
        return null;
      }

      if (lower === "lang") {
        const segments = splitTopLevelCommas(tokens, innerStart, innerEnd);
        const ranges = [];
        for (let i = 0; i < segments.length; i++) {
          let s = skipWs(segments[i][0], segments[i][1]).pos;
          let e = segments[i][1];
          while (e > s && tokens[e - 1].type === "ws") e--;
          if (e - s !== 1) return null;
          const tk = tokens[s];
          if (tk.type === "ident") {
            if (!tk.value) return null;
            ranges.push(serializeIdent(tk.value));
          } else if (tk.type === "string") {
            if (!tk.value) return null;
            ranges.push(serializeString(tk.value));
          } else {
            return null;
          }
        }
        if (ranges.length === 0) return null;
        return { text: `:lang(${ranges.join(", ")})`, next: closeIdx + 1 };
      }

      if (lower === "dir") {
        let s = skipWs(innerStart, innerEnd).pos;
        let e = innerEnd;
        while (e > s && tokens[e - 1].type === "ws") e--;
        if (e - s !== 1 || tokens[s].type !== "ident") return null;
        return {
          text: `:dir(${serializeIdent(toAsciiLower(tokens[s].value))})`,
          next: closeIdx + 1,
        };
      }

      if (lower === "state") {
        let s = skipWs(innerStart, innerEnd).pos;
        let e = innerEnd;
        while (e > s && tokens[e - 1].type === "ws") e--;
        if (e - s !== 1 || tokens[s].type !== "ident") return null;
        return {
          text: `:state(${serializeIdent(tokens[s].value)})`,
          next: closeIdx + 1,
        };
      }

      if (lower === "heading") {
        const segments = splitTopLevelCommas(tokens, innerStart, innerEnd);
        const levels = [];
        for (let i = 0; i < segments.length; i++) {
          let s = skipWs(segments[i][0], segments[i][1]).pos;
          let e = segments[i][1];
          while (e > s && tokens[e - 1].type === "ws") e--;
          if (e - s !== 1) return null;
          const tk = tokens[s];
          if (tk.type !== "number" || tk.typeFlag !== "integer") return null;
          levels.push(String(clampInt32Big(tk.sign, tk.digits)));
        }
        if (levels.length === 0) return null;
        return { text: `:heading(${levels.join(", ")})`, next: closeIdx + 1 };
      }

      return null;
    }

    // Parse a double-colon pseudo-element starting after `::`.
    function parsePseudoElement(start, end, ctx, depth, afterPartOrSlotted) {
      if (start >= end) return null;
      const tk = tokens[start];

      if (tk.type === "ident") {
        const lower = toAsciiLower(tk.value);
        if (TREE_ABIDING_PSEUDO_ELEMENTS.has(lower)) {
          return { text: `::${lower}`, phase: "pseudo", next: start + 1 };
        }
        if (afterPartOrSlotted) {
          // Only tree-abiding pseudo-elements can follow ::part() or ::slotted().
          return null;
        }
        if (OTHER_NON_FUNC_PSEUDO_ELEMENTS.has(lower)) {
          return { text: `::${lower}`, phase: "pseudo", next: start + 1 };
        }
        // CSS Compat / Selectors 4: ::-webkit-* pseudo-elements are always valid.
        if (lower.startsWith("-webkit-")) {
          return {
            text: `::${serializeIdent(lower)}`,
            phase: "pseudo",
            next: start + 1,
          };
        }
        return null;
      }

      if (tk.type === "function") {
        if (afterPartOrSlotted) return null;
        if (depth >= MAX_DEPTH) return null;
        const lower = toAsciiLower(tk.value);
        const closeIdx = findMatchingCloseParen(tokens, start + 1, end, depth);
        if (closeIdx === -1) return null;
        const innerStart = start + 1;
        const innerEnd = closeIdx;

        if (lower === "part") {
          const parts = [];
          let cur = skipWs(innerStart, innerEnd).pos;
          while (cur < innerEnd) {
            if (tokens[cur].type !== "ident") return null;
            parts.push(serializeIdent(tokens[cur].value));
            cur = skipWs(cur + 1, innerEnd).pos;
          }
          if (parts.length === 0) return null;
          return {
            text: `::part(${parts.join(" ")})`,
            phase: "part",
            next: closeIdx + 1,
          };
        }

        if (lower === "slotted") {
          const innerCtx = {
            forgiving: ctx.forgiving,
            allowPseudoElement: false,
            compoundOnly: true,
            siblingOnly: false,
            inHas: ctx.inHas,
            afterPart: false,
            afterPseudoEl: false,
          };
          const parsed = parseSingleComplexSelector(innerStart, innerEnd, innerCtx, depth + 1, false);
          if (parsed === null) return null;
          return {
            text: `::slotted(${parsed})`,
            phase: "slotted",
            next: closeIdx + 1,
          };
        }

        if (lower === "highlight") {
          let s = skipWs(innerStart, innerEnd).pos;
          let e = innerEnd;
          while (e > s && tokens[e - 1].type === "ws") e--;
          if (e - s !== 1 || tokens[s].type !== "ident") return null;
          return {
            text: `::highlight(${serializeIdent(tokens[s].value)})`,
            phase: "pseudo",
            next: closeIdx + 1,
          };
        }

        if (lower === "cue") {
          const innerCtx = {
            forgiving: ctx.forgiving,
            allowPseudoElement: false,
            compoundOnly: false,
            siblingOnly: false,
            inHas: false,
            afterPart: false,
            afterPseudoEl: false,
          };
          const list = parseStrictSelectorList(innerStart, innerEnd, innerCtx, depth + 1, false);
          if (list === null) return null;
          return { text: `::cue(${list})`, phase: "pseudo", next: closeIdx + 1 };
        }

        if (VIEW_TRANSITION_FUNC_PSEUDO_ELEMENTS.has(lower)) {
          let s = skipWs(innerStart, innerEnd).pos;
          let e = innerEnd;
          while (e > s && tokens[e - 1].type === "ws") e--;
          if (e - s !== 1) return null;
          if (isDelim(tokens[s], "*")) {
            return { text: `::${lower}(*)`, phase: "pseudo", next: closeIdx + 1 };
          }
          if (tokens[s].type === "ident") {
            return {
              text: `::${lower}(${serializeIdent(tokens[s].value)})`,
              phase: "pseudo",
              next: closeIdx + 1,
            };
          }
          return null;
        }
      }

      return null;
    }

    // Parse a compound selector starting at `start` (no leading whitespace).
    // Returns `{ text, hasPseudoEl, next }` or `null`.
    function parseCompoundSelector(start, end, ctx, depth) {
      let cur = start;
      let typeOut = null; // string or null
      let implicitUniversal = false; // true for `*` or `*|*`
      const parts = [];
      // phase: "base" | "part" | "slotted" | "pseudo"
      let phase = ctx.afterPart ? "part" : ctx.afterPseudoEl ? "pseudo" : "base";
      let hasPseudoEl = false;

      // Optional leading type / universal selector (only in base phase).
      if (phase === "base" && cur < end) {
        const t0 = tokens[cur];
        if (isDelim(t0, "|")) {
          // `|tag` or `|*` (reject `||` column combinator).
          if (cur + 1 >= end || isDelim(tokens[cur + 1], "|")) return null;
          const t1 = tokens[cur + 1];
          if (isDelim(t1, "*")) {
            typeOut = "|*";
            cur += 2;
          } else if (t1.type === "ident") {
            typeOut = "|" + serializeIdent(t1.value);
            cur += 2;
          } else {
            return null;
          }
        } else if (isDelim(t0, "*")) {
          if (
            cur + 1 < end &&
            isDelim(tokens[cur + 1], "|") &&
            !(cur + 2 < end && isDelim(tokens[cur + 2], "|"))
          ) {
            if (cur + 2 >= end) return null;
            const t2 = tokens[cur + 2];
            if (isDelim(t2, "*")) {
              implicitUniversal = true;
              cur += 3;
            } else if (t2.type === "ident") {
              typeOut = "*|" + serializeIdent(t2.value);
              cur += 3;
            } else {
              return null;
            }
          } else {
            implicitUniversal = true;
            cur += 1;
          }
        } else if (t0.type === "ident") {
          if (
            cur + 1 < end &&
            isDelim(tokens[cur + 1], "|") &&
            !(cur + 2 < end && isDelim(tokens[cur + 2], "|"))
          ) {
            if (!isDeclaredNs(t0.value)) return null;
            if (cur + 2 >= end) return null;
            const t2 = tokens[cur + 2];
            if (isDelim(t2, "*")) {
              typeOut = serializeIdent(t0.value) + "|*";
              cur += 3;
            } else if (t2.type === "ident") {
              typeOut = serializeIdent(t0.value) + "|" + serializeIdent(t2.value);
              cur += 3;
            } else {
              return null;
            }
          } else {
            typeOut = serializeIdent(t0.value);
            cur += 1;
          }
        }
      }

      // Loop over subclass selectors and pseudo-elements.
      while (cur < end) {
        const tk = tokens[cur];

        if (tk.type === "hash") {
          if (phase !== "base" || tk.flag !== "id") return null;
          parts.push("#" + serializeIdent(tk.value));
          cur += 1;
          continue;
        }

        if (isDelim(tk, ".")) {
          if (phase !== "base") return null;
          if (cur + 1 >= end || tokens[cur + 1].type !== "ident") return null;
          const idTok = tokens[cur + 1];
          cur += 2;
          // Selectors 5 class prefix selector: `.foo-*` (dash-terminated ident
          // immediately followed by `*` with no whitespace or comments).
          if (
            idTok.rawEndsDash &&
            idTok.value.length > 1 &&
            cur < end &&
            isDelim(tokens[cur], "*") &&
            isAdjacent(idTok, tokens[cur])
          ) {
            parts.push("." + serializeIdent(idTok.value) + "*");
            cur += 1;
          } else {
            parts.push("." + serializeIdent(idTok.value));
          }
          continue;
        }

        if (tk.type === "[") {
          if (phase !== "base") return null;
          const attr = parseAttrSelector(cur, end);
          if (!attr) return null;
          parts.push(attr.text);
          cur = attr.next;
          continue;
        }

        // CSS Nesting Level 1 `&` nesting selector (valid subclass selector).
        if (isDelim(tk, "&")) {
          if (phase !== "base") return null;
          parts.push("&");
          cur += 1;
          continue;
        }

        if (tk.type === ":") {
          // Double colon `::` -> pseudo-element.
          if (cur + 1 < end && tokens[cur + 1].type === ":") {
            if (!isAdjacent(tk, tokens[cur + 1])) return null;
            if (!ctx.allowPseudoElement) return null;
            if (phase === "pseudo") return null;
            const pe = parsePseudoElement(
              cur + 2,
              end,
              ctx,
              depth,
              phase === "part" || phase === "slotted"
            );
            if (!pe) return null;
            parts.push(pe.text);
            phase = pe.phase;
            hasPseudoEl = true;
            cur = pe.next;
            continue;
          }

          // Single colon: pseudo-class or legacy single-colon pseudo-element.
          if (cur + 1 >= end) return null;
          const next = tokens[cur + 1];

          if (next.type === "ident") {
            const lower = toAsciiLower(next.value);
            if (LEGACY_SINGLE_COLON_PSEUDO_ELEMENTS.has(lower)) {
              if (!ctx.allowPseudoElement) return null;
              if (phase === "pseudo") return null;
              parts.push(`::${lower}`);
              phase = "pseudo";
              hasPseudoEl = true;
              cur += 2;
              continue;
            }
            if (!NON_FUNC_PSEUDO_CLASSES.has(lower)) return null;
            if (phase === "slotted") return null;
            if (phase === "pseudo" && !USER_ACTION_PSEUDOS.has(lower)) return null;
            if (phase === "part" && DISALLOWED_AFTER_PART.has(lower)) return null;
            parts.push(`:${lower}`);
            cur += 2;
            continue;
          }

          if (next.type === "function") {
            if (phase === "slotted" || phase === "pseudo") return null;
            const subCtx =
              phase === "part"
                ? { ...ctx, afterPart: true, afterPseudoEl: false }
                : ctx;
            const fn = parseFunctionalPseudoClass(cur + 1, end, subCtx, depth);
            if (!fn) return null;
            parts.push(fn.text);
            cur = fn.next;
            continue;
          }

          return null;
        }

        break;
      }

      if (typeOut === null && !implicitUniversal && parts.length === 0) {
        return null;
      }

      let out = "";
      if (typeOut !== null) {
        out += typeOut;
      } else if (implicitUniversal && parts.length === 0) {
        out += "*";
      }
      for (let i = 0; i < parts.length; i++) {
        out += parts[i];
      }

      return { text: out, hasPseudoEl, next: cur };
    }

    // Parse a single complex selector (or relative selector when `allowRelative` is true)
    // occupying all of `[start, end)`.
    function parseSingleComplexSelector(start, end, ctx, depth, allowRelative) {
      let cur = skipWs(start, end).pos;
      if (cur >= end) return null;

      let out = "";

      // Optional leading combinator for relative selectors (`:has(> .a)`, nested rules).
      if (allowRelative) {
        const tk = tokens[cur];
        if (isDelim(tk, ">") || isDelim(tk, "+") || isDelim(tk, "~")) {
          out += tk.value + " ";
          cur = skipWs(cur + 1, end).pos;
          if (cur >= end) return null;
        }
      }

      const first = parseCompoundSelector(cur, end, ctx, depth);
      if (!first) return null;
      out += first.text;
      cur = first.next;
      let sawPseudoEl = first.hasPseudoEl;

      while (cur < end) {
        const ws = skipWs(cur, end);
        cur = ws.pos;
        if (cur >= end) break;

        // Nothing may follow a pseudo-element in a complex selector.
        if (sawPseudoEl) return null;
        // Compound-only contexts (`:host()`, `::slotted()`, `afterPart`, `afterPseudoEl`) forbid combinators.
        if (ctx.compoundOnly || ctx.afterPart || ctx.afterPseudoEl) return null;

        const tk = tokens[cur];
        let comb = null;
        if (isDelim(tk, ">")) {
          if (ctx.siblingOnly) return null;
          comb = " > ";
          cur = skipWs(cur + 1, end).pos;
        } else if (isDelim(tk, "+")) {
          comb = " + ";
          cur = skipWs(cur + 1, end).pos;
        } else if (isDelim(tk, "~")) {
          comb = " ~ ";
          cur = skipWs(cur + 1, end).pos;
        } else if (ws.saw) {
          if (ctx.siblingOnly) return null;
          comb = " ";
        } else {
          return null;
        }

        if (cur >= end) return null;
        const nextComp = parseCompoundSelector(cur, end, ctx, depth);
        if (!nextComp) return null;
        out += comb + nextComp.text;
        cur = nextComp.next;
        if (nextComp.hasPseudoEl) sawPseudoEl = true;
      }

      return out;
    }

    // Parse a non-empty strict comma-separated selector list occupying `[start, end)`.
    function parseStrictSelectorList(start, end, ctx, depth, allowRelative) {
      const segments = splitTopLevelCommas(tokens, start, end);
      const out = [];
      for (let i = 0; i < segments.length; i++) {
        const item = parseSingleComplexSelector(
          segments[i][0],
          segments[i][1],
          ctx,
          depth,
          allowRelative
        );
        if (item === null) return null;
        out.push(item);
      }
      return out.length > 0 ? out.join(", ") : null;
    }

    // Reject bad tokens anywhere at top level before parsing.
    for (let i = 0; i < tokens.length; i++) {
      const ty = tokens[i].type;
      if (ty === "bad-string" || ty === "bad-url") return null;
    }

    const rootCtx = {
      forgiving,
      allowPseudoElement: true,
      compoundOnly: false,
      siblingOnly: false,
      inHas: false,
      afterPart: false,
      afterPseudoEl: false,
    };

    if (single) {
      return parseSingleComplexSelector(0, tokens.length, rootCtx, 0, relative);
    }
    return parseStrictSelectorList(0, tokens.length, rootCtx, 0, relative);
  }

  // --- Public API on globalThis.__anvil_i ---

  function normalizeOptions(options) {
    if (!options || typeof options !== "object") {
      return { forgiving: true, single: false, relative: false, namespaces: null };
    }
    if (options.mode === "supports") {
      return {
        forgiving: false,
        single: true,
        relative: Boolean(options.relative),
        namespaces: options.namespaces || null,
      };
    }
    if (options.mode === "nested") {
      return {
        forgiving: options.forgiving !== false,
        single: Boolean(options.single),
        relative: true,
        namespaces: options.namespaces || null,
      };
    }
    return {
      forgiving: options.forgiving !== false && !options.strict && !options.unforgiving,
      single: Boolean(options.single),
      relative: Boolean(options.relative || options.nested),
      namespaces: options.namespaces || null,
    };
  }

  function selectorValue(text, options) {
    if (typeof text !== "string") return null;
    if (text.length === 0 || text.length > MAX_INPUT_LENGTH) return null;
    const { src, tokens } = tokenize(text);
    if (tokens.length === 0) return null;
    return parseSelectorTokens(src, tokens, normalizeOptions(options));
  }

  function supportsSelector(text) {
    return selectorValue(text, { mode: "supports" }) !== null;
  }

  I.selectorValue = selectorValue;
  I.supportsSelector = supportsSelector;
})();
// END selector-values.js
