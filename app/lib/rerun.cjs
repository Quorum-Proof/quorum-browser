'use strict';
// Only the Browser verifier may turn bytes into a receipt. Never accept a supplied verdict.
const { KIND, sameValue, seal, sha, verifyReceipt } = require('./tieout.cjs');
const hex = /^[0-9a-f]{64}$/;
const matches = (re, s) => typeof s === 'string' && re.test(s);
const count = n => Number.isSafeInteger(n) && n >= 0;
// Validate the calendar without allowing Date to normalize an invalid day or 24:00.
// Compare subsecond digits as decimals, including precision beyond milliseconds.
function utc(text) {
  const m = typeof text === 'string' &&
    /^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})(?:\.(\d+))?Z$/.exec(text);
  expect(m, 'INVALID_RUN');
  const whole = m[1] + '.000Z', time = Date.parse(whole);
  expect(Number.isFinite(time) && new Date(time).toISOString() === whole, 'INVALID_RUN');
  const digits = m[2] || '';
  let end = digits.length;
  while (end && digits[end - 1] === '0') end--;
  return { time, fraction: digits.slice(0, end) };
}
function order(a, b, offset = 0) {
  return a.time - b.time - offset ||
    (a.fraction === b.fraction ? 0 : a.fraction < b.fraction ? -1 : 1);
}
function expect(condition, code) {
  if (!condition) throw Error(code);
}
function indexRows(claims, rows) {
  expect(Array.isArray(claims) && claims.length > 0 && claims.length <= 5000, 'INVALID_SIZE');
  const seen = new Map(), index = new Map();
  for (const [i, row] of rows.entries()) {
    const c = claims[i], { key, line = '', field, copy = 1 } = c;
    expect(matches(/^[A-Z0-9|]{0,60}$/, key) && matches(/^[A-Z0-9|]{0,60}$/, line) &&
      typeof field === 'string' && Object.hasOwn(KIND, field), 'INVALID_ID');
    const base = [key, line, field].join('/');
    expect(copy === (seen.get(base) || 0) + 1, 'INVALID_COPY');
    seen.set(base, copy);
    expect([c.left, c.right].every(x => x === null || matches(KIND[field], x)) &&
      (c.left !== null || c.right !== null), 'INVALID_SCREEN_VALUES');
    index.set(base + '/' + copy, row);
  }
  return index;
}
function readRun(file, key) {
  let v;
  try { v = verifyReceipt(file, key); }
  catch { throw Error('INVALID_RECEIPT_OR_KEY'); }
  const q = JSON.parse(v.request), a = JSON.parse(v.result.body), c = q.context;
  expect(matches(hex, a.evidence.bundle_sha256) && matches(hex, a.evidence.chain_head_sha256), 'INVALID_EVIDENCE');
  const asked = utc(q.asked), issued = utc(a.issued);
  // The verifier has already checked the window at millisecond precision.
  expect(order(issued, asked, -60000) >= 0 && order(issued, asked, 900000) <= 0, 'INVALID_RUN');
  expect(q.version === 2 && matches(/^[a-z0-9][a-z0-9-]{0,47}$/, q.check) &&
    matches(hex, q.manifest) && matches(/^[a-f0-9]{32}$/, q.request) &&
    typeof a.job === 'string', 'INVALID_RUN');
  expect(['cutover-rehearsal', 'rerun-sample'].includes(c?.workspace), 'SAMPLE_ONLY');
  expect(count(c.policy) && matches(hex, c.policy_sha256) && matches(hex, c.screens?.left) &&
    matches(hex, c.screens?.right) && count(c.unread?.left) && count(c.unread?.right) &&
    matches(/^[0-9A-Za-z.+-]{1,64}$/, c.browser), 'INVALID_CONTEXT');
  const { checks_total: total, checks_passed: passed } = a.evidence;
  // The minimal Browser stand-in has no check counts. Missing never means zero.
  expect(!Object.hasOwn(a.evidence, 'passed') &&
    ((total === undefined && passed === undefined) ||
      (count(total) && total > 0 && count(passed) && passed <= total &&
       (!a.passed || total === passed))), 'INVALID_CHECK_COUNTS');
  return {
    asked, request: q.request, index: indexRows(q.claims, v.rows),
    info: {
      receipt_sha256: sha(file), job: v.job, asked: q.asked, check: q.check, manifest: q.manifest,
      workspace: c.workspace, policy: c.policy, policy_sha256: c.policy_sha256, browser: c.browser,
      screens: { left: c.screens.left, right: c.screens.right }, complete: v.complete,
      covered: v.values, outside: v.outside, open: v.broken,
      runtime_passed: a.passed, checks_total: total ?? null, checks_passed: passed ?? null
    }
  };
}
const state = r => !r ? 'absent' : r.ties === null ? 'outside' : r.ties ? 'tied' : 'open';
const values = r => r ? [r.left, r.right, r.books?.left ?? null, r.books?.right ?? null] : null;
const covered = s => s === 'tied' || s === 'open';
function transition(before, after, from, to) {
  if (after === 'absent') return before === 'open' ? 'gone' : before === 'tied' ? 'dropped' : 'outside_removed';
  if (after === 'outside') return covered(before) ? 'left_check' : 'outside';
  if (before === 'outside') return after === 'open' ? 'found_by_wider_check' : 'now_covered';
  if (before === 'absent') return after === 'open' ? 'new_document_open' : 'added';
  if (before !== after) return after === 'open' ? 'new' : 'cleared';
  const same = from.every((v, i) => sameValue(v, to[i]));
  return before === 'open' ? (same ? 'still_open' : 'moved') : (same ? 'held' : 'restated');
}
// Synthetic Browser keys use TYPE|number, bare IDs (ledger) or an empty key (totals).
// A different document, line or occurrence cannot escape an earlier field obligation.
function fieldScope({ key, field }) {
  const type = !key ? 'total' : key.includes('|') ? key.split('|', 1)[0] : 'bare';
  return type + '/' + field;
}
function compare(earlier, later, previous, obligations) {
  const from = earlier.info, to = later.info;
  expect(from.receipt_sha256 !== to.receipt_sha256 && from.job !== to.job &&
    earlier.request !== later.request, 'SAME_RUN');
  expect(order(earlier.asked, later.asked) < 0, 'OUT_OF_ORDER');
  expect(from.workspace === to.workspace, 'WORKSPACE_CHANGED');
  expect(from.check === to.check, 'CHECK_CHANGED');
  expect(from.manifest === to.manifest, 'DEFINITION_CHANGED');
  const codes = [], notes = [], lost = [], gained = [], removed = [], added = [];
  if (!from.complete || !to.complete) codes.push('NOT_FULLY_READ');
  if (!from.checks_total || !to.checks_total) codes.push('CHECK_COUNTS_MISSING');
  else if (from.checks_total !== to.checks_total)
    codes.push(to.checks_total < from.checks_total ? 'FEWER_CHECKS' : 'MORE_CHECKS');
  if (from.policy !== to.policy) codes.push(to.policy < from.policy ? 'POLICY_ROLLED_BACK' : 'POLICY_VERSION_CHANGED');
  if (from.policy_sha256 !== to.policy_sha256) codes.push('POLICY_CHANGED');
  if (from.browser !== to.browser) codes.push('BROWSER_CHANGED');
  // Rebuild obligations from the verified inputs of this chain only. A missing
  // row is still required even when neither side of the current pair lists it.
  for (const [id, row] of earlier.index) {
    if (covered(state(row))) obligations.set(id, fieldScope(row));
  }
  const required = new Set(obligations.values()), lostFields = new Set();
  const ids = [...new Set([...earlier.index.keys(), ...later.index.keys()])].sort();
  const rows = ids.map(id => {
    const a = earlier.index.get(id), b = later.index.get(id);
    const before = state(a), after = state(b);
    if (!a) added.push(id);
    if (!b) removed.push(id);
    const scope = fieldScope(b || a);
    if (after === 'outside' && required.has(scope)) obligations.set(id, scope);
    // An added invoice under an existing check is new data, not a wider check.
    if (covered(after) && (before === 'outside' || (!a && !required.has(scope)))) gained.push(id);
    const left = values(a), right = values(b);
    return { id, label: transition(before, after, left, right), before, after, from: left, to: right };
  });
  for (const [id, scope] of obligations) {
    if (covered(state(later.index.get(id)))) continue;
    lost.push(id);
    lostFields.add(scope);
  }
  lost.sort();
  if (lost.length) codes.push('COVERAGE_LOST');
  // Pure additions can pass, but cannot establish a fix across different scopes.
  // Keep scope changes blocking whenever a prior difference needs confirmation.
  const scopeChanges = removed.length || from.open ? codes : notes;
  if (gained.length) scopeChanges.push('COVERAGE_GAINED');
  if (removed.length || added.length) scopeChanges.push('ROW_SET_CHANGED');
  const comparable = !codes.length && !notes.length;
  if (!to.runtime_passed) codes.push('RUNTIME_NOT_PASSED');
  const counts = {
    cleared: 0, new: 0, still_open: 0, moved: 0, held: 0, restated: 0, outside: 0,
    left_check: 0, gone: 0, dropped: 0, now_covered: 0, found_by_wider_check: 0,
    added: 0, new_document_open: 0, outside_removed: 0, unconfirmed: 0
  };
  for (const row of rows) {
    if (!comparable && row.label === 'cleared') row.label = 'unconfirmed';
    counts[row.label]++;
  }
  return {
    schema: 'quorumproof.rerun-strict/1', check: from.check, from, to,
    prev_rerun_sha256: previous, comparable,
    bar: { codes, notes, coverage_lost: lost, coverage_lost_fields: [...lostFields].sort(),
      coverage_gained: gained, removed, added },
    counts, answer: codes.length || to.open ? 'HOLD' : 'PASS', rows
  };
}
// Replay every supplied link. A prior output alone is not a trusted input.
function make(from, to, key, history = []) {
  const obligations = new Map();
  let previous = null, tail = null;
  for (const link of history) {
    expect(!tail || tail === link.from, 'BROKEN_CHAIN');
    const result = compare(readRun(link.from, key), readRun(link.to, key), previous, obligations);
    expect(seal(result) === link.report, 'HISTORY_CHANGED');
    previous = sha(link.report);
    tail = link.to;
  }
  expect(!tail || tail === from, 'BROKEN_CHAIN');
  return compare(readRun(from, key), readRun(to, key), previous, obligations);
}
function check(from, to, key, report, history = []) {
  const result = make(from, to, key, history);
  expect(seal(result) === report, 'REPORT_CHANGED');
  return result;
}
module.exports = { make, check, seal };
