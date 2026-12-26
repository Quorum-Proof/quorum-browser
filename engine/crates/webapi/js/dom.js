(() => {
  const win = globalThis;
  const I = win.__anvil_i;
  const {
    define,
    wrap,
    id,
    register,
    DOMException,
    internalToken,
    reportError,
  } = I;
  const EventTarget = win.EventTarget;
  const Event = win.Event;

  const HTML_NS = 'http://www.w3.org/1999/xhtml';
  const SVG_NS = 'http://www.w3.org/2000/svg';
  const MATHML_NS = 'http://www.w3.org/1998/Math/MathML';
  const XML_NS = 'http://www.w3.org/XML/1998/namespace';
  const XMLNS_NS = 'http://www.w3.org/2000/xmlns/';
  const XLINK_NS = 'http://www.w3.org/1999/xlink';

  const nodeMeta = new WeakMap(); // Node -> { ownerDocument, nsURI, prefix, localName, doctype, isHtmlDoc, contentType, readyState, customState }
  const shadowMeta = new WeakMap(); // ShadowRoot -> { host, mode, delegatesFocus, slotAssignment, manualSlots }
  const hostToShadow = new WeakMap(); // Element -> ShadowRoot
  const shadowIds = new Set(); // native nodeIds that are shadow roots
  const detachedDocIds = new Set(); // native fragment nodeIds backing detached Document instances
  const childNodesCache = new WeakMap();
  const childrenCache = new WeakMap();
  const classListCache = new WeakMap();
  const datasetCache = new WeakMap();
  const attributesCache = new WeakMap();
  const styleCache = new WeakMap();
  const scrollState = new WeakMap(); // Element -> { left, top }
  const pointerCaptures = new WeakMap(); // Element -> Set<pointerId>
  const selectionByDoc = new WeakMap();
  const assignedSlotMap = new WeakMap(); // Node -> HTMLSlotElement | null
  const slotAssignedNodes = new WeakMap(); // HTMLSlotElement -> Node[]
  const manualSlotTargets = new WeakMap(); // HTMLSlotElement -> Set<Node>
  const manualNodeToSlot = new WeakMap(); // Node -> HTMLSlotElement
  const docStreams = new WeakMap(); // Document -> { open, chunks, totalLen, dirty, written, materialized }
  let dirtyDocStreams = 0;
  const MAX_DOC_STREAM_LENGTH = 4 * 1024 * 1024;

  const VALID_SHADOW_HOSTS = new Set([
    'article', 'aside', 'blockquote', 'body', 'div', 'footer',
    'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'header', 'main', 'nav', 'p', 'section', 'span',
  ]);

  const XML_NAME_RE = /^[:_A-Za-z\u00C0-\u00D6\u00D8-\u00F6\u00F8-\u02FF\u0370-\u037D\u037F-\u1FFF\u200C-\u200D\u2070-\u218F\u2C00-\u2FEF\u3001-\uD7FF\uF900-\uFDCF\uFDF0-\uFFFD][:_A-Za-z0-9.\-\u00B7\u00C0-\u00D6\u00D8-\u00F6\u00F8-\u037D\u037F-\u1FFF\u200C-\u200D\u203F-\u2040\u2070-\u218F\u2C00-\u2FEF\u3001-\uD7FF\uF900-\uFDCF\uFDF0-\uFFFD]*$/;
  const ATTR_INVALID_RE = /[\s\0"'<>/=]/;

  function validateName(name, ctx) {
    const s = String(name);
    if (!s || !XML_NAME_RE.test(s)) {
      throw new DOMException(
        `Failed to execute '${ctx}': The string '${s}' is not a valid name.`,
        'InvalidCharacterError'
      );
    }
    return s;
  }

  function validateAttrName(name, ctx) {
    const s = String(name);
    if (!s || ATTR_INVALID_RE.test(s)) {
      throw new DOMException(
        `Failed to execute '${ctx}': '${s}' is not a valid attribute name.`,
        'InvalidCharacterError'
      );
    }
    return s;
  }

  function qualifiedNameParts(namespaceURI, qualifiedName, method) {
    const qn = validateName(qualifiedName, method);
    const ns = namespaceURI === '' || namespaceURI === null || namespaceURI === undefined
      ? null
      : String(namespaceURI);
    let prefix = null;
    let localName = qn;
    const colon = qn.indexOf(':');
    if (colon !== -1) {
      if (colon === 0 || colon === qn.length - 1 || qn.indexOf(':', colon + 1) !== -1) {
        throw new DOMException(`'${qn}' is not a valid qualified name.`, 'NamespaceError');
      }
      prefix = qn.slice(0, colon);
      localName = qn.slice(colon + 1);
    }
    if (prefix !== null && ns === null) {
      throw new DOMException('A prefix cannot be used with a null namespace.', 'NamespaceError');
    }
    if (prefix === 'xml' && ns !== XML_NS) {
      throw new DOMException("The 'xml' prefix requires the XML namespace.", 'NamespaceError');
    }
    if ((qn === 'xmlns' || prefix === 'xmlns') && ns !== XMLNS_NS) {
      throw new DOMException("The 'xmlns' prefix requires the XMLNS namespace.", 'NamespaceError');
    }
    if (ns === XMLNS_NS && qn !== 'xmlns' && prefix !== 'xmlns') {
      throw new DOMException('The XMLNS namespace requires the xmlns prefix.', 'NamespaceError');
    }
    return { qn, ns, prefix, localName };
  }

  function shortToFullNs(ns) {
    if (ns === 'html' || ns === HTML_NS) return HTML_NS;
    if (ns === 'svg' || ns === SVG_NS) return SVG_NS;
    if (ns === 'mathml' || ns === MATHML_NS) return MATHML_NS;
    if (ns === null || ns === undefined || ns === '') return null;
    return String(ns);
  }

  function fullToShortNs(ns) {
    if (ns === HTML_NS || ns === 'html') return 'html';
    if (ns === SVG_NS || ns === 'svg') return 'svg';
    if (ns === MATHML_NS || ns === 'mathml') return 'mathml';
    return 'html';
  }

  function normalizeNodeType(raw) {
    if (typeof raw === 'number') return raw;
    switch (raw) {
      case 'element': return 1;
      case 'attribute': return 2;
      case 'text': return 3;
      case 'comment': return 8;
      case 'document': return 9;
      case 'doctype': return 10;
      case 'fragment': return 11;
      default: return 0;
    }
  }

  function requireNodeId(obj) {
    const nid = id(obj);
    if (nid === null) throw new TypeError('Illegal invocation');
    return nid;
  }

  function getMeta(node) {
    let m = nodeMeta.get(node);
    if (!m) {
      m = {};
      nodeMeta.set(node, m);
    }
    return m;
  }

  function getMainDoc() {
    return win.document || wrap(0);
  }

  // Geometry types: DOMRectReadOnly, DOMRect, DOMRectList
  const rectState = new WeakMap();

  class DOMRectReadOnly {
    constructor(x = 0, y = 0, width = 0, height = 0) {
      rectState.set(this, {
        x: Number(x),
        y: Number(y),
        width: Number(width),
        height: Number(height),
      });
    }
    static fromRect(other = {}) {
      return new DOMRectReadOnly(other.x ?? 0, other.y ?? 0, other.width ?? 0, other.height ?? 0);
    }
    get x() { return rectState.get(this).x; }
    get y() { return rectState.get(this).y; }
    get width() { return rectState.get(this).width; }
    get height() { return rectState.get(this).height; }
    get top() { const s = rectState.get(this); return Math.min(s.y, s.y + s.height); }
    get right() { const s = rectState.get(this); return Math.max(s.x, s.x + s.width); }
    get bottom() { const s = rectState.get(this); return Math.max(s.y, s.y + s.height); }
    get left() { const s = rectState.get(this); return Math.min(s.x, s.x + s.width); }
    toJSON() {
      return {
        x: this.x, y: this.y, width: this.width, height: this.height,
        top: this.top, right: this.right, bottom: this.bottom, left: this.left,
      };
    }
  }
  define('DOMRectReadOnly', DOMRectReadOnly);

  class DOMRect extends DOMRectReadOnly {
    static fromRect(other = {}) {
      return new DOMRect(other.x ?? 0, other.y ?? 0, other.width ?? 0, other.height ?? 0);
    }
    get x() { return super.x; }
    set x(v) { rectState.get(this).x = Number(v); }
    get y() { return super.y; }
    set y(v) { rectState.get(this).y = Number(v); }
    get width() { return super.width; }
    set width(v) { rectState.get(this).width = Number(v); }
    get height() { return super.height; }
    set height(v) { rectState.get(this).height = Number(v); }
  }
  define('DOMRect', DOMRect);

  class DOMRectList {
    constructor(token, rects) {
      if (token !== internalToken) throw new TypeError('Illegal constructor');
      this._rects = rects || [];
      return new Proxy(this, {
        get(target, prop, receiver) {
          if (typeof prop === 'string') {
            const idx = Number(prop);
            if (Number.isInteger(idx) && idx >= 0 && String(idx) === prop) {
              return target._rects[idx];
            }
          }
          const v = Reflect.get(target, prop, receiver);
          return typeof v === 'function' ? v.bind(target) : v;
        },
        has(target, prop) {
          if (typeof prop === 'string') {
            const idx = Number(prop);
            if (Number.isInteger(idx) && idx >= 0 && String(idx) === prop) {
              return idx < target._rects.length;
            }
          }
          return Reflect.has(target, prop);
        },
        ownKeys(target) {
          const keys = [];
          for (let i = 0; i < target._rects.length; i++) keys.push(String(i));
          return keys;
        },
        getOwnPropertyDescriptor(target, prop) {
          if (typeof prop === 'string') {
            const idx = Number(prop);
            if (Number.isInteger(idx) && idx >= 0 && idx < target._rects.length && String(idx) === prop) {
              return { value: target._rects[idx], writable: false, enumerable: true, configurable: true };
            }
          }
          return undefined;
        },
      });
    }
    get length() { return this._rects.length; }
    item(i) {
      const idx = i >>> 0;
      return idx < this._rects.length ? this._rects[idx] : null;
    }
    [Symbol.iterator]() { return this._rects[Symbol.iterator](); }
  }
  define('DOMRectList', DOMRectList);

  // NodeList (live or static) & HTMLCollection (live)
  const listGetter = new WeakMap();

  function isArrayIndex(prop) {
    if (typeof prop !== 'string' || prop.length === 0) return -1;
    const c0 = prop.charCodeAt(0);
    if (c0 < 48 || c0 > 57) return -1;
    if (c0 === 48 && prop.length > 1) return -1;
    const idx = Number(prop);
    return Number.isInteger(idx) && idx >= 0 && idx < 0xffffffff && String(idx) === prop ? idx : -1;
  }

  function cachedByDocVer(getItems) {
    let cachedVer = -1;
    let cached = null;
    return () => {
      if (dirtyDocStreams === 0 && typeof __anvil !== 'undefined' && typeof __anvil._doc_ver === 'function') {
        const ver = __anvil._doc_ver();
        if (ver === cachedVer && cached !== null) return cached;
        cached = getItems();
        cachedVer = ver;
        return cached;
      }
      cached = getItems();
      cachedVer = -1;
      return cached;
    };
  }

  function createIndexedProxy(proto, getItems, namedLookup) {
    const target = Object.create(proto);
    listGetter.set(target, getItems);
    // A supported index is read-only. Named properties are visible only
    // while no own property or prototype member shadows them.
    function named(prop) {
      if (!namedLookup || typeof prop !== 'string' || !prop || prop in target) return null;
      return namedLookup(getItems(), prop);
    }
    const proxy = new Proxy(target, {
      get(t, prop, receiver) {
        const idx = isArrayIndex(prop);
        if (idx !== -1) return getItems()[idx];
        if (prop in t) return Reflect.get(t, prop, receiver);
        return named(prop) ?? undefined;
      },
      has(t, prop) {
        const idx = isArrayIndex(prop);
        return idx !== -1 ? idx < getItems().length : (prop in t || named(prop) != null);
      },
      defineProperty(t, prop, desc) {
        if (isArrayIndex(prop) !== -1 || named(prop) != null) return false;
        return Reflect.defineProperty(t, prop, desc);
      },
      deleteProperty(t, prop) {
        const idx = isArrayIndex(prop);
        if (idx !== -1) return idx >= getItems().length;
        if (named(prop) != null) return false;
        return Reflect.deleteProperty(t, prop);
      },
      preventExtensions() { return false; },
      ownKeys(t) {
        const items = getItems();
        const keys = new Set();
        for (let i = 0; i < items.length; i++) keys.add(String(i));
        if (namedLookup) {
          for (const el of items) {
            if (!el || el.nodeType !== 1) continue;
            const key = el.getAttribute('id');
            if (key && !(key in t) && isArrayIndex(key) === -1) keys.add(key);
            if (el.namespaceURI === HTML_NS) {
              const nm = el.getAttribute('name');
              if (nm && !(nm in t) && isArrayIndex(nm) === -1) keys.add(nm);
            }
          }
        }
        for (const key of Reflect.ownKeys(t)) keys.add(key);
        return [...keys];
      },
      getOwnPropertyDescriptor(t, prop) {
        const idx = isArrayIndex(prop);
        if (idx !== -1) {
          const items = getItems();
          return idx >= items.length ? undefined :
            { value: items[idx], writable: false, enumerable: true, configurable: true };
        }
        const found = named(prop);
        if (found != null) return { value: found, writable: false, enumerable: false, configurable: true };
        return Reflect.getOwnPropertyDescriptor(t, prop);
      },
    });
    listGetter.set(proxy, getItems);
    return proxy;
  }

  class NodeList {
    constructor() { throw new TypeError('Illegal constructor'); }
    get length() {
      const fn = listGetter.get(this);
      if (!fn) throw new TypeError('Illegal invocation');
      return fn().length;
    }
    item(index) {
      const fn = listGetter.get(this);
      if (!fn) throw new TypeError('Illegal invocation');
      const items = fn();
      const i = index >>> 0;
      return i < items.length ? items[i] : null;
    }
    forEach(cb, thisArg) {
      const fn = listGetter.get(this);
      if (!fn) throw new TypeError('Illegal invocation');
      const items = fn().slice();
      for (let i = 0; i < items.length; i++) {
        cb.call(thisArg, items[i], i, this);
      }
    }
    *entries() {
      const fn = listGetter.get(this);
      if (!fn) throw new TypeError('Illegal invocation');
      const items = fn().slice();
      for (let i = 0; i < items.length; i++) yield [i, items[i]];
    }
    *keys() {
      const fn = listGetter.get(this);
      if (!fn) throw new TypeError('Illegal invocation');
      const len = fn().length;
      for (let i = 0; i < len; i++) yield i;
    }
    *values() {
      const fn = listGetter.get(this);
      if (!fn) throw new TypeError('Illegal invocation');
      const items = fn().slice();
      for (let i = 0; i < items.length; i++) yield items[i];
    }
    [Symbol.iterator]() { return this.values(); }
  }
  define('NodeList', NodeList);

  function createStaticNodeList(items) {
    const arr = items.slice();
    return createIndexedProxy(NodeList.prototype, () => arr, null);
  }

  function createLiveNodeList(getItems) {
    return createIndexedProxy(NodeList.prototype, cachedByDocVer(getItems), null);
  }

  function findNamedInCollection(items, name) {
    if (!name) return null;
    for (let i = 0; i < items.length; i++) {
      const el = items[i];
      if (!el || el.nodeType !== 1) continue;
      if (el.getAttribute('id') === name ||
          (el.namespaceURI === HTML_NS && el.getAttribute('name') === name)) return el;
    }
    return null;
  }

  class HTMLCollection {
    constructor() { throw new TypeError('Illegal constructor'); }
    get length() {
      const fn = listGetter.get(this);
      if (!fn) throw new TypeError('Illegal invocation');
      return fn().length;
    }
    item(index) {
      const fn = listGetter.get(this);
      if (!fn) throw new TypeError('Illegal invocation');
      const items = fn();
      const i = index >>> 0;
      return i < items.length ? items[i] : null;
    }
    namedItem(name) {
      const fn = listGetter.get(this);
      if (!fn) throw new TypeError('Illegal invocation');
      return findNamedInCollection(fn(), String(name));
    }
    *[Symbol.iterator]() {
      const fn = listGetter.get(this);
      if (!fn) throw new TypeError('Illegal invocation');
      const items = fn().slice();
      for (let i = 0; i < items.length; i++) yield items[i];
    }
  }
  define('HTMLCollection', HTMLCollection);

  function createLiveHTMLCollection(getItems, proto = HTMLCollection.prototype, namedLookup = findNamedInCollection) {
    return createIndexedProxy(proto, cachedByDocVer(getItems), namedLookup);
  }

  // DOMTokenList (classList, part, relList, etc.)
  const tokenListState = new WeakMap();

  function validateToken(token, ctx) {
    const s = String(token);
    if (s === '') {
      throw new DOMException(
        `Failed to execute '${ctx}' on 'DOMTokenList': The token provided must not be empty.`,
        'SyntaxError'
      );
    }
    if (/[\t\n\f\r ]/.test(s)) {
      throw new DOMException(
        `Failed to execute '${ctx}' on 'DOMTokenList': The token provided ('${s}') contains HTML space characters, which are not valid in tokens.`,
        'InvalidCharacterError'
      );
    }
    return s;
  }

  function readTokens(state) {
    const raw = state.el.getAttribute(state.attr);
    if (!raw) return [];
    const parts = raw.trim().split(/[\t\n\f\r ]+/);
    const out = [];
    const seen = new Set();
    for (let i = 0; i < parts.length; i++) {
      if (parts[i] && !seen.has(parts[i])) {
        seen.add(parts[i]);
        out.push(parts[i]);
      }
    }
    return out;
  }

  function writeTokens(state, tokens) {
    state.el.setAttribute(state.attr, tokens.join(' '));
  }

  class DOMTokenList {
    constructor() { throw new TypeError('Illegal constructor'); }
    get length() { return readTokens(tokenListState.get(this)).length; }
    get value() { return tokenListState.get(this).el.getAttribute(tokenListState.get(this).attr) ?? ''; }
    set value(v) {
      const s = tokenListState.get(this);
      s.el.setAttribute(s.attr, String(v));
    }
    item(i) {
      const tokens = readTokens(tokenListState.get(this));
      const idx = i >>> 0;
      return idx < tokens.length ? tokens[idx] : null;
    }
    contains(token) {
      return readTokens(tokenListState.get(this)).includes(String(token));
    }
    add(...tokens) {
      const s = tokenListState.get(this);
      const list = readTokens(s);
      for (let i = 0; i < tokens.length; i++) {
        const t = validateToken(tokens[i], 'add');
        if (!list.includes(t)) list.push(t);
      }
      writeTokens(s, list);
    }
    remove(...tokens) {
      const s = tokenListState.get(this);
      const toRemove = new Set();
      for (let i = 0; i < tokens.length; i++) {
        toRemove.add(validateToken(tokens[i], 'remove'));
      }
      const list = readTokens(s).filter((t) => !toRemove.has(t));
      writeTokens(s, list);
    }
    toggle(token, force) {
      const s = tokenListState.get(this);
      const t = validateToken(token, 'toggle');
      const list = readTokens(s);
      const has = list.includes(t);
      if (force !== undefined) {
        if (force) {
          if (!has) { list.push(t); writeTokens(s, list); }
          return true;
        } else {
          if (has) writeTokens(s, list.filter((x) => x !== t));
          return false;
        }
      }
      if (has) {
        writeTokens(s, list.filter((x) => x !== t));
        return false;
      }
      list.push(t);
      writeTokens(s, list);
      return true;
    }
    replace(oldToken, newToken) {
      const s = tokenListState.get(this);
      const o = validateToken(oldToken, 'replace');
      const n = validateToken(newToken, 'replace');
      const list = readTokens(s);
      const idx = list.indexOf(o);
      if (idx === -1) return false;
      const out = [];
      const seen = new Set();
      for (let i = 0; i < list.length; i++) {
        const val = i === idx ? n : list[i];
        if (!seen.has(val)) { seen.add(val); out.push(val); }
      }
      writeTokens(s, out);
      return true;
    }
    supports(token) {
      const s = tokenListState.get(this);
      if (!s.supported) {
        throw new TypeError("Failed to execute 'supports' on 'DOMTokenList': DOMTokenList has no supported tokens.");
      }
      return s.supported.has(String(token).toLowerCase());
    }
    toString() { return this.value; }
  }
  for (const name of ['forEach', 'keys', 'values', 'entries', Symbol.iterator]) {
    Object.defineProperty(DOMTokenList.prototype, name, {
      value: Array.prototype[name], writable:true, configurable:true, enumerable:typeof name === 'string'
    });
  }
  define('DOMTokenList', DOMTokenList);

  function createDOMTokenList(el, attr, supported = null) {
    const target = Object.create(DOMTokenList.prototype);
    const state = { el, attr, supported };
    tokenListState.set(target, state);
    const proxy = new Proxy(target, {
      get(t, prop, receiver) {
        if (typeof prop === 'string') {
          const idx = Number(prop);
          if (Number.isInteger(idx) && idx >= 0 && String(idx) === prop) {
            const list = readTokens(state);
            return idx < list.length ? list[idx] : undefined;
          }
        }
        return Reflect.get(t, prop, receiver);
      },
      has(t, prop) {
        const idx = isArrayIndex(prop);
        return idx === -1 ? Reflect.has(t, prop) : idx < readTokens(state).length;
      },
      ownKeys(t) {
        const list = readTokens(state);
        return [...new Set([...list.map((_, i) => String(i)), ...Reflect.ownKeys(t)])];
      },
      getOwnPropertyDescriptor(t, prop) {
        if (typeof prop === 'string') {
          const idx = Number(prop);
          if (Number.isInteger(idx) && idx >= 0 && String(idx) === prop) {
            const list = readTokens(state);
            if (idx < list.length) {
              return { value: list[idx], writable: false, enumerable: true, configurable: true };
            }
          }
        }
        return Reflect.getOwnPropertyDescriptor(t, prop);
      },
    });
    tokenListState.set(proxy, state);
    return proxy;
  }

  // DOMStringMap (dataset)
  function camelToDataAttr(prop) {
    if (/-[a-z]/.test(prop)) {
      throw new DOMException(
        `Failed to set a named property '${prop}' on 'DOMStringMap': '${prop}' is not a valid property name.`,
        'SyntaxError'
      );
    }
    return 'data-' + prop.replace(/[A-Z]/g, (ch) => '-' + ch.toLowerCase());
  }

  function dataAttrToCamel(attrName) {
    return attrName.slice(5).replace(/-([a-z])/g, (_, ch) => ch.toUpperCase());
  }

  class DOMStringMap {
    constructor() { throw new TypeError('Illegal constructor'); }
  }
  define('DOMStringMap', DOMStringMap);

  function createDOMStringMap(el) {
    const target = Object.create(DOMStringMap.prototype);
    function getDataPairs() {
      const nid = id(el);
      if (nid === null) return [];
      const raw = __anvil.attrs(nid) || [];
      const out = [];
      for (let i = 0; i < raw.length; i++) {
        const name = raw[i][0];
        if (name.startsWith('data-')) {
          out.push([dataAttrToCamel(name), raw[i][1]]);
        }
      }
      return out;
    }
    return new Proxy(target, {
      get(t, prop, receiver) {
        if (typeof prop !== 'string' || prop in DOMStringMap.prototype) {
          return Reflect.get(t, prop, receiver);
        }
        if (/-[a-z]/.test(prop)) return undefined;
        const val = el.getAttribute(camelToDataAttr(prop));
        return val === null ? undefined : val;
      },
      set(t, prop, val) {
        if (typeof prop !== 'string') return Reflect.set(t, prop, val);
        const attr = camelToDataAttr(prop);
        el.setAttribute(attr, String(val));
        return true;
      },
      deleteProperty(t, prop) {
        if (typeof prop !== 'string') return Reflect.deleteProperty(t, prop);
        if (!/-[a-z]/.test(prop)) {
          el.removeAttribute(camelToDataAttr(prop));
        }
        return true;
      },
      has(t, prop) {
        if (typeof prop !== 'string') return Reflect.has(t, prop);
        if (/-[a-z]/.test(prop)) return false;
        return el.hasAttribute(camelToDataAttr(prop));
      },
      ownKeys() {
        return getDataPairs().map((p) => p[0]);
      },
      getOwnPropertyDescriptor(t, prop) {
        if (typeof prop !== 'string' || /-[a-z]/.test(prop)) return undefined;
        const val = el.getAttribute(camelToDataAttr(prop));
        if (val === null) return undefined;
        return { value: val, writable: true, enumerable: true, configurable: true };
      },
    });
  }

  // Fallback inline CSSStyleDeclaration (used if cssom.js hasn't hooked I.styleFor or overridden Element.prototype.style)
  function parseInlineStyle(cssText) {
    const entries = new Map(); // prop -> { value, priority }
    if (!cssText) return entries;
    const decls = String(cssText).split(';');
    for (let i = 0; i < decls.length; i++) {
      const d = decls[i].trim();
      if (!d) continue;
      const colon = d.indexOf(':');
      if (colon <= 0) continue;
      const rawName = d.slice(0, colon).trim();
      const name = rawName.startsWith('--') ? rawName : rawName.toLowerCase();
      let val = d.slice(colon + 1).trim();
      let priority = '';
      if (/!\s*important$/i.test(val)) {
        priority = 'important';
        val = val.replace(/!\s*important$/i, '').trim();
      }
      if (val !== '') entries.set(name, { value: val, priority });
    }
    return entries;
  }

  function serializeInlineStyle(entries) {
    const parts = [];
    for (const [k, { value, priority }] of entries) {
      parts.push(priority ? `${k}: ${value} !${priority};` : `${k}: ${value};`);
    }
    return parts.join(' ');
  }

  function jsPropToCss(prop) {
    if (prop === 'cssFloat') return 'float';
    if (prop.startsWith('--')) return prop;
    if (/^(webkit|moz|ms|o)[A-Z]/.test(prop)) {
      return '-' + prop.replace(/[A-Z]/g, (m) => '-' + m.toLowerCase());
    }
    return prop.replace(/[A-Z]/g, (m) => '-' + m.toLowerCase());
  }

  function createFallbackStyle(el) {
    const proto = {
      get cssText() {
        return serializeInlineStyle(parseInlineStyle(el.getAttribute('style') || ''));
      },
      set cssText(v) {
        const s = String(v ?? '').trim();
        if (!s) el.removeAttribute('style');
        else el.setAttribute('style', serializeInlineStyle(parseInlineStyle(s)));
      },
      get length() {
        return parseInlineStyle(el.getAttribute('style') || '').size;
      },
      item(i) {
        const keys = Array.from(parseInlineStyle(el.getAttribute('style') || '').keys());
        return keys[i >>> 0] || '';
      },
      getPropertyValue(prop) {
        const p = String(prop);
        const key = p.startsWith('--') ? p : p.toLowerCase();
        const entry = parseInlineStyle(el.getAttribute('style') || '').get(key);
        return entry ? entry.value : '';
      },
      getPropertyPriority(prop) {
        const p = String(prop);
        const key = p.startsWith('--') ? p : p.toLowerCase();
        const entry = parseInlineStyle(el.getAttribute('style') || '').get(key);
        return entry ? entry.priority : '';
      },
      setProperty(prop, value, priority = '') {
        const p = String(prop);
        const key = p.startsWith('--') ? p : p.toLowerCase();
        const entries = parseInlineStyle(el.getAttribute('style') || '');
        const strVal = value === null || value === undefined ? '' : String(value).trim();
        if (strVal === '') {
          entries.delete(key);
        } else {
          const prio = String(priority || '').toLowerCase() === 'important' ? 'important' : '';
          entries.set(key, { value: strVal, priority: prio });
        }
        const out = serializeInlineStyle(entries);
        if (out) el.setAttribute('style', out);
        else el.removeAttribute('style');
      },
      removeProperty(prop) {
        const p = String(prop);
        const key = p.startsWith('--') ? p : p.toLowerCase();
        const entries = parseInlineStyle(el.getAttribute('style') || '');
        const prev = entries.get(key);
        if (!prev) return '';
        entries.delete(key);
        const out = serializeInlineStyle(entries);
        if (out) el.setAttribute('style', out);
        else el.removeAttribute('style');
        return prev.value;
      },
      *[Symbol.iterator]() {
        const keys = Array.from(parseInlineStyle(el.getAttribute('style') || '').keys());
        for (let i = 0; i < keys.length; i++) yield keys[i];
      },
    };
    const obj = Object.create(proto);
    return new Proxy(obj, {
      get(t, prop, receiver) {
        if (typeof prop === 'symbol' || prop in proto) {
          const v = Reflect.get(t, prop, receiver);
          return typeof v === 'function' ? v.bind(t) : v;
        }
        if (typeof prop === 'string') {
          const idx = Number(prop);
          if (Number.isInteger(idx) && idx >= 0 && String(idx) === prop) {
            return proto.item(idx);
          }
          return proto.getPropertyValue(jsPropToCss(prop));
        }
        return undefined;
      },
      set(t, prop, val) {
        if (prop === 'cssText') {
          proto.cssText = val;
          return true;
        }
        if (typeof prop === 'string') {
          const cssProp = jsPropToCss(prop);
          const s = val === null || val === undefined ? '' : String(val);
          let prio = '';
          let clean = s;
          if (/!\s*important$/i.test(clean)) {
            prio = 'important';
            clean = clean.replace(/!\s*important$/i, '').trim();
          }
          proto.setProperty(cssProp, clean, prio);
          return true;
        }
        return Reflect.set(t, prop, val);
      },
      ownKeys() {
        const entries = parseInlineStyle(el.getAttribute('style') || '');
        const keys = [];
        let i = 0;
        for (const k of entries.keys()) keys.push(String(i++));
        return keys;
      },
    });
  }

  function getStyleForElement(el) {
    if (typeof I.createStyleDeclaration === 'function') return I.createStyleDeclaration(el);
    if (typeof I.styleFor === 'function') return I.styleFor(el);
    let s = styleCache.get(el);
    if (!s) {
      s = createFallbackStyle(el);
      styleCache.set(el, s);
    }
    return s;
  }

  // MutationObserver subsystem
  const activeObservers = new Set();
  const observerState = new WeakMap();
  let mutationMicrotaskQueued = false;
  let observerSeq = 0;

  class MutationRecord {
    constructor(token, init) {
      if (token !== internalToken) throw new TypeError('Illegal constructor');
      Object.defineProperties(this, {
        type: { value: init.type, enumerable: true },
        target: { value: init.target, enumerable: true },
        addedNodes: { value: createStaticNodeList(init.addedNodes || []), enumerable: true },
        removedNodes: { value: createStaticNodeList(init.removedNodes || []), enumerable: true },
        previousSibling: { value: init.previousSibling ?? null, enumerable: true },
        nextSibling: { value: init.nextSibling ?? null, enumerable: true },
        attributeName: { value: init.attributeName ?? null, enumerable: true },
        attributeNamespace: { value: init.attributeNamespace ?? null, enumerable: true },
        oldValue: { value: init.oldValue ?? null, enumerable: true },
      });
    }
  }
  define('MutationRecord', MutationRecord);

  function collectAncestorChain(node) {
    const chain = [];
    let cur = node;
    let guard = 0;
    while (cur && guard++ < 10000) {
      chain.push(cur);
      cur = cur.parentNode;
    }
    return chain;
  }

  function drainNativeMutations() {
    if (activeObservers.size === 0) return;
    if (typeof __anvil === 'undefined' || typeof __anvil.take_mutations !== 'function') return;
    const raw = __anvil.take_mutations();
    if (!raw || raw.length === 0) return;

    const ordered = Array.from(activeObservers).sort(
      (a, b) => observerState.get(a).seq - observerState.get(b).seq
    );
    let anySubtree = false;
    for (let j = 0; j < ordered.length && !anySubtree; j++) {
      for (const reg of observerState.get(ordered[j]).targets.values()) {
        if (reg.subtree) { anySubtree = true; break; }
      }
    }

    for (let i = 0; i < raw.length; i++) {
      const m = raw[i];
      const target = wrap(m.target);
      if (!target) continue;
      const type = String(m.type);
      const addedNodes = Array.isArray(m.added) ? m.added.map(wrap).filter(Boolean) : [];
      const removedNodes = Array.isArray(m.removed) ? m.removed.map(wrap).filter(Boolean) : [];
      const previousSibling = m.prev != null ? wrap(m.prev) : null;
      const nextSibling = m.next != null ? wrap(m.next) : null;
      const attributeName = m.name != null ? String(m.name) : null;
      const rawOld = m.old !== undefined && m.old !== null ? String(m.old) : null;

      const ancestors = anySubtree ? collectAncestorChain(target) : [target];

      for (let j = 0; j < ordered.length; j++) {
        const obs = ordered[j];
        const st = observerState.get(obs);
        let matched = false;
        let wantsOld = false;

        for (let k = 0; k < ancestors.length; k++) {
          const reg = st.targets.get(ancestors[k]);
          if (!reg) continue;
          const isDirect = k === 0;
          if (!isDirect && !reg.subtree) continue;

          if (type === 'childList' && reg.childList) {
            matched = true;
          } else if (type === 'attributes' && reg.attributes) {
            if (!reg.attributeFilter || (attributeName !== null && reg.attributeFilter.has(attributeName))) {
              matched = true;
              if (reg.attributeOldValue) wantsOld = true;
            }
          } else if (type === 'characterData' && reg.characterData) {
            matched = true;
            if (reg.characterDataOldValue) wantsOld = true;
          }
        }

        if (matched) {
          st.records.push(
            new MutationRecord(internalToken, {
              type,
              target,
              addedNodes,
              removedNodes,
              previousSibling,
              nextSibling,
              attributeName: type === 'attributes' ? attributeName : null,
              attributeNamespace: null,
              oldValue: wantsOld ? rawOld : null,
            })
          );
        }
      }
    }
  }

  function deliverMutations() {
    mutationMicrotaskQueued = false;
    drainNativeMutations();
    if (activeObservers.size === 0) return;

    const ordered = Array.from(activeObservers).sort(
      (a, b) => observerState.get(a).seq - observerState.get(b).seq
    );
    for (let i = 0; i < ordered.length; i++) {
      const obs = ordered[i];
      const st = observerState.get(obs);
      if (st.records.length === 0) continue;
      const batch = st.records.splice(0, st.records.length);
      try {
        st.callback.call(obs, batch, obs);
      } catch (e) {
        reportError(e);
      }
    }
  }

  function scheduleMutations() {
    if (activeObservers.size === 0 || mutationMicrotaskQueued) return;
    mutationMicrotaskQueued = true;
    Promise.resolve().then(deliverMutations);
  }

  I.hooks.dispatch.mutations = deliverMutations;

  class MutationObserver {
    constructor(callback) {
      if (typeof callback !== 'function') {
        throw new TypeError("Failed to construct 'MutationObserver': parameter 1 is not of type 'Function'.");
      }
      observerState.set(this, {
        seq: ++observerSeq,
        callback,
        targets: new Map(),
        records: [],
      });
    }

    observe(target, options = {}) {
      if (!(target instanceof Node)) {
        throw new TypeError("Failed to execute 'observe' on 'MutationObserver': parameter 1 is not of type 'Node'.");
      }
      const opts = options && typeof options === 'object' ? options : {};
      let {
        childList = false,
        attributes,
        characterData,
        subtree = false,
        attributeOldValue,
        characterDataOldValue,
        attributeFilter,
      } = opts;

      if ((attributeOldValue !== undefined || attributeFilter !== undefined) && attributes === undefined) {
        attributes = true;
      }
      if (characterDataOldValue !== undefined && characterData === undefined) {
        characterData = true;
      }
      if (!childList && !attributes && !characterData) {
        throw new TypeError(
          "Failed to execute 'observe' on 'MutationObserver': The options object must set at least one of 'attributes', 'characterData', or 'childList' to true."
        );
      }
      if (attributeOldValue && !attributes) {
        throw new TypeError(
          "Failed to execute 'observe' on 'MutationObserver': The options object may only set 'attributeOldValue' to true when 'attributes' is true or not present."
        );
      }
      if (attributeFilter !== undefined && !attributes) {
        throw new TypeError(
          "Failed to execute 'observe' on 'MutationObserver': The options object may only set 'attributeFilter' when 'attributes' is true or not present."
        );
      }
      if (characterDataOldValue && !characterData) {
        throw new TypeError(
          "Failed to execute 'observe' on 'MutationObserver': The options object may only set 'characterDataOldValue' to true when 'characterData' is true or not present."
        );
      }

      const st = observerState.get(this);
      st.targets.set(target, {
        childList: Boolean(childList),
        attributes: Boolean(attributes),
        characterData: Boolean(characterData),
        subtree: Boolean(subtree),
        attributeOldValue: Boolean(attributeOldValue),
        characterDataOldValue: Boolean(characterDataOldValue),
        attributeFilter: attributeFilter !== undefined ? new Set(Array.from(attributeFilter, String)) : null,
      });

      const wasEmpty = activeObservers.size === 0;
      activeObservers.add(this);
      if (wasEmpty && typeof __anvil !== 'undefined' && typeof __anvil.observe_mutations === 'function') {
        __anvil.observe_mutations(true);
      }
    }

    disconnect() {
      const st = observerState.get(this);
      st.targets.clear();
      st.records.length = 0;
      activeObservers.delete(this);
      if (activeObservers.size === 0 && typeof __anvil !== 'undefined' && typeof __anvil.observe_mutations === 'function') {
        __anvil.observe_mutations(false);
      }
    }

    takeRecords() {
      drainNativeMutations();
      const st = observerState.get(this);
      return st.records.splice(0, st.records.length);
    }
  }
  define('MutationObserver', MutationObserver);

  // Shadow DOM Slot Assignment Engine
  const pendingSlotChanges = new Set();
  let slotChangeQueued = false;

  function queueSlotChange(slot) {
    pendingSlotChanges.add(slot);
    if (!slotChangeQueued) {
      slotChangeQueued = true;
      Promise.resolve().then(() => {
        slotChangeQueued = false;
        const slots = Array.from(pendingSlotChanges);
        pendingSlotChanges.clear();
        for (let i = 0; i < slots.length; i++) {
          slots[i].dispatchEvent(new Event('slotchange', { bubbles: true, composed: false }));
        }
      });
    }
  }

  function arraysEqual(a, b) {
    if (a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) {
      if (a[i] !== b[i]) return false;
    }
    return true;
  }

  function findSlotsInTree(root) {
    const out = [];
    const stack = [root];
    while (stack.length > 0) {
      const cur = stack.pop();
      if (cur !== root && cur.nodeType === 1 && cur.localName === 'slot' && cur.namespaceURI === HTML_NS) {
        out.push(cur);
      }
      const nid = id(cur);
      if (nid !== null) {
        const kids = __anvil.children(nid);
        for (let i = kids.length - 1; i >= 0; i--) {
          const w = wrap(kids[i]);
          if (w) stack.push(w);
        }
      }
    }
    return out;
  }

  function updateSlotAssignmentsForHost(host) {
    const sr = hostToShadow.get(host);
    if (!sr) return;
    const sm = shadowMeta.get(sr);
    if (!sm) return;

    const slots = findSlotsInTree(sr);
    const hostChildren = (__anvil.children(id(host)) || []).map(wrap).filter(Boolean);
    const slottables = hostChildren.filter((c) => c.nodeType === 1 || c.nodeType === 3);

    // Clear previous assignments for host slottables
    for (let i = 0; i < slottables.length; i++) {
      assignedSlotMap.set(slottables[i], null);
    }

    const nextBySlot = new Map();
    for (let i = 0; i < slots.length; i++) nextBySlot.set(slots[i], []);

    if (sm.slotAssignment === 'manual') {
      const hostSet = new Set(slottables);
      for (let i = 0; i < slots.length; i++) {
        const slot = slots[i];
        const manual = manualSlotTargets.get(slot);
        if (!manual) continue;
        for (const node of manual) {
          if (hostSet.has(node) && manualNodeToSlot.get(node) === slot) {
            nextBySlot.get(slot).push(node);
            assignedSlotMap.set(node, slot);
          }
        }
      }
    } else {
      // Named slot assignment: first slot with matching name wins
      const firstSlotByName = new Map();
      for (let i = 0; i < slots.length; i++) {
        const name = slots[i].getAttribute('name') || '';
        if (!firstSlotByName.has(name)) firstSlotByName.set(name, slots[i]);
      }
      for (let i = 0; i < slottables.length; i++) {
        const node = slottables[i];
        const slotName = node.nodeType === 1 ? (node.getAttribute('slot') || '') : '';
        const targetSlot = firstSlotByName.get(slotName);
        if (targetSlot) {
          nextBySlot.get(targetSlot).push(node);
          assignedSlotMap.set(node, targetSlot);
        }
      }
    }

    for (let i = 0; i < slots.length; i++) {
      const slot = slots[i];
      const prev = slotAssignedNodes.get(slot) || [];
      const next = nextBySlot.get(slot);
      if (!arraysEqual(prev, next)) {
        slotAssignedNodes.set(slot, next);
        queueSlotChange(slot);
      }
    }
  }

  function updateSlotsIfRelevant(node) {
    if (!node || shadowIds.size === 0) return;
    if (hostToShadow.has(node)) {
      updateSlotAssignmentsForHost(node);
    }
    const parent = node.parentNode;
    if (parent && hostToShadow.has(parent)) {
      updateSlotAssignmentsForHost(parent);
    }
    const root = typeof node.getRootNode === 'function' ? node.getRootNode() : null;
    if (root && shadowMeta.has(root)) {
      updateSlotAssignmentsForHost(shadowMeta.get(root).host);
    }
  }

  function getAssignedNodes(slot, flatten = false, seen = new Set()) {
    if (seen.has(slot)) return [];
    seen.add(slot);
    const root = slot.getRootNode();
    if (!shadowMeta.has(root)) return [];
    updateSlotAssignmentsForHost(shadowMeta.get(root).host);
    let assigned = slotAssignedNodes.get(slot) || [];
    if (!flatten) return assigned.slice();
    if (assigned.length === 0) {
      assigned = (__anvil.children(id(slot)) || []).map(wrap).filter(Boolean);
    }
    const out = [];
    for (let i = 0; i < assigned.length; i++) {
      const n = assigned[i];
      if (n.nodeType === 1 && n.localName === 'slot' && n.namespaceURI === HTML_NS) {
        out.push(...getAssignedNodes(n, true, seen));
      } else {
        out.push(n);
      }
    }
    return out;
  }

  function assignManualSlot(slot, nodes) {
    const prevSet = manualSlotTargets.get(slot);
    if (prevSet) {
      for (const n of prevSet) {
        if (manualNodeToSlot.get(n) === slot) manualNodeToSlot.delete(n);
      }
    }
    const set = new Set();
    for (let i = 0; i < nodes.length; i++) {
      const n = nodes[i];
      if (!(n instanceof Element) && !(n instanceof Text)) {
        throw new TypeError("Failed to execute 'assign' on 'HTMLSlotElement': parameter is not an Element or Text.");
      }
      const oldSlot = manualNodeToSlot.get(n);
      if (oldSlot && oldSlot !== slot) {
        const oldSet = manualSlotTargets.get(oldSlot);
        if (oldSet) oldSet.delete(n);
      }
      set.add(n);
      manualNodeToSlot.set(n, slot);
    }
    manualSlotTargets.set(slot, set);
    const root = slot.getRootNode();
    if (shadowMeta.has(root)) {
      updateSlotAssignmentsForHost(shadowMeta.get(root).host);
    }
  }

  // Iterative tree walk helper (non-recursive so deeply nested trees never overflow stack)
  let walkCacheVer = -1;
  let walkCacheRoot = -1;
  let walkCacheShadow = false;
  let walkCacheOut = null;

  function wrapIds(ids) {
    const len = ids.length;
    const out = [];
    for (let i = 0; i < len; i++) {
      const w = wrap(ids[i]);
      if (w) out.push(w);
    }
    return out;
  }

  function walkSubtree(root, includeShadow = false) {
    if (dirtyDocStreams > 0 && root && root.nodeType === 9) flushDocStream(root);
    const inc = Boolean(includeShadow);
    const nid = id(root);
    if (nid !== null && typeof __anvil._walk === 'function') {
      const hasVer = typeof __anvil._doc_ver === 'function';
      if (hasVer) {
        const ver = __anvil._doc_ver();
        if (ver === walkCacheVer && nid === walkCacheRoot && inc === walkCacheShadow && walkCacheOut !== null) {
          return walkCacheOut;
        }
        const out = wrapIds(__anvil._walk(nid, inc));
        walkCacheVer = ver;
        walkCacheRoot = nid;
        walkCacheShadow = inc;
        walkCacheOut = out;
        return out;
      }
      return wrapIds(__anvil._walk(nid, inc));
    }
    const out = [];
    const stack = [root];
    while (stack.length > 0) {
      const cur = stack.pop();
      out.push(cur);
      if (inc && hostToShadow.has(cur)) {
        stack.push(hostToShadow.get(cur));
      }
      const cid = id(cur);
      if (cid !== null) {
        const kids = __anvil.children(cid);
        for (let i = kids.length - 1; i >= 0; i--) {
          const w = wrap(kids[i]);
          if (w) stack.push(w);
        }
      }
    }
    return out;
  }

  function isNodeConnected(node) {
    const startId = id(node);
    if (startId === null) return false;
    if (startId === 0) return true;
    if (shadowIds.size === 0 && typeof __anvil._is_connected === 'function') {
      return !detachedDocIds.has(startId) && Boolean(__anvil._is_connected(startId));
    }
    let cur = node;
    let guard = 0;
    while (cur && guard++ < 10000) {
      if (id(cur) === 0) return true;
      const sm = shadowMeta.get(cur);
      if (sm) {
        cur = sm.host;
      } else {
        const nid = id(cur);
        if (nid === null) return false;
        const pid = __anvil.parent(nid);
        if (pid === null || pid === undefined) return false;
        cur = wrap(pid);
      }
    }
    return false;
  }

  // Node
  class Node extends EventTarget {
    constructor(token, nodeId) {
      if (token !== internalToken) {
        throw new TypeError('Illegal constructor');
      }
      super();
      if (typeof nodeId === 'number') {
        register(nodeId, this);
      }
    }

    get nodeType() {
      const nid = id(this);
      if (nid === null) return 0;
      if (detachedDocIds.has(nid)) return 9;
      return normalizeNodeType(__anvil.node_type(nid));
    }

    get nodeName() {
      const nt = this.nodeType;
      if (nt === 3) return '#text';
      if (nt === 8) return '#comment';
      if (nt === 9) return '#document';
      if (nt === 11) return '#document-fragment';
      return '';
    }

    get nodeValue() { return null; }
    set nodeValue(_v) {}

    get textContent() {
      const nt = this.nodeType;
      if (nt === 9 || nt === 10) return null;
      const v = __anvil.text(requireNodeId(this));
      return v === null || v === undefined ? '' : String(v);
    }
    set textContent(v) {
      const nt = this.nodeType;
      if (nt === 9 || nt === 10) return;
      const nid = requireNodeId(this);
      const s = v === null || v === undefined ? '' : String(v);
      const needCustom = Boolean(I.hasCustomElements);
      const wasConnected = needCustom ? isNodeConnected(this) : false;
      const prevKids = wasConnected ? wrapIds(__anvil.children(nid) || []) : null;
      __anvil.set_text_content(nid, s);
      if (prevKids && typeof I.onTreeDisconnected === 'function') {
        for (let i = 0; i < prevKids.length; i++) I.onTreeDisconnected(prevKids[i]);
      }
      updateSlotsIfRelevant(this);
      scheduleMutations();
    }

    get ownerDocument() {
      if (this.nodeType === 9) return null;
      const m = nodeMeta.get(this);
      return (m && m.ownerDocument) || getMainDoc();
    }

    get parentNode() {
      const nid = id(this);
      if (nid === null) return null;
      if (shadowMeta.has(this)) return null;
      if (detachedDocIds.has(nid)) return null;
      return wrap(__anvil.parent(nid));
    }

    get parentElement() {
      const p = this.parentNode;
      return p && p.nodeType === 1 ? p : null;
    }

    get childNodes() {
      let list = childNodesCache.get(this);
      if (!list) {
        const self = this;
        list = createLiveNodeList(() => {
          if (dirtyDocStreams > 0 && self.nodeType === 9) flushDocStream(self);
          const nid = id(self);
          if (nid === null) return [];
          return (__anvil.children(nid) || []).map(wrap).filter(Boolean);
        });
        childNodesCache.set(this, list);
      }
      return list;
    }

    get firstChild() {
      if (dirtyDocStreams > 0 && this.nodeType === 9) flushDocStream(this);
      const nid = id(this);
      if (nid === null) return null;
      const kids = __anvil.children(nid);
      return kids && kids.length > 0 ? wrap(kids[0]) : null;
    }

    get lastChild() {
      if (dirtyDocStreams > 0 && this.nodeType === 9) flushDocStream(this);
      const nid = id(this);
      if (nid === null) return null;
      const kids = __anvil.children(nid);
      return kids && kids.length > 0 ? wrap(kids[kids.length - 1]) : null;
    }

    get previousSibling() {
      const nid = id(this);
      if (nid === null || shadowMeta.has(this) || detachedDocIds.has(nid)) return null;
      return wrap(__anvil.prev(nid));
    }

    get nextSibling() {
      const nid = id(this);
      if (nid === null || shadowMeta.has(this) || detachedDocIds.has(nid)) return null;
      return wrap(__anvil.next(nid));
    }

    get isConnected() {
      return isNodeConnected(this);
    }

    get baseURI() {
      const doc = this.nodeType === 9 ? this : this.ownerDocument;
      if (doc && doc !== this) return doc.baseURI;
      return (typeof __anvil !== 'undefined' && typeof __anvil.location === 'function' && __anvil.location()) || 'about:blank';
    }

    getRootNode(options = {}) {
      const composed = Boolean(options && options.composed);
      let cur = this;
      let guard = 0;
      while (guard++ < 10000) {
        if (composed && shadowMeta.has(cur)) {
          cur = shadowMeta.get(cur).host;
          continue;
        }
        const p = cur.parentNode;
        if (!p) return cur;
        cur = p;
      }
      return cur;
    }

    hasChildNodes() {
      if (dirtyDocStreams > 0 && this.nodeType === 9) flushDocStream(this);
      const nid = id(this);
      if (nid === null) return false;
      const kids = __anvil.children(nid);
      return Boolean(kids && kids.length > 0);
    }

    insertBefore(node, child) {
      if (dirtyDocStreams > 0 && this.nodeType === 9) flushDocStream(this);
      if (!(node instanceof Node)) {
        throw new TypeError("Failed to execute 'insertBefore' on 'Node': parameter 1 is not of type 'Node'.");
      }
      const ref = child === undefined ? null : child;
      if (ref !== null && !(ref instanceof Node)) {
        throw new TypeError("Failed to execute 'insertBefore' on 'Node': parameter 2 is not of type 'Node'.");
      }

      const parentNt = this.nodeType;
      if (parentNt !== 1 && parentNt !== 9 && parentNt !== 11) {
        throw new DOMException(
          "Failed to execute 'insertBefore' on 'Node': This node type does not support this method.",
          'HierarchyRequestError'
        );
      }

      const nodeNt = node.nodeType;
      if (nodeNt === 9 || nodeNt === 2 || shadowMeta.has(node)) {
        throw new DOMException(
          "Failed to execute 'insertBefore' on 'Node': The new child element cannot be inserted.",
          'HierarchyRequestError'
        );
      }

      if (ref !== null && ref.parentNode !== this) {
        throw new DOMException(
          "Failed to execute 'insertBefore' on 'Node': The node before which the new node is to be inserted is not a child of this node.",
          'NotFoundError'
        );
      }

      if (ref === node) return node;

      const parentId = requireNodeId(this);
      const childId = requireNodeId(node);
      const beforeId = ref === null ? null : requireNodeId(ref);

      // Cycle check (also enforced in Rust, checked here for fragments and exact error type)
      if (node === this || (node.hasChildNodes() && node.contains(this))) {
        throw new DOMException(
          "Failed to execute 'insertBefore' on 'Node': The new child element contains the parent.",
          'HierarchyRequestError'
        );
      }

      // Document child restrictions
      if (parentNt === 9) {
        if (nodeNt === 3 || nodeNt === 4) {
          throw new DOMException("Failed to execute 'insertBefore' on 'Node': Nodes of type '#text' may not be inserted inside nodes of type '#document'.", 'HierarchyRequestError');
        }
        if (nodeNt === 1 && this.documentElement && this.documentElement !== node) {
          throw new DOMException("Failed to execute 'insertBefore' on 'Node': Only one element on document allowed.", 'HierarchyRequestError');
        }
        if (nodeNt === 11) {
          const fragKids = (__anvil.children(childId) || []).map((cid) => normalizeNodeType(__anvil.node_type(cid)));
          const elemCount = fragKids.filter((t) => t === 1).length;
          if (fragKids.includes(3) || elemCount > 1 || (elemCount === 1 && this.documentElement)) {
            throw new DOMException("Failed to execute 'insertBefore' on 'Node': Invalid DocumentFragment insertion into Document.", 'HierarchyRequestError');
          }
        }
      }

      const needCustomLifecycle = Boolean(I.hasCustomElements);
      const needSlotUpdate = shadowIds.size > 0;
      const parentConnected = needCustomLifecycle ? isNodeConnected(this) : false;
      const movingNodes = nodeNt === 11
        ? (__anvil.children(childId) || []).map(wrap).filter(Boolean)
        : [node];
      const oldParents = needSlotUpdate ? movingNodes.map((n) => n.parentNode) : null;
      const wereConnected = needCustomLifecycle ? movingNodes.map((n) => isNodeConnected(n)) : null;

      if (iterators.size) for (const moved of movingNodes) if (moved.parentNode) beforeRemoval(moved);
      const ok = __anvil.insert(parentId, childId, beforeId);
      if (!ok) {
        throw new DOMException(
          "Failed to execute 'insertBefore' on 'Node': The new child element contains the parent.",
          'HierarchyRequestError'
        );
      }

      // Update ownerDocument when inserting into another document
      const targetDoc = parentNt === 9 ? this : this.ownerDocument;
      for (let i = 0; i < movingNodes.length; i++) {
        const mn = movingNodes[i];
        if (targetDoc && mn.ownerDocument !== targetDoc) {
          setSubtreeOwnerDoc(mn, targetDoc);
        }
      }

      if (I.localFrame && targetDoc === win.document) {
        for (const moved of movingNodes) {
          if (moved instanceof win.HTMLIFrameElement) I.localFrame(moved);
          if (moved.nodeType === 1 && (moved.id || moved.localName === 'iframe') && moved.isConnected) I.exposeNamed(moved);
        }
      }
      // Custom element lifecycle callbacks
      if (needCustomLifecycle) {
        for (let i = 0; i < movingNodes.length; i++) {
          const mn = movingNodes[i];
          if (wereConnected[i] && typeof I.onTreeDisconnected === 'function') {
            I.onTreeDisconnected(mn);
          }
          if (parentConnected && typeof I.onTreeConnected === 'function') {
            I.onTreeConnected(mn);
          }
        }
      }
      if (needSlotUpdate) {
        for (let i = 0; i < oldParents.length; i++) {
          if (oldParents[i] && oldParents[i] !== this) {
            updateSlotsIfRelevant(oldParents[i]);
          }
        }
        updateSlotsIfRelevant(this);
      }
      scheduleMutations();
      return node;
    }

    appendChild(node) {
      return this.insertBefore(node, null);
    }

    removeChild(child) {
      if (dirtyDocStreams > 0 && this.nodeType === 9) flushDocStream(this);
      if (!(child instanceof Node)) {
        throw new TypeError("Failed to execute 'removeChild' on 'Node': parameter 1 is not of type 'Node'.");
      }
      if (child.parentNode !== this) {
        throw new DOMException(
          "Failed to execute 'removeChild' on 'Node': The node to be removed is not a child of this node.",
          'NotFoundError'
        );
      }
      const needCustom = Boolean(I.hasCustomElements);
      const wasConnected = needCustom ? isNodeConnected(child) : false;
      if (iterators.size) beforeRemoval(child);
      __anvil.remove(requireNodeId(child));
      if (I.removeLocalFrame && child instanceof win.HTMLIFrameElement) I.removeLocalFrame(child);
      if (wasConnected && typeof I.onTreeDisconnected === 'function') {
        I.onTreeDisconnected(child);
      }
      updateSlotsIfRelevant(this);
      scheduleMutations();
      return child;
    }

    replaceChild(newChild, oldChild) {
      if (dirtyDocStreams > 0 && this.nodeType === 9) flushDocStream(this);
      if (!(newChild instanceof Node)) {
        throw new TypeError("Failed to execute 'replaceChild' on 'Node': parameter 1 is not of type 'Node'.");
      }
      if (!(oldChild instanceof Node)) {
        throw new TypeError("Failed to execute 'replaceChild' on 'Node': parameter 2 is not of type 'Node'.");
      }
      if (oldChild.parentNode !== this) {
        throw new DOMException(
          "Failed to execute 'replaceChild' on 'Node': The node to be replaced is not a child of this node.",
          'NotFoundError'
        );
      }
      if (newChild === this || newChild.contains(this)) {
        throw new DOMException(
          "Failed to execute 'replaceChild' on 'Node': The new child element contains the parent.",
          'HierarchyRequestError'
        );
      }
      if (newChild === oldChild) return oldChild;
      if (this.nodeType === 9 && newChild.nodeType === 1 && oldChild.nodeType === 1) {
        const next = oldChild.nextSibling;
        this.removeChild(oldChild);
        this.insertBefore(newChild, next);
        return oldChild;
      }
      this.insertBefore(newChild, oldChild);
      this.removeChild(oldChild);
      return oldChild;
    }

    moveBefore(node, child) {
      if (!(node instanceof Node)) {
        throw new TypeError("Failed to execute 'moveBefore' on 'Node': parameter 1 is not of type 'Node'.");
      }
      const ref = child === undefined ? null : child;
      if (ref !== null && !(ref instanceof Node)) {
        throw new TypeError("Failed to execute 'moveBefore' on 'Node': parameter 2 is not of type 'Node'.");
      }
      if (ref !== null && ref.parentNode !== this) {
        throw new DOMException("Reference node is not a child of this node.", 'NotFoundError');
      }
      if (node === this || node.contains(this)) {
        throw new DOMException("The new child element contains the parent.", 'HierarchyRequestError');
      }
      const needCustom = Boolean(I.hasCustomElements);
      const needSlot = shadowIds.size > 0;
      const parentConnected = needCustom ? isNodeConnected(this) : false;
      const wasConnected = needCustom ? isNodeConnected(node) : false;
      const oldParent = needSlot ? node.parentNode : null;
      const ok = __anvil.insert(requireNodeId(this), requireNodeId(node), ref ? requireNodeId(ref) : null);
      if (!ok) {
        throw new DOMException("HierarchyRequestError", 'HierarchyRequestError');
      }
      if (needCustom) {
        if (wasConnected && parentConnected && typeof I.onTreeMoved === 'function') {
          I.onTreeMoved(node);
        } else {
          if (wasConnected && typeof I.onTreeDisconnected === 'function') I.onTreeDisconnected(node);
          if (parentConnected && typeof I.onTreeConnected === 'function') I.onTreeConnected(node);
        }
      }
      if (needSlot) {
        if (oldParent && oldParent !== this) updateSlotsIfRelevant(oldParent);
        updateSlotsIfRelevant(this);
      }
      scheduleMutations();
      return node;
    }

    cloneNode(deep = false) {
      if (dirtyDocStreams > 0 && this.nodeType === 9) flushDocStream(this);
      const nid = requireNodeId(this);
      const isDeep = Boolean(deep);
      if (shadowMeta.has(this)) {
        throw new DOMException('ShadowRoot nodes are not clonable.', 'NotSupportedError');
      }
      if (this.nodeType === 9) {
        const srcMeta = getMeta(this);
        const fragId = __anvil.create_fragment();
        const clonedDoc = createDetachedDocument(fragId, srcMeta.contentType || 'text/html', srcMeta.isHtmlDoc !== false);
        if (isDeep) {
          const kids = __anvil.children(nid) || [];
          for (let i = 0; i < kids.length; i++) {
            const w = wrap(kids[i]);
            if (w) clonedDoc.appendChild(w.cloneNode(true));
          }
        }
        return clonedDoc;
      }
      if (this.nodeType === 4) return this.ownerDocument.createCDATASection(this.data);
      if (this.nodeType === 7) return this.ownerDocument.createProcessingInstruction(this.target, this.data);
      const clonedId = __anvil.clone(nid, isDeep);
      const cloned = wrap(clonedId);
      if (!cloned) return null;
      const srcMeta = nodeMeta.get(this);
      if (srcMeta) {
        const cm = getMeta(cloned);
        cm.ownerDocument = srcMeta.ownerDocument;
        if (srcMeta.nsURI) cm.nsURI = srcMeta.nsURI;
        if (srcMeta.prefix) cm.prefix = srcMeta.prefix;
        if (srcMeta.localName) cm.localName = srcMeta.localName;
        if (srcMeta.doctype) cm.doctype = Object.assign({}, srcMeta.doctype);
      }
      if (isDeep && typeof I.afterClone === 'function') {
        I.afterClone(this, cloned);
      }
      return cloned;
    }

    contains(other) {
      if (dirtyDocStreams > 0 && this.nodeType === 9) flushDocStream(this);
      if (other === null || other === undefined) return false;
      if (!(other instanceof Node)) {
        throw new TypeError("Failed to execute 'contains' on 'Node': parameter 1 is not of type 'Node'.");
      }
      if (other === this) return true;
      // Fast-path when no shadow roots exist; otherwise avoid crossing shadow boundaries
      if (shadowIds.size > 0 && this.getRootNode() !== other.getRootNode()) return false;
      const a = id(this);
      const b = id(other);
      if (a === null || b === null) return false;
      return Boolean(__anvil.contains(a, b));
    }

    compareDocumentPosition(other) {
      if (!(other instanceof Node)) {
        throw new TypeError("Failed to execute 'compareDocumentPosition' on 'Node': parameter 1 is not of type 'Node'.");
      }
      if (other === this) return 0;
      const a = id(this);
      const b = id(other);
      if (a === null || b === null) {
        return Node.DOCUMENT_POSITION_DISCONNECTED | Node.DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC | Node.DOCUMENT_POSITION_FOLLOWING;
      }
      if (this.getRootNode() !== other.getRootNode()) {
        return (
          Node.DOCUMENT_POSITION_DISCONNECTED |
          Node.DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC |
          (a < b ? Node.DOCUMENT_POSITION_FOLLOWING : Node.DOCUMENT_POSITION_PRECEDING)
        );
      }
      if (typeof __anvil.position === 'function') {
        return __anvil.position(a, b);
      }
      return comparePositionsInJS(this, other);
    }

    isSameNode(other) {
      return this === other;
    }

    isEqualNode(other) {
      if (other === null || other === undefined) return false;
      if (!(other instanceof Node)) {
        throw new TypeError("Failed to execute 'isEqualNode' on 'Node': parameter 1 is not of type 'Node'.");
      }
      if (this === other) return true;
      return nodesEqualIterative(this, other);
    }

    normalize() {
      if (dirtyDocStreams > 0 && this.nodeType === 9) flushDocStream(this);
      const stack = [this];
      while (stack.length > 0) {
        const cur = stack.pop();
        let child = cur.firstChild;
        while (child) {
          const next = child.nextSibling;
          if (child.nodeType === 3) {
            if (child.data === '') {
              cur.removeChild(child);
            } else {
              let run = next;
              while (run && run.nodeType === 3) {
                const afterRun = run.nextSibling;
                child.appendData(run.data);
                cur.removeChild(run);
                run = afterRun;
              }
              child = run;
              continue;
            }
          } else if (child.nodeType === 1 || child.nodeType === 11) {
            stack.push(child);
          }
          child = next;
        }
      }
    }

    lookupNamespaceURI(prefix) {
      const p = prefix === undefined || prefix === null || prefix === '' ? null : String(prefix);
      let cur = this;
      if (cur.nodeType === 9) cur = cur.documentElement;
      else if (cur.nodeType !== 1) cur = cur.parentElement;
      while (cur && cur.nodeType === 1) {
        if (cur.namespaceURI !== null && cur.prefix === p) return cur.namespaceURI;
        const attrs = __anvil.attrs(id(cur)) || [];
        for (let i = 0; i < attrs.length; i++) {
          const [k, v] = attrs[i];
          if (p === null && k === 'xmlns') return v || null;
          if (p !== null && k === 'xmlns:' + p) return v || null;
        }
        cur = cur.parentElement;
      }
      return null;
    }

    lookupPrefix(namespace) {
      if (!namespace) return null;
      let cur = this;
      if (cur.nodeType === 9) cur = cur.documentElement;
      else if (cur.nodeType !== 1) cur = cur.parentElement;
      while (cur && cur.nodeType === 1) {
        if (cur.namespaceURI === namespace && cur.prefix !== null) return cur.prefix;
        const attrs = __anvil.attrs(id(cur)) || [];
        for (let i = 0; i < attrs.length; i++) {
          const [k, v] = attrs[i];
          if (k.startsWith('xmlns:') && v === namespace) return k.slice(6);
        }
        cur = cur.parentElement;
      }
      return null;
    }

    isDefaultNamespace(namespace) {
      const ns = namespace || null;
      return this.lookupNamespaceURI(null) === ns;
    }
  }

  for (const [k, v] of [
    ['ELEMENT_NODE', 1], ['ATTRIBUTE_NODE', 2], ['TEXT_NODE', 3], ['CDATA_SECTION_NODE', 4],
    ['ENTITY_REFERENCE_NODE', 5], ['ENTITY_NODE', 6], ['PROCESSING_INSTRUCTION_NODE', 7],
    ['COMMENT_NODE', 8], ['DOCUMENT_NODE', 9], ['DOCUMENT_TYPE_NODE', 10],
    ['DOCUMENT_FRAGMENT_NODE', 11], ['NOTATION_NODE', 12],
    ['DOCUMENT_POSITION_DISCONNECTED', 1], ['DOCUMENT_POSITION_PRECEDING', 2],
    ['DOCUMENT_POSITION_FOLLOWING', 4], ['DOCUMENT_POSITION_CONTAINS', 8],
    ['DOCUMENT_POSITION_CONTAINED_BY', 16], ['DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC', 32],
  ]) {
    const desc = { value: v, writable: false, enumerable: true, configurable: false };
    Object.defineProperty(Node, k, desc);
    Object.defineProperty(Node.prototype, k, desc);
  }
  define('Node', Node);

  function setSubtreeOwnerDoc(root, newDoc) {
    const nodes = walkSubtree(root, true);
    for (let i = 0; i < nodes.length; i++) {
      const n = nodes[i];
      const oldDoc = n.ownerDocument;
      if (oldDoc !== newDoc) {
        getMeta(n).ownerDocument = newDoc;
        if (typeof I.onNodeAdopted === 'function') {
          I.onNodeAdopted(n, oldDoc, newDoc);
        }
      }
    }
  }

  function comparePositionsInJS(a, b) {
    if (a === b) return 0;
    const chainA = [];
    for (let c = a; c; c = c.parentNode) chainA.push(c);
    const chainB = [];
    for (let c = b; c; c = c.parentNode) chainB.push(c);
    if (chainA[chainA.length - 1] !== chainB[chainB.length - 1]) {
      const ia = id(a) ?? 0;
      const ib = id(b) ?? 0;
      return (
        Node.DOCUMENT_POSITION_DISCONNECTED |
        Node.DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC |
        (ia < ib ? Node.DOCUMENT_POSITION_FOLLOWING : Node.DOCUMENT_POSITION_PRECEDING)
      );
    }
    let i = chainA.length - 1;
    let j = chainB.length - 1;
    while (i >= 0 && j >= 0 && chainA[i] === chainB[j]) { i--; j--; }
    if (i < 0) return Node.DOCUMENT_POSITION_CONTAINED_BY | Node.DOCUMENT_POSITION_FOLLOWING;
    if (j < 0) return Node.DOCUMENT_POSITION_CONTAINS | Node.DOCUMENT_POSITION_PRECEDING;
    const common = chainA[i + 1];
    const kids = __anvil.children(id(common)) || [];
    const posA = kids.indexOf(id(chainA[i]));
    const posB = kids.indexOf(id(chainB[j]));
    return posA < posB ? Node.DOCUMENT_POSITION_FOLLOWING : Node.DOCUMENT_POSITION_PRECEDING;
  }

  function nodesEqualIterative(a, b) {
    const stack = [[a, b]];
    while (stack.length > 0) {
      const [x, y] = stack.pop();
      if (x.nodeType !== y.nodeType) return false;
      const nt = x.nodeType;
      if (nt === 1) {
        if (x.namespaceURI !== y.namespaceURI || x.prefix !== y.prefix || x.localName !== y.localName) {
          return false;
        }
        const ax = __anvil.attrs(id(x)) || [];
        const ay = __anvil.attrs(id(y)) || [];
        if (ax.length !== ay.length) return false;
        const mapY = new Map(ay);
        for (let i = 0; i < ax.length; i++) {
          if (!mapY.has(ax[i][0]) || mapY.get(ax[i][0]) !== ax[i][1]) return false;
        }
      } else if (nt === 3 || nt === 8) {
        if (x.data !== y.data) return false;
      } else if (nt === 10) {
        if (x.name !== y.name || x.publicId !== y.publicId || x.systemId !== y.systemId) return false;
      }
      const kx = __anvil.children(id(x)) || [];
      const ky = __anvil.children(id(y)) || [];
      if (kx.length !== ky.length) return false;
      for (let i = kx.length - 1; i >= 0; i--) {
        stack.push([wrap(kx[i]), wrap(ky[i])]);
      }
    }
    return true;
  }

  // Mixin helpers: ChildNode, ParentNode, NonDocumentTypeChildNode
  function nodesToFragment(doc, args) {
    if (args.length === 1) {
      const item = args[0];
      return item instanceof Node ? item : doc.createTextNode(String(item));
    }
    const frag = doc.createDocumentFragment();
    for (let i = 0; i < args.length; i++) {
      const item = args[i];
      frag.appendChild(item instanceof Node ? item : doc.createTextNode(String(item)));
    }
    return frag;
  }

  function installChildNodeMixin(proto) {
    Object.defineProperties(proto, {
      before: {
        value: function before(...nodes) {
          const parent = this.parentNode;
          if (!parent) return;
          const nodeSet = new Set(nodes.filter((n) => n instanceof Node));
          let viablePrev = this.previousSibling;
          while (viablePrev && nodeSet.has(viablePrev)) viablePrev = viablePrev.previousSibling;
          const frag = nodesToFragment(this.ownerDocument || getMainDoc(), nodes);
          const ref = viablePrev ? viablePrev.nextSibling : parent.firstChild;
          parent.insertBefore(frag, ref);
        },
        writable: true, enumerable: true, configurable: true,
      },
      after: {
        value: function after(...nodes) {
          const parent = this.parentNode;
          if (!parent) return;
          const nodeSet = new Set(nodes.filter((n) => n instanceof Node));
          let viableNext = this.nextSibling;
          while (viableNext && nodeSet.has(viableNext)) viableNext = viableNext.nextSibling;
          const frag = nodesToFragment(this.ownerDocument || getMainDoc(), nodes);
          parent.insertBefore(frag, viableNext);
        },
        writable: true, enumerable: true, configurable: true,
      },
      replaceWith: {
        value: function replaceWith(...nodes) {
          const parent = this.parentNode;
          if (!parent) return;
          const nodeSet = new Set(nodes.filter((n) => n instanceof Node));
          let viableNext = this.nextSibling;
          while (viableNext && nodeSet.has(viableNext)) viableNext = viableNext.nextSibling;
          const frag = nodesToFragment(this.ownerDocument || getMainDoc(), nodes);
          if (this.parentNode === parent) {
            parent.replaceChild(frag, this);
          } else {
            parent.insertBefore(frag, viableNext);
          }
        },
        writable: true, enumerable: true, configurable: true,
      },
      remove: {
        value: function remove() {
          const parent = this.parentNode;
          if (parent) parent.removeChild(this);
        },
        writable: true, enumerable: true, configurable: true,
      },
    });
  }

  function installNonDocumentTypeChildNodeMixin(proto) {
    Object.defineProperties(proto, {
      previousElementSibling: {
        get() {
          const nid = id(this);
          if (nid !== null && !shadowMeta.has(this) && !detachedDocIds.has(nid) && typeof __anvil._prev_elem_sib === 'function') {
            return wrap(__anvil._prev_elem_sib(nid));
          }
          let cur = this.previousSibling;
          while (cur) {
            if (cur.nodeType === 1) return cur;
            cur = cur.previousSibling;
          }
          return null;
        },
        enumerable: true, configurable: true,
      },
      nextElementSibling: {
        get() {
          const nid = id(this);
          if (nid !== null && !shadowMeta.has(this) && !detachedDocIds.has(nid) && typeof __anvil._next_elem_sib === 'function') {
            return wrap(__anvil._next_elem_sib(nid));
          }
          let cur = this.nextSibling;
          while (cur) {
            if (cur.nodeType === 1) return cur;
            cur = cur.nextSibling;
          }
          return null;
        },
        enumerable: true, configurable: true,
      },
    });
  }

  const STANDARD_NEVER_MATCH_PSEUDO_RE = /unknown pseudo-class ':(popover-open|modal|fullscreen|autofill|-webkit-autofill|picture-in-picture)'/i;

  function isStandardNeverMatchPseudoError(sel, err) {
    if (!err || typeof err.message !== 'string') return false;
    return !sel.includes(':not(') && STANDARD_NEVER_MATCH_PSEUDO_RE.test(err.message);
  }

  function querySelectorImpl(node, selector) {
    if (dirtyDocStreams > 0 && node.nodeType === 9) flushDocStream(node);
    const sel = String(selector);
    if (sel.trim() === ':popover-open') return null;
    try {
      const nid = __anvil.query_one(requireNodeId(node), sel);
      return wrap(nid);
    } catch (e) {
      if (isStandardNeverMatchPseudoError(sel, e)) return null;
      throw new DOMException(e && e.message ? e.message : `Invalid selector: ${sel}`, 'SyntaxError');
    }
  }

  function querySelectorAllImpl(node, selector) {
    if (dirtyDocStreams > 0 && node.nodeType === 9) flushDocStream(node);
    const sel = String(selector);
    if (sel.trim() === ':popover-open') return createStaticNodeList([]);
    try {
      const ids = __anvil.query(requireNodeId(node), sel) || [];
      return createStaticNodeList(wrapIds(ids));
    } catch (e) {
      if (isStandardNeverMatchPseudoError(sel, e)) return createStaticNodeList([]);
      throw new DOMException(e && e.message ? e.message : `Invalid selector: ${sel}`, 'SyntaxError');
    }
  }

  function installParentNodeMixin(proto) {
    Object.defineProperties(proto, {
      children: {
        get() {
          let col = childrenCache.get(this);
          if (!col) {
            const self = this;
            col = createLiveHTMLCollection(() => {
              if (dirtyDocStreams > 0 && self.nodeType === 9) flushDocStream(self);
              const nid = id(self);
              if (nid === null) return [];
              if (typeof __anvil._elem_children === 'function') {
                return wrapIds(__anvil._elem_children(nid));
              }
              const kids = __anvil.children(nid) || [];
              const out = [];
              for (let i = 0; i < kids.length; i++) {
                if (normalizeNodeType(__anvil.node_type(kids[i])) === 1) {
                  const w = wrap(kids[i]);
                  if (w) out.push(w);
                }
              }
              return out;
            });
            childrenCache.set(this, col);
          }
          return col;
        },
        enumerable: true, configurable: true,
      },
      firstElementChild: {
        get() {
          if (dirtyDocStreams > 0 && this.nodeType === 9) flushDocStream(this);
          const nid = id(this);
          if (nid === null) return null;
          if (typeof __anvil._first_elem_child === 'function') {
            return wrap(__anvil._first_elem_child(nid));
          }
          const kids = __anvil.children(nid) || [];
          for (let i = 0; i < kids.length; i++) {
            if (normalizeNodeType(__anvil.node_type(kids[i])) === 1) return wrap(kids[i]);
          }
          return null;
        },
        enumerable: true, configurable: true,
      },
      lastElementChild: {
        get() {
          if (dirtyDocStreams > 0 && this.nodeType === 9) flushDocStream(this);
          const nid = id(this);
          if (nid === null) return null;
          if (typeof __anvil._last_elem_child === 'function') {
            return wrap(__anvil._last_elem_child(nid));
          }
          const kids = __anvil.children(nid) || [];
          for (let i = kids.length - 1; i >= 0; i--) {
            if (normalizeNodeType(__anvil.node_type(kids[i])) === 1) return wrap(kids[i]);
          }
          return null;
        },
        enumerable: true, configurable: true,
      },
      childElementCount: {
        get() {
          if (dirtyDocStreams > 0 && this.nodeType === 9) flushDocStream(this);
          const nid = id(this);
          if (nid === null) return 0;
          if (typeof __anvil._child_elem_count === 'function') {
            return __anvil._child_elem_count(nid);
          }
          const kids = __anvil.children(nid) || [];
          let c = 0;
          for (let i = 0; i < kids.length; i++) {
            if (normalizeNodeType(__anvil.node_type(kids[i])) === 1) c++;
          }
          return c;
        },
        enumerable: true, configurable: true,
      },
      prepend: {
        value: function prepend(...nodes) {
          const doc = this.nodeType === 9 ? this : (this.ownerDocument || getMainDoc());
          const frag = nodesToFragment(doc, nodes);
          this.insertBefore(frag, this.firstChild);
        },
        writable: true, enumerable: true, configurable: true,
      },
      append: {
        value: function append(...nodes) {
          const doc = this.nodeType === 9 ? this : (this.ownerDocument || getMainDoc());
          const frag = nodesToFragment(doc, nodes);
          this.insertBefore(frag, null);
        },
        writable: true, enumerable: true, configurable: true,
      },
      replaceChildren: {
        value: function replaceChildren(...nodes) {
          const doc = this.nodeType === 9 ? this : (this.ownerDocument || getMainDoc());
          const frag = nodes.length > 0 ? nodesToFragment(doc, nodes) : null;
          while (this.firstChild) this.removeChild(this.firstChild);
          if (frag) this.appendChild(frag);
        },
        writable: true, enumerable: true, configurable: true,
      },
      querySelector: {
        value: function querySelector(sel) { return querySelectorImpl(this, sel); },
        writable: true, enumerable: true, configurable: true,
      },
      querySelectorAll: {
        value: function querySelectorAll(sel) { return querySelectorAllImpl(this, sel); },
        writable: true, enumerable: true, configurable: true,
      },
    });
  }

  // CharacterData, Text, Comment
  class CharacterData extends Node {
    get data() {
      return __anvil.text(requireNodeId(this)) ?? '';
    }
    set data(v) {
      const s = v === null || v === undefined ? '' : String(v);
      __anvil.set_text(requireNodeId(this), s);
      scheduleMutations();
    }
    get length() { return this.data.length; }
    get nodeValue() { return this.data; }
    set nodeValue(v) { this.data = v === null || v === undefined ? '' : String(v); }
    get textContent() { return this.data; }
    set textContent(v) { this.data = v === null || v === undefined ? '' : String(v); }

    substringData(offset, count) {
      const d = this.data;
      const off = offset >>> 0;
      const cnt = count >>> 0;
      if (off > d.length) {
        throw new DOMException('The offset is greater than the data length.', 'IndexSizeError');
      }
      return d.slice(off, off + cnt);
    }
    appendData(data) {
      this.data = this.data + String(data);
    }
    insertData(offset, data) {
      this.replaceData(offset, 0, data);
    }
    deleteData(offset, count) {
      this.replaceData(offset, count, '');
    }
    replaceData(offset, count, data) {
      const d = this.data;
      const off = offset >>> 0;
      const cnt = count >>> 0;
      if (off > d.length) {
        throw new DOMException('The offset is greater than the data length.', 'IndexSizeError');
      }
      this.data = d.slice(0, off) + String(data) + d.slice(off + cnt);
    }
  }
  installChildNodeMixin(CharacterData.prototype);
  installNonDocumentTypeChildNodeMixin(CharacterData.prototype);
  define('CharacterData', CharacterData);

  class Text extends CharacterData {
    constructor(data = '') {
      if (data === internalToken) {
        super(internalToken, arguments[1]);
      } else {
        const nid = __anvil.create_text(String(data));
        super(internalToken, nid);
      }
    }
    get nodeType() { return 3; }
    get nodeName() { return '#text'; }
    get wholeText() {
      let cur = this;
      while (cur.previousSibling && cur.previousSibling.nodeType === 3) {
        cur = cur.previousSibling;
      }
      let out = '';
      while (cur && cur.nodeType === 3) {
        out += cur.data;
        cur = cur.nextSibling;
      }
      return out;
    }
    get assignedSlot() {
      const parent = this.parentNode;
      if (!parent || !hostToShadow.has(parent)) return null;
      const sr = hostToShadow.get(parent);
      if (shadowMeta.get(sr).mode !== 'open') return null;
      updateSlotAssignmentsForHost(parent);
      return assignedSlotMap.get(this) || null;
    }
    splitText(offset) {
      const d = this.data;
      const off = offset >>> 0;
      if (off > d.length) {
        throw new DOMException('The offset is greater than the text length.', 'IndexSizeError');
      }
      const tail = d.slice(off);
      this.data = d.slice(0, off);
      const doc = this.ownerDocument || getMainDoc();
      const newText = doc.createTextNode(tail);
      if (this.parentNode) {
        this.parentNode.insertBefore(newText, this.nextSibling);
      }
      return newText;
    }
  }
  define('Text', Text);

  class CDATASection extends Text {
    constructor(token, nid) {
      if (token !== internalToken) throw new TypeError('Illegal constructor');
      super(token, nid);
    }
    get nodeType() { return 4; }
    get nodeName() { return '#cdata-section'; }
  }
  define('CDATASection', CDATASection);

  class ProcessingInstruction extends CharacterData {
    constructor(token, nid, target) {
      if (token !== internalToken) throw new TypeError('Illegal constructor');
      super(token, nid);
      getMeta(this).target = target;
    }
    get nodeType() { return 7; }
    get nodeName() { return this.target; }
    get target() { return getMeta(this).target; }
  }
  define('ProcessingInstruction', ProcessingInstruction);

  class Comment extends CharacterData {
    constructor(data = '') {
      if (data === internalToken) {
        super(internalToken, arguments[1]);
      } else {
        const nid = __anvil.create_comment(String(data));
        super(internalToken, nid);
      }
    }
    get nodeType() { return 8; }
    get nodeName() { return '#comment'; }
  }
  define('Comment', Comment);

  class DocumentType extends Node {
    constructor(token, nodeId, info) {
      super(token, nodeId);
      if (info) {
        getMeta(this).doctype = {
          name: String(info.name ?? ''),
          publicId: String(info.publicId ?? info.public_id ?? ''),
          systemId: String(info.systemId ?? info.system_id ?? ''),
        };
      }
    }
    get nodeType() { return 10; }
    get name() {
      const m = nodeMeta.get(this);
      if (m && m.doctype) return m.doctype.name;
      const nid = id(this);
      if (nid !== null && typeof __anvil.tag === 'function') {
        return __anvil.tag(nid) || 'html';
      }
      return 'html';
    }
    get publicId() {
      const m = nodeMeta.get(this);
      return (m && m.doctype && m.doctype.publicId) || '';
    }
    get systemId() {
      const m = nodeMeta.get(this);
      return (m && m.doctype && m.doctype.systemId) || '';
    }
    get nodeName() { return this.name; }
  }
  installChildNodeMixin(DocumentType.prototype);
  define('DocumentType', DocumentType);

  // Attr and NamedNodeMap
  const attrState = new WeakMap();

  class Attr extends Node {
    constructor(token, init) {
      if (token !== internalToken) throw new TypeError('Illegal constructor');
      super(internalToken, undefined);
      attrState.set(this, {
        name: init.name,
        localName: init.localName ?? init.name,
        namespaceURI: init.namespaceURI ?? null,
        prefix: init.prefix ?? null,
        value: String(init.value ?? ''),
        ownerElement: init.ownerElement ?? null,
      });
    }
    get nodeType() { return 2; }
    get name() { return attrState.get(this).name; }
    get nodeName() { return attrState.get(this).name; }
    get localName() { return attrState.get(this).localName; }
    get namespaceURI() { return attrState.get(this).namespaceURI; }
    get prefix() { return attrState.get(this).prefix; }
    get ownerElement() { return attrState.get(this).ownerElement; }
    get specified() { return true; }
    get value() {
      const s = attrState.get(this);
      if (s.ownerElement) {
        const v = s.ownerElement.getAttribute(s.name);
        if (v !== null) return v;
      }
      return s.value;
    }
    set value(v) {
      const s = attrState.get(this);
      const str = String(v);
      s.value = str;
      if (s.ownerElement) {
        s.ownerElement.setAttribute(s.name, str);
      }
    }
    get nodeValue() { return this.value; }
    set nodeValue(v) { this.value = v; }
    get textContent() { return this.value; }
    set textContent(v) { this.value = v; }
    cloneNode() {
      const s = attrState.get(this);
      return new Attr(internalToken, {
        name: s.name,
        localName: s.localName,
        namespaceURI: s.namespaceURI,
        prefix: s.prefix,
        value: this.value,
        ownerElement: null,
      });
    }
  }
  define('Attr', Attr);

  const namedNodeMapEl = new WeakMap();
  const attrNodeCache = new WeakMap(); // Element -> Map<name, Attr>

  function getOrCreateAttrNode(el, name, value) {
    let map = attrNodeCache.get(el);
    if (!map) {
      map = new Map();
      attrNodeCache.set(el, map);
    }
    let a = map.get(name);
    if (!a) {
      const namespaceURI = __anvil.attr_namespace?.(id(el), name) || null;
      const colon = namespaceURI ? name.indexOf(':') : -1;
      a = new Attr(internalToken, {
        name, namespaceURI,
        prefix: colon > 0 ? name.slice(0, colon) : null,
        localName: colon > 0 ? name.slice(colon + 1) : name,
        value,
        ownerElement: el,
      });
      map.set(name, a);
    } else {
      attrState.get(a).value = value;
      attrState.get(a).ownerElement = el;
    }
    return a;
  }

  class NamedNodeMap {
    constructor() { throw new TypeError('Illegal constructor'); }
    get length() {
      const el = namedNodeMapEl.get(this);
      return (__anvil.attrs(requireNodeId(el)) || []).length;
    }
    item(i) {
      const el = namedNodeMapEl.get(this);
      const list = __anvil.attrs(requireNodeId(el)) || [];
      const idx = i >>> 0;
      if (idx >= list.length) return null;
      return getOrCreateAttrNode(el, list[idx][0], list[idx][1]);
    }
    getNamedItem(name) {
      const el = namedNodeMapEl.get(this);
      const key = el.namespaceURI === HTML_NS ? String(name).toLowerCase() : String(name);
      const v = __anvil.attr(requireNodeId(el), key);
      return v === null || v === undefined ? null : getOrCreateAttrNode(el, key, v);
    }
    getNamedItemNS(ns, localName) {
      const el = namedNodeMapEl.get(this);
      const list = __anvil.attrs(requireNodeId(el)) || [];
      const target = String(localName);
      for (let i = 0; i < list.length; i++) {
        const k = list[i][0];
        if (k !== target && !k.endsWith(':' + target)) continue;
        const attr = getOrCreateAttrNode(el, k, list[i][1]);
        if (attr.localName === target && attr.namespaceURI === (ns == null || ns === '' ? null : String(ns))) return attr;
      }
      return null;
    }
    setNamedItem(attr) {
      if (!(attr instanceof Attr)) {
        throw new TypeError("Failed to execute 'setNamedItem' on 'NamedNodeMap': parameter 1 is not of type 'Attr'.");
      }
      const el = namedNodeMapEl.get(this);
      const s = attrState.get(attr);
      if (s.ownerElement && s.ownerElement !== el) {
        throw new DOMException('The attribute provided is already in use.', 'InUseAttributeError');
      }
      const old = this.getNamedItem(s.name);
      if (old === attr) return attr;
      if (old) attrState.get(old).ownerElement = null;
      s.ownerElement = el;
      let map = attrNodeCache.get(el);
      if (!map) { map = new Map(); attrNodeCache.set(el, map); }
      map.set(s.name, attr);
      if (s.namespaceURI) el.setAttributeNS(s.namespaceURI, s.name, s.value);
      else el.setAttribute(s.name, s.value);
      return old;
    }
    setNamedItemNS(attr) { return this.setNamedItem(attr); }
    removeNamedItem(name) {
      const el = namedNodeMapEl.get(this);
      const existing = this.getNamedItem(name);
      if (!existing) {
        throw new DOMException(`The attribute '${name}' was not found.`, 'NotFoundError');
      }
      attrState.get(existing).ownerElement = null;
      const map = attrNodeCache.get(el);
      if (map) map.delete(existing.name);
      el.removeAttribute(existing.name);
      return existing;
    }
    removeNamedItemNS(ns, localName) {
      const existing = this.getNamedItemNS(ns, localName);
      if (!existing) {
        throw new DOMException(`The attribute '${localName}' was not found.`, 'NotFoundError');
      }
      return this.removeNamedItem(existing.name);
    }
    *[Symbol.iterator]() {
      const el = namedNodeMapEl.get(this);
      const list = __anvil.attrs(requireNodeId(el)) || [];
      for (let i = 0; i < list.length; i++) {
        yield getOrCreateAttrNode(el, list[i][0], list[i][1]);
      }
    }
  }
  define('NamedNodeMap', NamedNodeMap);

  function createNamedNodeMap(el) {
    const target = Object.create(NamedNodeMap.prototype);
    namedNodeMapEl.set(target, el);
    const proxy = new Proxy(target, {
      get(t, prop, receiver) {
        if (typeof prop === 'string') {
          const idx = Number(prop);
          if (Number.isInteger(idx) && idx >= 0 && String(idx) === prop) {
            return NamedNodeMap.prototype.item.call(t, idx) ?? undefined;
          }
          if (!(prop in NamedNodeMap.prototype)) {
            const found = NamedNodeMap.prototype.getNamedItem.call(t, prop);
            if (found) return found;
          }
        }
        return Reflect.get(t, prop, receiver);
      },
      ownKeys() {
        const list = __anvil.attrs(requireNodeId(el)) || [];
        const keys = [];
        for (let i = 0; i < list.length; i++) keys.push(String(i));
        for (let i = 0; i < list.length; i++) keys.push(list[i][0]);
        return keys;
      },
      getOwnPropertyDescriptor(t, prop) {
        if (typeof prop === 'string') {
          const idx = Number(prop);
          if (Number.isInteger(idx) && idx >= 0 && String(idx) === prop) {
            const v = NamedNodeMap.prototype.item.call(t, idx);
            if (v) return { value: v, writable: false, enumerable: true, configurable: true };
          }
          if (!(prop in NamedNodeMap.prototype)) {
            const v = NamedNodeMap.prototype.getNamedItem.call(t, prop);
            if (v) return { value: v, writable: false, enumerable: false, configurable: true };
          }
        }
        return Reflect.getOwnPropertyDescriptor(t, prop);
      },
    });
    namedNodeMapEl.set(proxy, el);
    return proxy;
  }

  // DocumentFragment & ShadowRoot
  class DocumentFragment extends Node {
    constructor(token, nodeId) {
      if (token === internalToken) {
        super(internalToken, nodeId);
      } else {
        super(internalToken, __anvil.create_fragment());
      }
    }
    get nodeType() { return 11; }
    get nodeName() { return '#document-fragment'; }
    getElementById(idStr) {
      const target = String(idStr);
      if (target === '') return null;
      return findElementById(this, target);
    }
  }
  installParentNodeMixin(DocumentFragment.prototype);
  define('DocumentFragment', DocumentFragment);

  class ShadowRoot extends DocumentFragment {
    constructor(token, nodeId, info) {
      if (token !== internalToken) throw new TypeError('Illegal constructor');
      super(internalToken, nodeId);
      shadowIds.add(nodeId);
      shadowMeta.set(this, {
        host: info.host,
        mode: info.mode,
        delegatesFocus: Boolean(info.delegatesFocus),
        slotAssignment: info.slotAssignment || 'named',
      });
    }
    get mode() { return shadowMeta.get(this).mode; }
    get host() { return shadowMeta.get(this).host; }
    get delegatesFocus() { return shadowMeta.get(this).delegatesFocus; }
    get slotAssignment() { return shadowMeta.get(this).slotAssignment; }
    get activeElement() {
      if (typeof __anvil.focused !== 'function') return null;
      const fid = __anvil.focused();
      if (fid === null || fid === undefined) return null;
      let cur = wrap(fid);
      while (cur) {
        if (cur.getRootNode() === this) return cur;
        const r = cur.getRootNode();
        if (shadowMeta.has(r)) cur = shadowMeta.get(r).host;
        else break;
      }
      return null;
    }
    get innerHTML() {
      return __anvil.inner_html(requireNodeId(this)) ?? '';
    }
    set innerHTML(v) {
      setInnerHTMLImpl(this, v);
    }
    getHTML() {
      return this.innerHTML;
    }
    elementFromPoint(x, y) {
      const el = getMainDoc().elementFromPoint(x, y);
      if (!el) return null;
      return el.getRootNode() === this ? el : null;
    }
    elementsFromPoint(x, y) {
      const el = this.elementFromPoint(x, y);
      if (!el) return [];
      const out = [];
      for (let cur = el; cur && cur.nodeType === 1; cur = cur.parentElement) out.push(cur);
      return out;
    }
  }
  I.defineEventHandler(ShadowRoot.prototype, 'slotchange');
  define('ShadowRoot', ShadowRoot);

  // Wire event propagation hooks into events.js
  I.getShadowInfo = (node) => shadowMeta.get(node) || null;
  I.getEventParent = (cur, ev) => {
    if (!cur || typeof cur !== 'object') return null;
    if (cur === win) return null;
    // Slotted node inside a shadow host propagates to its assigned <slot>
    if ((cur.nodeType === 1 || cur.nodeType === 3) && cur.parentNode && hostToShadow.has(cur.parentNode)) {
      updateSlotAssignmentsForHost(cur.parentNode);
      const slot = assignedSlotMap.get(cur);
      if (slot) return slot;
    }
    if (shadowMeta.has(cur)) {
      return shadowMeta.get(cur).host;
    }
    if (cur.nodeType === 9) {
      if (cur === win.document && ev && ev.type !== 'load') return win;
      if (ev && ev.type !== 'load' && cur.defaultView && typeof cur.defaultView.dispatchEvent === 'function') {
        return cur.defaultView;
      }
      return null;
    }
    return cur.parentNode || null;
  };

  // Helper: find by id, tag, class
  function findElementById(root, targetId) {
    if (dirtyDocStreams > 0 && root.nodeType === 9) flushDocStream(root);
    const rid = id(root);
    if (rid !== null && typeof __anvil._by_id === 'function') {
      return wrap(__anvil._by_id(rid, targetId));
    }
    const stack = [root];
    while (stack.length > 0) {
      const cur = stack.pop();
      if (cur !== root && cur.nodeType === 1) {
        if (__anvil.attr(id(cur), 'id') === targetId) return cur;
      }
      const kids = __anvil.children(id(cur)) || [];
      for (let i = kids.length - 1; i >= 0; i--) {
        if (normalizeNodeType(__anvil.node_type(kids[i])) === 1) {
          const w = wrap(kids[i]);
          if (w) stack.push(w);
        }
      }
    }
    return null;
  }

  function findByTagName(root, qualifiedName) {
    if (dirtyDocStreams > 0 && root.nodeType === 9) flushDocStream(root);
    const q = String(qualifiedName);
    const rid = id(root);
    if (rid !== null && typeof __anvil._by_tag === 'function' && (q === '*' || !q.includes(':'))) {
      const ownerDoc = root.nodeType === 9 ? root : root.ownerDocument;
      const isHtmlDoc = !ownerDoc || getMeta(ownerDoc).isHtmlDoc !== false;
      return wrapIds(__anvil._by_tag(rid, q, isHtmlDoc));
    }
    const qLower = q.toLowerCase();
    const isWildcard = q === '*';
    const out = [];
    const stack = [root];
    while (stack.length > 0) {
      const cur = stack.pop();
      if (cur !== root && cur.nodeType === 1) {
        if (isWildcard) {
          out.push(cur);
        } else if (cur.namespaceURI === HTML_NS) {
          if (cur.localName === qLower) out.push(cur);
        } else if (cur.tagName === q) {
          out.push(cur);
        }
      }
      const kids = __anvil.children(id(cur)) || [];
      for (let i = kids.length - 1; i >= 0; i--) {
        if (normalizeNodeType(__anvil.node_type(kids[i])) === 1) {
          const w = wrap(kids[i]);
          if (w) stack.push(w);
        }
      }
    }
    return out;
  }

  function findByTagNameNS(root, ns, localName) {
    if (dirtyDocStreams > 0 && root.nodeType === 9) flushDocStream(root);
    const targetNs = ns === '' ? null : ns;
    const targetLocal = String(localName);
    const anyNs = targetNs === '*';
    const anyLocal = targetLocal === '*';
    const out = [];
    const stack = [root];
    while (stack.length > 0) {
      const cur = stack.pop();
      if (cur !== root && cur.nodeType === 1) {
        if ((anyNs || cur.namespaceURI === targetNs) && (anyLocal || cur.localName === targetLocal)) {
          out.push(cur);
        }
      }
      const kids = __anvil.children(id(cur)) || [];
      for (let i = kids.length - 1; i >= 0; i--) {
        if (normalizeNodeType(__anvil.node_type(kids[i])) === 1) {
          const w = wrap(kids[i]);
          if (w) stack.push(w);
        }
      }
    }
    return out;
  }

  function findByClassName(root, classNames) {
    if (dirtyDocStreams > 0 && root.nodeType === 9) flushDocStream(root);
    const raw = String(classNames);
    const rid = id(root);
    if (rid !== null && typeof __anvil._by_class === 'function') {
      return wrapIds(__anvil._by_class(rid, raw));
    }
    const tokens = raw.trim().split(/[\t\n\f\r ]+/).filter(Boolean);
    if (tokens.length === 0) return [];
    const out = [];
    const stack = [root];
    while (stack.length > 0) {
      const cur = stack.pop();
      if (cur !== root && cur.nodeType === 1) {
        const cls = __anvil.attr(id(cur), 'class');
        if (cls) {
          const set = new Set(cls.trim().split(/[\t\n\f\r ]+/));
          let ok = true;
          for (let i = 0; i < tokens.length; i++) {
            if (!set.has(tokens[i])) { ok = false; break; }
          }
          if (ok) out.push(cur);
        }
      }
      const kids = __anvil.children(id(cur)) || [];
      for (let i = kids.length - 1; i >= 0; i--) {
        if (normalizeNodeType(__anvil.node_type(kids[i])) === 1) {
          const w = wrap(kids[i]);
          if (w) stack.push(w);
        }
      }
    }
    return out;
  }

  function documentScriptsEnabled(node) {
    const doc = node?.nodeType === 9 ? node : node?.ownerDocument;
    if (!doc) return true;
    const meta = getMeta(doc);
    return meta.scriptingEnabled ?? !meta.detached;
  }
  I.documentScriptsEnabled = documentScriptsEnabled;

  function serializeScriptsEnabled(node) {
    if (!documentScriptsEnabled(node)) return false;
    const root = node.getRootNode();
    return root.nodeType !== 11 || !getMeta(root).templateContent;
  }

  function setInnerHTMLImpl(target, html) {
    const nid = requireNodeId(target);
    const needCustom = Boolean(I.hasCustomElements);
    const wasConnected = needCustom ? isNodeConnected(target) : false;
    const prevKids = wasConnected ? wrapIds(__anvil.children(nid) || []) : null;
    __anvil.set_inner_html(nid, String(html ?? ''), false,
      !getMeta(target).templateContent && documentScriptsEnabled(target));
    if (target.ownerDocument && target.ownerDocument !== getMainDoc()) {
      setSubtreeOwnerDoc(target, target.ownerDocument);
    }
    if (prevKids && typeof I.onTreeDisconnected === 'function') {
      for (let i = 0; i < prevKids.length; i++) I.onTreeDisconnected(prevKids[i]);
    }
    if (needCustom) {
      const newKids = wrapIds(__anvil.children(nid) || []);
      if (typeof I.upgradeSubtree === 'function') {
        for (let i = 0; i < newKids.length; i++) I.upgradeSubtree(newKids[i]);
      }
      if (wasConnected && typeof I.onTreeConnected === 'function') {
        for (let i = 0; i < newKids.length; i++) I.onTreeConnected(newKids[i]);
      }
    }
    updateSlotsIfRelevant(target);
    scheduleMutations();
  }

  function parseHtmlFragmentInContext(contextTag, html, context) {
    const tempId = __anvil.create_element(contextTag || 'div', 'html');
    __anvil.set_inner_html(tempId, String(html ?? ''), false, documentScriptsEnabled(context));
    const fragId = __anvil.create_fragment();
    const kids = (__anvil.children(tempId) || []).slice();
    for (let i = 0; i < kids.length; i++) {
      __anvil.insert(fragId, kids[i], null);
    }
    const frag = wrap(fragId);
    const owner = context?.nodeType === 9 ? context : context?.ownerDocument;
    if (owner && owner !== getMainDoc()) setSubtreeOwnerDoc(frag, owner);
    if (typeof I.upgradeSubtree === 'function') I.upgradeSubtree(frag);
    return frag;
  }

  function parsePx(val) {
    if (!val) return 0;
    const n = parseFloat(val);
    return Number.isFinite(n) ? n : 0;
  }

  function getComputedSafe(elId, prop) {
    if (typeof __anvil.computed !== 'function') return '';
    return __anvil.computed(elId, prop) || '';
  }

  function getPageRect(elId) {
    if (typeof __anvil.rect !== 'function') return null;
    return __anvil.rect(elId) || null;
  }

  function getWindowScroll() {
    if (typeof __anvil.scroll !== 'function') return { x: 0, y: 0 };
    const s = __anvil.scroll();
    return { x: (s && s.x) || 0, y: (s && s.y) || 0 };
  }

  function getViewportSize() {
    if (typeof __anvil.viewport !== 'function') return { width: 0, height: 0, scale: 1 };
    const v = __anvil.viewport();
    return {
      width: (v && (v.width ?? v.w)) || 0,
      height: (v && (v.height ?? v.h)) || 0,
      scale: (v && v.scale) || 1,
    };
  }

  function getPageSize() {
    if (typeof __anvil.page_size !== 'function') return { width: 0, height: 0 };
    const s = __anvil.page_size();
    return {
      width: (s && (s.w ?? s.width)) || 0,
      height: (s && (s.h ?? s.height)) || 0,
    };
  }

  function isScrollingRoot(el) {
    const doc = getMainDoc();
    return doc && el === doc.scrollingElement;
  }

  // Element
  class Element extends Node {
    get nodeType() { return 1; }

    get namespaceURI() {
      const m = nodeMeta.get(this);
      if (m && 'nsURI' in m) return m.nsURI;
      const nid = id(this);
      if (nid === null) return null;
      return shortToFullNs(__anvil.ns(nid));
    }

    get prefix() {
      const m = nodeMeta.get(this);
      return (m && m.prefix) ?? null;
    }

    get localName() {
      const m = nodeMeta.get(this);
      if (m && m.localName) return m.localName;
      return __anvil.tag(requireNodeId(this)) || '';
    }

    get tagName() {
      const m = nodeMeta.get(this);
      const qn = m && m.prefix ? `${m.prefix}:${this.localName}` : this.localName;
      return this.namespaceURI === HTML_NS ? qn.toUpperCase() : qn;
    }

    get nodeName() { return this.tagName; }

    get id() { return this.getAttribute('id') ?? ''; }
    set id(v) { this.setAttribute('id', String(v)); }

    get className() { return this.getAttribute('class') ?? ''; }
    set className(v) { this.setAttribute('class', String(v)); }

    get classList() {
      let list = classListCache.get(this);
      if (!list) {
        list = createDOMTokenList(this, 'class');
        classListCache.set(this, list);
      }
      return list;
    }

    get part() {
      return createDOMTokenList(this, 'part');
    }

    get slot() { return this.getAttribute('slot') ?? ''; }
    set slot(v) { this.setAttribute('slot', String(v)); }

    get assignedSlot() {
      const parent = this.parentNode;
      if (!parent || !hostToShadow.has(parent)) return null;
      const sr = hostToShadow.get(parent);
      if (shadowMeta.get(sr).mode !== 'open') return null;
      updateSlotAssignmentsForHost(parent);
      return assignedSlotMap.get(this) || null;
    }

    get attributes() {
      let map = attributesCache.get(this);
      if (!map) {
        map = createNamedNodeMap(this);
        attributesCache.set(this, map);
      }
      return map;
    }

    get style() { return getStyleForElement(this); }
    set style(v) { this.style.cssText = String(v ?? ''); }

    getAttribute(name) {
      const key = this.namespaceURI === HTML_NS ? String(name).toLowerCase() : String(name);
      const v = __anvil.attr(requireNodeId(this), key);
      return v === undefined ? null : v;
    }

    setAttribute(name, value) {
      const raw = validateAttrName(name, 'setAttribute');
      const key = this.namespaceURI === HTML_NS ? raw.toLowerCase() : raw;
      const val = String(value);
      const nid = requireNodeId(this);
      const needAttrCb = Boolean(I.hasCustomElements) && typeof I.onAttrChanged === 'function' && (Boolean(nodeMeta.get(this)?.customDef) || (key === 'disabled' && this.localName === 'fieldset'));
      const oldVal = needAttrCb ? __anvil.attr(nid, key) : null;
      __anvil.set_attr(nid, key, val);
      if (I.exposeNamed && (key === 'id' || key === 'name') && this.isConnected && this.ownerDocument === win.document) I.exposeNamed(this);
      if (I.localFrame && this instanceof win.HTMLIFrameElement &&
          ['src','srcdoc','sandbox','credentialless'].includes(key)) I.localFrame(this);

      if (key.startsWith('on') && key.length > 2 && this.namespaceURI === HTML_NS) {
        I.setAttrEventHandler(this, key, val);
      }
      if (key === 'slot' || (key === 'name' && this.localName === 'slot')) {
        updateSlotsIfRelevant(this);
      }
      if (needAttrCb) {
        I.onAttrChanged(this, key, oldVal === undefined ? null : oldVal, val, null);
      }
      scheduleMutations();
    }

    removeAttribute(name) {
      const key = this.namespaceURI === HTML_NS ? String(name).toLowerCase() : String(name);
      const nid = requireNodeId(this);
      const oldVal = __anvil.attr(nid, key);
      if (oldVal === null || oldVal === undefined) return;
      __anvil.remove_attr(nid, key);
      if (I.localFrame && this instanceof win.HTMLIFrameElement &&
          ['src','srcdoc','sandbox','credentialless'].includes(key)) I.localFrame(this);

      const cache = attrNodeCache.get(this);
      if (cache && cache.has(key)) {
        attrState.get(cache.get(key)).ownerElement = null;
        cache.delete(key);
      }
      if (key.startsWith('on') && key.length > 2 && this.namespaceURI === HTML_NS) {
        I.clearAttrEventHandler(this, key);
      }
      if (key === 'slot' || (key === 'name' && this.localName === 'slot')) {
        updateSlotsIfRelevant(this);
      }
      if (typeof I.onAttrChanged === 'function') {
        I.onAttrChanged(this, key, oldVal, null, null);
      }
      scheduleMutations();
    }

    toggleAttribute(name, force) {
      const raw = validateAttrName(name, 'toggleAttribute');
      const key = this.namespaceURI === HTML_NS ? raw.toLowerCase() : raw;
      const has = this.hasAttribute(key);
      if (force === undefined) {
        if (has) { this.removeAttribute(key); return false; }
        this.setAttribute(key, '');
        return true;
      }
      if (force) {
        if (!has) this.setAttribute(key, '');
        return true;
      }
      if (has) this.removeAttribute(key);
      return false;
    }

    hasAttribute(name) {
      const key = this.namespaceURI === HTML_NS ? String(name).toLowerCase() : String(name);
      const v = __anvil.attr(requireNodeId(this), key);
      return v !== null && v !== undefined;
    }

    hasAttributes() {
      const list = __anvil.attrs(requireNodeId(this));
      return Boolean(list && list.length > 0);
    }

    getAttributeNames() {
      const list = __anvil.attrs(requireNodeId(this)) || [];
      return list.map((pair) => pair[0]);
    }

    getAttributeNS(ns, localName) {
      return this.attributes.getNamedItemNS(ns, localName)?.value ?? null;
    }

    setAttributeNS(namespace, qualifiedName, value) {
      const { qn, ns, localName } = qualifiedNameParts(namespace, qualifiedName, 'setAttributeNS');
      const nid = requireNodeId(this);
      const existing = this.attributes.getNamedItemNS(ns, localName);
      const key = existing ? existing.name : qn;
      const oldVal = existing?.value ?? null;
      const val = String(value);
      __anvil.set_attr(nid, key, val, ns || '');
      const cached = attrNodeCache.get(this)?.get(key);
      if (cached) {
        const state = attrState.get(cached);
        state.namespaceURI = ns;
        state.localName = localName;
        state.prefix = ns && key.includes(':') ? key.slice(0, key.indexOf(':')) : null;
        state.value = val;
      }
      if (I.localFrame && !ns && this instanceof win.HTMLIFrameElement &&
          ['src','srcdoc','sandbox','credentialless'].includes(qn.toLowerCase())) I.localFrame(this);
      if (typeof I.onAttrChanged === 'function') {
        const loc = qn.includes(':') ? qn.slice(qn.indexOf(':') + 1) : qn;
        I.onAttrChanged(this, loc, oldVal === undefined ? null : oldVal, val, ns || null);
      }
      scheduleMutations();
    }

    removeAttributeNS(ns, localName) {
      const attr = this.attributes.getNamedItemNS(ns, localName);
      if (attr) this.removeAttribute(attr.name);
    }

    hasAttributeNS(ns, localName) {
      return this.getAttributeNS(ns, localName) !== null;
    }

    getAttributeNode(name) { return this.attributes.getNamedItem(name); }
    getAttributeNodeNS(ns, localName) { return this.attributes.getNamedItemNS(ns, localName); }
    setAttributeNode(attr) { return this.attributes.setNamedItem(attr); }
    setAttributeNodeNS(attr) { return this.attributes.setNamedItemNS(attr); }
    removeAttributeNode(attr) {
      if (!(attr instanceof Attr)) throw new TypeError("parameter 1 is not of type 'Attr'.");
      if (attr.ownerElement !== this) {
        throw new DOMException('The node provided is owned by another element.', 'NotFoundError');
      }
      return this.attributes.removeNamedItem(attr.name);
    }

    matches(selector) {
      const sel = String(selector);
      if (sel.trim() === ':popover-open') return false;
      try {
        return Boolean(__anvil.matches(requireNodeId(this), sel));
      } catch (e) {
        if (isStandardNeverMatchPseudoError(sel, e)) return false;
        throw new DOMException(e && e.message ? e.message : `Invalid selector: ${sel}`, 'SyntaxError');
      }
    }

    webkitMatchesSelector(selector) { return this.matches(selector); }

    closest(selector) {
      const sel = String(selector);
      if (sel.trim() === ':popover-open') return null;
      try {
        return wrap(__anvil.closest(requireNodeId(this), sel));
      } catch (e) {
        if (isStandardNeverMatchPseudoError(sel, e)) return null;
        throw new DOMException(e && e.message ? e.message : `Invalid selector: ${sel}`, 'SyntaxError');
      }
    }

    getElementsByTagName(name) {
      return createLiveHTMLCollection(() => findByTagName(this, name));
    }

    getElementsByTagNameNS(ns, localName) {
      return createLiveHTMLCollection(() => findByTagNameNS(this, ns, localName));
    }

    getElementsByClassName(names) {
      return createLiveHTMLCollection(() => findByClassName(this, names));
    }

    get innerHTML() {
      return __anvil.inner_html(requireNodeId(this), serializeScriptsEnabled(this)) ?? '';
    }
    set innerHTML(v) {
      setInnerHTMLImpl(this, v);
    }

    get outerHTML() {
      return __anvil.outer_html(requireNodeId(this), serializeScriptsEnabled(this)) ?? '';
    }
    set outerHTML(v) {
      const parent = this.parentNode;
      if (!parent) return;
      if (parent.nodeType === 9) {
        throw new DOMException("Cannot set 'outerHTML' on an element whose parent is a Document.", 'NoModificationAllowedError');
      }
      const ctxTag = parent.nodeType === 1 ? parent.localName : 'div';
      const frag = parseHtmlFragmentInContext(ctxTag, v, this);
      parent.replaceChild(frag, this);
    }

    getHTML() { return this.innerHTML; }
    setHTMLUnsafe(html) { this.innerHTML = html; }

    insertAdjacentHTML(position, text) {
      const pos = String(position).toLowerCase();
      if (pos === 'beforebegin' || pos === 'afterend') {
        const parent = this.parentNode;
        if (!parent || parent.nodeType === 9) {
          throw new DOMException(
            `Failed to execute 'insertAdjacentHTML' on 'Element': The element has no parent.`,
            'NoModificationAllowedError'
          );
        }
        const ctxTag = parent.nodeType === 1 ? parent.localName : 'div';
        const frag = parseHtmlFragmentInContext(ctxTag, text, this);
        parent.insertBefore(frag, pos === 'beforebegin' ? this : this.nextSibling);
      } else if (pos === 'afterbegin' || pos === 'beforeend') {
        const frag = parseHtmlFragmentInContext(this.localName, text, this);
        this.insertBefore(frag, pos === 'afterbegin' ? this.firstChild : null);
      } else {
        throw new DOMException(
          `Failed to execute 'insertAdjacentHTML' on 'Element': The value provided ('${position}') is not one of 'beforeBegin', 'afterBegin', 'beforeEnd', or 'afterEnd'.`,
          'SyntaxError'
        );
      }
    }

    insertAdjacentElement(position, element) {
      if (!(element instanceof Element)) {
        throw new TypeError("Failed to execute 'insertAdjacentElement' on 'Element': parameter 2 is not of type 'Element'.");
      }
      const pos = String(position).toLowerCase();
      if (pos === 'beforebegin') {
        if (!this.parentNode) return null;
        return this.parentNode.insertBefore(element, this);
      }
      if (pos === 'afterbegin') {
        return this.insertBefore(element, this.firstChild);
      }
      if (pos === 'beforeend') {
        return this.appendChild(element);
      }
      if (pos === 'afterend') {
        if (!this.parentNode) return null;
        return this.parentNode.insertBefore(element, this.nextSibling);
      }
      throw new DOMException(
        `Failed to execute 'insertAdjacentElement' on 'Element': The value provided ('${position}') is not one of 'beforeBegin', 'afterBegin', 'beforeEnd', or 'afterEnd'.`,
        'SyntaxError'
      );
    }

    insertAdjacentText(position, data) {
      const pos = String(position).toLowerCase();
      const doc = this.ownerDocument || getMainDoc();
      const text = doc.createTextNode(String(data));
      if (pos === 'beforebegin') {
        if (this.parentNode) this.parentNode.insertBefore(text, this);
      } else if (pos === 'afterbegin') {
        this.insertBefore(text, this.firstChild);
      } else if (pos === 'beforeend') {
        this.appendChild(text);
      } else if (pos === 'afterend') {
        if (this.parentNode) this.parentNode.insertBefore(text, this.nextSibling);
      } else {
        throw new DOMException(
          `Failed to execute 'insertAdjacentText' on 'Element': The value provided ('${position}') is not one of 'beforeBegin', 'afterBegin', 'beforeEnd', or 'afterEnd'.`,
          'SyntaxError'
        );
      }
    }

    attachShadow(init) {
      if (!init || typeof init !== 'object') {
        throw new TypeError("Failed to execute 'attachShadow' on 'Element': 1 argument required.");
      }
      const mode = init.mode;
      if (mode !== 'open' && mode !== 'closed') {
        throw new TypeError("Failed to execute 'attachShadow' on 'Element': The provided value for 'mode' is not a valid enum value.");
      }
      const slotAssignment = init.slotAssignment === undefined ? 'named' : init.slotAssignment;
      if (slotAssignment !== 'named' && slotAssignment !== 'manual') {
        throw new TypeError("Failed to execute 'attachShadow' on 'Element': Invalid 'slotAssignment' value.");
      }
      const tag = this.localName;
      if (this.namespaceURI !== HTML_NS || (!tag.includes('-') && !VALID_SHADOW_HOSTS.has(tag))) {
        throw new DOMException(
          `Failed to execute 'attachShadow' on 'Element': This element ('${tag}') does not support attachShadow.`,
          'NotSupportedError'
        );
      }
      if (hostToShadow.has(this) || (typeof __anvil.shadow === 'function' && __anvil.shadow(requireNodeId(this)) != null)) {
        throw new DOMException(
          "Failed to execute 'attachShadow' on 'Element': Shadow root cannot be created on a host which already hosts a shadow tree.",
          'NotSupportedError'
        );
      }
      const srId = __anvil.attach_shadow(requireNodeId(this));
      const sr = new ShadowRoot(internalToken, srId, {
        host: this,
        mode,
        delegatesFocus: Boolean(init.delegatesFocus),
        slotAssignment,
      });
      hostToShadow.set(this, sr);
      updateSlotAssignmentsForHost(this);
      return sr;
    }

    get shadowRoot() {
      const sr = hostToShadow.get(this);
      if (sr) return shadowMeta.get(sr).mode === 'open' ? sr : null;
      if (typeof __anvil.shadow === 'function') {
        const sid = __anvil.shadow(requireNodeId(this));
        if (sid !== null && sid !== undefined) {
          let wrapped = wrap(sid);
          if (!(wrapped instanceof ShadowRoot)) {
            wrapped = new ShadowRoot(internalToken, sid, { host: this, mode: 'open', delegatesFocus: false, slotAssignment: 'named' });
          }
          hostToShadow.set(this, wrapped);
          return wrapped;
        }
      }
      return null;
    }

    // Geometry & Layout
    checkVisibility(options) {
      const o = options || {};
      if (!this.isConnected) return false;
      const read = (n, prop) => __anvil.computed(I.id(n), prop);
      for (let n = this; n; n = n.parentElement || (n.getRootNode() instanceof ShadowRoot ? n.getRootNode().host : null)) {
        if (read(n, 'display') === 'none') return false;
        if ((o.opacityProperty || o.checkOpacity) && Number(read(n, 'opacity')) === 0) return false;
      }
      if (read(this, 'display') === 'contents') return false;
      return !((o.visibilityProperty || o.checkVisibilityCSS) && read(this, 'visibility') !== 'visible');
    }

    getBoundingClientRect() {
      const r = getPageRect(requireNodeId(this));
      if (!r) return new DOMRect(0, 0, 0, 0);
      const sc = getWindowScroll();
      return new DOMRect(r.x - sc.x, r.y - sc.y, r.w, r.h);
    }

    getClientRects() {
      const r = getPageRect(requireNodeId(this));
      if (!r) return new DOMRectList(internalToken, []);
      const sc = getWindowScroll();
      return new DOMRectList(internalToken, [new DOMRect(r.x - sc.x, r.y - sc.y, r.w, r.h)]);
    }

    get clientLeft() {
      const nid = requireNodeId(this);
      if (!getPageRect(nid)) return 0;
      return Math.round(parsePx(getComputedSafe(nid, 'border-left-width')));
    }

    get clientTop() {
      const nid = requireNodeId(this);
      if (!getPageRect(nid)) return 0;
      return Math.round(parsePx(getComputedSafe(nid, 'border-top-width')));
    }

    get clientWidth() {
      const doc = getMainDoc();
      if (doc && this === doc.documentElement) return Math.round(getViewportSize().width);
      const nid = requireNodeId(this);
      const r = getPageRect(nid);
      if (!r) return 0;
      const bl = parsePx(getComputedSafe(nid, 'border-left-width'));
      const br = parsePx(getComputedSafe(nid, 'border-right-width'));
      return Math.max(0, Math.round(r.w - bl - br));
    }

    get clientHeight() {
      const doc = getMainDoc();
      if (doc && this === doc.documentElement) return Math.round(getViewportSize().height);
      const nid = requireNodeId(this);
      const r = getPageRect(nid);
      if (!r) return 0;
      const bt = parsePx(getComputedSafe(nid, 'border-top-width'));
      const bb = parsePx(getComputedSafe(nid, 'border-bottom-width'));
      return Math.max(0, Math.round(r.h - bt - bb));
    }

    get scrollWidth() {
      if (isScrollingRoot(this)) {
        return Math.round(Math.max(getViewportSize().width, getPageSize().width));
      }
      const nid = requireNodeId(this);
      const r = getPageRect(nid);
      const cw = this.clientWidth;
      if (!r) return cw;
      const bl = parsePx(getComputedSafe(nid, 'border-left-width'));
      const originX = r.x + bl;
      let maxRight = originX + cw;
      const kids = __anvil.children(nid) || [];
      for (let i = 0; i < kids.length; i++) {
        const kr = getPageRect(kids[i]);
        if (kr && kr.x + kr.w > maxRight) maxRight = kr.x + kr.w;
      }
      return Math.max(cw, Math.round(maxRight - originX));
    }

    get scrollHeight() {
      if (isScrollingRoot(this)) {
        return Math.round(Math.max(getViewportSize().height, getPageSize().height));
      }
      const nid = requireNodeId(this);
      const r = getPageRect(nid);
      const ch = this.clientHeight;
      if (!r) return ch;
      const bt = parsePx(getComputedSafe(nid, 'border-top-width'));
      const originY = r.y + bt;
      let maxBottom = originY + ch;
      const kids = __anvil.children(nid) || [];
      for (let i = 0; i < kids.length; i++) {
        const kr = getPageRect(kids[i]);
        if (kr && kr.y + kr.h > maxBottom) maxBottom = kr.y + kr.h;
      }
      return Math.max(ch, Math.round(maxBottom - originY));
    }

    get scrollLeft() {
      if (isScrollingRoot(this)) return getWindowScroll().x;
      const st = scrollState.get(this);
      return st ? st.left : 0;
    }
    set scrollLeft(v) {
      const x = Number(v);
      const targetX = Number.isFinite(x) ? x : 0;
      if (isScrollingRoot(this)) {
        const max = Math.max(0, this.scrollWidth - this.clientWidth);
        const clamped = Math.max(0, Math.min(max, targetX));
        if (typeof __anvil.scroll_to === 'function') {
          __anvil.scroll_to(clamped, getWindowScroll().y);
        }
        return;
      }
      let st = scrollState.get(this);
      if (!st) { st = { left: 0, top: 0 }; scrollState.set(this, st); }
      const max = Math.max(0, this.scrollWidth - this.clientWidth);
      const next = Math.max(0, Math.min(max, targetX));
      if (next !== st.left) {
        st.left = next;
        this.dispatchEvent(new Event('scroll', { bubbles: false, cancelable: false }));
      }
    }

    get scrollTop() {
      if (isScrollingRoot(this)) return getWindowScroll().y;
      const st = scrollState.get(this);
      return st ? st.top : 0;
    }
    set scrollTop(v) {
      const y = Number(v);
      const targetY = Number.isFinite(y) ? y : 0;
      if (isScrollingRoot(this)) {
        const max = Math.max(0, this.scrollHeight - this.clientHeight);
        const clamped = Math.max(0, Math.min(max, targetY));
        if (typeof __anvil.scroll_to === 'function') {
          __anvil.scroll_to(getWindowScroll().x, clamped);
        }
        return;
      }
      let st = scrollState.get(this);
      if (!st) { st = { left: 0, top: 0 }; scrollState.set(this, st); }
      const max = Math.max(0, this.scrollHeight - this.clientHeight);
      const next = Math.max(0, Math.min(max, targetY));
      if (next !== st.top) {
        st.top = next;
        this.dispatchEvent(new Event('scroll', { bubbles: false, cancelable: false }));
      }
    }

    scrollTo(xOrOpts, y) {
      if (xOrOpts && typeof xOrOpts === 'object') {
        if (xOrOpts.left !== undefined) this.scrollLeft = xOrOpts.left;
        if (xOrOpts.top !== undefined) this.scrollTop = xOrOpts.top;
      } else {
        if (xOrOpts !== undefined) this.scrollLeft = xOrOpts;
        if (y !== undefined) this.scrollTop = y;
      }
    }

    scroll(xOrOpts, y) { this.scrollTo(xOrOpts, y); }

    scrollBy(xOrOpts, y) {
      if (xOrOpts && typeof xOrOpts === 'object') {
        if (xOrOpts.left !== undefined) this.scrollLeft = this.scrollLeft + Number(xOrOpts.left);
        if (xOrOpts.top !== undefined) this.scrollTop = this.scrollTop + Number(xOrOpts.top);
      } else {
        if (xOrOpts !== undefined) this.scrollLeft = this.scrollLeft + Number(xOrOpts);
        if (y !== undefined) this.scrollTop = this.scrollTop + Number(y);
      }
    }

    scrollIntoView(arg = true) {
      const r = getPageRect(requireNodeId(this));
      if (!r || typeof __anvil.scroll_to !== 'function') return;
      const vp = getViewportSize();
      const sc = getWindowScroll();
      let block = 'start';
      if (typeof arg === 'boolean') block = arg ? 'start' : 'end';
      else if (arg && typeof arg === 'object' && arg.block) block = arg.block;

      let targetY = r.y;
      if (block === 'end') targetY = Math.max(0, r.y + r.h - vp.height);
      else if (block === 'center') targetY = Math.max(0, r.y + r.h / 2 - vp.height / 2);
      else if (block === 'nearest') {
        if (r.y >= sc.y && r.y + r.h <= sc.y + vp.height) return;
        targetY = r.y < sc.y ? r.y : Math.max(0, r.y + r.h - vp.height);
      }
      __anvil.scroll_to(sc.x, Math.max(0, targetY));
    }

    setPointerCapture(pointerId) {
      let s = pointerCaptures.get(this);
      if (!s) { s = new Set(); pointerCaptures.set(this, s); }
      s.add(Number(pointerId));
    }
    releasePointerCapture(pointerId) {
      const s = pointerCaptures.get(this);
      if (s) s.delete(Number(pointerId));
    }
    hasPointerCapture(pointerId) {
      const s = pointerCaptures.get(this);
      return Boolean(s && s.has(Number(pointerId)));
    }
  }
  installChildNodeMixin(Element.prototype);
  installNonDocumentTypeChildNodeMixin(Element.prototype);
  installParentNodeMixin(Element.prototype);
  define('Element', Element);

  // TreeWalker & NodeIterator
  const NodeFilter = Object.freeze({
    FILTER_ACCEPT: 1,
    FILTER_REJECT: 2,
    FILTER_SKIP: 3,
    SHOW_ALL: 0xFFFFFFFF,
    SHOW_ELEMENT: 0x1,
    SHOW_ATTRIBUTE: 0x2,
    SHOW_TEXT: 0x4,
    SHOW_CDATA_SECTION: 0x8,
    SHOW_ENTITY_REFERENCE: 0x10,
    SHOW_ENTITY: 0x20,
    SHOW_PROCESSING_INSTRUCTION: 0x40,
    SHOW_COMMENT: 0x80,
    SHOW_DOCUMENT: 0x100,
    SHOW_DOCUMENT_TYPE: 0x200,
    SHOW_DOCUMENT_FRAGMENT: 0x400,
    SHOW_NOTATION: 0x800,
  });
  define('NodeFilter', NodeFilter);

  const walkerState = new WeakMap();

  function filterNode(st, node) {
    if (st.active) {
      throw new DOMException('Filter is already active.', 'InvalidStateError');
    }
    const bit = 1 << (node.nodeType - 1);
    if ((st.whatToShow & bit) === 0) return NodeFilter.FILTER_SKIP;
    if (!st.filter) return NodeFilter.FILTER_ACCEPT;
    st.active = true;
    try {
      const fn = typeof st.filter === 'function' ? st.filter : st.filter.acceptNode;
      if (typeof fn !== 'function') throw new TypeError('NodeFilter.acceptNode is not callable');
      const receiver = typeof st.filter === 'function' ? undefined : st.filter;
      return Number(Reflect.apply(fn, receiver, [node])) & 0xffff;
    } finally {
      st.active = false;
    }
  }

  class TreeWalker {
    constructor(token, root, whatToShow, filter) {
      if (token !== internalToken) throw new TypeError('Illegal constructor');
      walkerState.set(this, {
        root,
        whatToShow: whatToShow >>> 0,
        filter: filter ?? null,
        currentNode: root,
        active: false,
      });
    }
    get root() { return walkerState.get(this).root; }
    get whatToShow() { return walkerState.get(this).whatToShow; }
    get filter() { return walkerState.get(this).filter; }
    get currentNode() { return walkerState.get(this).currentNode; }
    set currentNode(node) {
      if (!(node instanceof Node)) {
        throw new TypeError("Failed to set the 'currentNode' property on 'TreeWalker': parameter is not of type 'Node'.");
      }
      walkerState.get(this).currentNode = node;
    }

    parentNode() {
      const st = walkerState.get(this);
      let node = st.currentNode;
      while (node && node !== st.root) {
        node = node.parentNode;
        if (node && filterNode(st, node) === NodeFilter.FILTER_ACCEPT) {
          st.currentNode = node;
          return node;
        }
      }
      return null;
    }

    _traverseChildren(first) {
      const st = walkerState.get(this);
      let node = first ? st.currentNode.firstChild : st.currentNode.lastChild;
      while (node) {
        const res = filterNode(st, node);
        if (res === NodeFilter.FILTER_ACCEPT) {
          st.currentNode = node;
          return node;
        }
        if (res === NodeFilter.FILTER_SKIP) {
          const child = first ? node.firstChild : node.lastChild;
          if (child) { node = child; continue; }
        }
        while (node) {
          const sib = first ? node.nextSibling : node.previousSibling;
          if (sib) { node = sib; break; }
          const parent = node.parentNode;
          if (!parent || parent === st.root || parent === st.currentNode) return null;
          node = parent;
        }
      }
      return null;
    }

    firstChild() { return this._traverseChildren(true); }
    lastChild() { return this._traverseChildren(false); }

    _traverseSiblings(next) {
      const st = walkerState.get(this);
      let node = st.currentNode;
      if (node === st.root) return null;
      while (true) {
        let sib = next ? node.nextSibling : node.previousSibling;
        while (sib) {
          node = sib;
          const res = filterNode(st, node);
          if (res === NodeFilter.FILTER_ACCEPT) {
            st.currentNode = node;
            return node;
          }
          sib = next ? node.firstChild : node.lastChild;
          if (res === NodeFilter.FILTER_REJECT || !sib) {
            sib = next ? node.nextSibling : node.previousSibling;
          }
        }
        node = node.parentNode;
        if (!node || node === st.root) return null;
        if (filterNode(st, node) === NodeFilter.FILTER_ACCEPT) return null;
      }
    }

    nextSibling() { return this._traverseSiblings(true); }
    previousSibling() { return this._traverseSiblings(false); }

    previousNode() {
      const st = walkerState.get(this);
      let node = st.currentNode;
      while (node !== st.root) {
        let sib = node.previousSibling;
        while (sib) {
          node = sib;
          let res = filterNode(st, node);
          while (res !== NodeFilter.FILTER_REJECT && node.lastChild) {
            node = node.lastChild;
            res = filterNode(st, node);
          }
          if (res === NodeFilter.FILTER_ACCEPT) {
            st.currentNode = node;
            return node;
          }
          sib = node.previousSibling;
        }
        if (node === st.root || !node.parentNode) return null;
        node = node.parentNode;
        if (filterNode(st, node) === NodeFilter.FILTER_ACCEPT) {
          st.currentNode = node;
          return node;
        }
      }
      return null;
    }

    nextNode() {
      const st = walkerState.get(this);
      let node = st.currentNode;
      let res = NodeFilter.FILTER_ACCEPT;
      while (true) {
        while (res !== NodeFilter.FILTER_REJECT && node.firstChild) {
          node = node.firstChild;
          res = filterNode(st, node);
          if (res === NodeFilter.FILTER_ACCEPT) {
            st.currentNode = node;
            return node;
          }
        }
        let temp = node;
        let next = null;
        while (temp) {
          if (temp === st.root) return null;
          if (temp.nextSibling) { next = temp.nextSibling; break; }
          temp = temp.parentNode;
        }
        if (!next) return null;
        node = next;
        res = filterNode(st, node);
        if (res === NodeFilter.FILTER_ACCEPT) {
          st.currentNode = node;
          return node;
        }
      }
    }
  }
  define('TreeWalker', TreeWalker);

  const iterState = new WeakMap();
  const iterators = new Set();
  const expiredIterators = typeof FinalizationRegistry === 'function'
    ? new FinalizationRegistry(ref => iterators.delete(ref)) : null;

  // The cursor is live even if no traversal method is currently active.
  function retargetBeforeRemoval(node, root, cursor) {
    if (!node.contains(cursor.referenceNode)) return;
    if (cursor.pointerBeforeReferenceNode) {
      let next = node;
      while (next && next !== root && !next.nextSibling) next = next.parentNode;
      if (next && next !== root) { cursor.referenceNode = next.nextSibling; return; }
      cursor.pointerBeforeReferenceNode = false;
    }
    cursor.referenceNode = prevInTree(node, root);
  }

  function beforeRemoval(node) {
    for (const ref of iterators) {
      const iterator = ref.deref();
      if (!iterator) { iterators.delete(ref); continue; }
      const st = iterState.get(iterator);
      if (node === st.root || !st.root.contains(node)) continue;
      retargetBeforeRemoval(node, st.root, st);
      if (st.candidate) retargetBeforeRemoval(node, st.root, st.candidate);
    }
  }

  function nextInTree(node, root) {
    if (node.firstChild) return node.firstChild;
    let cur = node;
    while (cur && cur !== root) {
      if (cur.nextSibling) return cur.nextSibling;
      cur = cur.parentNode;
    }
    return null;
  }

  function prevInTree(node, root) {
    if (node === root) return null;
    if (node.previousSibling) {
      let cur = node.previousSibling;
      while (cur.lastChild) cur = cur.lastChild;
      return cur;
    }
    return node.parentNode;
  }

  class NodeIterator {
    constructor(token, root, whatToShow, filter) {
      if (token !== internalToken) throw new TypeError('Illegal constructor');
      if (typeof WeakRef !== 'undefined') {
        const ref = new WeakRef(this);
        iterators.add(ref);
        expiredIterators?.register(this, ref);
      }
      iterState.set(this, {
        root,
        referenceNode: root,
        pointerBeforeReferenceNode: true,
        whatToShow: whatToShow >>> 0,
        filter: filter ?? null,
        active: false,
      });
    }
    get root() { return iterState.get(this).root; }
    get referenceNode() { return iterState.get(this).referenceNode; }
    get pointerBeforeReferenceNode() { return iterState.get(this).pointerBeforeReferenceNode; }
    get whatToShow() { return iterState.get(this).whatToShow; }
    get filter() { return iterState.get(this).filter; }

    _traverse(forward) {
      const st = iterState.get(this);
      if (st.active) throw new DOMException('Filter is already active.', 'InvalidStateError');
      const cursor = {referenceNode:st.referenceNode, pointerBeforeReferenceNode:st.pointerBeforeReferenceNode};
      st.candidate = cursor;
      try {
        while (true) {
          if (forward !== cursor.pointerBeforeReferenceNode) {
            const move = forward ? nextInTree : prevInTree;
            cursor.referenceNode = move(cursor.referenceNode, st.root);
            if (!cursor.referenceNode) return null;
          }
          cursor.pointerBeforeReferenceNode = !forward;
          const filtered = cursor.referenceNode;
          if (filterNode(st, filtered) === NodeFilter.FILTER_ACCEPT) {
            st.referenceNode = cursor.referenceNode;
            st.pointerBeforeReferenceNode = cursor.pointerBeforeReferenceNode;
            return filtered;
          }
        }
      } finally {
        st.candidate = null;
      }
    }

    nextNode() { return this._traverse(true); }
    previousNode() { return this._traverse(false); }
    detach() {}
  }
  define('NodeIterator', NodeIterator);

  // Range & Selection
  const rangeState = new WeakMap();

  function nodeLength(node) {
    const nt = node.nodeType;
    if (nt === 3 || nt === 8) return node.data.length;
    if (nt === 2) return node.value.length;
    if (nt === 10) return 0;
    return (__anvil.children(id(node)) || []).length;
  }

  function childIndex(node) {
    const p = node.parentNode;
    if (!p) return -1;
    const kids = __anvil.children(id(p)) || [];
    return kids.indexOf(id(node));
  }

  function compareBoundary(nodeA, offA, nodeB, offB) {
    if (nodeA === nodeB) {
      return offA < offB ? -1 : offA > offB ? 1 : 0;
    }
    const pos = nodeA.compareDocumentPosition(nodeB);
    if (pos & Node.DOCUMENT_POSITION_FOLLOWING) {
      if (pos & Node.DOCUMENT_POSITION_CONTAINED_BY) {
        // nodeB is descendant of nodeA
        let child = nodeB;
        while (child.parentNode && child.parentNode !== nodeA) child = child.parentNode;
        return childIndex(child) < offA ? 1 : -1;
      }
      return -1;
    }
    if (pos & Node.DOCUMENT_POSITION_PRECEDING) {
      if (pos & Node.DOCUMENT_POSITION_CONTAINS) {
        // nodeA is descendant of nodeB
        let child = nodeA;
        while (child.parentNode && child.parentNode !== nodeB) child = child.parentNode;
        return childIndex(child) < offB ? -1 : 1;
      }
      return 1;
    }
    return 0;
  }

  function validateBoundary(node, offset) {
    if (!(node instanceof Node)) {
      throw new TypeError("parameter 1 is not of type 'Node'.");
    }
    if (node.nodeType === 10) {
      throw new DOMException('Cannot set boundary point on a DocumentType node.', 'InvalidNodeTypeError');
    }
    const off = offset >>> 0;
    if (off > nodeLength(node)) {
      throw new DOMException(`The offset ${off} is larger than the node's length.`, 'IndexSizeError');
    }
    return off;
  }

  class AbstractRange {
    constructor(token, init) {
      if (token !== internalToken) throw new TypeError('Illegal constructor');
      rangeState.set(this, {
        startContainer: init.startContainer,
        startOffset: init.startOffset,
        endContainer: init.endContainer,
        endOffset: init.endOffset,
      });
    }
    get startContainer() { return rangeState.get(this).startContainer; }
    get startOffset() { return rangeState.get(this).startOffset; }
    get endContainer() { return rangeState.get(this).endContainer; }
    get endOffset() { return rangeState.get(this).endOffset; }
    get collapsed() {
      const s = rangeState.get(this);
      return s.startContainer === s.endContainer && s.startOffset === s.endOffset;
    }
  }
  define('AbstractRange', AbstractRange);

  class StaticRange extends AbstractRange {
    constructor(init) {
      if (!init || typeof init !== 'object') {
        throw new TypeError("Failed to construct 'StaticRange': 1 argument required.");
      }
      const { startContainer, startOffset, endContainer, endOffset } = init;
      if (!(startContainer instanceof Node) || !(endContainer instanceof Node)) {
        throw new TypeError("Failed to construct 'StaticRange': containers must be Nodes.");
      }
      if (startContainer.nodeType === 10 || endContainer.nodeType === 10 ||
          startContainer.nodeType === 2 || endContainer.nodeType === 2) {
        throw new DOMException('Invalid container node type for StaticRange.', 'InvalidNodeTypeError');
      }
      super(internalToken, {
        startContainer,
        startOffset: startOffset >>> 0,
        endContainer,
        endOffset: endOffset >>> 0,
      });
    }
  }
  define('StaticRange', StaticRange);

  class Range extends AbstractRange {
    constructor() {
      const doc = getMainDoc();
      super(internalToken, {
        startContainer: doc,
        startOffset: 0,
        endContainer: doc,
        endOffset: 0,
      });
    }

    get commonAncestorContainer() {
      const s = rangeState.get(this);
      let container = s.startContainer;
      while (container && !container.contains(s.endContainer)) {
        container = container.parentNode;
      }
      return container || s.startContainer;
    }

    setStart(node, offset) {
      const off = validateBoundary(node, offset);
      const s = rangeState.get(this);
      s.startContainer = node;
      s.startOffset = off;
      if (
        node.getRootNode() !== s.endContainer.getRootNode() ||
        compareBoundary(node, off, s.endContainer, s.endOffset) > 0
      ) {
        s.endContainer = node;
        s.endOffset = off;
      }
    }

    setEnd(node, offset) {
      const off = validateBoundary(node, offset);
      const s = rangeState.get(this);
      s.endContainer = node;
      s.endOffset = off;
      if (
        node.getRootNode() !== s.startContainer.getRootNode() ||
        compareBoundary(node, off, s.startContainer, s.startOffset) < 0
      ) {
        s.startContainer = node;
        s.startOffset = off;
      }
    }

    setStartBefore(node) {
      if (!(node instanceof Node)) throw new TypeError("parameter 1 is not of type 'Node'.");
      if (!node.parentNode) throw new DOMException('The given Node has no parent.', 'InvalidNodeTypeError');
      this.setStart(node.parentNode, childIndex(node));
    }

    setStartAfter(node) {
      if (!(node instanceof Node)) throw new TypeError("parameter 1 is not of type 'Node'.");
      if (!node.parentNode) throw new DOMException('The given Node has no parent.', 'InvalidNodeTypeError');
      this.setStart(node.parentNode, childIndex(node) + 1);
    }

    setEndBefore(node) {
      if (!(node instanceof Node)) throw new TypeError("parameter 1 is not of type 'Node'.");
      if (!node.parentNode) throw new DOMException('The given Node has no parent.', 'InvalidNodeTypeError');
      this.setEnd(node.parentNode, childIndex(node));
    }

    setEndAfter(node) {
      if (!(node instanceof Node)) throw new TypeError("parameter 1 is not of type 'Node'.");
      if (!node.parentNode) throw new DOMException('The given Node has no parent.', 'InvalidNodeTypeError');
      this.setEnd(node.parentNode, childIndex(node) + 1);
    }

    collapse(toStart = false) {
      const s = rangeState.get(this);
      if (toStart) {
        s.endContainer = s.startContainer;
        s.endOffset = s.startOffset;
      } else {
        s.startContainer = s.endContainer;
        s.startOffset = s.endOffset;
      }
    }

    selectNode(node) {
      if (!(node instanceof Node)) throw new TypeError("parameter 1 is not of type 'Node'.");
      if (!node.parentNode) throw new DOMException('The given Node has no parent.', 'InvalidNodeTypeError');
      const idx = childIndex(node);
      const s = rangeState.get(this);
      s.startContainer = node.parentNode;
      s.startOffset = idx;
      s.endContainer = node.parentNode;
      s.endOffset = idx + 1;
    }

    selectNodeContents(node) {
      if (!(node instanceof Node)) throw new TypeError("parameter 1 is not of type 'Node'.");
      if (node.nodeType === 10) throw new DOMException('Cannot select DocumentType contents.', 'InvalidNodeTypeError');
      const s = rangeState.get(this);
      s.startContainer = node;
      s.startOffset = 0;
      s.endContainer = node;
      s.endOffset = nodeLength(node);
    }

    compareBoundaryPoints(how, sourceRange) {
      if (!(sourceRange instanceof Range)) {
        throw new TypeError("parameter 2 is not of type 'Range'.");
      }
      const a = rangeState.get(this);
      const b = rangeState.get(sourceRange);
      if (a.startContainer.getRootNode() !== b.startContainer.getRootNode()) {
        throw new DOMException('Ranges are not in the same tree.', 'WrongDocumentError');
      }
      switch (how) {
        case Range.START_TO_START: return compareBoundary(a.startContainer, a.startOffset, b.startContainer, b.startOffset);
        case Range.START_TO_END: return compareBoundary(a.endContainer, a.endOffset, b.startContainer, b.startOffset);
        case Range.END_TO_END: return compareBoundary(a.endContainer, a.endOffset, b.endContainer, b.endOffset);
        case Range.END_TO_START: return compareBoundary(a.startContainer, a.startOffset, b.endContainer, b.endOffset);
        default: throw new DOMException('Unsupported comparison type.', 'NotSupportedError');
      }
    }

    comparePoint(node, offset) {
      const off = validateBoundary(node, offset);
      const s = rangeState.get(this);
      if (node.getRootNode() !== s.startContainer.getRootNode()) {
        throw new DOMException('Node is in a different tree.', 'WrongDocumentError');
      }
      if (compareBoundary(node, off, s.startContainer, s.startOffset) < 0) return -1;
      if (compareBoundary(node, off, s.endContainer, s.endOffset) > 0) return 1;
      return 0;
    }

    isPointInRange(node, offset) {
      const off = validateBoundary(node, offset);
      const s = rangeState.get(this);
      if (node.getRootNode() !== s.startContainer.getRootNode()) return false;
      return this.comparePoint(node, off) === 0;
    }

    intersectsNode(node) {
      if (!(node instanceof Node)) throw new TypeError("parameter 1 is not of type 'Node'.");
      const s = rangeState.get(this);
      if (node.getRootNode() !== s.startContainer.getRootNode()) return false;
      const parent = node.parentNode;
      if (!parent) return true;
      const idx = childIndex(node);
      return (
        compareBoundary(parent, idx, s.endContainer, s.endOffset) < 0 &&
        compareBoundary(parent, idx + 1, s.startContainer, s.startOffset) > 0
      );
    }

    cloneRange() {
      const s = rangeState.get(this);
      const r = new Range();
      const rs = rangeState.get(r);
      rs.startContainer = s.startContainer;
      rs.startOffset = s.startOffset;
      rs.endContainer = s.endContainer;
      rs.endOffset = s.endOffset;
      return r;
    }

    deleteContents() {
      const s = rangeState.get(this);
      if (this.collapsed) return;
      if (s.startContainer === s.endContainer) {
        if (s.startContainer.nodeType === 3 || s.startContainer.nodeType === 8) {
          s.startContainer.deleteData(s.startOffset, s.endOffset - s.startOffset);
          this.collapse(true);
          return;
        }
        const kids = Array.from(s.startContainer.childNodes).slice(s.startOffset, s.endOffset);
        for (let i = 0; i < kids.length; i++) s.startContainer.removeChild(kids[i]);
        this.collapse(true);
        return;
      }
      this.extractContents();
    }

    extractContents() {
      const s = rangeState.get(this);
      const doc = s.startContainer.nodeType === 9 ? s.startContainer : (s.startContainer.ownerDocument || getMainDoc());
      const frag = doc.createDocumentFragment();
      if (this.collapsed) return frag;

      if (s.startContainer === s.endContainer) {
        if (s.startContainer.nodeType === 3 || s.startContainer.nodeType === 8) {
          const text = s.startContainer.substringData(s.startOffset, s.endOffset - s.startOffset);
          s.startContainer.deleteData(s.startOffset, s.endOffset - s.startOffset);
          frag.appendChild(s.startContainer.nodeType === 3 ? doc.createTextNode(text) : doc.createComment(text));
          this.collapse(true);
          return frag;
        }
        const kids = Array.from(s.startContainer.childNodes).slice(s.startOffset, s.endOffset);
        for (let i = 0; i < kids.length; i++) frag.appendChild(kids[i]);
        this.collapse(true);
        return frag;
      }

      const common = this.commonAncestorContainer;
      // Split partial text containers at boundaries
      let startNode = s.startContainer;
      let startOff = s.startOffset;
      let endNode = s.endContainer;
      let endOff = s.endOffset;

      if (startNode.nodeType === 3 && startOff > 0) {
        startNode = startNode.splitText(startOff);
        startOff = 0;
      }
      if (endNode.nodeType === 3 && endOff < endNode.data.length) {
        endNode.splitText(endOff);
      }

      // Collect top-level children of common ancestor that overlap the range
      const kids = Array.from(common.childNodes);
      for (let i = 0; i < kids.length; i++) {
        const k = kids[i];
        const beforeStart = compareBoundary(common, i + 1, startNode, startOff) <= 0;
        const afterEnd = compareBoundary(common, i, endNode, endOff) >= 0;
        if (beforeStart || afterEnd) continue;
        frag.appendChild(k);
      }

      s.startContainer = common;
      s.startOffset = 0;
      s.endContainer = common;
      s.endOffset = 0;
      return frag;
    }

    cloneContents() {
      const s = rangeState.get(this);
      const doc = s.startContainer.nodeType === 9 ? s.startContainer : (s.startContainer.ownerDocument || getMainDoc());
      const frag = doc.createDocumentFragment();
      if (this.collapsed) return frag;

      if (s.startContainer === s.endContainer) {
        if (s.startContainer.nodeType === 3 || s.startContainer.nodeType === 8) {
          const text = s.startContainer.substringData(s.startOffset, s.endOffset - s.startOffset);
          frag.appendChild(s.startContainer.nodeType === 3 ? doc.createTextNode(text) : doc.createComment(text));
          return frag;
        }
        const kids = Array.from(s.startContainer.childNodes).slice(s.startOffset, s.endOffset);
        for (let i = 0; i < kids.length; i++) frag.appendChild(kids[i].cloneNode(true));
        return frag;
      }

      const common = this.commonAncestorContainer;
      const kids = Array.from(common.childNodes);
      for (let i = 0; i < kids.length; i++) {
        const k = kids[i];
        if (!this.intersectsNode(k)) continue;
        if (k.nodeType === 3) {
          const st = k === s.startContainer ? s.startOffset : 0;
          const en = k === s.endContainer ? s.endOffset : k.data.length;
          frag.appendChild(doc.createTextNode(k.data.slice(st, en)));
        } else {
          frag.appendChild(k.cloneNode(true));
        }
      }
      return frag;
    }

    insertNode(node) {
      if (!(node instanceof Node)) throw new TypeError("parameter 1 is not of type 'Node'.");
      const s = rangeState.get(this);
      if (s.startContainer.nodeType === 3) {
        const parent = s.startContainer.parentNode;
        if (!parent) throw new DOMException('Text node has no parent.', 'HierarchyRequestError');
        const ref = s.startOffset === 0 ? s.startContainer : s.startContainer.splitText(s.startOffset);
        parent.insertBefore(node, ref);
        return;
      }
      const ref = s.startContainer.childNodes.item(s.startOffset);
      s.startContainer.insertBefore(node, ref);
    }

    surroundContents(newParent) {
      if (!(newParent instanceof Node)) throw new TypeError("parameter 1 is not of type 'Node'.");
      if (newParent.nodeType === 3 || newParent.nodeType === 8 || newParent.nodeType === 9 || newParent.nodeType === 10 || newParent.nodeType === 11) {
        throw new DOMException('Invalid newParent node type.', 'InvalidNodeTypeError');
      }
      const frag = this.extractContents();
      while (newParent.firstChild) newParent.removeChild(newParent.firstChild);
      this.insertNode(newParent);
      newParent.appendChild(frag);
      this.selectNode(newParent);
    }

    createContextualFragment(html) {
      const s = rangeState.get(this);
      let ctx = s.startContainer;
      if (ctx.nodeType !== 1) ctx = ctx.parentElement;
      const tag = ctx && ctx.nodeType === 1 && ctx.localName !== 'html' ? ctx.localName : 'body';
      return parseHtmlFragmentInContext(tag, html, s.startContainer);
    }

    toString() {
      const s = rangeState.get(this);
      if (this.collapsed) return '';
      if (s.startContainer === s.endContainer && s.startContainer.nodeType === 3) {
        return s.startContainer.data.slice(s.startOffset, s.endOffset);
      }
      const common = this.commonAncestorContainer;
      const nodes = walkSubtree(common);
      let out = '';
      for (let i = 0; i < nodes.length; i++) {
        const n = nodes[i];
        if (n.nodeType !== 3) continue;
        if (n === s.startContainer) {
          out += n.data.slice(s.startOffset);
        } else if (n === s.endContainer) {
          out += n.data.slice(0, s.endOffset);
        } else if (this.intersectsNode(n)) {
          out += n.data;
        }
      }
      return out;
    }

    getBoundingClientRect() {
      const s = rangeState.get(this);
      const el = s.startContainer.nodeType === 1 ? s.startContainer : s.startContainer.parentElement;
      return el ? el.getBoundingClientRect() : new DOMRect(0, 0, 0, 0);
    }

    getClientRects() {
      const r = this.getBoundingClientRect();
      return new DOMRectList(internalToken, r.width || r.height ? [r] : []);
    }

    detach() {}
  }

  for (const [k, v] of [
    ['START_TO_START', 0], ['START_TO_END', 1], ['END_TO_END', 2], ['END_TO_START', 3],
  ]) {
    const desc = { value: v, writable: false, enumerable: true, configurable: false };
    Object.defineProperty(Range, k, desc);
    Object.defineProperty(Range.prototype, k, desc);
  }
  define('Range', Range);

  const selState = new WeakMap();

  class Selection {
    constructor(token) {
      if (token !== internalToken) throw new TypeError('Illegal constructor');
      selState.set(this, {
        range: null,
        anchorNode: null,
        anchorOffset: 0,
        focusNode: null,
        focusOffset: 0,
        direction: 'none',
      });
    }
    get anchorNode() { return selState.get(this).anchorNode; }
    get anchorOffset() { return selState.get(this).anchorOffset; }
    get focusNode() { return selState.get(this).focusNode; }
    get focusOffset() { return selState.get(this).focusOffset; }
    get rangeCount() { return selState.get(this).range ? 1 : 0; }
    get isCollapsed() {
      const s = selState.get(this);
      return !s.range || s.range.collapsed;
    }
    get type() {
      const s = selState.get(this);
      if (!s.range) return 'None';
      return s.range.collapsed ? 'Caret' : 'Range';
    }
    get direction() { return selState.get(this).direction; }

    getRangeAt(index) {
      const s = selState.get(this);
      if ((index >>> 0) !== 0 || !s.range) {
        throw new DOMException(`${index} is not a valid index.`, 'IndexSizeError');
      }
      return s.range;
    }

    addRange(range) {
      if (!(range instanceof Range)) throw new TypeError("parameter 1 is not of type 'Range'.");
      const s = selState.get(this);
      if (s.range) return; // single-range selection per spec
      s.range = range;
      s.anchorNode = range.startContainer;
      s.anchorOffset = range.startOffset;
      s.focusNode = range.endContainer;
      s.focusOffset = range.endOffset;
      s.direction = range.collapsed ? 'none' : 'forward';
    }

    removeRange(range) {
      const s = selState.get(this);
      if (s.range !== range) {
        throw new DOMException('The given Range is not in the Selection.', 'NotFoundError');
      }
      this.removeAllRanges();
    }

    removeAllRanges() {
      const s = selState.get(this);
      s.range = null;
      s.anchorNode = null;
      s.anchorOffset = 0;
      s.focusNode = null;
      s.focusOffset = 0;
      s.direction = 'none';
    }

    empty() { this.removeAllRanges(); }

    collapse(node, offset = 0) {
      if (node === null || node === undefined) {
        this.removeAllRanges();
        return;
      }
      const r = new Range();
      r.setStart(node, offset);
      r.collapse(true);
      this.removeAllRanges();
      this.addRange(r);
    }

    setPosition(node, offset = 0) { this.collapse(node, offset); }

    collapseToStart() {
      const s = selState.get(this);
      if (!s.range) throw new DOMException('There is no selection to collapse.', 'InvalidStateError');
      this.collapse(s.range.startContainer, s.range.startOffset);
    }

    collapseToEnd() {
      const s = selState.get(this);
      if (!s.range) throw new DOMException('There is no selection to collapse.', 'InvalidStateError');
      this.collapse(s.range.endContainer, s.range.endOffset);
    }

    extend(node, offset = 0) {
      const s = selState.get(this);
      if (!s.range) throw new DOMException('There is no selection to extend.', 'InvalidStateError');
      this.setBaseAndExtent(s.anchorNode, s.anchorOffset, node, offset);
    }

    setBaseAndExtent(anchorNode, anchorOffset, focusNode, focusOffset) {
      const aOff = validateBoundary(anchorNode, anchorOffset);
      const fOff = validateBoundary(focusNode, focusOffset);
      const r = new Range();
      const cmp = compareBoundary(anchorNode, aOff, focusNode, fOff);
      if (cmp <= 0) {
        r.setStart(anchorNode, aOff);
        r.setEnd(focusNode, fOff);
      } else {
        r.setStart(focusNode, fOff);
        r.setEnd(anchorNode, aOff);
      }
      const s = selState.get(this);
      s.range = r;
      s.anchorNode = anchorNode;
      s.anchorOffset = aOff;
      s.focusNode = focusNode;
      s.focusOffset = fOff;
      s.direction = cmp < 0 ? 'forward' : cmp > 0 ? 'backward' : 'none';
    }

    selectAllChildren(node) {
      const r = new Range();
      r.selectNodeContents(node);
      this.removeAllRanges();
      this.addRange(r);
    }

    deleteFromDocument() {
      const s = selState.get(this);
      if (s.range) s.range.deleteContents();
    }

    containsNode(node, allowPartialContainment = false) {
      if (!(node instanceof Node)) throw new TypeError("parameter 1 is not of type 'Node'.");
      const s = selState.get(this);
      if (!s.range) return false;
      if (allowPartialContainment) return s.range.intersectsNode(node);
      const parent = node.parentNode;
      if (!parent) return false;
      const idx = childIndex(node);
      return (
        compareBoundary(parent, idx, s.range.startContainer, s.range.startOffset) >= 0 &&
        compareBoundary(parent, idx + 1, s.range.endContainer, s.range.endOffset) <= 0
      );
    }

    toString() {
      const s = selState.get(this);
      return s.range ? s.range.toString() : '';
    }
  }
  define('Selection', Selection);

  // DOMImplementation, Document, HTMLDocument, XMLDocument
  class DOMImplementation {
    constructor(token, doc) {
      if (token !== internalToken) throw new TypeError('Illegal constructor');
      this._doc = doc;
    }
    hasFeature() { return true; }
    createDocumentType(qualifiedName, publicId = '', systemId = '') {
      validateName(qualifiedName, 'createDocumentType');
      // A fragment would be flattened when attached to the new XML
      // document. Obtain a real native doctype node, then set its metadata.
      const fragment = __anvil.parse_document("<!doctype html>");
      const nid = __anvil.children(fragment).find(n => normalizeNodeType(__anvil.node_type(n)) === 10);
      if (nid !== undefined) __anvil.remove(nid);
      const node = new DocumentType(internalToken, nid, {
        name: String(qualifiedName), publicId: String(publicId), systemId: String(systemId)
      });
      getMeta(node).ownerDocument = this._doc;
      return node;
    }
    createHTMLDocument(title) {
      const fragId = __anvil.create_fragment();
      const doc = createDetachedDocument(fragId, 'text/html', true);
      const dt = this.createDocumentType('html');
      if (id(dt) !== null) doc.appendChild(dt);
      const html = doc.createElement('html');
      const head = doc.createElement('head');
      const body = doc.createElement('body');
      html.appendChild(head);
      html.appendChild(body);
      doc.appendChild(html);
      if (title !== undefined) {
        const t = doc.createElement('title');
        t.textContent = String(title);
        head.appendChild(t);
      }
      return doc;
    }
    createDocument(namespaceURI, qualifiedName, doctype = null) {
      const fragId = __anvil.create_fragment();
      const contentType =
        namespaceURI === SVG_NS
          ? 'image/svg+xml'
          : namespaceURI === HTML_NS
            ? 'application/xhtml+xml'
            : 'application/xml';
      const doc = createDetachedDocument(fragId, contentType, false);
      if (doctype) doc.appendChild(doctype);
      if (qualifiedName) {
        const el = doc.createElementNS(namespaceURI, qualifiedName);
        doc.appendChild(el);
      }
      return doc;
    }
  }
  define('DOMImplementation', DOMImplementation);

  function createDetachedDocument(fragId, contentType, isHtmlDoc) {
    detachedDocIds.add(fragId);
    const Ctor = isHtmlDoc ? HTMLDocument : XMLDocument;
    const doc = new Ctor(internalToken, fragId);
    const m = getMeta(doc);
    m.contentType = contentType;
    m.isHtmlDoc = isHtmlDoc;
    m.readyState = 'complete';
    m.detached = true;
    return doc;
  }

  function resolveUrl(rel, base) {
    if (typeof __anvil._url_resolve === 'function') {
      const resolved = __anvil._url_resolve(String(rel), base || null);
      if (resolved) return resolved;
    } else if (typeof __anvil.url_parse === 'function') {
      const parsed = __anvil.url_parse(String(rel), base || null);
      if (parsed && parsed.href) return parsed.href;
    }
    return String(rel);
  }

  function setStreamDirty(st, dirty) {
    if (st.dirty === dirty) return;
    st.dirty = dirty;
    dirtyDocStreams += dirty ? 1 : -1;
  }

  function clearDocumentChildren(doc) {
    const nid = requireNodeId(doc);
    const kids = (__anvil.children(nid) || []).slice();
    for (let i = 0; i < kids.length; i++) {
      const child = wrap(kids[i]);
      if (child && iterators.size) beforeRemoval(child);
      __anvil.remove(kids[i]);
      if (child && I.removeLocalFrame && child instanceof win.HTMLIFrameElement) {
        I.removeLocalFrame(child);
      }
    }
    const m = getMeta(doc);
    if (m.cachedDoctype) m.cachedDoctype = null;
    if (kids.length > 0) scheduleMutations();
  }

  function ensureHtmlDocumentSkeleton(doc) {
    if (!doc.documentElement || doc.documentElement.namespaceURI !== HTML_NS || doc.documentElement.localName !== 'html') {
      const existing = Array.from(doc.childNodes);
      const html = doc.createElement('html');
      const head = doc.createElement('head');
      const body = doc.createElement('body');
      html.appendChild(head);
      html.appendChild(body);
      for (let i = 0; i < existing.length; i++) {
        const n = existing[i];
        if (n.nodeType !== 10) body.appendChild(n);
      }
      doc.appendChild(html);
    } else {
      if (!doc.head) {
        const h = doc.createElement('head');
        doc.documentElement.insertBefore(h, doc.documentElement.firstChild);
      }
      if (!doc.body) {
        doc.documentElement.appendChild(doc.createElement('body'));
      }
    }
  }

  function parseDocumentTree(src, scripting) {
    const parsed = __anvil.parse_document(src, scripting, true);
    return Array.isArray(parsed) ? parsed : [parsed, false];
  }

  function parseIntoDocument(doc, src) {
    const docId = requireNodeId(doc);
    clearDocumentChildren(doc);
    const [fragId, quirks] = parseDocumentTree(src, documentScriptsEnabled(doc));
    getMeta(doc).quirks = quirks;
    __anvil.insert(docId, fragId, null);
    ensureHtmlDocumentSkeleton(doc);
    setSubtreeOwnerDoc(doc, doc);
    scheduleMutations();
  }

  function flushDocStream(doc) {
    if (dirtyDocStreams === 0) return;
    const st = docStreams.get(doc);
    if (!st || !st.dirty) return;
    setStreamDirty(st, false);
    st.materialized = true;
    const src = st.chunks.length === 1 ? st.chunks[0] : st.chunks.join('');
    if (st.open) {
      st.chunks = src ? [src] : [];
      st.totalLen = src.length;
    } else {
      st.chunks = [];
      st.totalLen = 0;
    }
    parseIntoDocument(doc, src);
  }

  function isElementOfClass(el, tag) {
    return el.nodeType === 1 && el.namespaceURI === HTML_NS && el.localName === tag;
  }

  class Document extends Node {
    constructor(token, nodeId) {
      if (token === internalToken) {
        super(internalToken, nodeId);
      } else {
        const fragId = __anvil.create_fragment();
        detachedDocIds.add(fragId);
        super(internalToken, fragId);
        const m = getMeta(this);
        m.contentType = 'application/xml';
        m.isHtmlDoc = false;
        m.readyState = 'complete';
        m.detached = true;
      }
    }

    get nodeType() { return 9; }
    get nodeName() { return '#document'; }

    get documentElement() { return this.firstElementChild; }

    get head() {
      const root = this.documentElement;
      if (!root) return null;
      for (let cur = root.firstElementChild; cur; cur = cur.nextElementSibling) {
        if (isElementOfClass(cur, 'head')) return cur;
      }
      return null;
    }

    get body() {
      const root = this.documentElement;
      if (!root) return null;
      for (let cur = root.firstElementChild; cur; cur = cur.nextElementSibling) {
        if (isElementOfClass(cur, 'body') || isElementOfClass(cur, 'frameset')) return cur;
      }
      return null;
    }
    set body(val) {
      if (val !== null && !(val instanceof Element && (val.localName === 'body' || val.localName === 'frameset'))) {
        throw new DOMException("The new body element is of type invalid.", 'HierarchyRequestError');
      }
      const current = this.body;
      if (current === val) return;
      const root = this.documentElement;
      if (!root) {
        throw new DOMException('No documentElement.', 'HierarchyRequestError');
      }
      if (current) root.replaceChild(val, current);
      else root.appendChild(val);
    }

    get doctype() {
      flushDocStream(this);
      const kids = __anvil.children(requireNodeId(this)) || [];
      for (let i = 0; i < kids.length; i++) {
        if (normalizeNodeType(__anvil.node_type(kids[i])) === 10) return wrap(kids[i]);
      }
      if (id(this) === 0 && !getMeta(this).streamOpened && typeof __anvil.doctype === 'function') {
        const dt = __anvil.doctype();
        if (dt === null || dt === undefined) return null;
        if (typeof dt === 'number') return wrap(dt);
        if (typeof dt === 'object') {
          if (typeof dt.id === 'number') {
            const wrapped = wrap(dt.id);
            if (wrapped) {
              getMeta(wrapped).doctype = {
                name: String(dt.name ?? ''),
                publicId: String(dt.publicId ?? dt.public_id ?? ''),
                systemId: String(dt.systemId ?? dt.system_id ?? ''),
              };
              return wrapped;
            }
          }
          const m = getMeta(this);
          if (!m.cachedDoctype) {
            m.cachedDoctype = new DocumentType(internalToken, undefined, dt);
          }
          return m.cachedDoctype;
        }
      }
      return null;
    }

    get title() {
      const el = findByTagName(this, 'title')[0];
      if (!el) return '';
      return el.textContent.replace(/[\t\n\f\r ]+/g, ' ').trim();
    }
    set title(v) {
      const text = String(v ?? '');
      let el = findByTagName(this, 'title')[0];
      if (!el) {
        const h = this.head;
        if (!h) return;
        el = this.createElement('title');
        h.appendChild(el);
      }
      el.textContent = text;
    }

    get URL() {
      if (getMeta(this).detached) return 'about:blank';
      return (typeof __anvil.location === 'function' && __anvil.location()) || 'about:blank';
    }
    get documentURI() { return this.URL; }

    get baseURI() {
      flushDocStream(this);
      const curUrl = this.URL;
      const nid = id(this);
      if (nid !== null && typeof __anvil._base_href === 'function') {
        const m = getMeta(this);
        const ver = typeof __anvil._doc_ver === 'function' ? __anvil._doc_ver() : -1;
        if (ver !== -1 && m._baseVer === ver && m._baseDocUrl === curUrl) {
          return m._baseURI;
        }
        const rawHref = __anvil._base_href(nid);
        const out = rawHref !== null && rawHref !== undefined ? resolveUrl(rawHref, curUrl) : curUrl;
        if (ver !== -1) {
          m._baseVer = ver;
          m._baseDocUrl = curUrl;
          m._baseURI = out;
        }
        return out;
      }
      const base = findByTagName(this, 'base').find((b) => b.hasAttribute('href'));
      if (base) return resolveUrl(base.getAttribute('href'), curUrl);
      return curUrl;
    }

    get domain() {
      if (typeof __anvil.url_parse === 'function') {
        const p = __anvil.url_parse(this.URL, null);
        if (p && p.hostname) return p.hostname;
      }
      return '';
    }

    get referrer() { return I.referrer || ''; }
    get compatMode() {
      flushDocStream(this);
      const meta = getMeta(this);
      return meta.quirks ? 'BackCompat' : 'CSS1Compat';
    }
    get characterSet() { return getMeta(this).characterSet || 'UTF-8'; }
    get charset() { return this.characterSet; }
    get inputEncoding() { return this.characterSet; }
    get contentType() { return getMeta(this).contentType || 'text/html'; }
    get readyState() { return getMeta(this).readyState || 'loading'; }
    get hidden() { return false; }
    get visibilityState() { return 'visible'; }
    get defaultView() { return getMeta(this).detached ? null : win; }
    get scrollingElement() { return this.documentElement; }
    get currentScript() {
      const m = getMeta(this);
      if (m.currentScript !== undefined && m.currentScript !== null) return m.currentScript;
      return this === win.document ? (I.currentScript || null) : null;
    }

    get activeElement() {
      if (getMeta(this).detached) return null;
      if (typeof __anvil.focused === 'function') {
        const fid = __anvil.focused();
        if (fid !== null && fid !== undefined) {
          let cur = wrap(fid);
          if (cur && cur.isConnected) {
            // Retarget out of shadow roots
            while (cur) {
              const r = cur.getRootNode();
              if (shadowMeta.has(r)) cur = shadowMeta.get(r).host;
              else break;
            }
            return cur;
          }
        }
      }
      return this.body || this.documentElement || null;
    }

    get cookie() {
      if (getMeta(this).detached || typeof __anvil.cookie !== 'function') return '';
      return __anvil.cookie() || '';
    }
    set cookie(v) {
      if (getMeta(this).detached || typeof __anvil.set_cookie !== 'function') return;
      __anvil.set_cookie(String(v));
    }

    get implementation() {
      const m = getMeta(this);
      if (!m.implementation) m.implementation = new DOMImplementation(internalToken, this);
      return m.implementation;
    }

    get forms() {
      const m = getMeta(this);
      return (m._forms ||= createLiveHTMLCollection(() => findByTagName(this, 'form')));
    }
    get images() {
      const m = getMeta(this);
      return (m._images ||= createLiveHTMLCollection(() => findByTagName(this, 'img')));
    }
    get scripts() {
      const m = getMeta(this);
      return (m._scripts ||= createLiveHTMLCollection(() => findByTagName(this, 'script')));
    }
    get links() {
      const m = getMeta(this);
      return (m._links ||= createLiveHTMLCollection(() => {
        const rid = id(this);
        if (rid !== null && typeof __anvil._links === 'function') return wrapIds(__anvil._links(rid));
        return walkSubtree(this).filter(
          (n) => n.nodeType === 1 && n.namespaceURI === HTML_NS &&
            (n.localName === 'a' || n.localName === 'area') && n.hasAttribute('href')
        );
      }));
    }
    get anchors() {
      const m = getMeta(this);
      return (m._anchors ||= createLiveHTMLCollection(() => {
        const rid = id(this);
        if (rid !== null && typeof __anvil._anchors === 'function') return wrapIds(__anvil._anchors(rid));
        return walkSubtree(this).filter(
          (n) => n.nodeType === 1 && n.namespaceURI === HTML_NS &&
            n.localName === 'a' && n.hasAttribute('name')
        );
      }));
    }
    get embeds() {
      const m = getMeta(this);
      return (m._embeds ||= createLiveHTMLCollection(() => findByTagName(this, 'embed')));
    }
    get plugins() { return this.embeds; }
    get all() {
      const m = getMeta(this);
      return (m._all ||= createLiveHTMLCollection(() => findByTagName(this, '*')));
    }

    createElement(tagName, options) {
      const raw = validateName(tagName, 'createElement');
      const isHtml = getMeta(this).isHtmlDoc !== false;
      const tag = isHtml ? raw.toLowerCase() : raw;
      const isAttr = options && typeof options === 'object' && options.is !== undefined
        ? String(options.is)
        : null;

      if (typeof I.createCustomElement === 'function') {
        const custom = I.createCustomElement(this, tag, isAttr);
        if (custom) return custom;
      }

      const nid = __anvil.create_element(tag, 'html');
      const el = wrap(nid);
      if (el) {
        const m = getMeta(el);
        m.ownerDocument = this;
        m.nsURI = HTML_NS;
        m.localName = tag;
        if (isAttr) el.setAttribute('is', isAttr);
      }
      return el;
    }

    createElementNS(namespaceURI, qualifiedName, options) {
      const { qn, ns, prefix, localName } = qualifiedNameParts(namespaceURI, qualifiedName, 'createElementNS');
      const shortNs = fullToShortNs(ns);
      if (ns === HTML_NS && typeof I.createCustomElement === 'function') {
        const isAttr = options && typeof options === 'object' && options.is !== undefined ? String(options.is) : null;
        const custom = I.createCustomElement(this, localName, isAttr);
        if (custom) {
          if (prefix) getMeta(custom).prefix = prefix;
          return custom;
        }
      }

      const nid = __anvil.create_element(localName, shortNs);
      // Pre-set metadata before wrap constructs class so custom/non-HTML ns is preserved
      const el = createElementWrapper(nid, ns, localName, prefix, this);
      return el;
    }

    createTextNode(data) {
      const t = new Text(String(data));
      getMeta(t).ownerDocument = this;
      return t;
    }

    createCDATASection(data) {
      if (getMeta(this).isHtmlDoc !== false) {
        throw new DOMException('HTML documents cannot create CDATA sections.', 'NotSupportedError');
      }
      const value = String(data);
      if (value.includes(']]>')) throw new DOMException('Invalid CDATA content.', 'InvalidCharacterError');
      const node = new CDATASection(internalToken, __anvil.create_text(value));
      getMeta(node).ownerDocument = this;
      return node;
    }

    createProcessingInstruction(target, data) {
      const name = validateName(target, 'createProcessingInstruction');
      const value = String(data);
      if (value.includes('?>')) throw new DOMException('Invalid processing instruction data.', 'InvalidCharacterError');
      const nid = __anvil.create_instruction ? __anvil.create_instruction(name, value) : __anvil.create_comment(value);
      const node = new ProcessingInstruction(internalToken, nid, name);
      getMeta(node).ownerDocument = this;
      return node;
    }

    createComment(data) {
      const c = new Comment(String(data));
      getMeta(c).ownerDocument = this;
      return c;
    }

    createDocumentFragment() {
      const f = new DocumentFragment();
      getMeta(f).ownerDocument = this;
      return f;
    }

    createAttribute(localName) {
      const raw = validateAttrName(localName, 'createAttribute');
      const name = getMeta(this).isHtmlDoc !== false ? raw.toLowerCase() : raw;
      const a = new Attr(internalToken, { name, localName: name, value: '', ownerElement: null });
      getMeta(a).ownerDocument = this;
      return a;
    }

    createAttributeNS(namespace, qualifiedName) {
      const { qn, ns, prefix, localName } = qualifiedNameParts(namespace, qualifiedName, 'createAttributeNS');
      const a = new Attr(internalToken, {
        name: qn,
        localName,
        prefix,
        namespaceURI: ns || null,
        value: '',
        ownerElement: null,
      });
      getMeta(a).ownerDocument = this;
      return a;
    }

    createEvent(interfaceName) {
      const key = String(interfaceName).toLowerCase();
      switch (key) {
        case 'event':
        case 'events':
        case 'htmlevents':
          return new Event('');
        case 'customevent':
          return new win.CustomEvent('');
        case 'uievent':
        case 'uievents':
          return new win.UIEvent('');
        case 'mouseevent':
        case 'mouseevents':
          return new win.MouseEvent('');
        case 'keyboardevent':
          return new win.KeyboardEvent('');
        case 'compositionevent':
          return new win.CompositionEvent('');
        case 'focusevent':
          return new win.FocusEvent('');
        case 'beforeunloadevent':
          return new win.BeforeUnloadEvent('');
        case 'messageevent':
          return new win.MessageEvent('');
        default:
          throw new DOMException(`The provided event type ('${interfaceName}') is invalid.`, 'NotSupportedError');
      }
    }

    getElementById(idStr) {
      const target = String(idStr);
      if (target === '') return null;
      return findElementById(this, target);
    }

    getElementsByTagName(name) {
      return createLiveHTMLCollection(() => findByTagName(this, name));
    }

    getElementsByTagNameNS(ns, localName) {
      return createLiveHTMLCollection(() => findByTagNameNS(this, ns, localName));
    }

    getElementsByClassName(names) {
      return createLiveHTMLCollection(() => findByClassName(this, names));
    }

    getElementsByName(name) {
      const target = String(name);
      return createLiveNodeList(() => {
        if (dirtyDocStreams > 0) flushDocStream(this);
        const rid = id(this);
        if (rid !== null && typeof __anvil._by_name === 'function') {
          return wrapIds(__anvil._by_name(rid, target));
        }
        return walkSubtree(this).filter((n) => n.nodeType === 1 && n.getAttribute('name') === target);
      });
    }

    importNode(node, deep = false) {
      if (!(node instanceof Node)) {
        throw new TypeError("Failed to execute 'importNode' on 'Document': parameter 1 is not of type 'Node'.");
      }
      if (node.nodeType === 9 || shadowMeta.has(node)) {
        throw new DOMException("Failed to execute 'importNode' on 'Document': The node provided is of type '#document'.", 'NotSupportedError');
      }
      const cloned = node.cloneNode(Boolean(deep));
      if (cloned) {
        setSubtreeOwnerDoc(cloned, this);
        if (!getMeta(this).detached && typeof I.upgradeSubtree === 'function') {
          I.upgradeSubtree(cloned);
        }
      }
      return cloned;
    }

    adoptNode(node) {
      if (!(node instanceof Node)) {
        throw new TypeError("Failed to execute 'adoptNode' on 'Document': parameter 1 is not of type 'Node'.");
      }
      if (node.nodeType === 9) {
        throw new DOMException("Failed to execute 'adoptNode' on 'Document': The node provided is of type '#document'.", 'NotSupportedError');
      }
      if (shadowMeta.has(node)) {
        throw new DOMException("Failed to execute 'adoptNode' on 'Document': ShadowRoot nodes cannot be adopted.", 'HierarchyRequestError');
      }
      if (node.parentNode) node.parentNode.removeChild(node);
      setSubtreeOwnerDoc(node, this);
      return node;
    }

    hasFocus() { return !getMeta(this).detached; }

    elementFromPoint(x, y) {
      const nx = Number(x);
      const ny = Number(y);
      if (!Number.isFinite(nx) || !Number.isFinite(ny)) return null;
      if (typeof __anvil.from_point !== 'function') return null;
      const nid = __anvil.from_point(nx, ny);
      const node = wrap(nid);
      if (!node) return null;
      let el = node.nodeType === 1 ? node : node.parentElement;
      while (el) {
        const r = el.getRootNode();
        if (shadowMeta.has(r)) el = shadowMeta.get(r).host;
        else break;
      }
      return el || null;
    }

    elementsFromPoint(x, y) {
      const top = this.elementFromPoint(x, y);
      if (!top) return [];
      const out = [];
      for (let cur = top; cur && cur.nodeType === 1; cur = cur.parentElement) out.push(cur);
      return out;
    }

    createTreeWalker(root, whatToShow = 0xFFFFFFFF, filter = null) {
      if (!(root instanceof Node)) {
        throw new TypeError("Failed to execute 'createTreeWalker' on 'Document': parameter 1 is not of type 'Node'.");
      }
      if (dirtyDocStreams > 0 && root.nodeType === 9) flushDocStream(root);
      return new TreeWalker(internalToken, root, whatToShow, filter);
    }

    createNodeIterator(root, whatToShow = 0xFFFFFFFF, filter = null) {
      if (!(root instanceof Node)) {
        throw new TypeError("Failed to execute 'createNodeIterator' on 'Document': parameter 1 is not of type 'Node'.");
      }
      if (dirtyDocStreams > 0 && root.nodeType === 9) flushDocStream(root);
      return new NodeIterator(internalToken, root, whatToShow, filter);
    }

    createRange() {
      const r = new Range();
      const rs = rangeState.get(r);
      rs.startContainer = this;
      rs.endContainer = this;
      return r;
    }

    getSelection() {
      if (getMeta(this).detached) return null;
      let sel = selectionByDoc.get(this);
      if (!sel) {
        sel = new Selection(internalToken);
        selectionByDoc.set(this, sel);
      }
      return sel;
    }

    open(...args) {
      if (!(this instanceof Document)) throw new TypeError('Illegal invocation');
      requireNodeId(this);
      if (args.length > 2) {
        if (this === win.document && typeof win.open === 'function') {
          return win.open(args[0], args[1], args[2]);
        }
        return null;
      }
      const m = getMeta(this);
      if (m.isHtmlDoc === false) {
        throw new DOMException(
          "Failed to execute 'open' on 'Document': Only HTML documents support open().",
          'InvalidStateError'
        );
      }
      const prev = docStreams.get(this);
      if (prev && prev.dirty) setStreamDirty(prev, false);
      m.writeAnchor = null;
      m.streamOpened = true;
      clearDocumentChildren(this);
      docStreams.set(this, {
        open: true,
        chunks: [],
        totalLen: 0,
        dirty: false,
        written: false,
        materialized: false,
      });
      if (typeof I.onDocumentOpen === 'function') I.onDocumentOpen(this);
      if (this !== win.document) {
        const prevState = m.readyState;
        m.readyState = 'loading';
        if (prevState !== 'loading') {
          this.dispatchEvent(
            I.createTrustedEvent ? I.createTrustedEvent(Event, 'readystatechange') : new Event('readystatechange')
          );
        }
      }
      return this;
    }

    close() {
      if (!(this instanceof Document)) throw new TypeError('Illegal invocation');
      const docId = requireNodeId(this);
      const m = getMeta(this);
      if (m.isHtmlDoc === false) {
        throw new DOMException(
          "Failed to execute 'close' on 'Document': Only HTML documents support close().",
          'InvalidStateError'
        );
      }
      const st = docStreams.get(this);
      if (!st || !st.open) return;
      st.open = false;
      if (st.dirty) {
        flushDocStream(this);
      } else {
        st.chunks = [];
        st.totalLen = 0;
        if (!st.materialized && !st.written && (__anvil.children(docId) || []).length === 0) {
          st.materialized = true;
          parseIntoDocument(this, '');
        }
      }
      if (typeof I.onDocumentClose === 'function') {
        I.onDocumentClose(this);
      } else {
        m.readyState = 'complete';
      }
    }

    write(...args) {
      if (!(this instanceof Document)) throw new TypeError('Illegal invocation');
      requireNodeId(this);
      const m = getMeta(this);
      if (m.isHtmlDoc === false) {
        throw new DOMException(
          "Failed to execute 'write' on 'Document': Only HTML documents support write().",
          'InvalidStateError'
        );
      }
      let text = '';
      for (let i = 0; i < args.length; i++) text += String(args[i]);
      if (this !== win.document && m.writeAnchor && m.writeAnchor.parentNode) {
        const anchor = m.writeAnchor;
        const parent = anchor.parentNode;
        const tmp = __anvil.create_element(
          parent.nodeType === 1 && parent.namespaceURI === HTML_NS ? parent.localName : 'body',
          'html'
        );
        __anvil.set_inner_html(tmp, text, true);
        const kids = (__anvil.children(tmp) || []).slice();
        let cur = anchor;
        for (let i = 0; i < kids.length; i++) {
          const node = wrap(kids[i]);
          if (node) {
            setSubtreeOwnerDoc(node, this);
            parent.insertBefore(node, cur.nextSibling);
            cur = node;
          }
        }
        m.writeAnchor = cur;
        return;
      }
      let st = docStreams.get(this);
      if (!st || !st.open) {
        this.open();
        st = docStreams.get(this);
      }
      if (st.totalLen + text.length > MAX_DOC_STREAM_LENGTH) {
        throw new DOMException(
          "Failed to execute 'write' on 'Document': Document stream exceeds size limit.",
          'QuotaExceededError'
        );
      }
      if (text.length > 0) st.chunks.push(text);
      st.totalLen += text.length;
      st.written = true;
      setStreamDirty(st, true);
    }

    writeln(...args) {
      this.write(...args, '\n');
    }
  }
  installParentNodeMixin(Document.prototype);
  I.defineEventHandlers(Document.prototype, I.WINDOW_EVENT_HANDLERS);
  I.defineEventHandler(Document.prototype, 'readystatechange');
  define('Document', Document);

  class HTMLDocument extends Document {}
  define('HTMLDocument', HTMLDocument);

  class XMLDocument extends Document {}
  define('XMLDocument', XMLDocument);

  // DOMParser & XMLSerializer
  const MAX_XML_DEPTH = 512;
  const MAX_XML_LENGTH = 10_000_000;

  function decodeXmlEntities(str) {
    return str.replace(/&(#x[0-9a-fA-F]+|#[0-9]+|amp|lt|gt|quot|apos);/g, (m, ent) => {
      if (ent === 'amp') return '&';
      if (ent === 'lt') return '<';
      if (ent === 'gt') return '>';
      if (ent === 'quot') return '"';
      if (ent === 'apos') return "'";
      if (ent.startsWith('#x')) {
        const cp = parseInt(ent.slice(2), 16);
        return cp <= 0x10FFFF ? String.fromCodePoint(cp) : m;
      }
      if (ent.startsWith('#')) {
        const cp = parseInt(ent.slice(1), 10);
        return cp <= 0x10FFFF ? String.fromCodePoint(cp) : m;
      }
      return m;
    });
  }

  function makeParserErrorDoc(contentType, msg) {
    const fragId = __anvil.create_fragment();
    const doc = createDetachedDocument(fragId, contentType, false);
    const errEl = doc.createElementNS('http://www.mozilla.org/newlayout/xml/parsererror.xml', 'parsererror');
    errEl.textContent = msg;
    doc.appendChild(errEl);
    return doc;
  }

  function parseXmlToDocument(src, contentType) {
    if (src.length > MAX_XML_LENGTH) {
      return makeParserErrorDoc(contentType, 'XML document exceeds size limit');
    }
    const defaultNs = contentType === 'image/svg+xml'
      ? SVG_NS
      : contentType === 'application/xhtml+xml'
        ? HTML_NS
        : null;

    const fragId = __anvil.create_fragment();
    const doc = createDetachedDocument(fragId, contentType, false);
    const stack = [{ node: doc, tag: null, nsMap: Object.assign(Object.create(null), { '': defaultNs }) }];
    let pos = 0;
    const len = src.length;
    let rootCount = 0;

    while (pos < len) {
      const lt = src.indexOf('<', pos);
      if (lt === -1) {
        const tail = src.slice(pos);
        if (tail.trim() !== '') {
          if (stack.length === 1) return makeParserErrorDoc(contentType, 'Unexpected text outside root element');
          stack[stack.length - 1].node.appendChild(doc.createTextNode(decodeXmlEntities(tail)));
        }
        break;
      }
      if (lt > pos) {
        const text = src.slice(pos, lt);
        if (stack.length > 1) {
          stack[stack.length - 1].node.appendChild(doc.createTextNode(decodeXmlEntities(text)));
        } else if (text.trim() !== '') {
          return makeParserErrorDoc(contentType, 'Unexpected text before root element');
        }
      }

      if (src.startsWith('<!--', lt)) {
        const end = src.indexOf('-->', lt + 4);
        if (end === -1) return makeParserErrorDoc(contentType, 'Unclosed XML comment');
        stack[stack.length - 1].node.appendChild(doc.createComment(src.slice(lt + 4, end)));
        pos = end + 3;
      } else if (src.startsWith('<![CDATA[', lt)) {
        const end = src.indexOf(']]>', lt + 9);
        if (end === -1) return makeParserErrorDoc(contentType, 'Unclosed CDATA section');
        if (stack.length === 1) return makeParserErrorDoc(contentType, 'CDATA outside root element');
        stack[stack.length - 1].node.appendChild(doc.createTextNode(src.slice(lt + 9, end)));
        pos = end + 3;
      } else if (src.startsWith('<?', lt)) {
        const end = src.indexOf('?>', lt + 2);
        if (end === -1) return makeParserErrorDoc(contentType, 'Unclosed processing instruction');
        const match = /^([^\s]+)(?:\s+([\s\S]*))?$/.exec(src.slice(lt + 2, end));
        if (!match || !XML_NAME_RE.test(match[1])) return makeParserErrorDoc(contentType, 'Invalid instruction target');
        if (match[1].toLowerCase() !== 'xml') {
          stack[stack.length - 1].node.appendChild(doc.createProcessingInstruction(match[1], match[2] || ''));
        }
        pos = end + 2;
      } else if (src.startsWith('<!DOCTYPE', lt) || src.startsWith('<!doctype', lt)) {
        const end = src.indexOf('>', lt + 9);
        if (end === -1) return makeParserErrorDoc(contentType, 'Unclosed DOCTYPE');
        pos = end + 1;
      } else if (src.startsWith('</', lt)) {
        const end = src.indexOf('>', lt + 2);
        if (end === -1) return makeParserErrorDoc(contentType, 'Unclosed end tag');
        const closeTag = src.slice(lt + 2, end).trim();
        if (stack.length <= 1 || stack[stack.length - 1].tag !== closeTag) {
          return makeParserErrorDoc(contentType, `Mismatched closing tag </${closeTag}>`);
        }
        stack.pop();
        pos = end + 1;
      } else {
        // Start tag
        if (stack.length > MAX_XML_DEPTH) {
          return makeParserErrorDoc(contentType, 'XML nesting depth exceeded');
        }
        let i = lt + 1;
        while (i < len && !/[\s/>]/.test(src[i])) i++;
        const tag = src.slice(lt + 1, i);
        if (!tag || !XML_NAME_RE.test(tag)) {
          return makeParserErrorDoc(contentType, `Invalid XML tag name '${tag}'`);
        }
        const attrs = [];
        let selfClose = false;
        while (i < len) {
          while (i < len && /\s/.test(src[i])) i++;
          if (i >= len) return makeParserErrorDoc(contentType, 'Unexpected EOF in start tag');
          if (src[i] === '>') { i++; break; }
          if (src[i] === '/' && src[i + 1] === '>') { selfClose = true; i += 2; break; }
          const nameStart = i;
          while (i < len && !/[\s=/>]/.test(src[i])) i++;
          const attrName = src.slice(nameStart, i);
          if (!attrName) return makeParserErrorDoc(contentType, 'Invalid attribute syntax');
          while (i < len && /\s/.test(src[i])) i++;
          if (src[i] !== '=') return makeParserErrorDoc(contentType, `Expected '=' after attribute '${attrName}'`);
          i++;
          while (i < len && /\s/.test(src[i])) i++;
          const quote = src[i];
          if (quote !== '"' && quote !== "'") return makeParserErrorDoc(contentType, `Expected quote for attribute '${attrName}'`);
          i++;
          const valStart = i;
          const valEnd = src.indexOf(quote, valStart);
          if (valEnd === -1) return makeParserErrorDoc(contentType, `Unclosed attribute value for '${attrName}'`);
          attrs.push([attrName, decodeXmlEntities(src.slice(valStart, valEnd))]);
          i = valEnd + 1;
        }

        const nsMap = Object.create(stack[stack.length - 1].nsMap);
        for (let a = 0; a < attrs.length; a++) {
          const [k, v] = attrs[a];
          if (k === 'xmlns') nsMap[''] = v || null;
          else if (k.startsWith('xmlns:')) nsMap[k.slice(6)] = v || null;
        }
        const colon = tag.indexOf(':');
        const prefix = colon > 0 ? tag.slice(0, colon) : '';
        const nsUri = nsMap[prefix] !== undefined ? nsMap[prefix] : null;
        if (colon > 0 && nsUri === null) {
          return makeParserErrorDoc(contentType, `Unbound namespace prefix '${prefix}'`);
        }

        if (stack.length === 1) {
          rootCount++;
          if (rootCount > 1) return makeParserErrorDoc(contentType, 'Multiple root elements in XML document');
        }

        const el = doc.createElementNS(nsUri, tag);
        for (let a = 0; a < attrs.length; a++) {
          const [k, v] = attrs[a];
          if (k === 'xmlns' || k.startsWith('xmlns:')) {
            el.setAttributeNS(XMLNS_NS, k, v);
          } else {
            const colon = k.indexOf(':');
            const prefix = colon < 0 ? null : k.slice(0, colon);
            const attrNs = prefix === 'xml' ? XML_NS : prefix ? nsMap[prefix] : null;
            if (prefix && !attrNs) return makeParserErrorDoc(contentType, 'Unbound attribute prefix');
            el.setAttributeNS(attrNs, k, v);
          }
        }
        stack[stack.length - 1].node.appendChild(el);
        if (!selfClose) {
          stack.push({ node: el, tag, nsMap });
        }
        pos = i;
      }
    }

    if (stack.length !== 1) {
      return makeParserErrorDoc(contentType, `Unclosed tag <${stack[stack.length - 1].tag}>`);
    }
    if (rootCount === 0) {
      return makeParserErrorDoc(contentType, 'Empty XML document');
    }
    return doc;
  }

  class DOMParser {
    parseFromString(string, type) {
      const mime = String(type);
      const src = String(string ?? '');
      if (mime === 'text/html') {
        const scripting = arguments[2] === internalToken && arguments[3] === true;
        const [fragId, quirks] = parseDocumentTree(src, scripting);
        const doc = createDetachedDocument(fragId, 'text/html', true);
        getMeta(doc).scriptingEnabled = scripting;
        getMeta(doc).quirks = quirks;
        // Ensure html/head/body skeleton if parser returned bare fragment nodes
        if (!doc.documentElement || doc.documentElement.localName !== 'html') {
          const existing = Array.from(doc.childNodes);
          const html = doc.createElement('html');
          const head = doc.createElement('head');
          const body = doc.createElement('body');
          html.appendChild(head);
          html.appendChild(body);
          for (let i = 0; i < existing.length; i++) {
            const n = existing[i];
            if (n.nodeType !== 10) body.appendChild(n);
          }
          doc.appendChild(html);
        } else {
          if (!doc.head) {
            const h = doc.createElement('head');
            doc.documentElement.insertBefore(h, doc.documentElement.firstChild);
          }
          if (!doc.body) {
            doc.documentElement.appendChild(doc.createElement('body'));
          }
        }
        setSubtreeOwnerDoc(doc, doc);
        return doc;
      }
      if (
        mime === 'text/xml' ||
        mime === 'application/xml' ||
        mime === 'application/xhtml+xml' ||
        mime === 'image/svg+xml'
      ) {
        return parseXmlToDocument(src, mime);
      }
      throw new TypeError(
        `Failed to execute 'parseFromString' on 'DOMParser': The provided value '${mime}' is not a valid enum value of type SupportedType.`
      );
    }
  }
  define('DOMParser', DOMParser);
  I.parseFrameDocument = (src, scripting) => new DOMParser().parseFromString(src, 'text/html', internalToken, scripting);

  function escapeXmlText(s) {
    return String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  }

  function escapeXmlAttr(s) {
    return String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
  }

  class XMLSerializer {
    serializeToString(root) {
      if (!(root instanceof Node)) {
        throw new TypeError("Failed to execute 'serializeToString' on 'XMLSerializer': parameter 1 is not of type 'Node'.");
      }
      if (dirtyDocStreams > 0 && root.nodeType === 9) flushDocStream(root);
      if (root.nodeType === 2) return root.value;
      const out = [];
      // Explicit frame stack so arbitrarily deep trees never overflow the call stack
      const stack = [{ node: root, closing: false }];
      while (stack.length > 0) {
        const frame = stack.pop();
        const node = frame.node;
        if (frame.closing) {
          out.push(`</${frame.tag}>`);
          continue;
        }
        const nt = node.nodeType;
        if (nt === 3) {
          out.push(escapeXmlText(node.data));
        } else if (nt === 4) {
          out.push('<![CDATA[' + node.data + ']]>');
        } else if (nt === 7) {
          out.push('<?' + node.target + ' ' + node.data + '?>');
        } else if (nt === 8) {
          out.push(`<!--${node.data}-->`);
        } else if (nt === 10) {
          let dt = `<!DOCTYPE ${node.name}`;
          if (node.publicId) dt += ` PUBLIC "${node.publicId}" "${node.systemId}"`;
          else if (node.systemId) dt += ` SYSTEM "${node.systemId}"`;
          dt += '>';
          out.push(dt);
        } else if (nt === 9 || nt === 11) {
          const kids = __anvil.children(id(node)) || [];
          for (let i = kids.length - 1; i >= 0; i--) {
            const w = wrap(kids[i]);
            if (w) stack.push({ node: w, closing: false });
          }
        } else if (nt === 1) {
          const tag = node.prefix ? `${node.prefix}:${node.localName}` : node.localName;
          const attrs = __anvil.attrs(id(node)) || [];
          let open = `<${tag}`;
          let hasXmlns = false;
          for (let i = 0; i < attrs.length; i++) {
            if (attrs[i][0] === 'xmlns') hasXmlns = true;
            open += ` ${attrs[i][0]}="${escapeXmlAttr(attrs[i][1])}"`;
          }
          const parentNs = node.parentNode && node.parentNode.nodeType === 1 ? node.parentNode.namespaceURI : null;
          if (!hasXmlns && !node.prefix && node.namespaceURI && node.namespaceURI !== parentNs) {
            open += ` xmlns="${escapeXmlAttr(node.namespaceURI)}"`;
          }
          const kids = __anvil.children(id(node)) || [];
          if (kids.length === 0) {
            out.push(open + '/>');
          } else {
            out.push(open + '>');
            stack.push({ node, closing: true, tag });
            for (let i = kids.length - 1; i >= 0; i--) {
              const w = wrap(kids[i]);
              if (w) stack.push({ node: w, closing: false });
            }
          }
        }
      }
      return out.join('');
    }
  }
  define('XMLSerializer', XMLSerializer);

  // Element wrapper construction (called by I.createWrapper and createElementNS)
  function createElementWrapper(nodeId, nsURI, localName, prefix, ownerDoc) {
    let Ctor = Element;
    if (nsURI === HTML_NS) {
      const lower = localName.toLowerCase();
      Ctor = I.classes[lower] || (lower.includes('-') ? I.HTMLElement : I.HTMLUnknownElement) || Element;
    } else if (nsURI === SVG_NS) {
      Ctor = I.svgClasses[localName] || I.SVGElement || Element;
    }
    const el = Object.create(Ctor.prototype);
    register(nodeId, el);
    const m = getMeta(el);
    m.nsURI = nsURI;
    m.localName = localName;
    if (prefix) m.prefix = prefix;
    if (ownerDoc) m.ownerDocument = ownerDoc;

    if (localName === 'a' && (nsURI === SVG_NS || nsURI === MATHML_NS)) {
      let list;
      Object.defineProperty(el, 'relList', {
        get() { return list ||= createDOMTokenList(this, 'rel'); },
        set(v) { this.setAttribute('rel', String(v)); }, configurable: true,
      });
    }
    // Upgrade parser-created custom elements on first wrap if already defined
    if (nsURI === HTML_NS && typeof I.maybeUpgradeWrapped === 'function') {
      I.maybeUpgradeWrapped(el);
    }
    return el;
  }

  I.createWrapper = function createWrapper(nodeId) {
    if (detachedDocIds.has(nodeId)) {
      return I.nodes.get(nodeId) || null;
    }
    let nt;
    if (typeof __anvil._node_info === 'function') {
      const info = __anvil._node_info(nodeId);
      if (!info) return null;
      nt = info[0];
      if (nt === 1) {
        return createElementWrapper(nodeId, shortToFullNs(info[1]), info[2] || '', null, null);
      }
    } else {
      nt = normalizeNodeType(__anvil.node_type(nodeId));
      if (nt === 1) {
        const nsURI = shortToFullNs(__anvil.ns(nodeId));
        const tag = __anvil.tag(nodeId) || '';
        return createElementWrapper(nodeId, nsURI, tag, null, null);
      }
    }
    if (nt === 3) return new Text(internalToken, nodeId);
    if (nt === 7) return new ProcessingInstruction(internalToken, nodeId, __anvil.tag(nodeId));
    if (nt === 8) return new Comment(internalToken, nodeId);
    if (nt === 9) {
      const doc = new HTMLDocument(internalToken, nodeId);
      const m = getMeta(doc);
      m.isHtmlDoc = true;
      m.contentType = 'text/html';
      m.readyState = 'loading';
      m.detached = false;
      return doc;
    }
    if (nt === 10) {
      let info = null;
      if (typeof __anvil.doctype === 'function') {
        const dt = __anvil.doctype(nodeId);
        if (dt && typeof dt === 'object') info = dt;
      }
      return new DocumentType(internalToken, nodeId, info);
    }
    if (nt === 11) {
      return new DocumentFragment(internalToken, nodeId);
    }
    return null;
  };

  // Export internal DOM helpers for html.js and sibling modules
  I.HTML_NS = HTML_NS;
  I.SVG_NS = SVG_NS;
  I.MATHML_NS = MATHML_NS;
  I.getMeta = getMeta;
  I.createDOMTokenList = createDOMTokenList;
  I.createDOMStringMap = createDOMStringMap;
  I.createLiveHTMLCollection = createLiveHTMLCollection;
  I.createLiveNodeList = createLiveNodeList;
  I.createStaticNodeList = createStaticNodeList;
  I.findByTagName = findByTagName;
  I.walkSubtree = walkSubtree;
  I.scheduleMutations = scheduleMutations;
  I.updateSlotsIfRelevant = updateSlotsIfRelevant;
  I.updateSlotAssignmentsForHost = updateSlotAssignmentsForHost;
  I.getAssignedNodes = getAssignedNodes;
  I.assignManualSlot = assignManualSlot;
  I.hostToShadow = hostToShadow;
  I.shadowMeta = shadowMeta;
  I.setInnerHTMLImpl = setInnerHTMLImpl;
  I.getPageRect = getPageRect;
  I.getComputedSafe = getComputedSafe;
  I.parsePx = parsePx;
  I.resolveUrl = resolveUrl;
  I.datasetCache = datasetCache;
  I.setDocumentReadyState = (state) => {
    const doc = win.document;
    if (doc) getMeta(doc).readyState = state;
  };

  // Lightweight Web Animations API (KeyframeEffect, DocumentTimeline, Animation,
  // Element.prototype.animate / getAnimations, Document.prototype.getAnimations / timeline).
  const elementAnimations = new WeakMap();
  const activeDocumentAnimations = new Set();

  function trackAnimation(target, anim) {
    if (target) {
      let set = elementAnimations.get(target);
      if (!set) {
        set = new Set();
        elementAnimations.set(target, set);
      }
      set.add(anim);
    }
    activeDocumentAnimations.add(anim);
  }

  function untrackAnimation(target, anim) {
    if (target) {
      const set = elementAnimations.get(target);
      if (set) {
        set.delete(anim);
        if (set.size === 0) elementAnimations.delete(target);
      }
    }
    activeDocumentAnimations.delete(anim);
  }

  function normalizeAnimTiming(options) {
    if (typeof options === 'number') {
      return {
        duration: Number.isFinite(options) && options >= 0 ? options : 0,
        delay: 0,
        endDelay: 0,
        iterations: 1,
        iterationStart: 0,
        direction: 'normal',
        easing: 'linear',
        fill: 'none',
      };
    }
    const o = options && typeof options === 'object' ? options : {};
    return {
      duration: o.duration === undefined ? 0 : o.duration,
      delay: Number(o.delay) || 0,
      endDelay: Number(o.endDelay) || 0,
      iterations: o.iterations === undefined ? 1 : Number(o.iterations),
      iterationStart: Number(o.iterationStart) || 0,
      direction: o.direction || 'normal',
      easing: o.easing || 'linear',
      fill: o.fill || 'none',
    };
  }

  class KeyframeEffect {
    constructor(target, keyframes, options) {
      this.target = target || null;
      this.pseudoElement = null;
      this.composite = (options && typeof options === 'object' && options.composite) || 'replace';
      this.iterationComposite = 'replace';
      this._keyframes = Array.isArray(keyframes) ? keyframes.slice() : keyframes ? [keyframes] : [];
      this._timing = normalizeAnimTiming(options);
    }
    getKeyframes() { return this._keyframes.slice(); }
    setKeyframes(kf) { this._keyframes = Array.isArray(kf) ? kf.slice() : kf ? [kf] : []; }
    getTiming() { return Object.assign({}, this._timing); }
    getComputedTiming() {
      const dur = typeof this._timing.duration === 'number' ? this._timing.duration : 0;
      const iters = Number.isFinite(this._timing.iterations) ? this._timing.iterations : Infinity;
      const activeDuration = iters === Infinity ? Infinity : dur * iters;
      return Object.assign({}, this._timing, {
        activeDuration,
        endTime: this._timing.delay + activeDuration + this._timing.endDelay,
        localTime: 0,
        progress: 1,
        currentIteration: 0,
      });
    }
    updateTiming(timing) {
      if (timing && typeof timing === 'object') Object.assign(this._timing, timing);
    }
  }
  define('KeyframeEffect', KeyframeEffect);

  class DocumentTimeline {
    constructor(options) {
      this._originTime = options && typeof options === 'object' ? Number(options.originTime) || 0 : 0;
    }
    get currentTime() {
      return Math.max(0, I.now() - this._originTime);
    }
  }
  define('DocumentTimeline', DocumentTimeline);

  const AnimEventBase = typeof win.EventTarget === 'function' ? win.EventTarget : class {
    addEventListener() {}
    removeEventListener() {}
    dispatchEvent() { return true; }
  };

  class Animation extends AnimEventBase {
    constructor(effect = null, timeline = null) {
      super();
      this.id = '';
      this.effect = effect;
      this.timeline = timeline;
      this.startTime = null;
      this.currentTime = 0;
      this.playbackRate = 1;
      this.playState = 'idle';
      this.replaceState = 'active';
      this.pending = false;
      this.onfinish = null;
      this.oncancel = null;
      this.onremove = null;
      this._finishedPromise = null;
      this._resolveFinished = null;
      this._settled = false;
      this.ready = Promise.resolve(this);
    }
    get finished() {
      if (!this._finishedPromise) {
        if (this.playState === 'finished' || this._settled) {
          this._finishedPromise = Promise.resolve(this);
        } else {
          this._finishedPromise = new Promise((resolve) => {
            this._resolveFinished = resolve;
          });
        }
      }
      return this._finishedPromise;
    }
    _dispatchAnimEvent(type, handlerName) {
      const ev = typeof win.Event === 'function' ? new win.Event(type) : { type, target: this };
      ev.currentTime = this.currentTime;
      ev.timelineTime = this.timeline ? this.timeline.currentTime : 0;
      const fn = this[handlerName];
      if (typeof fn === 'function') {
        try { fn.call(this, ev); } catch (e) { I.reportError(e); }
      }
      try { this.dispatchEvent(ev); } catch (e) { I.reportError(e); }
    }
    play() {
      const target = this.effect && this.effect.target;
      this.playState = 'running';
      this.startTime = this.timeline ? this.timeline.currentTime : 0;
      trackAnimation(target, this);
      const timing = this.effect && this.effect._timing;
      const infinite = timing && timing.iterations === Infinity;
      if (!infinite) {
        Promise.resolve().then(() => {
          if (this.playState === 'running') this.finish();
        });
      }
    }
    pause() {
      if (this.playState !== 'idle') this.playState = 'paused';
    }
    finish() {
      if (this.playState === 'finished') return;
      const target = this.effect && this.effect.target;
      const timing = this.effect && this.effect._timing;
      const dur = timing && typeof timing.duration === 'number' ? timing.duration : 0;
      this.currentTime = dur;
      this.playState = 'finished';
      this._settled = true;
      const fill = timing && timing.fill;
      if (fill !== 'forwards' && fill !== 'both') untrackAnimation(target, this);
      if (this._resolveFinished) {
        const res = this._resolveFinished;
        this._resolveFinished = null;
        res(this);
      }
      this._dispatchAnimEvent('finish', 'onfinish');
    }
    cancel() {
      const target = this.effect && this.effect.target;
      this.playState = 'idle';
      this.startTime = null;
      this.currentTime = null;
      this._settled = true;
      untrackAnimation(target, this);
      this._dispatchAnimEvent('cancel', 'oncancel');
    }
    reverse() {
      this.playbackRate = -this.playbackRate;
      this.play();
    }
    updatePlaybackRate(rate) {
      this.playbackRate = Number(rate) || 0;
    }
    commitStyles() {}
    persist() { this.replaceState = 'persisted'; }
  }
  define('Animation', Animation);

  if (typeof Element.prototype.animate !== 'function') {
    Element.prototype.animate = function animate(keyframes, options) {
      const doc = this.ownerDocument || getMainDoc();
      const effect = new KeyframeEffect(this, keyframes, options);
      const anim = new Animation(effect, doc ? doc.timeline : null);
      if (options && typeof options === 'object' && options.id !== undefined) {
        anim.id = String(options.id);
      }
      anim.play();
      return anim;
    };
  }
  if (typeof Element.prototype.getAnimations !== 'function') {
    Element.prototype.getAnimations = function getAnimations(options) {
      const out = [];
      const own = elementAnimations.get(this);
      if (own) {
        for (const a of own) out.push(a);
      }
      if (options && options.subtree) {
        const nodes = walkSubtree(this);
        for (let i = 1; i < nodes.length; i++) {
          const s = elementAnimations.get(nodes[i]);
          if (s) {
            for (const a of s) out.push(a);
          }
        }
      }
      return out;
    };
  }
  if (typeof Document.prototype.getAnimations !== 'function') {
    Document.prototype.getAnimations = function getAnimations() {
      return Array.from(activeDocumentAnimations);
    };
  }
  if (!Object.getOwnPropertyDescriptor(Document.prototype, 'timeline')) {
    Object.defineProperty(Document.prototype, 'timeline', {
      get() {
        const m = getMeta(this);
        return (m._timeline ||= new DocumentTimeline());
      },
      enumerable: true,
      configurable: true,
    });
  }

  // Instantiate main window.document wrapping NodeId(0)
  const mainDoc = wrap(0);
  Object.defineProperty(win, 'document', {
    value: mainDoc,
    writable: false,
    enumerable: true,
    configurable: true,
  });

  Object.defineProperty(win, 'getSelection', {
    value: function getSelection() { return win.document ? win.document.getSelection() : null; },
    writable: true,
    enumerable: false,
    configurable: true,
  });
})();
