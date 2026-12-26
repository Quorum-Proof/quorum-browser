(() => {
  const win = globalThis;
  if (!('window' in win)) {
    Object.defineProperty(win, 'window', {
      value: win,
      writable: true,
      enumerable: true,
      configurable: true,
    });
  }

  const nodes = new Map();
  const nodeIds = new WeakMap();
  const classes = Object.create(null);
  const svgClasses = Object.create(null);
  const hooks = { dispatch: Object.create(null) };
  const trustedToken = Symbol('anvil.trusted');
  const internalToken = Symbol('anvil.internal');

  function define(name, cls) {
    if (
      cls &&
      cls.prototype &&
      !Object.prototype.hasOwnProperty.call(cls.prototype, Symbol.toStringTag)
    ) {
      Object.defineProperty(cls.prototype, Symbol.toStringTag, {
        value: name,
        writable: false,
        enumerable: false,
        configurable: true,
      });
    }
    Object.defineProperty(win, name, {
      value: cls,
      writable: true,
      enumerable: false,
      configurable: true,
    });
    return cls;
  }

  function register(nodeId, obj) {
    nodes.set(nodeId, obj);
    nodeIds.set(obj, nodeId);
    return obj;
  }

  function unregister(nodeId) {
    const obj = nodes.get(nodeId);
    if (obj !== undefined) {
      nodes.delete(nodeId);
      nodeIds.delete(obj);
    }
  }

  function id(obj) {
    if (obj === null || typeof obj !== 'object') return null;
    const v = nodeIds.get(obj);
    return v === undefined ? null : v;
  }

  function wrap(nodeId) {
    if (
      nodeId === null ||
      nodeId === undefined ||
      typeof nodeId !== 'number' ||
      !Number.isFinite(nodeId) ||
      nodeId < 0
    ) {
      return null;
    }
    const existing = nodes.get(nodeId);
    if (existing !== undefined) return existing;
    if (typeof internal.createWrapper === 'function') {
      return internal.createWrapper(nodeId);
    }
    return null;
  }

  function now() {
    if (typeof __anvil !== 'undefined' && typeof __anvil.now === 'function') {
      return __anvil.now();
    }
    if (typeof performance !== 'undefined' && typeof performance.now === 'function') {
      return performance.now();
    }
    return Date.now();
  }

  function logFallback(level, msg) {
    if (typeof console !== 'undefined' && typeof console[level] === 'function') {
      console[level](msg);
      return;
    }
    if (typeof __anvil !== 'undefined' && typeof __anvil.console === 'function') {
      __anvil.console(level, String(msg));
    }
  }

  let reportingError = false;
  function reportError(err) {
    if (reportingError) {
      logFallback('error', err);
      return;
    }
    reportingError = true;
    try {
      let prevented = false;
      if (typeof win.ErrorEvent === 'function' && typeof win.dispatchEvent === 'function') {
        const message =
          err && typeof err === 'object' && 'message' in err
            ? String(err.message)
            : String(err);
        const ev = new win.ErrorEvent('error', {
          message,
          filename: (err && err.fileName) || '',
          lineno: (err && err.lineNumber) || 0,
          colno: (err && err.columnNumber) || 0,
          error: err,
          cancelable: true,
          bubbles: false,
        });
        win.dispatchEvent(ev);
        prevented = ev.defaultPrevented;
      }
      if (!prevented) {
        logFallback('error', err);
      }
    } finally {
      reportingError = false;
    }
  }

  // Standard DOMException legacy codes
  const DOM_EXCEPTION_CODES = Object.freeze({
    IndexSizeError: 1,
    DOMStringSizeError: 2,
    HierarchyRequestError: 3,
    WrongDocumentError: 4,
    InvalidCharacterError: 5,
    NoDataAllowedError: 6,
    NoModificationAllowedError: 7,
    NotFoundError: 8,
    NotSupportedError: 9,
    InUseAttributeError: 10,
    InvalidStateError: 11,
    SyntaxError: 12,
    InvalidModificationError: 13,
    NamespaceError: 14,
    InvalidAccessError: 15,
    ValidationError: 16,
    TypeMismatchError: 17,
    SecurityError: 18,
    NetworkError: 19,
    AbortError: 20,
    URLMismatchError: 21,
    QuotaExceededError: 22,
    TimeoutError: 23,
    InvalidNodeTypeError: 24,
    DataCloneError: 25,
  });

  const DOM_EXCEPTION_CONSTANTS = Object.freeze({
    INDEX_SIZE_ERR: 1,
    DOMSTRING_SIZE_ERR: 2,
    HIERARCHY_REQUEST_ERR: 3,
    WRONG_DOCUMENT_ERR: 4,
    INVALID_CHARACTER_ERR: 5,
    NO_DATA_ALLOWED_ERR: 6,
    NO_MODIFICATION_ALLOWED_ERR: 7,
    NOT_FOUND_ERR: 8,
    NOT_SUPPORTED_ERR: 9,
    INUSE_ATTRIBUTE_ERR: 10,
    INVALID_STATE_ERR: 11,
    SYNTAX_ERR: 12,
    INVALID_MODIFICATION_ERR: 13,
    NAMESPACE_ERR: 14,
    INVALID_ACCESS_ERR: 15,
    VALIDATION_ERR: 16,
    TYPE_MISMATCH_ERR: 17,
    SECURITY_ERR: 18,
    NETWORK_ERR: 19,
    ABORT_ERR: 20,
    URL_MISMATCH_ERR: 21,
    QUOTA_EXCEEDED_ERR: 22,
    TIMEOUT_ERR: 23,
    INVALID_NODE_TYPE_ERR: 24,
    DATA_CLONE_ERR: 25,
  });

  const exState = new WeakMap();
  function exceptionState(receiver) {
    const state = exState.get(receiver);
    if (!state) throw new TypeError('Illegal invocation of DOMException getter');
    return state;
  }

  class DOMException extends Error {
    constructor(message = '', name = 'Error') {
      const msg = message === undefined ? '' : String(message);
      const nm = name === undefined ? 'Error' : String(name);
      super();
      const code = Object.prototype.hasOwnProperty.call(DOM_EXCEPTION_CODES, nm)
        ? DOM_EXCEPTION_CODES[nm]
        : 0;
      exState.set(this, { name: nm, message: msg, code });
    }
    get name() { return exceptionState(this).name; }
    get message() { return exceptionState(this).message; }
    get code() { return exceptionState(this).code; }
  }
  for (const key of ['name', 'message', 'code']) {
    Object.defineProperty(DOMException.prototype, key, {enumerable: true});
  }

  for (const [k, v] of Object.entries(DOM_EXCEPTION_CONSTANTS)) {
    const desc = { value: v, writable: false, enumerable: true, configurable: false };
    Object.defineProperty(DOMException, k, desc);
    Object.defineProperty(DOMException.prototype, k, desc);
  }

  define('DOMException', DOMException);

  const internal = {
    nodes,
    classes,
    svgClasses,
    hooks,
    trustedToken,
    internalToken,
    DOMException,
    wrap,
    id,
    register,
    unregister,
    define,
    now,
    reportError,
    createWrapper: null,
    styleFor: null,
    getEventParent: null,
    getShadowInfo: null,
    handleActivation: null,
    setDocumentReadyState: null,
    markResourceLoaded: null,
    lastFocused: null,
    currentScript: null,
    customElements: null,
  };

  Object.defineProperty(win, '__anvil_i', {
    value: internal,
    writable: false,
    enumerable: false,
    configurable: true,
  });

  Object.defineProperty(win, '__anvil_dispatch', {
    value: function __anvil_dispatch(kind, ...args) {
      const fn = hooks.dispatch[kind];
      if (typeof fn !== 'function') {
        logFallback('error', `Unhandled __anvil_dispatch kind: ${String(kind)}`);
        return undefined;
      }
      return fn(...args);
    },
    writable: true,
    enumerable: false,
    configurable: true,
  });

  Object.defineProperty(win, 'reportError', {
    value: reportError,
    writable: true,
    enumerable: false,
    configurable: true,
  });
})();
