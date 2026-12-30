// The four checks of the Proof spike, on Linux with no display. Run by
// inside.sh in the container, from the source root, after the build:
//   node scripts/proof/proof.mjs <out dir>
import { execFileSync, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { chromium } from 'playwright';

const out = path.resolve(process.argv[2] ?? '/tmp/proof-out');
const here = path.dirname(new URL(import.meta.url).pathname);
const daemonBin = path.join(process.env.CARGO_TARGET_DIR ?? 'target', 'debug/hmux-daemon');
const dist = path.resolve('ui/dist/ui/browser');
const SOCKET = 'hmux-proof';
const WAIT = 20_000;
fs.mkdirSync(out, { recursive: true });

const results = [];
const report = [];
function say(line = '') {
  console.log(line);
  report.push(line);
}

/** One line of evidence: throws, failing the check, when `ok` is false. */
function expect(ok, what) {
  say(`  ${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) throw new Error(what);
}

async function check(name, fn) {
  say(`\n## ${name}`);
  try {
    await fn();
    results.push([name, true]);
    say(`PASS ${name}`);
  } catch (e) {
    results.push([name, false]);
    say(`FAIL ${name}: ${e.message}`);
    let n = 0;
    for (const c of browser?.contexts() ?? []) for (const p of c.pages()) await p.screenshot({ path: path.join(out, `failed-${name[0]}-${n++}.png`) }).catch(() => {});
  }
}

async function until(what, fn) {
  const end = Date.now() + WAIT;
  for (;;) {
    const v = await fn();
    if (v) return v;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await new Promise((r) => setTimeout(r, 100));
  }
}

/** A command's output, or null if it fails. */
function sh(cmd, args, env) {
  try {
    return execFileSync(cmd, args, { env: env ?? process.env, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim();
  } catch {
    return null;
  }
}

const read = (file) => (fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : '');
const sha = (file) => createHash('sha256').update(read(file)).digest('hex').slice(0, 16);
/** Every process but `ps` itself, as `pid command`. */
const processes = () =>
  sh('ps', ['-eo', 'pid=,args='])
    .split('\n')
    .map((l) => l.trim())
    .filter((l) => !/ ps -eo /.test(l));
const listening = () =>
  sh('ss', ['-ltnH'])
    .split('\n')
    .filter(Boolean)
    .map((l) => l.split(/\s+/)[3]);

const freePort = () =>
  new Promise((resolve) => {
    const s = net.createServer().listen(0, '127.0.0.1', () => {
      const { port } = s.address();
      s.close(() => resolve(port));
    });
  });

/** A test machine of its own: home, data folder, tmux folder and a git project. */
function sandbox(name, { claude }) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), `proof-${name}-`));
  const at = Object.fromEntries(['home', 'data', 'tmux', 'project'].map((d) => [d, path.join(root, d)]));
  Object.values(at).forEach((d) => fs.mkdirSync(d, { mode: 0o700 }));
  const bin = path.join(at.home, '.local/bin');
  fs.mkdirSync(bin, { recursive: true });
  if (claude) {
    fs.copyFileSync(path.join(here, 'claude-stand-in'), path.join(bin, 'claude'));
    fs.chmodSync(path.join(bin, 'claude'), 0o755);
  }
  const env = {
    HOME: at.home,
    USER: os.userInfo().username,
    SHELL: '/bin/bash',
    LANG: 'C.UTF-8',
    PATH: `${bin}:/usr/local/bin:/usr/bin:/bin`,
    TMUX_TMPDIR: at.tmux,
    HMUX_TMUX_SOCKET: SOCKET,
  };
  // Login shells (hmux reads PATH from one) must find the stand-in too.
  fs.writeFileSync(path.join(at.home, '.profile'), `export PATH="${env.PATH}"\n`);
  const git = (...a) => execFileSync('git', ['-C', at.project, ...a], { env: { ...env, GIT_CONFIG_NOSYSTEM: '1' } });
  git('init', '-q', '-b', 'master');
  git('-c', 'user.name=proof', '-c', 'user.email=proof@example.invalid', 'commit', '-q', '--allow-empty', '-m', 'start');
  return { root, env, ...at };
}

