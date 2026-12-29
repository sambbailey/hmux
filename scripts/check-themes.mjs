#!/usr/bin/env node
// CI gate for built-in themes (docs/superpowers/specs/2026-12-03-themes-design.md).
//  1. No colour literals (#hex, rgb()/rgba()) in component styles: colours come from
//     the tokens in ui/src/styles.css so every theme can re-colour them.
//  2. Each theme's palette meets WCAG AA for the pairs that matter, and defines every
//     colour token `:root` (Dark) defines.
// Usage: node scripts/check-themes.mjs [--literals-only <file>]
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { dirname, join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const APP = join(root, 'ui/src/app');
const STYLES = join(root, 'ui/src/styles.css');
const LITERAL = /#[0-9a-fA-F]{3,8}\b|rgba?\(/g;
/** Files that legitimately hold colours: palettes and identity hue lists, tests, the mock. */
const SKIP = new Set(['mock-api.ts', 'terminal-themes.ts', 'rail.ts', 'acp-subagents.ts', 'team-tray.ts']);

function walk(dir) {
  return readdirSync(dir).flatMap((n) => {
    const p = join(dir, n);
    return statSync(p).isDirectory() ? walk(p) : [p];
  });
}

/** Lines of `text` outside the `:root {}` and `[data-theme=…] {}` token blocks (CSS only). */
function outsideTokenBlocks(text) {
  const out = [];
  let skipping = false;
  text.split('\n').forEach((line, i) => {
    if (!skipping && /^(:root(, \[data-theme='dark'\])?|\[data-theme=[^\]]+\])\s*\{/.test(line)) skipping = true;
    if (!skipping) out.push([i + 1, line]);
    if (skipping && /^\}/.test(line)) skipping = false;
  });
  return out;
}

export function scanLiterals(file, text, cssBlocks = false) {
  const lines = cssBlocks ? outsideTokenBlocks(text) : text.split('\n').map((l, i) => [i + 1, l]);
  const hits = [];
  for (const [n, line] of lines) {
    if (line.includes('theme-ok')) continue;
    for (const m of line.matchAll(LITERAL)) hits.push(`${file}:${n}: colour literal "${m[0]}"`);
  }
  return hits;
}

// ---------- contrast ----------
function parseBlocks(css) {
  const blocks = {};
  const stripped = css.replace(/\/\*[\s\S]*?\*\//g, '');
  for (const m of stripped.matchAll(/(^|\n)(:root(?:, \[data-theme='dark'\])?|\[data-theme='([\w-]+)'\])\s*\{([^}]*)\}/g)) {
    const name = m[2].startsWith(':root') ? 'dark' : m[3];
    const vars = {};
    for (const d of m[4].matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) vars[d[1]] = d[2].trim();
    blocks[name] = { ...(blocks[name] ?? {}), ...vars };
  }
  return blocks;
}

