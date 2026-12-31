import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = join(dirname(fileURLToPath(import.meta.url)), 'rust-tests.sh');

// A cargo on PATH that records its calls and its TMPDIR. `fail` is a shell
// pattern of the calls that fail. The script's TMPDIR is `tmp`, made fresh;
// `before` runs first with it.
function run(t, { nextest = true, fail = 'never', before = () => {} } = {}) {
  const dir = mkdtempSync(join(tmpdir(), 'rust-tests-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const tmp = join(dir, 'tmp');
  mkdirSync(tmp);
  before(tmp);
  const cargo = join(dir, 'cargo');
  writeFileSync(
    cargo,
    `#!/bin/sh
if [ "$*" = 'nextest --version' ]; then echo cargo-nextest; exit ${nextest ? 0 : 101}; fi
echo "$*" >>"${dir}/calls"
[ -d "$TMPDIR" ] && echo "$TMPDIR" >>"${dir}/tmpdirs"
touch "$TMPDIR/left-by-a-test"
case "$*" in ${fail}) exit 101 ;; esac
`,
  );
  chmodSync(cargo, 0o755);
  const r = spawnSync(script, ['-p', 'x', '--features', 'dev'], {
    encoding: 'utf8',
    env: { ...process.env, PATH: `${dir}${delimiter}${process.env.PATH}`, HMUX_FLAKY_LOG: '', TMPDIR: tmp },
  });
  const lines = (f) => (existsSync(join(dir, f)) ? readFileSync(join(dir, f), 'utf8').trim().split('\n') : []);
  return { code: r.status, out: r.stdout, calls: lines('calls'), tmpdirs: lines('tmpdirs'), tmp };
}

const nextestCall = 'nextest run -p x --features dev --no-fail-fast --retries 0';
const docCall = 'test -p x --features dev --doc';

test('with nextest: it runs the tests, cargo test the doc tests', (t) => {
  const r = run(t);
  assert.equal(r.code, 0);
  assert.deepEqual(r.calls, [nextestCall, docCall]);
  assert.match(r.out, /== with cargo-nextest/);
});

test('without nextest: cargo test runs everything', (t) => {
  const r = run(t, { nextest: false });
  assert.equal(r.code, 0);
  assert.deepEqual(r.calls, ['test -p x --features dev --no-fail-fast']);
  assert.match(r.out, /== with cargo test/);
});

test('a failed doc test fails the script', (t) => {
  const r = run(t, { fail: '*--doc' });
  assert.notEqual(r.code, 0);
});

test('a failed nextest run fails the script before the doc tests', (t) => {
  const r = run(t, { fail: 'nextest*' });
  assert.notEqual(r.code, 0);
  assert.deepEqual(r.calls, [nextestCall]);
});

test('the_run_has_a_temp_folder_that_goes', (t) => {
  const r = run(t);
  assert.equal(r.code, 0);
  assert.ok(r.tmpdirs.length > 0);
  for (const d of r.tmpdirs) assert.match(d, /\/tmp\/hmt\.\d+$/);
  assert.equal(new Set(r.tmpdirs).size, 1, 'one folder for the whole run');
  assert.ok(!existsSync(r.tmpdirs[0]), 'gone after the run');
});

test('also_when_tests_fail', (t) => {
  const r = run(t, { fail: 'nextest*' });
  assert.notEqual(r.code, 0);
  assert.ok(r.tmpdirs.length > 0);
  assert.ok(!existsSync(r.tmpdirs[0]));
});

test('a_dead_runs_folder_goes_a_live_ones_stays', (t) => {
  // A process that has ended: its id is free.
  const dead = spawnSync('true').pid;
  const r = run(t, {
    before: (tmp) => {
      for (const name of [`hmt.${dead}`, `hmt.${process.pid}`, 'hmt.x', '.tmpAbc', 'other']) mkdirSync(join(tmp, name));
    },
  });
  assert.equal(r.code, 0);
  assert.ok(!existsSync(join(r.tmp, `hmt.${dead}`)), 'the dead run\'s goes');
  for (const name of [`hmt.${process.pid}`, 'hmt.x', '.tmpAbc', 'other']) assert.ok(existsSync(join(r.tmp, name)), `${name} stays`);
});
