// node --test scripts/  (run by ui's pretest)
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { checkPalettes, ratio, scanLiterals } from './check-themes.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const css = readFileSync(join(here, '../ui/src/styles.css'), 'utf8');

test('a colour literal in a component file fails the gate, naming file and line', () => {
  const r = spawnSync('node', [join(here, 'check-themes.mjs'), '--literals-only', join(here, 'fixtures/theme-literal.ts.txt')], { encoding: 'utf8' });
  assert.equal(r.status, 1);
  assert.match(r.stderr, /theme-literal\.ts\.txt:1: colour literal "#123456"/);
});

test('theme-ok lines and token blocks are not flagged', () => {
  assert.deepEqual(scanLiterals('a.ts', 'mask: #000; /* theme-ok */'), []);
  assert.deepEqual(scanLiterals('x.css', ":root {\n  --a: #fff;\n}\n.b { color: var(--a); }", true), []);
  assert.equal(scanLiterals('x.css', ".b { color: rgba(0,0,0,.5); }", true).length, 1);
});

test('the shipped palettes pass', () => {
  assert.deepEqual(checkPalettes(css), []);
});

test('a low-contrast Light --text-3 fails naming theme and pair', () => {
  const bad = css.replace(/(\[data-theme='light'\][^}]*--text-3:\s*)#66666e/, '$1#b0b0b8');
  assert.notEqual(bad, css);
  const errs = checkPalettes(bad);
  assert.ok(errs.some((e) => e.startsWith('light: --text-3 on --pane-bg')), errs.join('\n'));
});

test('a theme missing a token fails', () => {
  const bad = css.replace(/(\[data-theme='nord'\][^}]*)--tool-ok:\s*#a3be8c;/, '$1');
  assert.ok(checkPalettes(bad).includes('nord: missing --tool-ok'));
});

test('contrast math', () => {
  assert.ok(Math.abs(ratio('#000000', '#ffffff') - 21) < 0.01);
});

test('every theme block is checked, hyphenated ids included', () => {
  const extra = "\n[data-theme='rose-pine'] {\n  --pane-bg: #191724;\n  --text-3: #2a2838;\n}\n";
  const errs = checkPalettes(css + extra);
  assert.ok(errs.some((e) => e.startsWith('rose-pine: --text-3 on --pane-bg')), errs.join('\n'));
});

test('Dark tokens also apply under [data-theme=dark], so a Dark thumbnail inside another theme is dark', () => {
  assert.match(css, /^:root, \[data-theme='dark'\] \{/m);
  const blocks = checkPalettes(css);
  assert.deepEqual(blocks, []);
});

test('the stylesheet is not deferred, so main.ts can load the terminal font it declares', () => {
  const ng = JSON.parse(readFileSync(new URL('../ui/angular.json', import.meta.url), 'utf8'));
  for (const [name, p] of Object.entries(ng.projects)) {
    const { production } = p.architect.build.configurations;
    assert.equal(production.optimization?.styles?.inlineCritical, false, name);
  }
});

test("a teammate hue under 3:1 once mixed is reported with its theme", () => {
  const bad = css.replace(/(\[data-theme='light'\]\s*\{)/, "$1\n  --job-docs: #ffffff;");
  assert.notEqual(bad, css);
  const errs = checkPalettes(bad);
  assert.ok(errs.some((e) => e.startsWith('light: --job-docs mixed on --sidebar-bg')), errs.join('\n'));
});
