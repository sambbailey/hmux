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
function retry(t, runs, env = {}, args = ['test', '--workspace']) {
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
  const r = spawnSync(script, [cargo, ...args], {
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

// cargo-nextest 0.9.155's lines. `fails` are [binary id, test name] pairs;
// `extra` is [summary part, its line] for what is not a plain failure.
const line = (status, i, id, name) => `${status.padStart(12)} [   0.015s] (${i}/9) ${id} ${name}\n`;
const summary = ({ passed = 0, fails = [], extra = [] }) => {
  const parts = [`${passed} passed`];
  if (fails.length) parts.push(`${fails.length} failed`);
  parts.push(...extra.map(([part]) => part), '3 skipped');
  const lines =
    fails.map(([id, name], i) => line('FAIL', i + 1, id, name)).join('') + extra.map(([, l]) => l).join('');
  return `${line('PASS', 9, 'x', 'good')}${lines}────────────
     Summary [   1.005s] ${passed + fails.length + extra.length} tests run: ${parts.join(', ')}
${lines}${fails.length + extra.length ? 'error: test run failed\n' : ''}`;
};
const nextest = (t, runs, env) => retry(t, runs, env, ['nextest', 'run', '--workspace']);
const first = 'nextest run --workspace --no-fail-fast --retries 0';

test('nextest: a clean run is run once', (t) => {
  const r = nextest(t, [[summary({ passed: 3 }), 0]]);
  assert.equal(r.code, 0);
  assert.deepEqual(r.calls, [first]);
  assert.doesNotMatch(r.out, /FLAKY/);
});

test('nextest: a slip passes alone, is named and is logged', (t) => {
  const r = nextest(t, [
    [summary({ passed: 2, fails: [['p', 'a::slips']] }), 100],
    [summary({ passed: 1 }), 0],
  ]);
  assert.equal(r.code, 0);
  assert.deepEqual(r.calls, [first, `${first} --test-threads 1 -E (binary_id(=p) & test(=a::slips))`]);
  assert.match(r.out, /FLAKY: .*\n {3}a::slips\n$/);
  assert.match(r.log, /\ta::slips\n$/);
});

test('nextest: failures in two binaries go in one second run', (t) => {
  const fails = [
    ['p', 'a::slips'],
    ['p::it', 'also'],
  ];
  const r = nextest(t, [
    [summary({ fails }).replace(/\(\d\/9\) /g, ''), 100],
    [summary({ passed: 2 }), 0],
  ]);
  assert.equal(r.code, 0);
  assert.equal(r.calls.length, 2);
  assert.ok(r.calls[1].endsWith('-E (binary_id(=p) & test(=a::slips)) + (binary_id(=p::it) & test(=also))'));
});

test('nextest: a test that fails twice fails the run', (t) => {
  const out = summary({ fails: [['p', 'broken']] });
  const r = nextest(t, [
    [out, 100],
    [out, 100],
  ]);
  assert.equal(r.code, 100);
  assert.match(r.out, /failed twice/);
  assert.equal(r.log, '');
});

test('nextest: a second run that ran nothing is no pass', (t) => {
  const r = nextest(t, [
    [summary({ fails: [['p', 'gone']] }), 100],
    ['     Summary [   0.002s] 0 tests run: 0 passed, 4 skipped\nerror: no tests to run\n', 4],
  ]);
  assert.equal(r.code, 100);
  assert.equal(r.log, '');
});

const one = [['p', 'a']];
for (const [what, out, code] of [
  ['a build error', 'error[E0433]: cannot find x\nerror: could not compile `x`\n', 101],
  [
    'an aborted test',
    summary({ fails: one }).replace('1 failed', '2 failed'),
    100,
  ],
  [
    'a timeout',
    summary({ fails: one, extra: [['1 timed out', line('TIMEOUT', 2, 'p', 'slow')]] }),
    100,
  ],
  ['a test that could not start', summary({ fails: one, extra: [['1 exec failed', '']] }), 100],
  ['more failures than slips', summary({ fails: [...'abcdef'].map((n) => ['p', n]) }), 100],
]) {
  test(`nextest: ${what} is not run again`, (t) => {
    const r = nextest(t, [[out, code]]);
    assert.equal(r.code, code);
    assert.equal(r.calls.length, 1);
    assert.match(r.out, /not run again/);
  });
}
