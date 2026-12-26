(() => {
  const win = globalThis;
  const I = win.__anvil_i;
  const {
    define,
    wrap,
    id,
    DOMException,
    internalToken,
    HTML_NS,
    SVG_NS,
    getMeta,
    createDOMTokenList,
    createDOMStringMap,
    createLiveHTMLCollection,
    createLiveNodeList,
    findByTagName,
    walkSubtree,
    datasetCache,
    getPageRect,
    getComputedSafe,
    parsePx,
    resolveUrl,
  } = I;

  const Node = win.Node;
  const Element = win.Element;
  const NodeList = win.NodeList;
  const HTMLCollection = win.HTMLCollection;
  const Event = win.Event;
  const MouseEvent = win.MouseEvent;
  const InputEvent = win.InputEvent;
  const SubmitEvent = win.SubmitEvent;
  const FormDataEvent = win.FormDataEvent;

  // Reflection helpers
  function reflectString(proto, prop, attr = prop.toLowerCase(), defaultVal = '') {
    Object.defineProperty(proto, prop, {
      get() {
        const v = this.getAttribute(attr);
        return v === null ? defaultVal : v;
      },
      set(v) { this.setAttribute(attr, String(v)); },
      enumerable: true,
      configurable: true,
    });
  }

  function reflectBool(proto, prop, attr = prop.toLowerCase()) {
    Object.defineProperty(proto, prop, {
      get() { return this.hasAttribute(attr); },
      set(v) {
        if (v) this.setAttribute(attr, '');
        else this.removeAttribute(attr);
      },
      enumerable: true,
      configurable: true,
    });
  }

  function reflectInt(proto, prop, attr = prop.toLowerCase(), defaultVal = 0) {
    Object.defineProperty(proto, prop, {
      get() {
        const v = this.getAttribute(attr);
        if (v === null) return defaultVal;
        const n = parseInt(v, 10);
        return Number.isNaN(n) ? defaultVal : n;
      },
      set(v) { this.setAttribute(attr, String(v | 0)); },
      enumerable: true,
      configurable: true,
    });
  }

  function reflectUInt(proto, prop, attr = prop.toLowerCase(), defaultVal = 0) {
    Object.defineProperty(proto, prop, {
      get() {
        const v = this.getAttribute(attr);
        if (v === null) return defaultVal;
        const n = parseInt(v, 10);
        return Number.isNaN(n) || n < 0 ? defaultVal : n;
      },
      set(v) {
        const n = v >>> 0;
        this.setAttribute(attr, String(n > 0x7FFFFFFF ? defaultVal : n));
      },
      enumerable: true,
      configurable: true,
    });
  }

  function reflectPosInt(proto, prop, attr = prop.toLowerCase(), defaultVal = 1) {
    Object.defineProperty(proto, prop, {
      get() {
        const v = this.getAttribute(attr);
        if (v === null) return defaultVal;
        const n = parseInt(v, 10);
        return Number.isNaN(n) || n <= 0 ? defaultVal : n;
      },
      set(v) {
        const n = v >>> 0;
        if (n === 0) {
          throw new DOMException(`Failed to set the '${prop}' property: The value provided (0) is not positive.`, 'IndexSizeError');
        }
        this.setAttribute(attr, String(n > 0x7FFFFFFF ? defaultVal : n));
      },
      enumerable: true,
      configurable: true,
    });
  }

  function reflectNonNegInt(proto, prop, attr = prop.toLowerCase(), defaultVal = -1) {
    Object.defineProperty(proto, prop, {
      get() {
        const v = this.getAttribute(attr);
        if (v === null) return defaultVal;
        const n = parseInt(v, 10);
        return Number.isNaN(n) || n < 0 ? defaultVal : n;
      },
      set(v) {
        const n = v | 0;
        if (n < 0) {
          throw new DOMException(`Failed to set the '${prop}' property: The value provided (${n}) is negative.`, 'IndexSizeError');
        }
        this.setAttribute(attr, String(n));
      },
      enumerable: true,
      configurable: true,
    });
  }

  function reflectUrl(proto, prop, attr = prop.toLowerCase()) {
    Object.defineProperty(proto, prop, {
      get() {
        const raw = this.getAttribute(attr);
        if (raw === null) return '';
        const base = (this.ownerDocument && this.ownerDocument.baseURI) || 'about:blank';
        return resolveUrl(raw, base);
      },
      set(v) { this.setAttribute(attr, String(v)); },
      enumerable: true,
      configurable: true,
    });
  }

  function reflectEnum(proto, prop, attr, valid, defaultVal, invalidDefault = defaultVal) {
    const validSet = new Set(valid);
    Object.defineProperty(proto, prop, {
      get() {
        const raw = this.getAttribute(attr);
        if (raw === null) return defaultVal;
        const low = raw.toLowerCase();
        return validSet.has(low) ? low : invalidDefault;
      },
      set(v) { this.setAttribute(attr, String(v)); },
      enumerable: true,
      configurable: true,
    });
  }

  const tokenListPropCache = new WeakMap();
  function reflectTokenList(proto, prop, attr = prop.toLowerCase(), supported = null) {
    Object.defineProperty(proto, prop, {
      get() {
        let map = tokenListPropCache.get(this);
        if (!map) { map = Object.create(null); tokenListPropCache.set(this, map); }
        if (!map[attr]) map[attr] = createDOMTokenList(this, attr, supported);
        return map[attr];
      },
      set(v) { this.setAttribute(attr, String(v)); },
      enumerable: true,
      configurable: true,
    });
  }

  // URL decomposition helper for HTMLAnchorElement and HTMLAreaElement
  function parseElementUrl(el) {
    const raw = el.getAttribute('href');
    if (raw === null) return null;
    const base = (el.ownerDocument && el.ownerDocument.baseURI) || 'about:blank';
    if (typeof __anvil.url_parse === 'function') {
      return __anvil.url_parse(raw, base, el.ownerDocument?.characterSet);
    }
    try {
      const u = new URL(raw, base);
      return {
        href: u.href,
        protocol: u.protocol,
        username: u.username,
        password: u.password,
        host: u.host,
        hostname: u.hostname,
        port: u.port,
        pathname: u.pathname,
        search: u.search,
        hash: u.hash,
        origin: u.origin,
      };
    } catch {
      return null;
    }
  }

  function setElementUrlPart(el, part, val) {
    const parsed = parseElementUrl(el);
    if (!parsed) return;
    if (typeof __anvil.url_set === 'function') {
      const updated = __anvil.url_set(parsed.href, part, String(val));
      if (updated && updated.href !== undefined) {
        el.setAttribute('href', updated.href);
        return;
      }
    }
    try {
      const u = new URL(parsed.href);
      u[part] = String(val);
      el.setAttribute('href', u.href);
    } catch {}
  }

  function installUrlDecomposition(proto) {
    Object.defineProperties(proto, {
      href: {
        get() {
          const raw = this.getAttribute('href');
          if (raw === null) return '';
          const parsed = parseElementUrl(this);
          return parsed ? parsed.href : raw;
        },
        set(v) { this.setAttribute('href', String(v)); },
        enumerable: true, configurable: true,
      },
      origin: {
        get() { const p = parseElementUrl(this); return p ? p.origin : ''; },
        enumerable: true, configurable: true,
      },
      protocol: {
        get() { const p = parseElementUrl(this); return p ? p.protocol : ':'; },
        set(v) { setElementUrlPart(this, 'protocol', v); },
        enumerable: true, configurable: true,
      },
      username: {
        get() { const p = parseElementUrl(this); return p ? p.username : ''; },
        set(v) { setElementUrlPart(this, 'username', v); },
        enumerable: true, configurable: true,
      },
      password: {
        get() { const p = parseElementUrl(this); return p ? p.password : ''; },
        set(v) { setElementUrlPart(this, 'password', v); },
        enumerable: true, configurable: true,
      },
      host: {
        get() { const p = parseElementUrl(this); return p ? p.host : ''; },
        set(v) { setElementUrlPart(this, 'host', v); },
        enumerable: true, configurable: true,
      },
      hostname: {
        get() { const p = parseElementUrl(this); return p ? p.hostname : ''; },
        set(v) { setElementUrlPart(this, 'hostname', v); },
        enumerable: true, configurable: true,
      },
      port: {
        get() { const p = parseElementUrl(this); return p ? p.port : ''; },
        set(v) { setElementUrlPart(this, 'port', v); },
        enumerable: true, configurable: true,
      },
      pathname: {
        get() { const p = parseElementUrl(this); return p ? p.pathname : ''; },
        set(v) { setElementUrlPart(this, 'pathname', v); },
        enumerable: true, configurable: true,
      },
      search: {
        get() { const p = parseElementUrl(this); return p ? p.search : ''; },
        set(v) { setElementUrlPart(this, 'search', v); },
        enumerable: true, configurable: true,
      },
      hash: {
        get() { const p = parseElementUrl(this); return p ? p.hash : ''; },
        set(v) { setElementUrlPart(this, 'hash', v); },
        enumerable: true, configurable: true,
      },
      toString: {
        value: function toString() { return this.href; },
        writable: true, enumerable: true, configurable: true,
      },
    });
  }

  // Custom Elements state (declared before HTMLElement so constructor can read it)
  const customByName = new Map();
  const customByCtor = new Map();
  const whenDefinedWaiters = new Map();
  const upgradeStack = [];
  const internalsMap = new WeakMap();
  const FORBIDDEN_CE_NAMES = new Set([
    'annotation-xml', 'color-profile', 'font-face', 'font-face-src',
    'font-face-uri', 'font-face-format', 'font-face-name', 'missing-glyph',
  ]);
  const VALID_CE_NAME_RE = /^[a-z][a-z0-9._-]*-[a-z0-9._-]*$/;

  function isValidCustomElementName(name) {
    return typeof name === 'string' && VALID_CE_NAME_RE.test(name) && !FORBIDDEN_CE_NAMES.has(name);
  }

  // Natively focusable tags
  function isFocusableElement(el) {
    if (!el || el.nodeType !== 1 || !el.isConnected) return false;
    if (el.hasAttribute('disabled') && isDisableableControl(el)) return false;
    if (el.hasAttribute('inert')) return false;
    if (el.hasAttribute('tabindex')) {
      const n = parseInt(el.getAttribute('tabindex'), 10);
      if (!Number.isNaN(n)) return true;
    }
    if (el.isContentEditable) return true;
    const tag = el.localName;
    if ((tag === 'a' || tag === 'area') && el.hasAttribute('href')) return true;
    if (tag === 'input' && el.type !== 'hidden') return true;
    return tag === 'button' || tag === 'select' || tag === 'textarea' || tag === 'summary' || tag === 'iframe';
  }

  function isDisableableControl(el) {
    const tag = el.localName;
    return (
      tag === 'button' || tag === 'input' || tag === 'select' ||
      tag === 'textarea' || tag === 'fieldset' || tag === 'optgroup' || tag === 'option'
    );
  }

  function isEffectivelyDisabled(el) {
    if (el.hasAttribute('disabled')) return true;
    // Disabled ancestor <fieldset> disables descendants except inside its first <legend>
    let cur = el.parentElement;
    let prev = el;
    while (cur) {
      if (cur.localName === 'fieldset' && cur.namespaceURI === HTML_NS && cur.hasAttribute('disabled')) {
        let firstLegend = null;
        for (let c = cur.firstElementChild; c; c = c.nextElementSibling) {
          if (c.localName === 'legend' && c.namespaceURI === HTML_NS) { firstLegend = c; break; }
        }
        if (!firstLegend || (prev !== firstLegend && !firstLegend.contains(el))) return true;
      }
      prev = cur;
      cur = cur.parentElement;
    }
    return false;
  }

  // innerText helper
  const BLOCK_TAGS = new Set([
    'address', 'article', 'aside', 'blockquote', 'dd', 'details', 'dialog', 'div', 'dl', 'dt',
    'fieldset', 'figcaption', 'figure', 'footer', 'form', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6',
    'header', 'hgroup', 'hr', 'li', 'main', 'nav', 'ol', 'p', 'pre', 'section', 'table', 'tr', 'ul',
  ]);
  const SKIP_INNER_TEXT_TAGS = new Set(['script', 'style', 'noscript', 'template', 'head', 'title']);

  function computeInnerText(root) {
    const chunks = [];
    const stack = [{ node: root, after: false }];
    while (stack.length > 0) {
      const frame = stack.pop();
      const n = frame.node;
      if (frame.after) {
        if (chunks.length > 0 && chunks[chunks.length - 1] !== '\n') chunks.push('\n');
        continue;
      }
      if (n !== root && n.nodeType === 1) {
        if (SKIP_INNER_TEXT_TAGS.has(n.localName) || n.hasAttribute('hidden')) continue;
        if (getComputedSafe(id(n), 'display') === 'none') continue;
        if (n.localName === 'br') { chunks.push('\n'); continue; }
        if (BLOCK_TAGS.has(n.localName)) {
          if (chunks.length > 0 && chunks[chunks.length - 1] !== '\n') chunks.push('\n');
          stack.push({ node: n, after: true });
        }
      }
      if (n.nodeType === 3) {
        chunks.push(n.data);
      } else if (n.nodeType === 1 || n.nodeType === 11) {
        const kids = __anvil.children(id(n)) || [];
        for (let i = kids.length - 1; i >= 0; i--) {
          const w = wrap(kids[i]);
          if (w) stack.push({ node: w, after: false });
        }
      }
    }
    return chunks.join('').replace(/^\n+|\n+$/g, '');
  }

  // HTMLElement
  class HTMLElement extends Element {
    constructor() {
      if (new.target === HTMLElement) {
        throw new TypeError('Illegal constructor');
      }
      if (upgradeStack.length > 0) {
        return upgradeStack.pop();
      }
      const def = customByCtor.get(new.target);
      if (!def) {
        throw new TypeError('Illegal constructor');
      }
      const tag = def.extends || def.name;
      const nid = __anvil.create_element(tag, 'html');
      super(internalToken, nid);
      const m = getMeta(this);
      m.nsURI = HTML_NS;
      m.localName = tag;
      m.ownerDocument = win.document;
      m.customDef = def;
      m.customUpgraded = true;
      if (def.extends) {
        __anvil.set_attr(nid, 'is', def.name);
      }
      return this;
    }

    get dataset() {
      let map = datasetCache.get(this);
      if (!map) {
        map = createDOMStringMap(this);
        datasetCache.set(this, map);
      }
      return map;
    }

    get tabIndex() {
      const raw = this.getAttribute('tabindex');
      if (raw !== null) {
        const n = parseInt(raw, 10);
        if (!Number.isNaN(n)) return n;
      }
      const tag = this.localName;
      if ((tag === 'a' || tag === 'area') && this.hasAttribute('href')) return 0;
      if (tag === 'button' || tag === 'input' || tag === 'select' || tag === 'textarea' || tag === 'summary' || tag === 'iframe') {
        return 0;
      }
      return -1;
    }
    set tabIndex(v) { this.setAttribute('tabindex', String(v | 0)); }

    get draggable() {
      const raw = this.getAttribute('draggable');
      if (raw !== null) {
        const low = raw.toLowerCase();
        if (low === 'true') return true;
        if (low === 'false') return false;
      }
      return (this.localName === 'a' && this.hasAttribute('href')) || this.localName === 'img';
    }
    set draggable(v) { this.setAttribute('draggable', v ? 'true' : 'false'); }

    get spellcheck() {
      const raw = this.getAttribute('spellcheck');
      if (raw !== null) {
        const low = raw.toLowerCase();
        if (low === 'false') return false;
        if (low === 'true' || low === '') return true;
      }
      return true;
    }
    set spellcheck(v) { this.setAttribute('spellcheck', v ? 'true' : 'false'); }

    get translate() {
      const raw = this.getAttribute('translate');
      if (raw !== null) {
        const low = raw.toLowerCase();
        if (low === 'no') return false;
        if (low === 'yes' || low === '') return true;
      }
      return this.parentElement && this.parentElement instanceof HTMLElement
        ? this.parentElement.translate
        : true;
    }
    set translate(v) { this.setAttribute('translate', v ? 'yes' : 'no'); }

    get contentEditable() {
      const raw = this.getAttribute('contenteditable');
      if (raw === null) return 'inherit';
      const low = raw.toLowerCase();
      if (low === '' || low === 'true') return 'true';
      if (low === 'false') return 'false';
      if (low === 'plaintext-only') return 'plaintext-only';
      return 'inherit';
    }
    set contentEditable(v) {
      const low = String(v).toLowerCase();
      if (low === 'inherit') {
        this.removeAttribute('contenteditable');
      } else if (low === 'true' || low === 'false' || low === 'plaintext-only') {
        this.setAttribute('contenteditable', low);
      } else {
        throw new DOMException(
          `Failed to set 'contentEditable': The value provided ('${v}') is not valid.`,
          'SyntaxError'
        );
      }
    }

    get isContentEditable() {
      const ce = this.contentEditable;
      if (ce === 'true' || ce === 'plaintext-only') return true;
      if (ce === 'false') return false;
      return this.parentElement instanceof HTMLElement ? this.parentElement.isContentEditable : false;
    }

    get innerText() { return computeInnerText(this); }
    set innerText(v) {
      const s = v === null || v === undefined ? '' : String(v);
      while (this.firstChild) this.removeChild(this.firstChild);
      if (s === '') return;
      const doc = this.ownerDocument || win.document;
      const lines = s.split(/\r\n|\r|\n/);
      for (let i = 0; i < lines.length; i++) {
        if (i > 0) this.appendChild(doc.createElement('br'));
        if (lines[i].length > 0) this.appendChild(doc.createTextNode(lines[i]));
      }
    }

    get outerText() { return this.innerText; }
    set outerText(v) {
      const parent = this.parentNode;
      if (!parent) throw new DOMException("No parent node for 'outerText'.", 'NoModificationAllowedError');
      const doc = this.ownerDocument || win.document;
      parent.replaceChild(doc.createTextNode(String(v ?? '')), this);
    }

    // Offset geometry
    get offsetWidth() {
      const r = getPageRect(id(this));
      return r ? Math.round(r.w) : 0;
    }
    get offsetHeight() {
      const r = getPageRect(id(this));
      return r ? Math.round(r.h) : 0;
    }
    get offsetParent() {
      const nid = id(this);
      if (!this.isConnected || !getPageRect(nid)) return null;
      if (getComputedSafe(nid, 'display') === 'none' || getComputedSafe(nid, 'position') === 'fixed') {
        return null;
      }
      const tag = this.localName;
      if (tag === 'body' || tag === 'html') return null;
      let cur = this.parentElement;
      while (cur) {
        const pos = getComputedSafe(id(cur), 'position');
        if (pos && pos !== 'static') return cur;
        if (cur.localName === 'body') return cur;
        if (cur.localName === 'td' || cur.localName === 'th' || cur.localName === 'table') {
          return cur;
        }
        cur = cur.parentElement;
      }
      return null;
    }
    get offsetLeft() {
      const nid = id(this);
      const r = getPageRect(nid);
      if (!r) return 0;
      const op = this.offsetParent;
      if (!op) return Math.round(r.x);
      const pr = getPageRect(id(op));
      if (!pr) return Math.round(r.x);
      const pbl = parsePx(getComputedSafe(id(op), 'border-left-width'));
      return Math.round(r.x - (pr.x + pbl));
    }
    get offsetTop() {
      const nid = id(this);
      const r = getPageRect(nid);
      if (!r) return 0;
      const op = this.offsetParent;
      if (!op) return Math.round(r.y);
      const pr = getPageRect(id(op));
      if (!pr) return Math.round(r.y);
      const pbt = parsePx(getComputedSafe(id(op), 'border-top-width'));
      return Math.round(r.y - (pr.y + pbt));
    }

    click() {
      if (isDisableableControl(this) && isEffectivelyDisabled(this)) return;
      const saved = preActivation(this);
      const ev = new MouseEvent('click', {
        bubbles: true,
        cancelable: true,
        composed: true,
        view: win,
      });
      const notCanceled = this.dispatchEvent(ev);
      if (notCanceled) handleActivation(this, ev, saved);
      else if (saved) cancelActivation(this, saved);
    }

    focus() {
      if (!isFocusableElement(this)) return;
      const nid = id(this);
      if (typeof __anvil.focused === 'function' && __anvil.focused() === nid) return;
      if (typeof __anvil.set_focused === 'function') __anvil.set_focused(nid);
      I.setFocus(this);
    }

    blur() {
      const nid = id(this);
      if (typeof __anvil.focused === 'function' && __anvil.focused() !== nid) return;
      if (typeof __anvil.set_focused === 'function') __anvil.set_focused(null);
      I.setFocus(null);
    }

    attachInternals() {
      if (internalsMap.has(this)) {
        throw new DOMException('ElementInternals for the specified element was already attached.', 'NotSupportedError');
      }
      const m = getMeta(this);
      const internals = new ElementInternals(internalToken, this, m.customDef || null);
      internalsMap.set(this, internals);
      return internals;
    }
  }

  reflectString(HTMLElement.prototype, 'title');
  reflectString(HTMLElement.prototype, 'lang');
  reflectEnum(HTMLElement.prototype, 'dir', 'dir', ['ltr', 'rtl', 'auto'], '', '');
  reflectString(HTMLElement.prototype, 'accessKey', 'accesskey');
  reflectString(HTMLElement.prototype, 'inputMode', 'inputmode');
  reflectString(HTMLElement.prototype, 'enterKeyHint', 'enterkeyhint');
  reflectString(HTMLElement.prototype, 'autocapitalize');
  reflectString(HTMLElement.prototype, 'popover');
  reflectString(HTMLElement.prototype, 'nonce');
  reflectBool(HTMLElement.prototype, 'hidden');
  reflectBool(HTMLElement.prototype, 'inert');
  reflectBool(HTMLElement.prototype, 'autofocus');
  I.defineEventHandlers(HTMLElement.prototype, I.WINDOW_EVENT_HANDLERS);
  define('HTMLElement', HTMLElement);
  I.HTMLElement = HTMLElement;

  class HTMLUnknownElement extends HTMLElement {}
  define('HTMLUnknownElement', HTMLUnknownElement);
  I.HTMLUnknownElement = HTMLUnknownElement;

  function registerTag(cls, ...tags) {
    for (let i = 0; i < tags.length; i++) {
      I.classes[tags[i]] = cls;
    }
    return cls;
  }

  // ElementInternals (for form-associated & general custom elements)
  const internalsState = new WeakMap();

  class ElementInternals {
    constructor(token, el, def) {
      if (token !== internalToken) throw new TypeError('Illegal constructor');
      internalsState.set(this, {
        el,
        def,
        formValue: null,
        state: null,
        flags: {},
        validationMessage: '',
        states: new Set(),
      });
    }
    get shadowRoot() { return I.hostToShadow.get(internalsState.get(this).el) || null; }
    get states() { return internalsState.get(this).states; }
    get form() {
      const s = internalsState.get(this);
      if (!s.def || !s.def.formAssociated) {
        throw new DOMException('The target element is not a form-associated custom element.', 'NotSupportedError');
      }
      return findFormOwner(s.el);
    }
    get willValidate() {
      const s = internalsState.get(this);
      if (!s.def || !s.def.formAssociated) {
        throw new DOMException('The target element is not a form-associated custom element.', 'NotSupportedError');
      }
      return !isEffectivelyDisabled(s.el);
    }
    get validity() {
      const s = internalsState.get(this);
      if (!s.def || !s.def.formAssociated) {
        throw new DOMException('The target element is not a form-associated custom element.', 'NotSupportedError');
      }
      return createValidityStateFromFlags(s.flags);
    }
    get validationMessage() {
      const s = internalsState.get(this);
      if (!s.def || !s.def.formAssociated) {
        throw new DOMException('The target element is not a form-associated custom element.', 'NotSupportedError');
      }
      return s.validationMessage;
    }
    setFormValue(value, state) {
      const s = internalsState.get(this);
      if (!s.def || !s.def.formAssociated) {
        throw new DOMException('The target element is not a form-associated custom element.', 'NotSupportedError');
      }
      s.formValue = value === null || value === undefined ? null : value;
      s.state = state !== undefined ? state : s.formValue;
    }
    setValidity(flags = {}, message = '') {
      const s = internalsState.get(this);
      if (!s.def || !s.def.formAssociated) {
        throw new DOMException('The target element is not a form-associated custom element.', 'NotSupportedError');
      }
      const hasInvalid = Object.values(flags).some(Boolean);
      if (hasInvalid && !message) {
        throw new TypeError("Failed to execute 'setValidity' on 'ElementInternals': The second argument should not be empty if one or more flags in the first argument are true.");
      }
      s.flags = Object.assign({}, flags);
      s.validationMessage = hasInvalid ? String(message) : '';
    }
    checkValidity() {
      const s = internalsState.get(this);
      if (!this.willValidate || this.validity.valid) return true;
      s.el.dispatchEvent(new Event('invalid', { bubbles: false, cancelable: true }));
      return false;
    }
    reportValidity() { return this.checkValidity(); }
    get labels() { return getLabelsForControl(internalsState.get(this).el); }
  }
  define('ElementInternals', ElementInternals);

  // ValidityState & Constraint Validation
  const validityProvider = new WeakMap();

  class ValidityState {
    constructor(token, getFlags) {
      if (token !== internalToken) throw new TypeError('Illegal constructor');
      validityProvider.set(this, getFlags);
    }
    get valueMissing() { return Boolean(validityProvider.get(this)().valueMissing); }
    get typeMismatch() { return Boolean(validityProvider.get(this)().typeMismatch); }
    get patternMismatch() { return Boolean(validityProvider.get(this)().patternMismatch); }
    get tooLong() { return Boolean(validityProvider.get(this)().tooLong); }
    get tooShort() { return Boolean(validityProvider.get(this)().tooShort); }
    get rangeUnderflow() { return Boolean(validityProvider.get(this)().rangeUnderflow); }
    get rangeOverflow() { return Boolean(validityProvider.get(this)().rangeOverflow); }
    get stepMismatch() { return Boolean(validityProvider.get(this)().stepMismatch); }
    get badInput() { return Boolean(validityProvider.get(this)().badInput); }
    get customError() { return Boolean(validityProvider.get(this)().customError); }
    get valid() {
      const f = validityProvider.get(this)();
      return !(
        f.valueMissing || f.typeMismatch || f.patternMismatch ||
        f.tooLong || f.tooShort || f.rangeUnderflow || f.rangeOverflow ||
        f.stepMismatch || f.badInput || f.customError
      );
    }
  }
  define('ValidityState', ValidityState);

  function createValidityStateFromFlags(flags) {
    return new ValidityState(internalToken, () => flags);
  }

  const formControlState = new WeakMap();
  function getControlState(el) {
    let s = formControlState.get(el);
    if (!s) {
      s = {
        dirtyValue: false,
        value: null,
        checked: false,
        indeterminate: false,
        dirtySelected: false,
        selected: false,
        selStart: 0,
        selEnd: 0,
        selDir: 'none',
        customValidity: '',
      };
      formControlState.set(el, s);
    }
    return s;
  }

  function findFormOwner(el) {
    const formAttr = el.getAttribute('form');
    if (formAttr !== null) {
      if (formAttr === '') return null;
      const root = el.getRootNode();
      const target = root && typeof root.getElementById === 'function' ? root.getElementById(formAttr) : null;
      return target instanceof HTMLFormElement ? target : null;
    }
    if (typeof __anvil.parser_form_owner === 'function') {
      const owner = wrap(__anvil.parser_form_owner(id(el)));
      if (owner && owner.getRootNode() === el.getRootNode()) return owner;
    }
    let cur = el.parentElement;
    while (cur) {
      if (cur instanceof HTMLFormElement) return cur;
      cur = cur.parentElement;
    }
    return null;
  }

  const LABELABLE_TAGS = new Set(['button', 'input', 'meter', 'output', 'progress', 'select', 'textarea']);
  function isLabelable(el) {
    if (!el || el.nodeType !== 1 || el.namespaceURI !== HTML_NS) return false;
    if (el.localName === 'input' && el.type === 'hidden') return false;
    if (LABELABLE_TAGS.has(el.localName)) return true;
    const m = getMeta(el);
    return Boolean(m.customDef && m.customDef.formAssociated);
  }

  function getLabelsForControl(el) {
    return createLiveNodeList(() => {
      if (!isLabelable(el)) return [];
      const root = el.getRootNode();
      if (!root) return [];
      return findByTagName(root, 'label').filter((lbl) => lbl.control === el);
    });
  }

  function getRadioGroup(radio) {
    const name = radio.name;
    if (!name) return [radio];
    const form = radio.form;
    const root = form || radio.getRootNode();
    if (!root) return [radio];
    return findByTagName(root, 'input').filter(
      (el) => el.type === 'radio' && el.name === name && el.form === form
    );
  }

  const EMAIL_RE = /^[a-zA-Z0-9.!#$%&'*+/=?^_`{|}~-]+@[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*$/;
  const URL_SCHEME_RE = /^[a-zA-Z][a-zA-Z0-9+.-]*:\/\/.+/;

  function computeInputValidity(el) {
    const st = getControlState(el);
    const type = el.type;
    const val = el.value;
    const flags = {
      valueMissing: false,
      typeMismatch: false,
      patternMismatch: false,
      tooLong: false,
      tooShort: false,
      rangeUnderflow: false,
      rangeOverflow: false,
      stepMismatch: false,
      badInput: false,
      customError: st.customValidity !== '',
    };

    if (el.required) {
      if (type === 'checkbox') {
        if (!el.checked) flags.valueMissing = true;
      } else if (type === 'radio') {
        const group = getRadioGroup(el);
        if (!group.some((r) => r.checked)) flags.valueMissing = true;
      } else if (val === '') {
        flags.valueMissing = true;
      }
    }

    if (val !== '') {
      if (type === 'email') {
        const parts = el.multiple ? val.split(',').map((p) => p.trim()) : [val];
        if (parts.some((p) => !EMAIL_RE.test(p))) flags.typeMismatch = true;
      } else if (type === 'url') {
        if (!URL_SCHEME_RE.test(val)) flags.typeMismatch = true;
      }

      const pat = el.getAttribute('pattern');
      if (pat !== null && (type === 'text' || type === 'search' || type === 'url' || type === 'tel' || type === 'email' || type === 'password')) {
        try {
          const re = new RegExp(`^(?:${pat})$`, 'u');
          if (!re.test(val)) flags.patternMismatch = true;
        } catch {}
      }

      if (type === 'number' || type === 'range') {
        const num = Number(val);
        if (Number.isNaN(num)) {
          flags.badInput = true;
        } else {
          const minAttr = el.getAttribute('min');
          const maxAttr = el.getAttribute('max');
          const stepAttr = el.getAttribute('step');
          const min = minAttr !== null && minAttr !== '' ? Number(minAttr) : NaN;
          const max = maxAttr !== null && maxAttr !== '' ? Number(maxAttr) : NaN;
          if (!Number.isNaN(min) && num < min) flags.rangeUnderflow = true;
          if (!Number.isNaN(max) && num > max) flags.rangeOverflow = true;
          if (stepAttr !== null && stepAttr.toLowerCase() !== 'any') {
            const step = Number(stepAttr);
            if (Number.isFinite(step) && step > 0) {
              const base = !Number.isNaN(min) ? min : 0;
              const rem = Math.abs((num - base) % step);
              if (rem > 1e-9 && Math.abs(rem - step) > 1e-9) flags.stepMismatch = true;
            }
          }
        }
      }

      const maxLen = el.maxLength;
      const minLen = el.minLength;
      if (st.dirtyValue && maxLen >= 0 && val.length > maxLen) flags.tooLong = true;
      if (minLen >= 0 && val.length < minLen) flags.tooShort = true;
    }

    return flags;
  }

  function validationMessageFromFlags(flags, customMsg) {
    if (customMsg) return customMsg;
    if (flags.valueMissing) return 'Please fill out this field.';
    if (flags.typeMismatch) return 'Please enter a valid value.';
    if (flags.patternMismatch) return 'Please match the requested format.';
    if (flags.tooLong) return 'Please shorten this text.';
    if (flags.tooShort) return 'Please lengthen this text.';
    if (flags.rangeUnderflow) return 'Value is below the minimum.';
    if (flags.rangeOverflow) return 'Value exceeds the maximum.';
    if (flags.stepMismatch) return 'Please enter a valid step value.';
    if (flags.badInput) return 'Please enter a valid value.';
    return '';
  }

  // RadioNodeList & HTMLFormControlsCollection & HTMLOptionsCollection
  class RadioNodeList extends NodeList {
    get value() {
      const len = this.length;
      for (let i = 0; i < len; i++) {
        const el = this.item(i);
        if (el && el.localName === 'input' && el.type === 'radio' && el.checked) {
          return el.value;
        }
      }
      return '';
    }
    set value(v) {
      const target = String(v);
      const len = this.length;
      for (let i = 0; i < len; i++) {
        const el = this.item(i);
        if (el && el.localName === 'input' && el.type === 'radio' && el.value === target) {
          el.checked = true;
          return;
        }
      }
    }
  }
  define('RadioNodeList', RadioNodeList);

  class HTMLFormControlsCollection extends HTMLCollection {
    namedItem(name) {
      const key = String(name);
      if (!key) return null;
      const matches = [];
      const len = this.length;
      for (let i = 0; i < len; i++) {
        const el = this.item(i);
        if (el && (el.getAttribute('id') === key || el.getAttribute('name') === key)) {
          matches.push(el);
        }
      }
      if (matches.length === 0) return null;
      if (matches.length === 1) return matches[0];
      // Return live RadioNodeList
      const col = this;
      return I.createLiveHTMLCollection(
        () => {
          const out = [];
          const l = col.length;
          for (let i = 0; i < l; i++) {
            const el = col.item(i);
            if (el && (el.getAttribute('id') === key || el.getAttribute('name') === key)) out.push(el);
          }
          return out;
        },
        RadioNodeList.prototype,
        null
      );
    }
  }
  define('HTMLFormControlsCollection', HTMLFormControlsCollection);

  const optionsColSelect = new WeakMap();
  class HTMLOptionsCollection extends HTMLCollection {
    get length() {
      const sel = optionsColSelect.get(this);
      return sel ? sel.length : super.length;
    }
    set length(v) {
      const sel = optionsColSelect.get(this);
      if (sel) sel.length = v;
    }
    get selectedIndex() {
      const sel = optionsColSelect.get(this);
      return sel ? sel.selectedIndex : -1;
    }
    set selectedIndex(v) {
      const sel = optionsColSelect.get(this);
      if (sel) sel.selectedIndex = v;
    }
    add(element, before = null) {
      const sel = optionsColSelect.get(this);
      if (sel) sel.add(element, before);
    }
    remove(index) {
      const sel = optionsColSelect.get(this);
      if (sel) sel.remove(index);
    }
  }
  define('HTMLOptionsCollection', HTMLOptionsCollection);

  // FormData
  const formDataEntries = new WeakMap();

  function normalizeFormDataValue(value, filename, method) {
    if (typeof win.Blob === 'function' && value instanceof win.Blob) {
      if (typeof win.File === 'function') {
        if (filename !== undefined) {
          return new win.File([value], String(filename), { type: value.type });
        }
        if (!(value instanceof win.File)) {
          return new win.File([value], 'blob', { type: value.type });
        }
      }
      return value;
    }
    if (filename !== undefined) {
      throw new TypeError(`Failed to execute '${method}' on 'FormData': parameter 2 is not of type 'Blob'.`);
    }
    return String(value);
  }

  function collectFormEntries(form, submitter) {
    const entries = [];
    const controls = getListedFormElements(form);
    for (let i = 0; i < controls.length; i++) {
      const el = controls[i];
      if (el.localName === 'fieldset' || el.localName === 'object' || el.localName === 'output') continue;
      if (isEffectivelyDisabled(el)) continue;

      const m = getMeta(el);
      if (m.customDef && m.customDef.formAssociated) {
        const inter = internalsMap.get(el);
        const st = inter && internalsState.get(inter);
        if (st && st.formValue !== null) {
          if (st.formValue instanceof FormData) {
            for (const [k, v] of st.formValue) entries.push([k, v]);
          } else {
            const name = el.getAttribute('name');
            if (name) entries.push([name, String(st.formValue)]);
          }
        }
        continue;
      }

      const name = el.getAttribute('name');
      if (!name) continue;
      const tag = el.localName;

      if (tag === 'button') {
        if (el === submitter) entries.push([name, el.value]);
        continue;
      }
      if (tag === 'input') {
        const type = el.type;
        if (type === 'submit' || type === 'reset' || type === 'button' || type === 'image') {
          if (el === submitter) entries.push([name, el.value]);
          continue;
        }
        if ((type === 'checkbox' || type === 'radio') && !el.checked) continue;
        entries.push([name, el.value]);
        continue;
      }
      if (tag === 'textarea') {
        entries.push([name, el.value]);
        continue;
      }
      if (tag === 'select') {
        const opts = getSelectOptions(el);
        for (let j = 0; j < opts.length; j++) {
          const opt = opts[j];
          if (opt.selected && !opt.disabled && !(opt.parentElement && opt.parentElement.localName === 'optgroup' && opt.parentElement.disabled)) {
            entries.push([name, opt.value]);
          }
        }
      }
    }
    return entries;
  }

  class FormData {
    constructor(form, submitter) {
      const entries = [];
      formDataEntries.set(this, entries);
      if (form !== undefined) {
        if (!(form instanceof HTMLFormElement)) {
          throw new TypeError("Failed to construct 'FormData': parameter 1 is not of type 'HTMLFormElement'.");
        }
        if (submitter !== undefined && submitter !== null) {
          if (!isSubmitButton(submitter)) {
            throw new TypeError("Failed to construct 'FormData': The specified element is not a submit button.");
          }
          if (submitter.form !== form) {
            throw new DOMException("Failed to construct 'FormData': The specified element is not owned by this form element.", 'NotFoundError');
          }
        }
        const collected = collectFormEntries(form, submitter || null);
        for (let i = 0; i < collected.length; i++) entries.push(collected[i]);
        form.dispatchEvent(new FormDataEvent('formdata', { bubbles: true, cancelable: false, formData: this }));
      }
    }

    append(name, value, filename) {
      if (arguments.length < 2) throw new TypeError("Failed to execute 'append' on 'FormData': 2 arguments required.");
      formDataEntries.get(this).push([String(name), normalizeFormDataValue(value, filename, 'append')]);
    }

    delete(name) {
      const key = String(name);
      const list = formDataEntries.get(this);
      for (let i = list.length - 1; i >= 0; i--) {
        if (list[i][0] === key) list.splice(i, 1);
      }
    }

    get(name) {
      const key = String(name);
      const list = formDataEntries.get(this);
      for (let i = 0; i < list.length; i++) {
        if (list[i][0] === key) return list[i][1];
      }
      return null;
    }

    getAll(name) {
      const key = String(name);
      const list = formDataEntries.get(this);
      const out = [];
      for (let i = 0; i < list.length; i++) {
        if (list[i][0] === key) out.push(list[i][1]);
      }
      return out;
    }

    has(name) {
      const key = String(name);
      const list = formDataEntries.get(this);
      for (let i = 0; i < list.length; i++) {
        if (list[i][0] === key) return true;
      }
      return false;
    }

    set(name, value, filename) {
      if (arguments.length < 2) throw new TypeError("Failed to execute 'set' on 'FormData': 2 arguments required.");
      const key = String(name);
      const val = normalizeFormDataValue(value, filename, 'set');
      const list = formDataEntries.get(this);
      let replaced = false;
      for (let i = 0; i < list.length; i++) {
        if (list[i][0] === key) {
          if (!replaced) {
            list[i][1] = val;
            replaced = true;
          } else {
            list.splice(i, 1);
            i--;
          }
        }
      }
      if (!replaced) list.push([key, val]);
    }

    *entries() {
      const list = formDataEntries.get(this);
      for (let i = 0; i < list.length; i++) yield [list[i][0], list[i][1]];
    }
    *keys() {
      const list = formDataEntries.get(this);
      for (let i = 0; i < list.length; i++) yield list[i][0];
    }
    *values() {
      const list = formDataEntries.get(this);
      for (let i = 0; i < list.length; i++) yield list[i][1];
    }
    forEach(cb, thisArg) {
      const list = formDataEntries.get(this);
      for (let i = 0; i < list.length; i++) cb.call(thisArg, list[i][1], list[i][0], this);
    }
    [Symbol.iterator]() { return this.entries(); }
  }
  define('FormData', FormData);

  // Listed form elements helper
  const LISTED_TAGS = new Set(['button', 'fieldset', 'input', 'object', 'output', 'select', 'textarea']);
  function getListedFormElements(form) {
    const root = form.getRootNode() || form;
    const all = walkSubtree(root);
    const out = [];
    for (let i = 0; i < all.length; i++) {
      const el = all[i];
      if (el.nodeType !== 1 || el.namespaceURI !== HTML_NS) continue;
      if (el.localName === 'input' && el.type === 'image') continue;
      const m = getMeta(el);
      const isListed = LISTED_TAGS.has(el.localName) || Boolean(m.customDef && m.customDef.formAssociated);
      if (isListed && findFormOwner(el) === form) out.push(el);
    }
    return out;
  }

  function isSubmitButton(el) {
    if (!el || el.nodeType !== 1 || el.namespaceURI !== HTML_NS) return false;
    if (el.localName === 'button') return el.type === 'submit';
    if (el.localName === 'input') return el.type === 'submit' || el.type === 'image';
    return false;
  }

  function performFormSubmission(form, submitter) {
    const method = (submitter && submitter.getAttribute('formmethod'))
      ? submitter.formMethod
      : form.method;
    if (method === 'dialog') {
      let cur = form.parentElement;
      while (cur) {
        if (cur instanceof HTMLDialogElement) {
          cur.close(submitter ? submitter.value : '');
          return;
        }
        cur = cur.parentElement;
      }
      return;
    }
    const fd = new FormData(form, submitter || null);
    const action = (submitter && submitter.getAttribute('formaction'))
      ? submitter.formAction
      : (form.getAttribute('action') ? form.action : (form.ownerDocument ? form.ownerDocument.URL : 'about:blank'));
    if (method === 'get' && typeof __anvil.navigate === 'function') {
      const params = [];
      for (const [k, v] of fd) {
        params.push(`${encodeURIComponent(k)}=${encodeURIComponent(String(v))}`);
      }
      const query = params.join('&');
      const base = action.split('#')[0].split('?')[0];
      __anvil.navigate(query ? `${base}?${query}` : base);
    }
  }

  // HTMLFormElement
  class HTMLFormElement extends HTMLElement {
    get elements() {
      const form = this;
      return createLiveHTMLCollection(
        () => getListedFormElements(form),
        HTMLFormControlsCollection.prototype,
        (items, name) => {
          const matches = items.filter((el) => el.getAttribute('id') === name || el.getAttribute('name') === name);
          if (matches.length === 0) return null;
          if (matches.length === 1) return matches[0];
          return createLiveHTMLCollection(
            () => getListedFormElements(form).filter((el) => el.getAttribute('id') === name || el.getAttribute('name') === name),
            RadioNodeList.prototype,
            null
          );
        }
      );
    }
    get length() { return getListedFormElements(this).length; }
    get encoding() { return this.enctype; }
    set encoding(v) { this.enctype = v; }

    checkValidity() {
      const controls = getListedFormElements(this);
      let allValid = true;
      for (let i = 0; i < controls.length; i++) {
        const el = controls[i];
        if (typeof el.checkValidity === 'function') {
          if (!el.checkValidity()) allValid = false;
        } else if (internalsMap.has(el)) {
          const inter = internalsMap.get(el);
          if (!inter.checkValidity()) allValid = false;
        }
      }
      return allValid;
    }

    reportValidity() { return this.checkValidity(); }

    reset() { resetForm(this, false); }

    submit() {
      performFormSubmission(this, null);
    }

    requestSubmit(submitter) {
      let sub = null;
      if (submitter !== undefined && submitter !== null) {
        if (!isSubmitButton(submitter)) {
          throw new TypeError("Failed to execute 'requestSubmit' on 'HTMLFormElement': The specified element is not a submit button.");
        }
        if (submitter.form !== this) {
          throw new DOMException("Failed to execute 'requestSubmit' on 'HTMLFormElement': The specified element is not owned by this form element.", 'NotFoundError');
        }
        sub = submitter;
      }
      if (validateAndFireSubmit(this, sub, false)) performFormSubmission(this, sub);
    }
  }

  // Interactive validation, then the submit event. True if the form should be sent.
  function validateAndFireSubmit(form, sub, trusted) {
    const skipValidation = form.noValidate || (sub && sub.formNoValidate);
    if (!skipValidation && !form.checkValidity()) {
      const bad = getListedFormElements(form).find((el) => el.willValidate && el.validity && !el.validity.valid);
      if (bad && typeof bad.focus === 'function') bad.focus();
      return false;
    }
    const init = { bubbles: true, cancelable: true, submitter: sub };
    const ev = trusted ? I.createTrustedEvent(SubmitEvent, 'submit', init) : new SubmitEvent('submit', init);
    return form.dispatchEvent(ev);
  }

  // Fires reset and puts every control back to its default. False if the event was cancelled.
  function resetForm(form, trusted) {
    const init = { bubbles: true, cancelable: true };
    const ev = trusted ? I.createTrustedEvent(Event, 'reset', init) : new Event('reset', init);
    if (!form.dispatchEvent(ev)) return false;
    {
      const controls = getListedFormElements(form);
      for (let i = 0; i < controls.length; i++) {
        const el = controls[i];
        const st = getControlState(el);
        st.dirtyValue = false;
        if (el.localName === 'input') __anvil.set_checked(id(el), null);
        st.dirtySelected = false;
        st.indeterminate = false;
        if (el.localName === 'input' || el.localName === 'textarea') {
          if (typeof __anvil.set_form_value === 'function') {
            __anvil.set_form_value(id(el), el.defaultValue);
          }
        } else if (el.localName === 'select') {
          const opts = getSelectOptions(el);
          for (let j = 0; j < opts.length; j++) {
            const os = getControlState(opts[j]);
            os.dirtySelected = false;
            os.selected = opts[j].defaultSelected;
          }
        } else {
          const m = getMeta(el);
          if (m.customDef && m.customDef.formAssociated && typeof m.customDef.formResetCallback === 'function') {
            m.customDef.formResetCallback.call(el);
          }
        }
        if (el.localName === 'select') syncSelect(el);
      }
    }
    return true;
  }
  reflectString(HTMLFormElement.prototype, 'name');
  reflectEnum(HTMLFormElement.prototype, 'method', 'method', ['get', 'post', 'dialog'], 'get', 'get');
  reflectUrl(HTMLFormElement.prototype, 'action');
  reflectEnum(HTMLFormElement.prototype, 'enctype', 'enctype', ['application/x-www-form-urlencoded', 'multipart/form-data', 'text/plain'], 'application/x-www-form-urlencoded');
  reflectString(HTMLFormElement.prototype, 'target');
  reflectBool(HTMLFormElement.prototype, 'noValidate', 'novalidate');
  reflectEnum(HTMLFormElement.prototype, 'autocomplete', 'autocomplete', ['on', 'off'], 'on');
  reflectString(HTMLFormElement.prototype, 'acceptCharset', 'accept-charset');
  reflectString(HTMLFormElement.prototype, 'rel');
  reflectTokenList(HTMLFormElement.prototype, 'relList', 'rel');
  define('HTMLFormElement', HTMLFormElement);
  registerTag(HTMLFormElement, 'form');

  // HTMLInputElement
  const VALID_INPUT_TYPES = new Set([
    'hidden', 'text', 'search', 'tel', 'url', 'email', 'password', 'date', 'month', 'week',
    'time', 'datetime-local', 'number', 'range', 'color', 'checkbox', 'radio', 'file',
    'submit', 'image', 'reset', 'button',
  ]);
  const SELECTION_INPUT_TYPES = new Set(['text', 'search', 'url', 'tel', 'password']);

  function checkSelectionSupported(input) {
    if (!SELECTION_INPUT_TYPES.has(input.type)) {
      throw new DOMException(
        `The input element's type ('${input.type}') does not support selection.`,
        'InvalidStateError'
      );
    }
  }

  function applyRangeText(el, replacement, start, end, selectionMode = 'preserve') {
    const val = el.value;
    const st = getControlState(el);
    let s = start === undefined ? st.selStart : Math.max(0, Math.min(val.length, start >>> 0));
    let e = end === undefined ? st.selEnd : Math.max(0, Math.min(val.length, end >>> 0));
    if (s > e) throw new DOMException('The start index is greater than the end index.', 'IndexSizeError');
    const rep = String(replacement);
    const oldStart = st.selStart;
    const oldEnd = st.selEnd;
    const newVal = val.slice(0, s) + rep + val.slice(e);
    el.value = newVal;

    const delta = rep.length - (e - s);
    if (selectionMode === 'select') {
      st.selStart = s;
      st.selEnd = s + rep.length;
    } else if (selectionMode === 'start') {
      st.selStart = s;
      st.selEnd = s;
    } else if (selectionMode === 'end') {
      st.selStart = s + rep.length;
      st.selEnd = s + rep.length;
    } else if (selectionMode === 'preserve') {
      let ns = oldStart;
      let ne = oldEnd;
      if (ns > e) ns += delta;
      else if (ns > s) ns = s;
      if (ne > e) ne += delta;
      else if (ne > s) ne = s + rep.length;
      st.selStart = Math.max(0, Math.min(newVal.length, ns));
      st.selEnd = Math.max(st.selStart, Math.min(newVal.length, ne));
    } else {
      throw new TypeError(`Invalid selectionMode '${selectionMode}'.`);
    }
  }

  class HTMLInputElement extends HTMLElement {
    get type() {
      const raw = this.getAttribute('type');
      if (raw === null) return 'text';
      const low = raw.toLowerCase();
      return VALID_INPUT_TYPES.has(low) ? low : 'text';
    }
    set type(v) { this.setAttribute('type', String(v)); }

    get form() { return findFormOwner(this); }
    get labels() { return getLabelsForControl(this); }
    get list() {
      const listId = this.getAttribute('list');
      if (!listId) return null;
      const root = this.getRootNode();
      const target = root && typeof root.getElementById === 'function' ? root.getElementById(listId) : null;
      return target instanceof HTMLDataListElement ? target : null;
    }

    get value() {
      const st = getControlState(this);
      const t = this.type;
      if (t === 'checkbox' || t === 'radio') {
        const attr = this.getAttribute('value');
        return attr === null ? 'on' : attr;
      }
      if (typeof __anvil.form_value === 'function') {
        const native = __anvil.form_value(id(this));
        if (native !== null && native !== undefined) return String(native);
      }
      if (st.dirtyValue) return st.value;
      return this.getAttribute('value') ?? '';
    }
    set value(v) {
      const s = v === null || v === undefined ? '' : String(v);
      const t = this.type;
      if (t === 'checkbox' || t === 'radio') {
        this.setAttribute('value', s);
        return;
      }
      const st = getControlState(this);
      st.dirtyValue = true;
      st.value = s;
      st.selStart = s.length;
      st.selEnd = s.length;
      st.selDir = 'none';
      if (typeof __anvil.set_form_value === 'function') {
        __anvil.set_form_value(id(this), s);
      }
    }

    get checked() {
      return __anvil.checked(id(this));
    }
    set checked(v) {
      const val = Boolean(v);
      __anvil.set_checked(id(this), val);
      if (val && this.type === 'radio') {
        const peers = getRadioGroup(this);
        for (let i = 0; i < peers.length; i++) {
          if (peers[i] !== this) {
            __anvil.set_checked(id(peers[i]), false);
          }
        }
      }
    }

    get indeterminate() { return getControlState(this).indeterminate; }
    set indeterminate(v) { getControlState(this).indeterminate = Boolean(v); }

    get valueAsNumber() {
      const t = this.type;
      const v = this.value;
      if (t === 'number' || t === 'range') {
        return v === '' ? NaN : Number(v);
      }
      if (t === 'date') {
        return v === '' ? NaN : Date.parse(v);
      }
      return NaN;
    }
    set valueAsNumber(v) {
      const n = Number(v);
      const t = this.type;
      if (t === 'number' || t === 'range') {
        this.value = Number.isFinite(n) ? String(n) : '';
      } else if (t === 'date') {
        this.value = Number.isFinite(n) ? new Date(n).toISOString().slice(0, 10) : '';
      } else {
        throw new DOMException(`The input type '${t}' does not support valueAsNumber.`, 'InvalidStateError');
      }
    }

    get valueAsDate() {
      if (this.type !== 'date') return null;
      const t = Date.parse(this.value);
      return Number.isNaN(t) ? null : new Date(t);
    }
    set valueAsDate(d) {
      if (this.type !== 'date') {
        throw new DOMException("The input type does not support valueAsDate.", 'InvalidStateError');
      }
      if (d === null || d === undefined || Number.isNaN(d.getTime())) this.value = '';
      else this.value = d.toISOString().slice(0, 10);
    }

    stepUp(n = 1) {
      const t = this.type;
      if (t !== 'number' && t !== 'range') {
        throw new DOMException("This form element does not support stepUp.", 'InvalidStateError');
      }
      const stepAttr = this.getAttribute('step');
      const step = stepAttr && stepAttr !== 'any' && Number(stepAttr) > 0 ? Number(stepAttr) : 1;
      const cur = this.value === '' ? 0 : Number(this.value);
      if (Number.isNaN(cur)) return;
      this.value = String(cur + step * (n | 0));
    }

    stepDown(n = 1) { this.stepUp(-(n | 0)); }

    get selectionStart() {
      if (!SELECTION_INPUT_TYPES.has(this.type)) return null;
      const st = getControlState(this);
      return Math.min(st.selStart, this.value.length);
    }
    set selectionStart(v) {
      checkSelectionSupported(this);
      const st = getControlState(this);
      const n = Math.max(0, Math.min(this.value.length, v >>> 0));
      st.selStart = n;
      if (st.selEnd < n) st.selEnd = n;
    }

    get selectionEnd() {
      if (!SELECTION_INPUT_TYPES.has(this.type)) return null;
      const st = getControlState(this);
      return Math.min(st.selEnd, this.value.length);
    }
    set selectionEnd(v) {
      checkSelectionSupported(this);
      const st = getControlState(this);
      const n = Math.max(0, Math.min(this.value.length, v >>> 0));
      st.selEnd = n;
      if (st.selStart > n) st.selStart = n;
    }

    get selectionDirection() {
      if (!SELECTION_INPUT_TYPES.has(this.type)) return null;
      return getControlState(this).selDir;
    }
    set selectionDirection(v) {
      checkSelectionSupported(this);
      const dir = String(v);
      getControlState(this).selDir = (dir === 'forward' || dir === 'backward') ? dir : 'none';
    }

    setSelectionRange(start, end, direction = 'none') {
      checkSelectionSupported(this);
      const len = this.value.length;
      let s = Math.max(0, Math.min(len, start >>> 0));
      const e = Math.max(0, Math.min(len, end >>> 0));
      if (s > e) s = e;
      const st = getControlState(this);
      st.selStart = s;
      st.selEnd = e;
      st.selDir = (direction === 'forward' || direction === 'backward') ? direction : 'none';
    }

    select() {
      const len = this.value.length;
      const st = getControlState(this);
      st.selStart = 0;
      st.selEnd = len;
      st.selDir = 'none';
      this.dispatchEvent(new Event('select', { bubbles: true, cancelable: false }));
    }

    setRangeText(replacement, start, end, selectionMode = 'preserve') {
      checkSelectionSupported(this);
      applyRangeText(this, replacement, start, end, selectionMode);
    }

    get files() {
      if (this.type !== 'file') return null;
      const st = getControlState(this);
      if (!st.files) st.files = Object.assign([], { item(i) { return this[i] || null; } });
      return st.files;
    }

    get willValidate() {
      const t = this.type;
      if (t === 'hidden' || t === 'reset' || t === 'button') return false;
      if (isEffectivelyDisabled(this) || this.readOnly) return false;
      for (let p = this.parentElement; p; p = p.parentElement) {
        if (p.localName === 'datalist') return false;
      }
      return true;
    }

    get validity() {
      return new ValidityState(internalToken, () => computeInputValidity(this));
    }

    get validationMessage() {
      if (!this.willValidate) return '';
      return validationMessageFromFlags(computeInputValidity(this), getControlState(this).customValidity);
    }

    setCustomValidity(error) {
      getControlState(this).customValidity = String(error);
    }

    checkValidity() {
      if (!this.willValidate || this.validity.valid) return true;
      this.dispatchEvent(new Event('invalid', { bubbles: false, cancelable: true }));
      return false;
    }

    reportValidity() { return this.checkValidity(); }
  }

  reflectString(HTMLInputElement.prototype, 'defaultValue', 'value');
  reflectBool(HTMLInputElement.prototype, 'defaultChecked', 'checked');
  reflectString(HTMLInputElement.prototype, 'name');
  reflectString(HTMLInputElement.prototype, 'placeholder');
  reflectString(HTMLInputElement.prototype, 'autocomplete');
  reflectString(HTMLInputElement.prototype, 'pattern');
  reflectString(HTMLInputElement.prototype, 'accept');
  reflectString(HTMLInputElement.prototype, 'alt');
  reflectUrl(HTMLInputElement.prototype, 'src');
  reflectString(HTMLInputElement.prototype, 'min');
  reflectString(HTMLInputElement.prototype, 'max');
  reflectString(HTMLInputElement.prototype, 'step');
  reflectString(HTMLInputElement.prototype, 'dirName', 'dirname');
  reflectBool(HTMLInputElement.prototype, 'disabled');
  reflectBool(HTMLInputElement.prototype, 'required');
  reflectBool(HTMLInputElement.prototype, 'readOnly', 'readonly');
  reflectBool(HTMLInputElement.prototype, 'multiple');
  reflectNonNegInt(HTMLInputElement.prototype, 'minLength', 'minlength', -1);
  reflectNonNegInt(HTMLInputElement.prototype, 'maxLength', 'maxlength', -1);
  reflectPosInt(HTMLInputElement.prototype, 'size', 'size', 20);
  reflectUInt(HTMLInputElement.prototype, 'width');
  reflectUInt(HTMLInputElement.prototype, 'height');
  reflectUrl(HTMLInputElement.prototype, 'formAction', 'formaction');
  reflectEnum(HTMLInputElement.prototype, 'formEnctype', 'formenctype', ['application/x-www-form-urlencoded', 'multipart/form-data', 'text/plain'], '');
  reflectEnum(HTMLInputElement.prototype, 'formMethod', 'formmethod', ['get', 'post', 'dialog'], '');
  reflectString(HTMLInputElement.prototype, 'formTarget', 'formtarget');
  reflectBool(HTMLInputElement.prototype, 'formNoValidate', 'formnovalidate');
  define('HTMLInputElement', HTMLInputElement);
  registerTag(HTMLInputElement, 'input');

  // HTMLTextAreaElement
  function computeTextAreaValidity(el) {
    const st = getControlState(el);
    const val = el.value;
    return {
      valueMissing: el.required && val === '',
      tooLong: st.dirtyValue && el.maxLength >= 0 && val.length > el.maxLength,
      tooShort: val.length > 0 && el.minLength >= 0 && val.length < el.minLength,
      customError: st.customValidity !== '',
    };
  }

  class HTMLTextAreaElement extends HTMLElement {
    get type() { return 'textarea'; }
    get form() { return findFormOwner(this); }
    get labels() { return getLabelsForControl(this); }

    get defaultValue() { return this.textContent; }
    set defaultValue(v) { this.textContent = String(v ?? ''); }

    get value() {
      const st = getControlState(this);
      if (typeof __anvil.form_value === 'function') {
        const native = __anvil.form_value(id(this));
        if (native !== null && native !== undefined) return String(native);
      }
      if (st.dirtyValue) return st.value;
      return this.textContent;
    }
    set value(v) {
      const s = v === null || v === undefined ? '' : String(v);
      const st = getControlState(this);
      st.dirtyValue = true;
      st.value = s;
      st.selStart = s.length;
      st.selEnd = s.length;
      st.selDir = 'none';
      if (typeof __anvil.set_form_value === 'function') {
        __anvil.set_form_value(id(this), s);
      }
    }

    get textLength() { return this.value.length; }

    get selectionStart() { return Math.min(getControlState(this).selStart, this.value.length); }
    set selectionStart(v) {
      const st = getControlState(this);
      const n = Math.max(0, Math.min(this.value.length, v >>> 0));
      st.selStart = n;
      if (st.selEnd < n) st.selEnd = n;
    }

    get selectionEnd() { return Math.min(getControlState(this).selEnd, this.value.length); }
    set selectionEnd(v) {
      const st = getControlState(this);
      const n = Math.max(0, Math.min(this.value.length, v >>> 0));
      st.selEnd = n;
      if (st.selStart > n) st.selStart = n;
    }

    get selectionDirection() { return getControlState(this).selDir; }
    set selectionDirection(v) {
      const dir = String(v);
      getControlState(this).selDir = (dir === 'forward' || dir === 'backward') ? dir : 'none';
    }

    setSelectionRange(start, end, direction = 'none') {
      const len = this.value.length;
      let s = Math.max(0, Math.min(len, start >>> 0));
      const e = Math.max(0, Math.min(len, end >>> 0));
      if (s > e) s = e;
      const st = getControlState(this);
      st.selStart = s;
      st.selEnd = e;
      st.selDir = (direction === 'forward' || direction === 'backward') ? direction : 'none';
    }

    select() {
      const len = this.value.length;
      const st = getControlState(this);
      st.selStart = 0;
      st.selEnd = len;
      st.selDir = 'none';
      this.dispatchEvent(new Event('select', { bubbles: true, cancelable: false }));
    }

    setRangeText(replacement, start, end, selectionMode = 'preserve') {
      applyRangeText(this, replacement, start, end, selectionMode);
    }

    get willValidate() { return !isEffectivelyDisabled(this) && !this.readOnly; }
    get validity() { return new ValidityState(internalToken, () => computeTextAreaValidity(this)); }
    get validationMessage() {
      if (!this.willValidate) return '';
      return validationMessageFromFlags(computeTextAreaValidity(this), getControlState(this).customValidity);
    }
    setCustomValidity(error) { getControlState(this).customValidity = String(error); }
    checkValidity() {
      if (!this.willValidate || this.validity.valid) return true;
      this.dispatchEvent(new Event('invalid', { bubbles: false, cancelable: true }));
      return false;
    }
    reportValidity() { return this.checkValidity(); }
  }
  reflectString(HTMLTextAreaElement.prototype, 'name');
  reflectString(HTMLTextAreaElement.prototype, 'placeholder');
  reflectString(HTMLTextAreaElement.prototype, 'autocomplete');
  reflectString(HTMLTextAreaElement.prototype, 'wrap');
  reflectString(HTMLTextAreaElement.prototype, 'dirName', 'dirname');
  reflectBool(HTMLTextAreaElement.prototype, 'disabled');
  reflectBool(HTMLTextAreaElement.prototype, 'required');
  reflectBool(HTMLTextAreaElement.prototype, 'readOnly', 'readonly');
  reflectPosInt(HTMLTextAreaElement.prototype, 'rows', 'rows', 2);
  reflectPosInt(HTMLTextAreaElement.prototype, 'cols', 'cols', 20);
  reflectNonNegInt(HTMLTextAreaElement.prototype, 'minLength', 'minlength', -1);
  reflectNonNegInt(HTMLTextAreaElement.prototype, 'maxLength', 'maxlength', -1);
  define('HTMLTextAreaElement', HTMLTextAreaElement);
  registerTag(HTMLTextAreaElement, 'textarea');

  // HTMLSelectElement & HTMLOptionElement & HTMLOptGroupElement
  function getSelectOptions(select) {
    const out = [];
    for (let c = select.firstElementChild; c; c = c.nextElementSibling) {
      if (c.localName === 'option' && c.namespaceURI === HTML_NS) {
        out.push(c);
      } else if (c.localName === 'optgroup' && c.namespaceURI === HTML_NS) {
        for (let g = c.firstElementChild; g; g = g.nextElementSibling) {
          if (g.localName === 'option' && g.namespaceURI === HTML_NS) out.push(g);
        }
      }
    }
    return out;
  }

  function findParentSelect(opt) {
    const p = opt.parentElement;
    if (!p) return null;
    if (p instanceof HTMLSelectElement) return p;
    if (p.localName === 'optgroup' && p.parentElement instanceof HTMLSelectElement) return p.parentElement;
    return null;
  }

  function ensureSingleSelectState(select) {
    if (select.multiple || select.size > 1) return;
    const opts = getSelectOptions(select);
    if (opts.length === 0) return;
    const explicit = opts.filter((o) => {
      const s = getControlState(o);
      return s.dirtySelected ? s.selected : o.hasAttribute('selected');
    });
    if (explicit.length === 0) {
      // Implicitly select first non-disabled option only if user hasn't explicitly deselected all
      const st = getControlState(select);
      if (!st.explicitNone) {
        const firstEnabled = opts.find((o) => !o.disabled);
        if (firstEnabled) {
          const os = getControlState(firstEnabled);
          os.dirtySelected = true;
          os.selected = true;
        }
      }
    } else if (explicit.length > 1) {
      // Last selected option wins in single-select
      for (let i = 0; i < explicit.length - 1; i++) {
        const os = getControlState(explicit[i]);
        os.dirtySelected = true;
        os.selected = false;
      }
    }
  }

  class HTMLOptionElement extends HTMLElement {
    get form() {
      const sel = findParentSelect(this);
      return sel ? sel.form : null;
    }
    get index() {
      const sel = findParentSelect(this);
      return sel ? getSelectOptions(sel).indexOf(this) : 0;
    }
    get text() { return this.textContent.replace(/[\t\n\f\r ]+/g, ' ').trim(); }
    set text(v) { this.textContent = String(v ?? ''); }
    get label() {
      const a = this.getAttribute('label');
      return a !== null ? a : this.text;
    }
    set label(v) { this.setAttribute('label', String(v)); }
    get value() {
      const a = this.getAttribute('value');
      return a !== null ? a : this.text;
    }
    set value(v) { this.setAttribute('value', String(v)); }

    get selected() {
      const sel = findParentSelect(this);
      if (sel) ensureSingleSelectState(sel);
      const st = getControlState(this);
      return st.dirtySelected ? st.selected : this.hasAttribute('selected');
    }
    set selected(v) {
      const val = Boolean(v);
      const st = getControlState(this);
      st.dirtySelected = true;
      st.selected = val;
      const sel = findParentSelect(this);
      if (sel && !sel.multiple && val) {
        getControlState(sel).explicitNone = false;
        const opts = getSelectOptions(sel);
        for (let i = 0; i < opts.length; i++) {
          if (opts[i] !== this) {
            const os = getControlState(opts[i]);
            os.dirtySelected = true;
            os.selected = false;
          }
        }
      }
      if (sel) syncSelect(sel);
    }
  }
  reflectBool(HTMLOptionElement.prototype, 'disabled');
  reflectBool(HTMLOptionElement.prototype, 'defaultSelected', 'selected');
  define('HTMLOptionElement', HTMLOptionElement);
  registerTag(HTMLOptionElement, 'option');

  function Option(text = '', value, defaultSelected = false, selected = false) {
    const opt = win.document.createElement('option');
    if (text !== undefined && text !== '') opt.textContent = String(text);
    if (value !== undefined) opt.setAttribute('value', String(value));
    if (defaultSelected) opt.defaultSelected = true;
    if (selected) opt.selected = true;
    return opt;
  }
  define('Option', Option);

  class HTMLOptGroupElement extends HTMLElement {}
  reflectBool(HTMLOptGroupElement.prototype, 'disabled');
  reflectString(HTMLOptGroupElement.prototype, 'label');
  define('HTMLOptGroupElement', HTMLOptGroupElement);
  registerTag(HTMLOptGroupElement, 'optgroup');

  // Keeps the page's copy of a select's value (painting, native submission) in step with scripts.
  // A multiple select has no single value, so the page goes back to reading the options.
  function syncSelect(sel) {
    if (typeof __anvil.set_form_value !== 'function') return;
    __anvil.set_form_value(id(sel), sel.multiple ? null : sel.value);
  }

  class HTMLSelectElement extends HTMLElement {
    get type() { return this.multiple ? 'select-multiple' : 'select-one'; }
    get form() { return findFormOwner(this); }
    get labels() { return getLabelsForControl(this); }

    get options() {
      const sel = this;
      const col = createLiveHTMLCollection(() => getSelectOptions(sel), HTMLOptionsCollection.prototype);
      optionsColSelect.set(col, sel);
      return col;
    }

    get selectedOptions() {
      const sel = this;
      return createLiveHTMLCollection(() => {
        ensureSingleSelectState(sel);
        return getSelectOptions(sel).filter((o) => o.selected);
      });
    }

    get length() { return getSelectOptions(this).length; }
    set length(newLen) {
      const target = newLen >>> 0;
      const opts = getSelectOptions(this);
      if (target < opts.length) {
        for (let i = opts.length - 1; i >= target; i--) opts[i].remove();
      } else {
        const doc = this.ownerDocument || win.document;
        for (let i = opts.length; i < target; i++) this.appendChild(doc.createElement('option'));
      }
    }

    get selectedIndex() {
      ensureSingleSelectState(this);
      const opts = getSelectOptions(this);
      for (let i = 0; i < opts.length; i++) {
        if (opts[i].selected) return i;
      }
      return -1;
    }
    set selectedIndex(idx) {
      const n = idx | 0;
      const opts = getSelectOptions(this);
      const selSt = getControlState(this);
      selSt.explicitNone = n < 0 || n >= opts.length;
      for (let i = 0; i < opts.length; i++) {
        const os = getControlState(opts[i]);
        os.dirtySelected = true;
        os.selected = i === n;
      }
      syncSelect(this);
    }

    get value() {
      const idx = this.selectedIndex;
      if (idx < 0) return '';
      const opts = getSelectOptions(this);
      return opts[idx] ? opts[idx].value : '';
    }
    set value(v) {
      const target = String(v);
      const opts = getSelectOptions(this);
      let matched = false;
      for (let i = 0; i < opts.length; i++) {
        const os = getControlState(opts[i]);
        os.dirtySelected = true;
        if (!matched && opts[i].value === target) {
          os.selected = true;
          matched = true;
        } else {
          os.selected = false;
        }
      }
      getControlState(this).explicitNone = !matched;
      syncSelect(this);
    }

    item(index) {
      const opts = getSelectOptions(this);
      return opts[index >>> 0] || null;
    }

    namedItem(name) {
      const key = String(name);
      const opts = getSelectOptions(this);
      return opts.find((o) => o.getAttribute('id') === key) || opts.find((o) => o.getAttribute('name') === key) || null;
    }

    add(element, before = null) {
      if (!(element instanceof HTMLOptionElement) && !(element instanceof HTMLOptGroupElement)) {
        throw new TypeError("Failed to execute 'add' on 'HTMLSelectElement': parameter 1 is not an option or optgroup.");
      }
      let ref = null;
      if (typeof before === 'number') {
        ref = this.item(before);
      } else if (before instanceof HTMLElement) {
        ref = before;
      }
      if (ref && ref.parentNode === this) this.insertBefore(element, ref);
      else this.appendChild(element);
    }

    remove(index) {
      if (arguments.length === 0) {
        Element.prototype.remove.call(this);
        return;
      }
      const opt = this.item(index | 0);
      if (opt && opt.parentNode) opt.parentNode.removeChild(opt);
    }

    get willValidate() { return !isEffectivelyDisabled(this); }
    get validity() {
      return new ValidityState(internalToken, () => {
        const st = getControlState(this);
        const valueMissing = this.required && this.value === '';
        return { valueMissing, customError: st.customValidity !== '' };
      });
    }
    get validationMessage() {
      if (!this.willValidate) return '';
      const f = { valueMissing: this.required && this.value === '', customError: getControlState(this).customValidity !== '' };
      return validationMessageFromFlags(f, getControlState(this).customValidity);
    }
    setCustomValidity(error) { getControlState(this).customValidity = String(error); }
    checkValidity() {
      if (!this.willValidate || this.validity.valid) return true;
      this.dispatchEvent(new Event('invalid', { bubbles: false, cancelable: true }));
      return false;
    }
    reportValidity() { return this.checkValidity(); }
  }
  reflectString(HTMLSelectElement.prototype, 'name');
  reflectString(HTMLSelectElement.prototype, 'autocomplete');
  reflectBool(HTMLSelectElement.prototype, 'disabled');
  reflectBool(HTMLSelectElement.prototype, 'required');
  reflectBool(HTMLSelectElement.prototype, 'multiple');
  reflectUInt(HTMLSelectElement.prototype, 'size', 'size', 0);
  define('HTMLSelectElement', HTMLSelectElement);
  registerTag(HTMLSelectElement, 'select');

  // HTMLButtonElement
  class HTMLButtonElement extends HTMLElement {
    get form() { return findFormOwner(this); }
    get labels() { return getLabelsForControl(this); }
    get willValidate() {
      return !isEffectivelyDisabled(this) && this.type !== 'button' && this.type !== 'reset';
    }
    get validity() {
      return new ValidityState(internalToken, () => ({ customError: getControlState(this).customValidity !== '' }));
    }
    get validationMessage() {
      return this.willValidate ? getControlState(this).customValidity : '';
    }
    setCustomValidity(error) { getControlState(this).customValidity = String(error); }
    checkValidity() {
      if (!this.willValidate || this.validity.valid) return true;
      this.dispatchEvent(new Event('invalid', { bubbles: false, cancelable: true }));
      return false;
    }
    reportValidity() { return this.checkValidity(); }
  }
  reflectEnum(HTMLButtonElement.prototype, 'type', 'type', ['submit', 'reset', 'button'], 'submit', 'submit');
  reflectString(HTMLButtonElement.prototype, 'name');
  reflectString(HTMLButtonElement.prototype, 'value');
  reflectBool(HTMLButtonElement.prototype, 'disabled');
  reflectUrl(HTMLButtonElement.prototype, 'formAction', 'formaction');
  reflectEnum(HTMLButtonElement.prototype, 'formEnctype', 'formenctype', ['application/x-www-form-urlencoded', 'multipart/form-data', 'text/plain'], '');
  reflectEnum(HTMLButtonElement.prototype, 'formMethod', 'formmethod', ['get', 'post', 'dialog'], '');
  reflectString(HTMLButtonElement.prototype, 'formTarget', 'formtarget');
  reflectBool(HTMLButtonElement.prototype, 'formNoValidate', 'formnovalidate');
  define('HTMLButtonElement', HTMLButtonElement);
  registerTag(HTMLButtonElement, 'button');

  // HTMLLabelElement
  class HTMLLabelElement extends HTMLElement {
    get control() {
      const forId = this.getAttribute('for');
      if (forId !== null) {
        if (forId === '') return null;
        const root = this.getRootNode();
        const target = root && typeof root.getElementById === 'function' ? root.getElementById(forId) : null;
        return target && isLabelable(target) ? target : null;
      }
      const nodes = walkSubtree(this);
      for (let i = 1; i < nodes.length; i++) {
        if (isLabelable(nodes[i])) return nodes[i];
      }
      return null;
    }
    get form() {
      const c = this.control;
      return c && 'form' in c ? c.form : null;
    }
  }
  reflectString(HTMLLabelElement.prototype, 'htmlFor', 'for');
  define('HTMLLabelElement', HTMLLabelElement);
  registerTag(HTMLLabelElement, 'label');

  // Remaining form-related elements
  class HTMLDataListElement extends HTMLElement {
    get options() { return createLiveHTMLCollection(() => findByTagName(this, 'option')); }
  }
  define('HTMLDataListElement', HTMLDataListElement);
  registerTag(HTMLDataListElement, 'datalist');

  class HTMLFieldSetElement extends HTMLElement {
    get type() { return 'fieldset'; }
    get form() { return findFormOwner(this); }
    get elements() {
      return createLiveHTMLCollection(() =>
        walkSubtree(this).slice(1).filter((el) => el.nodeType === 1 && LISTED_TAGS.has(el.localName))
      );
    }
    get willValidate() { return false; }
    get validity() { return createValidityStateFromFlags({}); }
    get validationMessage() { return ''; }
    checkValidity() { return true; }
    reportValidity() { return true; }
    setCustomValidity(msg) { getControlState(this).customValidity = String(msg); }
  }
  reflectBool(HTMLFieldSetElement.prototype, 'disabled');
  reflectString(HTMLFieldSetElement.prototype, 'name');
  define('HTMLFieldSetElement', HTMLFieldSetElement);
  registerTag(HTMLFieldSetElement, 'fieldset');

  class HTMLLegendElement extends HTMLElement {
    get form() {
      return this.parentElement instanceof HTMLFieldSetElement ? this.parentElement.form : null;
    }
  }
  reflectString(HTMLLegendElement.prototype, 'align');
  define('HTMLLegendElement', HTMLLegendElement);
  registerTag(HTMLLegendElement, 'legend');

  class HTMLOutputElement extends HTMLElement {
    get type() { return 'output'; }
    get form() { return findFormOwner(this); }
    get labels() { return getLabelsForControl(this); }
    get defaultValue() {
      const st = getControlState(this);
      return st.dirtyValue ? (st.defaultValue ?? '') : this.textContent;
    }
    set defaultValue(v) {
      const s = String(v ?? '');
      const st = getControlState(this);
      st.defaultValue = s;
      if (!st.dirtyValue) this.textContent = s;
    }
    get value() { return this.textContent; }
    set value(v) {
      const st = getControlState(this);
      if (!st.dirtyValue) { st.defaultValue = this.textContent; st.dirtyValue = true; }
      this.textContent = String(v ?? '');
    }
    get willValidate() { return false; }
    get validity() { return createValidityStateFromFlags({}); }
    get validationMessage() { return ''; }
    checkValidity() { return true; }
    reportValidity() { return true; }
    setCustomValidity(msg) { getControlState(this).customValidity = String(msg); }
  }
  reflectString(HTMLOutputElement.prototype, 'name');
  reflectTokenList(HTMLOutputElement.prototype, 'htmlFor', 'for');
  define('HTMLOutputElement', HTMLOutputElement);
  registerTag(HTMLOutputElement, 'output');

  class HTMLProgressElement extends HTMLElement {
    get max() {
      const raw = this.getAttribute('max');
      const n = raw !== null ? parseFloat(raw) : 1;
      return Number.isFinite(n) && n > 0 ? n : 1;
    }
    set max(v) { const n = Number(v); if (Number.isFinite(n) && n > 0) this.setAttribute('max', String(n)); }
    get value() {
      const raw = this.getAttribute('value');
      if (raw === null) return 0;
      const n = parseFloat(raw);
      return Number.isFinite(n) && n >= 0 ? Math.min(n, this.max) : 0;
    }
    set value(v) { const n = Number(v); if (Number.isFinite(n)) this.setAttribute('value', String(Math.max(0, n))); }
    get position() { return this.hasAttribute('value') ? this.value / this.max : -1; }
    get labels() { return getLabelsForControl(this); }
  }
  define('HTMLProgressElement', HTMLProgressElement);
  registerTag(HTMLProgressElement, 'progress');

  class HTMLMeterElement extends HTMLElement {
    get min() { const n = parseFloat(this.getAttribute('min')); return Number.isFinite(n) ? n : 0; }
    set min(v) { this.setAttribute('min', String(Number(v))); }
    get max() { const n = parseFloat(this.getAttribute('max')); return Number.isFinite(n) ? Math.max(n, this.min) : Math.max(1, this.min); }
    set max(v) { this.setAttribute('max', String(Number(v))); }
    get value() { const n = parseFloat(this.getAttribute('value')); return Number.isFinite(n) ? Math.min(this.max, Math.max(this.min, n)) : this.min; }
    set value(v) { this.setAttribute('value', String(Number(v))); }
    get low() { const n = parseFloat(this.getAttribute('low')); return Number.isFinite(n) ? Math.min(this.max, Math.max(this.min, n)) : this.min; }
    set low(v) { this.setAttribute('low', String(Number(v))); }
    get high() { const n = parseFloat(this.getAttribute('high')); return Number.isFinite(n) ? Math.min(this.max, Math.max(this.low, n)) : this.max; }
    set high(v) { this.setAttribute('high', String(Number(v))); }
    get optimum() { const n = parseFloat(this.getAttribute('optimum')); return Number.isFinite(n) ? Math.min(this.max, Math.max(this.min, n)) : (this.min + this.max) / 2; }
    set optimum(v) { this.setAttribute('optimum', String(Number(v))); }
    get labels() { return getLabelsForControl(this); }
  }
  define('HTMLMeterElement', HTMLMeterElement);
  registerTag(HTMLMeterElement, 'meter');

  // Anchor & Area
  class HTMLAnchorElement extends HTMLElement {
    get text() { return this.textContent; }
    set text(v) { this.textContent = String(v ?? ''); }
  }
  installUrlDecomposition(HTMLAnchorElement.prototype);
  reflectString(HTMLAnchorElement.prototype, 'target');
  reflectString(HTMLAnchorElement.prototype, 'download');
  reflectString(HTMLAnchorElement.prototype, 'ping');
  reflectString(HTMLAnchorElement.prototype, 'rel');
  reflectTokenList(HTMLAnchorElement.prototype, 'relList', 'rel');
  reflectString(HTMLAnchorElement.prototype, 'hreflang');
  reflectString(HTMLAnchorElement.prototype, 'type');
  reflectString(HTMLAnchorElement.prototype, 'referrerPolicy', 'referrerpolicy');
  define('HTMLAnchorElement', HTMLAnchorElement);
  registerTag(HTMLAnchorElement, 'a');

  class HTMLAreaElement extends HTMLElement {}
  installUrlDecomposition(HTMLAreaElement.prototype);
  reflectString(HTMLAreaElement.prototype, 'alt');
  reflectString(HTMLAreaElement.prototype, 'coords');
  reflectString(HTMLAreaElement.prototype, 'shape');
  reflectString(HTMLAreaElement.prototype, 'target');
  reflectString(HTMLAreaElement.prototype, 'download');
  reflectString(HTMLAreaElement.prototype, 'ping');
  reflectString(HTMLAreaElement.prototype, 'rel');
  reflectTokenList(HTMLAreaElement.prototype, 'relList', 'rel');
  reflectString(HTMLAreaElement.prototype, 'referrerPolicy', 'referrerpolicy');
  define('HTMLAreaElement', HTMLAreaElement);
  registerTag(HTMLAreaElement, 'area');

  // Image
  const imgState = new WeakMap();
  I.markResourceLoaded = (el, ok) => {
    if (el instanceof HTMLImageElement) {
      let s = imgState.get(el);
      if (!s) { s = { complete: false, naturalWidth: 0, naturalHeight: 0 }; imgState.set(el, s); }
      s.complete = true;
      if (ok && s.naturalWidth === 0) {
        const r = getPageRect(id(el));
        if (r) { s.naturalWidth = Math.round(r.w); s.naturalHeight = Math.round(r.h); }
      }
    }
  };

  class HTMLImageElement extends HTMLElement {
    get width() {
      const a = this.getAttribute('width');
      if (a !== null) { const n = parseInt(a, 10); if (!Number.isNaN(n) && n >= 0) return n; }
      const r = getPageRect(id(this));
      return r ? Math.round(r.w) : this.naturalWidth;
    }
    set width(v) { this.setAttribute('width', String(v >>> 0)); }
    get height() {
      const a = this.getAttribute('height');
      if (a !== null) { const n = parseInt(a, 10); if (!Number.isNaN(n) && n >= 0) return n; }
      const r = getPageRect(id(this));
      return r ? Math.round(r.h) : this.naturalHeight;
    }
    set height(v) { this.setAttribute('height', String(v >>> 0)); }
    get naturalWidth() { const s = imgState.get(this); return s ? s.naturalWidth : 0; }
    get naturalHeight() { const s = imgState.get(this); return s ? s.naturalHeight : 0; }
    get complete() {
      if (!this.hasAttribute('src') || this.getAttribute('src') === '') return true;
      const s = imgState.get(this);
      return Boolean(s && s.complete);
    }
    get currentSrc() { return this.src; }
    decode() { return Promise.resolve(); }
  }
  reflectString(HTMLImageElement.prototype, 'alt');
  reflectUrl(HTMLImageElement.prototype, 'src');
  reflectString(HTMLImageElement.prototype, 'srcset');
  reflectString(HTMLImageElement.prototype, 'sizes');
  reflectString(HTMLImageElement.prototype, 'crossOrigin', 'crossorigin');
  reflectString(HTMLImageElement.prototype, 'useMap', 'usemap');
  reflectBool(HTMLImageElement.prototype, 'isMap', 'ismap');
  reflectString(HTMLImageElement.prototype, 'referrerPolicy', 'referrerpolicy');
  reflectEnum(HTMLImageElement.prototype, 'decoding', 'decoding', ['sync', 'async', 'auto'], 'auto', 'auto');
  reflectEnum(HTMLImageElement.prototype, 'loading', 'loading', ['eager', 'lazy'], 'eager', 'eager');
  reflectEnum(HTMLImageElement.prototype, 'fetchPriority', 'fetchpriority', ['high', 'low', 'auto'], 'auto', 'auto');
  define('HTMLImageElement', HTMLImageElement);
  registerTag(HTMLImageElement, 'img');

  function Image(width, height) {
    const img = win.document.createElement('img');
    if (width !== undefined) img.width = width;
    if (height !== undefined) img.height = height;
    return img;
  }
  define('Image', Image);

  // Script
  const scriptAsyncDefault = new WeakMap();
  class HTMLScriptElement extends HTMLElement {
    get text() { return this.textContent; }
    set text(v) { this.textContent = String(v ?? ''); }
    get async() {
      if (this.hasAttribute('async')) return true;
      return Boolean(scriptAsyncDefault.get(this));
    }
    set async(v) {
      scriptAsyncDefault.set(this, false);
      if (v) this.setAttribute('async', '');
      else this.removeAttribute('async');
    }
    static supports(type) {
      const t = String(type);
      return t === 'classic' || t === 'module' || t === 'importmap';
    }
  }
  reflectUrl(HTMLScriptElement.prototype, 'src');
  reflectString(HTMLScriptElement.prototype, 'type');
  reflectBool(HTMLScriptElement.prototype, 'noModule', 'nomodule');
  reflectBool(HTMLScriptElement.prototype, 'defer');
  reflectString(HTMLScriptElement.prototype, 'crossOrigin', 'crossorigin');
  reflectString(HTMLScriptElement.prototype, 'integrity');
  reflectString(HTMLScriptElement.prototype, 'referrerPolicy', 'referrerpolicy');
  reflectTokenList(HTMLScriptElement.prototype, 'blocking', 'blocking');
  reflectEnum(HTMLScriptElement.prototype, 'fetchPriority', 'fetchpriority', ['high', 'low', 'auto'], 'auto', 'auto');
  define('HTMLScriptElement', HTMLScriptElement);
  registerTag(HTMLScriptElement, 'script');

  // Template & Slot
  const templateContentCache = new WeakMap();
  class HTMLTemplateElement extends HTMLElement {
    get content() {
      let frag = templateContentCache.get(this);
      if (!frag) {
        const nid = id(this);
        let fid = typeof __anvil.template === 'function' ? __anvil.template(nid) : null;
        if (fid === null || fid === undefined) fid = __anvil.create_fragment();
        frag = wrap(fid);
        getMeta(frag).templateContent = true;
        templateContentCache.set(this, frag);
      }
      return frag;
    }
    get innerHTML() {
      return __anvil.inner_html(id(this.content), false) ?? '';
    }
    set innerHTML(v) {
      I.setInnerHTMLImpl(this.content, v);
    }
  }
  reflectString(HTMLTemplateElement.prototype, 'shadowRootMode', 'shadowrootmode');
  reflectBool(HTMLTemplateElement.prototype, 'shadowRootDelegatesFocus', 'shadowrootdelegatesfocus');
  reflectBool(HTMLTemplateElement.prototype, 'shadowRootClonable', 'shadowrootclonable');
  reflectBool(HTMLTemplateElement.prototype, 'shadowRootSerializable', 'shadowrootserializable');
  define('HTMLTemplateElement', HTMLTemplateElement);
  registerTag(HTMLTemplateElement, 'template');

  class HTMLSlotElement extends HTMLElement {
    assignedNodes(options = {}) {
      return I.getAssignedNodes(this, Boolean(options && options.flatten));
    }
    assignedElements(options = {}) {
      return this.assignedNodes(options).filter((n) => n.nodeType === 1);
    }
    assign(...nodes) {
      I.assignManualSlot(this, nodes);
    }
  }
  reflectString(HTMLSlotElement.prototype, 'name');
  define('HTMLSlotElement', HTMLSlotElement);
  registerTag(HTMLSlotElement, 'slot');

  // Dialog & Details
  const dialogState = new WeakMap();
  function getDialogState(d) {
    let s = dialogState.get(d);
    if (!s) { s = { returnValue: '', modal: false }; dialogState.set(d, s); }
    return s;
  }

  class HTMLDialogElement extends HTMLElement {
    get returnValue() { return getDialogState(this).returnValue; }
    set returnValue(v) { getDialogState(this).returnValue = String(v); }

    show() {
      if (this.open) return;
      this.setAttribute('open', '');
      getDialogState(this).modal = false;
    }

    showModal() {
      if (this.open) {
        throw new DOMException("Failed to execute 'showModal' on 'HTMLDialogElement': The element already has an 'open' attribute, and therefore cannot be opened modally.", 'InvalidStateError');
      }
      if (!this.isConnected) {
        throw new DOMException("Failed to execute 'showModal' on 'HTMLDialogElement': The element is not in a Document.", 'InvalidStateError');
      }
      this.setAttribute('open', '');
      getDialogState(this).modal = true;
      // Focus autofocus descendant or first focusable descendant
      const nodes = walkSubtree(this).slice(1);
      const target =
        nodes.find((n) => n.nodeType === 1 && n.hasAttribute('autofocus') && isFocusableElement(n)) ||
        nodes.find((n) => isFocusableElement(n)) ||
        this;
      if (typeof target.focus === 'function') target.focus();
    }

    close(returnValue) {
      if (!this.open) return;
      this.removeAttribute('open');
      const st = getDialogState(this);
      st.modal = false;
      if (returnValue !== undefined) st.returnValue = String(returnValue);
      this.dispatchEvent(new Event('close', { bubbles: false, cancelable: false }));
    }

    requestClose(returnValue) {
      if (!this.open) return;
      const cancelEv = new Event('cancel', { bubbles: false, cancelable: true });
      if (this.dispatchEvent(cancelEv)) {
        this.close(returnValue);
      }
    }
  }
  reflectBool(HTMLDialogElement.prototype, 'open');
  define('HTMLDialogElement', HTMLDialogElement);
  registerTag(HTMLDialogElement, 'dialog');

  function closeExclusiveDetailsPeers(details) {
    const groupName = details.getAttribute('name');
    if (!groupName) return;
    const root = details.getRootNode();
    if (!root) return;
    const all = findByTagName(root, 'details');
    for (let i = 0; i < all.length; i++) {
      if (all[i] !== details && all[i].getAttribute('name') === groupName && all[i].open) {
        all[i].removeAttribute('open');
        all[i].dispatchEvent(new Event('toggle', { bubbles: false, cancelable: false }));
      }
    }
  }

  class HTMLDetailsElement extends HTMLElement {
    get open() { return this.hasAttribute('open'); }
    set open(v) {
      const next = Boolean(v);
      const prev = this.hasAttribute('open');
      if (next === prev) return;
      if (next) {
        closeExclusiveDetailsPeers(this);
        this.setAttribute('open', '');
      } else {
        this.removeAttribute('open');
      }
      this.dispatchEvent(new Event('toggle', { bubbles: false, cancelable: false }));
    }
  }
  reflectString(HTMLDetailsElement.prototype, 'name');
  define('HTMLDetailsElement', HTMLDetailsElement);
  registerTag(HTMLDetailsElement, 'details');

  // Canvas (2D backed by Rust tiny-skia; webgl/webgl2 return null)
  class HTMLCanvasElement extends HTMLElement {
    getContext(contextId, options) {
      if (I.canvas && typeof I.canvas.getContext === 'function') {
        return I.canvas.getContext(this, contextId, options);
      }
      return null;
    }
    toDataURL(type, quality) {
      if (I.canvas && typeof I.canvas.toDataURL === 'function') {
        return I.canvas.toDataURL(this, type, quality);
      }
      return 'data:,';
    }
    toBlob(callback, type, quality) {
      if (I.canvas && typeof I.canvas.toBlob === 'function') {
        return I.canvas.toBlob(this, callback, type, quality);
      }
      if (typeof callback === 'function') Promise.resolve().then(() => callback(null));
    }
  }
  function reflectCanvasDim(proto, prop, defaultVal) {
    Object.defineProperty(proto, prop, {
      get() {
        const v = this.getAttribute(prop);
        if (v === null) return defaultVal;
        const n = parseInt(v, 10);
        return Number.isNaN(n) || n < 0 ? defaultVal : n;
      },
      set(v) {
        const n = v >>> 0;
        const clamped = n > 0x7FFFFFFF ? defaultVal : n;
        this.setAttribute(prop, String(clamped));
        if (I.canvas && typeof I.canvas.onResize === 'function') {
          I.canvas.onResize(this);
        }
      },
      enumerable: true,
      configurable: true,
    });
  }
  reflectCanvasDim(HTMLCanvasElement.prototype, 'width', 300);
  reflectCanvasDim(HTMLCanvasElement.prototype, 'height', 150);
  define('HTMLCanvasElement', HTMLCanvasElement);
  registerTag(HTMLCanvasElement, 'canvas');

  // Tables
  class HTMLTableCellElement extends HTMLElement {
    get cellIndex() {
      const tr = this.parentElement;
      if (!(tr instanceof HTMLTableRowElement)) return -1;
      const cells = Array.from(tr.cells);
      return cells.indexOf(this);
    }
  }
  reflectPosInt(HTMLTableCellElement.prototype, 'colSpan', 'colspan', 1);
  reflectUInt(HTMLTableCellElement.prototype, 'rowSpan', 'rowspan', 1);
  reflectString(HTMLTableCellElement.prototype, 'headers');
  reflectString(HTMLTableCellElement.prototype, 'scope');
  reflectString(HTMLTableCellElement.prototype, 'abbr');
  reflectString(HTMLTableCellElement.prototype, 'align');
  define('HTMLTableCellElement', HTMLTableCellElement);
  registerTag(HTMLTableCellElement, 'td', 'th');

  class HTMLTableRowElement extends HTMLElement {
    get cells() {
      return createLiveHTMLCollection(() =>
        Array.from(this.children).filter((c) => c.localName === 'td' || c.localName === 'th')
      );
    }
    get sectionRowIndex() {
      const p = this.parentElement;
      if (!p) return -1;
      const rows = Array.from(p.children).filter((c) => c.localName === 'tr');
      return rows.indexOf(this);
    }
    get rowIndex() {
      let cur = this.parentElement;
      if (cur && (cur.localName === 'thead' || cur.localName === 'tbody' || cur.localName === 'tfoot')) {
        cur = cur.parentElement;
      }
      if (!(cur instanceof HTMLTableElement)) return -1;
      return Array.from(cur.rows).indexOf(this);
    }
    insertCell(index = -1) {
      const cells = Array.from(this.cells);
      const idx = index | 0;
      if (idx < -1 || idx > cells.length) {
        throw new DOMException(`Index ${idx} out of bounds.`, 'IndexSizeError');
      }
      const td = (this.ownerDocument || win.document).createElement('td');
      if (idx === -1 || idx === cells.length) this.appendChild(td);
      else this.insertBefore(td, cells[idx]);
      return td;
    }
    deleteCell(index) {
      const cells = Array.from(this.cells);
      let idx = index | 0;
      if (idx === -1) idx = cells.length - 1;
      if (idx < 0 || idx >= cells.length) {
        throw new DOMException(`Index ${index} out of bounds.`, 'IndexSizeError');
      }
      cells[idx].remove();
    }
  }
  reflectString(HTMLTableRowElement.prototype, 'align');
  define('HTMLTableRowElement', HTMLTableRowElement);
  registerTag(HTMLTableRowElement, 'tr');

  class HTMLTableSectionElement extends HTMLElement {
    get rows() {
      return createLiveHTMLCollection(() => Array.from(this.children).filter((c) => c.localName === 'tr'));
    }
    insertRow(index = -1) {
      const rows = Array.from(this.rows);
      const idx = index | 0;
      if (idx < -1 || idx > rows.length) {
        throw new DOMException(`Index ${idx} out of bounds.`, 'IndexSizeError');
      }
      const tr = (this.ownerDocument || win.document).createElement('tr');
      if (idx === -1 || idx === rows.length) this.appendChild(tr);
      else this.insertBefore(tr, rows[idx]);
      return tr;
    }
    deleteRow(index) {
      const rows = Array.from(this.rows);
      let idx = index | 0;
      if (idx === -1) idx = rows.length - 1;
      if (idx < 0 || idx >= rows.length) {
        throw new DOMException(`Index ${index} out of bounds.`, 'IndexSizeError');
      }
      rows[idx].remove();
    }
  }
  reflectString(HTMLTableSectionElement.prototype, 'align');
  define('HTMLTableSectionElement', HTMLTableSectionElement);
  registerTag(HTMLTableSectionElement, 'thead', 'tbody', 'tfoot');

  class HTMLTableCaptionElement extends HTMLElement {}
  reflectString(HTMLTableCaptionElement.prototype, 'align');
  define('HTMLTableCaptionElement', HTMLTableCaptionElement);
  registerTag(HTMLTableCaptionElement, 'caption');

  class HTMLTableColElement extends HTMLElement {}
  reflectPosInt(HTMLTableColElement.prototype, 'span', 'span', 1);
  reflectString(HTMLTableColElement.prototype, 'align');
  define('HTMLTableColElement', HTMLTableColElement);
  registerTag(HTMLTableColElement, 'col', 'colgroup');

  class HTMLTableElement extends HTMLElement {
    get caption() { return Array.from(this.children).find((c) => c.localName === 'caption') || null; }
    set caption(v) {
      if (v !== null && !(v instanceof HTMLTableCaptionElement)) throw new TypeError('Must be HTMLTableCaptionElement');
      this.deleteCaption();
      if (v) this.insertBefore(v, this.firstChild);
    }
    get tHead() { return Array.from(this.children).find((c) => c.localName === 'thead') || null; }
    set tHead(v) {
      if (v !== null && !(v instanceof HTMLTableSectionElement && v.localName === 'thead')) throw new TypeError('Must be thead');
      this.deleteTHead();
      if (v) this.appendChild(v);
    }
    get tFoot() { return Array.from(this.children).find((c) => c.localName === 'tfoot') || null; }
    set tFoot(v) {
      if (v !== null && !(v instanceof HTMLTableSectionElement && v.localName === 'tfoot')) throw new TypeError('Must be tfoot');
      this.deleteTFoot();
      if (v) this.appendChild(v);
    }
    get tBodies() {
      return createLiveHTMLCollection(() => Array.from(this.children).filter((c) => c.localName === 'tbody'));
    }
    get rows() {
      return createLiveHTMLCollection(() => {
        const kids = Array.from(this.children);
        const headRows = [];
        const bodyRows = [];
        const footRows = [];
        for (let i = 0; i < kids.length; i++) {
          const c = kids[i];
          if (c.localName === 'thead') headRows.push(...Array.from(c.children).filter((r) => r.localName === 'tr'));
          else if (c.localName === 'tbody') bodyRows.push(...Array.from(c.children).filter((r) => r.localName === 'tr'));
          else if (c.localName === 'tr') bodyRows.push(c);
          else if (c.localName === 'tfoot') footRows.push(...Array.from(c.children).filter((r) => r.localName === 'tr'));
        }
        return [...headRows, ...bodyRows, ...footRows];
      });
    }
    createCaption() {
      if (this.caption) return this.caption;
      const c = (this.ownerDocument || win.document).createElement('caption');
      this.insertBefore(c, this.firstChild);
      return c;
    }
    deleteCaption() { const c = this.caption; if (c) c.remove(); }
    createTHead() {
      if (this.tHead) return this.tHead;
      const th = (this.ownerDocument || win.document).createElement('thead');
      this.appendChild(th);
      return th;
    }
    deleteTHead() { const th = this.tHead; if (th) th.remove(); }
    createTFoot() {
      if (this.tFoot) return this.tFoot;
      const tf = (this.ownerDocument || win.document).createElement('tfoot');
      this.appendChild(tf);
      return tf;
    }
    deleteTFoot() { const tf = this.tFoot; if (tf) tf.remove(); }
    createTBody() {
      const tb = (this.ownerDocument || win.document).createElement('tbody');
      this.appendChild(tb);
      return tb;
    }
    insertRow(index = -1) {
      const rows = Array.from(this.rows);
      const idx = index | 0;
      if (idx < -1 || idx > rows.length) throw new DOMException(`Index ${idx} out of bounds.`, 'IndexSizeError');
      const tr = (this.ownerDocument || win.document).createElement('tr');
      if (rows.length === 0 && this.tBodies.length === 0) {
        const tb = this.createTBody();
        tb.appendChild(tr);
      } else if (idx === -1 || idx === rows.length) {
        const lastRow = rows[rows.length - 1];
        const parent = lastRow ? lastRow.parentElement : this.tBodies[this.tBodies.length - 1];
        parent.appendChild(tr);
      } else {
        rows[idx].parentElement.insertBefore(tr, rows[idx]);
      }
      return tr;
    }
    deleteRow(index) {
      const rows = Array.from(this.rows);
      let idx = index | 0;
      if (idx === -1) idx = rows.length - 1;
      if (idx < 0 || idx >= rows.length) throw new DOMException(`Index ${index} out of bounds.`, 'IndexSizeError');
      rows[idx].remove();
    }
  }
  reflectString(HTMLTableElement.prototype, 'align');
  reflectString(HTMLTableElement.prototype, 'border');
  reflectString(HTMLTableElement.prototype, 'cellPadding', 'cellpadding');
  reflectString(HTMLTableElement.prototype, 'cellSpacing', 'cellspacing');
  reflectString(HTMLTableElement.prototype, 'width');
  define('HTMLTableElement', HTMLTableElement);
  registerTag(HTMLTableElement, 'table');

  // Media elements
  const mediaState = new WeakMap();
  function getMediaState(el) {
    let s = mediaState.get(el);
    if (!s) {
      s = { currentTime: 0, volume: 1, muted: el.hasAttribute('muted'), playbackRate: 1, defaultPlaybackRate: 1, paused: true };
      mediaState.set(el, s);
    }
    return s;
  }

  class HTMLMediaElement extends HTMLElement {
    get currentSrc() { return this.src; }
    get duration() { return NaN; }
    get paused() { return getMediaState(this).paused; }
    get ended() { return false; }
    get readyState() { return 0; }
    get networkState() { return 0; }
    get currentTime() { return getMediaState(this).currentTime; }
    set currentTime(v) { getMediaState(this).currentTime = Number(v) || 0; }
    get volume() { return getMediaState(this).volume; }
    set volume(v) {
      const n = Number(v);
      if (!Number.isFinite(n) || n < 0 || n > 1) throw new DOMException('Volume must be between 0 and 1.', 'IndexSizeError');
      getMediaState(this).volume = n;
    }
    get muted() { return getMediaState(this).muted; }
    set muted(v) { getMediaState(this).muted = Boolean(v); }
    get playbackRate() { return getMediaState(this).playbackRate; }
    set playbackRate(v) { getMediaState(this).playbackRate = Number(v) || 1; }
    get defaultPlaybackRate() { return getMediaState(this).defaultPlaybackRate; }
    set defaultPlaybackRate(v) { getMediaState(this).defaultPlaybackRate = Number(v) || 1; }
    play() { return Promise.reject(new DOMException('Media playback is not supported.', 'NotSupportedError')); }
    pause() { getMediaState(this).paused = true; }
    load() {}
    canPlayType() { return ''; }
  }
  for (const [k, v] of [
    ['NETWORK_EMPTY', 0], ['NETWORK_IDLE', 1], ['NETWORK_LOADING', 2], ['NETWORK_NO_SOURCE', 3],
    ['HAVE_NOTHING', 0], ['HAVE_METADATA', 1], ['HAVE_CURRENT_DATA', 2], ['HAVE_FUTURE_DATA', 3], ['HAVE_ENOUGH_DATA', 4],
  ]) {
    Object.defineProperty(HTMLMediaElement, k, { value: v, enumerable: true });
    Object.defineProperty(HTMLMediaElement.prototype, k, { value: v, enumerable: true });
  }
  reflectUrl(HTMLMediaElement.prototype, 'src');
  reflectString(HTMLMediaElement.prototype, 'crossOrigin', 'crossorigin');
  reflectString(HTMLMediaElement.prototype, 'preload');
  reflectBool(HTMLMediaElement.prototype, 'autoplay');
  reflectBool(HTMLMediaElement.prototype, 'loop');
  reflectBool(HTMLMediaElement.prototype, 'controls');
  reflectBool(HTMLMediaElement.prototype, 'defaultMuted', 'muted');
  define('HTMLMediaElement', HTMLMediaElement);

  class HTMLVideoElement extends HTMLMediaElement {
    get videoWidth() { return 0; }
    get videoHeight() { return 0; }
  }
  reflectUInt(HTMLVideoElement.prototype, 'width');
  reflectUInt(HTMLVideoElement.prototype, 'height');
  reflectUrl(HTMLVideoElement.prototype, 'poster');
  reflectBool(HTMLVideoElement.prototype, 'playsInline', 'playsinline');
  define('HTMLVideoElement', HTMLVideoElement);
  registerTag(HTMLVideoElement, 'video');

  class HTMLAudioElement extends HTMLMediaElement {}
  define('HTMLAudioElement', HTMLAudioElement);
  registerTag(HTMLAudioElement, 'audio');

  function Audio(src) {
    const a = win.document.createElement('audio');
    a.setAttribute('preload', 'auto');
    if (src !== undefined) a.src = String(src);
    return a;
  }
  define('Audio', Audio);

  class HTMLTrackElement extends HTMLElement {}
  reflectString(HTMLTrackElement.prototype, 'kind');
  reflectUrl(HTMLTrackElement.prototype, 'src');
  reflectString(HTMLTrackElement.prototype, 'srclang');
  reflectString(HTMLTrackElement.prototype, 'label');
  reflectBool(HTMLTrackElement.prototype, 'default');
  define('HTMLTrackElement', HTMLTrackElement);
  registerTag(HTMLTrackElement, 'track');

  // All remaining standard HTML element classes
  class HTMLHtmlElement extends HTMLElement {}
  reflectString(HTMLHtmlElement.prototype, 'version');
  define('HTMLHtmlElement', HTMLHtmlElement);
  registerTag(HTMLHtmlElement, 'html');

  class HTMLHeadElement extends HTMLElement {}
  define('HTMLHeadElement', HTMLHeadElement);
  registerTag(HTMLHeadElement, 'head');

  class HTMLTitleElement extends HTMLElement {
    get text() { return this.textContent; }
    set text(v) { this.textContent = String(v ?? ''); }
  }
  define('HTMLTitleElement', HTMLTitleElement);
  registerTag(HTMLTitleElement, 'title');

  class HTMLBaseElement extends HTMLElement {}
  reflectUrl(HTMLBaseElement.prototype, 'href');
  reflectString(HTMLBaseElement.prototype, 'target');
  define('HTMLBaseElement', HTMLBaseElement);
  registerTag(HTMLBaseElement, 'base');

  class HTMLLinkElement extends HTMLElement {
    get sheet() { return I.sheetFor ? I.sheetFor(this) : null; }
  }
  reflectBool(HTMLLinkElement.prototype, 'disabled');
  reflectUrl(HTMLLinkElement.prototype, 'href');
  reflectString(HTMLLinkElement.prototype, 'crossOrigin', 'crossorigin');
  reflectString(HTMLLinkElement.prototype, 'rel');
  reflectTokenList(HTMLLinkElement.prototype, 'relList', 'rel');
  reflectString(HTMLLinkElement.prototype, 'as');
  reflectString(HTMLLinkElement.prototype, 'media');
  reflectString(HTMLLinkElement.prototype, 'integrity');
  reflectString(HTMLLinkElement.prototype, 'hreflang');
  reflectString(HTMLLinkElement.prototype, 'type');
  reflectTokenList(HTMLLinkElement.prototype, 'sizes', 'sizes');
  reflectString(HTMLLinkElement.prototype, 'referrerPolicy', 'referrerpolicy');
  reflectString(HTMLLinkElement.prototype, 'imageSrcset', 'imagesrcset');
  reflectString(HTMLLinkElement.prototype, 'imageSizes', 'imagesizes');
  reflectTokenList(HTMLLinkElement.prototype, 'blocking', 'blocking');
  define('HTMLLinkElement', HTMLLinkElement);
  registerTag(HTMLLinkElement, 'link');

  class HTMLMetaElement extends HTMLElement {}
  reflectString(HTMLMetaElement.prototype, 'name');
  reflectString(HTMLMetaElement.prototype, 'httpEquiv', 'http-equiv');
  reflectString(HTMLMetaElement.prototype, 'content');
  reflectString(HTMLMetaElement.prototype, 'media');
  reflectString(HTMLMetaElement.prototype, 'scheme');
  define('HTMLMetaElement', HTMLMetaElement);
  registerTag(HTMLMetaElement, 'meta');

  class HTMLStyleElement extends HTMLElement {
    get sheet() { return I.sheetFor ? I.sheetFor(this) : null; }
  }
  reflectBool(HTMLStyleElement.prototype, 'disabled');
  reflectString(HTMLStyleElement.prototype, 'media');
  reflectString(HTMLStyleElement.prototype, 'type');
  reflectTokenList(HTMLStyleElement.prototype, 'blocking', 'blocking');
  define('HTMLStyleElement', HTMLStyleElement);
  registerTag(HTMLStyleElement, 'style');

  class HTMLBodyElement extends HTMLElement {}
  reflectString(HTMLBodyElement.prototype, 'text');
  reflectString(HTMLBodyElement.prototype, 'link');
  reflectString(HTMLBodyElement.prototype, 'vLink', 'vlink');
  reflectString(HTMLBodyElement.prototype, 'aLink', 'alink');
  reflectString(HTMLBodyElement.prototype, 'bgColor', 'bgcolor');
  reflectString(HTMLBodyElement.prototype, 'background');
  // Window-reflecting event handlers on <body>
  for (const evType of ['load', 'error', 'resize', 'scroll', 'hashchange', 'popstate', 'beforeunload', 'unload', 'message', 'storage', 'online', 'offline', 'pagehide', 'pageshow']) {
    Object.defineProperty(HTMLBodyElement.prototype, 'on' + evType, {
      get() { return win['on' + evType]; },
      set(v) { win['on' + evType] = v; },
      enumerable: true,
      configurable: true,
    });
  }
  define('HTMLBodyElement', HTMLBodyElement);
  registerTag(HTMLBodyElement, 'body');

  class HTMLHeadingElement extends HTMLElement {}
  reflectString(HTMLHeadingElement.prototype, 'align');
  define('HTMLHeadingElement', HTMLHeadingElement);
  registerTag(HTMLHeadingElement, 'h1', 'h2', 'h3', 'h4', 'h5', 'h6');

  class HTMLParagraphElement extends HTMLElement {}
  reflectString(HTMLParagraphElement.prototype, 'align');
  define('HTMLParagraphElement', HTMLParagraphElement);
  registerTag(HTMLParagraphElement, 'p');

  class HTMLHRElement extends HTMLElement {}
  reflectString(HTMLHRElement.prototype, 'align');
  reflectString(HTMLHRElement.prototype, 'color');
  reflectBool(HTMLHRElement.prototype, 'noShade', 'noshade');
  reflectString(HTMLHRElement.prototype, 'size');
  reflectString(HTMLHRElement.prototype, 'width');
  define('HTMLHRElement', HTMLHRElement);
  registerTag(HTMLHRElement, 'hr');

  class HTMLPreElement extends HTMLElement {}
  reflectInt(HTMLPreElement.prototype, 'width');
  define('HTMLPreElement', HTMLPreElement);
  registerTag(HTMLPreElement, 'pre', 'listing', 'xmp');

  class HTMLQuoteElement extends HTMLElement {}
  reflectUrl(HTMLQuoteElement.prototype, 'cite');
  define('HTMLQuoteElement', HTMLQuoteElement);
  registerTag(HTMLQuoteElement, 'blockquote', 'q');

  class HTMLOListElement extends HTMLElement {}
  reflectBool(HTMLOListElement.prototype, 'reversed');
  reflectInt(HTMLOListElement.prototype, 'start', 'start', 1);
  reflectString(HTMLOListElement.prototype, 'type');
  reflectBool(HTMLOListElement.prototype, 'compact');
  define('HTMLOListElement', HTMLOListElement);
  registerTag(HTMLOListElement, 'ol');

  class HTMLUListElement extends HTMLElement {}
  reflectBool(HTMLUListElement.prototype, 'compact');
  reflectString(HTMLUListElement.prototype, 'type');
  define('HTMLUListElement', HTMLUListElement);
  registerTag(HTMLUListElement, 'ul');

  class HTMLMenuElement extends HTMLElement {}
  reflectBool(HTMLMenuElement.prototype, 'compact');
  define('HTMLMenuElement', HTMLMenuElement);
  registerTag(HTMLMenuElement, 'menu');

  class HTMLLIElement extends HTMLElement {}
  reflectInt(HTMLLIElement.prototype, 'value', 'value', 0);
  reflectString(HTMLLIElement.prototype, 'type');
  define('HTMLLIElement', HTMLLIElement);
  registerTag(HTMLLIElement, 'li');

  class HTMLDListElement extends HTMLElement {}
  reflectBool(HTMLDListElement.prototype, 'compact');
  define('HTMLDListElement', HTMLDListElement);
  registerTag(HTMLDListElement, 'dl');

  class HTMLDivElement extends HTMLElement {}
  reflectString(HTMLDivElement.prototype, 'align');
  define('HTMLDivElement', HTMLDivElement);
  registerTag(HTMLDivElement, 'div');

  class HTMLDataElement extends HTMLElement {}
  reflectString(HTMLDataElement.prototype, 'value');
  define('HTMLDataElement', HTMLDataElement);
  registerTag(HTMLDataElement, 'data');

  class HTMLTimeElement extends HTMLElement {}
  reflectString(HTMLTimeElement.prototype, 'dateTime', 'datetime');
  define('HTMLTimeElement', HTMLTimeElement);
  registerTag(HTMLTimeElement, 'time');

  class HTMLSpanElement extends HTMLElement {}
  define('HTMLSpanElement', HTMLSpanElement);
  registerTag(HTMLSpanElement, 'span');

  class HTMLBRElement extends HTMLElement {}
  reflectString(HTMLBRElement.prototype, 'clear');
  define('HTMLBRElement', HTMLBRElement);
  registerTag(HTMLBRElement, 'br');

  class HTMLModElement extends HTMLElement {}
  reflectUrl(HTMLModElement.prototype, 'cite');
  reflectString(HTMLModElement.prototype, 'dateTime', 'datetime');
  define('HTMLModElement', HTMLModElement);
  registerTag(HTMLModElement, 'ins', 'del');

  class HTMLPictureElement extends HTMLElement {}
  define('HTMLPictureElement', HTMLPictureElement);
  registerTag(HTMLPictureElement, 'picture');

  class HTMLSourceElement extends HTMLElement {}
  reflectUrl(HTMLSourceElement.prototype, 'src');
  reflectString(HTMLSourceElement.prototype, 'type');
  reflectString(HTMLSourceElement.prototype, 'srcset');
  reflectString(HTMLSourceElement.prototype, 'sizes');
  reflectString(HTMLSourceElement.prototype, 'media');
  reflectUInt(HTMLSourceElement.prototype, 'width');
  reflectUInt(HTMLSourceElement.prototype, 'height');
  define('HTMLSourceElement', HTMLSourceElement);
  registerTag(HTMLSourceElement, 'source');

  const emptyWindows = new WeakMap();
  // This permits reading only a document whose origin is separately verified.
  // A sandbox, even one with allow-same-origin, never grants script execution.
  I.frameCanShareOrigin = frame => !frame.hasAttribute('sandbox') ||
    /(?:^|[\t\n\f\r ])allow-same-origin(?:$|[\t\n\f\r ])/i.test(frame.getAttribute('sandbox'));
  I.forgetBlankFrame = frame => emptyWindows.delete(frame);
  function emptyWindow(frame) {
    if (!frame.isConnected || !I.frameCanShareOrigin(frame) || frame.hasAttribute('credentialless') ||
        frame.hasAttribute('srcdoc') || typeof __anvil.blank_window !== 'function') return null;
    const src = (frame.getAttribute('src') || '').trim();
    if (src && !/^about:blank(?:#.*)?$/i.test(src)) return null;
    if (emptyWindows.has(frame)) return emptyWindows.get(frame);
    const child = __anvil.blank_window();
    if (!child) return null;
    const doc = frame.ownerDocument.implementation.createHTMLDocument();
    const location = {
      get href() { return doc.URL; },
      set href(value) {
        const result = __anvil.url_parse(String(value), frame.ownerDocument.baseURI);
        if (!result) throw new DOMException('Invalid location URL', 'SyntaxError');
        if (frame.isConnected && emptyWindows.get(frame) === child) frame.src = result.href;
      },
      assign(value) { this.href = value; },
      replace(value) { this.href = value; },
      toString() { return this.href; },
    };
    Object.defineProperties(child, {
      self: { value: child, configurable: true },
      window: { value: child },
      document: { value: doc },
      parent: { value: win },
      top: { value: win.top },
      frameElement: { value: frame },
      name: { value: frame.name, writable: true },
      location: { get() { return location; }, set(value) { location.href = value; } },
      origin: { value: win.location.origin },
    });
    Object.defineProperty(doc, 'defaultView', { value: child });
    emptyWindows.set(frame, child);
    return child;
  }
  class HTMLIFrameElement extends HTMLElement {
    get contentDocument() { return emptyWindow(this)?.document || null; }
    get contentWindow() { return emptyWindow(this); }
  }
  reflectUrl(HTMLIFrameElement.prototype, 'src');
  reflectString(HTMLIFrameElement.prototype, 'srcdoc');
  reflectString(HTMLIFrameElement.prototype, 'name');
  reflectTokenList(HTMLIFrameElement.prototype, 'sandbox', 'sandbox');
  reflectString(HTMLIFrameElement.prototype, 'allow');
  reflectBool(HTMLIFrameElement.prototype, 'allowFullscreen', 'allowfullscreen');
  reflectString(HTMLIFrameElement.prototype, 'width');
  reflectString(HTMLIFrameElement.prototype, 'height');
  reflectString(HTMLIFrameElement.prototype, 'referrerPolicy', 'referrerpolicy');
  reflectEnum(HTMLIFrameElement.prototype, 'loading', 'loading', ['eager', 'lazy'], 'eager', 'eager');
  define('HTMLIFrameElement', HTMLIFrameElement);
  registerTag(HTMLIFrameElement, 'iframe');

  class HTMLEmbedElement extends HTMLElement {}
  reflectUrl(HTMLEmbedElement.prototype, 'src');
  reflectString(HTMLEmbedElement.prototype, 'type');
  reflectString(HTMLEmbedElement.prototype, 'width');
  reflectString(HTMLEmbedElement.prototype, 'height');
  define('HTMLEmbedElement', HTMLEmbedElement);
  registerTag(HTMLEmbedElement, 'embed');

  class HTMLObjectElement extends HTMLElement {
    get form() { return findFormOwner(this); }
    get willValidate() { return false; }
    get validity() { return createValidityStateFromFlags({}); }
    get validationMessage() { return ''; }
    checkValidity() { return true; }
    reportValidity() { return true; }
    setCustomValidity(msg) { getControlState(this).customValidity = String(msg); }
  }
  reflectUrl(HTMLObjectElement.prototype, 'data');
  reflectString(HTMLObjectElement.prototype, 'type');
  reflectString(HTMLObjectElement.prototype, 'name');
  reflectString(HTMLObjectElement.prototype, 'useMap', 'usemap');
  reflectString(HTMLObjectElement.prototype, 'width');
  reflectString(HTMLObjectElement.prototype, 'height');
  define('HTMLObjectElement', HTMLObjectElement);
  registerTag(HTMLObjectElement, 'object');

  class HTMLMapElement extends HTMLElement {
    get areas() { return createLiveHTMLCollection(() => findByTagName(this, 'area')); }
  }
  reflectString(HTMLMapElement.prototype, 'name');
  define('HTMLMapElement', HTMLMapElement);
  registerTag(HTMLMapElement, 'map');

  class HTMLFontElement extends HTMLElement {}
  reflectString(HTMLFontElement.prototype, 'color');
  reflectString(HTMLFontElement.prototype, 'face');
  reflectString(HTMLFontElement.prototype, 'size');
  define('HTMLFontElement', HTMLFontElement);
  registerTag(HTMLFontElement, 'font');

  class HTMLDirectoryElement extends HTMLElement {}
  reflectBool(HTMLDirectoryElement.prototype, 'compact');
  define('HTMLDirectoryElement', HTMLDirectoryElement);
  registerTag(HTMLDirectoryElement, 'dir');

  class HTMLFrameSetElement extends HTMLElement {}
  reflectString(HTMLFrameSetElement.prototype, 'cols');
  reflectString(HTMLFrameSetElement.prototype, 'rows');
  define('HTMLFrameSetElement', HTMLFrameSetElement);
  registerTag(HTMLFrameSetElement, 'frameset');

  class HTMLFrameElement extends HTMLElement {}
  reflectString(HTMLFrameElement.prototype, 'name');
  reflectUrl(HTMLFrameElement.prototype, 'src');
  define('HTMLFrameElement', HTMLFrameElement);
  registerTag(HTMLFrameElement, 'frame');

  class HTMLMarqueeElement extends HTMLElement {}
  define('HTMLMarqueeElement', HTMLMarqueeElement);
  registerTag(HTMLMarqueeElement, 'marquee');

  class HTMLParamElement extends HTMLElement {}
  reflectString(HTMLParamElement.prototype, 'name');
  reflectString(HTMLParamElement.prototype, 'value');
  define('HTMLParamElement', HTMLParamElement);
  registerTag(HTMLParamElement, 'param');

  // Standard HTML tags that use HTMLElement directly
  registerTag(
    HTMLElement,
    'abbr', 'acronym', 'address', 'article', 'aside', 'b', 'bdi', 'bdo', 'big', 'center',
    'cite', 'code', 'dd', 'dfn', 'dt', 'em', 'figcaption', 'figure', 'footer', 'header',
    'hgroup', 'i', 'kbd', 'main', 'mark', 'nav', 'nobr', 'noembed', 'noframes', 'noscript',
    'plaintext', 'rb', 'rp', 'rt', 'rtc', 'ruby', 's', 'samp', 'search', 'section', 'small',
    'strike', 'strong', 'sub', 'summary', 'sup', 'tt', 'u', 'var', 'wbr'
  );

  // SVG Elements
  class SVGAnimatedString {
    constructor(token, el, attr) {
      if (token !== internalToken) throw new TypeError('Illegal constructor');
      this._el = el;
      this._attr = attr;
    }
    get baseVal() { return this._el.getAttribute(this._attr) ?? ''; }
    set baseVal(v) { this._el.setAttribute(this._attr, String(v)); }
    get animVal() { return this.baseVal; }
  }
  define('SVGAnimatedString', SVGAnimatedString);

  class SVGElement extends Element {
    get className() {
      const m = getMeta(this);
      if (!m.svgClassName) m.svgClassName = new SVGAnimatedString(internalToken, this, 'class');
      return m.svgClassName;
    }
    get dataset() {
      let map = datasetCache.get(this);
      if (!map) {
        map = createDOMStringMap(this);
        datasetCache.set(this, map);
      }
      return map;
    }
    get ownerSVGElement() {
      let cur = this.parentElement;
      while (cur) {
        if (cur.namespaceURI === SVG_NS && cur.localName === 'svg') return cur;
        cur = cur.parentElement;
      }
      return null;
    }
    get viewportElement() { return this.ownerSVGElement; }
    get tabIndex() {
      const raw = this.getAttribute('tabindex');
      if (raw !== null) { const n = parseInt(raw, 10); if (!Number.isNaN(n)) return n; }
      return -1;
    }
    set tabIndex(v) { this.setAttribute('tabindex', String(v | 0)); }
    focus() { HTMLElement.prototype.focus.call(this); }
    blur() { HTMLElement.prototype.blur.call(this); }
  }
  I.defineEventHandlers(SVGElement.prototype, I.WINDOW_EVENT_HANDLERS);
  define('SVGElement', SVGElement);
  I.SVGElement = SVGElement;

  class SVGGraphicsElement extends SVGElement {
    getBBox() {
      const r = getPageRect(id(this));
      return r ? new win.DOMRect(r.x, r.y, r.w, r.h) : new win.DOMRect(0, 0, 0, 0);
    }
  }
  define('SVGGraphicsElement', SVGGraphicsElement);

  const SVG_CLASSES = [
    ['SVGSVGElement', 'svg', SVGGraphicsElement],
    ['SVGGElement', 'g', SVGGraphicsElement],
    ['SVGPathElement', 'path', SVGGraphicsElement],
    ['SVGCircleElement', 'circle', SVGGraphicsElement],
    ['SVGRectElement', 'rect', SVGGraphicsElement],
    ['SVGLineElement', 'line', SVGGraphicsElement],
    ['SVGPolygonElement', 'polygon', SVGGraphicsElement],
    ['SVGPolylineElement', 'polyline', SVGGraphicsElement],
    ['SVGEllipseElement', 'ellipse', SVGGraphicsElement],
    ['SVGTextElement', 'text', SVGGraphicsElement],
    ['SVGTSpanElement', 'tspan', SVGGraphicsElement],
    ['SVGUseElement', 'use', SVGGraphicsElement],
    ['SVGImageElement', 'image', SVGGraphicsElement],
    ['SVGForeignObjectElement', 'foreignObject', SVGGraphicsElement],
    ['SVGAElement', 'a', SVGGraphicsElement],
    ['SVGDefsElement', 'defs', SVGGraphicsElement],
    ['SVGSymbolElement', 'symbol', SVGElement],
    ['SVGLinearGradientElement', 'linearGradient', SVGElement],
    ['SVGRadialGradientElement', 'radialGradient', SVGElement],
    ['SVGStopElement', 'stop', SVGElement],
    ['SVGClipPathElement', 'clipPath', SVGElement],
    ['SVGMaskElement', 'mask', SVGElement],
    ['SVGTitleElement', 'title', SVGElement],
    ['SVGDescElement', 'desc', SVGElement],
    ['SVGStyleElement', 'style', SVGElement],
  ];
  for (let i = 0; i < SVG_CLASSES.length; i++) {
    const [clsName, tag, Base] = SVG_CLASSES[i];
    const Sub = class extends Base {};
    Object.defineProperty(Sub, 'name', { value: clsName, configurable: true });
    define(clsName, Sub);
    I.svgClasses[tag] = Sub;
  }

  // Custom Elements Registry & Lifecycle Callbacks
  function findDefForElement(el) {
    if (!el || el.nodeType !== 1 || el.namespaceURI !== HTML_NS) return null;
    const tag = el.localName;
    if (tag.includes('-')) {
      const d = customByName.get(tag);
      return d && !d.extends ? d : null;
    }
    const isAttr = el.getAttribute('is');
    if (isAttr) {
      const d = customByName.get(isAttr);
      return d && d.extends === tag ? d : null;
    }
    return null;
  }

  function upgradeElement(el, def) {
    const m = getMeta(el);
    if (m.customUpgraded) return;
    m.customDef = def;
    m.customUpgraded = true;

    Object.setPrototypeOf(el, def.ctor.prototype);
    upgradeStack.push(el);
    try {
      const constructed = Reflect.construct(def.ctor, [], def.ctor);
      if (constructed !== el) {
        throw new TypeError('Custom element constructor returned a different element.');
      }
    } catch (e) {
      if (upgradeStack[upgradeStack.length - 1] === el) upgradeStack.pop();
      m.customUpgraded = false;
      m.customDef = null;
      I.reportError(e);
      return;
    }

    // Fire attributeChangedCallback for pre-existing observed attributes
    if (def.attributeChangedCallback && def.observedAttributes.size > 0) {
      const attrs = __anvil.attrs(id(el)) || [];
      for (let i = 0; i < attrs.length; i++) {
        const [k, v] = attrs[i];
        if (def.observedAttributes.has(k)) {
          try { def.attributeChangedCallback.call(el, k, null, v, null); } catch (e) { I.reportError(e); }
        }
      }
    }

    if (def.formAssociated) {
      const form = findFormOwner(el);
      if (form && def.formAssociatedCallback) {
        try { def.formAssociatedCallback.call(el, form); } catch (e) { I.reportError(e); }
      }
      if (isEffectivelyDisabled(el) && def.formDisabledCallback) {
        try { def.formDisabledCallback.call(el, true); } catch (e) { I.reportError(e); }
      }
    }

    if (el.isConnected && def.connectedCallback) {
      try { def.connectedCallback.call(el); } catch (e) { I.reportError(e); }
    }
  }

  function upgradeSubtree(root) {
    if (!root) return;
    const nodes = walkSubtree(root, true);
    for (let i = 0; i < nodes.length; i++) {
      const n = nodes[i];
      if (n.nodeType !== 1) continue;
      const m = getMeta(n);
      if (m.customUpgraded) continue;
      const def = findDefForElement(n);
      if (def) upgradeElement(n, def);
    }
  }

  class CustomElementRegistry {
    constructor(token) {
      if (token !== internalToken) throw new TypeError('Illegal constructor');
    }

    define(name, constructor, options) {
      const nm = String(name);
      if (!isValidCustomElementName(nm)) {
        throw new DOMException(
          `Failed to execute 'define' on 'CustomElementRegistry': "${nm}" is not a valid custom element name.`,
          'SyntaxError'
        );
      }
      if (typeof constructor !== 'function') {
        throw new TypeError("Failed to execute 'define' on 'CustomElementRegistry': parameter 2 is not a constructor.");
      }
      if (customByName.has(nm)) {
        throw new DOMException(
          `Failed to execute 'define' on 'CustomElementRegistry': the name "${nm}" has already been used with this registry.`,
          'NotSupportedError'
        );
      }
      if (customByCtor.has(constructor)) {
        throw new DOMException(
          "Failed to execute 'define' on 'CustomElementRegistry': this constructor has already been used with this registry.",
          'NotSupportedError'
        );
      }
      const ext = options && typeof options === 'object' && options.extends !== undefined
        ? String(options.extends)
        : null;
      if (ext !== null && (isValidCustomElementName(ext) || ext.includes('-'))) {
        throw new DOMException(
          `Failed to execute 'define' on 'CustomElementRegistry': "${ext}" is a custom element name and cannot be extended.`,
          'NotSupportedError'
        );
      }

      const proto = constructor.prototype;
      if (!proto || typeof proto !== 'object') {
        throw new TypeError("Failed to execute 'define' on 'CustomElementRegistry': constructor prototype is not an object.");
      }

      const getCb = (cbName) => {
        const fn = proto[cbName];
        if (fn !== undefined && typeof fn !== 'function') {
          throw new TypeError(`Custom element callback '${cbName}' is not callable.`);
        }
        return fn || null;
      };

      const connectedCallback = getCb('connectedCallback');
      const disconnectedCallback = getCb('disconnectedCallback');
      const connectedMoveCallback = getCb('connectedMoveCallback');
      const adoptedCallback = getCb('adoptedCallback');
      const attributeChangedCallback = getCb('attributeChangedCallback');
      const formAssociated = Boolean(constructor.formAssociated);
      const formAssociatedCallback = formAssociated ? getCb('formAssociatedCallback') : null;
      const formDisabledCallback = formAssociated ? getCb('formDisabledCallback') : null;
      const formResetCallback = formAssociated ? getCb('formResetCallback') : null;
      const formStateRestoreCallback = formAssociated ? getCb('formStateRestoreCallback') : null;

      let observedAttributes = new Set();
      if (attributeChangedCallback && constructor.observedAttributes !== undefined) {
        observedAttributes = new Set(Array.from(constructor.observedAttributes, String));
      }

      const def = {
        name: nm,
        ctor: constructor,
        extends: ext,
        observedAttributes,
        connectedCallback,
        disconnectedCallback,
        connectedMoveCallback,
        adoptedCallback,
        attributeChangedCallback,
        formAssociated,
        formAssociatedCallback,
        formDisabledCallback,
        formResetCallback,
        formStateRestoreCallback,
      };

      customByName.set(nm, def);
      customByCtor.set(constructor, def);
      I.hasCustomElements = true;

      // Upgrade all existing matching elements in document
      if (win.document) {
        const nodes = walkSubtree(win.document, true);
        for (let i = 0; i < nodes.length; i++) {
          const n = nodes[i];
          if (n.nodeType !== 1 || n.namespaceURI !== HTML_NS) continue;
          if (getMeta(n).customUpgraded) continue;
          if (ext ? (n.localName === ext && n.getAttribute('is') === nm) : (n.localName === nm)) {
            upgradeElement(n, def);
          }
        }
      }

      const waiter = whenDefinedWaiters.get(nm);
      if (waiter) {
        whenDefinedWaiters.delete(nm);
        waiter.resolve(constructor);
      }
    }

    get(name) {
      const d = customByName.get(String(name));
      return d ? d.ctor : undefined;
    }

    getName(constructor) {
      const d = customByCtor.get(constructor);
      return d ? d.name : null;
    }

    whenDefined(name) {
      const nm = String(name);
      if (!isValidCustomElementName(nm)) {
        return Promise.reject(
          new DOMException(
            `Failed to execute 'whenDefined' on 'CustomElementRegistry': "${nm}" is not a valid custom element name.`,
            'SyntaxError'
          )
        );
      }
      const existing = customByName.get(nm);
      if (existing) return Promise.resolve(existing.ctor);
      let waiter = whenDefinedWaiters.get(nm);
      if (!waiter) {
        let resolve;
        const promise = new Promise((r) => { resolve = r; });
        waiter = { promise, resolve };
        whenDefinedWaiters.set(nm, waiter);
      }
      return waiter.promise;
    }

    upgrade(root) {
      if (!(root instanceof Node)) {
        throw new TypeError("Failed to execute 'upgrade' on 'CustomElementRegistry': parameter 1 is not of type 'Node'.");
      }
      upgradeSubtree(root);
    }
  }
  define('CustomElementRegistry', CustomElementRegistry);

  const customElementsRegistry = new CustomElementRegistry(internalToken);
  Object.defineProperty(win, 'customElements', {
    value: customElementsRegistry,
    writable: false,
    enumerable: true,
    configurable: true,
  });
  I.customElements = customElementsRegistry;

  // Wire custom element + clone hooks into dom.js
  I.createCustomElement = (doc, tag, isAttr) => {
    const def = isAttr
      ? (customByName.get(isAttr)?.extends === tag ? customByName.get(isAttr) : null)
      : (tag.includes('-') && !customByName.get(tag)?.extends ? customByName.get(tag) : null);
    if (!def) return null;
    const el = Reflect.construct(def.ctor, [], def.ctor);
    getMeta(el).ownerDocument = doc;
    return el;
  };

  I.maybeUpgradeWrapped = (el) => {
    const def = findDefForElement(el);
    if (def) upgradeElement(el, def);
  };

  I.upgradeSubtree = upgradeSubtree;

  I.onTreeConnected = (root) => {
    const nodes = walkSubtree(root, true);
    for (let i = 0; i < nodes.length; i++) {
      const n = nodes[i];
      if (n.nodeType !== 1) continue;
      const m = getMeta(n);
      if (!m.customUpgraded) {
        const def = findDefForElement(n);
        if (def) {
          upgradeElement(n, def);
          continue; // upgradeElement already fires connectedCallback
        }
      }
      if (m.customDef) {
        if (m.customDef.formAssociated && m.customDef.formAssociatedCallback) {
          const nextForm = findFormOwner(n);
          if (nextForm !== m.lastFormOwner) {
            m.lastFormOwner = nextForm;
            try { m.customDef.formAssociatedCallback.call(n, nextForm); } catch (e) { I.reportError(e); }
          }
        }
        if (m.customDef.connectedCallback) {
          try { m.customDef.connectedCallback.call(n); } catch (e) { I.reportError(e); }
        }
      }
    }
  };

  I.onTreeDisconnected = (root) => {
    const nodes = walkSubtree(root, true);
    for (let i = 0; i < nodes.length; i++) {
      const n = nodes[i];
      if (n.nodeType !== 1) continue;
      const m = getMeta(n);
      if (m.customDef) {
        if (m.customDef.formAssociated && m.customDef.formAssociatedCallback && m.lastFormOwner) {
          m.lastFormOwner = null;
          try { m.customDef.formAssociatedCallback.call(n, null); } catch (e) { I.reportError(e); }
        }
        if (m.customDef.disconnectedCallback) {
          try { m.customDef.disconnectedCallback.call(n); } catch (e) { I.reportError(e); }
        }
      }
    }
  };

  I.onTreeMoved = (root) => {
    const nodes = walkSubtree(root, true);
    for (let i = 0; i < nodes.length; i++) {
      const n = nodes[i];
      if (n.nodeType !== 1) continue;
      const m = getMeta(n);
      if (m.customDef) {
        if (m.customDef.connectedMoveCallback) {
          try { m.customDef.connectedMoveCallback.call(n); } catch (e) { I.reportError(e); }
        } else {
          if (m.customDef.disconnectedCallback) {
            try { m.customDef.disconnectedCallback.call(n); } catch (e) { I.reportError(e); }
          }
          if (m.customDef.connectedCallback) {
            try { m.customDef.connectedCallback.call(n); } catch (e) { I.reportError(e); }
          }
        }
      }
    }
  };

  I.onNodeAdopted = (node, oldDoc, newDoc) => {
    if (node.nodeType !== 1) return;
    const m = getMeta(node);
    if (m.customDef && m.customDef.adoptedCallback) {
      try { m.customDef.adoptedCallback.call(node, oldDoc, newDoc); } catch (e) { I.reportError(e); }
    }
  };

  I.onAttrChanged = (el, name, oldVal, newVal, ns) => {
    const m = getMeta(el);
    if (m.customDef) {
      if (m.customDef.attributeChangedCallback && m.customDef.observedAttributes.has(name)) {
        try { m.customDef.attributeChangedCallback.call(el, name, oldVal, newVal, ns); } catch (e) { I.reportError(e); }
      }
      if (name === 'disabled' && m.customDef.formAssociated && m.customDef.formDisabledCallback) {
        const disabled = isEffectivelyDisabled(el);
        if (disabled !== m.lastDisabled) {
          m.lastDisabled = disabled;
          try { m.customDef.formDisabledCallback.call(el, disabled); } catch (e) { I.reportError(e); }
        }
      }
    }
    // Propagate disabled change on <fieldset> to form-associated custom element descendants
    if (name === 'disabled' && el.localName === 'fieldset') {
      const nodes = walkSubtree(el).slice(1);
      for (let i = 0; i < nodes.length; i++) {
        const cm = getMeta(nodes[i]);
        if (cm.customDef && cm.customDef.formAssociated && cm.customDef.formDisabledCallback) {
          const disabled = isEffectivelyDisabled(nodes[i]);
          if (disabled !== cm.lastDisabled) {
            cm.lastDisabled = disabled;
            try { cm.customDef.formDisabledCallback.call(nodes[i], disabled); } catch (e) { I.reportError(e); }
          }
        }
      }
    }
  };

  I.afterClone = (srcRoot, dstRoot) => {
    const srcNodes = walkSubtree(srcRoot);
    const dstNodes = walkSubtree(dstRoot);
    const len = Math.min(srcNodes.length, dstNodes.length);
    for (let i = 0; i < len; i++) {
      const s = srcNodes[i];
      const d = dstNodes[i];
      if (s instanceof HTMLTemplateElement && d instanceof HTMLTemplateElement) {
        const clonedFrag = s.content.cloneNode(true);
        if (clonedFrag && d.content.childNodes.length === 0) {
          d.content.appendChild(clonedFrag);
        }
      } else if (s instanceof HTMLInputElement && d instanceof HTMLInputElement) {
        const ss = formControlState.get(s);
        if (ss && ss.dirtyValue) d.value = ss.value;
        if (s.checked !== s.hasAttribute('checked')) d.checked = s.checked;
      } else if (s instanceof HTMLTextAreaElement && d instanceof HTMLTextAreaElement) {
        const ss = formControlState.get(s);
        if (ss && ss.dirtyValue) d.value = ss.value;
      }
    }
  };

  // Click pre-activation, cancellation revert, and post-activation behavior
  function preActivation(target) {
    if (!target || target.nodeType !== 1 || target.namespaceURI !== HTML_NS) return null;
    if (target.localName === 'input' && !isEffectivelyDisabled(target)) {
      const t = target.type;
      if (t === 'checkbox') {
        const saved = { kind: 'checkbox', prevChecked: target.checked, prevIndet: target.indeterminate };
        target.checked = !target.checked;
        target.indeterminate = false;
        return saved;
      }
      if (t === 'radio') {
        const peers = getRadioGroup(target);
        const prevCheckedPeer = peers.find((r) => r.checked) || null;
        const saved = { kind: 'radio', prevChecked: target.checked, prevCheckedPeer };
        if (!target.checked) target.checked = true;
        return saved;
      }
    }
    return null;
  }

  function cancelActivation(target, saved) {
    if (!saved) return;
    if (saved.kind === 'checkbox') {
      target.checked = saved.prevChecked;
      target.indeterminate = saved.prevIndet;
    } else if (saved.kind === 'radio') {
      target.checked = saved.prevChecked;
      if (saved.prevCheckedPeer && saved.prevCheckedPeer !== target) {
        saved.prevCheckedPeer.checked = true;
      }
    }
  }

  function handleActivation(target, ev, saved) {
    if (saved && saved.kind === 'checkbox') {
      target.dispatchEvent(new InputEvent('input', { bubbles: true, composed: true }));
      target.dispatchEvent(new Event('change', { bubbles: true }));
      return;
    }
    if (saved && saved.kind === 'radio') {
      if (!saved.prevChecked) {
        target.dispatchEvent(new InputEvent('input', { bubbles: true, composed: true }));
        target.dispatchEvent(new Event('change', { bubbles: true }));
      }
      return;
    }
    let cur = target;
    while (cur && cur.nodeType === 1) {
      if (cur.namespaceURI === HTML_NS) {
        const tag = cur.localName;
        if (tag === 'input' && !isEffectivelyDisabled(cur)) {
          const t = cur.type;
          if (t === 'checkbox') {
            cur.checked = !cur.checked;
            cur.indeterminate = false;
            cur.dispatchEvent(new InputEvent('input', { bubbles: true, composed: true }));
            cur.dispatchEvent(new Event('change', { bubbles: true }));
            return;
          }
          if (t === 'radio') {
            if (!cur.checked) {
              cur.checked = true;
              cur.dispatchEvent(new InputEvent('input', { bubbles: true, composed: true }));
              cur.dispatchEvent(new Event('change', { bubbles: true }));
            }
            return;
          }
          if (t === 'submit' || t === 'image') {
            if (cur.form) cur.form.requestSubmit(cur);
            return;
          }
          if (t === 'reset') {
            if (cur.form) cur.form.reset();
            return;
          }
        }
        if (tag === 'button' && !isEffectivelyDisabled(cur)) {
          if (cur.type === 'submit' && cur.form) cur.form.requestSubmit(cur);
          else if (cur.type === 'reset' && cur.form) cur.form.reset();
          return;
        }
        if (tag === 'summary') {
          const parent = cur.parentElement;
          if (parent instanceof HTMLDetailsElement) {
            let firstSummary = null;
            for (let c = parent.firstElementChild; c; c = c.nextElementSibling) {
              if (c.localName === 'summary') { firstSummary = c; break; }
            }
            if (firstSummary === cur) {
              parent.open = !parent.open;
              return;
            }
          }
        }
        if (tag === 'label') {
          const ctrl = cur.control;
          if (ctrl && ctrl !== target && !ctrl.contains(target)) {
            ctrl.click();
          }
          return;
        }
        if (tag === 'a' && cur.hasAttribute('href')) {
          const raw = cur.getAttribute('href');
          if (raw && !raw.startsWith('#') && cur.target !== '_blank' && typeof __anvil.navigate === 'function') {
            __anvil.navigate(cur.href);
          }
          return;
        }
      }
      cur = cur.parentElement;
    }
  }

  const isTextControl = (el) => el instanceof HTMLTextAreaElement || (el instanceof HTMLInputElement && !['checkbox', 'radio', 'button', 'submit', 'reset', 'image', 'file', 'hidden', 'range', 'color'].includes(el.type));
  I.caretToEnd = (el) => {
    if (!isTextControl(el)) return;
    const st = getControlState(el);
    st.selStart = st.selEnd = el.value.length;
  };
  // Typing: replaces the selection, or goes in at the caret.
  I.hooks.dispatch.edit = (nodeId, data, inputType) => {
    const el = I.wrap(nodeId);
    if (!isTextControl(el)) return false;
    const st = getControlState(el);
    const val = el.value;
    let start = Math.min(st.selStart, val.length);
    let end = Math.max(start, Math.min(st.selEnd, val.length));
    let text = inputType === 'insertLineBreak' ? '\n' : data === null || data === undefined ? '' : String(data);
    if (inputType === 'deleteContentBackward' && start === end) {
      if (start === 0) return true;
      start -= start > 1 && /[\uDC00-\uDFFF]/.test(val[start - 1]) ? 2 : 1;
    }
    if (inputType === 'deleteContentForward' && start === end) end = Math.min(val.length, end + 1);
    if (el.hasAttribute('maxlength') && el.maxLength >= 0) text = text.slice(0, Math.max(0, el.maxLength - (val.length - (end - start))));
    if (!text && start === end) return true;
    const init = { bubbles: true, composed: true, data: data === undefined ? null : data, inputType };
    if (!el.dispatchEvent(new InputEvent('beforeinput', { ...init, cancelable: true }))) return true;
    st.dirtyValue = true;
    st.value = val.slice(0, start) + text + val.slice(end);
    __anvil.set_form_value(id(el), st.value);
    st.selStart = st.selEnd = start + text.length;
    el.dispatchEvent(new InputEvent('input', init));
    return true;
  };

  // ---- What a user's action does, asked for by the page (docs/WEBAPI.md) ----
  // submit(form, submitter|null): validation as a user's submit does it, then a trusted submit
  // event. True if the page should go on and send the form.
  I.hooks.dispatch.submit = (formId, subId) => {
    const form = I.wrap(formId);
    if (!(form instanceof HTMLFormElement)) return false;
    const sub = subId === null || subId === undefined ? null : I.wrap(subId);
    const button = isSubmitButton(sub) ? sub : null;
    if (!validateAndFireSubmit(form, button, true)) return false;
    // Dialog submissions close the containing dialog instead of navigating.
    const method = button?.hasAttribute('formmethod') ? button.formMethod : form.method;
    if (method === 'dialog') {
      performFormSubmission(form, button);
      return false;
    }
    return true;
  };
  // reset(form): the reset event, then defaults back. False if the event was cancelled.
  I.hooks.dispatch.reset = (formId) => {
    const form = I.wrap(formId);
    return form instanceof HTMLFormElement ? resetForm(form, true) : false;
  };
  // select(select, value): picks the option with that value, else that text. False if none.
  I.hooks.dispatch.select = (selId, value) => {
    const sel = I.wrap(selId);
    if (!(sel instanceof HTMLSelectElement)) return false;
    const v = String(value);
    const opts = getSelectOptions(sel);
    const pick = opts.find((o) => o.value === v) || opts.find((o) => o.text === v.trim());
    if (!pick || pick.disabled) return false;
    if (sel.multiple) pick.selected = true;
    else sel.selectedIndex = opts.indexOf(pick);
    return true;
  };
  // caret(node, op, extend): moves a text control's caret as keys do. op: all, left, right, home, end.
  // home and end go to the start and end of the line. False for anything but a text control.
  I.hooks.dispatch.caret = (nodeId, op, extend) => {
    const el = I.wrap(nodeId);
    if (!isTextControl(el)) return false;
    const st = getControlState(el);
    const val = el.value;
    const len = val.length;
    const s = Math.min(st.selStart, len);
    const e = Math.max(s, Math.min(st.selEnd, len));
    if (op === 'all') {
      st.selStart = 0; st.selEnd = len; st.selDir = 'none';
      return true;
    }
    const backward = st.selDir === 'backward';
    let anchor = backward ? e : s;
    let focus = backward ? s : e;
    if (!extend && s !== e && (op === 'left' || op === 'right')) {
      st.selStart = st.selEnd = op === 'left' ? s : e;
      st.selDir = 'none';
      return true;
    }
    const low = (i) => i > 0 && /[\uDC00-\uDFFF]/.test(val[i]) && /[\uD800-\uDBFF]/.test(val[i - 1]);
    if (op === 'left') { focus = Math.max(0, focus - 1); if (low(focus)) focus--; }
    else if (op === 'right') { focus = Math.min(len, focus + 1); if (focus < len && low(focus)) focus++; }
    else if (op === 'home') focus = val.lastIndexOf('\n', focus - 1) + 1;
    else if (op === 'end') { const nl = val.indexOf('\n', focus); focus = nl < 0 ? len : nl; }
    else return false;
    if (!extend) anchor = focus;
    st.selStart = Math.min(anchor, focus);
    st.selEnd = Math.max(anchor, focus);
    st.selDir = focus < anchor ? 'backward' : focus > anchor ? 'forward' : 'none';
    return true;
  };

  // script(node|null, parserBlocking): the script about to run (document.currentScript), or none.
  // While a parser-blocking script runs, document.write puts markup right after it.
  let writeAnchor = null;
  I.hooks.dispatch.script = (nodeId, parserBlocking) => {
    const el = nodeId === null || nodeId === undefined ? null : I.wrap(nodeId);
    I.currentScript = el;
    writeAnchor = el && parserBlocking ? el : null;
  };
  const baseWrite = win.Document.prototype.write;
  win.Document.prototype.write = function write(...args) {
    if (this !== win.document || !writeAnchor || !writeAnchor.parentNode) return baseWrite.apply(this, args);
    const parent = writeAnchor.parentNode;
    const tmp = __anvil.create_element(parent.nodeType === 1 && parent.namespaceURI === HTML_NS ? parent.localName : 'body', 'html');
    __anvil.set_inner_html(tmp, args.map(String).join(''), true);
    const kids = (__anvil.children(tmp) || []).slice();
    for (let i = 0; i < kids.length; i++) {
      const node = I.wrap(kids[i]);
      parent.insertBefore(node, writeAnchor.nextSibling);
      writeAnchor = node;
    }
  };

  // Dynamic <script> default async = true when created via createElement
  const origCreateElement = win.Document.prototype.createElement;
  win.Document.prototype.createElement = function createElement(tagName, options) {
    const el = origCreateElement.call(this, tagName, options);
    if (el instanceof HTMLScriptElement) {
      scriptAsyncDefault.set(el, true);
    }
    return el;
  };
})();
