// ticket-checks.sh asks `hmux disk-room` before it runs anything. A copy of
// the script runs in a temp folder, with a stub `hmux` on PATH and a stub
// check-limits.sh that marks how far it got, so no real step ever runs.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));

function exe(path, body) {
  writeFileSync(path, `#!/bin/sh\n${body}\n`);
  chmodSync(path, 0o755);
}

/** Run the copied script with `hmux` doing `hmuxBody`. */
function run(hmuxBody) {
  const dir = mkdtempSync(join(tmpdir(), 'hmux-test-checks-'));
  try {
    const scripts = join(dir, 'scripts');
    const bin = join(dir, 'bin');
    mkdirSync(scripts);
    mkdirSync(bin);
    copyFileSync(join(here, 'ticket-checks.sh'), join(scripts, 'ticket-checks.sh'));
    chmodSync(join(scripts, 'ticket-checks.sh'), 0o755);
    const reached = join(dir, 'reached');
    exe(join(scripts, 'check-limits.sh'), `touch '${reached}'; exit 3`);
    const asked = join(dir, 'asked');
    exe(join(bin, 'hmux'), `echo "$*" >> '${asked}'\n${hmuxBody}`);
    const r = spawnSync(join(scripts, 'ticket-checks.sh'), [], {
      encoding: 'utf8',
      env: {
        ...process.env,
        PATH: `${bin}:/usr/bin:/bin`,
        HMUX_CHECKS_QUEUED: '1',
        HMUX_CHECKS_NICED: '',
        HOME: dir,
      },
    });
    return {
      status: r.status,
      out: r.stdout + r.stderr,
      reached: existsSync(reached),
      asked: existsSync(asked) ? readFileSync(asked, 'utf8').trim().split('\n') : [],
      home: dir,
    };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test('low_exits_75_with_the_line_and_runs_no_step', () => {
  const r = run(`case "$*" in
  "disk-room --supported") exit 0 ;;
  disk-room*) echo "hmux: waiting for disk space: 12 GB free, full checks start at 25 GB"; exit 75 ;;
esac
exit 1`);
  assert.equal(r.status, 75, r.out);
  assert.match(r.out, /^hmux: waiting for disk space: 12 GB free/m);
  assert.equal(r.reached, false, 'no step ran');
  assert.doesNotMatch(r.out, /^== /m);
  assert.deepEqual(r.asked, ['disk-room --supported', `disk-room ${r.home}/Library/Caches`]);
});

test('with room it goes on', () => {
  const r = run(`exit 0`);
  assert.equal(r.reached, true, r.out);
});

test('an_old_hmux_is_not_asked', () => {
  const r = run(`echo "hmux: unknown command" >&2; exit 1`);
  assert.equal(r.reached, true, r.out);
  assert.deepEqual(r.asked, ['disk-room --supported']);
});
