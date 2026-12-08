// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Runs one page in Playwright Chromium and turns its result into a test exit status.
// Used by wasm_browser_page (browser_test.bzl). Arguments:
//   --dist DIR          served at /dist/ (wasm-bindgen --target web output)
//   --page FILE         served at /
//   --file FILE         served at /<basename> (repeatable)
//   --timeout-ms N      maximum time for navigation, scenario and result
//   --scenario FILE     a module that drives the page
// A scenario exports `run(page, context)` and optionally `init(page, context)`, which runs before the
// first navigation. `context` has `files` (the served file names).
// Environment: PLAYWRIGHT_MODULE (path to the playwright package), PLAYWRIGHT_BROWSERS_PATH.
// The page must set window.__result to an object; `ok: true` passes the test.
import { createServer } from 'node:http';
import { spawnSync } from 'node:child_process';
import { closeSync, mkdirSync, openSync } from 'node:fs';
import { access, readdir, readFile, stat } from 'node:fs/promises';
import { constants } from 'node:fs';
import { basename, extname, join, relative, resolve } from 'node:path';
import { createRequire } from 'node:module';
import { pathToFileURL } from 'node:url';

const args = { files: [], timeoutMs: 120000 };
const argv = process.argv.slice(2);
for (let i = 0; i < argv.length; i++) {
  const value = argv[i + 1];
  switch (argv[i]) {
    case '--dist': args.dist = resolve(value); i++; break;
    case '--page': args.page = resolve(value); i++; break;
    case '--file': args.files.push(resolve(value)); i++; break;
    case '--timeout-ms': args.timeoutMs = Number(value); i++; break;
    case '--scenario': args.scenario = resolve(value); i++; break;
    default:
      // Extra words from the test runner (for example libtest filters) are ignored.
      break;
  }
}
if (!args.dist || !args.page || !Number.isFinite(args.timeoutMs) || args.timeoutMs <= 0) {
  console.error('browser_test_driver: --dist and --page are required; --timeout-ms must be finite and positive');
  process.exit(2);
}

const types = {
  '.html': 'text/html',
  '.css': 'text/css',
  '.js': 'text/javascript',
  '.mjs': 'text/javascript',
  '.wasm': 'application/wasm',
  '.json': 'application/json',
};
const named = new Map(args.files.map((f) => [`/${basename(f)}`, f]));

