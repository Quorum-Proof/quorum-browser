// Test double for one Anvil page: jsdom for the DOM and scripts, plus a toy layout (one
// 24px row per visible element) so clicks, rects and hit tests have something to work on.
// Speaks one JSON object per line on stdin/stdout. Only loads local fixtures.
'use strict';
const fs = require('fs');
const path = require('path');
const readline = require('readline');
const { JSDOM, VirtualConsole } = require('jsdom');

const FIXTURES = process.argv[2];
let view = { w: 1280, h: 720, s: 1 };
let dom = null;
let console_ = [];
let errors = [];
let ids = new WeakMap();
let byId = new Map();
let nextId = 1;
let scroll = { x: 0, y: 0 };

function load(html, url) {
  const vc = new VirtualConsole();
  vc.on('jsdomError', (e) => errors.push(String(e && e.message || e)));
  for (const level of ['log', 'info', 'warn', 'error', 'debug']) vc.on(level, (...a) => console_.push({ level, text: a.map(String).join(' ') }));
  dom = new JSDOM(html, { url, runScripts: 'dangerously', pretendToBeVisual: true, virtualConsole: vc });
  ids = new WeakMap(); byId = new Map(); nextId = 1; scroll = { x: 0, y: 0 };
  ids.set(dom.window.document, 0); byId.set(0, dom.window.document);
  installLayout(dom.window);
}

function idOf(n) {
  if (!ids.has(n)) { ids.set(n, nextId); byId.set(nextId, n); nextId++; }
  return ids.get(n);
}

const SKIP = new Set(['head', 'script', 'style', 'title', 'meta', 'link', 'template', 'noscript']);
function rows(win) {
  const out = new Map();
  let i = 0;
  const visit = (el, hidden) => {
    const tag = el.localName;
    const cs = win.getComputedStyle(el);
    const h = hidden || SKIP.has(tag) || el.hidden || cs.display === 'none' || cs.visibility === 'hidden';
    if (!h && tag !== 'html') out.set(el, i++);
    for (const c of el.children) visit(c, h);
  };
  visit(win.document.documentElement, false);
  return out;
}
function own(win, el, r) {
  const i = r.get(el);
  if (i === undefined) return null;
  const tag = el.localName;
  const w = tag === 'body' ? view.w - 16 : 300;
  return { x: 8 - scroll.x, y: 8 + i * 30 - scroll.y, w, h: 24 };
}
function rectOf(win, el) {
  const r = rows(win);
  const o = own(win, el, r);
  if (!o) return null;
  let bottom = o.y + o.h;
  for (const d of el.querySelectorAll('*')) { const x = own(win, d, r); if (x) bottom = Math.max(bottom, x.y + x.h); }
  return { x: o.x, y: o.y, w: o.w, h: bottom - o.y };
}
function hit(win, x, y) {
  const r = rows(win);
  let best = null;
  for (const [el] of r) { const o = own(win, el, r); if (o && x >= o.x && x < o.x + o.w && y >= o.y && y < o.y + o.h) best = el; }
  return best;
}
function installLayout(win) {
  const D = (x, y, w, h) => new win.DOMRect(x, y, w, h);
  win.Element.prototype.getBoundingClientRect = function () { const r = rectOf(win, this); return r ? D(r.x, r.y, r.w, r.h) : D(0, 0, 0, 0); };
  win.Element.prototype.getClientRects = function () { const r = rectOf(win, this); return r ? [D(r.x, r.y, r.w, r.h)] : []; };
  win.Element.prototype.scrollIntoView = function () { const r = rectOf(win, this); if (r) scrollTo(scroll.x, Math.max(0, scroll.y + r.y - 8)); };
  win.Element.prototype.checkVisibility = function () { return !!rectOf(win, this); };
  win.document.elementFromPoint = (x, y) => hit(win, x, y) || win.document.documentElement;
  win.document.elementsFromPoint = (x, y) => { const out = []; for (let e = hit(win, x, y); e; e = e.parentElement) out.push(e); if (!out.length) out.push(win.document.documentElement); return out; };
  Object.defineProperty(win, 'innerWidth', { get: () => view.w, configurable: true });
  Object.defineProperty(win, 'innerHeight', { get: () => view.h, configurable: true });
  Object.defineProperty(win, 'devicePixelRatio', { get: () => view.s, configurable: true });
  Object.defineProperty(win, 'scrollX', { get: () => scroll.x, configurable: true });
  Object.defineProperty(win, 'scrollY', { get: () => scroll.y, configurable: true });
  Object.defineProperty(win.document.documentElement, 'scrollHeight', { get: () => Math.max(view.h, rows(win).size * 30 + 16), configurable: true });
  Object.defineProperty(win.document.documentElement, 'scrollWidth', { get: () => view.w, configurable: true });
  Object.defineProperty(win.document.documentElement, 'clientWidth', { get: () => view.w, configurable: true });
  Object.defineProperty(win.document.documentElement, 'clientHeight', { get: () => view.h, configurable: true });
  win.IntersectionObserver = class {
    constructor(cb) { this.cb = cb; this.on = true; }
    observe(el) {
      const r = rectOf(win, el);
      let ratio = 0;
      if (r && r.w > 0 && r.h > 0) {
        const w = Math.max(0, Math.min(r.x + r.w, view.w) - Math.max(r.x, 0));
        const h = Math.max(0, Math.min(r.y + r.h, view.h) - Math.max(r.y, 0));
        ratio = (w * h) / (r.w * r.h);
      }
      setTimeout(() => this.on && this.cb([{ target: el, intersectionRatio: ratio, isIntersecting: ratio > 0, boundingClientRect: el.getBoundingClientRect() }], this), 0);
    }
    unobserve() {} disconnect() { this.on = false; } takeRecords() { return []; }
  };
  win.scrollTo = (x, y) => scrollTo(typeof x === 'object' ? x.left || 0 : x, typeof x === 'object' ? x.top || 0 : y);
}
function scrollTo(x, y) { scroll = { x: Math.max(0, x || 0), y: Math.max(0, y || 0) }; }

