// url: URL (with parse and canParse) and URLSearchParams kept in step with each other.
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
      writable: false,
      enumerable: false,
      configurable: true,
    });
    Object.defineProperty(globalThis, name, {
      value: cls,
      writable: true,
      configurable: true,
      enumerable: false,
    });
  };

  // ECMAScript ToString: throws TypeError on Symbol (unlike String(sym)).
  const toDOMString = (value) => `${value}`;

  // WebIDL USVString conversion: ToString, then replace unpaired surrogates with U+FFFD.
  const toUSVString = (value) => {
    const s = `${value}`;
    const len = s.length;
    let out = '';
    let last = 0;
    for (let i = 0; i < len; i++) {
      const code = s.charCodeAt(i);
      if (code >= 0xd800 && code <= 0xdfff) {
        if (code <= 0xdbff && i + 1 < len) {
          const next = s.charCodeAt(i + 1);
          if (next >= 0xdc00 && next <= 0xdfff) {
            i++;
            continue;
          }
        }
        out += s.slice(last, i) + '\ufffd';
        last = i + 1;
      }
    }
    if (last === 0) return s;
    return out + s.slice(last);
  };

  const isObject = (value) =>
    (typeof value === 'object' && value !== null) || typeof value === 'function';

  // Pure-JS UTF-8 encode/decode so url.js works before misc.js defines TextEncoder/TextDecoder.
  const utf8Encode = (str) => {
    const out = [];
    for (let i = 0; i < str.length; i++) {
      let cp = str.charCodeAt(i);
      if (cp >= 0xd800 && cp <= 0xdbff) {
        if (i + 1 < str.length) {
          const low = str.charCodeAt(i + 1);
          if (low >= 0xdc00 && low <= 0xdfff) {
            cp = 0x10000 + ((cp - 0xd800) << 10) + (low - 0xdc00);
            i++;
          } else {
            cp = 0xfffd;
          }
        } else {
          cp = 0xfffd;
        }
      } else if (cp >= 0xdc00 && cp <= 0xdfff) {
        cp = 0xfffd;
      }
      if (cp <= 0x7f) {
        out.push(cp);
      } else if (cp <= 0x7ff) {
        out.push(0xc0 | (cp >> 6), 0x80 | (cp & 0x3f));
      } else if (cp <= 0xffff) {
        out.push(0xe0 | (cp >> 12), 0x80 | ((cp >> 6) & 0x3f), 0x80 | (cp & 0x3f));
      } else {
        out.push(
          0xf0 | (cp >> 18),
          0x80 | ((cp >> 12) & 0x3f),
          0x80 | ((cp >> 6) & 0x3f),
          0x80 | (cp & 0x3f)
        );
      }
    }
    return out;
  };

  // WHATWG Encoding Standard UTF-8 decoder without BOM (maximal subpart replacement).
  const utf8Decode = (bytes) => {
    let out = '';
    let codePoint = 0;
    let bytesSeen = 0;
    let bytesNeeded = 0;
    let lowerBoundary = 0x80;
    let upperBoundary = 0xbf;

    for (let i = 0; i < bytes.length; i++) {
      const byte = bytes[i];
      if (bytesNeeded === 0) {
        if (byte <= 0x7f) {
          out += String.fromCharCode(byte);
        } else if (byte >= 0xc2 && byte <= 0xdf) {
          bytesNeeded = 1;
          codePoint = byte & 0x1f;
        } else if (byte >= 0xe0 && byte <= 0xef) {
          if (byte === 0xe0) lowerBoundary = 0xa0;
          if (byte === 0xed) upperBoundary = 0x9f;
          bytesNeeded = 2;
          codePoint = byte & 0x0f;
        } else if (byte >= 0xf0 && byte <= 0xf4) {
          if (byte === 0xf0) lowerBoundary = 0x90;
          if (byte === 0xf4) upperBoundary = 0x8f;
          bytesNeeded = 3;
          codePoint = byte & 0x07;
        } else {
          out += '\ufffd';
        }
        continue;
      }

      if (byte < lowerBoundary || byte > upperBoundary) {
        codePoint = 0;
        bytesNeeded = 0;
        bytesSeen = 0;
        lowerBoundary = 0x80;
        upperBoundary = 0xbf;
        out += '\ufffd';
        i--; // prepend byte back to stream
        continue;
      }

      lowerBoundary = 0x80;
      upperBoundary = 0xbf;
      codePoint = (codePoint << 6) | (byte & 0x3f);
      bytesSeen++;
      if (bytesSeen !== bytesNeeded) continue;

      if (codePoint <= 0xffff) {
        out += String.fromCharCode(codePoint);
      } else {
        const adj = codePoint - 0x10000;
        out += String.fromCharCode(0xd800 + (adj >> 10), 0xdc00 + (adj & 0x3ff));
      }
      codePoint = 0;
      bytesNeeded = 0;
      bytesSeen = 0;
    }

    if (bytesNeeded !== 0) out += '\ufffd';
    return out;
  };

  const HEX = '0123456789ABCDEF';

  // WHATWG application/x-www-form-urlencoded serializer.
  const formEncode = (str) => {
    const bytes = utf8Encode(String(str));
    let out = '';
    for (let i = 0; i < bytes.length; i++) {
      const b = bytes[i];
      if (b === 0x20) {
        out += '+';
      } else if (
        b === 0x2a || // *
        b === 0x2d || // -
        b === 0x2e || // .
        b === 0x5f || // _
        (b >= 0x30 && b <= 0x39) || // 0-9
        (b >= 0x41 && b <= 0x5a) || // A-Z
        (b >= 0x61 && b <= 0x7a)    // a-z
      ) {
        out += String.fromCharCode(b);
      } else {
        out += '%' + HEX[b >> 4] + HEX[b & 0x0f];
      }
    }
    return out;
  };

  const hexVal = (code) => {
    if (code >= 0x30 && code <= 0x39) return code - 0x30;
    if (code >= 0x41 && code <= 0x46) return code - 0x37;
    if (code >= 0x61 && code <= 0x66) return code - 0x57;
    return -1;
  };

  // WHATWG application/x-www-form-urlencoded percent-decode (+ -> space, tolerant UTF-8).
  const formDecode = (input) => {
    const s = input.indexOf('+') >= 0 ? input.replace(/\+/g, ' ') : input;
    if (s.indexOf('%') < 0) return s;
    const raw = utf8Encode(s);
    const out = [];
    for (let i = 0; i < raw.length; i++) {
      if (raw[i] === 0x25 && i + 2 < raw.length) {
        const hi = hexVal(raw[i + 1]);
        const lo = hexVal(raw[i + 2]);
        if (hi >= 0 && lo >= 0) {
          out.push((hi << 4) | lo);
          i += 2;
          continue;
        }
      }
      out.push(raw[i]);
    }
    return utf8Decode(out);
  };

  // WHATWG application/x-www-form-urlencoded string parser (strips at most one leading '?').
  const parseQuery = (input) => {
    const list = [];
    if (!input) return list;
    const scalar = toUSVString(input);
    const s = scalar.charCodeAt(0) === 0x3f ? scalar.slice(1) : scalar;
    if (!s) return list;
    const parts = s.split('&');
    for (let i = 0; i < parts.length; i++) {
      const part = parts[i];
      if (!part) continue;
      const eq = part.indexOf('=');
      if (eq < 0) {
        list.push([formDecode(part), '']);
      } else {
        list.push([formDecode(part.slice(0, eq)), formDecode(part.slice(eq + 1))]);
      }
    }
    return list;
  };

  const serializeQuery = (list) => {
    if (list.length === 0) return '';
    const parts = new Array(list.length);
    for (let i = 0; i < list.length; i++) {
      parts[i] = formEncode(list[i][0]) + '=' + formEncode(list[i][1]);
    }
    return parts.join('&');
  };

  // Internal symbol-free link between URL and URLSearchParams (kept private to url.js).
  const paramsState = new WeakMap();

  const requireParams = (self) => {
    const state = paramsState.get(self);
    if (!state) {
      throw new TypeError('Illegal invocation');
    }
    return state;
  };

  const runUpdateSteps = (state) => {
    if (state.urlNotify) {
      state.urlNotify(serializeQuery(state.list));
    }
  };

  // WebIDL default iterator prototype for URLSearchParams (live index over state.list).
  const IteratorPrototype = Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]()));
  const iterState = new WeakMap();

  const URLSearchParamsIteratorPrototype = Object.create(IteratorPrototype);
  const iteratorNext = ({
    next() {
      const state = iterState.get(this);
      if (!state) {
        throw new TypeError('Illegal invocation');
      }
      const list = state.paramsState.list;
      const idx = state.index;
      if (idx >= list.length) {
        return { value: undefined, done: true };
      }
      const pair = list[idx];
      state.index = idx + 1;
      if (state.kind === 'key') return { value: pair[0], done: false };
      if (state.kind === 'value') return { value: pair[1], done: false };
      return { value: [pair[0], pair[1]], done: false };
    },
  }).next;

  Object.defineProperty(URLSearchParamsIteratorPrototype, 'next', {
    value: iteratorNext,
    writable: true,
    enumerable: true,
    configurable: true,
  });
  Object.defineProperty(URLSearchParamsIteratorPrototype, Symbol.toStringTag, {
    value: 'URLSearchParams Iterator',
    writable: false,
    enumerable: false,
    configurable: true,
  });

  const createParamsIterator = (pState, kind) => {
    const it = Object.create(URLSearchParamsIteratorPrototype);
    iterState.set(it, { paramsState: pState, index: 0, kind });
    return it;
  };

  class URLSearchParams {
    constructor(init = '') {
      const state = { list: [], urlNotify: null };
      paramsState.set(this, state);

      if (init === undefined) {
        return;
      }

      if (isObject(init)) {
        const iterMethod = init[Symbol.iterator];
        if (iterMethod !== undefined && iterMethod !== null) {
          if (typeof iterMethod !== 'function') {
            throw new TypeError("Failed to construct 'URLSearchParams': The provided value is not iterable.");
          }
          const iterator = iterMethod.call(init);
          if (!isObject(iterator)) {
            throw new TypeError("Failed to construct 'URLSearchParams': Iterator result is not an object.");
          }
          const outer = { [Symbol.iterator]() { return iterator; } };
          for (const pair of outer) {
            if (!isObject(pair)) {
              throw new TypeError("Failed to construct 'URLSearchParams': The provided value cannot be converted to a sequence.");
            }
            const pairIterMethod = pair[Symbol.iterator];
            if (typeof pairIterMethod !== 'function') {
              throw new TypeError("Failed to construct 'URLSearchParams': The provided value cannot be converted to a sequence.");
            }
            const pairIterator = pairIterMethod.call(pair);
            if (!isObject(pairIterator)) {
              throw new TypeError("Failed to construct 'URLSearchParams': Iterator result is not an object.");
            }
            const tuple = [];
            const inner = { [Symbol.iterator]() { return pairIterator; } };
            for (const item of inner) {
              tuple.push(toUSVString(item));
            }
            if (tuple.length !== 2) {
              throw new TypeError(`Failed to construct 'URLSearchParams': Sequence initializer must only contain pair elements (got length ${tuple.length}).`);
            }
            state.list.push([tuple[0], tuple[1]]);
          }
          return;
        }

        // WebIDL record<USVString, USVString>: own enumerable keys (including symbols -> TypeError)
        // stored in an ordered map so lone-surrogate collisions update in place.
        const keys = Reflect.ownKeys(init);
        const record = new Map();
        for (let i = 0; i < keys.length; i++) {
          const key = keys[i];
          const desc = Object.getOwnPropertyDescriptor(init, key);
          if (desc !== undefined && desc.enumerable) {
            const typedKey = toUSVString(key);
            const value = init[key];
            const typedValue = toUSVString(value);
            record.set(typedKey, typedValue);
          }
        }
        for (const entry of record) {
          state.list.push(entry);
        }
        return;
      }

      const str = toUSVString(init);
      if (str) {
        state.list = parseQuery(str);
      }
    }

    get size() {
      return requireParams(this).list.length;
    }

    append(name, value) {
      const state = requireParams(this);
      if (arguments.length < 2) {
        throw new TypeError("Failed to execute 'append' on 'URLSearchParams': 2 arguments required.");
      }
      state.list.push([toUSVString(name), toUSVString(value)]);
      runUpdateSteps(state);
    }

    delete(name, value = undefined) {
      const state = requireParams(this);
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'delete' on 'URLSearchParams': 1 argument required.");
      }
      const n = toUSVString(name);
      const hasVal = value !== undefined;
      const v = hasVal ? toUSVString(value) : '';
      const list = state.list;
      for (let i = list.length - 1; i >= 0; i--) {
        if (list[i][0] === n && (!hasVal || list[i][1] === v)) {
          list.splice(i, 1);
        }
      }
      // WHATWG URL Standard: always run update steps (removes bare '?' even if nothing matched).
      runUpdateSteps(state);
    }

    get(name) {
      const state = requireParams(this);
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'get' on 'URLSearchParams': 1 argument required.");
      }
      const n = toUSVString(name);
      const list = state.list;
      for (let i = 0; i < list.length; i++) {
        if (list[i][0] === n) return list[i][1];
      }
      return null;
    }

    getAll(name) {
      const state = requireParams(this);
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'getAll' on 'URLSearchParams': 1 argument required.");
      }
      const n = toUSVString(name);
      const list = state.list;
      const out = [];
      for (let i = 0; i < list.length; i++) {
        if (list[i][0] === n) out.push(list[i][1]);
      }
      return out;
    }

    has(name, value = undefined) {
      const state = requireParams(this);
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'has' on 'URLSearchParams': 1 argument required.");
      }
      const n = toUSVString(name);
      const hasVal = value !== undefined;
      const v = hasVal ? toUSVString(value) : '';
      const list = state.list;
      for (let i = 0; i < list.length; i++) {
        if (list[i][0] === n && (!hasVal || list[i][1] === v)) return true;
      }
      return false;
    }

    set(name, value) {
      const state = requireParams(this);
      if (arguments.length < 2) {
        throw new TypeError("Failed to execute 'set' on 'URLSearchParams': 2 arguments required.");
      }
      const n = toUSVString(name);
      const v = toUSVString(value);
      const list = state.list;
      let found = false;
      for (let i = 0; i < list.length; i++) {
        if (list[i][0] === n) {
          if (!found) {
            list[i][1] = v;
            found = true;
          } else {
            list.splice(i, 1);
            i--;
          }
        }
      }
      if (!found) list.push([n, v]);
      runUpdateSteps(state);
    }

    sort() {
      const state = requireParams(this);
      state.list.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
      runUpdateSteps(state);
    }

    entries() {
      return createParamsIterator(requireParams(this), 'key+value');
    }

    keys() {
      return createParamsIterator(requireParams(this), 'key');
    }

    values() {
      return createParamsIterator(requireParams(this), 'value');
    }

    forEach(callback, thisArg = undefined) {
      const state = requireParams(this);
      if (arguments.length < 1 || typeof callback !== 'function') {
        throw new TypeError("Failed to execute 'forEach' on 'URLSearchParams': parameter 1 is not of type 'Function'.");
      }
      for (let i = 0; i < state.list.length; i++) {
        const pair = state.list[i];
        callback.call(thisArg, pair[1], pair[0], this);
      }
    }

    toString() {
      return serializeQuery(requireParams(this).list);
    }
  }

  // Object URL registry shared with net.js.
  const blobUrls = new Map();
  let blobUrlSeq = 0;

  const makeObjectUrlId = () => {
    if (native && typeof native.random_bytes === 'function') {
      try {
        const bytes = native.random_bytes(16);
        if (bytes && bytes.length === 16) {
          bytes[6] = (bytes[6] & 0x0f) | 0x40;
          bytes[8] = (bytes[8] & 0x3f) | 0x80;
          let hex = '';
          for (let i = 0; i < 16; i++) {
            hex += bytes[i].toString(16).padStart(2, '0');
          }
          return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
        }
      } catch {
        // fall through to deterministic counter-based id
      }
    }
    blobUrlSeq++;
    const ts = Date.now().toString(16).padStart(12, '0').slice(-12);
    const seq = blobUrlSeq.toString(16).padStart(8, '0');
    const rand = Math.floor(Math.random() * 0xffffffff).toString(16).padStart(8, '0');
    return `${seq}-${rand.slice(0, 4)}-4${rand.slice(4, 7)}-8000-${ts}`;
  };

  const urlState = new WeakMap();

  const requireURL = (self) => {
    const state = urlState.get(self);
    if (!state) {
      throw new TypeError('Illegal invocation');
    }
    return state;
  };

  const syncParamsFromSearch = (state) => {
    if (!state.searchParams) return;
    const pState = paramsState.get(state.searchParams);
    const nextList = parseQuery(state.parts.search);
    pState.list.length = 0;
    for (let i = 0; i < nextList.length; i++) {
      pState.list.push(nextList[i]);
    }
  };

  const createLinkedSearchParams = (state) => {
    const sp = Object.create(URLSearchParams.prototype);
    const pState = {
      list: parseQuery(state.parts.search),
      urlNotify(serialized) {
        const next = native.url_set(state.parts.href, 'search', serialized);
        if (next) state.parts = next;
      },
    };
    paramsState.set(sp, pState);
    return sp;
  };

  const setURLPart = (self, part, value) => {
    const state = requireURL(self);
    const next = native.url_set(state.parts.href, part, toUSVString(value));
    if (!next) return;
    state.parts = next;
    if (part === 'search') {
      syncParamsFromSearch(state);
    }
  };

  class URL {
    constructor(url, base = undefined) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to construct 'URL': 1 argument required, but only 0 present.");
      }
      const urlStr = toUSVString(url);
      const baseArg = base === undefined ? null : toUSVString(base);
      const parsed = native.url_parse(urlStr, baseArg);
      if (!parsed) {
        throw new TypeError("Failed to construct 'URL': Invalid URL");
      }
      urlState.set(this, { parts: parsed, searchParams: null });
    }

    static parse(url, base = undefined) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'parse' on 'URL': 1 argument required, but only 0 present.");
      }
      const urlStr = toUSVString(url);
      const baseArg = base === undefined ? null : toUSVString(base);
      const parsed = native.url_parse(urlStr, baseArg);
      if (!parsed) return null;
      const inst = Object.create(URL.prototype);
      urlState.set(inst, { parts: parsed, searchParams: null });
      return inst;
    }

    static canParse(url, base = undefined) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'canParse' on 'URL': 1 argument required, but only 0 present.");
      }
      const urlStr = toUSVString(url);
      const baseArg = base === undefined ? null : toUSVString(base);
      return native.url_parse(urlStr, baseArg) !== null;
    }

    static createObjectURL(obj) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'createObjectURL' on 'URL': 1 argument required, but only 0 present.");
      }
      if (typeof globalThis.Blob === 'function' && !(obj instanceof globalThis.Blob)) {
        throw new TypeError("Failed to execute 'createObjectURL' on 'URL': Overload resolution failed.");
      }
      let origin = 'null';
      try {
        const loc = globalThis.location && globalThis.location.origin;
        if (loc && typeof loc === 'string') origin = loc;
      } catch {
        origin = 'null';
      }
      const id = makeObjectUrlId();
      const url = `blob:${origin}/${id}`;
      blobUrls.set(url, obj);
      return url;
    }

    static revokeObjectURL(url) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'revokeObjectURL' on 'URL': 1 argument required, but only 0 present.");
      }
      blobUrls.delete(toDOMString(url));
    }

    get href() { return requireURL(this).parts.href; }
    set href(v) {
      const state = requireURL(this);
      const parsed = native.url_parse(toUSVString(v), null);
      if (!parsed) throw new TypeError("Failed to set the 'href' property on 'URL': Invalid URL");
      state.parts = parsed;
      syncParamsFromSearch(state);
    }

    get origin() { return requireURL(this).parts.origin; }

    get protocol() { return requireURL(this).parts.protocol; }
    set protocol(v) { setURLPart(this, 'protocol', v); }

    get username() { return requireURL(this).parts.username; }
    set username(v) { setURLPart(this, 'username', v); }

    get password() { return requireURL(this).parts.password; }
    set password(v) { setURLPart(this, 'password', v); }

    get host() { return requireURL(this).parts.host; }
    set host(v) { setURLPart(this, 'host', v); }

    get hostname() { return requireURL(this).parts.hostname; }
    set hostname(v) { setURLPart(this, 'hostname', v); }

    get port() { return requireURL(this).parts.port; }
    set port(v) { setURLPart(this, 'port', v); }

    get pathname() { return requireURL(this).parts.pathname; }
    set pathname(v) { setURLPart(this, 'pathname', v); }

    get search() { return requireURL(this).parts.search; }
    set search(v) { setURLPart(this, 'search', v); }

    get hash() { return requireURL(this).parts.hash; }
    set hash(v) { setURLPart(this, 'hash', v); }

    get searchParams() {
      const state = requireURL(this);
      if (!state.searchParams) {
        state.searchParams = createLinkedSearchParams(state);
      }
      return state.searchParams;
    }

    toString() { return requireURL(this).parts.href; }
    toJSON() { return requireURL(this).parts.href; }
  }

  // WebIDL requires regular/static operations and prototype attributes to be enumerable.
  const makeMembersEnumerable = (cls) => {
    for (const key of Object.getOwnPropertyNames(cls.prototype)) {
      if (key === 'constructor') continue;
      const desc = Object.getOwnPropertyDescriptor(cls.prototype, key);
      if (desc && !desc.enumerable) {
        desc.enumerable = true;
        Object.defineProperty(cls.prototype, key, desc);
      }
    }
    for (const key of Object.getOwnPropertyNames(cls)) {
      if (key === 'length' || key === 'name' || key === 'prototype') continue;
      const desc = Object.getOwnPropertyDescriptor(cls, key);
      if (desc && !desc.enumerable) {
        desc.enumerable = true;
        Object.defineProperty(cls, key, desc);
      }
    }
  };

  makeMembersEnumerable(URLSearchParams);
  makeMembersEnumerable(URL);

  // WebIDL iterable<USVString, USVString>: @@iterator must equal entries, non-enumerable.
  Object.defineProperty(URLSearchParams.prototype, Symbol.iterator, {
    value: URLSearchParams.prototype.entries,
    writable: true,
    enumerable: false,
    configurable: true,
  });

  defineClass('URLSearchParams', URLSearchParams);
  defineClass('URL', URL);

  // [LegacyWindowAlias=webkitURL] on Window globals.
  if ('window' in globalThis || 'document' in globalThis) {
    Object.defineProperty(globalThis, 'webkitURL', {
      value: URL,
      writable: true,
      enumerable: false,
      configurable: true,
    });
  }

  if (I) {
    I.blobUrls = blobUrls;
    I.urlParseQuery = parseQuery;
    I.urlSerializeQuery = serializeQuery;
    I.utf8Encode = (s) => new Uint8Array(utf8Encode(String(s)));
    I.utf8Decode = (bytes) => utf8Decode(bytes);
  }
})();
