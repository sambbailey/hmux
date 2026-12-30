import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = join(dirname(fileURLToPath(import.meta.url)), 'rust-tests.sh');

// A cargo on PATH that records its calls. `fail` is a shell pattern of the
// calls that fail.
function run(t, { nextest = true, fail = 'never' } = {}) {
  const dir = mkdtempSync(join(tmpdir(), 'rust-tests-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const cargo = join(dir, 'cargo');
  writeFileSync(
    cargo,
    `#!/bin/sh
if [ "$*" = 'nextest --version' ]; then echo cargo-nextest; exit ${nextest ? 0 : 101}; fi
echo "$*" >>"${dir}/calls"
case "$*" in ${fail}) exit 101 ;; esac
`,
  );
  chmodSync(cargo, 0o755);
  const r = spawnSync(script, ['-p', 'x', '--features', 'dev'], {
    encoding: 'utf8',
    env: { ...process.env, PATH: `${dir}${delimiter}${process.env.PATH}`, HMUX_FLAKY_LOG: '' },
  });
  return { code: r.status, out: r.stdout, calls: readFileSync(join(dir, 'calls'), 'utf8').trim().split('\n') };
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
