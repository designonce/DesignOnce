// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Runs the Cinema JS benchmark: `buck2 run oss//cinema_js/bench:run -- [options]`.
//
//   --scene a,b       scenes (default: every scene in scenes.json)
//   --feature a,b     features (default: all; `base` is always run)
//   --runs N          measured runs of each configuration (default 5)
//   --warmup N        runs first that are not kept (default 1)
//   --frames N        frames timed while the camera turns (default 120)
//   --gpu MODE        `hardware` (default): ANGLE on Vulkan, which takes a discrete GPU first;
//                     `gl`: ANGLE on EGL with no display, which takes the first GPU Mesa lists;
//                     `swiftshader`: software, where only the counts mean anything
//   --vk-icd FILES    the Vulkan drivers to list, `:`-separated (default: VK_ICD_FILENAMES, else
//                     Mesa's hardware drivers and the system's, never lavapipe)
//   --viewport WxH    CSS pixels (default 1600x900); --dpr N (default 1)
//   --label TEXT      a note kept with the results
//   --out DIR         results folder (default ~/.cache/golf-scratch/cinema-bench/results)
//
// Each run starts a new Chromium with a new profile, so every load is cold: no HTTP, compiled code
// or shader cache. Results go to OUT/<machine>/<time>-<commit>.json; the summary, each feature's
// cost over the base, is printed and written beside it as Markdown.
//
// Buck gives `--dist` (Cinema JS's dist and this page) and `--scenes` (the transfer files), and
// the environment PLAYWRIGHT_MODULE and PLAYWRIGHT_BROWSERS_PATH.

import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createReadStream, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { createRequire } from 'node:module';
import { cpus, homedir, totalmem } from 'node:os';
import { extname, join, resolve } from 'node:path';
import { gzipSync } from 'node:zlib';
import { costTables, summarise } from './lib.mjs';

const args = {};
for (let i = 2; i < process.argv.length; i += 1) {
  const a = process.argv[i];
  if (a.startsWith('--')) {
    const next = process.argv[i + 1];
    if (next === undefined || next.startsWith('--')) args[a.slice(2)] = true;
    else {
      args[a.slice(2)] = next;
      i += 1;
    }
  }
}
const dist = resolve(args.dist ?? '.');
const scenesDir = resolve(args.scenes ?? 'scenes');
const sceneIndex = JSON.parse(readFileSync(join(scenesDir, 'scenes.json'), 'utf8'));
const { features } = await import(join(dist, 'features.mjs'));
const list = (value, all) => (value && value !== true ? value.split(',') : all);
const scenes = list(args.scene, Object.keys(sceneIndex));
const featureNames = [...new Set(['base', ...list(args.feature, Object.keys(features))])];
for (const s of scenes) if (!sceneIndex[s]) throw new Error(`no scene ${s}; scenes: ${Object.keys(sceneIndex)}`);
for (const f of featureNames) if (!features[f]) throw new Error(`no feature ${f}; features: ${Object.keys(features)}`);
const runs = Number(args.runs ?? 5);
const warmup = Number(args.warmup ?? 1);
const frames = Number(args.frames ?? 120);
const gpu = args.gpu ?? 'hardware';
const [width, height] = String(args.viewport ?? '1600x900').split('x').map(Number);
const dpr = Number(args.dpr ?? 1);
const outRoot = resolve(args.out ?? join(homedir(), '.cache', 'golf-scratch', 'cinema-bench', 'results'));

// The Chromium flags: a GPU with no display (this runs over SSH too), and no vsync, so frames run
// as fast as the CPU and GPU allow. ANGLE's plain `gl` backend needs an X display; `gl-egl` and
// `vulkan` do not.
const HEADLESS_GPU = ['--use-gl=angle', '--ozone-platform=headless', '--ignore-gpu-blocklist', '--enable-gpu'];
const GPU_ARGS = {
  hardware: [...HEADLESS_GPU, '--use-angle=vulkan', '--enable-features=Vulkan'],
  gl: [...HEADLESS_GPU, '--use-angle=gl-egl'],
  swiftshader: ['--use-gl=angle', '--use-angle=swiftshader', '--enable-unsafe-swiftshader'],
};
if (!GPU_ARGS[gpu]) throw new Error(`--gpu is hardware, gl or swiftshader, not ${gpu}`);
const launchArgs = [...GPU_ARGS[gpu], '--disable-gpu-vsync', '--disable-frame-rate-limit'];

