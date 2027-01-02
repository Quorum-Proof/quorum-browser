'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { make, check, seal } = require('../app/lib/rerun.cjs');
const { sha, verifyReceipt } = require('../app/lib/tieout.cjs');
const { fixture, loadRows } = require('../scripts/rerun-demo.cjs');
const { pub, receipt } = fixture();
const one = receipt(1), two = receipt(2), three = receipt(3);
const run = (later, earlier = one) => make(earlier, later, pub);
const id = x => [x.key, x.line, x.field, x.copy || 1].join('/');
const customer = 'INV|10424//customer/1';
const find = (rows, key = customer) => rows.find(r => id(r) === key);
const label = (result, key) => result.rows.find(r => r.id === key).label;

test('equal totals isolate the five affected rows with four original values on each side', () => {
  const v = run(two);
  assert.equal(v.answer, 'HOLD');
  assert.equal(v.comparable, true);
  assert.deepEqual(v.bar.codes, ['RUNTIME_NOT_PASSED']);
  for (const s of [v.from, v.to]) assert.deepEqual([s.open, s.covered, s.outside], [4, 46, 28]);
  assert.equal(v.counts.held, 41);
  assert.equal(v.counts.outside, 28);
  assert.equal(v.rows.length, 74);
  assert.deepEqual(v.rows.filter(x => !['held', 'outside'].includes(x.label)).map(x => [x.id, x.label]), [
    ['//open total/1', 'moved'], ['//total amount/1', 'moved'], ['CM|2203//amount/1', 'new'],
    ['INV|10422//amount/1', 'cleared'], [customer, 'still_open']
  ]);
  const fixed = v.rows.find(x => x.label === 'cleared');
  assert.deepEqual(fixed.from, ['1234.5 USD', '1234.5 USD', '1234.5 USD', '1234.03 USD']);
  assert.deepEqual(fixed.to, Array(4).fill('1234.5 USD'));
  const clean = run(three, two);
  assert.deepEqual([clean.answer, clean.counts.cleared, clean.counts.held, clean.counts.outside], ['PASS', 4, 42, 28]);
  assert.equal(seal(v), seal(run(two)));
  assert.deepEqual(check(one, two, pub, seal(v)), v);
});

test('46 single changes land exactly once, 42 new and 4 moved. Reordered control stays quiet', () => {
  const original = verifyReceipt(one, pub);
  const control = run(receipt(2, { rows: loadRows(1).reverse() }));
  assert.deepEqual([control.counts.new, control.counts.cleared, control.counts.still_open], [0, 0, 4]);
  let fresh = 0, moved = 0;
  for (const [i, row] of original.rows.entries()) {
    if (!row.books) continue;
    const rows = loadRows(1);
    rows[i].books.right = ({ date: '2028-01-01', customer: 'C|7777' })[row.field] || '987654';
    const result = run(receipt(2, { rows }));
    const delta = result.rows.filter(x => ['moved', 'new'].includes(x.label));
    assert.deepEqual(delta.map(x => [x.id, x.label]), [[id(row), row.ties ? 'new' : 'moved']]);
    fresh += result.counts.new;
    moved += result.counts.moved;
  }
  assert.deepEqual([fresh, moved], [42, 4]);
});

test('Browser decimal equivalence, genuinely restated values and separate copies', () => {
  const rows = loadRows(1);
  find(rows, 'INV|10422//amount/1').books.right = '1234.030 USD';
  assert.equal(run(receipt(2, { rows })).counts.still_open, 4);
  const r = find(rows, 'INV|10421//amount/1');
  r.left = r.right = r.books.left = r.books.right = '9.5 USD';
  assert.equal(run(receipt(2, { rows })).counts.restated, 1);
  const copy = { ...structuredClone(r), copy: 2 };
  rows.push(copy);
  const from = receipt(1, { rows });
  copy.books.right = '9.6 USD';
  const later = run(receipt(2, { rows }), from);
  assert.equal(label(later, 'INV|10421//amount/2'), 'new');
  assert.equal(label(later, 'INV|10421//amount/1'), 'held');
  for (const bad of [1, 0, '2', 3, null]) {
    copy.copy = bad;
    assert.throws(() => run(receipt(2, { rows })), /INVALID_COPY/);
  }
});

