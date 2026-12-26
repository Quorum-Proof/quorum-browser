(() => {
  const win = globalThis;
  const I = win.__anvil_i;
  const { define, reportError, DOMException, trustedToken, internalToken } = I;

  const eventState = new WeakMap();
  const listenerMap = new WeakMap();
  const handlerStore = new WeakMap();
  const EXPLICIT_NULL = Symbol('anvil.handler.null');

  function getEvState(ev) {
    const s = eventState.get(ev);
    if (!s) throw new TypeError('Illegal invocation');
    return s;
  }

  function isClosedShadowRoot(node) {
    return typeof I.getShadowInfo === 'function' && I.getShadowInfo(node)?.mode === 'closed';
  }

  function getShadowHost(node) {
    return typeof I.getShadowInfo === 'function' ? I.getShadowInfo(node)?.host || null : null;
  }

  function getRootForNode(node) {
    if (!node || typeof node !== 'object') return null;
    if (typeof node.getRootNode === 'function') return node.getRootNode();
    return null;
  }

  function isShadowIncludingInclusiveAncestor(a, b) {
    if (a === b) return true;
    let cur = b;
    let guard = 0;
    while (cur && guard++ < 10000) {
      if (cur === a) return true;
      const host = getShadowHost(cur);
      if (host) {
        cur = host;
      } else if (cur.parentNode) {
        cur = cur.parentNode;
      } else {
        break;
      }
    }
    return false;
  }

  function retarget(a, b) {
    if (!a || typeof a !== 'object') return a;
    let cur = a;
    let guard = 0;
    while (guard++ < 10000) {
      const root = getRootForNode(cur);
      const host = root ? getShadowHost(root) : null;
      if (!host) return cur;
      if (b && isShadowIncludingInclusiveAncestor(root, b)) return cur;
      cur = host;
    }
    return cur;
  }

  class Event {
    constructor(type, init = {}) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to construct 'Event': 1 argument required, but only 0 present.");
      }
      const d = init && typeof init === 'object' ? init : {};
      const trusted = d[trustedToken] === true;
      eventState.set(this, {
        type: String(type),
        bubbles: Boolean(d.bubbles),
        cancelable: Boolean(d.cancelable),
        composed: Boolean(d.composed),
        isTrusted: trusted,
        timeStamp: I.now(),
        target: null,
        currentTarget: null,
        eventPhase: 0,
        stopProp: false,
        stopImm: false,
        canceled: false,
        inPassive: false,
        dispatching: false,
        path: [],
        relatedTarget: null,
        currentPathIndex: -1,
      });
    }

    get type() { return getEvState(this).type; }
    get target() { return getEvState(this).target; }
    get srcElement() { return getEvState(this).target; }
    get currentTarget() { return getEvState(this).currentTarget; }
    get eventPhase() { return getEvState(this).eventPhase; }
    get bubbles() { return getEvState(this).bubbles; }
    get cancelable() { return getEvState(this).cancelable; }
    get defaultPrevented() { return getEvState(this).canceled; }
    get composed() { return getEvState(this).composed; }
    get isTrusted() { return getEvState(this).isTrusted; }
    get timeStamp() { return getEvState(this).timeStamp; }

    get cancelBubble() { return getEvState(this).stopProp; }
    set cancelBubble(v) { if (v) getEvState(this).stopProp = true; }

    get returnValue() { return !getEvState(this).canceled; }
    set returnValue(v) { if (!v) this.preventDefault(); }

    stopPropagation() {
      getEvState(this).stopProp = true;
    }

    stopImmediatePropagation() {
      const s = getEvState(this);
      s.stopProp = true;
      s.stopImm = true;
    }

    preventDefault() {
      const s = getEvState(this);
      if (s.cancelable && !s.inPassive) {
        s.canceled = true;
      }
    }

    composedPath() {
      const s = getEvState(this);
      const path = s.path;
      if (!path || path.length === 0) return [];
      const curIdx = s.currentPathIndex;
      if (curIdx < 0 || curIdx >= path.length) return [];
      const curEntry = path[curIdx];
      const curTarget = curEntry.item;
      const out = [curTarget];
      let currentHiddenLevel = 0;
      let maxHiddenLevel = curEntry.rootOfClosedTree ? 1 : 0;

      // Walk towards original target (indices down to 0)
      for (let i = curIdx - 1; i >= 0; i--) {
        const entry = path[i];
        if (entry.rootOfClosedTree) currentHiddenLevel++;
        if (currentHiddenLevel <= maxHiddenLevel) {
          out.unshift(entry.item);
        }
        if (entry.slotInClosedTree) {
          currentHiddenLevel--;
          if (currentHiddenLevel < maxHiddenLevel) {
            maxHiddenLevel = currentHiddenLevel;
          }
        }
      }

      // Walk towards root/window (indices up to path.length - 1)
      currentHiddenLevel = 0;
      maxHiddenLevel = curEntry.rootOfClosedTree ? 1 : 0;
      for (let i = curIdx + 1; i < path.length; i++) {
        const entry = path[i];
        if (entry.slotInClosedTree) currentHiddenLevel++;
        if (currentHiddenLevel <= maxHiddenLevel) {
          out.push(entry.item);
        }
        if (entry.rootOfClosedTree) {
          currentHiddenLevel--;
          if (currentHiddenLevel < maxHiddenLevel) {
            maxHiddenLevel = currentHiddenLevel;
          }
        }
      }
      return out;
    }

    initEvent(type, bubbles = false, cancelable = false) {
      const s = getEvState(this);
      if (s.dispatching) return;
      s.type = String(type);
      s.bubbles = Boolean(bubbles);
      s.cancelable = Boolean(cancelable);
      s.stopProp = false;
      s.stopImm = false;
      s.canceled = false;
      s.target = null;
      s.isTrusted = false;
    }
  }

  for (const [k, v] of [
    ['NONE', 0],
    ['CAPTURING_PHASE', 1],
    ['AT_TARGET', 2],
    ['BUBBLING_PHASE', 3],
  ]) {
    const desc = { value: v, writable: false, enumerable: true, configurable: false };
    Object.defineProperty(Event, k, desc);
    Object.defineProperty(Event.prototype, k, desc);
  }
  define('Event', Event);

  // Subclasses
  const subState = new WeakMap();
  function getSub(ev) {
    const s = subState.get(ev);
    if (!s) throw new TypeError('Illegal invocation');
    return s;
  }

  class CustomEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      subState.set(this, { detail: init && 'detail' in init ? init.detail : null });
    }
    get detail() { return getSub(this).detail; }
    initCustomEvent(type, bubbles = false, cancelable = false, detail = null) {
      this.initEvent(type, bubbles, cancelable);
      getSub(this).detail = detail;
    }
  }
  define('CustomEvent', CustomEvent);

  class UIEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      subState.set(this, {
        view: d.view ?? null,
        detail: d.detail !== undefined ? Number(d.detail) || 0 : 0,
        which: d.which !== undefined ? Number(d.which) || 0 : 0,
      });
    }
    get view() { return getSub(this).view; }
    get detail() { return getSub(this).detail; }
    get which() { return getSub(this).which; }
    initUIEvent(type, bubbles = false, cancelable = false, view = null, detail = 0) {
      this.initEvent(type, bubbles, cancelable);
      const s = getSub(this);
      s.view = view;
      s.detail = Number(detail) || 0;
    }
  }
  define('UIEvent', UIEvent);

  function checkModifier(s, key) {
    switch (key) {
      case 'Alt': return Boolean(s.altKey);
      case 'Control': return Boolean(s.ctrlKey);
      case 'Meta': return Boolean(s.metaKey);
      case 'Shift': return Boolean(s.shiftKey);
      case 'AltGraph': return Boolean(s.modifierAltGraph);
      case 'CapsLock': return Boolean(s.modifierCapsLock);
      case 'NumLock': return Boolean(s.modifierNumLock);
      case 'ScrollLock': return Boolean(s.modifierScrollLock);
      default: return false;
    }
  }

  class MouseEvent extends UIEvent {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      const s = getSub(this);
      const clientX = Number(d.clientX) || 0;
      const clientY = Number(d.clientY) || 0;
      const scroll =
        typeof __anvil !== 'undefined' && typeof __anvil.scroll === 'function'
          ? __anvil.scroll() || { x: 0, y: 0 }
          : { x: 0, y: 0 };
      Object.assign(s, {
        screenX: Number(d.screenX) || 0,
        screenY: Number(d.screenY) || 0,
        clientX,
        clientY,
        pageX: d.pageX !== undefined ? Number(d.pageX) || 0 : clientX + (scroll.x || 0),
        pageY: d.pageY !== undefined ? Number(d.pageY) || 0 : clientY + (scroll.y || 0),
        offsetX: d.offsetX !== undefined ? Number(d.offsetX) || 0 : clientX,
        offsetY: d.offsetY !== undefined ? Number(d.offsetY) || 0 : clientY,
        movementX: Number(d.movementX) || 0,
        movementY: Number(d.movementY) || 0,
        ctrlKey: Boolean(d.ctrlKey),
        shiftKey: Boolean(d.shiftKey),
        altKey: Boolean(d.altKey),
        metaKey: Boolean(d.metaKey),
        button: Number(d.button) || 0,
        buttons: Number(d.buttons) || 0,
        relatedTarget: d.relatedTarget ?? null,
        modifierAltGraph: Boolean(d.modifierAltGraph),
        modifierCapsLock: Boolean(d.modifierCapsLock),
        modifierNumLock: Boolean(d.modifierNumLock),
        modifierScrollLock: Boolean(d.modifierScrollLock),
      });
      if (d.which === undefined) {
        s.which = s.button + 1;
      }
      getEvState(this).relatedTarget = s.relatedTarget;
    }
    get screenX() { return getSub(this).screenX; }
    get screenY() { return getSub(this).screenY; }
    get clientX() { return getSub(this).clientX; }
    get clientY() { return getSub(this).clientY; }
    get x() { return getSub(this).clientX; }
    get y() { return getSub(this).clientY; }
    get pageX() { return getSub(this).pageX; }
    get pageY() { return getSub(this).pageY; }
    get offsetX() { return getSub(this).offsetX; }
    get offsetY() { return getSub(this).offsetY; }
    get movementX() { return getSub(this).movementX; }
    get movementY() { return getSub(this).movementY; }
    get ctrlKey() { return getSub(this).ctrlKey; }
    get shiftKey() { return getSub(this).shiftKey; }
    get altKey() { return getSub(this).altKey; }
    get metaKey() { return getSub(this).metaKey; }
    get button() { return getSub(this).button; }
    get buttons() { return getSub(this).buttons; }
    get relatedTarget() { return getEvState(this).relatedTarget; }
    getModifierState(key) { return checkModifier(getSub(this), String(key)); }
    initMouseEvent(
      type, bubbles = false, cancelable = false, view = null, detail = 0,
      screenX = 0, screenY = 0, clientX = 0, clientY = 0,
      ctrlKey = false, altKey = false, shiftKey = false, metaKey = false,
      button = 0, relatedTarget = null
    ) {
      this.initUIEvent(type, bubbles, cancelable, view, detail);
      const s = getSub(this);
      Object.assign(s, {
        screenX: Number(screenX) || 0,
        screenY: Number(screenY) || 0,
        clientX: Number(clientX) || 0,
        clientY: Number(clientY) || 0,
        ctrlKey: Boolean(ctrlKey),
        altKey: Boolean(altKey),
        shiftKey: Boolean(shiftKey),
        metaKey: Boolean(metaKey),
        button: Number(button) || 0,
        relatedTarget: relatedTarget ?? null,
      });
      getEvState(this).relatedTarget = s.relatedTarget;
    }
  }
  define('MouseEvent', MouseEvent);

  class PointerEvent extends MouseEvent {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      Object.assign(getSub(this), {
        pointerId: Number(d.pointerId) || 0,
        width: d.width !== undefined ? Number(d.width) : 1,
        height: d.height !== undefined ? Number(d.height) : 1,
        pressure: Number(d.pressure) || 0,
        tangentialPressure: Number(d.tangentialPressure) || 0,
        tiltX: Number(d.tiltX) || 0,
        tiltY: Number(d.tiltY) || 0,
        twist: Number(d.twist) || 0,
        pointerType: d.pointerType !== undefined ? String(d.pointerType) : '',
        isPrimary: Boolean(d.isPrimary),
      });
    }
    get pointerId() { return getSub(this).pointerId; }
    get width() { return getSub(this).width; }
    get height() { return getSub(this).height; }
    get pressure() { return getSub(this).pressure; }
    get tangentialPressure() { return getSub(this).tangentialPressure; }
    get tiltX() { return getSub(this).tiltX; }
    get tiltY() { return getSub(this).tiltY; }
    get twist() { return getSub(this).twist; }
    get pointerType() { return getSub(this).pointerType; }
    get isPrimary() { return getSub(this).isPrimary; }
    getCoalescedEvents() { return []; }
    getPredictedEvents() { return []; }
  }
  define('PointerEvent', PointerEvent);

  class WheelEvent extends MouseEvent {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      Object.assign(getSub(this), {
        deltaX: Number(d.deltaX) || 0,
        deltaY: Number(d.deltaY) || 0,
        deltaZ: Number(d.deltaZ) || 0,
        deltaMode: Number(d.deltaMode) || 0,
      });
    }
    get deltaX() { return getSub(this).deltaX; }
    get deltaY() { return getSub(this).deltaY; }
    get deltaZ() { return getSub(this).deltaZ; }
    get deltaMode() { return getSub(this).deltaMode; }
  }
  for (const [k, v] of [['DOM_DELTA_PIXEL', 0], ['DOM_DELTA_LINE', 1], ['DOM_DELTA_PAGE', 2]]) {
    const desc = { value: v, writable: false, enumerable: true, configurable: false };
    Object.defineProperty(WheelEvent, k, desc);
    Object.defineProperty(WheelEvent.prototype, k, desc);
  }
  define('WheelEvent', WheelEvent);

  class DragEvent extends MouseEvent {
    constructor(type, init = {}) {
      super(type, init);
      getSub(this).dataTransfer = (init && init.dataTransfer) ?? null;
    }
    get dataTransfer() { return getSub(this).dataTransfer; }
  }
  define('DragEvent', DragEvent);

  function guessKeyCode(key) {
    if (!key) return 0;
    switch (key) {
      case 'Backspace': return 8;
      case 'Tab': return 9;
      case 'Enter': return 13;
      case 'Shift': return 16;
      case 'Control': return 17;
      case 'Alt': return 18;
      case 'Escape': return 27;
      case ' ': return 32;
      case 'PageUp': return 33;
      case 'PageDown': return 34;
      case 'End': return 35;
      case 'Home': return 36;
      case 'ArrowLeft': return 37;
      case 'ArrowUp': return 38;
      case 'ArrowRight': return 39;
      case 'ArrowDown': return 40;
      case 'Delete': return 46;
      default:
        if (key.length === 1) return key.toUpperCase().charCodeAt(0);
        return 0;
    }
  }

  class KeyboardEvent extends UIEvent {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      const key = d.key !== undefined ? String(d.key) : '';
      const keyCode = d.keyCode !== undefined ? Number(d.keyCode) || 0 : guessKeyCode(key);
      const charCode = d.charCode !== undefined ? Number(d.charCode) || 0 : 0;
      const which = d.which !== undefined ? Number(d.which) || 0 : (keyCode || charCode);
      Object.assign(getSub(this), {
        key,
        code: d.code !== undefined ? String(d.code) : '',
        location: Number(d.location) || 0,
        ctrlKey: Boolean(d.ctrlKey),
        shiftKey: Boolean(d.shiftKey),
        altKey: Boolean(d.altKey),
        metaKey: Boolean(d.metaKey),
        repeat: Boolean(d.repeat),
        isComposing: Boolean(d.isComposing),
        keyCode,
        charCode,
        which,
        modifierAltGraph: Boolean(d.modifierAltGraph),
        modifierCapsLock: Boolean(d.modifierCapsLock),
        modifierNumLock: Boolean(d.modifierNumLock),
        modifierScrollLock: Boolean(d.modifierScrollLock),
      });
    }
    get key() { return getSub(this).key; }
    get code() { return getSub(this).code; }
    get location() { return getSub(this).location; }
    get ctrlKey() { return getSub(this).ctrlKey; }
    get shiftKey() { return getSub(this).shiftKey; }
    get altKey() { return getSub(this).altKey; }
    get metaKey() { return getSub(this).metaKey; }
    get repeat() { return getSub(this).repeat; }
    get isComposing() { return getSub(this).isComposing; }
    get keyCode() { return getSub(this).keyCode; }
    get charCode() { return getSub(this).charCode; }
    getModifierState(key) { return checkModifier(getSub(this), String(key)); }
    initKeyboardEvent(type, bubbles = false, cancelable = false, view = null, key = '', location = 0, ctrlKey = false, altKey = false, shiftKey = false, metaKey = false) {
      this.initUIEvent(type, bubbles, cancelable, view, 0);
      Object.assign(getSub(this), {
        key: String(key),
        location: Number(location) || 0,
        ctrlKey: Boolean(ctrlKey),
        altKey: Boolean(altKey),
        shiftKey: Boolean(shiftKey),
        metaKey: Boolean(metaKey),
      });
    }
  }
  for (const [k, v] of [
    ['DOM_KEY_LOCATION_STANDARD', 0],
    ['DOM_KEY_LOCATION_LEFT', 1],
    ['DOM_KEY_LOCATION_RIGHT', 2],
    ['DOM_KEY_LOCATION_NUMPAD', 3],
  ]) {
    const desc = { value: v, writable: false, enumerable: true, configurable: false };
    Object.defineProperty(KeyboardEvent, k, desc);
    Object.defineProperty(KeyboardEvent.prototype, k, desc);
  }
  define('KeyboardEvent', KeyboardEvent);

  class InputEvent extends UIEvent {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      Object.assign(getSub(this), {
        data: d.data === undefined || d.data === null ? null : String(d.data),
        isComposing: Boolean(d.isComposing),
        inputType: d.inputType !== undefined ? String(d.inputType) : '',
        dataTransfer: d.dataTransfer ?? null,
      });
    }
    get data() { return getSub(this).data; }
    get isComposing() { return getSub(this).isComposing; }
    get inputType() { return getSub(this).inputType; }
    get dataTransfer() { return getSub(this).dataTransfer; }
    getTargetRanges() { return []; }
  }
  define('InputEvent', InputEvent);

  class FocusEvent extends UIEvent {
    constructor(type, init = {}) {
      super(type, init);
      const rt = (init && init.relatedTarget) ?? null;
      getSub(this).relatedTarget = rt;
      getEvState(this).relatedTarget = rt;
    }
    get relatedTarget() { return getEvState(this).relatedTarget; }
  }
  define('FocusEvent', FocusEvent);

  class CompositionEvent extends UIEvent {
    constructor(type, init = {}) {
      super(type, init);
      getSub(this).data = init && init.data !== undefined ? String(init.data) : '';
    }
    get data() { return getSub(this).data; }
    initCompositionEvent(type, bubbles = false, cancelable = false, view = null, data = '') {
      this.initUIEvent(type, bubbles, cancelable, view, 0);
      getSub(this).data = String(data);
    }
  }
  define('CompositionEvent', CompositionEvent);

  class TouchEvent extends UIEvent {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      Object.assign(getSub(this), {
        touches: d.touches ? Array.from(d.touches) : [],
        targetTouches: d.targetTouches ? Array.from(d.targetTouches) : [],
        changedTouches: d.changedTouches ? Array.from(d.changedTouches) : [],
        altKey: Boolean(d.altKey),
        metaKey: Boolean(d.metaKey),
        ctrlKey: Boolean(d.ctrlKey),
        shiftKey: Boolean(d.shiftKey),
      });
    }
    get touches() { return getSub(this).touches; }
    get targetTouches() { return getSub(this).targetTouches; }
    get changedTouches() { return getSub(this).changedTouches; }
    get altKey() { return getSub(this).altKey; }
    get metaKey() { return getSub(this).metaKey; }
    get ctrlKey() { return getSub(this).ctrlKey; }
    get shiftKey() { return getSub(this).shiftKey; }
  }
  define('TouchEvent', TouchEvent);

  class ErrorEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      subState.set(this, {
        message: d.message !== undefined ? String(d.message) : '',
        filename: d.filename !== undefined ? String(d.filename) : '',
        lineno: Number(d.lineno) || 0,
        colno: Number(d.colno) || 0,
        error: 'error' in d ? d.error : null,
      });
    }
    get message() { return getSub(this).message; }
    get filename() { return getSub(this).filename; }
    get lineno() { return getSub(this).lineno; }
    get colno() { return getSub(this).colno; }
    get error() { return getSub(this).error; }
  }
  define('ErrorEvent', ErrorEvent);

  class PromiseRejectionEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      subState.set(this, { promise: d.promise ?? null, reason: d.reason });
    }
    get promise() { return getSub(this).promise; }
    get reason() { return getSub(this).reason; }
  }
  define('PromiseRejectionEvent', PromiseRejectionEvent);

  class HashChangeEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      subState.set(this, {
        oldURL: d.oldURL !== undefined ? String(d.oldURL) : '',
        newURL: d.newURL !== undefined ? String(d.newURL) : '',
      });
    }
    get oldURL() { return getSub(this).oldURL; }
    get newURL() { return getSub(this).newURL; }
  }
  define('HashChangeEvent', HashChangeEvent);

  class PopStateEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      subState.set(this, { state: init && 'state' in init ? init.state : null });
    }
    get state() { return getSub(this).state; }
  }
  define('PopStateEvent', PopStateEvent);

  class PageTransitionEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      subState.set(this, { persisted: Boolean(init && init.persisted) });
    }
    get persisted() { return getSub(this).persisted; }
  }
  define('PageTransitionEvent', PageTransitionEvent);

  class BeforeUnloadEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      subState.set(this, { returnValue: '' });
    }
    get returnValue() { return getSub(this).returnValue; }
    set returnValue(v) { getSub(this).returnValue = String(v); }
  }
  define('BeforeUnloadEvent', BeforeUnloadEvent);

  class SubmitEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      subState.set(this, { submitter: (init && init.submitter) ?? null });
    }
    get submitter() { return getSub(this).submitter; }
  }
  define('SubmitEvent', SubmitEvent);

  class FormDataEvent extends Event {
    constructor(type, init = {}) {
      if (!init || !init.formData) {
        throw new TypeError("Failed to construct 'FormDataEvent': member formData is required.");
      }
      super(type, init);
      subState.set(this, { formData: init.formData });
    }
    get formData() { return getSub(this).formData; }
  }
  define('FormDataEvent', FormDataEvent);

  class ProgressEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      subState.set(this, {
        lengthComputable: Boolean(d.lengthComputable),
        loaded: Number(d.loaded) || 0,
        total: Number(d.total) || 0,
      });
    }
    get lengthComputable() { return getSub(this).lengthComputable; }
    get loaded() { return getSub(this).loaded; }
    get total() { return getSub(this).total; }
  }
  define('ProgressEvent', ProgressEvent);

  class MessageEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      subState.set(this, {
        data: 'data' in d ? d.data : null,
        origin: d.origin !== undefined ? String(d.origin) : '',
        lastEventId: d.lastEventId !== undefined ? String(d.lastEventId) : '',
        source: d.source ?? null,
        ports: d.ports ? Array.from(d.ports) : [],
      });
    }
    get data() { return getSub(this).data; }
    get origin() { return getSub(this).origin; }
    get lastEventId() { return getSub(this).lastEventId; }
    get source() { return getSub(this).source; }
    get ports() { return getSub(this).ports; }
  }
  define('MessageEvent', MessageEvent);

  class StorageEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      subState.set(this, {
        key: d.key ?? null,
        oldValue: d.oldValue ?? null,
        newValue: d.newValue ?? null,
        url: d.url !== undefined ? String(d.url) : '',
        storageArea: d.storageArea ?? null,
      });
    }
    get key() { return getSub(this).key; }
    get oldValue() { return getSub(this).oldValue; }
    get newValue() { return getSub(this).newValue; }
    get url() { return getSub(this).url; }
    get storageArea() { return getSub(this).storageArea; }
  }
  define('StorageEvent', StorageEvent);

  class CloseEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      subState.set(this, {
        wasClean: Boolean(d.wasClean),
        code: Number(d.code) || 0,
        reason: d.reason !== undefined ? String(d.reason) : '',
      });
    }
    get wasClean() { return getSub(this).wasClean; }
    get code() { return getSub(this).code; }
    get reason() { return getSub(this).reason; }
  }
  define('CloseEvent', CloseEvent);

  class TransitionEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      subState.set(this, {
        propertyName: d.propertyName !== undefined ? String(d.propertyName) : '',
        elapsedTime: Number(d.elapsedTime) || 0,
        pseudoElement: d.pseudoElement !== undefined ? String(d.pseudoElement) : '',
      });
    }
    get propertyName() { return getSub(this).propertyName; }
    get elapsedTime() { return getSub(this).elapsedTime; }
    get pseudoElement() { return getSub(this).pseudoElement; }
  }
  define('TransitionEvent', TransitionEvent);

  class AnimationEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      subState.set(this, {
        animationName: d.animationName !== undefined ? String(d.animationName) : '',
        elapsedTime: Number(d.elapsedTime) || 0,
        pseudoElement: d.pseudoElement !== undefined ? String(d.pseudoElement) : '',
      });
    }
    get animationName() { return getSub(this).animationName; }
    get elapsedTime() { return getSub(this).elapsedTime; }
    get pseudoElement() { return getSub(this).pseudoElement; }
  }
  define('AnimationEvent', AnimationEvent);

  class ClipboardEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      subState.set(this, { clipboardData: (init && init.clipboardData) ?? null });
    }
    get clipboardData() { return getSub(this).clipboardData; }
  }
  define('ClipboardEvent', ClipboardEvent);

  class SecurityPolicyViolationEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      const d = init || {};
      subState.set(this, {
        documentURI: d.documentURI !== undefined ? String(d.documentURI) : '',
        referrer: d.referrer !== undefined ? String(d.referrer) : '',
        blockedURI: d.blockedURI !== undefined ? String(d.blockedURI) : '',
        violatedDirective: d.violatedDirective !== undefined ? String(d.violatedDirective) : '',
        effectiveDirective: d.effectiveDirective !== undefined ? String(d.effectiveDirective) : '',
        originalPolicy: d.originalPolicy !== undefined ? String(d.originalPolicy) : '',
        disposition: d.disposition !== undefined ? String(d.disposition) : 'enforce',
        statusCode: Number(d.statusCode) || 0,
        lineNumber: Number(d.lineNumber) || 0,
        columnNumber: Number(d.columnNumber) || 0,
      });
    }
    get documentURI() { return getSub(this).documentURI; }
    get referrer() { return getSub(this).referrer; }
    get blockedURI() { return getSub(this).blockedURI; }
    get violatedDirective() { return getSub(this).violatedDirective; }
    get effectiveDirective() { return getSub(this).effectiveDirective; }
    get originalPolicy() { return getSub(this).originalPolicy; }
    get disposition() { return getSub(this).disposition; }
    get statusCode() { return getSub(this).statusCode; }
    get lineNumber() { return getSub(this).lineNumber; }
    get columnNumber() { return getSub(this).columnNumber; }
  }
  define('SecurityPolicyViolationEvent', SecurityPolicyViolationEvent);

  // Event handler (on*) compilation and storage
  function compileAttrHandler(code, isWindowError, target) {
    if (target && I.documentScriptsEnabled && !I.documentScriptsEnabled(target)) return null;
    try {
      if (isWindowError) {
        return new Function('event', 'source', 'lineno', 'colno', 'error', String(code));
      }
      // HTML inline event handlers see `document` and element properties in scope
      return new Function(
        'event',
        `with(document){with(this){${String(code)}\n}}`
      );
    } catch (e) {
      reportError(e);
      return null;
    }
  }

  function normalizeTarget(t) {
    // A bare addEventListener(...) in a page has no receiver; the web platform means window.
    if (t === win || t === undefined || t === null) return win;
    if (t && typeof t === 'object' && t.window === win) return win;
    return t;
  }

  function getHandlerTable(target) {
    const t = normalizeTarget(target);
    let tbl = handlerStore.get(t);
    if (!tbl) {
      tbl = Object.create(null);
      handlerStore.set(t, tbl);
    }
    return tbl;
  }

  function invokeOnHandler(target, type, ev) {
    target = normalizeTarget(target);
    const tbl = handlerStore.get(target);
    let entry = tbl && tbl[type];
    let fn = entry ? entry.fn : undefined;

    if (fn === undefined && target && target.nodeType === 1) {
      const nid = I.id(target);
      if (nid !== null && typeof __anvil !== 'undefined' && typeof __anvil.attr === 'function') {
        const attrCode = __anvil.attr(nid, 'on' + type);
        if (attrCode !== null && attrCode !== undefined) {
          fn = compileAttrHandler(attrCode, false, target);
        }
      }
    }

    if (typeof fn !== 'function') return;

    let res;
    if (type === 'error' && target === win && ev instanceof ErrorEvent) {
      res = fn.call(target, ev.message, ev.filename, ev.lineno, ev.colno, ev.error);
      if (res === true) ev.preventDefault();
      return;
    }
    res = fn.call(target, ev);
    if (type === 'beforeunload') {
      if (res !== undefined && res !== null && ev instanceof BeforeUnloadEvent) {
        ev.returnValue = String(res);
        ev.preventDefault();
      }
      return;
    }
    if (res === false) {
      ev.preventDefault();
    }
  }

  function ensureHandlerListener(target, type) {
    target = normalizeTarget(target);
    const tbl = getHandlerTable(target);
    let entry = tbl[type];
    if (!entry) {
      entry = { fn: null, wrapper: null };
      tbl[type] = entry;
    }
    if (!entry.wrapper) {
      entry.wrapper = function onHandlerWrapper(ev) {
        invokeOnHandler(target, type, ev);
      };
      entry.wrapper._isOnHandler = true;
      EventTarget.prototype.addEventListener.call(target, type, entry.wrapper, false);
    }
    return entry;
  }

  function setEventHandlerProp(target, type, val) {
    target = normalizeTarget(target);
    const tbl = getHandlerTable(target);
    if (typeof val === 'function') {
      const entry = ensureHandlerListener(target, type);
      entry.fn = val;
    } else {
      const entry = tbl[type];
      if (entry && entry.wrapper) {
        EventTarget.prototype.removeEventListener.call(target, type, entry.wrapper, false);
        entry.wrapper = null;
      }
      tbl[type] = { fn: EXPLICIT_NULL, wrapper: null };
    }
  }

  function getEventHandlerProp(target, type) {
    target = normalizeTarget(target);
    const tbl = handlerStore.get(target);
    const entry = tbl && tbl[type];
    if (entry) {
      if (entry.fn === EXPLICIT_NULL) return null;
      if (typeof entry.fn === 'function') return entry.fn;
    }
    // Check element's HTML attribute lazily (e.g. parser-created elements)
    if (target && target.nodeType === 1) {
      const nid = I.id(target);
      if (nid !== null && typeof __anvil !== 'undefined' && typeof __anvil.attr === 'function') {
        const code = __anvil.attr(nid, 'on' + type);
        if (code !== null && code !== undefined) {
          const compiled = compileAttrHandler(code, false, target);
          if (compiled) {
            const newEntry = ensureHandlerListener(target, type);
            newEntry.fn = compiled;
            return compiled;
          }
        }
      }
    }
    return null;
  }

  function setAttrEventHandler(target, attrName, code) {
    if (!attrName.startsWith('on') || attrName.length <= 2) return;
    const type = attrName.slice(2);
    const compiled = compileAttrHandler(code, false, target);
    const tbl = getHandlerTable(target);
    if (compiled) {
      const entry = ensureHandlerListener(target, type);
      entry.fn = compiled;
    } else if (tbl[type]) {
      tbl[type].fn = null;
    }
  }

  function clearAttrEventHandler(target, attrName) {
    if (!attrName.startsWith('on') || attrName.length <= 2) return;
    const type = attrName.slice(2);
    const tbl = handlerStore.get(target);
    if (tbl && tbl[type]) {
      if (tbl[type].wrapper) {
        EventTarget.prototype.removeEventListener.call(target, type, tbl[type].wrapper, false);
        tbl[type].wrapper = null;
      }
      delete tbl[type];
    }
  }

  function defineEventHandler(proto, type) {
    const prop = 'on' + type;
    Object.defineProperty(proto, prop, {
      get() { return getEventHandlerProp(this, type); },
      set(v) { setEventHandlerProp(this, type, v); },
      enumerable: true,
      configurable: true,
    });
  }

  function defineEventHandlers(proto, types) {
    for (let i = 0; i < types.length; i++) {
      defineEventHandler(proto, types[i]);
    }
  }

  // EventTarget
  function getListeners(target, create) {
    target = normalizeTarget(target);
    let map = listenerMap.get(target);
    if (!map && create) {
      map = new Map();
      listenerMap.set(target, map);
    }
    return map;
  }

  function removeListenerEntry(target, type, entry) {
    target = normalizeTarget(target);
    entry.removed = true;
    const map = listenerMap.get(target);
    if (!map) return;
    const list = map.get(type);
    if (!list) return;
    const idx = list.indexOf(entry);
    if (idx !== -1) list.splice(idx, 1);
    if (entry.signal && entry.abortCb) {
      const s = signalState.get(entry.signal);
      if (s) s.internalAlgorithms.delete(entry.abortCb);
      entry.abortCb = null;
    }
  }

  function buildPropagationPath(startTarget, ev) {
    const s = getEvState(ev);
    const composed = s.composed;
    const origRelated = s.relatedTarget;
    const startRoot = getRootForNode(startTarget);
    const startInShadow = Boolean(startRoot && getShadowHost(startRoot));
    const relatedRoot = origRelated ? getRootForNode(origRelated) : null;
    const relatedInShadow = Boolean(relatedRoot && getShadowHost(relatedRoot));
    const path = [];
    let cur = startTarget;
    let guard = 0;

    while (cur && guard++ < 10000) {
      const shadowInfo = typeof I.getShadowInfo === 'function' ? I.getShadowInfo(cur) : null;
      const rootOfClosedTree = Boolean(shadowInfo && shadowInfo.mode === 'closed');
      let slotInClosedTree = false;
      if (cur && cur.nodeType === 1 && cur.localName === 'slot') {
        const r = getRootForNode(cur);
        if (isClosedShadowRoot(r)) slotInClosedTree = true;
      }

      const curTarget = startInShadow ? retarget(startTarget, cur) : startTarget;
      const relTarget = origRelated ? (relatedInShadow ? retarget(origRelated, cur) : origRelated) : null;
      path.push({
        item: cur,
        target: curTarget,
        relatedTarget: relTarget,
        rootOfClosedTree,
        slotInClosedTree,
      });

      let next = null;
      if (typeof I.getEventParent === 'function') {
        next = I.getEventParent(cur, ev);
      } else if (cur !== win && cur === win.document && ev.type !== 'load') {
        next = win;
      }

      if (!next) break;

      // Stop at shadow boundary for non-composed events originating inside this shadow tree
      if (shadowInfo && shadowInfo.host === next && !composed) {
        if (isShadowIncludingInclusiveAncestor(cur, startTarget)) {
          break;
        }
      }
      cur = next;
    }
    return path;
  }

  function hasInlineAttrHandler(target, type) {
    if (!target || target.nodeType !== 1) return false;
    const tbl = handlerStore.get(target);
    if (tbl && tbl[type]) return false; // already registered or explicitly nulled
    const nid = I.id(target);
    if (nid === null || typeof __anvil === 'undefined' || typeof __anvil.attr !== 'function') {
      return false;
    }
    return __anvil.attr(nid, 'on' + type) !== null;
  }

  function invokeListeners(target, type, ev, phase) {
    const s = getEvState(ev);
    // Lazily materialize inline HTML attribute handler (e.g. <button onclick="...">)
    if (phase !== Event.CAPTURING_PHASE && hasInlineAttrHandler(target, type)) {
      getEventHandlerProp(target, type);
    }
    const map = listenerMap.get(target);
    if (!map) return;
    const list = map.get(type);
    if (!list || list.length === 0) return;

    const snapshot = list.slice();
    for (let i = 0; i < snapshot.length; i++) {
      if (s.stopImm) break;
      const entry = snapshot[i];
      if (entry.removed) continue;
      if (phase === Event.CAPTURING_PHASE && !entry.capture) continue;
      if (phase === Event.BUBBLING_PHASE && entry.capture) continue;

      if (entry.once) {
        removeListenerEntry(target, type, entry);
      }

      const prevPassive = s.inPassive;
      if (entry.passive) s.inPassive = true;
      try {
        if (typeof entry.callback === 'function') {
          entry.callback.call(target, ev);
        } else if (entry.callback && typeof entry.callback.handleEvent === 'function') {
          entry.callback.handleEvent(ev);
        }
      } catch (err) {
        reportError(err);
      } finally {
        s.inPassive = prevPassive;
      }
    }
  }

  class EventTarget {
    addEventListener(type, callback, options) {
      const self = normalizeTarget(this);
      if (arguments.length < 2) {
        throw new TypeError("Failed to execute 'addEventListener' on 'EventTarget': 2 arguments required.");
      }
      if (callback === null || callback === undefined) return;
      if (typeof callback !== 'function' && typeof callback !== 'object') {
        throw new TypeError("Failed to execute 'addEventListener' on 'EventTarget': parameter 2 is not of type 'EventListener'.");
      }

      const evType = String(type);
      let capture = false;
      let once = false;
      let passive = false;
      let signal = undefined;

      if (typeof options === 'boolean') {
        capture = options;
      } else if (options && typeof options === 'object') {
        capture = Boolean(options.capture);
        once = Boolean(options.once);
        passive = Boolean(options.passive);
        if (options.signal !== undefined) {
          if (!(options.signal instanceof AbortSignal)) {
            throw new TypeError("Failed to execute 'addEventListener' on 'EventTarget': Failed to read the 'signal' property: Failed to convert value to 'AbortSignal'.");
          }
          signal = options.signal;
        }
      }

      if (signal && signal.aborted) return;

      const map = getListeners(self, true);
      let list = map.get(evType);
      if (!list) {
        list = [];
        map.set(evType, list);
      }

      for (let i = 0; i < list.length; i++) {
        if (list[i].callback === callback && list[i].capture === capture && !list[i].removed) {
          return;
        }
      }

      const entry = { callback, capture, once, passive, signal, abortCb: null, removed: false };
      list.push(entry);

      if (signal) {
        const abortCb = () => removeListenerEntry(self, evType, entry);
        entry.abortCb = abortCb;
        signalState.get(signal).internalAlgorithms.add(abortCb);
      }
    }

    removeEventListener(type, callback, options) {
      const self = normalizeTarget(this);
      if (arguments.length < 2) {
        throw new TypeError("Failed to execute 'removeEventListener' on 'EventTarget': 2 arguments required.");
      }
      if (callback === null || callback === undefined) return;
      const evType = String(type);
      const capture = typeof options === 'boolean'
        ? options
        : Boolean(options && typeof options === 'object' && options.capture);

      const map = listenerMap.get(self);
      if (!map) return;
      const list = map.get(evType);
      if (!list) return;

      for (let i = 0; i < list.length; i++) {
        if (list[i].callback === callback && list[i].capture === capture) {
          removeListenerEntry(self, evType, list[i]);
          return;
        }
      }
    }

    dispatchEvent(event) {
      const self = normalizeTarget(this);
      if (!(event instanceof Event)) {
        throw new TypeError("Failed to execute 'dispatchEvent' on 'EventTarget': parameter 1 is not of type 'Event'.");
      }
      const s = getEvState(event);
      if (s.dispatching) {
        throw new DOMException('The event is already being dispatched.', 'InvalidStateError');
      }

      const path = buildPropagationPath(self, event);
      const origRelated = s.relatedTarget;
      s.dispatching = true;
      s.stopProp = false;
      s.stopImm = false;
      s.path = path;

      try {
        // 1. Capture phase (outermost down to parent of target)
        for (let i = path.length - 1; i >= 1; i--) {
          if (s.stopProp) break;
          const entry = path[i];
          s.currentPathIndex = i;
          s.eventPhase = Event.CAPTURING_PHASE;
          s.target = entry.target;
          s.currentTarget = entry.item;
          s.relatedTarget = entry.relatedTarget;
          invokeListeners(entry.item, s.type, event, Event.CAPTURING_PHASE);
        }

        // 2. Target phase
        if (!s.stopProp && path.length > 0) {
          const entry = path[0];
          s.currentPathIndex = 0;
          s.eventPhase = Event.AT_TARGET;
          s.target = entry.target;
          s.currentTarget = entry.item;
          s.relatedTarget = entry.relatedTarget;
          invokeListeners(entry.item, s.type, event, Event.AT_TARGET);
        }

        // 3. Bubble phase (parent of target up to outermost)
        if (s.bubbles && !s.stopProp) {
          for (let i = 1; i < path.length; i++) {
            if (s.stopProp) break;
            const entry = path[i];
            s.currentPathIndex = i;
            s.eventPhase = Event.BUBBLING_PHASE;
            s.target = entry.target;
            s.currentTarget = entry.item;
            s.relatedTarget = entry.relatedTarget;
            invokeListeners(entry.item, s.type, event, Event.BUBBLING_PHASE);
          }
        }
      } finally {
        s.eventPhase = Event.NONE;
        s.currentTarget = null;
        s.dispatching = false;
        s.inPassive = false;
        s.path = [];
        s.currentPathIndex = -1;
        s.target = path.length > 0 ? path[path.length - 1].target : this;
        s.relatedTarget = origRelated;
      }

      return !s.canceled;
    }
  }
  define('EventTarget', EventTarget);

  // AbortSignal and AbortController
  const signalState = new WeakMap();
  const controllerState = new WeakMap();

  function runAbortSteps(signal, s) {
    const algos = Array.from(s.internalAlgorithms);
    s.internalAlgorithms.clear();
    for (let i = 0; i < algos.length; i++) {
      try { algos[i](s.reason); } catch (e) { reportError(e); }
    }

    const ev = new Event('abort', { [trustedToken]: true });
    signal.dispatchEvent(ev);
  }

  function abortSignalInternal(signal, reason) {
    const s = signalState.get(signal);
    if (!s || s.aborted) return;
    s.aborted = true;
    s.reason = reason !== undefined
      ? reason
      : new DOMException('signal is aborted without reason', 'AbortError');

    // Listeners may cancel another source or construct a new composite. Every
    // dependent must already expose the winning reason at that point.
    const pending = [];
    for (const dep of s.dependentSignals) {
      const ds = signalState.get(dep);
      if (ds.aborted) continue;
      ds.aborted = true;
      ds.reason = s.reason;
      for (const src of ds.sources) signalState.get(src).dependentSignals.delete(dep);
      ds.sources.clear();
      pending.push(dep);
    }
    s.dependentSignals.clear();
    runAbortSteps(signal, s);
    for (const dep of pending) runAbortSteps(dep, signalState.get(dep));
  }

  class AbortSignal extends EventTarget {
    constructor(token) {
      if (token !== internalToken) {
        throw new TypeError('Illegal constructor');
      }
      super();
      signalState.set(this, {
        aborted: false,
        reason: undefined,
        internalAlgorithms: new Set(),
        dependentSignals: new Set(),
        sources: null,
      });
    }

    get aborted() {
      const s = signalState.get(this);
      if (!s) throw new TypeError('Illegal invocation');
      return s.aborted;
    }

    get reason() {
      const s = signalState.get(this);
      if (!s) throw new TypeError('Illegal invocation');
      return s.reason;
    }

    throwIfAborted() {
      const s = signalState.get(this);
      if (!s) throw new TypeError('Illegal invocation');
      if (s.aborted) throw s.reason;
    }

    static abort(reason) {
      const sig = new AbortSignal(internalToken);
      const s = signalState.get(sig);
      s.aborted = true;
      s.reason = reason !== undefined
        ? reason
        : new DOMException('signal is aborted without reason', 'AbortError');
      return sig;
    }

    static timeout(milliseconds) {
      const ms = Number(milliseconds);
      if (!Number.isFinite(ms) || ms < 0) {
        throw new TypeError("Failed to execute 'timeout' on 'AbortSignal': Value is outside the 'unsigned long long' value range.");
      }
      const sig = new AbortSignal(internalToken);
      const delay = Math.trunc(ms);
      const fire = () => {
        abortSignalInternal(sig, new DOMException('signal timed out', 'TimeoutError'));
      };
      if (typeof win.setTimeout === 'function') {
        win.setTimeout(fire, delay);
      } else if (typeof __anvil !== 'undefined' && typeof __anvil.timer_start === 'function') {
        // Fallback if timers.js has not loaded yet
        const tid = (I._fallbackTimerId = (I._fallbackTimerId || 900000) + 1);
        const prevTimerHook = I.hooks.dispatch.timer;
        const map = (I._fallbackTimers = I._fallbackTimers || new Map());
        map.set(tid, fire);
        if (!I._fallbackTimerInstalled) {
          I._fallbackTimerInstalled = true;
          I.hooks.dispatch.timer = (id) => {
            const cb = map.get(id);
            if (cb) {
              map.delete(id);
              cb();
              return;
            }
            if (typeof prevTimerHook === 'function') return prevTimerHook(id);
          };
        }
        __anvil.timer_start(tid, delay, false);
      } else {
        throw new DOMException('Timers are not available for AbortSignal.timeout', 'NotSupportedError');
      }
      return sig;
    }

    static any(signals) {
      if (!signals || typeof signals[Symbol.iterator] !== 'function') {
        throw new TypeError("Failed to execute 'any' on 'AbortSignal': The provided value cannot be converted to a sequence.");
      }
      const list = Array.from(signals);
      for (let i = 0; i < list.length; i++) {
        if (!signalState.has(list[i])) {
          throw new TypeError("Failed to execute 'any' on 'AbortSignal': Failed to convert value to 'AbortSignal'.");
        }
      }
      const composite = new AbortSignal(internalToken);
      const cs = signalState.get(composite);

      for (let i = 0; i < list.length; i++) {
        const src = list[i];
        const state = signalState.get(src);
        if (state.aborted) {
          cs.aborted = true;
          cs.reason = state.reason;
          return composite;
        }
      }

      // Register with the original sources in creation order. Nested any()
      // chains no longer recurse or dispatch a shared dependent twice.
      cs.sources = new Set();
      for (const src of list) {
        const roots = signalState.get(src).sources;
        if (roots === null) cs.sources.add(src);
        else for (const root of roots) cs.sources.add(root);
      }
      for (const src of cs.sources) signalState.get(src).dependentSignals.add(composite);
      return composite;
    }
  }
  defineEventHandler(AbortSignal.prototype, 'abort');
  define('AbortSignal', AbortSignal);

  class AbortController {
    constructor() {
      controllerState.set(this, { signal: new AbortSignal(internalToken) });
    }
    get signal() {
      const s = controllerState.get(this);
      if (!s) throw new TypeError('Illegal invocation');
      return s.signal;
    }
    abort(reason) {
      const s = controllerState.get(this);
      if (!s) throw new TypeError('Illegal invocation');
      abortSignalInternal(s.signal, reason);
    }
  }
  define('AbortController', AbortController);

  // Make globalThis (window) an EventTarget
  if (!(win instanceof EventTarget)) {
    try {
      const proto = Object.create(EventTarget.prototype);
      Object.setPrototypeOf(win, proto);
    } catch {}
  }
  if (typeof win.addEventListener !== 'function') {
    for (const k of ['addEventListener', 'removeEventListener', 'dispatchEvent']) {
      Object.defineProperty(win, k, {
        value: EventTarget.prototype[k],
        writable: true,
        enumerable: false,
        configurable: true,
      });
    }
  }

  const WINDOW_EVENT_HANDLERS = [
    'abort', 'afterprint', 'animationend', 'animationiteration', 'animationstart',
    'auxclick', 'beforeinput', 'beforeprint', 'beforeunload', 'blur', 'cancel',
    'change', 'click', 'close', 'compositionend', 'compositionstart', 'compositionupdate',
    'contextmenu', 'copy', 'cut', 'dblclick', 'drag', 'dragend', 'dragenter',
    'dragleave', 'dragover', 'dragstart', 'drop', 'error', 'focus', 'focusin',
    'focusout', 'formdata', 'hashchange', 'input', 'invalid', 'keydown', 'keypress',
    'keyup', 'load', 'message', 'messageerror', 'mousedown', 'mouseenter', 'mouseleave',
    'mousemove', 'mouseout', 'mouseover', 'mouseup', 'offline', 'online', 'pagehide',
    'pageshow', 'paste', 'pointercancel', 'pointerdown', 'pointerenter', 'pointerleave',
    'pointermove', 'pointerout', 'pointerover', 'pointerup', 'popstate',
    'rejectionhandled', 'reset', 'resize', 'scroll', 'scrollend', 'search',
    'securitypolicyviolation', 'select', 'selectionchange', 'selectstart', 'slotchange',
    'storage', 'submit', 'toggle', 'touchcancel', 'touchend', 'touchmove', 'touchstart',
    'transitionend', 'unhandledrejection', 'unload', 'wheel',
  ];
  defineEventHandlers(win, WINDOW_EVENT_HANDLERS);

  function createTrustedEvent(Ctor, type, init = {}) {
    return new Ctor(type, Object.assign({}, init, { [trustedToken]: true }));
  }

  function setFocus(nextNode) {
    const prev = I.lastFocused;
    const next = nextNode || null;
    if (prev === next) return;
    I.lastFocused = next;

    if (prev && typeof prev.dispatchEvent === 'function') {
      prev.dispatchEvent(createTrustedEvent(FocusEvent, 'blur', {
        bubbles: false,
        cancelable: false,
        composed: true,
        relatedTarget: next,
        view: win,
      }));
      prev.dispatchEvent(createTrustedEvent(FocusEvent, 'focusout', {
        bubbles: true,
        cancelable: false,
        composed: true,
        relatedTarget: next,
        view: win,
      }));
    }

    if (next && typeof next.dispatchEvent === 'function') {
      next.dispatchEvent(createTrustedEvent(FocusEvent, 'focus', {
        bubbles: false,
        cancelable: false,
        composed: true,
        relatedTarget: prev,
        view: win,
      }));
      next.dispatchEvent(createTrustedEvent(FocusEvent, 'focusin', {
        bubbles: true,
        cancelable: false,
        composed: true,
        relatedTarget: prev,
        view: win,
      }));
    }
  }

  function parseModifiers(mods) {
    if (!mods) return { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
    if (typeof mods === 'number') {
      // Standard CDP / bitmask order: 1=Alt, 2=Ctrl, 4=Meta, 8=Shift
      return {
        altKey: Boolean(mods & 1),
        ctrlKey: Boolean(mods & 2),
        metaKey: Boolean(mods & 4),
        shiftKey: Boolean(mods & 8),
      };
    }
    if (Array.isArray(mods)) {
      const set = new Set(mods.map((m) => String(m).toLowerCase()));
      return {
        ctrlKey: set.has('ctrl') || set.has('control'),
        shiftKey: set.has('shift'),
        altKey: set.has('alt'),
        metaKey: set.has('meta') || set.has('cmd') || set.has('command'),
      };
    }
    return {
      ctrlKey: Boolean(mods.ctrlKey ?? mods.ctrl),
      shiftKey: Boolean(mods.shiftKey ?? mods.shift),
      altKey: Boolean(mods.altKey ?? mods.alt),
      metaKey: Boolean(mods.metaKey ?? mods.meta),
    };
  }

  // Register page dispatch hooks from docs/WEBAPI.md
  I.hooks.dispatch.mouse = function dispatchMouse(type, nodeId, x, y, button, detail) {
    const target = I.wrap(nodeId) || win.document || win;
    const t = String(type);
    const enterLeave = t === 'mouseenter' || t === 'mouseleave' || t === 'pointerenter' || t === 'pointerleave';
    const bubbles = !enterLeave;
    const cancelable = !enterLeave && t !== 'mousemove';
    const ev = createTrustedEvent(MouseEvent, t, {
      bubbles,
      cancelable,
      composed: true,
      clientX: Number(x) || 0,
      clientY: Number(y) || 0,
      screenX: Number(x) || 0,
      screenY: Number(y) || 0,
      button: button !== undefined && button !== null ? Number(button) : 0,
      detail: detail !== undefined && detail !== null ? Number(detail) : 0,
      view: win,
    });
    // What a click does (toggle, follow a link, submit) is the page's job. Doing it here too did it twice.
    if (t === 'mousedown' && typeof I.caretToEnd === 'function') I.caretToEnd(target);
    const notCanceled = target.dispatchEvent(ev);
    return notCanceled;
  };

  I.hooks.dispatch.key = function dispatchKey(type, nodeId, key, code, modifiers) {
    const target =
      I.wrap(nodeId) ||
      (win.document && win.document.activeElement) ||
      win.document ||
      win;
    const mods = parseModifiers(modifiers);
    const ev = createTrustedEvent(KeyboardEvent, String(type), {
      bubbles: true,
      cancelable: true,
      composed: true,
      key: key !== undefined && key !== null ? String(key) : '',
      code: code !== undefined && code !== null ? String(code) : '',
      ctrlKey: mods.ctrlKey,
      shiftKey: mods.shiftKey,
      altKey: mods.altKey,
      metaKey: mods.metaKey,
      view: win,
    });
    return target.dispatchEvent(ev);
  };

  I.hooks.dispatch.input = function dispatchInput(nodeId, data, inputType) {
    const target = I.wrap(nodeId);
    if (!target) return true;
    const ev = createTrustedEvent(InputEvent, 'input', {
      bubbles: true,
      cancelable: true,
      composed: true,
      data: data === undefined ? null : data,
      inputType: inputType !== undefined && inputType !== null ? String(inputType) : 'insertText',
      view: win,
    });
    return target.dispatchEvent(ev);
  };

  I.hooks.dispatch.focus = function dispatchFocus(nodeId) {
    const next = nodeId === null || nodeId === undefined ? null : I.wrap(nodeId);
    setFocus(next);
  };

  // Scripts move the page with scrollTo, scrollBy, scrollTop and scrollIntoView. Browsers fire
  // scroll (and check intersection observers) at the next frame, once, so this does the same.
  const scrollKey = () => {
    const p = typeof __anvil.scroll === 'function' ? __anvil.scroll() : null;
    return p ? `${p.x},${p.y}` : '';
  };
  let lastScroll = scrollKey();
  I.hooks.dispatch.frame = function scrollCheck() {
    if (scrollKey() !== lastScroll) I.hooks.dispatch.scroll();
  };

  I.hooks.dispatch.scroll = function dispatchScroll() {
    lastScroll = scrollKey();
    if ('readyState' in I) return; // window.js dispatches scroll when loaded
    const target = win.document || win;
    target.dispatchEvent(createTrustedEvent(Event, 'scroll', {
      bubbles: true,
      cancelable: false,
    }));
  };

  I.hooks.dispatch.resize = function dispatchResize() {
    if ('readyState' in I) return; // window.js dispatches resize when loaded
    win.dispatchEvent(createTrustedEvent(UIEvent, 'resize', {
      bubbles: false,
      cancelable: false,
      view: win,
    }));
  };

  I.hooks.dispatch.lifecycle = function dispatchLifecycle(kind) {
    if ('readyState' in I) return; // window.js manages readyState and lifecycle events when loaded
    const doc = win.document;
    const k = String(kind);
    if (k === 'interactive') {
      if (typeof I.setDocumentReadyState === 'function') I.setDocumentReadyState('interactive');
      if (doc) doc.dispatchEvent(createTrustedEvent(Event, 'readystatechange'));
    } else if (k === 'DOMContentLoaded') {
      if (doc && doc.readyState === 'loading' && typeof I.setDocumentReadyState === 'function') {
        I.setDocumentReadyState('interactive');
        doc.dispatchEvent(createTrustedEvent(Event, 'readystatechange'));
      }
      if (doc) {
        doc.dispatchEvent(createTrustedEvent(Event, 'DOMContentLoaded', {
          bubbles: true,
          cancelable: true,
        }));
      }
    } else if (k === 'load') {
      if (typeof I.setDocumentReadyState === 'function') I.setDocumentReadyState('complete');
      if (doc) doc.dispatchEvent(createTrustedEvent(Event, 'readystatechange'));
      win.dispatchEvent(createTrustedEvent(Event, 'load', {
        bubbles: false,
        cancelable: false,
      }));
    } else if (k === 'beforeunload') {
      const ev = createTrustedEvent(BeforeUnloadEvent, 'beforeunload', {
        bubbles: false,
        cancelable: true,
      });
      return win.dispatchEvent(ev);
    }
  };

  I.hooks.dispatch.resource = function dispatchResource(nodeId, kind) {
    const target = I.wrap(nodeId);
    if (!target) return;
    const k = String(kind);
    if (k === 'load') {
      if (typeof I.markResourceLoaded === 'function') I.markResourceLoaded(target, true);
      target.dispatchEvent(createTrustedEvent(Event, 'load', { bubbles: false, cancelable: false }));
    } else if (k === 'error') {
      if (typeof I.markResourceLoaded === 'function') I.markResourceLoaded(target, false);
      target.dispatchEvent(createTrustedEvent(Event, 'error', { bubbles: false, cancelable: false }));
    }
  };

  // Export internals for dom.js / html.js / window.js
  I.defineEventHandler = defineEventHandler;
  I.defineEventHandlers = defineEventHandlers;
  I.setAttrEventHandler = setAttrEventHandler;
  I.clearAttrEventHandler = clearAttrEventHandler;
  I.createTrustedEvent = createTrustedEvent;
  I.setFocus = setFocus;
  I.WINDOW_EVENT_HANDLERS = WINDOW_EVENT_HANDLERS;
})();
