(function () {
  // Script-side half of the DevTools server: the remote object table, value
  // descriptions, awaited promises and the console/binding/error queue.
  // Installed once per document; the Rust side checks `token` to notice a new document.
  'use strict';
  const G = globalThis;
  const token = Math.random().toString(36).slice(2, 10) + Date.now().toString(36);
  const objs = new Map();
  const groups = new Map();
  const pend = new Map();
  const queue = [];
  const QMAX = 1000;
  let dropped = 0;
  let next = 1;
  const origConsole = {};
  const hasOwn = Object.prototype.hasOwnProperty;
  const toStr = Object.prototype.toString;

  function store(v, group) {
    const n = next++;
    objs.set(n, v);
    if (group) {
      let s = groups.get(group);
      if (!s) { s = new Set(); groups.set(group, s); }
      s.add(n);
    }
    return token + '.' + n;
  }
  function lookup(id) {
    if (typeof id !== 'string') throw new Error('Invalid remote object id');
    const dot = id.lastIndexOf('.');
    if (id.slice(0, dot) !== token) throw new Error('Could not find object with given id');
    const n = +id.slice(dot + 1);
    if (!objs.has(n)) throw new Error('Could not find object with given id');
    return objs.get(n);
  }
  function release(id) {
    const dot = id.lastIndexOf('.');
    if (id.slice(0, dot) === token) objs.delete(+id.slice(dot + 1));
  }
  function releaseGroup(g) {
    const s = groups.get(g);
    if (!s) return;
    for (const n of s) objs.delete(n);
    groups.delete(g);
  }

  function isNode(v) {
    return typeof Node === 'function' ? v instanceof Node : !!(v && typeof v.nodeType === 'number' && typeof v.nodeName === 'string');
  }
  function className(v) {
    try {
      const c = v.constructor;
      if (c && typeof c.name === 'string' && c.name) return c.name;
    } catch (e) {}
    return toStr.call(v).slice(8, -1);
  }
  function subtype(v) {
    if (v === null) return 'null';
    if (Array.isArray(v)) return 'array';
    if (isNode(v)) return 'node';
    if (v instanceof RegExp) return 'regexp';
    if (v instanceof Date) return 'date';
    if (v instanceof Map) return 'map';
    if (v instanceof Set) return 'set';
    if (typeof WeakMap === 'function' && v instanceof WeakMap) return 'weakmap';
    if (typeof WeakSet === 'function' && v instanceof WeakSet) return 'weakset';
    if (v instanceof Error) return 'error';
    if (typeof Promise === 'function' && v instanceof Promise) return 'promise';
    if (ArrayBuffer.isView(v)) return v instanceof DataView ? 'dataview' : 'typedarray';
    if (v instanceof ArrayBuffer) return 'arraybuffer';
    const t = toStr.call(v);
    if (t === '[object Generator]') return 'generator';
    if (/Iterator\]$/.test(t)) return 'iterator';
    return undefined;
  }
  function nodeDescription(n) {
    if (n.nodeType === 1) {
      let s = (n.localName || n.nodeName.toLowerCase());
      if (n.id) s += '#' + n.id;
      const c = typeof n.className === 'string' ? n.className.trim() : '';
      if (c) s += '.' + c.split(/\s+/).join('.');
      return s;
    }
    if (n.nodeType === 9) return '#document';
    if (n.nodeType === 3) return '#text';
    if (n.nodeType === 8) return '#comment';
    if (n.nodeType === 11) return '#document-fragment';
    return n.nodeName;
  }
  function describe(v, st) {
    try {
      switch (st) {
        case 'array': return 'Array(' + v.length + ')';
        case 'node': return nodeDescription(v);
        case 'error': return v.stack ? String(v.stack) : (v.name + ': ' + v.message);
        case 'regexp': return String(v);
        case 'date': return String(v);
        case 'map': return 'Map(' + v.size + ')';
        case 'set': return 'Set(' + v.size + ')';
        case 'typedarray': return className(v) + '(' + v.length + ')';
        case 'arraybuffer': return 'ArrayBuffer(' + v.byteLength + ')';
        case 'promise': return 'Promise';
      }
    } catch (e) {}
    return className(v);
  }
  function numberRemote(v) {
    if (Number.isNaN(v)) return { type: 'number', unserializableValue: 'NaN', description: 'NaN' };
    if (v === Infinity) return { type: 'number', unserializableValue: 'Infinity', description: 'Infinity' };
    if (v === -Infinity) return { type: 'number', unserializableValue: '-Infinity', description: '-Infinity' };
    if (v === 0 && 1 / v < 0) return { type: 'number', unserializableValue: '-0', description: '-0' };
    return { type: 'number', value: v, description: String(v) };
  }
  // A RemoteObject as Chrome shapes it.
  function remote(v, byValue, group) {
    const t = typeof v;
    if (t === 'undefined') return { type: 'undefined' };
    if (t === 'boolean' || t === 'string') return { type: t, value: v };
    if (t === 'number') return numberRemote(v);
    if (t === 'bigint') return { type: 'bigint', unserializableValue: v + 'n', description: v + 'n' };
    if (v === null) return { type: 'object', subtype: 'null', value: null };
    if (t === 'symbol') return byValue ? { type: 'symbol', description: v.toString() } : { type: 'symbol', description: v.toString(), objectId: store(v, group) };
    if (byValue) {
      let json;
      try { json = JSON.stringify(v); } catch (e) { throw new Error('Object reference chain is too long'); }
      if (json === undefined) return t === 'function' ? { type: 'function', className: 'Function', description: String(v).slice(0, 200) } : { type: 'undefined' };
      const r = { type: t === 'function' ? 'function' : 'object', value: JSON.parse(json) };
      const st = t === 'object' ? subtype(v) : undefined;
      if (st) r.subtype = st;
      return r;
    }
    if (t === 'function') {
      let d;
      try { d = Function.prototype.toString.call(v); } catch (e) { d = 'function'; }
      return { type: 'function', className: 'Function', description: d.length > 1000 ? d.slice(0, 1000) : d, objectId: store(v, group) };
    }
    const st = subtype(v);
    const r = { type: 'object', className: className(v), description: describe(v, st), objectId: store(v, group) };
    if (st) r.subtype = st;
    return r;
  }
  function exceptionDetails(e, text) {
    const d = { exceptionId: next++, text: text || 'Uncaught', lineNumber: 0, columnNumber: 0, scriptId: '0', exception: remote(e, false, 'exceptions') };
    if (e && typeof e === 'object' && typeof e.stack === 'string') d.stackTrace = { callFrames: [] };
    return d;
  }
  function thenable(v) {
    return v !== null && (typeof v === 'object' || typeof v === 'function') && typeof v.then === 'function';
  }
  function settle(v, opts) {
    if (opts.await && thenable(v)) {
      const pid = next++;
      const st = { done: false, opts: opts };
      pend.set(pid, st);
      Promise.resolve(v).then(
        (x) => { st.done = true; st.ok = true; st.v = x; },
        (x) => { st.done = true; st.ok = false; st.v = x; });
      return { pending: pid };
    }
    return { result: remote(v, opts.byValue, opts.group) };
  }
  function guard(fn, opts) {
    try {
      return JSON.stringify(settle(fn(), opts));
    } catch (e) {
      try { return JSON.stringify({ result: remote(e, false, 'exceptions'), exceptionDetails: exceptionDetails(e) }); } catch (e2) { return JSON.stringify({ internal: String(e2 && e2.message || e2) }); }
    }
  }
  function argValue(a) {
    if (!a || typeof a !== 'object') return undefined;
    if (hasOwn.call(a, 'objectId')) return lookup(a.objectId);
    if (hasOwn.call(a, 'unserializableValue')) {
      const u = a.unserializableValue;
      if (u === 'NaN') return NaN;
      if (u === 'Infinity') return Infinity;
      if (u === '-Infinity') return -Infinity;
      if (u === '-0') return -0;
      if (/^-?\d+n$/.test(u)) return BigInt(u.slice(0, -1));
      throw new Error('Unsupported unserializable value: ' + u);
    }
    return a.value;
  }
  function enqueue(ev) {
    if (queue.length >= QMAX) { queue.shift(); dropped++; }
    queue.push(ev);
  }
  function hookConsole() {
    const c = G.console;
    if (!c) return;
    const types = { log: 'log', info: 'info', warn: 'warning', error: 'error', debug: 'debug', dir: 'dir', dirxml: 'dirxml', table: 'table', trace: 'trace', clear: 'clear', assert: 'assert', count: 'count', timeEnd: 'timeEnd' };
    for (const k of Object.keys(types)) {
      const orig = c[k];
      origConsole[k] = orig;
      try {
        c[k] = function (...args) {
          try {
            if (k === 'assert') {
              if (args[0]) return orig && orig.apply(c, args);
              args = args.slice(1);
              if (!args.length) args = ['Assertion failed'];
              else if (typeof args[0] === 'string') args[0] = 'Assertion failed: ' + args[0];
              else args.unshift('Assertion failed:');
            }
            enqueue({ k: 'console', type: types[k], args: args.map((a) => remote(a, false, 'console')), ts: Date.now() });
          } catch (e) {}
          return orig && orig.apply(c, args);
        };
      } catch (e) {}
    }
  }
  function hookErrors() {
    if (typeof G.addEventListener !== 'function') return;
    G.addEventListener('error', (ev) => {
      try {
        const e = ev.error !== undefined ? ev.error : ev.message;
        const d = exceptionDetails(e, 'Uncaught');
        d.lineNumber = Math.max(0, (ev.lineno || 1) - 1);
        d.columnNumber = Math.max(0, (ev.colno || 1) - 1);
        if (ev.filename) d.url = ev.filename;
        enqueue({ k: 'exception', details: d, ts: Date.now() });
      } catch (e) {}
    });
    G.addEventListener('unhandledrejection', (ev) => {
      try { enqueue({ k: 'exception', details: exceptionDetails(ev.reason, 'Uncaught (in promise)'), ts: Date.now() }); } catch (e) {}
    });
  }

  const IMPLICIT_ROLES = {
    a: (e) => (e.hasAttribute('href') ? 'link' : 'generic'), button: () => 'button', h1: () => 'heading', h2: () => 'heading',
    h3: () => 'heading', h4: () => 'heading', h5: () => 'heading', h6: () => 'heading', img: () => 'image', nav: () => 'navigation',
    main: () => 'main', header: () => 'banner', footer: () => 'contentinfo', ul: () => 'list', ol: () => 'list', li: () => 'listitem',
    table: () => 'table', tr: () => 'row', td: () => 'cell', th: () => 'columnheader', form: () => 'form', p: () => 'paragraph',
    select: () => 'combobox', textarea: () => 'textbox', dialog: () => 'dialog', section: () => 'region', article: () => 'article',
    input: (e) => {
      const t = (e.getAttribute('type') || 'text').toLowerCase();
      return { checkbox: 'checkbox', radio: 'radio', button: 'button', submit: 'button', reset: 'button', range: 'slider', search: 'searchbox', hidden: '' }[t] ?? 'textbox';
    },
  };
  function axRole(e) {
    const r = e.getAttribute && e.getAttribute('role');
    if (r) return r.trim().split(/\s+/)[0];
    const f = IMPLICIT_ROLES[e.localName];
    return f ? f(e) : 'generic';
  }
  function axName(e) {
    const label = e.getAttribute('aria-label');
    if (label) return label.trim();
    const by = e.getAttribute('aria-labelledby');
    if (by && e.ownerDocument) {
      const s = by.split(/\s+/).map((id) => { const x = e.ownerDocument.getElementById(id); return x ? x.textContent : ''; }).join(' ').trim();
      if (s) return s;
    }
    if (e.localName === 'img') return (e.getAttribute('alt') || '').trim();
    if (e.localName === 'input' || e.localName === 'textarea' || e.localName === 'select') {
      if (e.id && e.ownerDocument) {
        const l = e.ownerDocument.querySelector('label[for="' + String(e.id).replace(/"/g, '\\"') + '"]');
        if (l) return l.textContent.trim();
      }
      const t = (e.getAttribute('type') || '').toLowerCase();
      if (t === 'submit' || t === 'button' || t === 'reset') return e.value || '';
      return (e.getAttribute('placeholder') || e.getAttribute('title') || '').trim();
    }
    const role = axRole(e);
    if (['link', 'button', 'heading', 'listitem', 'cell', 'columnheader', 'option', 'tab', 'menuitem'].includes(role)) return (e.textContent || '').replace(/\s+/g, ' ').trim();
    return (e.getAttribute('title') || '').trim();
  }

  // Nodes reach native code as their numbers; an element object would arrive as a plain map.
  const nodeNumber = (n) => (G.__anvil_i ? G.__anvil_i.id(n) : n);
  const A = {
    token,
    ev(expr, opts) { return guard(() => (0, eval)(expr), opts); },
    call(src, thisId, args, opts) {
      let self, vals;
      try {
        self = thisId ? lookup(thisId) : undefined;
        vals = args.map(argValue);
      } catch (e) {
        return JSON.stringify({ perr: String(e && e.message || e) });
      }
      return guard(() => (0, eval)('(' + src + '\n)').apply(self, vals), opts);
    },
    get(id) { return lookup(id); },
    node(id) {
      const v = lookup(id);
      return isNode(v) ? nodeNumber(v) : null;
    },
    allIds() { return A.allNodes().map(nodeNumber); },
    release, releaseGroup,
    props(id, own, accessorsOnly) {
      const o = lookup(id);
      const out = [];
      const seen = new Set();
      let cur = o;
      let isOwn = true;
      while (cur !== null && cur !== undefined) {
        let names;
        try { names = Object.getOwnPropertyNames(cur); } catch (e) { break; }
        for (const name of names) {
          if (seen.has(name)) continue;
          seen.add(name);
          let d;
          try { d = Object.getOwnPropertyDescriptor(cur, name); } catch (e) { continue; }
          if (!d) continue;
          const accessor = !!(d.get || d.set);
          if (accessorsOnly && !accessor) continue;
          const p = { name, configurable: !!d.configurable, enumerable: !!d.enumerable, isOwn };
          if (accessor) {
            if (d.get) p.get = remote(d.get, false);
            if (d.set) p.set = remote(d.set, false);
          } else {
            p.value = remote(d.value, false);
            p.writable = !!d.writable;
          }
          out.push(p);
        }
        if (own) break;
        isOwn = false;
        try { cur = Object.getPrototypeOf(cur); } catch (e) { break; }
      }
      return JSON.stringify({ result: out });
    },
    // Every node of the document in one fixed order, so a native node id can be matched to an object.
    allNodes() {
      const out = [];
      const d = G.document;
      if (!d) return out;
      const walk = (n, depth) => {
        if (depth > 2048) return;
        out.push(n);
        for (let c = n.firstChild; c; c = c.nextSibling) walk(c, depth + 1);
      };
      walk(d, 0);
      return out;
    },
    adoptAt(i, group, byValue) {
      const n = A.allNodes()[i];
      if (!n) return '';
      return JSON.stringify(remote(n, !!byValue, group));
    },
    describeNode(id, depth) {
      const n = lookup(id);
      if (!isNode(n)) throw new Error('Object id doesn\'t reference a Node');
      const idx = depth ? new Map(A.allNodes().map((x, i) => [x, i])) : null;
      const d = (x, left) => {
        const r = { _i: idx ? idx.get(x) : undefined, nodeType: x.nodeType, nodeName: x.nodeName, localName: x.localName || '', nodeValue: x.nodeType === 1 || x.nodeType === 9 ? '' : (x.nodeValue || ''), childNodeCount: x.childNodes ? x.childNodes.length : 0 };
        if (x.nodeType === 1) {
          r.attributes = [];
          for (const a of Array.from(x.attributes || [])) r.attributes.push(a.name, a.value);
        }
        if (x.nodeType === 9) { r.documentURL = String(x.URL || ''); r.baseURL = String(x.baseURI || ''); r.xmlVersion = ''; r.compatibilityMode = 'NoQuirksMode'; }
        if (x.nodeType === 10) { r.publicId = x.publicId || ''; r.systemId = x.systemId || ''; }
        if (left !== 0 && x.childNodes && x.childNodes.length) r.children = Array.from(x.childNodes).slice(0, 500).map((c) => d(c, left - 1));
        return r;
      };
      return JSON.stringify(d(n, depth === undefined ? 0 : depth));
    },
    connected(id) { const n = lookup(id); return !!n.isConnected; },
    rects(id) {
      const n = lookup(id);
      if (!isNode(n)) throw new Error('Object id doesn\'t reference a Node');
      if (!n.isConnected) return JSON.stringify({ detached: true });
      let el = n;
      let list = [];
      if (n.nodeType === 3 && n.ownerDocument && n.ownerDocument.createRange) {
        const r = n.ownerDocument.createRange();
        r.selectNodeContents(n);
        list = Array.from(r.getClientRects ? r.getClientRects() : []);
        el = n.parentElement;
      } else if (n.nodeType === 1) {
        list = Array.from(n.getClientRects ? n.getClientRects() : []);
        if (!list.length && n.getBoundingClientRect) {
          const b = n.getBoundingClientRect();
          if (b.width || b.height) list = [b];
        }
      }
      const rects = list.filter((r) => r.width > 0 && r.height > 0).map((r) => [r.left, r.top, r.width, r.height]);
      let box = null;
      if (el && el.nodeType === 1 && el.getBoundingClientRect && G.getComputedStyle) {
        const b = el.getBoundingClientRect();
        const s = G.getComputedStyle(el);
        const px = (k) => parseFloat(s[k]) || 0;
        box = { x: b.left, y: b.top, w: b.width, h: b.height,
          border: [px('borderTopWidth'), px('borderRightWidth'), px('borderBottomWidth'), px('borderLeftWidth')],
          padding: [px('paddingTop'), px('paddingRight'), px('paddingBottom'), px('paddingLeft')],
          margin: [px('marginTop'), px('marginRight'), px('marginBottom'), px('marginLeft')] };
      }
      return JSON.stringify({ rects, box });
    },
    scrollIntoView(id, rect) {
      const n = lookup(id);
      if (!isNode(n)) throw new Error('Object id doesn\'t reference a Node');
      if (!n.isConnected) return 'detached';
      const el = n.nodeType === 1 ? n : n.parentElement;
      if (!el || !el.getBoundingClientRect) return 'nolayout';
      const b = el.getBoundingClientRect();
      if (!(b.width > 0 || b.height > 0) && el.getClientRects && !el.getClientRects().length) return 'nolayout';
      const vw = G.innerWidth || 0, vh = G.innerHeight || 0;
      const x = b.left + (rect ? rect.x : 0), y = b.top + (rect ? rect.y : 0);
      const w = rect ? rect.width : b.width, h = rect ? rect.height : b.height;
      if (x >= 0 && y >= 0 && x + w <= vw && y + h <= vh) return 'visible';
      const sx = (G.scrollX || 0) + x + w / 2 - vw / 2, sy = (G.scrollY || 0) + y + h / 2 - vh / 2;
      return JSON.stringify({ scroll: [Math.max(0, sx), Math.max(0, sy)] });
    },
    metrics() {
      const d = G.document && G.document.documentElement;
      const w = G.innerWidth || 0, h = G.innerHeight || 0;
      const sx = G.scrollX || 0, sy = G.scrollY || 0;
      const cw = Math.max(w, d ? d.scrollWidth || 0 : 0), ch = Math.max(h, d ? d.scrollHeight || 0 : 0);
      return JSON.stringify({ w, h, sx, sy, cw, ch, dpr: G.devicePixelRatio || 1 });
    },
    focus(id) { const n = lookup(id); if (!n || typeof n.focus !== 'function') throw new Error('Element is not focusable'); n.focus(); return ''; },
    outerHTML(id) { const n = lookup(id); return n.nodeType === 1 ? n.outerHTML : (n.nodeType === 9 ? n.documentElement.outerHTML : String(n.nodeValue || '')); },
    bind(name) {
      if (hasOwn.call(G, name) && G[name] && G[name].__anvilBinding) return '';
      const f = function (payload) {
        if (arguments.length !== 1 || typeof payload !== 'string') throw new TypeError('binding expects one string argument');
        enqueue({ k: 'binding', name, payload, ts: Date.now() });
      };
      Object.defineProperty(f, '__anvilBinding', { value: true });
      Object.defineProperty(G, name, { value: f, configurable: true, writable: true, enumerable: false });
      return '';
    },
    unbind(name) { if (G[name] && G[name].__anvilBinding) delete G[name]; return ''; },
    ax() {
      const d = G.document;
      const nodes = [];
      let ids = 1;
      const visit = (el, parentId, depth) => {
        if (depth > 256 || nodes.length > 5000) return [];
        const kids = [];
        for (let c = el.firstChild; c; c = c.nextSibling) {
          if (c.nodeType === 1) {
            const tag = c.localName;
            if (tag === 'script' || tag === 'style' || tag === 'head' || tag === 'template' || c.hidden || c.getAttribute('aria-hidden') === 'true') continue;
            const role = axRole(c);
            if (!role || role === 'none' || role === 'presentation' || role === 'generic') { kids.push(...visit(c, parentId, depth + 1)); continue; }
            const id = String(ids++);
            const node = { nodeId: id, ignored: false, role: { type: 'role', value: role }, name: { type: 'computedString', value: axName(c) }, parentId, childIds: [] };
            if (role === 'heading') node.properties = [{ name: 'level', value: { type: 'integer', value: +(tag.slice(1)) || 2 } }];
            if (c.value !== undefined && (role === 'textbox' || role === 'searchbox' || role === 'combobox')) node.value = { type: 'string', value: String(c.value) };
            nodes.push(node);
            node.childIds = visit(c, id, depth + 1);
            kids.push(id);
          } else if (c.nodeType === 3) {
            const t = c.nodeValue.replace(/\s+/g, ' ').trim();
            if (!t) continue;
            const id = String(ids++);
            nodes.push({ nodeId: id, ignored: false, role: { type: 'role', value: 'StaticText' }, name: { type: 'computedString', value: t }, parentId, childIds: [] });
            kids.push(id);
          }
        }
        return kids;
      };
      const root = { nodeId: String(ids++), ignored: false, role: { type: 'role', value: 'RootWebArea' }, name: { type: 'computedString', value: d ? String(d.title || '') : '' }, childIds: [] };
      nodes.push(root);
      if (d && d.body) root.childIds = visit(d.body, root.nodeId, 0);
      return JSON.stringify({ nodes });
    },
    // Called while idle: queued page events and awaited promises that settled.
    tick() {
      const s = [];
      for (const [pid, st] of pend) {
        if (!st.done) continue;
        pend.delete(pid);
        let r;
        try {
          r = st.ok ? { result: remote(st.v, st.opts.byValue, st.opts.group) }
            : { result: remote(st.v, false, 'exceptions'), exceptionDetails: exceptionDetails(st.v, 'Uncaught (in promise)') };
        } catch (e) {
          r = { result: remote(e, false, 'exceptions'), exceptionDetails: exceptionDetails(e) };
        }
        r.p = pid;
        s.push(r);
      }
      const q = queue.splice(0, queue.length);
      const out = { t: token, q, s, pending: pend.size };
      if (dropped) { out.dropped = dropped; dropped = 0; }
      return JSON.stringify(out);
    },
    forget(pid) { pend.delete(pid); return ''; },
  };
  // document.open() and close() restart the lifecycle without a new document; Chrome reports
  // "init" then "load" for them and Playwright's setContent waits on that.
  function hookDocument() {
    const d = G.document;
    if (!d) return;
    for (const k of ['open', 'close']) {
      const orig = d[k];
      if (typeof orig !== 'function') continue;
      try {
        Object.defineProperty(d, k, { configurable: true, writable: true, enumerable: false, value: function (...args) {
          const r = orig.apply(this, args);
          if (k === 'close' || args.length < 3) enqueue({ k: 'doc' + k, ts: Date.now() });
          return r;
        } });
      } catch (e) {}
    }
  }
  hookConsole();
  hookErrors();
  hookDocument();
  Object.defineProperty(G, '__anvilCdp', { value: A, enumerable: false, configurable: true, writable: false });
  return A;
})
