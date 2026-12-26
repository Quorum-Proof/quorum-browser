// storage: localStorage/sessionStorage proxies with quota errors, document.cookie,
// rejecting caches stub, and in-memory IndexedDB.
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

  const cloneData = (v) => {
    if (typeof globalThis.structuredClone === 'function') return globalThis.structuredClone(v);
    if (v === undefined || v === null || typeof v !== 'object') return v;
    return JSON.parse(JSON.stringify(v));
  };

  // =========================================================================
  // Storage (localStorage / sessionStorage) as Proxies with quota checks
  // =========================================================================
  const QUOTA_LIMIT_UNITS = 5 * 1024 * 1024; // 5 MiB in UTF-16 code units
  const storageAreaMap = new WeakMap();

  const getKeys = (area) => {
    const raw = native.storage_keys(area);
    return Array.isArray(raw) ? raw.map(String) : [];
  };

  const getItemRaw = (area, key) => {
    const v = native.storage_get(area, key);
    return v === undefined || v === null ? null : String(v);
  };

  const calcUsage = (area, replacingKey, newValue) => {
    const keys = getKeys(area);
    let total = 0;
    let sawKey = false;
    for (let i = 0; i < keys.length; i++) {
      const k = keys[i];
      if (k === replacingKey) {
        sawKey = true;
        total += k.length + newValue.length;
      } else {
        const v = getItemRaw(area, k);
        total += k.length + (v ? v.length : 0);
      }
    }
    if (!sawKey) {
      total += replacingKey.length + newValue.length;
    }
    return total;
  };

  const setItemWithQuota = (area, key, value) => {
    const k = String(key);
    const v = String(value);
    const usage = calcUsage(area, k, v);
    if (usage > QUOTA_LIMIT_UNITS) {
      throw makeDOMException(
        `Failed to execute 'setItem' on 'Storage': Setting the value of '${k}' exceeded the quota.`,
        'QuotaExceededError'
      );
    }
    try {
      native.storage_set(area, k, v);
    } catch (err) {
      if (err && /quota/i.test(err.message || '')) {
        throw makeDOMException(err.message, 'QuotaExceededError');
      }
      throw err;
    }
  };

  class Storage {
    constructor() {
      throw new TypeError('Illegal constructor');
    }
    get length() {
      return getKeys(storageAreaMap.get(this)).length;
    }
    key(index) {
      const keys = getKeys(storageAreaMap.get(this));
      const i = Number(index) >>> 0;
      return i < keys.length ? keys[i] : null;
    }
    getItem(key) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'getItem' on 'Storage': 1 argument required.");
      }
      return getItemRaw(storageAreaMap.get(this), String(key));
    }
    setItem(key, value) {
      if (arguments.length < 2) {
        throw new TypeError("Failed to execute 'setItem' on 'Storage': 2 arguments required.");
      }
      setItemWithQuota(storageAreaMap.get(this), key, value);
    }
    removeItem(key) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'removeItem' on 'Storage': 1 argument required.");
      }
      native.storage_remove(storageAreaMap.get(this), String(key));
    }
    clear() {
      native.storage_clear(storageAreaMap.get(this));
    }
  }

  const createStorageProxy = (area) => {
    const target = Object.create(Storage.prototype);
    storageAreaMap.set(target, area);

    return new Proxy(target, {
      get(t, prop, receiver) {
        if (typeof prop === 'symbol' || prop in t) {
          const val = Reflect.get(t, prop, t);
          return typeof val === 'function' ? val.bind(t) : val;
        }
        const v = getItemRaw(area, prop);
        return v === null ? undefined : v;
      },
      set(t, prop, value) {
        if (typeof prop === 'symbol') {
          return Reflect.set(t, prop, value, t);
        }
        if (prop in t && prop !== 'length') {
          // Prototype properties (methods) aren't overridden by item writes on normal JS objects
          return Reflect.set(t, prop, value, t);
        }
        setItemWithQuota(area, prop, value);
        return true;
      },
      has(t, prop) {
        if (typeof prop === 'symbol') return Reflect.has(t, prop);
        if (prop in t) return true;
        return getItemRaw(area, prop) !== null;
      },
      deleteProperty(t, prop) {
        if (typeof prop === 'symbol' || (prop in t && !Object.prototype.hasOwnProperty.call(t, prop))) {
          return true;
        }
        native.storage_remove(area, String(prop));
        return true;
      },
      ownKeys() {
        return getKeys(area);
      },
      getOwnPropertyDescriptor(t, prop) {
        if (typeof prop === 'symbol') return Reflect.getOwnPropertyDescriptor(t, prop);
        if (prop in t) return Reflect.getOwnPropertyDescriptor(t, prop);
        const v = getItemRaw(area, prop);
        if (v === null) return undefined;
        return {
          value: v,
          writable: true,
          enumerable: true,
          configurable: true,
        };
      },
      defineProperty(t, prop, descriptor) {
        if (typeof prop === 'symbol') return Reflect.defineProperty(t, prop, descriptor);
        if (descriptor && 'value' in descriptor) {
          setItemWithQuota(area, prop, descriptor.value);
          return true;
        }
        return false;
      },
    });
  };

  defineClass('Storage', Storage);
  const localStorage = createStorageProxy('local');
  const sessionStorage = createStorageProxy('session');

  Object.defineProperty(globalThis, 'localStorage', {
    get: () => localStorage,
    configurable: true,
    enumerable: true,
  });
  Object.defineProperty(globalThis, 'sessionStorage', {
    get: () => sessionStorage,
    configurable: true,
    enumerable: true,
  });

  // =========================================================================
  // document.cookie
  // =========================================================================
  const cookieDescriptor = {
    get() {
      const c = native.cookie();
      return c === undefined || c === null ? '' : String(c);
    },
    set(value) {
      native.set_cookie(String(value));
    },
    configurable: true,
    enumerable: true,
  };

  if (globalThis.Document && globalThis.Document.prototype) {
    try {
      Object.defineProperty(globalThis.Document.prototype, 'cookie', cookieDescriptor);
    } catch {
      if (globalThis.document) Object.defineProperty(globalThis.document, 'cookie', cookieDescriptor);
    }
  } else if (globalThis.document) {
    Object.defineProperty(globalThis.document, 'cookie', cookieDescriptor);
  } else if (I) {
    I.cookieDescriptor = cookieDescriptor;
  }

  // =========================================================================
  // caches stub (rejects cleanly)
  // =========================================================================
  const cacheUnsupported = () => Promise.reject(makeDOMException('Cache API is not supported in Anvil.', 'NotSupportedError'));

  class CacheStorage {
    open() { return cacheUnsupported(); }
    match() { return cacheUnsupported(); }
    has() { return cacheUnsupported(); }
    delete() { return cacheUnsupported(); }
    keys() { return cacheUnsupported(); }
  }
  defineClass('CacheStorage', CacheStorage);
  Object.defineProperty(globalThis, 'caches', {
    value: new CacheStorage(),
    writable: true,
    configurable: true,
    enumerable: true,
  });

  // =========================================================================
  // In-memory IndexedDB
  // =========================================================================
  class DOMStringList {
    #items;
    constructor(items = []) {
      this.#items = Array.from(items).map(String).sort();
      for (let i = 0; i < this.#items.length; i++) {
        Object.defineProperty(this, i, { value: this.#items[i], enumerable: true });
      }
    }
    get length() { return this.#items.length; }
    item(i) {
      const idx = Number(i) >>> 0;
      return idx < this.#items.length ? this.#items[idx] : null;
    }
    contains(s) { return this.#items.includes(String(s)); }
    [Symbol.iterator]() { return this.#items[Symbol.iterator](); }
  }

  // Key validation & comparison per IndexedDB spec: number < Date < string < binary < Array
  const isBinaryKey = (k) => k instanceof ArrayBuffer || ArrayBuffer.isView(k);
  const keyTypeRank = (k) => {
    if (typeof k === 'number') return 1;
    if (k instanceof Date) return 2;
    if (typeof k === 'string') return 3;
    if (isBinaryKey(k)) return 4;
    if (Array.isArray(k)) return 5;
    return 0;
  };

  const toKeyBytes = (k) => {
    if (k instanceof ArrayBuffer) return new Uint8Array(k);
    return new Uint8Array(k.buffer, k.byteOffset, k.byteLength);
  };

  const validateKey = (k, seen = new Set()) => {
    if (typeof k === 'number') {
      if (Number.isNaN(k)) throw makeDOMException('Key cannot be NaN.', 'DataError');
      return k === 0 ? 0 : k;
    }
    if (k instanceof Date) {
      const t = k.getTime();
      if (Number.isNaN(t)) throw makeDOMException('Key Date is invalid.', 'DataError');
      return new Date(t);
    }
    if (typeof k === 'string') return k;
    if (isBinaryKey(k)) return toKeyBytes(k).slice();
    if (Array.isArray(k)) {
      if (seen.has(k)) throw makeDOMException('Key cannot contain cycles.', 'DataError');
      seen.add(k);
      const out = new Array(k.length);
      for (let i = 0; i < k.length; i++) {
        if (!Object.prototype.hasOwnProperty.call(k, i)) {
          seen.delete(k);
          throw makeDOMException('Array key cannot be sparse.', 'DataError');
        }
        out[i] = validateKey(k[i], seen);
      }
      seen.delete(k);
      return out;
    }
    throw makeDOMException('The parameter is not a valid key.', 'DataError');
  };

  const tryExtractKey = (value, keyPath) => {
    if (keyPath === null || keyPath === undefined) return { ok: false, key: undefined };
    if (Array.isArray(keyPath)) {
      const out = new Array(keyPath.length);
      for (let i = 0; i < keyPath.length; i++) {
        const sub = tryExtractKey(value, keyPath[i]);
        if (!sub.ok) return { ok: false, key: undefined };
        out[i] = sub.key;
      }
      try {
        return { ok: true, key: validateKey(out) };
      } catch {
        return { ok: false, key: undefined };
      }
    }
    const parts = String(keyPath).split('.');
    let cur = value;
    for (let i = 0; i < parts.length; i++) {
      if (cur === null || cur === undefined) return { ok: false, key: undefined };
      const prop = parts[i];
      if (prop === 'length' && (typeof cur === 'string' || Array.isArray(cur) || isBinaryKey(cur))) {
        cur = cur.length !== undefined ? cur.length : cur.byteLength;
      } else if (typeof cur === 'object' && prop in cur) {
        cur = cur[prop];
      } else {
        return { ok: false, key: undefined };
      }
    }
    try {
      return { ok: true, key: validateKey(cur) };
    } catch {
      return { ok: false, key: undefined };
    }
  };

  const injectKey = (value, keyPath, key) => {
    if (typeof keyPath !== 'string') return;
    const parts = keyPath.split('.');
    let cur = value;
    for (let i = 0; i < parts.length - 1; i++) {
      const prop = parts[i];
      if (cur[prop] === undefined) {
        if (typeof cur !== 'object' || cur === null) throw makeDOMException('Cannot inject key into non-object.', 'DataError');
        cur[prop] = {};
      }
      cur = cur[prop];
    }
    if (typeof cur !== 'object' || cur === null) throw makeDOMException('Cannot inject key into non-object.', 'DataError');
    cur[parts[parts.length - 1]] = key;
  };

  const compareKeys = (a, b) => {
    const ka = validateKey(a);
    const kb = validateKey(b);
    return compareValidKeys(ka, kb);
  };

  const compareValidKeys = (a, b) => {
    const ra = keyTypeRank(a);
    const rb = keyTypeRank(b);
    if (ra !== rb) return ra < rb ? -1 : 1;
    if (ra === 1) return a < b ? -1 : a > b ? 1 : 0;
    if (ra === 2) {
      const ta = a.getTime();
      const tb = b.getTime();
      return ta < tb ? -1 : ta > tb ? 1 : 0;
    }
    if (ra === 3) return a < b ? -1 : a > b ? 1 : 0;
    if (ra === 4) {
      const ba = toKeyBytes(a);
      const bb = toKeyBytes(b);
      const len = Math.min(ba.length, bb.length);
      for (let i = 0; i < len; i++) {
        if (ba[i] !== bb[i]) return ba[i] < bb[i] ? -1 : 1;
      }
      return ba.length < bb.length ? -1 : ba.length > bb.length ? 1 : 0;
    }
    const len = Math.min(a.length, b.length);
    for (let i = 0; i < len; i++) {
      const c = compareValidKeys(a[i], b[i]);
      if (c !== 0) return c;
    }
    return a.length < b.length ? -1 : a.length > b.length ? 1 : 0;
  };

  const cloneKey = (k) => {
    if (k instanceof Date) return new Date(k.getTime());
    if (k instanceof Uint8Array) return k.slice();
    if (Array.isArray(k)) return k.map(cloneKey);
    return k;
  };

  const isValidKeyPath = (kp) => {
    if (kp === null || kp === undefined) return true;
    if (Array.isArray(kp)) return kp.length > 0 && kp.every((p) => typeof p === 'string' && isValidKeyPath(p));
    const s = String(kp);
    if (s === '') return true;
    return s.split('.').every((part) => /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(part));
  };

  // --- IDBKeyRange ---
  class IDBKeyRange {
    #lower;
    #upper;
    #lowerOpen;
    #upperOpen;
    constructor(lower, upper, lowerOpen, upperOpen) {
      this.#lower = lower;
      this.#upper = upper;
      this.#lowerOpen = Boolean(lowerOpen);
      this.#upperOpen = Boolean(upperOpen);
    }
    get lower() { return this.#lower === undefined ? undefined : cloneKey(this.#lower); }
    get upper() { return this.#upper === undefined ? undefined : cloneKey(this.#upper); }
    get lowerOpen() { return this.#lowerOpen; }
    get upperOpen() { return this.#upperOpen; }

    includes(key) {
      if (arguments.length < 1) throw new TypeError("Failed to execute 'includes' on 'IDBKeyRange': 1 argument required.");
      const k = validateKey(key);
      if (this.#lower !== undefined) {
        const c = compareValidKeys(k, this.#lower);
        if (c < 0 || (c === 0 && this.#lowerOpen)) return false;
      }
      if (this.#upper !== undefined) {
        const c = compareValidKeys(k, this.#upper);
        if (c > 0 || (c === 0 && this.#upperOpen)) return false;
      }
      return true;
    }

    static only(value) {
      if (arguments.length < 1) throw new TypeError("Failed to execute 'only' on 'IDBKeyRange': 1 argument required.");
      const k = validateKey(value);
      return new IDBKeyRange(k, k, false, false);
    }
    static lowerBound(lower, open = false) {
      if (arguments.length < 1) throw new TypeError("Failed to execute 'lowerBound' on 'IDBKeyRange': 1 argument required.");
      return new IDBKeyRange(validateKey(lower), undefined, Boolean(open), true);
    }
    static upperBound(upper, open = false) {
      if (arguments.length < 1) throw new TypeError("Failed to execute 'upperBound' on 'IDBKeyRange': 1 argument required.");
      return new IDBKeyRange(undefined, validateKey(upper), true, Boolean(open));
    }
    static bound(lower, upper, lowerOpen = false, upperOpen = false) {
      if (arguments.length < 2) throw new TypeError("Failed to execute 'bound' on 'IDBKeyRange': 2 arguments required.");
      const kl = validateKey(lower);
      const ku = validateKey(upper);
      const c = compareValidKeys(kl, ku);
      if (c > 0 || (c === 0 && (lowerOpen || upperOpen))) {
        throw makeDOMException('The lower key is greater than the upper key.', 'DataError');
      }
      return new IDBKeyRange(kl, ku, Boolean(lowerOpen), Boolean(upperOpen));
    }
  }

  const normalizeRange = (query) => {
    if (query === undefined || query === null) return null;
    if (query instanceof IDBKeyRange) return query;
    return IDBKeyRange.only(query);
  };

  // --- Events & Requests ---
  class IDBVersionChangeEvent extends BaseEvent {
    constructor(type, init = {}) {
      super(type, init);
      this.oldVersion = init && init.oldVersion !== undefined ? Number(init.oldVersion) : 0;
      this.newVersion = init && init.newVersion !== undefined ? init.newVersion : null;
    }
  }

  const fireIDBEvent = (target, handlerProp, event) => {
    const fn = target[handlerProp];
    if (typeof fn === 'function') {
      try { fn.call(target, event); } catch (e) { reportError(e); }
    }
    target.dispatchEvent(event);
  };

  const reqState = new WeakMap();

  class IDBRequest extends BaseEventTarget {
    constructor() {
      super();
      reqState.set(this, {
        result: undefined,
        error: null,
        source: null,
        transaction: null,
        readyState: 'pending',
      });
      this.onsuccess = null;
      this.onerror = null;
    }
    get result() {
      const s = reqState.get(this);
      if (s.readyState !== 'done') throw makeDOMException('The request has not finished.', 'InvalidStateError');
      return s.result;
    }
    get error() {
      const s = reqState.get(this);
      if (s.readyState !== 'done') throw makeDOMException('The request has not finished.', 'InvalidStateError');
      return s.error;
    }
    get source() { return reqState.get(this).source; }
    get transaction() { return reqState.get(this).transaction; }
    get readyState() { return reqState.get(this).readyState; }
  }

  class IDBOpenDBRequest extends IDBRequest {
    constructor() {
      super();
      this.onblocked = null;
      this.onupgradeneeded = null;
    }
  }

  // --- Backing storage structures ---
  // databases: Map<name, { name, version, stores: Map<storeName, StoreData> }>
  // StoreData: { name, keyPath, autoIncrement, nextKey, records: [{key, value}], indexes: Map<idxName, IndexData> }
  // IndexData: { name, keyPath, unique, multiEntry, entries: [{key, primaryKey}] }
  const databases = new Map();

  const snapshotIndex = (idx) => ({
    name: idx.name,
    keyPath: Array.isArray(idx.keyPath) ? idx.keyPath.slice() : idx.keyPath,
    unique: idx.unique,
    multiEntry: idx.multiEntry,
    entries: idx.entries.map((e) => ({ key: cloneKey(e.key), primaryKey: cloneKey(e.primaryKey) })),
  });

  const snapshotStore = (store) => {
    const indexes = new Map();
    for (const [n, idx] of store.indexes.entries()) indexes.set(n, snapshotIndex(idx));
    return {
      name: store.name,
      keyPath: Array.isArray(store.keyPath) ? store.keyPath.slice() : store.keyPath,
      autoIncrement: store.autoIncrement,
      nextKey: store.nextKey,
      records: store.records.map((r) => ({ key: cloneKey(r.key), value: cloneData(r.value) })),
      indexes,
    };
  };

  const snapshotDb = (dbData) => {
    const stores = new Map();
    for (const [n, st] of dbData.stores.entries()) stores.set(n, snapshotStore(st));
    return { version: dbData.version, stores };
  };

  const binarySearchRecord = (arr, key) => {
    let lo = 0;
    let hi = arr.length - 1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      const c = compareValidKeys(arr[mid].key, key);
      if (c === 0) return { found: true, index: mid };
      if (c < 0) lo = mid + 1;
      else hi = mid - 1;
    }
    return { found: false, index: lo };
  };

  const extractIndexKeys = (value, idx) => {
    if (idx.multiEntry && typeof idx.keyPath === 'string') {
      const parts = idx.keyPath.split('.');
      let cur = value;
      for (const p of parts) {
        if (cur === null || cur === undefined || typeof cur !== 'object' || !(p in cur)) return [];
        cur = cur[p];
      }
      if (Array.isArray(cur)) {
        const keys = [];
        for (const item of cur) {
          try {
            const k = validateKey(item);
            if (!keys.some((existing) => compareValidKeys(existing, k) === 0)) keys.push(k);
          } catch {
            // Invalid sub-keys skipped per multiEntry spec.
          }
        }
        return keys;
      }
    }
    const res = tryExtractKey(value, idx.keyPath);
    return res.ok ? [res.key] : [];
  };

  const removeIndexEntriesForPrimary = (idx, primaryKey) => {
    for (let i = idx.entries.length - 1; i >= 0; i--) {
      if (compareValidKeys(idx.entries[i].primaryKey, primaryKey) === 0) {
        idx.entries.splice(i, 1);
      }
    }
  };

  const insertIndexEntrySorted = (idx, entry) => {
    let lo = 0;
    let hi = idx.entries.length - 1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      let c = compareValidKeys(idx.entries[mid].key, entry.key);
      if (c === 0) c = compareValidKeys(idx.entries[mid].primaryKey, entry.primaryKey);
      if (c === 0) { lo = mid; break; }
      if (c < 0) lo = mid + 1;
      else hi = mid - 1;
    }
    idx.entries.splice(lo, 0, entry);
  };

  const validateAndInsertIndexes = (store, primaryKey, value) => {
    const staged = [];
    for (const idx of store.indexes.values()) {
      const keys = extractIndexKeys(value, idx);
      if (idx.unique) {
        for (const k of keys) {
          const conflict = idx.entries.some(
            (e) => compareValidKeys(e.key, k) === 0 && compareValidKeys(e.primaryKey, primaryKey) !== 0
          );
          if (conflict) {
            throw makeDOMException(`Key already exists in unique index '${idx.name}'.`, 'ConstraintError');
          }
        }
      }
      staged.push({ idx, keys });
    }
    for (const { idx, keys } of staged) {
      removeIndexEntriesForPrimary(idx, primaryKey);
      for (const k of keys) {
        insertIndexEntrySorted(idx, { key: cloneKey(k), primaryKey: cloneKey(primaryKey) });
      }
    }
  };

  // --- Cursor ---
  const cursorStateMap = new WeakMap();

  const buildEntriesList = (items, range, direction) => {
    let filtered = range ? items.filter((e) => range.includes(e.key)) : items.slice();
    if (direction === 'prev' || direction === 'prevunique') {
      filtered.reverse();
    }
    if (direction === 'nextunique' || direction === 'prevunique') {
      const dedup = [];
      for (let i = 0; i < filtered.length; i++) {
        if (dedup.length === 0 || compareValidKeys(dedup[dedup.length - 1].key, filtered[i].key) !== 0) {
          dedup.push(filtered[i]);
        }
      }
      filtered = dedup;
    }
    return filtered;
  };

  class IDBCursor {
    get source() { return cursorStateMap.get(this).source; }
    get direction() { return cursorStateMap.get(this).direction; }
    get key() {
      const c = cursorStateMap.get(this);
      return c.current ? cloneKey(c.current.key) : undefined;
    }
    get primaryKey() {
      const c = cursorStateMap.get(this);
      return c.current ? cloneKey(c.current.primaryKey) : undefined;
    }
    get request() { return cursorStateMap.get(this).request; }

    advance(count) {
      const c = cursorStateMap.get(this);
      c.tx._assertActive();
      const n = Number(count) >>> 0;
      if (n === 0) throw new TypeError("Failed to execute 'advance' on 'IDBCursor': count must be greater than 0.");
      if (!c.gotValue) throw makeDOMException('The cursor is already iterating.', 'InvalidStateError');
      c.gotValue = false;
      c.step(n, null, null);
    }

    continue(key) {
      const c = cursorStateMap.get(this);
      c.tx._assertActive();
      if (!c.gotValue) throw makeDOMException('The cursor is already iterating.', 'InvalidStateError');
      let targetKey = null;
      if (key !== undefined) {
        targetKey = validateKey(key);
        const cmp = compareValidKeys(targetKey, c.current.key);
        if (c.direction === 'next' || c.direction === 'nextunique') {
          if (cmp <= 0) throw makeDOMException('Cursor key must be greater than current key.', 'DataError');
        } else {
          if (cmp >= 0) throw makeDOMException('Cursor key must be less than current key.', 'DataError');
        }
      }
      c.gotValue = false;
      c.step(1, targetKey, null);
    }

    continuePrimaryKey(key, primaryKey) {
      const c = cursorStateMap.get(this);
      c.tx._assertActive();
      if (!(c.source instanceof IDBIndex)) {
        throw makeDOMException('continuePrimaryKey is only valid on index cursors.', 'InvalidAccessError');
      }
      if (c.direction !== 'next' && c.direction !== 'prev') {
        throw makeDOMException('continuePrimaryKey is not valid on unique cursors.', 'InvalidAccessError');
      }
      if (!c.gotValue) throw makeDOMException('The cursor is already iterating.', 'InvalidStateError');
      const tk = validateKey(key);
      const tpk = validateKey(primaryKey);
      const cmp = compareValidKeys(tk, c.current.key);
      const pcmp = compareValidKeys(tpk, c.current.primaryKey);
      if (c.direction === 'next') {
        if (cmp < 0 || (cmp === 0 && pcmp <= 0)) {
          throw makeDOMException('Target key/primaryKey must follow current cursor position.', 'DataError');
        }
      } else {
        if (cmp > 0 || (cmp === 0 && pcmp >= 0)) {
          throw makeDOMException('Target key/primaryKey must precede current cursor position.', 'DataError');
        }
      }
      c.gotValue = false;
      c.step(1, tk, tpk);
    }

    update(value) {
      const c = cursorStateMap.get(this);
      c.tx._assertWritable();
      if (!c.gotValue || !c.current) throw makeDOMException('Cursor has no current value.', 'InvalidStateError');
      const store = c.storeObj;
      if (store._data.keyPath !== null) {
        const extracted = tryExtractKey(value, store._data.keyPath);
        if (!extracted.ok || compareValidKeys(extracted.key, c.current.primaryKey) !== 0) {
          throw makeDOMException('Evaluated key does not match cursor primaryKey.', 'DataError');
        }
      }
      return store.put(value, store._data.keyPath === null ? c.current.primaryKey : undefined);
    }

    delete() {
      const c = cursorStateMap.get(this);
      c.tx._assertWritable();
      if (!c.gotValue || !c.current) throw makeDOMException('Cursor has no current value.', 'InvalidStateError');
      return c.storeObj.delete(c.current.primaryKey);
    }
  }

  class IDBCursorWithValue extends IDBCursor {
    get value() {
      const c = cursorStateMap.get(this);
      return c.current ? cloneData(c.current.value) : undefined;
    }
  }

  const openCursorInternal = (source, storeObj, tx, items, range, direction, withValue) => {
    const validDirs = new Set(['next', 'nextunique', 'prev', 'prevunique']);
    const dir = direction === undefined ? 'next' : String(direction);
    if (!validDirs.has(dir)) {
      throw new TypeError(`Invalid cursor direction: '${dir}'.`);
    }
    const entries = buildEntriesList(items, range, dir);
    const req = tx._makeRequest(source);
    const cursor = Object.create(withValue ? IDBCursorWithValue.prototype : IDBCursor.prototype);
    const cState = {
      source,
      storeObj,
      tx,
      direction: dir,
      request: req,
      entries,
      pos: -1,
      current: null,
      gotValue: false,
      step(advanceCount, targetKey, targetPrimaryKey) {
        let nextPos = cState.pos;
        if (targetKey !== null) {
          nextPos++;
          while (nextPos < entries.length) {
            const e = entries[nextPos];
            const ck = compareValidKeys(e.key, targetKey);
            const ok = (dir === 'next' || dir === 'nextunique')
              ? (ck > 0 || (ck === 0 && (targetPrimaryKey === null || compareValidKeys(e.primaryKey, targetPrimaryKey) >= 0)))
              : (ck < 0 || (ck === 0 && (targetPrimaryKey === null || compareValidKeys(e.primaryKey, targetPrimaryKey) <= 0)));
            if (ok) break;
            nextPos++;
          }
        } else {
          nextPos += advanceCount;
        }
        cState.pos = nextPos;
        tx._queueOp(() => {
          if (nextPos >= 0 && nextPos < entries.length) {
            cState.current = entries[nextPos];
            cState.gotValue = true;
            return cursor;
          }
          cState.current = null;
          cState.gotValue = false;
          return null;
        }, req);
      },
    };
    cursorStateMap.set(cursor, cState);
    cState.step(1, null, null);
    return req;
  };

  // --- IDBIndex ---
  class IDBIndex {
    #objectStore;
    #name;
    #tx;
    constructor(objectStore, name, tx) {
      this.#objectStore = objectStore;
      this.#name = name;
      this.#tx = tx;
    }
    get _data() { return this.#objectStore._data.indexes.get(this.#name); }
    get name() { return this.#name; }
    get objectStore() { return this.#objectStore; }
    get keyPath() {
      const kp = this._data.keyPath;
      return Array.isArray(kp) ? kp.slice() : kp;
    }
    get multiEntry() { return this._data.multiEntry; }
    get unique() { return this._data.unique; }

    #lookupItems() {
      const store = this.#objectStore._data;
      const idx = this._data;
      return idx.entries.map((e) => {
        const rec = binarySearchRecord(store.records, e.primaryKey);
        return {
          key: e.key,
          primaryKey: e.primaryKey,
          value: rec.found ? store.records[rec.index].value : undefined,
        };
      });
    }

    get(query) {
      this.#tx._assertActive();
      const range = normalizeRange(query);
      if (!range) throw makeDOMException('A query key or IDBKeyRange is required.', 'DataError');
      return this.#tx._enqueue(this, () => {
        const idx = this._data;
        const found = idx.entries.find((e) => range.includes(e.key));
        if (!found) return undefined;
        const rec = binarySearchRecord(this.#objectStore._data.records, found.primaryKey);
        return rec.found ? cloneData(this.#objectStore._data.records[rec.index].value) : undefined;
      });
    }

    getKey(query) {
      this.#tx._assertActive();
      const range = normalizeRange(query);
      if (!range) throw makeDOMException('A query key or IDBKeyRange is required.', 'DataError');
      return this.#tx._enqueue(this, () => {
        const found = this._data.entries.find((e) => range.includes(e.key));
        return found ? cloneKey(found.primaryKey) : undefined;
      });
    }

    getAll(query, count) {
      this.#tx._assertActive();
      const range = normalizeRange(query);
      const limit = count !== undefined ? (Number(count) >>> 0) : Infinity;
      return this.#tx._enqueue(this, () => {
        const out = [];
        for (const e of this._data.entries) {
          if (range && !range.includes(e.key)) continue;
          const rec = binarySearchRecord(this.#objectStore._data.records, e.primaryKey);
          if (rec.found) out.push(cloneData(this.#objectStore._data.records[rec.index].value));
          if (out.length >= limit) break;
        }
        return out;
      });
    }

    getAllKeys(query, count) {
      this.#tx._assertActive();
      const range = normalizeRange(query);
      const limit = count !== undefined ? (Number(count) >>> 0) : Infinity;
      return this.#tx._enqueue(this, () => {
        const out = [];
        for (const e of this._data.entries) {
          if (range && !range.includes(e.key)) continue;
          out.push(cloneKey(e.primaryKey));
          if (out.length >= limit) break;
        }
        return out;
      });
    }

    count(query) {
      this.#tx._assertActive();
      const range = normalizeRange(query);
      return this.#tx._enqueue(this, () => {
        if (!range) return this._data.entries.length;
        let c = 0;
        for (const e of this._data.entries) if (range.includes(e.key)) c++;
        return c;
      });
    }

    openCursor(query, direction) {
      this.#tx._assertActive();
      const range = normalizeRange(query);
      return openCursorInternal(this, this.#objectStore, this.#tx, this.#lookupItems(), range, direction, true);
    }

    openKeyCursor(query, direction) {
      this.#tx._assertActive();
      const range = normalizeRange(query);
      return openCursorInternal(this, this.#objectStore, this.#tx, this.#lookupItems(), range, direction, false);
    }
  }

  // --- IDBObjectStore ---
  class IDBObjectStore {
    #name;
    #tx;
    constructor(name, tx) {
      this.#name = name;
      this.#tx = tx;
    }
    get _data() { return this.#tx._dbData.stores.get(this.#name); }
    get name() { return this.#name; }
    get keyPath() {
      const kp = this._data.keyPath;
      return Array.isArray(kp) ? kp.slice() : kp;
    }
    get autoIncrement() { return this._data.autoIncrement; }
    get indexNames() { return new DOMStringList(this._data.indexes.keys()); }
    get transaction() { return this.#tx; }

    #write(value, key, noOverwrite) {
      this.#tx._assertWritable();
      const store = this._data;
      const hasInline = store.keyPath !== null;
      if (hasInline && key !== undefined) {
        throw makeDOMException('Cannot provide explicit key for store with keyPath.', 'DataError');
      }
      if (!hasInline && !store.autoIncrement && key === undefined) {
        throw makeDOMException('Key is required for out-of-line key store without autoIncrement.', 'DataError');
      }
      const clonedVal = cloneData(value);
      let validatedExplicit = undefined;
      if (key !== undefined) validatedExplicit = validateKey(key);

      return this.#tx._enqueue(this, () => {
        let finalKey;
        if (hasInline) {
          const ex = tryExtractKey(clonedVal, store.keyPath);
          if (ex.ok) {
            finalKey = ex.key;
            if (store.autoIncrement && typeof finalKey === 'number' && Number.isFinite(finalKey) && finalKey >= store.nextKey) {
              store.nextKey = Math.floor(finalKey) + 1;
            }
          } else if (store.autoIncrement) {
            finalKey = store.nextKey++;
            injectKey(clonedVal, store.keyPath, finalKey);
          } else {
            throw makeDOMException('Could not evaluate key from keyPath.', 'DataError');
          }
        } else if (validatedExplicit !== undefined) {
          finalKey = validatedExplicit;
          if (store.autoIncrement && typeof finalKey === 'number' && Number.isFinite(finalKey) && finalKey >= store.nextKey) {
            store.nextKey = Math.floor(finalKey) + 1;
          }
        } else {
          finalKey = store.nextKey++;
        }

        const pos = binarySearchRecord(store.records, finalKey);
        if (pos.found && noOverwrite) {
          throw makeDOMException('Key already exists in the object store.', 'ConstraintError');
        }
        validateAndInsertIndexes(store, finalKey, clonedVal);
        if (pos.found) {
          store.records[pos.index] = { key: cloneKey(finalKey), value: clonedVal };
        } else {
          store.records.splice(pos.index, 0, { key: cloneKey(finalKey), value: clonedVal });
        }
        return cloneKey(finalKey);
      });
    }

    add(value, key) { return this.#write(value, key, true); }
    put(value, key) { return this.#write(value, key, false); }

    get(query) {
      this.#tx._assertActive();
      const range = normalizeRange(query);
      if (!range) throw makeDOMException('A query key or IDBKeyRange is required.', 'DataError');
      return this.#tx._enqueue(this, () => {
        const rec = this._data.records.find((r) => range.includes(r.key));
        return rec ? cloneData(rec.value) : undefined;
      });
    }

    getKey(query) {
      this.#tx._assertActive();
      const range = normalizeRange(query);
      if (!range) throw makeDOMException('A query key or IDBKeyRange is required.', 'DataError');
      return this.#tx._enqueue(this, () => {
        const rec = this._data.records.find((r) => range.includes(r.key));
        return rec ? cloneKey(rec.key) : undefined;
      });
    }

    getAll(query, count) {
      this.#tx._assertActive();
      const range = normalizeRange(query);
      const limit = count !== undefined ? (Number(count) >>> 0) : Infinity;
      return this.#tx._enqueue(this, () => {
        const out = [];
        for (const r of this._data.records) {
          if (range && !range.includes(r.key)) continue;
          out.push(cloneData(r.value));
          if (out.length >= limit) break;
        }
        return out;
      });
    }

    getAllKeys(query, count) {
      this.#tx._assertActive();
      const range = normalizeRange(query);
      const limit = count !== undefined ? (Number(count) >>> 0) : Infinity;
      return this.#tx._enqueue(this, () => {
        const out = [];
        for (const r of this._data.records) {
          if (range && !range.includes(r.key)) continue;
          out.push(cloneKey(r.key));
          if (out.length >= limit) break;
        }
        return out;
      });
    }

    delete(query) {
      this.#tx._assertWritable();
      const range = normalizeRange(query);
      if (!range) throw makeDOMException('A query key or IDBKeyRange is required.', 'DataError');
      return this.#tx._enqueue(this, () => {
        const store = this._data;
        for (let i = store.records.length - 1; i >= 0; i--) {
          if (range.includes(store.records[i].key)) {
            const pk = store.records[i].key;
            store.records.splice(i, 1);
            for (const idx of store.indexes.values()) {
              removeIndexEntriesForPrimary(idx, pk);
            }
          }
        }
        return undefined;
      });
    }

    clear() {
      this.#tx._assertWritable();
      return this.#tx._enqueue(this, () => {
        const store = this._data;
        store.records.length = 0;
        for (const idx of store.indexes.values()) idx.entries.length = 0;
        return undefined;
      });
    }

    count(query) {
      this.#tx._assertActive();
      const range = normalizeRange(query);
      return this.#tx._enqueue(this, () => {
        if (!range) return this._data.records.length;
        let c = 0;
        for (const r of this._data.records) if (range.includes(r.key)) c++;
        return c;
      });
    }

    #cursorItems() {
      return this._data.records.map((r) => ({ key: r.key, primaryKey: r.key, value: r.value }));
    }

    openCursor(query, direction) {
      this.#tx._assertActive();
      const range = normalizeRange(query);
      return openCursorInternal(this, this, this.#tx, this.#cursorItems(), range, direction, true);
    }

    openKeyCursor(query, direction) {
      this.#tx._assertActive();
      const range = normalizeRange(query);
      return openCursorInternal(this, this, this.#tx, this.#cursorItems(), range, direction, false);
    }

    createIndex(name, keyPath, options = {}) {
      if (this.#tx.mode !== 'versionchange') {
        throw makeDOMException('createIndex can only be called during a versionchange transaction.', 'InvalidStateError');
      }
      this.#tx._assertActive();
      const idxName = String(name);
      const store = this._data;
      if (store.indexes.has(idxName)) {
        throw makeDOMException(`Index '${idxName}' already exists.`, 'ConstraintError');
      }
      if (!isValidKeyPath(keyPath)) {
        throw makeDOMException('Invalid keyPath.', 'SyntaxError');
      }
      const unique = Boolean(options && options.unique);
      const multiEntry = Boolean(options && options.multiEntry);
      if (multiEntry && Array.isArray(keyPath)) {
        throw makeDOMException('multiEntry cannot be true with array keyPath.', 'InvalidAccessError');
      }
      const idxData = {
        name: idxName,
        keyPath: Array.isArray(keyPath) ? keyPath.slice() : String(keyPath),
        unique,
        multiEntry,
        entries: [],
      };
      // Backfill existing records atomically.
      for (const rec of store.records) {
        const keys = extractIndexKeys(rec.value, idxData);
        if (unique) {
          for (const k of keys) {
            if (idxData.entries.some((e) => compareValidKeys(e.key, k) === 0)) {
              throw makeDOMException(`Existing records violate unique constraint on index '${idxName}'.`, 'ConstraintError');
            }
          }
        }
        for (const k of keys) {
          insertIndexEntrySorted(idxData, { key: cloneKey(k), primaryKey: cloneKey(rec.key) });
        }
      }
      store.indexes.set(idxName, idxData);
      return new IDBIndex(this, idxName, this.#tx);
    }

    deleteIndex(name) {
      if (this.#tx.mode !== 'versionchange') {
        throw makeDOMException('deleteIndex can only be called during a versionchange transaction.', 'InvalidStateError');
      }
      this.#tx._assertActive();
      const idxName = String(name);
      if (!this._data.indexes.has(idxName)) {
        throw makeDOMException(`Index '${idxName}' does not exist.`, 'NotFoundError');
      }
      this._data.indexes.delete(idxName);
    }

    index(name) {
      const idxName = String(name);
      if (!this._data.indexes.has(idxName)) {
        throw makeDOMException(`Index '${idxName}' does not exist.`, 'NotFoundError');
      }
      return new IDBIndex(this, idxName, this.#tx);
    }
  }

  // --- IDBTransaction ---
  class IDBTransaction extends BaseEventTarget {
    #db;
    #dbData;
    #mode;
    #storeNames;
    #active = true;
    #finished = false;
    #aborted = false;
    #error = null;
    #queue = [];
    #draining = false;
    #commitScheduled = false;
    #snapshot;
    #onFinishedCallback;

    constructor(db, dbData, storeNames, mode, onFinishedCallback = null) {
      super();
      this.#db = db;
      this.#dbData = dbData;
      this.#mode = mode;
      this.#storeNames = Array.from(storeNames);
      this.#snapshot = mode === 'readonly' ? null : snapshotDb(dbData);
      this.#onFinishedCallback = onFinishedCallback;
      this.oncomplete = null;
      this.onabort = null;
      this.onerror = null;
      this.#scheduleAutoCommit();
    }

    get _dbData() { return this.#dbData; }
    get db() { return this.#db; }
    get mode() { return this.#mode; }
    get durability() { return 'default'; }
    get objectStoreNames() {
      const names = this.#mode === 'versionchange'
        ? Array.from(this.#dbData.stores.keys())
        : this.#storeNames;
      return new DOMStringList(names);
    }
    get error() { return this.#error; }

    _assertActive() {
      if (!this.#active || this.#finished) {
        throw makeDOMException('The transaction is not active.', 'TransactionInactiveError');
      }
    }

    _assertWritable() {
      this._assertActive();
      if (this.#mode === 'readonly') {
        throw makeDOMException('The transaction is read-only.', 'ReadOnlyError');
      }
    }

    _makeRequest(source) {
      const req = new IDBRequest();
      const s = reqState.get(req);
      s.source = source;
      s.transaction = this;
      return req;
    }

    _enqueue(source, fn) {
      const req = this._makeRequest(source);
      this._queueOp(fn, req);
      return req;
    }

    _queueOp(fn, req) {
      this.#queue.push({ fn, req });
      if (!this.#draining) {
        this.#draining = true;
        Promise.resolve().then(() => this.#drain());
      }
    }

    #scheduleAutoCommit() {
      if (this.#commitScheduled || this.#finished) return;
      this.#commitScheduled = true;
      Promise.resolve().then(() => {
        this.#commitScheduled = false;
        if (!this.#finished && this.#queue.length === 0 && !this.#draining) {
          this.#finish(false);
        }
      });
    }

    #drain() {
      if (this.#finished || this.#aborted) {
        this.#queue.length = 0;
        this.#draining = false;
        return;
      }
      const item = this.#queue.shift();
      if (!item) {
        this.#draining = false;
        this.#scheduleAutoCommit();
        return;
      }
      const { fn, req } = item;
      const rs = reqState.get(req);
      this.#active = true;
      try {
        const result = fn();
        rs.result = result;
        rs.error = null;
        rs.readyState = 'done';
        fireIDBEvent(req, 'onsuccess', new BaseEvent('success'));
      } catch (err) {
        rs.result = undefined;
        rs.error = err;
        rs.readyState = 'done';
        const ev = new BaseEvent('error', { bubbles: true, cancelable: true });
        fireIDBEvent(req, 'onerror', ev);
        if (!ev.defaultPrevented && !this.#aborted && !this.#finished) {
          this.#error = err;
          this.abort();
          this.#draining = false;
          return;
        }
      }
      Promise.resolve().then(() => this.#drain());
    }

    objectStore(name) {
      const sName = String(name);
      if (this.#finished) {
        throw makeDOMException('The transaction has finished.', 'InvalidStateError');
      }
      if (this.#mode === 'versionchange') {
        if (!this.#dbData.stores.has(sName)) {
          throw makeDOMException(`Object store '${sName}' not found.`, 'NotFoundError');
        }
      } else if (!this.#storeNames.includes(sName) || !this.#dbData.stores.has(sName)) {
        throw makeDOMException(`Object store '${sName}' not found in transaction.`, 'NotFoundError');
      }
      return new IDBObjectStore(sName, this);
    }

    commit() {
      if (!this.#active || this.#finished) {
        throw makeDOMException('The transaction is not active.', 'InvalidStateError');
      }
      this.#active = false;
      if (this.#queue.length === 0 && !this.#draining) {
        this.#finish(false);
      }
    }

    abort() {
      if (this.#finished || this.#aborted) {
        throw makeDOMException('The transaction has already finished.', 'InvalidStateError');
      }
      this.#aborted = true;
      this.#active = false;
      this.#queue.length = 0;
      if (!this.#error) {
        this.#error = makeDOMException('The transaction was aborted.', 'AbortError');
      }
      if (this.#snapshot) {
        this.#dbData.version = this.#snapshot.version;
        this.#dbData.stores = this.#snapshot.stores;
      }
      this.#finish(true);
    }

    #finish(aborted) {
      if (this.#finished) return;
      this.#finished = true;
      this.#active = false;
      this.#draining = false;
      if (aborted) {
        fireIDBEvent(this, 'onabort', new BaseEvent('abort', { bubbles: true }));
      } else {
        fireIDBEvent(this, 'oncomplete', new BaseEvent('complete'));
      }
      if (this.#onFinishedCallback) {
        const cb = this.#onFinishedCallback;
        this.#onFinishedCallback = null;
        cb(aborted, this.#error);
      }
    }
  }

  // --- IDBDatabase ---
  class IDBDatabase extends BaseEventTarget {
    #dbData;
    #closed = false;
    #upgradeTx = null;

    constructor(dbData) {
      super();
      this.#dbData = dbData;
      this.onabort = null;
      this.onclose = null;
      this.onerror = null;
      this.onversionchange = null;
    }

    _setUpgradeTx(tx) { this.#upgradeTx = tx; }

    get name() { return this.#dbData.name; }
    get version() { return this.#dbData.version; }
    get objectStoreNames() { return new DOMStringList(this.#dbData.stores.keys()); }

    createObjectStore(name, options = {}) {
      if (!this.#upgradeTx) {
        throw makeDOMException('createObjectStore can only be called during a versionchange transaction.', 'InvalidStateError');
      }
      this.#upgradeTx._assertActive();
      const sName = String(name);
      if (this.#dbData.stores.has(sName)) {
        throw makeDOMException(`Object store '${sName}' already exists.`, 'ConstraintError');
      }
      const keyPath = options && options.keyPath !== undefined ? options.keyPath : null;
      if (!isValidKeyPath(keyPath)) {
        throw makeDOMException('Invalid keyPath.', 'SyntaxError');
      }
      const autoIncrement = Boolean(options && options.autoIncrement);
      if (autoIncrement && (keyPath === '' || Array.isArray(keyPath))) {
        throw makeDOMException('autoIncrement cannot be used with empty or array keyPath.', 'InvalidAccessError');
      }
      this.#dbData.stores.set(sName, {
        name: sName,
        keyPath: Array.isArray(keyPath) ? keyPath.slice() : keyPath,
        autoIncrement,
        nextKey: 1,
        records: [],
        indexes: new Map(),
      });
      return new IDBObjectStore(sName, this.#upgradeTx);
    }

    deleteObjectStore(name) {
      if (!this.#upgradeTx) {
        throw makeDOMException('deleteObjectStore can only be called during a versionchange transaction.', 'InvalidStateError');
      }
      this.#upgradeTx._assertActive();
      const sName = String(name);
      if (!this.#dbData.stores.has(sName)) {
        throw makeDOMException(`Object store '${sName}' does not exist.`, 'NotFoundError');
      }
      this.#dbData.stores.delete(sName);
    }

    transaction(storeNames, mode = 'readonly') {
      if (this.#closed) {
        throw makeDOMException('The database connection is closed.', 'InvalidStateError');
      }
      if (this.#upgradeTx) {
        throw makeDOMException('A versionchange transaction is running.', 'InvalidStateError');
      }
      const m = String(mode);
      if (m !== 'readonly' && m !== 'readwrite') {
        throw new TypeError(`Invalid transaction mode: '${m}'.`);
      }
      const names = Array.isArray(storeNames) || (storeNames && typeof storeNames[Symbol.iterator] === 'function' && typeof storeNames !== 'string')
        ? Array.from(storeNames).map(String)
        : [String(storeNames)];
      if (names.length === 0) {
        throw makeDOMException('The storeNames parameter was empty.', 'InvalidAccessError');
      }
      const uniqueNames = Array.from(new Set(names));
      for (const n of uniqueNames) {
        if (!this.#dbData.stores.has(n)) {
          throw makeDOMException(`Object store '${n}' not found.`, 'NotFoundError');
        }
      }
      return new IDBTransaction(this, this.#dbData, uniqueNames, m);
    }

    close() {
      this.#closed = true;
    }
  }

  // --- IDBFactory ---
  class IDBFactory {
    open(name, version) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'open' on 'IDBFactory': 1 argument required.");
      }
      const dbName = String(name);
      let requestedVersion = undefined;
      if (version !== undefined) {
        const v = Number(version);
        if (!Number.isFinite(v) || v < 1 || !Number.isInteger(v)) {
          throw new TypeError("Failed to execute 'open' on 'IDBFactory': Value is outside the valid version range.");
        }
        requestedVersion = v;
      }

      const req = new IDBOpenDBRequest();
      const rs = reqState.get(req);

      Promise.resolve().then(() => {
        let dbData = databases.get(dbName);
        const existed = Boolean(dbData);
        const oldVersion = existed ? dbData.version : 0;
        const targetVersion = requestedVersion !== undefined ? requestedVersion : (existed ? dbData.version : 1);

        if (existed && targetVersion < oldVersion) {
          rs.error = makeDOMException(
            `The requested version (${targetVersion}) is less than the existing version (${oldVersion}).`,
            'VersionError'
          );
          rs.readyState = 'done';
          fireIDBEvent(req, 'onerror', new BaseEvent('error', { bubbles: true, cancelable: true }));
          return;
        }

        if (!existed) {
          dbData = { name: dbName, version: 0, stores: new Map() };
          databases.set(dbName, dbData);
        }

        const db = new IDBDatabase(dbData);

        if (targetVersion > oldVersion) {
          dbData.version = targetVersion;
          const upgradeTx = new IDBTransaction(db, dbData, Array.from(dbData.stores.keys()), 'versionchange', (aborted, err) => {
            db._setUpgradeTx(null);
            rs.transaction = null;
            if (aborted) {
              if (!existed) databases.delete(dbName);
              rs.result = undefined;
              rs.error = err || makeDOMException('The upgrade transaction was aborted.', 'AbortError');
              rs.readyState = 'done';
              fireIDBEvent(req, 'onerror', new BaseEvent('error', { bubbles: true, cancelable: true }));
            } else {
              rs.result = db;
              rs.error = null;
              rs.readyState = 'done';
              fireIDBEvent(req, 'onsuccess', new BaseEvent('success'));
            }
          });
          db._setUpgradeTx(upgradeTx);
          rs.result = db;
          rs.transaction = upgradeTx;
          rs.readyState = 'done';
          fireIDBEvent(req, 'onupgradeneeded', new IDBVersionChangeEvent('upgradeneeded', {
            oldVersion,
            newVersion: targetVersion,
          }));
        } else {
          rs.result = db;
          rs.error = null;
          rs.readyState = 'done';
          fireIDBEvent(req, 'onsuccess', new BaseEvent('success'));
        }
      });

      return req;
    }

    deleteDatabase(name) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'deleteDatabase' on 'IDBFactory': 1 argument required.");
      }
      const dbName = String(name);
      const req = new IDBOpenDBRequest();
      const rs = reqState.get(req);
      Promise.resolve().then(() => {
        const existing = databases.get(dbName);
        const oldVersion = existing ? existing.version : 0;
        databases.delete(dbName);
        rs.result = undefined;
        rs.readyState = 'done';
        fireIDBEvent(req, 'onsuccess', new IDBVersionChangeEvent('success', {
          oldVersion,
          newVersion: null,
        }));
      });
      return req;
    }

    databases() {
      const list = Array.from(databases.values()).map((d) => ({ name: d.name, version: d.version }));
      return Promise.resolve(list);
    }

    cmp(first, second) {
      if (arguments.length < 2) {
        throw new TypeError("Failed to execute 'cmp' on 'IDBFactory': 2 arguments required.");
      }
      return compareKeys(first, second);
    }
  }

  defineClass('DOMStringList', DOMStringList);
  defineClass('IDBKeyRange', IDBKeyRange);
  defineClass('IDBVersionChangeEvent', IDBVersionChangeEvent);
  defineClass('IDBRequest', IDBRequest);
  defineClass('IDBOpenDBRequest', IDBOpenDBRequest);
  defineClass('IDBCursor', IDBCursor);
  defineClass('IDBCursorWithValue', IDBCursorWithValue);
  defineClass('IDBIndex', IDBIndex);
  defineClass('IDBObjectStore', IDBObjectStore);
  defineClass('IDBTransaction', IDBTransaction);
  defineClass('IDBDatabase', IDBDatabase);
  defineClass('IDBFactory', IDBFactory);

  Object.defineProperty(globalThis, 'indexedDB', {
    value: new IDBFactory(),
    writable: true,
    configurable: true,
    enumerable: true,
  });
})();
