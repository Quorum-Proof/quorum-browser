// Each frame runs in its own realm. Only serialized data crosses this bridge.
// Routing and origin checks are repeated on the Rust side.
(() => {
  const peers = new Map(), owners = new Map(), queue = [];
  let lastFocus = null;
  function peer(key) {
    if (!peers.has(key)) peers.set(key, {
      postMessage(data, options = '/') {
        const target = typeof options === 'object' && options !== null
          ? String(options.targetOrigin ?? '/') : String(options);
        const origin = target === '/' ? location.origin
          : target === '*' ? '*' : new URL(target).origin;
        if (queue.length >= 64) throw new DOMException('Frame queue full', 'QuotaExceededError');
        const text = JSON.stringify(data);
        if (text === undefined || text.length > 65536)
          throw new DOMException('Unsupported frame message', 'DataCloneError');
        queue.push({ key, origin, text });
      }
    });
    return peers.get(key);
  }
  const bridge = {
    parent() { globalThis.parent = peer('parent'); globalThis.top = globalThis.parent; },
    measure(node) {
      const el = __anvil_i.wrap(node), r = el.getBoundingClientRect(), s = getComputedStyle(el);
      const px = prop => parseFloat(s[prop]) || 0;
      const l = px('borderLeftWidth') + px('paddingLeft'), t = px('borderTopWidth') + px('paddingTop');
      return JSON.stringify({ l, t, w:r.width-l-px('borderRightWidth')-px('paddingRight'),
                              h:r.height-t-px('borderBottomWidth')-px('paddingBottom') });
    },
    link(pairs) {
      const next = new Set(pairs.map(([, key]) => key));
      for (const [key, el] of owners) {
        if (!next.has(key)) {
          owners.delete(key);
          peers.delete(key);
          if (!el.isConnected) __anvil_i.removeLocalFrame?.(el);
        }
      }
      for (let i = pairs.length; i < Math.min(24, globalThis.length); ++i) delete globalThis[i];
      globalThis.length = pairs.length;
      const loaded = [];
      pairs.forEach(([node, key, url, markup, info], i) => {
        const proxy = peer(key);
        globalThis[i] = proxy;
        if (owners.has(key)) return;
        const el = __anvil_i.wrap(node);
        if (!__anvil_i.commitFrameView(el, proxy, url, markup, info)) return;
        owners.set(key, el);
        loaded.push(el);
      });
      for (const el of loaded) el.dispatchEvent(new Event('load'));
    },
    take() {
      const active = document.activeElement;
      const focused = !!active && active !== document.body && active !== document.documentElement && active !== lastFocus;
      lastFocus = active;
      return JSON.stringify({ focused, messages: queue.splice(0, 64) });
    },
    blur() {
      lastFocus = null;
      document.activeElement?.blur?.();
    },
    receive(key, origin, text) {
      if (!peers.has(key)) return;
      dispatchEvent(new MessageEvent('message', { data: JSON.parse(text), origin, source: peer(key) }));
    }
  };
  Object.defineProperty(globalThis, '__anvilFrames', { value: bridge, configurable: true });
})()
