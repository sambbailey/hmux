// The browser stand-in must answer every command the app keeps for itself.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { test } from 'node:test';

const read = (file) => fs.readFileSync(new URL(file, import.meta.url), 'utf8');

test('tauri-stub.js answers every name in APP_METHODS', () => {
  const source = read('../../ui/src/app/transport-server.ts');
  const list = source.match(/APP_METHODS[^=]*=\s*new Set\(\[([^\]]*)\]/)?.[1];
  assert.ok(list, 'APP_METHODS was not found');
  const methods = [...list.matchAll(/'([^']+)'/g)].map((m) => m[1]);
  assert.ok(methods.length > 20);
  const stub = read('./tauri-stub.js');
  const missing = methods.filter((name) => !new RegExp(`\\b${name}: \\(`).test(stub));
  assert.deepEqual(missing, []);
});
