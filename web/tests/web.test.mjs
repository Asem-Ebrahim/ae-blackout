import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';

const { instance } = await WebAssembly.instantiate(await readFile(new URL('../dist/engine.wasm', import.meta.url)));
const x = instance.exports;
function ask(...parts) {
  const input = new TextEncoder().encode(parts.join('\0'));
  const at = x.alloc(input.length);
  new Uint8Array(x.memory.buffer, at, input.length).set(input);
  const packed = BigInt.asUintN(64, x.ask(at, input.length));
  const ptr = Number(packed >> 32n), len = Number(packed & 0xffffffffn);
  const text = new TextDecoder().decode(new Uint8Array(x.memory.buffer, ptr, len));
  x.free(ptr, len);
  return JSON.parse(text);
}
const file = (p) => readFile(new URL(`../../examples/shop/${p}`, import.meta.url), 'utf8');
const files = ['compose.yml', await file('compose.yml'), 'nginx.conf', await file('nginx.conf')];

test('answers in the browser like in the terminal', () => {
  // The same numbers are checked in tests/cli.rs.
  const r = ask('summary', '200', '0', ...files);
  assert.equal(r.requests, 11993);
  assert.equal(r.verdict, 'holds');
});

test('a short crash keeps the shop down, and the changes help', () => {
  const { scenarios, system } = ask('read', '200', '', ...files);
  const db = system.services.findIndex((s) => s.name === 'db');
  const n = String(scenarios.findIndex((s) => s.kind === 'crash' && s.n === db) + 1);
  assert.equal(ask('summary', '200', n, ...files).verdict, 'stays down');
  const [a, b] = ask('fix', '200', 'all', ...files);
  assert.equal(ask('summary', '200', n, 'compose.yml', a, 'nginx.conf', b).verdict, 'recovers');
});

test('explains files it cannot read', () => {
  for (const text of ['', 'services: [', 'a: 1', 'services: {}', '\u0000', '💥: {']) {
    assert.equal(typeof ask('read', '200', '', 'compose.yml', text).error, 'string', text);
  }
});

test('uses the same memory again', () => {
  const before = x.memory.buffer.byteLength;
  for (let i = 0; i < 20; i++) ask('summary', '200', '6', ...files);
  assert.ok(x.memory.buffer.byteLength < before * 4 + 50e6);
});
