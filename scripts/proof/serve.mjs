// hmux under Proof: a daemon and the built UI in a world of their own, with a
// stand-in for Claude. Run from the build's folder with HMUX_PROOF_DIR,
// HMUX_PROOF_PORT and HMUX_PROOF_READY set. Nothing here reaches the network.
import { execFileSync, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';

const here = process.cwd();
const { HMUX_PROOF_DIR: dir, HMUX_PROOF_PORT: uiPort, HMUX_PROOF_READY: ready, HOME: home } = process.env;
if (!dir || !uiPort || !ready || !home) throw new Error('HMUX_PROOF_DIR, _PORT, _READY and HOME must be set');
const SOCKET = 'hmux-proof';

const at = Object.fromEntries(['data', 'project'].map((d) => [d, path.join(dir, d)]));
for (const d of Object.values(at)) fs.mkdirSync(d, { recursive: true, mode: 0o700 });

// tmux's socket path must fit in a unix socket address.
let tmux = path.join(dir, 'tmux');
if (path.join(tmux, `tmux-${os.userInfo().uid}`, SOCKET).length > 100) {
  tmux = `/tmp/hmux-proof-${createHash('sha256').update(dir).digest('hex').slice(0, 12)}`;
}
fs.mkdirSync(tmux, { recursive: true, mode: 0o700 });
fs.writeFileSync(path.join(dir, 'tmux-dir'), tmux);

const bin = path.join(home, '.local/bin');
fs.mkdirSync(bin, { recursive: true });
fs.copyFileSync(path.join(here, 'claude-stand-in'), path.join(bin, 'claude'));
fs.chmodSync(path.join(bin, 'claude'), 0o755);
fs.chmodSync(path.join(here, 'acp-echo.mjs'), 0o755);

const env = {
  ...process.env,
  SHELL: '/bin/bash',
  BASH_SILENCE_DEPRECATION_WARNING: '1',
  PATH: `${bin}:${path.dirname(process.execPath)}:${process.env.PATH}`,
  TMUX_TMPDIR: tmux,
  HMUX_TMUX_SOCKET: SOCKET,
  HMUX_ACP_ADAPTER: path.join(here, 'acp-echo.mjs'),
};
// hmux reads PATH from a login shell: it must find the stand-in too.
fs.writeFileSync(path.join(home, '.profile'), `export PATH="${env.PATH}"\n`);

const git = (...args) =>
  execFileSync('git', ['-C', at.project, ...args], { env: { ...env, GIT_CONFIG_NOSYSTEM: '1' } });
if (!fs.existsSync(path.join(at.project, '.git'))) {
  git('init', '-q', '-b', 'master');
  git('-c', 'user.name=proof', '-c', 'user.email=proof@example.invalid', 'commit', '-q', '--allow-empty', '-m', 'start');
}
// Light and dark follow the browser.
fs.writeFileSync(path.join(at.data, 'settings.json'), JSON.stringify({ theme: 'system' }));

const freePort = () =>
  new Promise((resolve) => {
    const s = net.createServer().listen(0, '127.0.0.1', () => {
      const { port } = s.address();
      s.close(() => resolve(port));
    });
  });
const open = (port) =>
  new Promise((resolve) => {
    const s = net.connect(port, '127.0.0.1');
    s.on('connect', () => (s.destroy(), resolve(true)));
    s.on('error', () => resolve(false));
  });

const port = await freePort();
const daemon = spawn(path.join(here, 'hmux-daemon'), ['serve', '--local', '--port', String(port), '--data-dir', at.data], {
  env,
  stdio: ['ignore', 'inherit', 'inherit'],
});
const gone = new Promise((resolve) => daemon.on('exit', (code) => resolve(code ?? 1)));
void gone.then((code) => process.exit(code));
for (const signal of ['SIGTERM', 'SIGINT']) process.on(signal, () => daemon.kill(signal));

const end = Date.now() + 30_000;
while (!(await open(port))) {
  if (Date.now() > end) throw new Error('the daemon did not listen');
  await new Promise((r) => setTimeout(r, 100));
}
const token = fs.readFileSync(path.join(at.data, 'daemon-token'), 'utf8').trim();

const dist = path.join(here, 'ui');
const types = {
  '.js': 'text/javascript',
  '.css': 'text/css',
  '.html': 'text/html',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.woff2': 'font/woff2',
};
const server = http.createServer((req, res) => {
  let file = path.join(dist, path.normalize(decodeURIComponent(new URL(req.url, 'http://x').pathname)));
  if (!file.startsWith(dist) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) {
    file = path.join(dist, 'index.html');
  }
  res.writeHead(200, { 'content-type': types[path.extname(file)] ?? 'application/octet-stream' });
  fs.createReadStream(file).pipe(res);
});
await new Promise((r) => server.listen(Number(uiPort), '127.0.0.1', r));

const init = path.join(dir, 'init.js');
const proof = JSON.stringify({ port, token, folder: at.project });
const stub = fs.readFileSync(path.join(here, 'tauri-stub.js'), 'utf8');
fs.writeFileSync(init, `window.__PROOF__ = ${proof};\nlocalStorage.setItem('hmux.theme', 'system');\n${stub}`);
fs.writeFileSync(ready, JSON.stringify({ url: `http://127.0.0.1:${uiPort}/`, initScript: init }));
