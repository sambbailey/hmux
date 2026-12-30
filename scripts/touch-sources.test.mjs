import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = join(dirname(fileURLToPath(import.meta.url)), 'touch-sources.sh');
const noCargo = spawnSync('cargo', ['--version']).status !== 0 && 'cargo is not installed';

// Two checkouts of one crate, written before either is built, as two
// worktrees are: cargo would take A's build for B's sources by mtime alone.
function checkout(root, name, files) {
  const dir = join(root, name);
  const old = new Date(Date.now() - 3600_000);
  for (const [file, text] of Object.entries(files)) {
    const path = join(dir, file);
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, text);
    utimesSync(path, old, old);
  }
  execFileSync('git', ['init', '-q'], { cwd: dir });
  return dir;
}

const crate = (word) => ({
  'Cargo.toml': '[package]\nname = "stale"\nversion = "0.0.0"\nedition = "2021"\n[workspace]\n',
  'src/main.rs': 'fn main() { print!("{}", include_str!("../word file.txt")); }\n',
  'word file.txt': word,
});

test("a shared target dir builds the checkout's own sources", { skip: noCargo }, (t) => {
  const root = mkdtempSync(join(tmpdir(), 'touch-sources-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const env = { ...process.env, CARGO_TARGET_DIR: join(root, 'target') };
  const run = (cwd) => {
    execFileSync(script, { cwd, env });
    return execFileSync('cargo', ['run', '-q', '--offline'], { cwd, env, encoding: 'utf8' });
  };
  const a = checkout(root, 'a', crate('from a'));
  const b = checkout(root, 'b', crate('from b'));
  assert.equal(run(a), 'from a');
  assert.equal(run(b), 'from b');
  assert.equal(run(a), 'from a');
});

test('a tracked file that was deleted stays deleted', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'touch-sources-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const dir = checkout(root, 'a', { 'gone.rs': '' });
  execFileSync('git', ['add', 'gone.rs'], { cwd: dir });
  rmSync(join(dir, 'gone.rs'));
  execFileSync(script, { cwd: dir });
  assert.equal(existsSync(join(dir, 'gone.rs')), false);
});
