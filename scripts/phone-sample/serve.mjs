#!/usr/bin/env node
// Sample questions for the iPhone app in the iOS Simulator (debug builds).
// usage: node scripts/phone-sample/serve.mjs <simulator udid>
//
// Runs a stand-in hmux server and an sshd of its own, both on 127.0.0.1 only,
// then opens the installed app connected to them. Edit questions.json and the
// app updates; answers are printed here and nothing real receives them.
// Ctrl-C stops both; start again to get answered questions back.
import { execFileSync, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, rmSync, watchFile, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { homedir, userInfo } from 'node:os';
import { join } from 'node:path';

const udid = process.argv[2];
if (!udid) {
  console.error('usage: node scripts/phone-sample/serve.mjs <simulator udid>');
  process.exit(2);
}
const APP = 'com.hmux.phone';
const PORT = 47700;
const SSH_PORT = 47722;
const TOKEN = 'phone-sample';
const FILE = join(import.meta.dirname, 'questions.json');
const dir = join(homedir(), 'Library/Caches/hmux-phone-sample');
mkdirSync(dir, { recursive: true, mode: 0o700 });

const started = Date.now();
const answered = new Set();
const clients = new Set();

function questions() {
  return JSON.parse(readFileSync(FILE, 'utf8'))
    .filter((q) => !answered.has(q.key))
    .map(({ minutesAgo = 0, ...q }) => ({ workspaceId: q.workspaceName, askedMs: started - minutesAgo * 60_000, ...q }));
}

function call(method, args) {
  if (method === 'open_questions') return questions();
  if (method === 'answer_open_question') {
    const open = questions().some((q) => q.key === args.key);
    if (open) answered.add(args.key);
    console.log(open ? 'answered' : 'already gone', args.key, JSON.stringify(args.reply));
    if (open) changed();
    return { answered: open };
  }
  if (method === 'get_state') return { workspaces: [], agents: [] };
  if (method === 'phone_register') return null;
  throw new Error(`no such method: ${method}`);
}

function changed() {
  for (const send of clients) send({ type: 'event', event: 'board-changed', data: {} });
}

function onFrame(f, send, close, session) {
  if (f.type === 'hello' || f.type === 'control') {
    if (f.token !== TOKEN) return close();
    if (f.type === 'control') return send({ type: 'control', version: 'sample', protocol: 1, build: 'sample' });
    session.ready = true;
    return send({ type: 'welcome', protocol: 1, daemon_version: 'sample' });
  }
  if (!session.ready) return close();
  if (f.type === 'subscribe') return clients.add(send);
  if (f.type !== 'call') return;
  try {
    send({ type: 'result', id: f.id, ok: call(f.method, f.args ?? {}) });
  } catch (e) {
    send({ type: 'error', id: f.id, code: 'failed', message: e.message });
  }
}

/** One WebSocket message, as RFC 6455 frames it. */
function frame(op, body) {
  const n = body.length;
  const head = n < 126 ? Buffer.from([0x80 | op, n]) : Buffer.alloc(n < 65536 ? 4 : 10);
  if (n >= 126) {
    head[0] = 0x80 | op;
    head[1] = n < 65536 ? 126 : 127;
    if (n < 65536) head.writeUInt16BE(n, 2);
    else head.writeBigUInt64BE(BigInt(n), 2);
  }
  return Buffer.concat([head, body]);
}

const server = createServer((_, res) => res.writeHead(426).end());
server.on('upgrade', (req, socket) => {
  const accept = createHash('sha1').update(`${req.headers['sec-websocket-key']}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest('base64');
  socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
  const send = (f) => socket.write(frame(1, Buffer.from(JSON.stringify(f))));
  const close = () => socket.end(frame(8, Buffer.alloc(0)));
  const session = { ready: false };
  let buf = Buffer.alloc(0);
  let text = [];
  socket.on('data', (d) => {
    buf = Buffer.concat([buf, d]);
    while (buf.length >= 6) {
      let n = buf[1] & 127;
      let at = 2;
      if (n === 126) [n, at] = [buf.readUInt16BE(2), 4];
      else if (n === 127) {
        if (buf.length < 10) return;
        [n, at] = [Number(buf.readBigUInt64BE(2)), 10];
      }
      if (buf.length < at + 4 + n) return;
      const [fin, op, mask] = [buf[0] & 128, buf[0] & 15, buf.subarray(at, at + 4)];
      const body = Buffer.from(buf.subarray(at + 4, at + 4 + n)).map((b, i) => b ^ mask[i % 4]);
      buf = buf.subarray(at + 4 + n);
      if (op === 8) return close();
      if (op === 9) socket.write(frame(10, body));
      if (op > 1) continue;
      text.push(body);
      if (!fin) continue;
      const message = Buffer.concat(text).toString();
      text = [];
      onFrame(JSON.parse(message), send, close, session);
    }
  });
  socket.on('close', () => clients.delete(send));
  socket.on('error', () => socket.destroy());
});

function launch(env) {
  const child = Object.fromEntries(Object.entries(env).map(([k, v]) => [`SIMCTL_CHILD_${k}`, String(v)]));
  execFileSync('xcrun', ['simctl', 'launch', '--terminate-running-process', udid, APP], { env: { ...process.env, ...child }, stdio: 'inherit' });
}

const file = (name) => join(dir, name);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

await new Promise((ok, fail) => server.once('error', fail).listen(PORT, '127.0.0.1', ok));
writeFileSync(file('token'), TOKEN);
if (!existsSync(file('host_key'))) execFileSync('ssh-keygen', ['-q', '-t', 'ed25519', '-N', '', '-f', file('host_key')]);

// The app writes its public key when it opens; only that key gets in, and only to PORT.
rmSync(file('phone.pub'), { force: true });
const env = { HMUX_PHONE_SSH_PORT: SSH_PORT, HMUX_PHONE_KEY_FILE: file('phone.pub'), HMUX_PHONE_QUIET_ALERTS: 1 };
launch(env);
for (let i = 0; i < 50 && !existsSync(file('phone.pub')); i++) await sleep(200);
const key = readFileSync(file('phone.pub'), 'utf8').trim();
writeFileSync(file('authorized_keys'), `restrict,port-forwarding,permitopen="127.0.0.1:${PORT}" ${key}\n`, { mode: 0o600 });
writeFileSync(
  file('sshd_config'),
  [
    `Port ${SSH_PORT}`,
    'ListenAddress 127.0.0.1',
    `HostKey "${file('host_key')}"`,
    `AuthorizedKeysFile "${file('authorized_keys')}"`,
    'PidFile none',
    'UsePAM no',
    'PasswordAuthentication no',
    'KbdInteractiveAuthentication no',
    `AllowUsers ${userInfo().username}`,
  ].join('\n') + '\n',
);
const sshd = spawn('/usr/sbin/sshd', ['-D', '-e', '-f', file('sshd_config')], { stdio: ['ignore', 'inherit', 'inherit'] });
const stop = (code) => {
  sshd.kill();
  process.exit(code);
};
sshd.on('exit', (code) => {
  console.error(`sshd ended (${code})`);
  process.exit(1);
});
process.on('SIGINT', () => stop(0));
process.on('SIGTERM', () => stop(0));
await sleep(500);

// Adding it again is refused by name, so this is safe on every start.
launch({ ...env, HMUX_PHONE_REMOTE: `${userInfo().username}@127.0.0.1:${PORT}`, HMUX_PHONE_TOKEN_FILE: file('token') });
watchFile(FILE, { interval: 500 }, changed);
console.log(`sample questions on; edit ${FILE}`);