async function startDaemon(box) {
  const port = await freePort();
  const log = fs.openSync(path.join(box.root, 'daemon.log'), 'a');
  const child = spawn(daemonBin, ['serve', '--local', '--port', String(port), '--data-dir', box.data], {
    env: box.env,
    stdio: ['ignore', log, log],
  });
  await until('the daemon to listen', () => {
    if (child.exitCode !== null) throw new Error(`daemon exited: ${read(path.join(box.root, 'daemon.log'))}`);
    return listening().includes(`127.0.0.1:${port}`);
  });
  const token = read(path.join(box.data, 'daemon-token')).trim();
  return { child, port, token };
}

async function stop(child) {
  if (child.exitCode !== null || child.signalCode !== null) return;
  const gone = new Promise((r) => child.once('exit', r));
  child.kill('SIGTERM');
  const force = setTimeout(() => child.kill('SIGKILL'), 5000);
  await gone;
  clearTimeout(force);
}

const tmuxPid = (box) => sh('tmux', ['-L', SOCKET, 'display-message', '-p', '#{pid}'], box.env);

/**
 * End the sandbox's tmux server. It stays behind without sessions
 * (`exit-empty off`) and hmux's config refuses `kill-server`, so it is
 * signalled by pid. Only ever the server on the sandbox's own socket.
 */
async function stopTmux(box) {
  const pid = Number(tmuxPid(box));
  if (!pid) return null;
  process.kill(pid, 'SIGTERM');
  await until('tmux to exit', () => !fs.existsSync(`/proc/${pid}`) || /\) Z /.test(read(`/proc/${pid}/stat`)));
  return pid;
}

