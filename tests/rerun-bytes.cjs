'use strict';
// Optional slower replay. Check every position of the two sample files and the derived record.
const assert = require('node:assert/strict');
const { fixture } = require('../scripts/rerun-demo.cjs');
const { make, check, seal } = require('../app/lib/rerun.cjs');
const { receipt, pub } = fixture();
const a = receipt(1), b = receipt(2), report = seal(make(a, b, pub));
const original = [a, b, pub, report];
const replay = () => assert.equal(check(...original).answer, 'HOLD');
replay();
for (const index of [0, 1, 3]) {
  const args = original.slice(), bytes = Buffer.from(original[index]);
  let rejected = 0;
  for (let i = 0; i < bytes.length; i++) {
    bytes[i] ^= 1;
    args[index] = bytes.toString();
    bytes[i] ^= 1;
    assert.throws(() => check(...args), /INVALID_RECEIPT_OR_KEY|REPORT_CHANGED/);
    rejected++;
  }
  console.log(['from', 'to', '', 'rerun'][index], rejected, 'of', bytes.length, 'single-byte changes rejected');
}
replay();
console.log('Untouched replay passed before and after.');
