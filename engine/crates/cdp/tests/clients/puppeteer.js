// Drives the fake Anvil server with unchanged puppeteer-core.
const puppeteer = require('puppeteer-core');
const assert = require('assert');
(async () => {
  const browserURL = process.argv[2];
  const browser = await puppeteer.connect({ browserURL, protocolTimeout: 15000 });
  const context = await browser.createBrowserContext();
  const page = await context.newPage();
  const resp = await page.goto('http://anvil.test/form.html');
  assert.strictEqual(resp && resp.status(), 200, 'goto response status');
  assert.strictEqual(await page.title(), 'Anvil form');
  assert.strictEqual(await page.evaluate(() => 6 * 7), 42);
  await page.locator('#name').fill('Grace');
  assert.strictEqual(await page.$eval('#name', (e) => e.value), 'Grace');
  await page.locator('#go').click();
  assert.strictEqual(await page.$eval('#out', (e) => e.textContent), 'Hello, Grace');
  const ax = await page.accessibility.snapshot();
  const flat = JSON.stringify(ax);
  assert.ok(flat.includes('"role":"heading"') && flat.includes('Sign up'), 'accessibility tree: ' + flat.slice(0, 300));
  const shot = await page.screenshot();
  assert.ok(shot.length > 100, 'screenshot bytes');
  await page.setContent('<title>Set</title><p>set content</p>');
  assert.strictEqual(await page.$eval('p', (e) => e.textContent), 'set content');
  await page.close();
  await context.close();
  await browser.disconnect();
  console.log('PUPPETEER OK');
})().catch((e) => { console.error('PUPPETEER FAIL', e); process.exit(1); });
