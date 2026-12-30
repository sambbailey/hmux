import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = join(dirname(fileURLToPath(import.meta.url)), 'check-sides.sh');

// A repo whose base branch is `trunk`, so no name is assumed, with the
// working branch `work` checked out.
function repo(t, extra = {}) {
  const top = realpathSync(mkdtempSync(join(tmpdir(), 'check-sides-')));
  t.after(() => rmSync(top, { recursive: true, force: true }));
  const env = { ...process.env, GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_SYSTEM: '/dev/null' };
  for (const k of ['GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE', 'HMUX_BASE_BRANCH']) delete env[k];
  const git = (...args) =>
    execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@t', ...args], {
      cwd: top,
      env,
      encoding: 'utf8',
      stdio: 'pipe',
    });
  const write = (path, text = `${path}\n`) => {
    mkdirSync(dirname(join(top, path)), { recursive: true });
    writeFileSync(join(top, path), text);
  };
  const commit = (...paths) => {
    for (const p of paths) write(p, `changed ${p}\n`);
    git('add', '-A');
    git('commit', '-qm', 'change');
  };
  git('init', '-q', '-b', 'trunk');
  const files = {
    'ui/src/a.ts': 'a\n',
    'ui/src/looks.ts': 'looks\n',
    'ui/package.json': '{}\n',
    'crates/x/src/lib.rs': 'const L: &str = include_str!("../../../ui/src/looks.ts");\n',
    'crates/x/Cargo.toml': 'x\n',
    'src-tauri/assets/helper.js': 'helper\n',
    'crates/x/service/unit.txt': 'unit\n',
    'docs/a.md': 'docs\n',
    'scripts/s.test.mjs': "readdirSync(new URL('../crates/x/service', import.meta.url));\n",
    'ui/src/helper.spec.ts': "readFileSync('../src-tauri/assets/helper.js');\n",
    'Cargo.lock': 'lock\n',
    ...extra,
  };
  for (const [path, text] of Object.entries(files)) write(path, text);
  git('add', '-A');
  git('commit', '-qm', 'first');
  git('checkout', '-q', '-b', 'work');

  /** The choice and the whole output; `base: null` leaves the variable unset. */
  const choose = (base = 'trunk', ...args) => {
    const out = spawnSync(script, args, {
      cwd: top,
      env: base === null ? env : { ...env, HMUX_BASE_BRANCH: base },
      encoding: 'utf8',
    });
    assert.equal(out.status, 0, out.stderr || String(out.error));
    return { side: out.stdout.split('\n')[0], out: out.stdout };
  };
  return { git, write, commit, choose };
}

function chosen(t, paths, extra) {
  const r = repo(t, extra);
  r.commit(...paths);
  return r.choose();
}

test('a UI change runs the UI steps', (t) => {
  const c = chosen(t, ['ui/src/a.ts']);
  assert.equal(c.side, 'ui');
  assert.match(c.out, /skipped Rust/);
});

test('a Rust change runs the Rust steps', (t) => {
  const c = chosen(t, ['crates/x/src/lib.rs']);
  assert.equal(c.side, 'rust');
  assert.match(c.out, /skipped UI/);
});

test('a docs change runs neither', (t) => {
  const c = chosen(t, ['docs/a.md']);
  assert.equal(c.side, 'none');
  assert.match(c.out, /only docs\/ changed/);
});

test('both sides run everything', (t) => {
  assert.equal(chosen(t, ['ui/src/a.ts', 'crates/x/src/lib.rs']).side, 'both');
});

for (const path of ['scripts/new.sh', 'Cargo.lock', 'crates/x/Cargo.toml', 'ui/package.json']) {
  test(`${path} runs everything`, (t) => {
    assert.equal(chosen(t, [path]).side, 'both');
  });
}

test('an unknown path runs everything and is named', (t) => {
  const c = chosen(t, ['notes.txt']);
  assert.equal(c.side, 'both');
  assert.match(c.out, /notes\.txt/);
});

test('a UI file that Rust reads runs the Rust steps too', (t) => {
  const c = chosen(t, ['ui/src/looks.ts']);
  assert.equal(c.side, 'both');
  assert.match(c.out, /crates\/x\/src\/lib\.rs/);
});

test('a Rust-side file that the UI reads runs the UI steps too', (t) => {
  assert.equal(chosen(t, ['src-tauri/assets/helper.js']).side, 'both');
});

test('a file in a folder a script reads runs the UI steps too', (t) => {
  assert.equal(chosen(t, ['crates/x/service/unit.txt']).side, 'both');
});

test('a docs file that Rust reads runs the Rust steps', (t) => {
  const c = chosen(t, ['docs/a.md'], {
    'crates/x/src/docs.rs': 'include_str!("../../../docs/a.md");\n',
  });
  assert.equal(c.side, 'rust');
});

test('an uncommitted edit counts', (t) => {
  const r = repo(t);
  r.write('ui/src/a.ts', 'edited\n');
  assert.equal(r.choose().side, 'ui');
});

test('an untracked file counts', (t) => {
  const r = repo(t);
  r.commit('ui/src/a.ts');
  r.write('crates/x/src/new.rs');
  assert.equal(r.choose().side, 'both');
});

test('a move shows both ends', (t) => {
  const r = repo(t);
  r.git('mv', 'ui/src/a.ts', 'crates/x/src/a.ts');
  r.git('commit', '-qm', 'move');
  assert.equal(r.choose().side, 'both');
});

