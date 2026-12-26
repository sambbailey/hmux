// Run inside the hmux QA window by bench-terminal.sh; __BULK__ is replaced with
// the test file's path. Needs the terminal at window.__hmxTerm, which the app
// does not set: for a benchmark build, add this after `new Terminal(...)` in
// ui/src/app/terminal-pane.component.ts, and do not commit it:
//   (window as unknown as Record<string, unknown>)['__hmxTerm'] = term;
(() => { window.__r = null; (async () => {
  const term = window.__hmxTerm, out = {}, sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const has = (s) => { const b = term.buffer.active; for (let i = b.length - 1; i >= Math.max(0, b.length - 60); i--) if (b.getLine(i)?.translateToString(true).endsWith(s)) return true; return false; };
  const until = async (s, max) => { const t = performance.now(); let last = t, gap = 0;
    while (performance.now() - t < max) { await new Promise(requestAnimationFrame); const n = performance.now(); gap = Math.max(gap, n - last); last = n; if (has(s)) return { ms: Math.round(n - t), worstFrameMs: Math.round(gap) }; }
    return 'timeout'; };
  term.input('clear; cat\r', true); await sleep(700);
  const ts = [];
  for (let i = 0; i < 200; i++) {
    const t0 = performance.now(); let parsed = false;
    await new Promise((res) => { const a = term.onWriteParsed(() => { parsed = true; }); const b = term.onRender(() => { if (parsed) { a.dispose(); b.dispose(); res(); } }); setTimeout(() => { a.dispose(); b.dispose(); res(); }, 500); term.input('x', true); });
    ts.push(performance.now() - t0); await sleep(25 + Math.random() * 17);
  }
  ts.sort((a, b) => a - b);
  out.typing = { median: +ts[100].toFixed(1), p95: +ts[190].toFixed(1) };
  term.input('\x03', true); await sleep(300);
  term.input('cat __BULK__; echo DONE$((1+1))\r', true);
  out.bulk17MB = await until('DONE2', 20000); await sleep(500);
  term.input('while :; do cat __BULK__; done\r', true); await sleep(1000);
  term.input('\x03', true); await sleep(20); term.input('echo STOP$((1+1))\r', true);
  out.ctrlC = await until('STOP2', 15000);
  out.integrity = 0;
  const txt = () => { const b = term.buffer.active, o = []; for (let i = 0; i < b.length; i++) o.push(b.getLine(i).translateToString(true)); return o; };
  for (let k = 0; k < (term.options.scrollback ? 6 : 0); k++) {
    term.input(`clear; head -9000 __BULK__; echo END${'$'}((${k}+100))\r`, true);
    for (let j = 0; j < 60 && !txt().some((l) => l === `END${k + 100}`); j++) await sleep(100);
    await sleep(400);
    const n = txt().filter((l) => /^\d{7} the quick brown fox jumps over the lazy dog and keeps running along$/.test(l)).map((l) => +l.slice(0, 7));
    const run = n.slice(n.lastIndexOf(0));
    if (run.length === 9000 && run.every((v, i) => v === i)) out.integrity++;
  }
  out.vis = document.visibilityState;
  window.__r = out;
})(); return 1; })()
