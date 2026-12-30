// get-daemon.sh against a fake local release: picks this host's tarball from the
// newest release that has one, verifies it, and runs the packaged installer.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, writeFileSync, chmodSync, existsSync, copyFileSync, readFileSync } from 'node:fs';
import { tmpdir, platform, arch } from 'node:os';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const target = {
  'linux-x64': 'x86_64-unknown-linux-gnu', 'linux-arm64': 'aarch64-unknown-linux-gnu',
  'darwin-arm64': 'aarch64-apple-darwin', 'darwin-x64': 'x86_64-apple-darwin',
}[`${platform()}-${arch()}`];
const hasTmux = spawnSync('tmux', ['-V']).status === 0;

/** A release dir holding hmux-daemon-<ver>-<target>.tar.gz (+ .sha256) and the API json listing them. */
function fixture(versionsWithBuild, newestWithout) {
  const root = mkdtempSync(join(tmpdir(), 'getd-'));
  const assets = [];
  for (const ver of versionsWithBuild) {
    const name = `hmux-daemon-${ver}-${target}`;
    const pkg = join(root, 'pkg', name);
    mkdirSync(join(pkg, 'scripts'), { recursive: true });
    mkdirSync(join(pkg, 'crates/hmux-daemon/src/service'), { recursive: true });
    for (const f of ['hmux-daemon', 'hmux-hook', 'hmux-cli']) {
      writeFileSync(join(pkg, f), `#!/bin/sh\n[ "$1" = token-path ] && echo "$HOME/token-${ver}"\nexit 0\n`);
      chmodSync(join(pkg, f), 0o755);
    }
    copyFileSync(join(here, 'install-daemon.sh'), join(pkg, 'scripts/install-daemon.sh'));
    chmodSync(join(pkg, 'scripts/install-daemon.sh'), 0o755);
    for (const f of ['hmux-daemon.service', 'com.hmux.daemon.plist'])
      copyFileSync(join(here, '../crates/hmux-daemon/src/service', f), join(pkg, 'crates/hmux-daemon/src/service', f));
    execFileSync('tar', ['-C', join(root, 'pkg'), '-czf', join(root, `${name}.tar.gz`), name]);
    const sum = execFileSync('sh', ['-c', `cd "${root}" && (sha256sum ${name}.tar.gz 2>/dev/null || shasum -a 256 ${name}.tar.gz)`]).toString();
    writeFileSync(join(root, `${name}.tar.gz.sha256`), sum);
    assets.push(`file://${join(root, `${name}.tar.gz`)}`);
  }
  // Releases newest first: the newest may have no daemon build yet.
  const rel = [];
  if (newestWithout) rel.push({ tag_name: `v${newestWithout}`, assets: [{ browser_download_url: `file:///x/hmux_${newestWithout}.dmg` }] });
  for (const a of assets) rel.push({ assets: [{ browser_download_url: a }] });
  const api = join(root, 'releases.json');
  writeFileSync(api, JSON.stringify(rel, null, 2));
  return { root, api: `file://${api}` };
}

function run(fx, extra = [], env = {}) {
  const home = mkdtempSync(join(tmpdir(), 'getd-home-'));
  const bin = join(home, 'bin');
  const r = spawnSync('sh', [join(here, 'get-daemon.sh'), '--no-start', '--bin-dir', bin, ...extra], {
    env: { ...process.env, HOME: home, HMUX_RELEASES_URL: fx.api, ...env }, encoding: 'utf8',
  });
  return { ...r, home, bin };
}

test('installs the newest release that has a build for this host', { skip: !target || !hasTmux }, () => {
  const fx = fixture(['0.4.7', '0.4.6'], '0.4.8');
  const r = run(fx);
  assert.equal(r.status, 0, r.stderr + r.stdout);
  assert.match(r.stdout, /hmux-daemon-0\.4\.7-/);
  // hmux-cli is what the daemon links as the agents' `hmux`.
  for (const f of ['hmux-daemon', 'hmux-hook', 'hmux-cli']) assert.ok(existsSync(join(r.bin, f)), f);
  assert.match(r.stdout, /token file: .*token-0\.4\.7/);
});

test('HMUX_VERSION pins an older release', { skip: !target || !hasTmux }, () => {
  const fx = fixture(['0.4.7', '0.4.6']);
  const r = run(fx, [], { HMUX_VERSION: '0.4.6' });
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /hmux-daemon-0\.4\.6-/);
});

test('a tampered tarball fails the checksum and installs nothing', { skip: !target || !hasTmux }, () => {
  const fx = fixture(['0.4.7']);
  const tgz = join(fx.root, `hmux-daemon-0.4.7-${target}.tar.gz`);
  writeFileSync(tgz, readFileSync(tgz).toString('latin1') + 'x', 'latin1');
  const r = run(fx);
  assert.notEqual(r.status, 0);
  assert.match(r.stderr, /checksum mismatch/);
  assert.ok(!existsSync(join(r.bin, 'hmux-daemon')));
});

test('no build for this host says so', { skip: !target }, () => {
  const fx = fixture([], '0.4.8');
  const r = run(fx);
  assert.notEqual(r.status, 0);
  assert.match(r.stderr, /no hmux-daemon build for/);
});

test('the release tarball carries every binary the installer installs', () => {
  const installed = readFileSync(join(here, 'install-daemon.sh'), 'utf8').match(/^for b in (.+); do$/m)[1].split(' ');
  assert.ok(installed.includes('hmux-cli'), installed.join(' '));
  const workflow = readFileSync(join(here, '../.github/workflows/release-daemon.yml'), 'utf8');
  const copy = workflow.split('\n').find((l) => l.trim().startsWith('cp "target/$TARGET/release/'));
  for (const b of installed) assert.ok(copy.includes(`/release/${b}"`), `${b} is not packaged`);
});