test('coverage loss, wider coverage, substitution at equal totals, missing records and additions all hold', () => {
  const cases = [
    [rows => { find(rows).books = null; }, 'left_check', 'COVERAGE_LOST'],
    [rows => { rows.splice(rows.indexOf(find(rows)), 1); }, 'gone', 'ROW_SET_CHANGED'],
    [rows => { rows.splice(0, 1); }, 'dropped', 'COVERAGE_LOST'],
    [rows => { rows.splice(2, 1); }, 'outside_removed', 'ROW_SET_CHANGED'],
    [rows => { rows[2].books = { left: rows[2].left, right: rows[2].right }; }, 'now_covered', 'COVERAGE_GAINED'],
    [rows => { rows[2].books = { left: rows[2].left, right: '2027-12-30' }; }, 'found_by_wider_check', 'COVERAGE_GAINED'],
    [rows => { rows.push({ ...rows[0], key: 'INV|7777' }); }, 'added', 'ROW_SET_CHANGED'],
    [rows => { rows.push({ ...rows[0], key: 'INV|7777', right: 'C|7777' }); }, 'new_document_open', 'ROW_SET_CHANGED']
  ];
  for (const [edit, name, code] of cases) {
    const rows = loadRows(3);
    edit(rows);
    const v = run(receipt(3, { rows }));
    assert.equal(v.answer, 'HOLD');
    assert.equal(v.comparable, false);
    assert.ok(v.bar.codes.includes(code));
    assert.equal(v.counts[name], 1);
    assert.equal(v.counts.cleared, 0);
  }
  const swapped = loadRows(3);
  find(swapped).books = null;
  swapped[2].books = { left: swapped[2].left, right: swapped[2].right };
  const v = run(receipt(3, { rows: swapped }));
  assert.deepEqual([v.to.covered, v.to.open, v.to.outside, v.answer], [46, 0, 28, 'HOLD']);
  assert.deepEqual(v.bar.coverage_lost, [customer]);
  assert.deepEqual(v.bar.coverage_gained, ['INV|10421//due/1']);
  assert.equal(v.counts.cleared, 0);
  assert.equal(run(three).answer, 'PASS');
});

test('same run, reversed order, wrong key, other check, manifest or workspace are rejected', () => {
  const request = JSON.parse(JSON.parse(one).request);
  for (const [input, code] of [
    [one, /SAME_RUN/], [receipt(1), /OUT_OF_ORDER/],
    [receipt(3, { request: { request: request.request } }), /SAME_RUN/],
    [receipt(3, { answer: { job: JSON.parse(one).job } }), /SAME_RUN/],
    [fixture().receipt(3), /INVALID_RECEIPT_OR_KEY/],
    [receipt(3, { request: { check: 'unrelated' } }), /CHECK_CHANGED/],
    [receipt(3, { request: { manifest: sha('different') } }), /DEFINITION_CHANGED/],
    [receipt(3, { context: { workspace: 'rerun-sample' } }), /WORKSPACE_CHANGED/],
    [receipt(3, { context: { workspace: 'not-a-sample' } }), /SAMPLE_ONLY/]
  ]) assert.throws(() => run(input), code);
  assert.throws(() => run(one, two), /OUT_OF_ORDER/);
  assert.throws(() => make(one, two, fixture().pub), /INVALID_RECEIPT_OR_KEY/);
  assert.throws(() => run('not json'), /INVALID_RECEIPT_OR_KEY/);
  assert.throws(() => run(two + ' '), /INVALID_RECEIPT_OR_KEY/);
});

