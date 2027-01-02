'use strict';
const { performance } = require('node:perf_hooks');
const assert = require('node:assert/strict');
const { make, seal } = require('../app/lib/rerun.cjs');
const { fixture, loadRows } = require('../scripts/rerun-demo.cjs');
const { pub, receipt } = fixture();
for (const size of [74, 5000]) {
  function sample(n) {
    const rows = loadRows(n);
    while (rows.length < size) rows.push({ ...rows[0], key: 'DEMO|' + rows.length });
    return receipt(n, { rows });
  }
  const a = sample(1), b = sample(2);
  const first = make(a, b, pub);
  assert.equal(first.rows.length, size);
  assert.equal(first.counts.held, size - 33);
  const expected = seal(first), times = [];
  for (let i = 0; i < 7; i++) {
    const start = performance.now();
    const current = seal(make(a, b, pub));
    times.push(performance.now() - start);
    assert.equal(current, expected);
  }
  times.sort((x, y) => x - y);
  console.log(process.platform, process.arch, process.version, size, 'rows, 7 in-memory verify + compare + serialize runs, median ms',
    times[3].toFixed(2), 'range', times[0].toFixed(2), 'to', times[6].toFixed(2), 'identical outputs');
}
