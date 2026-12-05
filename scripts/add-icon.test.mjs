// node --test scripts/  (run by ui's pretest)
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { parseIcon, renderIcons, upsert } from './add-icon.mjs';

const reply = (body) => ({ prefix: 'simple-icons', width: 24, height: 24, icons: { cursor: { body } } });
const PATH = '<path fill="currentColor" d="M1 2h3z"/>';

test('parseIcon reads the path of a single-path 24x24 icon', () => {
  assert.deepEqual(parseIcon(reply(PATH), 'simple-icons', 'cursor'), { set: 'simple-icons', name: 'cursor', path: 'M1 2h3z' });
});

test('parseIcon rejects an icon the reply does not contain', () => {
  assert.throws(() => parseIcon({ prefix: 'x', width: 24, height: 24, icons: {} }, 'x', 'nope'), /no icon x\/nope/);
});

test('parseIcon rejects icons with several shapes or another size', () => {
  assert.throws(() => parseIcon(reply(PATH + PATH), 'simple-icons', 'cursor'), /one <path>/);
  assert.throws(() => parseIcon({ ...reply(PATH), width: 16 }, 'simple-icons', 'cursor'), /24x24/);
});

test('upsert replaces an existing name and keeps the list sorted', () => {
  const a = { set: 's', name: 'b', path: 'M1' };
  const b = { set: 's', name: 'a', path: 'M2' };
  assert.deepEqual(upsert([a], b).map((i) => i.name), ['a', 'b']);
  assert.deepEqual(upsert([a, b], { ...a, path: 'M9' }).find((i) => i.name === 'b').path, 'M9');
});

test('renderIcons writes a typed record with its source noted', () => {
  const ts = renderIcons([{ set: 'simple-icons', name: 'cursor', path: 'M1 2h3z' }]);
  assert.match(ts, /export const BRAND_ICONS = \{/);
  assert.match(ts, /cursor: \{ set: 'simple-icons', path: 'M1 2h3z' \}/);
  assert.match(ts, /scripts\/add-icon\.mjs/);
});
