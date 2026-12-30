import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import { run, serve, skip } from './harness.mjs';

let app;
let styles;
before(async () => {
  app = await serve();
  if (skip) return;
  const body = `
    await page.goto(url + 'fixture-styles.html');
    await screen('values');
    expect(true, 'measured');
  `;
  const { result } = await run([{ id: 's', kind: 'browser', body }], { url: app.url, measure: true });
  styles = result.screens[0].styles;
});
after(() => app.close());

const has = (prop, value) => styles.used.some((u) => u.prop === prop && u.value === value);

test('colours and sizes come back in one form', { skip }, () => {
  assert.ok(has('color', 'rgb(17, 34, 51)'), 'the token colour in light');
  assert.ok(has('color', 'rgb(221, 238, 255)'), 'the token colour in dark');
  assert.ok(has('color', 'rgb(255, 0, 0)'), 'the literal colour');
  assert.ok(has('background-color', 'rgb(128, 0, 128)'), 'the color-mix colour');
  assert.ok(has('font-size', '13px'));
  assert.equal(styles.used.find((u) => u.value === 'rgb(255, 0, 0)').selector, 'p.literal');
});

test('tokens are the values :root declares', { skip }, () => {
  for (const t of ['rgb(17, 34, 51)', 'rgb(221, 238, 255)', '12px', 'Courier New']) {
    assert.ok(styles.tokens.includes(t), `${t} in ${styles.tokens}`);
  }
});

test('hidden elements are not reported', { skip }, () => {
  assert.ok(!styles.used.some((u) => u.value === 'rgb(0, 255, 0)' || u.value === 'rgb(0, 255, 255)'));
});

// A colour or theme token picked per item (a colour per workspace) differs run to run.
test('colours mixed from a colour the element picks are not reported', { skip }, () => {
  assert.ok(!styles.used.some((u) => u.selector === 'p.tile' && u.prop.endsWith('color')), JSON.stringify(styles.used));
});
