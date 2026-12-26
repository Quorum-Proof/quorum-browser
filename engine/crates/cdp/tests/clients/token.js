// Token mode: wrong or missing token is refused; the right one works for both clients.
const { chromium } = require('playwright-core');
const puppeteer = require('puppeteer-core');
const assert = require('assert');
(async () => {
  const [base, token] = process.argv.slice(2);
  const plain = await fetch(base + '/json/version');
  assert.strictEqual(plain.status, 401, 'no token must be refused');
  const wrong = await fetch(base + '/json/version', { headers: { Authorization: 'Bearer nope' } });
  assert.strictEqual(wrong.status, 401, 'wrong token must be refused');
  await assert.rejects(chromium.connectOverCDP(base, { timeout: 5000 }));
  const auth = { Authorization: 'Bearer ' + token };
  const pw = await chromium.connectOverCDP(base, { headers: auth, timeout: 15000 });
  const page = await (await pw.newContext()).newPage();
  await page.goto('http://anvil.test/second.html');
  assert.strictEqual(await page.textContent('#msg'), 'second page');
  await pw.close();
  const v = await (await fetch(base + '/json/version', { headers: auth })).json();
  assert.ok(v.webSocketDebuggerUrl.includes('token='), 'ws url carries the token');
  const bad = v.webSocketDebuggerUrl.replace(/token=[^&]*/, 'token=x');
  await assert.rejects(puppeteer.connect({ browserWSEndpoint: bad }));
  const pp = await puppeteer.connect({ browserWSEndpoint: v.webSocketDebuggerUrl });
  const p2 = await pp.newPage();
  await p2.goto('http://anvil.test/second.html');
  assert.strictEqual(await p2.title(), 'Second');
  await p2.close();
  await pp.disconnect();
  console.log('TOKEN OK');
})().catch((e) => { console.error('TOKEN FAIL', e); process.exit(1); });