/** The Vulkan drivers for `hardware`: the option, the environment's, else Mesa's and the system's. */
function vulkanDrivers() {
  if (args['vk-icd'] && args['vk-icd'] !== true) return args['vk-icd'];
  if (process.env.VK_ICD_FILENAMES) return process.env.VK_ICD_FILENAMES;
  const dirs = [process.env.CINEMA_MESA && join(process.env.CINEMA_MESA, 'share/vulkan/icd.d'), '/usr/share/vulkan/icd.d', '/etc/vulkan/icd.d'];
  const files = [];
  for (const dir of dirs.filter(Boolean)) {
    if (!existsSync(dir)) continue;
    for (const f of readdirSync(dir)) if (f.endsWith('.json') && !f.startsWith('lvp_icd')) files.push(join(dir, f));
  }
  return files.join(':');
}
const browserEnv = { ...process.env };
if (gpu === 'hardware') {
  browserEnv.VK_ICD_FILENAMES = vulkanDrivers();
  delete browserEnv.VK_DRIVER_FILES;
  delete browserEnv.MESA_VK_DEVICE_SELECT;
}

// A server for the dist and the scenes, cross-origin isolated so the page can measure its memory.
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.wasm': 'application/wasm', '.json': 'application/json' };
const server = createServer((req, res) => {
  const path = decodeURIComponent(new URL(req.url, 'http://x').pathname);
  const file = path.startsWith('/scenes/') ? join(scenesDir, path.slice(8)) : join(dist, path === '/' ? 'page.html' : path.slice(1));
  if (path.includes('..') || !existsSync(file) || !statSync(file).isFile()) {
    res.writeHead(404).end();
    return;
  }
  res.writeHead(200, {
    'content-type': TYPES[extname(file)] ?? 'application/octet-stream',
    'cross-origin-opener-policy': 'same-origin',
    'cross-origin-embedder-policy': 'require-corp',
    'cache-control': 'no-store',
  });
  createReadStream(file).pipe(res);
});
await new Promise((ok) => server.listen(0, '127.0.0.1', ok));
const base = `http://127.0.0.1:${server.address().port}/page.html`;

/** The GPU memory in use, in bytes, where the system tells it: AMD's sysfs, or nvidia-smi. */
function vramUsed() {
  try {
    let total = 0;
    let found = false;
    for (const card of readdirSync('/sys/class/drm')) {
      const file = `/sys/class/drm/${card}/device/mem_info_vram_used`;
      if (/^card\d+$/.test(card) && existsSync(file)) {
        total += Number(readFileSync(file, 'utf8'));
        found = true;
      }
    }
    if (found) return total;
  } catch {}
  try {
    const out = execFileSync('nvidia-smi', ['--query-gpu=memory.used', '--format=csv,noheader,nounits'], { encoding: 'utf8' });
    return out.split('\n').filter(Boolean).reduce((a, l) => a + Number(l) * 1024 * 1024, 0);
  } catch {}
  return null;
}

/** The commit measured: the working copy's, or its parent's when it has no changes. */
function commit() {
  try {
    return execFileSync(
      'jj',
      ['log', '-r', '@', '--no-graph', '--ignore-working-copy', '-T', 'if(empty, parents.map(|c| c.commit_id().short(12)).join(","), commit_id.short(12) ++ "+")'],
      { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] },
    ).trim();
  } catch {
    return 'unknown';
  }
}

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_MODULE);
const profiles = join(homedir(), '.cache', 'golf-scratch', 'cinema-bench', 'profiles');
mkdirSync(profiles, { recursive: true });