test('both pages, policies, check counts and the runtime verdict matter even at zero open', () => {
  for (const [option, code] of [
    [{ context: { unread: { left: 0, right: 1 } } }, 'NOT_FULLY_READ'],
    [{ context: { policy: 6 } }, 'POLICY_ROLLED_BACK'],
    [{ context: { policy: 8 } }, 'POLICY_VERSION_CHANGED'],
    [{ context: { policy_sha256: sha('new policy') } }, 'POLICY_CHANGED'],
    [{ context: { browser: '0.2.1' } }, 'BROWSER_CHANGED'],
    [{ evidence: { checks_total: 9, checks_passed: 9 } }, 'FEWER_CHECKS'],
    [{ evidence: { checks_total: 11, checks_passed: 11 } }, 'MORE_CHECKS'],
    [{ evidence: { checks_total: undefined, checks_passed: undefined } }, 'CHECK_COUNTS_MISSING'],
    [{ answer: { passed: false } }, 'RUNTIME_NOT_PASSED']
  ]) {
    const v = run(receipt(3, option));
    assert.equal(v.to.open, 0);
    assert.equal(v.answer, 'HOLD');
    assert.deepEqual(v.bar.codes, [code]);
    if (code !== 'RUNTIME_NOT_PASSED') assert.equal(v.counts.cleared, 0);
  }
  const part = receipt(1, { context: { unread: { left: 1, right: 0 } } });
  assert.equal(run(three, part).answer, 'HOLD');
  assert.equal(run(three).answer, 'PASS');
});

test('reject incomplete context, malformed signed values and inconsistent evidence', () => {
  for (const context of [{ unread: {} }, { policy: null }, { policy_sha256: undefined }, { screens: null }])
    assert.throws(() => run(receipt(3, { context })), /INVALID_CONTEXT/);
  for (const evidence of [{ passed: true }, { checks_total: '10' }, { checks_passed: 11 },
    { checks_passed: undefined }, { checks_passed: 8 }, { checks_total: 0 }])
    assert.throws(() => run(receipt(3, { evidence })), /INVALID_CHECK_COUNTS/);
  for (const [edit, code] of [[{ key: 'A/B' }, /INVALID_ID/], [{ left: null, right: null }, /INVALID_SCREEN_VALUES/],
    [{ left: 'bad text' }, /INVALID_SCREEN_VALUES/]]) {
    const rows = loadRows(3);
    Object.assign(rows[0], edit);
    assert.throws(() => run(receipt(3, { rows })), code);
  }
});

test('replay links exact receipt bytes and recomputes history, including the predecessor digest', () => {
  const link = { from: one, to: two, report: seal(run(two)) };
  const report = make(two, three, pub, [link]);
  assert.equal(report.prev_rerun_sha256, sha(link.report));
  assert.equal(check(two, three, pub, seal(report), [link]).answer, 'PASS');
  assert.throws(() => check(two, three, pub, seal(report)), /REPORT_CHANGED/);
  assert.throws(() => make(one, three, pub, [link]), /BROKEN_CHAIN/);
  assert.throws(() => make(two, three, pub, [{ ...link, report: link.report + ' ' }]), /HISTORY_CHANGED/);
  assert.throws(() => check(two, three, pub, seal({ ...report, prev_rerun_sha256: sha('wrong') }), [link]), /REPORT_CHANGED/);
  assert.throws(() => check(one, two, pub, link.report.replace('HOLD', 'PASS')), /REPORT_CHANGED/);
});

