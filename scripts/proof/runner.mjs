// Runs Proof scripts and records what they saw:
//   node runner.mjs <job.json>
// Writes <job.out>/result.json and exits 0 whenever it could run, whatever the
// scripts did. Exit 2: the browser did not start. hmux embeds this file and
// writes it elsewhere to run it, so it imports nothing from this folder.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const HEIGHT = 900;
const LIMIT_MS = 120_000;
const OUTPUT_TAIL = 8000;

const job = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
const limit = job.limitMs ?? LIMIT_MS;
const sizes = job.sizes.length ? job.sizes : [1280];
const largest = Math.max(...sizes);
fs.mkdirSync(job.out, { recursive: true });

const result = { sandbox: true, scripts: [], screens: [] };

const beside = (name) => fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), name), 'utf8');
const rules = job.measure ? { layout: beside('layout.js'), styles: beside('styles.js') } : null;

const SHOTS_PER_SCREEN = 10;
const THEMES = ['light', 'dark'];
const STILL = '*, *::before, *::after { animation: none !important; transition: none !important; }';

/** A picture of the page with `box` outlined. */
async function outlined(page, box, file) {
  const mark = await page.evaluateHandle((b) => {
    const el = document.createElement('div');
    el.style.cssText = `position:absolute;left:${b.x}px;top:${b.y}px;width:${b.w}px;height:${b.h}px;outline:2px solid #ff2d55;pointer-events:none;z-index:2147483647`;
    document.documentElement.appendChild(el);
    return el;
  }, box);
  await page.screenshot({ path: path.join(job.out, file), fullPage: true });
  await mark.evaluate((el) => el.remove());
}

/** The layout rules at every size in light and dark, then the style values. */
async function measure(page, base) {
  const layout = [];
  const used = new Map();
  const tokens = new Set();
  const still = await page.addStyleTag({ content: STILL });
  const pictured = new Set();
  const chosen = page.viewportSize();
  const settle = async (width, theme) => {
    await page.setViewportSize({ width, height: HEIGHT });
    await page.emulateMedia({ colorScheme: theme });
    await page.waitForTimeout(300);
  };
  for (const size of sizes) {
    for (const theme of THEMES) {
      await settle(size, theme);
      for (const f of await page.evaluate(rules.layout)) {
        let shot = null;
        const key = `${f.rule} ${f.selector}`;
        if (!pictured.has(key) && pictured.size < SHOTS_PER_SCREEN) {
          pictured.add(key);
          shot = `${base}-${pictured.size}-${f.rule}-${size}-${theme}.png`;
          await outlined(page, f.box, shot);
        }
        layout.push({ size, theme, ...f, shot });
      }
    }
  }
  for (const theme of THEMES) {
    await settle(largest, theme);
    const found = await page.evaluate(rules.styles);
    for (const u of found.used) used.set(`${u.prop} ${u.value}`, used.get(`${u.prop} ${u.value}`) ?? u);
    for (const t of found.tokens) tokens.add(t);
  }
  await still.evaluate((el) => el.remove());
  await page.emulateMedia({ colorScheme: null });
  await page.setViewportSize(chosen);
  return { layout, styles: { used: [...used.values()], tokens: [...tokens] } };
}

const slug = (text) =>
  String(text).toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '').slice(0, 40) || 'screen';

/** Rejects after the script's limit. */
function timed(promise) {
  let timer;
  const late = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`timed out after ${limit / 1000} s`)), limit);
  });
  return Promise.race([promise, late]).finally(() => clearTimeout(timer));
}