async function once(scene, feature) {
  const profile = mkdtempSync(join(profiles, 'run-'));
  const before = vramUsed();
  const context = await chromium.launchPersistentContext(profile, {
    headless: !args.headed,
    args: launchArgs,
    viewport: { width, height },
    deviceScaleFactor: dpr,
    // The full Chromium in its new headless mode, not the headless shell.
    channel: 'chromium',
    env: browserEnv,
  });
  try {
    const page = context.pages()[0] ?? (await context.newPage());
    const errors = [];
    page.on('pageerror', (e) => errors.push(String(e)));
    const query = new URLSearchParams({ scene, feature, frames: String(frames) });
    await page.goto(`${base}?${query}`);
    await page.waitForFunction(() => window.__result, null, { timeout: 300000, polling: 100 });
    const result = await page.evaluate(() => window.__result);
    const after = vramUsed();
    result.vramDelta = before != null && after != null ? after - before : null;
    result.browserVersion = context.browser()?.version() ?? null;
    if (errors.length) result.pageErrors = errors;
    return result;
  } finally {
    await context.close();
    rmSync(profile, { recursive: true, force: true });
  }
}

const cinemaJs = readFileSync(join(dist, 'cinema.js'));
const environment = {
  commit: commit(),
  label: args.label === true ? null : (args.label ?? null),
  date: new Date().toISOString(),
  cpu: cpus()[0]?.model ?? null,
  cores: cpus().length,
  memoryBytes: totalmem(),
  gpuMode: gpu,
  vulkanDrivers: gpu === 'hardware' ? browserEnv.VK_ICD_FILENAMES : null,
  viewport: { width, height, dpr },
  frames,
  bundle: { cinemaJs: cinemaJs.length, cinemaJsGzip: gzipSync(cinemaJs).length },
  scenes: Object.fromEntries(scenes.map((s) => [s, sceneIndex[s]])),
};

const results = [];
const total = scenes.length * featureNames.length * (runs + warmup);
let done = 0;
for (const scene of scenes) {
  for (const feature of featureNames) {
    for (let i = 0; i < runs + warmup; i += 1) {
      const result = await once(scene, feature);
      done += 1;
      const status = result.ok ? `${result.frames.msPerFrame.toFixed(2)} ms/frame, load ${result.load.total.toFixed(0)} ms` : `failed: ${result.error}`;
      console.error(`[${done}/${total}] ${scene} ${feature}${i < warmup ? ' (warm-up)' : ''}: ${status}`);
      if (i >= warmup) results.push({ ...result, run: i - warmup });
    }
  }
}
server.close();

const first = results.find((r) => r.ok);
environment.glRenderer = first?.gl.renderer ?? null;
environment.timerQuery = first?.gl.timerQuery ?? null;
environment.browserVersion = first?.browserVersion ?? null;
// Results from one machine and one browser setup compare; the machine is named by what decides that.
const machine = createHash('sha256')
  .update(JSON.stringify([environment.cpu, environment.glRenderer, environment.browserVersion, gpu, width, height, dpr]))
  .digest('hex')
  .slice(0, 10);
environment.machine = machine;
if (environment.glRenderer && gpu !== 'swiftshader' && /swiftshader|llvmpipe|lavapipe|software/i.test(environment.glRenderer)) {
  console.error(`warning: the GPU is a software renderer (${environment.glRenderer}); frame and GPU times are not the hardware's`);
}

const dir = join(outRoot, machine);
mkdirSync(dir, { recursive: true });
const stamp = environment.date.replace(/[:.]/g, '-');
const file = join(dir, `${stamp}-${environment.commit.replace(/[^\w+,-]/g, '')}.json`);
const output = { environment, runs: results };
writeFileSync(file, `${JSON.stringify(output, null, 1)}\n`);
const markdown = [
  `# Cinema JS benchmark, ${environment.date}`,
  '',
  `Commit ${environment.commit}${environment.label ? ` (${environment.label})` : ''}; machine ${machine}: ${environment.cpu}, ${environment.glRenderer}, Chromium ${environment.browserVersion}; ${width}x${height} at ${dpr}; ${runs} runs each. cinema.js ${(environment.bundle.cinemaJs / 1e6).toFixed(2)} MB, ${(environment.bundle.cinemaJsGzip / 1e6).toFixed(2)} MB gzipped.`,
  '',
  '▲ or ▼: a change more than 5% and more than three times the noise; for counts, any change.',
  costTables(summarise(output)),
  '',
].join('\n');
writeFileSync(file.replace(/\.json$/, '.md'), markdown);
console.log(markdown);
console.error(`results: ${file}`);
if (results.some((r) => !r.ok)) process.exitCode = 1;
