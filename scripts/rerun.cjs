'use strict';
// Offline companion to scripts/admin.cjs. No installed packages or Browser process.
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const { make, check, seal } = require('../app/lib/rerun.cjs');
const usage = [
  'node scripts/rerun.cjs make FROM TO PUBLIC_KEY --out NEW_DIR [--prev EARLIER_DIR ...]',
  'node scripts/rerun.cjs check DIR PUBLIC_KEY [--prev EARLIER_DIR ...]',
  'Use sample files only. Exit 0 PASS, 3 HOLD, 1 rejected, 2 usage.'
].join('\n');
function read(file, limit = 16 * 1024 * 1024) {
  const stat = fs.lstatSync(file);
  if (!stat.isFile() || stat.size > limit) throw Error('INVALID_FILE');
  const bytes = fs.readFileSync(file);
  if (bytes.length > limit || !Buffer.from(bytes.toString()).equals(bytes)) throw Error('INVALID_TEXT');
  return bytes.toString();
}
function publicKey(file) {
  const text = read(file, 4096).trim();
  const pem = /^-----BEGIN PUBLIC KEY-----\r?\n[A-Za-z0-9+/=\r\n]+\r?\n-----END PUBLIC KEY-----$/.test(text);
  const bytes = Buffer.from(text, 'base64');
  if (!pem && bytes.toString('base64') !== text) throw Error('INVALID_PUBLIC_KEY');
  const key = crypto.createPublicKey(pem ? text : { key: bytes, format: 'der', type: 'spki' });
  if (key.asymmetricKeyType !== 'ed25519') throw Error('INVALID_PUBLIC_KEY');
  return key;
}
function describe(r) {
  const c = r.counts;
  const lines = [
    'Synthetic rerun  |  ' + r.check + '  |  ' + r.answer,
    ...[r.from, r.to].map(v => v.asked + '   ' + v.open + ' open of ' + v.covered +
      ' covered, ' + v.outside + ' outside. Checks passed ' + (v.checks_passed ?? '?') +
      ' of ' + (v.checks_total ?? '?') + '.'),
    r.comparable ? 'Scope matches on the recorded checks.' : 'Scope mismatch or missing evidence. No fixes credited.',
    c.cleared + ' fixed, ' + c.new + ' new, ' + c.still_open + ' persistent, ' + c.moved + ' changed.',
    ...(c.new_document_open || c.found_by_wider_check || c.unconfirmed || c.left_check || c.gone || c.dropped
      ? [c.new_document_open + ' new document open, ' + c.found_by_wider_check + ' found by wider checks, ' +
        c.unconfirmed + ' unconfirmed fixes.',
        c.left_check + ' left the check, ' + c.gone + ' missing open rows, ' + c.dropped + ' missing tied rows.']
      : []),
    c.held + ' held, ' + c.restated + ' restated, ' + c.outside + ' outside in the row comparison.',
    ...r.bar.codes, ...r.bar.notes.map(note => 'Note: ' + note),
    ...r.bar.coverage_lost.map(id => 'Coverage lost: ' + id),
    'Each list shows left screen, right screen, left books, right books.'
  ];
  for (const row of r.rows) {
    if (['held', 'outside'].includes(row.label) && row.before === row.after) continue;
    lines.push(row.label + '   ' + row.id + '   ' + row.before + ' ' + JSON.stringify(row.from) +
      '   then   ' + row.after + ' ' + JSON.stringify(row.to));
  }
  return lines.join('\n') + '\n';
}
function load(dir) {
  const get = name => read(path.join(dir, name));
  return { from: get('from.receipt.json'), to: get('to.receipt.json'),
    report: get('rerun.json'), text: get('rerun.txt') };
}
function write(dir, name, value) {
  fs.writeFileSync(path.join(dir, name), value, { flag: 'wx', mode: 0o600 });
}
function save(dir, from, to, key, history = []) {
  const result = make(from, to, key, history);
  fs.mkdirSync(dir, { mode: 0o700 });
  write(dir, 'from.receipt.json', from);
  write(dir, 'to.receipt.json', to);
  write(dir, 'rerun.txt', describe(result));
  write(dir, 'rerun.json', seal(result));
  return inspect(dir, key, history);
}
function inspect(dir, key, history = []) {
  const link = load(dir);
  const result = check(link.from, link.to, key, link.report, history);
  if (link.text !== describe(result)) throw Error('TEXT_CHANGED');
  return result;
}
function main(argv) {
  const [cmd, ...args] = argv;
  if (cmd === '--help') { console.log(usage); return 0; }
  const n = cmd === 'make' ? 5 : cmd === 'check' ? 2 : 0;
  const options = args.slice(n);
  if (!n || args.length < n || (cmd === 'make' && args[3] !== '--out') ||
      options.length % 2 || options.some((s, i) => i % 2 === 0 && s !== '--prev')) {
    console.error(usage);
    return 2;
  }
  const key = publicKey(args[cmd === 'make' ? 2 : 1]);
  const history = options.filter((_, i) => i % 2).map(load);
  // Check the companion text too. The core then recomputes every report.
  for (const link of history) {
    const previous = JSON.parse(link.report);
    if (link.text !== describe(previous)) throw Error('HISTORY_TEXT_CHANGED');
  }
  const result = cmd === 'make' ? save(args[4], read(args[0]), read(args[1]), key, history)
    : inspect(args[0], key, history);
  process.stdout.write((cmd === 'check' ? 'Recomputed files match.\n' : '') + describe(result));
  return result.answer === 'PASS' ? 0 : 3;
}
if (require.main === module) {
  try { process.exitCode = main(process.argv.slice(2)); }
  catch (e) {
    const code = /^[A-Z_]+$/.test(e.message) ? e.message : e.code === 'EEXIST' ? 'OUTPUT_EXISTS' : 'INPUT_OR_OUTPUT_ERROR';
    console.error('Rejected. ' + code);
    process.exitCode = 1;
  }
}
module.exports = { read, publicKey, describe, write, save, load, inspect };
