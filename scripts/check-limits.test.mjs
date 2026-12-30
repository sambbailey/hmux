import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = join(dirname(fileURLToPath(import.meta.url)), 'check-limits.sh');
const KEYS = ['DAY_JOBS', 'DAY_NICE', 'NIGHT_JOBS', 'NIGHT_NICE', 'NIGHT_START', 'NIGHT_END'].map(
  (k) => `HMUX_CHECKS_${k}`,
);

// The limits at `now` with a settings file of `conf` lines (none: no file).
function limits(t, { conf, now = '12:00', env = {} } = {}) {
  const dir = mkdtempSync(join(tmpdir(), 'check-limits-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const file = join(dir, 'machine.conf');
  if (conf) writeFileSync(file, `${conf.join('\n')}\n`);
  const clean = { ...process.env, HMUX_MACHINE_CONF: file, HMUX_CHECKS_NOW: now };
  for (const k of KEYS) delete clean[k];
  const out = spawnSync(script, [], { env: { ...clean, ...env }, encoding: 'utf8' });
  assert.equal(out.status, 0, out.stderr || String(out.error));
  const [first, chosen, ...notes] = out.stdout.trimEnd().split('\n');
  return { first, chosen, notes: notes.join('\n') };
}

const nights = [
  'HMUX_CHECKS_NIGHT_JOBS=9',
  'HMUX_CHECKS_NIGHT_NICE=3',
  'HMUX_CHECKS_NIGHT_START=23:00',
  'HMUX_CHECKS_NIGHT_END=07:00',
];

test('no settings file gives 4 jobs at nice 15 at any hour', (t) => {
  for (const now of ['03:00', '12:00']) {
    const out = limits(t, { now });
    assert.equal(out.first, '4 15');
    assert.equal(out.chosen, '== limits: day, 4 build jobs, nice 15');
    assert.equal(out.notes, '');
  }
});

test('day and night values come from the file', (t) => {
  const conf = [...nights, '# a comment', '  HMUX_CHECKS_DAY_JOBS = 2 ', 'HMUX_CHECKS_DAY_NICE=19'];
  assert.equal(limits(t, { conf }).first, '2 19');
  const night = limits(t, { conf, now: '23:30' });
  assert.equal(night.first, '9 3');
  assert.equal(night.chosen, '== limits: night (23:00 to 07:00), 9 build jobs, nice 3');
});

test('a window across midnight holds its start and not its end', (t) => {
  for (const [now, first] of [
    ['22:59', '4 15'],
    ['23:00', '9 3'],
    ['00:30', '9 3'],
    ['06:59', '9 3'],
    ['07:00', '4 15'],
  ]) {
    assert.equal(limits(t, { conf: nights, now }).first, first, now);
  }
});

test('a window within a day', (t) => {
  const conf = ['HMUX_CHECKS_NIGHT_START=01:00', 'HMUX_CHECKS_NIGHT_END=05:00'];
  for (const [now, first] of [
    ['00:59', '4 15'],
    ['01:00', '6 5'],
    ['05:00', '4 15'],
  ]) {
    assert.equal(limits(t, { conf, now }).first, first, now);
  }
});

test('an equal start and end is no window', (t) => {
  const conf = ['HMUX_CHECKS_NIGHT_START=01:00', 'HMUX_CHECKS_NIGHT_END=01:00'];
  const out = limits(t, { conf, now: '01:00' });
  assert.equal(out.first, '4 15');
  assert.match(out.notes, /no night window/);
});

test('a start alone is no window, and says so', (t) => {
  const out = limits(t, { conf: ['HMUX_CHECKS_NIGHT_START=01:00'], now: '02:00' });
  assert.equal(out.first, '4 15');
  assert.match(out.notes, /no night window/);
});

test('an environment variable beats the file, unless empty', (t) => {
  const conf = ['HMUX_CHECKS_DAY_JOBS=2', 'HMUX_CHECKS_DAY_JOBS=3'];
  assert.equal(limits(t, { conf }).first, '3 15');
  assert.equal(limits(t, { conf, env: { HMUX_CHECKS_DAY_JOBS: '7' } }).first, '7 15');
  assert.equal(limits(t, { conf, env: { HMUX_CHECKS_DAY_JOBS: '' } }).first, '3 15');
});

test('an invalid value falls back to its default with a note', (t) => {
  for (const [key, value, fallback] of [
    ['DAY_JOBS', '0', '4'],
    ['DAY_JOBS', '65', '4'],
    ['DAY_JOBS', 'many', '4'],
    ['DAY_NICE', '20', '15'],
    ['DAY_NICE', '-1', '15'],
  ]) {
    const out = limits(t, { conf: [`HMUX_CHECKS_${key}=${value}`] });
    assert.equal(out.first, '4 15', value);
    assert.equal(out.notes, `== HMUX_CHECKS_${key}=${value} is not valid: using ${fallback}`);
  }
  const conf = ['HMUX_CHECKS_NIGHT_START=24:00', 'HMUX_CHECKS_NIGHT_END=07:00'];
  const out = limits(t, { conf, now: '03:00' });
  assert.equal(out.first, '4 15');
  assert.match(out.notes, /HMUX_CHECKS_NIGHT_START=24:00 is not valid/);
});

test('08 and 09 are read as decimal', (t) => {
  const conf = ['HMUX_CHECKS_NIGHT_START=08:00', 'HMUX_CHECKS_NIGHT_END=09:30', 'HMUX_CHECKS_NIGHT_JOBS=08'];
  assert.equal(limits(t, { conf, now: '09:08' }).first, '8 5');
  assert.equal(limits(t, { conf, now: '09:30' }).first, '4 15');
});