function lum(hex) {
  const c = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
  const [r, g, b] = c.map((x) => (x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
export function ratio(a, b) {
  const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

const BGS = ['--pane-bg', '--sidebar-bg', '--surface', '--pop-bg'];
const TEXT_ON_BGS = ['--text', '--text-2', '--text-3', '--danger', '--st-needs-you', '--st-done', '--accent', '--tag-dev', '--tag-qa', '--tag-beta', '--tool-ok', '--tool-run'];
/** Code colours: only ever on the editor's ground. */
const CODE = ['--syn-prop', '--syn-str', '--syn-num', '--syn-kw', '--syn-fn', '--syn-type'];
/** Dark's two existing misses, recorded as exceptions rather than changed (Dark must not change). */
const KNOWN_DARK_EXCEPTIONS = new Set([
  'dark: --text-3 on --surface',
  'dark: --switch-knob on --accent-fill',
  'dark: --on-badge on --st-needs-you', // white count on the amber notification pill
]);
/** Tokens that are identical in every theme, so a theme block need not repeat them. */
const JOB_HUES = ['frontend', 'backend', 'tests', 'docs', 'security', 'devops', 'design', 'data'].map((j) => `--job-${j}`);
const SAME_EVERYWHERE = new Set(['--img-chip-bg', '--img-chip-fg', ...JOB_HUES]);
const isHex = (v) => /^#[0-9a-fA-F]{6}$/.test(v ?? '');

/** `color-mix(in srgb, a pct%, b)` of two #rrggbb colours. */
function mix(a, b, pct) {
  const channel = (i) => Math.round((parseInt(a.slice(i, i + 2), 16) * pct + parseInt(b.slice(i, i + 2), 16) * (100 - pct)) / 100);
  return '#' + [1, 3, 5].map((i) => channel(i).toString(16).padStart(2, '0')).join('');
}

export function checkPalettes(css) {
  const blocks = parseBlocks(css);
  const errors = [];
  const dark = blocks.dark ?? {};
  const colourTokens = Object.entries(dark)
    .filter(([k, v]) => /^#|^rgba?\(|^\d+px|shadow/.test(v) || k === '--shadow-pop')
    .map(([k]) => k)
    .filter((k) => !SAME_EVERYWHERE.has(k) && !['--ident-strength'].includes(k) && !/^--(font|titlebar|ease|text-scale)/.test(k));
  for (const theme of ['dark', ...Object.keys(blocks).filter((k) => k !== 'dark')]) {
    const t = blocks[theme];
    if (!t) { errors.push(`${theme}: no palette block`); continue; }
    if (theme !== 'dark') {
      for (const k of [...colourTokens, '--ident-strength']) {
        if (!(k in t)) errors.push(`${theme}: missing ${k}`);
      }
    }
    const v = (k) => t[k] ?? dark[k];
    const test = (fg, bg, min) => {
      const a = v(fg), b = v(bg);
      if (!isHex(a) || !isHex(b)) { errors.push(`${theme}: ${fg} or ${bg} is not a #rrggbb colour`); return; }
      const r = ratio(a, b);
      if (r < min && !KNOWN_DARK_EXCEPTIONS.has(`${theme}: ${fg} on ${bg}`)) {
        errors.push(`${theme}: ${fg} on ${bg} = ${r.toFixed(2)} (< ${min})`);
      }
    };
    for (const fg of TEXT_ON_BGS) for (const bg of BGS) test(fg, bg, 4.5);
    for (const fg of CODE) test(fg, '--pane-bg', 4.5);
    test('--primary-fg', '--primary-bg', 4.5);
    test('--on-needs-you', '--st-needs-you', 4.5);
    test('--on-badge', '--st-needs-you', 4.5);
    test('--text', '--needs-you-bg', 4.5);
    test('--switch-knob', '--accent-fill', 3);
    if (theme !== 'dark') test('--field-border', '--pane-bg', 3);
    // Teammate characters are drawn in their job's hue toned towards the text.
    const strength = parseFloat(v('--ident-strength') ?? '100');
    for (const hue of JOB_HUES.filter((k) => v(k))) {
      const drawn = mix(v(hue), v('--text'), strength);
      for (const bg of ['--sidebar-bg', '--pane-bg']) {
        const r = ratio(drawn, v(bg));
        if (r < 3) errors.push(`${theme}: ${hue} mixed on ${bg} = ${r.toFixed(2)} (< 3)`);
      }
    }
  }
  return errors;
}

// ---------- main ----------
function main(argv) {
  if (argv[0] === '--literals-only') {
    const f = argv[1];
    const hits = scanLiterals(f.split('/').pop(), readFileSync(f, 'utf8'));
    hits.forEach((h) => console.error(h));
    return hits.length ? 1 : 0;
  }
  const errors = [];
  for (const f of walk(APP)) {
    const base = f.split('/').pop();
    // Components keep their styles inline (.ts) or beside them (.css, .html).
    if (!/\.(ts|css|html)$/.test(f) || f.endsWith('.spec.ts') || SKIP.has(base)) continue;
    errors.push(...scanLiterals(relative(root, f), readFileSync(f, 'utf8')));
  }
  const css = readFileSync(STYLES, 'utf8');
  errors.push(...scanLiterals(relative(root, STYLES), css, true));
  errors.push(...checkPalettes(css));
  errors.forEach((e) => console.error(e));
  if (!errors.length) console.log('check-themes: ok');
  return errors.length ? 1 : 0;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) process.exit(main(process.argv.slice(2)));
