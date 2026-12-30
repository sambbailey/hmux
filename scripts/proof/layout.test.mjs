import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { run, serve, skip } from './harness.mjs';

const RULES = ['overflow', 'sideways', 'overlap', 'covered', 'small', 'cut'];
const GOOD = [...RULES.map((r) => `good-${r}`), 'good-list', 'good-menu'];

let app;
let screens;
let out;
before(async () => {
  app = await serve();
  if (skip) return;
  const sections = [...RULES.map((r) => `bad-${r}`), ...GOOD];
  const scripts = sections.map((id) => ({
    id,
    kind: 'browser',
    body: `
      await page.goto(url + 'fixture-layout.html?only=${id}');
      const before = await page.viewportSize();
      await screen('${id}');
      expect((await page.viewportSize()).width === before.width, 'the size is back');
      expect(await page.evaluate(() => matchMedia('(prefers-color-scheme: light)').matches), 'the theme is back');
    `,
  }));
  const ran = await run(scripts, { url: app.url, measure: true, sizes: [400, 800] });
  out = ran.out;
  screens = new Map(ran.result.screens.map((s) => [s.name, s]));
  for (const s of ran.result.scripts) assert.equal(s.ok, true, `${s.id}: ${s.error}`);
});
after(() => app.close());

for (const rule of RULES) {
  test(`the bad ${rule} section gives exactly that rule`, { skip }, () => {
    const found = screens.get(`bad-${rule}`).layout;
    assert.deepEqual([...new Set(found.map((f) => f.rule))], [rule], JSON.stringify(found[0]));
    for (const theme of ['light', 'dark']) assert.ok(found.some((f) => f.theme === theme && f.size === 400));
    const pictured = found.find((f) => f.shot);
    assert.ok(fs.existsSync(path.join(out, pictured.shot)));
    assert.ok(pictured.selector && pictured.box.w > 0);
  });
}

for (const id of GOOD) {
  test(`${id} gives nothing`, { skip }, () => {
    assert.deepEqual(screens.get(id).layout, []);
  });
}
