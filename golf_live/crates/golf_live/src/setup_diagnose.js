// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// golf setup diagnose: tries each thing golf's pages need from the host, one row each.

const status = document.getElementById('status');
status.textContent = 'Running the checks.';
status.className = 'muted';

const names = [
  ['script', 'separate script (data.js)'],
  ['module', 'module import (cinema.js)'],
  ['text', 'fetch of a text file (model.golf-transfer.b64.txt)'],
  ['worker', 'worker (worker.js runs the kernel)'],
  ['wasm', 'wasm (golf_js_bg.wasm)'],
  ['binary', 'binary data (model.golf-transfer)'],
  ['code', 'code'],
  ['database', 'database write'],
];
const results = {};
const cells = {};
const body = document.getElementById('rows');
for (const [key, label] of names) {
  const row = body.insertRow();
  row.insertCell().textContent = label;
  cells[key] = [row.insertCell(), row.insertCell()];
  cells[key][0].textContent = 'waiting';
  cells[key][0].className = 'waiting';
}

function show(key, passed, detail) {
  results[key] = { passed, detail };
  const [result, text] = cells[key];
  result.textContent = passed ? 'passed' : 'failed';
  result.className = passed ? 'passed' : 'failed';
  text.textContent = detail;
}

function within(promise, seconds, what) {
  let timer;
  const late = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${what} did not finish in ${seconds} s`)), seconds * 1000);
  });
  return Promise.race([promise, late]).finally(() => clearTimeout(timer));
}

// Each row has its own time limit; a failure gives its error and the rows after it still run.
async function check(key, seconds, run) {
  try {
    show(key, true, await within(run(), seconds, names.find(([k]) => k === key)[1]));
    return true;
  } catch (error) {
    show(key, false, String(error?.message ?? error));
    return false;
  }
}

// FNV-1a, 32 bits: golf computes the same over the transfer file.
function fnv(bytes) {
  let hash = 0x811c9dc5;
  for (const byte of bytes) hash = Math.imul(hash ^ byte, 0x01000193) >>> 0;
  return hash.toString(16).padStart(8, '0');
}

const data = window.GOLF_SETUP_DIAGNOSE;

function sameBytes(bytes, what) {
  const want = data?.transfer;
  if (!want) throw new Error(`${what} ${bytes.length} bytes; data.js did not load, so there is nothing to compare with`);
  if (bytes.length !== want.bytes || fnv(bytes) !== want.fnv) {
    throw new Error(`${what}: ${bytes.length} bytes, FNV ${fnv(bytes)}; expected ${want.bytes}, ${want.fnv}`);
  }
  return `${bytes.length} bytes, as written`;
}

async function fetched(name) {
  const response = await fetch(name);
  if (!response.ok) throw new Error(`${name}: HTTP ${response.status}`);
  return response;
}

await check('script', 5, async () => {
  if (!Number.isInteger(data?.seed)) throw new Error('data.js did not load');
  return 'loaded';
});
let cinema;
await check('module', 30, async () => {
  cinema = await import('./cinema.js');
  return 'imported';
});
await check('text', 30, async () => {
  const text = await (await fetched('model.golf-transfer.b64.txt')).text();
  const binary = atob(text.trim());
  return sameBytes(Uint8Array.from(binary, (c) => c.charCodeAt(0)), 'decoded');
});
let part;
await check('worker', 120, async () => {
  if (!cinema) throw new Error('needs the module import');
  const viewer = cinema.createViewer(document.getElementById('stage'), { partsList: false, spin: false });
  const model = await viewer.load('model.golf-transfer.b64.txt');
  const instance = model.find('check');
  if (!instance) throw new Error('the model has no part named check');
  part = await instance.part.toPage();
  return 'the part came back from the kernel';
});
await check('wasm', 60, async () => {
  const response = await fetched('golf_js_bg.wasm');
  await WebAssembly.compile(await response.arrayBuffer());
  return 'fetched and compiled';
});
await check('binary', 30, async () => {
  const response = await fetched('model.golf-transfer');
  return sameBytes(new Uint8Array(await response.arrayBuffer()), 'fetched');
});
let code = null;
await check('code', 5, async () => {
  if (!part) throw new Error('needs the part from the kernel');
  const volume = part.volume();
  if (!Number.isFinite(volume)) throw new Error(`the part's volume is ${volume}`);
  code = String(((data?.seed ?? 0) + Math.round(volume) * 7919) % 1000000).padStart(6, '0');
  if (!data) throw new Error(`${code}; data.js did not load, so there is nothing to compare with`);
  if (code !== data.code) throw new Error(`${code}, expected ${data.code} (volume ${volume})`);
  return code;
});
// Last, so the document holds every row; its own row is in it as written, since reading the
// document back shows the write worked.
await check('database', 30, async () => {
  const use = window.claude?.use;
  if (typeof use !== 'function') throw new Error('this host has no database for pages (window.claude.use)');
  const db = await use('db');
  const written = { ...results, database: { passed: true, detail: 'written to diagnose/latest' } };
  await db.doc('diagnose/latest').set({ code, results: written, at: Date.now() });
  return written.database.detail;
});
status.textContent = 'Done.';