function conv(v, depth) {
  const win = dom.window;
  if (depth > 32) return { t: 'n' };
  if (v === undefined) return { t: 'u' };
  if (v === null) return { t: 'n' };
  if (typeof v === 'boolean') return { t: 'b', v };
  if (typeof v === 'number') return { t: 'num', v: Number.isFinite(v) ? v : null };
  if (typeof v === 'string') return { t: 's', v };
  if (v instanceof win.Node) return { t: 'node', id: idOf(v) };
  if (Array.isArray(v) || v instanceof win.Array) return { t: 'l', v: Array.from(v, (x) => conv(x, depth + 1)) };
  if (typeof v === 'object') { const m = {}; for (const k of Object.keys(v)) m[k] = conv(v[k], depth + 1); return { t: 'm', v: m }; }
  return { t: 's', v: String(v) };
}

function report(url, status) {
  const r = { url, status, settled: true, script_errors: errors, failed_requests: [], console: console_, elapsed_ms: 1 };
  errors = []; console_ = [];
  return r;
}

function focusable(el) { return el && typeof el.focus === 'function' && (el.tabIndex >= 0 || ['input', 'textarea', 'select', 'button', 'a'].includes(el.localName)); }

function insertText(text) {
  const win = dom.window;
  const el = win.document.activeElement;
  if (!el || !('value' in el) || el.localName === 'button') return;
  const s = el.selectionStart ?? el.value.length, e = el.selectionEnd ?? el.value.length;
  el.value = el.value.slice(0, s) + text + el.value.slice(e);
  try { el.setSelectionRange(s + text.length, s + text.length); } catch (x) {}
  el.dispatchEvent(new win.InputEvent('input', { bubbles: true, data: text, inputType: 'insertText' }));
}

const ops = {
  goto({ url }) {
    let html = '';
    let status = 200;
    if (url === 'about:blank') { status = 0; }
    else if (url.startsWith('data:text/html,')) { html = decodeURIComponent(url.slice('data:text/html,'.length)); status = 0; }
    else if (url.startsWith('http://anvil.test/')) {
      const file = path.join(FIXTURES, path.basename(new URL(url).pathname) || 'index.html');
      if (!fs.existsSync(file)) { html = '<title>404</title>Not found'; status = 404; }
      else html = fs.readFileSync(file, 'utf8');
    } else throw Object.assign(new Error('fake page only loads http://anvil.test/ fixtures'), { kind: 'Blocked' });
    load(html, url);
    return report(url, status);
  },
  set_content({ html, base }) { load(html, base || 'about:blank'); return report(dom.window.location.href, 0); },
  url() { return dom.window.location.href; },
  title() { return dom.window.document.title; },
  html() { return dom.serialize(); },
  eval({ src }) { return conv(dom.window.eval(src), 0); },
  async pump({ ms }) { await new Promise((r) => (ms ? setTimeout(r, Math.min(ms, 50)) : setImmediate(r))); return true; },
  query({ sel }) { return Array.from(dom.window.document.querySelectorAll(sel), idOf); },
  bounds({ id }) { const n = byId.get(id); const r = n && n.nodeType === 1 ? rectOf(dom.window, n) : null; return r; },
  click({ x, y }) {
    const win = dom.window;
    const el = hit(win, x, y);
    if (!el) return null;
    const o = { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0, view: win };
    el.dispatchEvent(new win.MouseEvent('mousedown', o));
    if (focusable(el)) el.focus();
    el.dispatchEvent(new win.MouseEvent('mouseup', o));
    const ok = el.dispatchEvent(new win.MouseEvent('click', o));
    const a = el.closest('a[href]');
    if (ok && a) ops.goto({ url: a.href });
    return null;
  },
  type({ text }) { for (const ch of text) insertText(ch); return null; },
  press({ key }) {
    const win = dom.window;
    const el = win.document.activeElement || win.document.body;
    el.dispatchEvent(new win.KeyboardEvent('keydown', { key, bubbles: true }));
    if (key === 'Backspace' && 'value' in el) { el.value = el.value.slice(0, -1); el.dispatchEvent(new win.InputEvent('input', { bubbles: true })); }
    el.dispatchEvent(new win.KeyboardEvent('keyup', { key, bubbles: true }));
    return null;
  },
  scroll({ x, y }) { scrollTo(x, y); return null; },
  viewport({ w, h, s }) { view = { w, h, s }; return null; },
  size({ full }) { return { w: view.w, h: full ? Math.max(view.h, rows(dom.window).size * 30 + 16) : view.h, s: view.s }; },
};

load('', 'about:blank');
const rl = readline.createInterface({ input: process.stdin });
let chain = Promise.resolve();
rl.on('line', (line) => {
  chain = chain.then(async () => {
    let msg;
    try { msg = JSON.parse(line); } catch (e) { process.stdout.write(JSON.stringify({ err: 'bad json', kind: 'Parse' }) + '\n'); return; }
    try {
      const v = await ops[msg.op](msg);
      process.stdout.write(JSON.stringify({ ok: v === undefined ? null : v }) + '\n');
    } catch (e) {
      process.stdout.write(JSON.stringify({ err: String(e && e.message || e), kind: e && e.kind || 'Script' }) + '\n');
    }
  });
});
rl.on('close', () => process.exit(0));
