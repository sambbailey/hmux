import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = join(dirname(fileURLToPath(import.meta.url)), 'test-retry.sh');

const failing = (...names) =>
  `running 9 tests
test good ... ok
${names.map((n) => `test ${n} ... FAILED`).join('\n')}

failures:

---- ${names[0]} stdout ----
thread '${names[0]}' panicked at x.rs:1:1:
    word

failures:
${names.map((n) => `    ${n}`).join('\n')}

test result: FAILED. 1 passed; ${names.length} failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
`;
const passing = (n) =>
  `test result: ok. ${n} passed; 0 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.01s\n`;
const targets = (...t) =>
  `error: ${t.length} target${t.length > 1 ? 's' : ''} failed:\n${t.map((x) => `    \`${x}\``).join('\n')}\n`;

// A cargo that gives the next of `runs` ([output, exit code]) on each call.
function retry(t, runs, env = {}) {
  const dir = mkdtempSync(join(tmpdir(), 'test-retry-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  runs.forEach(([out, code], i) => {
    writeFileSync(join(dir, `out${i + 1}`), out);
    writeFileSync(join(dir, `code${i + 1}`), `${code}`);
  });
  const cargo = join(dir, 'cargo');
  writeFileSync(
    cargo,
    `#!/bin/sh\ncd "${dir}"\necho "$*" >>calls\nn=$(wc -l <calls | tr -d ' ')\ncat "out$n"\nexit "$(cat "code$n")"\n`,
  );
  chmodSync(cargo, 0o755);
  const log = join(dir, 'flaky.log');
  const r = spawnSync(script, [cargo, 'test', '--workspace'], {
    encoding: 'utf8',
    env: { ...process.env, HMUX_FLAKY_LOG: log, ...env },
  });
  return {
    code: r.status,
    out: r.stdout,
    calls: readFileSync(join(dir, 'calls'), 'utf8').trim().split('\n'),
    log: existsSync(log) ? readFileSync(log, 'utf8') : '',
  };
}

test('a clean run is run once', (t) => {
  const r = retry(t, [[passing(3), 0]]);
  assert.equal(r.code, 0);
  assert.deepEqual(r.calls, ['test --workspace --no-fail-fast']);
  assert.doesNotMatch(r.out, /FLAKY/);
});

test('a slip passes alone, is named and is logged', (t) => {
  const r = retry(t, [
    [passing(2) + failing('a::slips') + targets('-p x --lib'), 101],
    [passing(0) + passing(1), 0],
  ]);
  assert.equal(r.code, 0);
  assert.equal(r.calls[1], 'test --workspace --lib -- --exact --test-threads=1 a::slips');
  assert.match(r.out, /FLAKY: .*\n {3}a::slips\n$/);
  assert.match(r.log, /\ta::slips\n$/);
});

test('a test that fails twice fails the run', (t) => {
  const r = retry(t, [
    [failing('broken') + targets('-p x --test it'), 101],
    [failing('broken') + targets('-p x --test it'), 101],
  ]);
  assert.equal(r.code, 101);
  assert.match(r.out, /failed twice/);
  assert.equal(r.log, '');
});

test('each test runs again in its own program, and one real failure is enough', (t) => {
  const first = failing('slips', 'too') + failing('broken') + targets('-p x --test one', '-p y --bin two');
  const r = retry(t, [
    [first, 101],
    [passing(2), 0],
    [failing('broken') + targets('-p y --bin two'), 101],
  ]);
  assert.equal(r.code, 101);
  assert.deepEqual(r.calls.slice(1), [
    'test --workspace --test one -- --exact --test-threads=1 slips too',
    'test --workspace --bin two -- --exact --test-threads=1 broken',
  ]);
  assert.equal(r.log, '');
});

test('a second run that ran nothing is no pass', (t) => {
  const r = retry(t, [
    [failing('gone') + targets('-p x --lib'), 101],
    [passing(0), 0],
  ]);
  assert.equal(r.code, 101);
});

for (const [what, out] of [
  ['a build error', 'error[E0433]: cannot find x\nerror: could not compile `x`\n'],
  ['a crashed test program', targets('-p x --lib')],
  ['a crash next to a failed test', failing('a') + targets('-p x --lib', '-p y --lib')],
  ['a doc test', failing('a') + targets('-p x --doc')],
  ['a count that does not add up', failing('a').replace('1 failed', '2 failed') + targets('-p x --lib')],
  ['more failures than slips', failing('a', 'b', 'c', 'd', 'e', 'f') + targets('-p x --lib')],
]) {
  test(`${what} is not run again`, (t) => {
    const r = retry(t, [[out, 101]]);
    assert.equal(r.code, 101);
    assert.equal(r.calls.length, 1);
    assert.match(r.out, /not run again/);
  });
}