test('a base merged into the branch does not count', (t) => {
  const r = repo(t);
  r.commit('ui/src/a.ts');
  r.git('checkout', '-q', 'trunk');
  r.commit('crates/x/src/other.rs');
  r.git('checkout', '-q', 'work');
  r.git('merge', '-q', '--no-edit', 'trunk');
  assert.equal(r.choose().side, 'ui');
});

test('the base branch itself runs everything', (t) => {
  const r = repo(t);
  r.git('checkout', '-q', 'trunk');
  r.write('ui/src/a.ts', 'edited\n');
  const c = r.choose();
  assert.equal(c.side, 'both');
  assert.match(c.out, /base branch/);
});

test('no changes run everything', (t) => {
  assert.equal(repo(t).choose().side, 'both');
});

test('no base found runs everything', (t) => {
  const r = repo(t);
  r.commit('ui/src/a.ts');
  assert.equal(r.choose(null).side, 'both');
  assert.equal(r.choose('missing').side, 'both');
});

test('without the variable origin/HEAD names the base', (t) => {
  const r = repo(t);
  r.git('update-ref', 'refs/remotes/origin/trunk', 'trunk');
  r.git('symbolic-ref', 'refs/remotes/origin/HEAD', 'refs/remotes/origin/trunk');
  r.commit('ui/src/a.ts');
  assert.equal(r.choose(null).side, 'ui');
});

test('--all runs everything', (t) => {
  const r = repo(t);
  r.commit('ui/src/a.ts');
  assert.equal(r.choose('trunk', '--all').side, 'both');
});

test('a non-ASCII name is still under ui/', (t) => {
  assert.equal(chosen(t, ['ui/src/é.ts']).side, 'ui');
});

// A ticket (`ticket` paths) checked, then a base that moved (`base` paths) and
// was merged into the ticket's branch. Returns the recheck answer's last line.
function recheck(t, { ticket, base = [], files = {}, shas = (s) => s }) {
  const r = repo(t);
  r.commit(...ticket);
  for (const [path, text] of Object.entries(files)) r.write(path, text);
  if (Object.keys(files).length) r.commit();
  const checked = r.git('rev-parse', 'HEAD').trim();
  r.git('checkout', '-q', 'trunk');
  if (base.length) r.commit(...base);
  const tip = r.git('rev-parse', 'HEAD').trim();
  r.git('checkout', '-q', 'work');
  if (base.length) r.git('merge', '-q', '--no-edit', 'trunk');
  return r.choose('trunk', '--recheck', ...shas([checked, tip])).out.trimEnd().split('\n').at(-1);
}

const rust = ['crates/x/src/other.rs'];
const ui = ['ui/src/a.ts'];

test('recheck: an unchanged base is skipped', (t) => {
  assert.match(recheck(t, { ticket: rust }), /^skip: .*nothing new/);
});

test('recheck: a UI-only base is skipped for a Rust-only ticket', (t) => {
  assert.equal(
    recheck(t, { ticket: rust, base: ui }),
    "skip: the base's new commits only touch the UI, and this ticket only touches Rust",
  );
});

test('recheck: a Rust-only base is skipped for a UI-only ticket', (t) => {
  assert.equal(
    recheck(t, { ticket: ui, base: rust }),
    "skip: the base's new commits only touch Rust, and this ticket only touches the UI",
  );
});

test('recheck: a docs-only base is skipped', (t) => {
  assert.match(recheck(t, { ticket: rust, base: ['docs/a.md'] }), /^skip: .*only touch docs/);
});

test('recheck: a docs-only ticket is skipped', (t) => {
  assert.match(recheck(t, { ticket: ['docs/a.md'], base: rust }), /^skip: nothing this ticket/);
});

test('recheck: the same side runs', (t) => {
  assert.equal(
    recheck(t, { ticket: rust, base: ['crates/x/src/more.rs'] }),
    "run: the base's new commits touch Rust, like this ticket",
  );
});

test('recheck: a UI file that Rust reads runs for a Rust ticket', (t) => {
  assert.match(recheck(t, { ticket: rust, base: ['ui/src/looks.ts'] }), /^run: /);
});

test('recheck: a ticket that newly reads a UI file the base changed runs', (t) => {
  const files = { 'crates/x/src/new.rs': 'include_str!("../../../ui/src/a.ts");\n' };
  assert.match(recheck(t, { ticket: rust, files, base: ui }), /^run: /);
});

for (const path of ['scripts/new.sh', 'Cargo.lock']) {
  test(`recheck: a base that changes ${path} runs`, (t) => {
    assert.match(recheck(t, { ticket: rust, base: [path] }), /^run: /);
  });
}

test('recheck: an unknown path in the base runs and is named', (t) => {
  assert.match(recheck(t, { ticket: rust, base: ['notes.txt'] }), /^run: .*notes\.txt/);
});

test('recheck: an unknown sha or a missing one is never skipped', (t) => {
  assert.match(recheck(t, { ticket: rust, base: ui, shas: ([, b]) => ['0'.repeat(40), b] }), /^run: /);
  assert.match(recheck(t, { ticket: rust, base: ui, shas: ([c]) => [c, 'nope'] }), /^run: /);
  assert.match(recheck(t, { ticket: rust, base: ui, shas: ([c]) => [c] }), /^run: /);
});
