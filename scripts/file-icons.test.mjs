// The icon tables (ui/src/app/file-icon.ts) and ui/public/file-icons agree.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { test } from 'node:test';
import { allIcons } from '../ui/src/app/file-icon.ts';

const dir = new URL('../ui/public/file-icons/', import.meta.url);
const files = readdirSync(dir).filter((f) => f.endsWith('.svg')).sort();

test('every icon the tables name is there, and none is unused', () => {
  assert.deepEqual(files.map((f) => `file-icons/${f}`), allIcons());
});

test('the icons hold no scripts and link to nothing outside themselves', () => {
  for (const f of files) {
    const svg = readFileSync(new URL(f, dir), 'utf8');
    assert.match(svg, /<svg[\s>]/, f);
    assert.doesNotMatch(svg, /<script|<foreignObject|\son\w+=|href="(?!#)|url\(["']?(?!["']?#)/i, f);
  }
});