test('runtime and demo import only local receipt code, built-ins for files, paths and Node crypto', () => {
  for (const file of ['app/lib/rerun.cjs', 'app/lib/tieout.cjs', 'scripts/rerun.cjs', 'scripts/rerun-demo.cjs']) {
    const text = fs.readFileSync(path.join(__dirname, '..', file), 'utf8');
    assert.doesNotMatch(text, /\b(?:fetch|import|WebSocket|XMLHttpRequest)\s*\(|PRIVATE\s+KEY/);
    for (const [, name] of text.matchAll(/require\(['"]([^'"]+)['"]\)/g)) {
      assert.ok(['node:crypto', 'node:fs', 'node:path', './tieout.cjs', './rerun.cjs',
        '../app/lib/tieout.cjs', '../app/lib/rerun.cjs', '../tests/fixtures/rerun.json'].includes(name), name);
    }
  }
});

test('UTC seconds and variable fractions survive verification and retain exact order', () => {
  const instant = '2028-02-29T23:59:59';
  const at = suffix => receipt(3, { request: { asked: instant + suffix + 'Z' } });
  const seconds = at('');
  for (const suffix of ['.1', '.099', '.0010', '.000001', '.000000001', '.00000000000001']) {
    const later = at(suffix);
    const v = run(later, seconds);
    assert.equal(v.to.asked, instant + suffix + 'Z');
    assert.equal(v.answer, 'PASS');
    assert.throws(() => run(seconds, later), /OUT_OF_ORDER/);
  }
  assert.equal(run(at('.1234567891'), at('.123456789')).answer, 'PASS');
  assert.throws(() => run(at('.12345000'), at('.12345')), /OUT_OF_ORDER/);
  assert.throws(() => run(at('.000'), seconds), /OUT_OF_ORDER/);
  for (const issued of ['2027-03-15T15:00:00Z', '2027-03-15T15:00:00.123456789Z']) {
    const later = receipt(2, { answer: { issued } });
    assert.equal(verifyReceipt(later, pub).broken, 4);
    assert.equal(run(later).counts.cleared, 1);
  }
});

test('reject normalized calendar errors, non-UTC input and times outside the exact answer window', () => {
  for (const bad of ['2027-02-29T15:00:00Z', '2027-04-31T15:00:00.000Z',
    '2027-03-15T24:00:00Z', '2027-03-15 15:00:00Z', '2027-03-15T16:00:00+01:00']) {
    const later = receipt(2, { request: { asked: bad } });
    assert.throws(() => run(later), /INVALID_RUN/);
  }
  for (const issued of ['2027-03-15T15:15:00.000001Z', '2027-03-15T15:00:00+00:01']) {
    const later = receipt(2, { answer: { issued } });
    assert.throws(() => run(later), /INVALID_RUN/);
  }
  const request = { asked: '2027-03-15T15:00:00.123456Z' };
  const answerAt = issued => receipt(2, { request, answer: { issued } });
  assert.throws(() => run(answerAt('2027-03-15T14:59:00.123455Z')), /INVALID_RUN/);
  for (const boundary of ['2027-03-15T14:59:00.123456Z', '2027-03-15T15:15:00.123456Z'])
    assert.equal(run(answerAt(boundary)).counts.cleared, 1);
});

test('clean additions can pass separately from scope equivalence and never certify a simultaneous fix', () => {
  const rows = loadRows(3);
  rows.push(...rows.slice(0, 4).map(r => ({ ...r, key: 'INV|99999' })));
  const later = receipt(4, { rows });
  const result = run(later, three);
  assert.equal(result.schema, 'quorumproof.rerun-strict/1');
  assert.deepEqual([result.answer, result.comparable, result.counts.cleared], ['PASS', false, 0]);
  assert.deepEqual([result.counts.added, result.bar.added.length], [3, 4]);
  assert.deepEqual(result.bar.coverage_gained, []);
  assert.deepEqual(result.bar.coverage_lost, []);
  assert.deepEqual(result.bar.codes, []);
  assert.deepEqual(result.bar.notes, ['ROW_SET_CHANGED']);
  const mixed = run(later, two);
  assert.deepEqual([mixed.answer, mixed.counts.cleared, mixed.counts.unconfirmed], ['HOLD', 0, 4]);
  assert.ok(mixed.bar.codes.includes('ROW_SET_CHANGED'));
  rows.at(-1).books = { ...rows.at(-1).books, right: '1 USD' };
  const open = run(receipt(4, { rows }), three);
  assert.deepEqual([open.answer, open.counts.new_document_open], ['HOLD', 1]);
});

test('covered type and field apply to added documents, lines, copies and bare account numbers', () => {
  for (const [source, extra] of [[0, { key: 'INV|99999' }], [0, { key: 'INV|99999', line: '1' }],
    [0, { copy: 2 }], [loadRows(3).findIndex(x => x.field === 'debit'), { key: '9999' }]]) {
    const rows = loadRows(3);
    const outside = { ...rows[source], ...extra, books: null };
    rows.push(outside);
    const v = run(receipt(4, { rows }), three);
    assert.deepEqual([v.answer, v.to.open, v.counts.cleared], ['HOLD', 0, 0]);
    assert.deepEqual(v.bar.coverage_lost, [id(outside)]);
    assert.ok(v.bar.codes.includes('COVERAGE_LOST'));
    assert.equal(label(v, id(outside)), 'outside');
  }
});

test('wider checks disclose gains and do not erase previous type obligations or open differences', () => {
  const rows = loadRows(3);
  const dues = rows.filter(r => r.field === 'due' && r.key.startsWith('INV|'));
  for (const d of dues) d.books = { left: d.left, right: d.right };
  const wider = receipt(4, { rows });
  const result = run(wider, three);
  assert.equal(result.answer, 'PASS');
  assert.equal(result.comparable, false);
  assert.deepEqual(result.bar.notes, ['COVERAGE_GAINED']);
  assert.deepEqual(result.bar.coverage_gained, dues.map(id).sort());
  assert.equal(run(wider, two).counts.unconfirmed, 4);
  const another = { ...dues[0], key: 'INV|99999', books: null };
  rows.push(another);
  const lost = run(receipt(5, { rows }), wider);
  assert.deepEqual(lost.bar.coverage_lost, [id(another)]);
  assert.equal(lost.answer, 'HOLD');
  const partial = loadRows(3);
  partial[2].books = { left: partial[2].left, right: partial[2].right };
  const repeated = run(receipt(5, { rows: partial }), receipt(4, { rows: partial }));
  assert.equal(repeated.answer, 'HOLD');
  assert.deepEqual(repeated.bar.coverage_lost, dues.slice(1).map(id).sort());
});

test('strict output rejects other schema identifiers and records every row without waivers', () => {
  const r = run(two);
  assert.equal(r.schema, 'quorumproof.rerun-strict/1');
  assert.equal(r.rows.length, 74);
  assert.equal(Object.hasOwn(r, 'dispositions'), false);
  assert.throws(() => check(one, two, pub, seal({ ...r, schema: 'quorumproof.rerun/1' })), /REPORT_CHANGED/);
});

test('new rows never bypass evidence, policy, page, runtime, removal or field checks', () => {
  const rows = loadRows(3);
  rows.push({ ...rows[0], key: 'INV|99999' });
  for (const [option, code] of [
    [{ context: { unread: { left: 1, right: 0 } } }, 'NOT_FULLY_READ'],
    [{ context: { policy: 6 } }, 'POLICY_ROLLED_BACK'],
    [{ context: { policy: 8 } }, 'POLICY_VERSION_CHANGED'],
    [{ context: { policy_sha256: sha('other') } }, 'POLICY_CHANGED'],
    [{ context: { browser: '0.2.1' } }, 'BROWSER_CHANGED'],
    [{ evidence: { checks_passed: 9, checks_total: 9 } }, 'FEWER_CHECKS'],
    [{ evidence: { checks_passed: 11, checks_total: 11 } }, 'MORE_CHECKS'],
    [{ evidence: { checks_passed: undefined, checks_total: undefined } }, 'CHECK_COUNTS_MISSING'],
    [{ answer: { passed: false } }, 'RUNTIME_NOT_PASSED']
  ]) {
    const v = run(receipt(4, { rows, ...option }), three);
    assert.equal(v.answer, 'HOLD');
    assert.ok(v.bar.codes.includes(code));
    assert.equal(v.counts.cleared, 0);
  }
  const swapped = run(receipt(4, { rows: rows.slice(1) }), three);
  assert.equal(swapped.answer, 'HOLD');
  assert.equal(swapped.to.covered, swapped.from.covered);
  assert.deepEqual(swapped.bar.coverage_lost_fields, ['INV/customer']);
  rows.at(-1).books = null;
  const outside = run(receipt(4, { rows }), three);
  assert.deepEqual(outside.bar.coverage_lost_fields, ['INV/customer']);
  const { describe } = require('../scripts/rerun.cjs');
  assert.match(describe(outside), /Coverage lost: INV\|99999\/\/customer\/1/);
});

test('replaying reduced coverage never erases a previously checked total', () => {
  const total = '//total amount/1';
  for (const remove of [false, true]) {
    const rows = loadRows(3);
    const old = find(rows, total);
    if (remove) rows.splice(rows.indexOf(old), 1);
    else old.books = null;
    const history = [];
    let from = two;
    for (const n of [3, 4, 5]) {
      const to = receipt(n, { rows });
      const r = make(from, to, pub, history);
      assert.equal(r.answer, 'HOLD');
      assert.equal(r.comparable, false);
      assert.ok(r.bar.codes.includes('COVERAGE_LOST'));
      assert.deepEqual(r.bar.coverage_lost, [total]);
      assert.deepEqual(r.bar.coverage_lost_fields, ['total/total amount']);
      assert.ok(require('../scripts/rerun.cjs').describe(r).includes(total));
      history.push({ from, to, report: seal(r) });
      from = to;
    }
    const restored = make(from, receipt(6), pub, history);
    assert.deepEqual(restored.bar.coverage_lost, []);
    assert.equal(restored.counts.cleared, 0);
    assert.equal(restored.answer, 'PASS');
    assert.equal(make(three, receipt(4), pub).answer, 'PASS');
  }
});

test('text accounts for discrepancies in added documents and wider checks', () => {
  const { describe } = require('../scripts/rerun.cjs');
  const rows = loadRows(3);
  rows.push({ ...rows[0], key: 'INV|7777', right: 'C|7777' });
  rows[2].books = { left: rows[2].left, right: '2027-12-30' };
  const r = make(three, receipt(4, { rows }), pub);
  assert.equal(r.to.open, 2);
  assert.match(describe(r), /1 new document open, 1 found by wider checks/);
});

test('CLI saves and rechecks chained reports with an external sample public key', t => {
  const { spawnSync } = require('node:child_process');
  const tmp = fs.mkdtempSync(path.join(require('node:os').tmpdir(), 'rerun-example-'));
  t.after(() => fs.rmSync(tmp, { recursive: true, force: true }));
  for (const [name, value] of Object.entries({ one, two, three, pub })) {
    fs.writeFileSync(path.join(tmp, name), value, { flag: 'wx', mode: 0o600 });
  }
  const runCLI = (expected, ...args) => {
    const cmd = path.resolve(__dirname, '../scripts/rerun.cjs');
    const p = spawnSync(process.execPath, [cmd, ...args], { cwd: tmp, encoding: 'utf8' });
    assert.equal(p.status, expected, p.stderr);
    return p.stdout;
  };
  assert.match(runCLI(3, 'make', 'one', 'two', 'pub', '--out', 'a'), /HOLD/);
  runCLI(3, 'check', 'a', 'pub');
  assert.match(runCLI(0, 'make', 'two', 'three', 'pub', '--out', 'b', '--prev', 'a'), /PASS/);
  runCLI(0, 'check', 'b', 'pub', '--prev', 'a');
  runCLI(1, 'check', 'b', 'pub');
  runCLI(2, 'check');
});
