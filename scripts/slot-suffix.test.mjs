import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = join(dirname(fileURLToPath(import.meta.url)), 'slot-suffix.sh');

function suffix(slot) {
  const env = { ...process.env, HMUX_FULL_RUN_SLOT: slot };
  if (slot === undefined) delete env.HMUX_FULL_RUN_SLOT;
  return execFileSync(script, { env, encoding: 'utf8' });
}

test('slot 1, no slot and anything odd add nothing', () => {
  for (const slot of [undefined, '', '1', '0', '9', '12', 'x', '-2']) {
    assert.equal(suffix(slot), '', String(slot));
  }
});

test('slots 2 to 8 add their number', () => {
  for (const slot of ['2', '5', '8']) assert.equal(suffix(slot), `-${slot}`);
});
