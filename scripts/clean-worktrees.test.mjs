import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = join(dirname(fileURLToPath(import.meta.url)), 'clean-worktrees.sh');
// Without lsof the script keeps everything.
const noLsof = spawnSync('lsof', ['-v']).error && 'lsof is not installed';

function repo(t) {
  const top = realpathSync(mkdtempSync(join(tmpdir(), 'clean-worktrees-')));
  t.after(() => rmSync(top, { recursive: true, force: true }));
  const main = join(top, 'main');
  const env = { ...process.env, GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_SYSTEM: '/dev/null' };
  for (const k of ['GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE', 'HMUX_KEEP_WORKTREE']) delete env[k];
  const run = (cwd, cmd, ...args) => execFileSync(cmd, args, { cwd, env, encoding: 'utf8', stdio: 'pipe' });
  const git = (cwd, ...args) => run(cwd, 'git', '-c', 'user.name=t', '-c', 'user.email=t@t', ...args);
  execFileSync('git', ['init', '-q', '-b', 'master', main], { env });
  const commit = (cwd, name) => {
    writeFileSync(join(cwd, name), name);
    git(cwd, 'add', name);
    git(cwd, 'commit', '-qm', name);
  };
  commit(main, 'first');
  const tree = (name) => {
    git(main, 'worktree', 'add', '-q', '-b', name, join(top, name));
    return join(top, name);
  };
  return { main, git, commit, tree, clean: () => run(main, script, '--just-merged') };
}

test('a new worktree at the old master survives a fast-forward to a branch that merged master', (t) => {
  const r = repo(t);
  const feature = r.tree('feature');
  r.commit(feature, 'work');
  r.commit(r.main, 'other');
  const fresh = r.tree('fresh');
  r.git(feature, 'merge', '-q', '--no-edit', 'master');
  r.git(r.main, 'merge', '-q', '--ff-only', 'feature');
  r.clean();
  assert.ok(existsSync(fresh));
  assert.match(r.git(r.main, 'branch', '--list', 'fresh'), /fresh/);
});

test('a branch merged with a merge commit is removed', { skip: noLsof }, (t) => {
  const r = repo(t);
  const feature = r.tree('feature');
  r.commit(feature, 'work');
  r.git(r.main, 'merge', '-q', '--no-ff', '--no-edit', 'feature');
  assert.match(r.clean(), /removed {2}feature/);
  assert.ok(!existsSync(feature));
  assert.equal(r.git(r.main, 'branch', '--list', 'feature'), '');
});
