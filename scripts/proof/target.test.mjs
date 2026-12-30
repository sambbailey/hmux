import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { chmodSync, cpSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const scripts = join(dirname(fileURLToPath(import.meta.url)), '..');

// A copy of the Proof scripts in a tree of their own, with cargo and npx
// standing in for the real ones.
function tree(t) {
  const top = realpathSync(mkdtempSync(join(tmpdir(), 'proof-target-')));
  t.after(() => rmSync(top, { recursive: true, force: true }));
  cpSync(join(scripts, 'proof'), join(top, 'scripts/proof'), { recursive: true });
  cpSync(join(scripts, 'slot-suffix.sh'), join(top, 'scripts/slot-suffix.sh'));
  const stub = (path, body) => {
    mkdirSync(dirname(join(top, path)), { recursive: true });
    writeFileSync(join(top, path), `#!/bin/sh\n${body}\n`);
    chmodSync(join(top, path), 0o755);
  };
  stub('scripts/touch-sources.sh', ':');
  stub(
    'bin/cargo',
    'mkdir -p "$CARGO_TARGET_DIR/debug" && echo "$CARGO_TARGET_DIR" >"$CARGO_TARGET_DIR/debug/hmux-daemon" && : >"$CARGO_TARGET_DIR/debug/hmux-hook"',
  );
  stub('bin/npx', 'mkdir -p dist/ui/browser');
  mkdirSync(join(top, 'ui/node_modules'), { recursive: true });
  const run = (script, args, slot) => {
    const env = {
      ...process.env,
      PATH: `${join(top, 'bin')}:${process.env.PATH}`,
      HMUX_CHECKS_TARGET: join(top, 'target'),
      HMUX_PROOF_OUT: join(top, 'out'),
      HMUX_FULL_RUN_SLOT: slot,
    };
    if (slot === undefined) delete env.HMUX_FULL_RUN_SLOT;
    return execFileSync(join(top, 'scripts/proof', script), args, { cwd: top, env, encoding: 'utf8' });
  };
  return { top, run };
}

for (const [slot, folder] of [
  [undefined, 'target'],
  ['1', 'target'],
  ['2', 'target-2'],
]) {
  test(`Proof's test command in slot ${slot} builds in ${folder}`, (t) => {
    const { top, run } = tree(t);
    assert.equal(run('test.sh', ['printenv', 'CARGO_TARGET_DIR'], slot).trim(), join(top, folder));
  });

  test(`Proof's build in slot ${slot} takes its binaries from ${folder}`, (t) => {
    const { top, run } = tree(t);
    run('build.sh', [], slot);
    assert.equal(readFileSync(join(top, 'out/hmux-daemon'), 'utf8').trim(), join(top, folder));
  });
}
