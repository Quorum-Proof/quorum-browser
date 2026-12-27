'use strict';
// A stand-in using invented values. No Runtime, installed policy, customer or saved secret.
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const { join, seal, sha } = require('../app/lib/tieout.cjs');
const { write, save, load, describe } = require('./rerun.cjs');
const sample = require('../tests/fixtures/rerun.json');
function loadRows(load) {
  const rows = structuredClone(sample);
  const books = (id, field) => rows.find(r => r.key === id && r.field === field).books;
  if (load >= 2) {
    books('INV|10422', 'amount').right = '1234.5 USD';
    books('CM|2203', 'amount').right = load === 2 ? '250 USD' : '-250 USD';
    for (const field of ['total amount', 'open total'])
      books('', field).right = load === 2 ? '38226.5 USD' : '37726.5 USD';
  }
  if (load >= 3) books('INV|10424', 'customer').right = 'C|1004';
  return rows;
}
function fixture() {
  const { publicKey, privateKey } = crypto.generateKeyPairSync('ed25519');
  const pub = publicKey.export({ type: 'spki', format: 'der' }).toString('base64');
  function receipt(load, { rows = loadRows(load), request = {}, context = {}, evidence = {}, answer = {} } = {}) {
    const claims = rows.map(({ books, ...claim }) => claim);
    const books = rows.map(x => x.books);
    const asked = new Date(Date.UTC(2027, 2, 1 + 14 * (load - 1), 15)).toISOString();
    const q = {
      version: 2, check: 'erp-cutover', manifest: sha('synthetic rerun definition v1'),
      request: crypto.randomBytes(16).toString('hex'), asked,
      context: {
        workspace: 'cutover-rehearsal', policy: 7, policy_sha256: sha('sample policy ' + pub),
        browser: '0.2.0', screens: {
          left: sha(JSON.stringify(claims.map(c => c.left))),
          right: sha(JSON.stringify(claims.map(c => c.right)))
        }, unread: { left: 0, right: 0 }, ...context
      }, claims, ...request
    };
    const text = JSON.stringify(q);
    const body = JSON.stringify({
      product: 'QuorumProof Runtime', version: 2, check: q.check, manifest: q.manifest,
      request_sha256: sha(text), job: 'j-demo-' + q.request.slice(0, 16), issued: q.asked,
      passed: load >= 3, evidence: {
        bundle_sha256: sha('stand-in ' + JSON.stringify(books)), chain_head_sha256: sha('stand-in ' + text),
        checks_passed: load >= 3 ? 10 : 8, checks_total: 10, ...evidence
      }, rows: books, ...answer
    });
    const signature = crypto.sign(null, Buffer.from(body), privateKey).toString('base64');
    return seal(join(text, { body, signature }, publicKey));
  }
  return { pub, receipt };
}
function demo(dir) {
  const { pub, receipt } = fixture();
  const one = receipt(1), two = receipt(2), three = receipt(3);
  const less = loadRows(3);
  less.find(x => x.key === 'INV|10424' && x.field === 'customer').books = null;
  const reduced = receipt(3, { rows: less });
  fs.mkdirSync(dir, { mode: 0o700 });
  write(dir, 'result-key.txt', pub + '\n');
  for (const [i, file] of [one, two, three, reduced].entries()) {
    write(dir, ['load-1', 'load-2', 'load-3', 'reduced'][i] + '.json', file);
  }
  const folder = name => path.join(dir, name);
  const first = save(folder('first'), one, two, pub);
  const second = save(folder('second'), two, three, pub, [load(folder('first'))]);
  const blocked = save(folder('reduced'), two, reduced, pub);
  return [first, second, blocked];
}
if (require.main === module) {
  if (process.argv.length !== 3) {
    console.error('node scripts/rerun-demo.cjs NEW_DIR');
    process.exitCode = 2;
  } else {
    try { for (const r of demo(process.argv[2])) console.log(describe(r)); }
    catch (e) {
      console.error(e.code === 'EEXIST' ? 'Choose a fresh directory.' : 'Could not build sample.');
      process.exitCode = 1;
    }
  }
}
module.exports = { fixture, loadRows, demo };