/** The built UI, as the Tauri app would load it. */
async function serveUi() {
  const types = { '.js': 'text/javascript', '.css': 'text/css', '.html': 'text/html', '.svg': 'image/svg+xml', '.png': 'image/png', '.woff2': 'font/woff2' };
  const server = http.createServer((req, res) => {
    let file = path.join(dist, path.normalize(decodeURIComponent(new URL(req.url, 'http://x').pathname)));
    if (!file.startsWith(dist) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) file = path.join(dist, 'index.html');
    res.writeHead(200, { 'content-type': types[path.extname(file)] ?? 'application/octet-stream' });
    fs.createReadStream(file).pipe(res);
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  return server;
}

/** A page of the UI wired to `daemon`, with `box.project` as the folder the picker returns. */
async function openUi(browser, ui, daemon, box, errors) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  const page = await context.newPage();
  page.setDefaultTimeout(WAIT);
  page.on('pageerror', (e) => errors.push(`pageerror: ${e.message}`));
  page.on('console', (m) => m.type() === 'error' && errors.push(`console: ${m.text()}`));
  await page.addInitScript((p) => (window.__PROOF__ = p), { port: daemon.port, token: daemon.token, folder: box.project });
  await page.addInitScript({ path: path.join(here, 'tauri-stub.js') });
  await page.goto(`http://127.0.0.1:${ui.address().port}/`);
  return { page, context };
}

/** The server starts in its "Home" workspace: add the project from the workspace menu, and trust it. */
async function addProject(page) {
  await page.locator('hmx-project-menu button.trigger').click();
  await page.getByText('Add workspace…').click();
  await page.getByRole('button', { name: 'Trust folder' }).click();
}

const shot = (page, name) => page.screenshot({ path: path.join(out, `${name}.png`) });
const store = (box) => read(path.join(box.data, 'store.json'));
/** The tickets the daemon has on disk. */
function tickets(box) {
  const db = new DatabaseSync(path.join(box.data, 'hmux.db'), { readOnly: true });
  try {
    return db.prepare('SELECT id, title, state FROM tickets').all();
  } finally {
    db.close();
  }
}

// --- the run ---------------------------------------------------------------

say(`# Proof trial: ${new Date().toISOString()}`);

// Stand-ins for what belongs to the owner of this machine. Nothing below may touch them.
const owner = {
  settings: path.join(os.homedir(), '.claude/settings.json'),
  tmux: () => sh('tmux', ['-L', 'hmux', 'list-sessions', '-F', '#{pid} #{session_name} #{session_created}']),
  data: ['hmux', 'hmux-dev'].map((d) => path.join(os.homedir(), '.local/share', d)),
};
fs.mkdirSync(path.dirname(owner.settings), { recursive: true });
fs.writeFileSync(owner.settings, '{"owner":"untouched"}\n');
execFileSync('tmux', ['-L', 'hmux', 'new-session', '-d', '-s', 'owner']);
const ownerBefore = { settings: sha(owner.settings), tmux: owner.tmux() };
const before = { processes: processes(), ports: listening() };

const ui = await serveUi();
const browser = await chromium.launch();
const errors = [];
const boxes = [];
const daemons = [];
const ours = [ui.address().port];
let main;
let daemon;
let page;
say(`Chromium ${browser.version()} (headless), DISPLAY=${process.env.DISPLAY ?? 'unset'}, node ${process.version}`);

async function start(name, opts) {
  const box = sandbox(name, opts);
  boxes.push(box);
  const d = await startDaemon(box);
  daemons.push(d);
  ours.push(d.port);
  return [box, d];
}

await check('1. UI connection', async () => {
  [main, daemon] = await start('main', { claude: true });
  ({ page } = await openUi(browser, ui, daemon, main, errors));
  await addProject(page);
  await until('the project in the store', () => store(main).includes(main.project));
  expect(true, `"Add workspace…" added ${main.project}; saved by the daemon in store.json`);

  await page.getByText('Plain shell').click();
  await page.locator('.xterm').first().waitFor();
  await until('a tmux pane', () => sh('tmux', ['-L', SOCKET, 'list-panes', '-a', '-F', '#{pane_id}'], main.env));
  const typed = path.join(main.project, 'typed.txt');
  await page.locator('.xterm').first().click();
  await page.keyboard.type('echo proof-$((6*7)) | tee typed.txt');
  await page.keyboard.press('Enter');
  await until('the shell to write typed.txt', () => read(typed).includes('proof-42'));
  expect(true, `typed into the terminal; the shell wrote typed.txt: ${read(typed).trim()}`);
  await shot(page, '1-terminal');

  await page.locator('.board-btn').click();
  await page.locator('.new-btn').click();
  const title = 'Proof ticket made by clicking';
  await page.getByRole('textbox', { name: 'Title' }).fill(title);
  await shot(page, '1-new-ticket');
  // The ticket page saves as you type: no button, then it reads "Saved draft".
  await page.getByText('Saved draft').waitFor();
  const saved = await until('the ticket in the database', () => tickets(main).find((t) => t.title === title));
  expect(true, `the daemon saved it in hmux.db: T-${saved.id} "${saved.title}", state ${saved.state}`);
  await page.locator('.board-btn').click();
  await page.locator('hmx-ticket-card', { hasText: title }).waitFor();
  expect(true, 'the ticket is on the board');
  await page.reload();
  const card = page.locator('hmx-ticket-card', { hasText: title });
  if (!(await card.isVisible())) await page.locator('.board-btn').click();
  await card.waitFor();
  expect(true, 'after a reload the ticket is still on the board');
  await shot(page, '1-board-after-reload');
});

await check('2. Isolation', async () => {
  const env = Object.fromEntries(read(`/proc/${daemon.child.pid}/environ`).split('\0').map((l) => [l.split('=')[0], l.slice(l.indexOf('=') + 1)]));
  expect(env.HOME === main.home && env.TMUX_TMPDIR === main.tmux, `daemon HOME=${env.HOME} TMUX_TMPDIR=${env.TMUX_TMPDIR}`);
  expect(fs.existsSync(path.join(main.data, 'store.json')), `data folder is ${main.data}: ${fs.readdirSync(main.data).sort().join(' ')}`);
  const socket = path.join(main.tmux, `tmux-${os.userInfo().uid}`, SOCKET);
  expect(fs.existsSync(socket), `tmux socket is ${socket}`);
  expect(listening().includes(`127.0.0.1:${daemon.port}`), `daemon listens on 127.0.0.1:${daemon.port} only`);
  expect(listening().filter((a) => a.endsWith(`:${daemon.port}`)).length === 1, 'no other address has that port');
  const testSettings = path.join(main.home, '.claude/settings.json');
  expect(read(testSettings).includes('hmux-hook'), "hmux's hooks went into the test HOME's Claude settings");
  expect(sha(owner.settings) === ownerBefore.settings, `the owner's Claude settings are unchanged (sha256 ${ownerBefore.settings})`);
  expect(owner.tmux() === ownerBefore.tmux, `the owner's tmux server is unchanged: ${ownerBefore.tmux}`);
  expect(owner.data.every((d) => !fs.existsSync(d)), `nothing written to ${owner.data.join(' or ')}`);
});

await check('3. Stand-in Claude', async () => {
  const [bare, bareDaemon] = await start('noclaude', { claude: false });
  const without = await openUi(browser, ui, bareDaemon, bare, errors);
  await addProject(without.page);
  await without.page.locator('.board-btn').click();
  await without.page.locator('hmx-needs-claude').first().waitFor();
  expect((await without.page.locator('.new-btn').count()) === 0, 'with no claude the board asks for Claude and has no "New ticket"');
  await shot(without.page, '3-board-without-claude');
  await without.context.close();

  if (!(await page.locator('hmx-board').isVisible())) await page.locator('.board-btn').click();
  await page.locator('.new-btn').waitFor();
  expect((await page.locator('hmx-needs-claude').count()) === 0, 'with the stand-in the board is open, with "New ticket"');
  // The board only needs Claude installed. Settings › Agents also asks whether it is signed in.
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await page.getByRole('button', { name: 'Agents', exact: true }).or(page.getByRole('tab', { name: 'Agents', exact: true })).click();
  const calls = () => read(path.join(main.home, 'claude-calls.log')).trim().split('\n');
  await until('hmux to ask the stand-in who is signed in', () => calls().includes('auth status --json'));
  await page.getByText('Ready', { exact: true }).first().waitFor();
  expect(true, 'Settings › Agents reads "Ready": installed and signed in');
  expect(true, `stand-in calls: ${[...new Set(calls())].join(' | ')}`);
  await shot(page, '3-settings-agents');
});

await check('4. Clean-up', async () => {
  for (const d of daemons) await stop(d.child);
  expect(daemons.every((d) => d.child.exitCode !== null || d.child.signalCode !== null), `${daemons.length} daemons stopped`);
  const left = boxes.filter((b) => tmuxPid(b));
  expect(left.length > 0, `tmux outlived its daemon (${left.length} of ${boxes.length}), as the spike found`);
  for (const b of left) {
    const refused = sh('tmux', ['-L', SOCKET, 'kill-server'], b.env) === null && tmuxPid(b) !== null;
    expect(refused, "hmux's guard refuses `tmux kill-server`; the server is still there");
  }
  for (const b of left) say(`  ended tmux server ${await stopTmux(b)} (${path.join(b.tmux, '…', SOCKET)})`);
  expect(boxes.every((b) => !tmuxPid(b)), 'no test tmux server answers');
  await browser.close();
  ui.closeAllConnections();
  await new Promise((r) => ui.close(r));
  const extra = () => processes().filter((p) => !before.processes.includes(p));
  await until('every started process to end', () => extra().length === 0).catch(() => {});
  expect(extra().length === 0, `no process left behind${extra().length ? `: ${extra().join('; ')}` : ''}`);
  const open = listening().filter((a) => !before.ports.includes(a));
  expect(open.length === 0, `no port left open (used: ${ours.join(', ')})${open.length ? `, still open: ${open}` : ''}`);
  expect(owner.tmux() === ownerBefore.tmux, "the owner's tmux server is still running");
});

// Whatever a failed check skipped.
for (const d of daemons) await stop(d.child);
for (const b of boxes) await stopTmux(b).catch(() => {});
await browser.close().catch(() => {});
ui.close();
sh('tmux', ['-L', 'hmux', 'kill-server']);
boxes.forEach((b) => {
  fs.copyFileSync(path.join(b.root, 'daemon.log'), path.join(out, `${path.basename(b.root)}-daemon.log`));
  fs.rmSync(b.root, { recursive: true, force: true });
});
fs.rmSync(owner.settings);

say(`\nUI errors: ${errors.length ? `\n  ${errors.join('\n  ')}` : 'none'}`);
say(results.map(([n, ok]) => `${ok ? 'PASS' : 'FAIL'} ${n}`).join('\n'));
fs.writeFileSync(path.join(out, 'report.md'), `${report.join('\n')}\n`);
process.exit(results.length === 4 && results.every(([, ok]) => ok) ? 0 : 1);
