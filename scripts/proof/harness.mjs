// Shared by the runner's tests: serve a folder and run one job.
import { execFile } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const here = path.dirname(fileURLToPath(import.meta.url));
export const skip = process.env.HMUX_PLAYWRIGHT
  ? false
  : 'HMUX_PLAYWRIGHT is unset: no browser to run';

export async function serve() {
  const server = http.createServer((req, res) => {
    const name = new URL(req.url, 'http://x').pathname.slice(1) || 'fixture-app.html';
    const file = path.join(here, path.basename(name));
    if (name === 'broken') return res.writeHead(500).end('broken');
    if (!fs.existsSync(file)) return res.writeHead(404).end();
    res.writeHead(200, { 'content-type': 'text/html' });
    fs.createReadStream(file).pipe(res);
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    close: () => new Promise((r) => (server.closeAllConnections(), server.close(r))),
  };
}

/** Run `scripts` through runner.mjs; returns its result and out folder. */
export async function run(scripts, extra = {}) {
  const out = fs.mkdtempSync(path.join(os.tmpdir(), 'runner-test-'));
  const job = { url: null, initScript: null, out, cwd: out, sizes: [1280], measure: false, scripts, ...extra };
  const file = path.join(out, 'job.json');
  fs.writeFileSync(file, JSON.stringify(job));
  const { code, stderr } = await new Promise((resolve) => {
    execFile(process.execPath, [path.join(here, 'runner.mjs'), file], (e, _out, stderr) =>
      resolve({ code: e?.code ?? 0, stderr }),
    );
  });
  if (code !== 0) throw new Error(`runner exited ${code}: ${stderr}`);
  return { out, result: JSON.parse(fs.readFileSync(path.join(out, 'result.json'), 'utf8')) };
}