function command(script) {
  return new Promise((resolve) => {
    const child = spawn('/bin/sh', ['-c', `exec 2>&1\n${script.body}`], {
      cwd: job.cwd,
      stdio: ['ignore', 'pipe', 'ignore'],
      detached: true,
    });
    let output = Buffer.alloc(0);
    child.stdout.on('data', (d) => (output = Buffer.concat([output, d]).subarray(-OUTPUT_TAIL)));
    const killGroup = () => {
      try {
        process.kill(-child.pid, 'SIGKILL');
      } catch {
        // Already gone.
      }
    };
    let late = false;
    const timer = setTimeout(() => ((late = true), killGroup()), limit);
    // A background job left running would hold the pipe open.
    child.on('exit', () => setTimeout(killGroup, 500));
    child.on('error', (e) => resolve({ ok: false, error: e.message, output: '' }));
    child.on('close', (code) => {
      clearTimeout(timer);
      const ok = !late && code === 0;
      const error = late ? `timed out after ${limit / 1000} s` : ok ? null : `exit ${code}`;
      resolve({ ok, error, output: output.toString('utf8') });
    });
  });
}

async function browserScript(browser, script, record) {
  const context = await browser.newContext({ viewport: { width: largest, height: HEIGHT } });
  const lines = [];
  let checks = 0;
  context.on('console', (m) => m.type() === 'error' && record.consoleErrors.push(m.text()));
  context.on('weberror', (e) => record.consoleErrors.push(e.error().message));
  context.on('requestfailed', (r) => {
    const why = r.failure()?.errorText ?? 'failed';
    // Cancelled by a navigation.
    if (why !== 'net::ERR_ABORTED') record.failedRequests.push(`${r.method()} ${r.url()}: ${why}`);
  });
  context.on('response', (r) => {
    if (r.status() >= 500) record.failedRequests.push(`${r.request().method()} ${r.url()}: ${r.status()}`);
  });
  try {
    if (job.initScript) await context.addInitScript({ path: job.initScript });
    const page = await context.newPage();
    page.setDefaultTimeout(Math.min(limit, 20_000));
    const expect = (ok, what) => {
      checks += 1;
      lines.push(`${ok ? 'ok ' : 'FAIL'} ${what}`);
      if (!ok) throw new Error(what);
    };
    const reload = () => page.reload({ waitUntil: 'load' });
    let shots = 0;
    const screen = async (name) => {
      shots += 1;
      const file = `${script.id.replace(/[^\w-]/g, '-')}-${shots}-${slug(name)}.png`;
      await page.screenshot({ path: path.join(job.out, file), fullPage: true });
      record.shots.push(file);
      const found = rules ? await measure(page, file.slice(0, -4)) : { layout: [], styles: null };
      result.screens.push({ name: String(name), script: script.id, ...found });
    };
    const AsyncFunction = (async () => {}).constructor;
    const body = new AsyncFunction('page', 'expect', 'screen', 'reload', 'url', script.body);
    await timed(
      (async () => {
        if (job.url) await page.goto(job.url, { waitUntil: 'load' });
        await body(page, expect, screen, reload, job.url);
      })(),
    );
    if (!checks) throw new Error('the script checks nothing: it never calls expect');
    record.ok = true;
  } catch (e) {
    record.error = String(e?.message ?? e);
  } finally {
    record.output = lines.join('\n').slice(-OUTPUT_TAIL);
    await context.close().catch(() => {});
  }
}

async function launch() {
  const require = createRequire(path.join(path.resolve(process.env.HMUX_PLAYWRIGHT ?? '.'), 'index.js'));
  const { chromium } = require('playwright');
  try {
    return await chromium.launch({ headless: true, chromiumSandbox: true });
  } catch (e) {
    if (process.platform !== 'linux') throw e;
    const browser = await chromium.launch({ headless: true, chromiumSandbox: false });
    result.sandbox = false;
    return browser;
  }
}

let browser = null;
if (job.scripts.some((s) => s.kind === 'browser')) {
  try {
    browser = await launch();
  } catch (e) {
    console.error(`the browser did not start: ${e.message}`);
    process.exit(2);
  }
}
for (const script of job.scripts) {
  const record = {
    id: script.id,
    ok: false,
    error: null,
    output: '',
    shots: [],
    consoleErrors: [],
    failedRequests: [],
  };
  if (script.kind === 'command') Object.assign(record, await command(script));
  else await browserScript(browser, script, record);
  result.scripts.push(record);
}
await browser?.close().catch(() => {});
fs.writeFileSync(path.join(job.out, 'result.json'), JSON.stringify(result, null, 1));
process.exit(0);
