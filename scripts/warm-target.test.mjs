import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const script = join(root, 'scripts/warm-target.sh');
const mac = process.platform === 'darwin';
const has = (tool) => spawnSync('sh', ['-c', `command -v ${tool}`]).status === 0;

// An empty checkout and a cache shaped like cargo's, unless `files` says else.
function setup(t, files) {
  const top = realpathSync(mkdtempSync(join(tmpdir(), 'warm-target-')));
  t.after(() => rmSync(top, { recursive: true, force: true }));
  const cache = join(top, 'cache');
  const work = join(top, 'work');
  mkdirSync(work);
  const env = { ...process.env, GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_SYSTEM: '/dev/null' };
  for (const k of ['GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE']) delete env[k];
  execFileSync('git', ['init', '-q'], { cwd: work, env });
  files ??= {
    '.rustc_info.json': 'info',
    'CACHEDIR.TAG': 'tag',
    'debug/.cargo-build-lock': '',
    'debug/build/serde/abc/out/lib': 'serde',
    'debug/build/hmux/abc/out/lib': 'app',
    'debug/build/hmux-core/abc/out/lib': 'core',
    'debug/incremental/serde/x': 'x',
    'debug/examples/e': 'e',
    'debug/hmux-hook': 'binary',
  };
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(dirname(join(cache, path)), { recursive: true });
    writeFileSync(join(cache, path), text);
  }
  const warm = (extra = {}) => {
    const out = spawnSync(script, [], {
      cwd: work,
      env: { ...env, HMUX_CHECKS_TARGET: cache, HMUX_WARM_MIN_FREE_GB: '0', ...extra },
      encoding: 'utf8',
    });
    assert.equal(out.status, 0, out.stderr || String(out.error));
    assert.match(out.stdout, /^warm-target: .+\n$/);
    return out.stdout;
  };
  const target = () => (existsSync(join(work, 'target')) ? readdirSync(join(work, 'target')).sort() : []);
  return { top, cache, work, warm, target };
}

function canClone() {
  const dir = mkdtempSync(join(tmpdir(), 'clone-probe-'));
  writeFileSync(join(dir, 'a'), 'a');
  const args = mac ? ['-c'] : ['--reflink=always'];
  const ok = spawnSync('cp', [...args, join(dir, 'a'), join(dir, 'b')]).status === 0;
  rmSync(dir, { recursive: true, force: true });
  return ok && has(mac ? 'lockf' : 'flock');
}
const skip = canClone() ? false : 'this disk cannot clone files';

test('dependencies are copied, our own packages and incremental are not', { skip }, (t) => {
  const s = setup(t);
  assert.match(s.warm(), /copied/);
  assert.deepEqual(s.target(), ['.rustc_info.json', 'CACHEDIR.TAG', 'debug']);
  assert.deepEqual(readdirSync(join(s.work, 'target/debug')), ['build']);
  assert.deepEqual(readdirSync(join(s.work, 'target/debug/build')), ['serde']);
  assert.equal(readFileSync(join(s.work, 'target/debug/build/serde/abc/out/lib'), 'utf8'), 'serde');
});

test('every package of this workspace is one that is never copied', () => {
  const dirs = [...readdirSync(join(root, 'crates')).map((c) => `crates/${c}`), 'src-tauri'];
  for (const dir of dirs) {
    const manifest = join(root, dir, 'Cargo.toml');
    if (!existsSync(manifest)) continue;
    const name = /^name = "([^"]+)"/m.exec(readFileSync(manifest, 'utf8'))[1];
    assert.ok(name.startsWith('hmux'), `${name} would pass for another checkout's build`);
  }
});

test('no cache does nothing', (t) => {
  const s = setup(t, { 'keep': '' });
  assert.match(s.warm(), /no warm cache/);
  assert.deepEqual(s.target(), []);
});

test("another cargo layout does nothing", (t) => {
  const s = setup(t, { 'debug/.fingerprint/x': '', 'debug/build/hmux-core-abc/out/lib': '' });
  assert.match(s.warm(), /no warm cache/);
  assert.deepEqual(s.target(), []);
});

test('a target/debug that is already there stays as it was', (t) => {
  const s = setup(t);
  mkdirSync(join(s.work, 'target/debug'), { recursive: true });
  writeFileSync(join(s.work, 'target/debug/mine'), 'mine');
  assert.match(s.warm(), /already/);
  assert.deepEqual(readdirSync(join(s.work, 'target/debug')), ['mine']);
});

test('too little free space does nothing', (t) => {
  const s = setup(t);
  assert.match(s.warm({ HMUX_WARM_MIN_FREE_GB: '99999999' }), /free/);
  assert.deepEqual(s.target(), []);
});

test('a cache cargo is building in is left alone', { skip }, async (t) => {
  const s = setup(t);
  const lock = join(s.cache, 'debug/.cargo-build-lock');
  const ready = join(s.top, 'ready');
  const command = ['sh', '-c', `touch '${ready}'; sleep 30`];
  const holder = spawn(mac ? 'lockf' : 'flock', mac ? ['-k', lock, ...command] : [lock, ...command], {
    detached: true,
    stdio: 'ignore',
  });
  t.after(() => process.kill(-holder.pid));
  for (let i = 0; i < 500 && !existsSync(ready); i++) await sleep(10);
  assert.ok(existsSync(ready));
  assert.match(s.warm({ HMUX_WARM_WAIT: '1' }), /busy/);
  assert.deepEqual(s.target(), []);
});
