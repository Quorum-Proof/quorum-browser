'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const path = require('node:path');

test('loading the comparison helper requires no desktop runtime', () => {
  const check = spawnSync(process.execPath, ['-e', `
    const { registerHooks } = require('node:module');
    registerHooks({ resolve(specifier, context, next) {
      if (specifier === 'electron') throw new Error('desktop runtime requested during import');
      return next(specifier, context);
    }});
    const control = require('./app/lib/control.cjs');
    require('node:assert/strict').equal(typeof control.namedCheck, 'function');
  `], { cwd: path.resolve(__dirname, '..'), encoding: 'utf8' });
  assert.equal(check.status, 0, check.stderr);
});
