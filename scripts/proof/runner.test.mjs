import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { run, serve, skip } from './harness.mjs';

let app;
before(async () => (app = await serve()));
after(() => app.close());

const one = async (body, extra = {}, kind = 'browser') => {
  const { out, result } = await run([{ id: 's1', kind, body }], { url: app.url, ...extra });
  return { out, result, s: result.scripts[0] };
};

test('a script that passes takes its pictures', { skip }, async () => {
  const { out, result, s } = await one(`
    await page.getByLabel('Note').fill('milk');
    await page.getByRole('button', { name: 'Save' }).click();
    await reload();
    expect(await page.locator('#saved').textContent() === 'milk', 'the note survives a reload');
    await screen('Notes list');
  `);
  assert.equal(s.ok, true, s.error);
  assert.equal(result.sandbox, true);
  assert.match(s.output, /ok {2}the note survives a reload/);
  assert.deepEqual(s.shots, ['s1-1-notes-list.png']);
  assert.ok(fs.existsSync(path.join(out, s.shots[0])));
  assert.equal(result.screens[0].name, 'Notes list');
  assert.equal(result.screens[0].script, 's1');
});

test('a failed expect fails with what it expected', { skip }, async () => {
  const { s } = await one(`expect(false, 'the note is saved');`);
  assert.equal(s.ok, false);
  assert.match(s.error, /the note is saved/);
  assert.match(s.output, /FAIL the note is saved/);
});

test('a script with no expect is not ok', { skip }, async () => {
  const { s } = await one(`await page.title();`);
  assert.equal(s.ok, false);
  assert.match(s.error, /checks nothing/);
});

test('a script over the limit is stopped', { skip }, async () => {
  const { s } = await one(`await new Promise(() => {});`, { limitMs: 1500 });
  assert.equal(s.ok, false);
  assert.match(s.error, /timed out/);
});

test('console errors and failed requests are listed', { skip }, async () => {
  const { s } = await one(`
    await page.getByRole('button', { name: 'Boom' }).click();
    await page.evaluate(() => fetch('/broken'));
    expect(true, 'clicked');
  `);
  assert.ok(s.consoleErrors.some((e) => e.includes('kaboom')), s.consoleErrors.join());
  assert.ok(s.failedRequests.some((e) => e.includes('/broken')), s.failedRequests.join());
});

test('a command script passes on exit 0 and keeps its output', async () => {
  const { result } = await run([
    { id: 'good', kind: 'command', body: 'echo hello; echo more >&2' },
    { id: 'bad', kind: 'command', body: 'echo nope; exit 3' },
    { id: 'slow', kind: 'command', body: 'sleep 30' },
  ], { limitMs: 1500 });
  const [good, bad, slow] = result.scripts;
  assert.equal(good.ok, true);
  assert.match(good.output, /hello\nmore/);
  assert.equal(bad.ok, false);
  assert.match(bad.error, /exit 3/);
  assert.match(slow.error, /timed out/);
});

test('a screen leaves the window at the size the script chose', { skip }, async () => {
  const { s } = await one(
    `
    await page.setViewportSize({ width: 700, height: 800 });
    await screen('Narrow');
    const { width, height } = page.viewportSize();
    expect(width === 700 && height === 800, 'still 700 by 800, got ' + width + ' by ' + height);
  `,
    { measure: true, sizes: [375, 1280] },
  );
  assert.equal(s.ok, true, s.error);
});