const server = createServer(async (req, res) => {
  const path = decodeURIComponent(new URL(req.url, 'http://x').pathname);
  let file;
  if (path === '/favicon.ico') {
    res.writeHead(204).end();
    return;
  }
  if (path === '/' || path === '/index.html') file = args.page;
  else if (named.has(path)) file = named.get(path);
  else if (path.startsWith('/dist/') && !path.includes('..')) file = join(args.dist, path.slice(6));
  if (!file) {
    res.writeHead(404).end();
    return;
  }
  try {
    const body = await readFile(file);
    res.writeHead(200, {
      'content-type': types[extname(file)] ?? 'application/octet-stream',
      'cache-control': 'no-store',
    });
    res.end(body);
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise((ok) => server.listen(0, '127.0.0.1', ok));
const url = `http://127.0.0.1:${server.address().port}/`;

const sizes = {};
try {
  for (const entry of await readdir(args.dist)) {
    const info = await stat(join(args.dist, entry));
    if (info.isFile()) sizes[entry] = info.size;
  }
  // Extra files are keyed by their path, since several can share a basename.
  for (const f of args.files) sizes[relative(process.cwd(), f)] = (await stat(f)).size;
} catch (e) {
  console.error(`browser_test_driver: cannot list ${args.dist}: ${e}`);
}

// Playwright writes Chromium stderr to the test log when browser debugging is enabled.
process.env.DEBUG = [process.env.DEBUG, 'pw:browser'].filter(Boolean).join(',');
const require = createRequire(import.meta.url);
const playwrightPath = process.env.PLAYWRIGHT_MODULE;
if (!playwrightPath) {
  console.error('browser_test_driver: PLAYWRIGHT_MODULE is not set (set [cinema] playwright_module)');
  process.exit(2);
}
let browserType;
try {
  if (!process.version.startsWith('v24.')) throw new Error(`Node ${process.version} is not 24 (set [cinema] node)`);
  if (!process.env.PLAYWRIGHT_BROWSERS_PATH) throw new Error('set [cinema] playwright_browsers');
  if (!(await stat(process.env.PLAYWRIGHT_BROWSERS_PATH)).isDirectory()) {
    throw new Error('set [cinema] playwright_browsers to a browser directory');
  }
  const version = require(resolve(playwrightPath, 'package.json')).version;
  if (version !== '1.59.1') throw new Error(`Playwright ${version} is not 1.59.1 (set [cinema] playwright_module)`);
  browserType = require(resolve(playwrightPath)).chromium;
  await access(browserType.executablePath(), constants.X_OK);
} catch (error) {
  console.error(`browser_test_driver: invalid [cinema] playwright_module or playwright_browsers: ${error}`);
  server.close();
  process.exit(2);
}

let status = 1;
const launchStart = Date.now();
let lockFd;
let lockWaitMs = Number(process.env.CINEMA_GPU_LOCK_WAIT_MS ?? 0);
if (!process.env.CINEMA_GPU_LOCK_HELD) {
  const home = process.env.HOME;
  if (!home) throw new Error('HOME is required for the per-user GPU lock');
  const lockDir = join(home, '.cache', 'cinema');
  mkdirSync(lockDir, {recursive: true});
  lockFd = openSync(join(lockDir, 'local-gpu.lock'), 'a');
  const waiting = Date.now();
  const locked = spawnSync('flock', ['-x', '3'], {stdio: ['ignore', 'inherit', 'inherit', lockFd]});
  if (locked.status !== 0) throw new Error(`GPU lock failed: ${locked.error ?? locked.status}`);
  lockWaitMs = Date.now() - waiting;
}
console.log(`browser_test_driver: GPU lock wait ${lockWaitMs} ms`);
const browser = await browserType.launch({ headless: true });
try {
  const launchMs = Date.now() - launchStart;
  const page = await browser.newPage();
  await page.addInitScript(() => {
    window.addEventListener('error', event => {
      const e = event.error;
      console.log('uncaught page error', JSON.stringify({message: e?.message, stack: e?.stack, code: e?.code,
        path: e?.path, hint: e?.hint, filename: event.filename, lineno: event.lineno, colno: event.colno}));
    });
    window.addEventListener('unhandledrejection', event => {
      const e = event.reason;
      console.log('unhandled page rejection', JSON.stringify({message: e?.message, stack: e?.stack,
        code: e?.code, path: e?.path, hint: e?.hint, reason: String(e)}));
    });
  });
  page.on('console', (m) => console.log(`[page ${m.type()}] ${m.text()}`));
  let rejectPageError;
  const pageError = new Promise((_, reject) => { rejectPageError = reject; });
  page.on('pageerror', (e) => {
    const detail = [e.stack, e.message, String(e)].find(text => typeof text === 'string' && text.trim()) ?? 'unknown page error';
    console.log(`[page error] ${detail}`);
    rejectPageError(new Error(`page error: ${detail}`));
  });
  const loadStart = Date.now();
  let timer;
  let result;
  try {
    result = await Promise.race([
      (async () => {
        const scenario = args.scenario ? await import(pathToFileURL(args.scenario).href) : null;
        if (scenario && typeof scenario.run !== 'function') throw new Error('scenario must export run(page)');
        const context = { files: [...named.keys()].map((p) => p.slice(1)) };
        // An optional `init(page, context)` runs before the first navigation, so an init script
        // added there sees the page from its first script.
        if (typeof scenario?.init === 'function') await scenario.init(page, context);
        await page.goto(url, { waitUntil: 'load' });
        if (scenario) await scenario.run(page, context);
        await page.waitForFunction(() => window.__result !== undefined, null, {
          timeout: args.timeoutMs,
        });
        return page.evaluate(() => window.__result);
      })(),
      pageError,
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error(`scenario timed out after ${args.timeoutMs} ms`)), args.timeoutMs);
      }),
    ]);
  } finally {
    clearTimeout(timer);
  }
  // A page that cannot draw here sets `unavailable: true`; its UNAVAILABLE line says why.
  if (result && result.unavailable === true) {
    const line = String(result.error).split('\n').find((l) => l.includes('UNAVAILABLE:'));
    console.log(line ? line.slice(line.indexOf('UNAVAILABLE:')) : 'UNAVAILABLE');
  }
  const report = {
    env: {LD_LIBRARY_PATH: process.env.LD_LIBRARY_PATH ?? null, VK_ICD_FILENAMES: process.env.VK_ICD_FILENAMES ?? null,
      MESA_VK_DEVICE_SELECT: process.env.MESA_VK_DEVICE_SELECT ?? null,
      LIBGL_ALWAYS_SOFTWARE: process.env.LIBGL_ALWAYS_SOFTWARE ?? null,
      DISPLAY: process.env.DISPLAY ?? null, XAUTHORITY: process.env.XAUTHORITY ?? null},
    browserExecutable: browserType.executablePath(),
    browserVersion: browser.version(),
    display: process.env.DISPLAY ?? null,
    launchMs,
    lockWaitMs,
    pageMs: Date.now() - loadStart,
    sizes,
    result,
  };
  console.log(`BROWSER_RESULT ${JSON.stringify(report)}`);
  status = result && result.ok === true ? 0 : 1;
} catch (e) {
  console.log(`browser_test_driver: ${e.stack ?? e}`);
} finally {
  await browser.close();
  server.close();
  if (lockFd !== undefined) closeSync(lockFd);
}
process.exit(status);
