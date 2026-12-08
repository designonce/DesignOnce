// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// One benchmark run in the page: `page.html?scene=NAME&feature=NAME&frames=N`. It loads the scene's
// transfer file into Cinema JS, turns on the one feature, and measures:
// - the load, in stages (`marks`, ms from navigation);
// - the cost of turning the feature on (`applyMs`: from the call until it is drawn and the GPU is
//   idle);
// - Three.js's counts for one frame (`draw`);
// - frame time while the camera turns, with the GPU's work in it (`frames`);
// - the latency of four restyles (`restyles`);
// - memory.
// It sets `window.__result` when done. run.mjs reads it.

import { features, instances } from './features.mjs';

const query = new URLSearchParams(location.search);
const sceneName = query.get('scene') ?? 'blocks-100';
const featureName = query.get('feature') ?? 'base';
const frameCount = Number(query.get('frames') ?? 120);
const feature = features[featureName];

const marks = {};
const mark = (name) => {
  marks[name] = performance.now();
};
mark('page');

/** The options of the base viewer: every optional feature off, a fixed look. */
const BASE = {
  preloadKernel: false,
  viewCube: false,
  motionGizmo: false,
  measure: false,
  theme: 'light',
  background: '#ffffff',
  navigationAnimation: 0,
  motionSmoothing: 'none',
};

const median = (xs) => {
  const s = [...xs].sort((a, b) => a - b);
  return s.length ? s[Math.floor(s.length / 2)] : null;
};
/** A hex colour from a hue in degrees, at fixed saturation and lightness. */
const hue = (degrees) => {
  const k = (n) => (n + degrees / 30) % 12;
  const f = (n) => 0.55 - 0.3 * Math.max(-1, Math.min(k(n) - 3, 9 - k(n), 1));
  return `#${[0, 8, 4].map((n) => Math.round(f(n) * 255).toString(16).padStart(2, '0')).join('')}`;
};
const mean = (xs) => (xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : null);

/** Wraps the renderer's `render`, to time its CPU side, count its calls and time it on the GPU. */
function instrument(renderer) {
  const gl = renderer.getContext();
  const timer = gl.getExtension('EXT_disjoint_timer_query_webgl2');
  const state = { calls: 0, cpu: [], gpu: [], pending: [], waiters: [] };
  const render = renderer.render.bind(renderer);
  renderer.render = (scene, camera) => {
    let query = null;
    if (timer && state.timing) {
      query = gl.createQuery();
      gl.beginQuery(timer.TIME_ELAPSED_EXT, query);
    }
    const start = performance.now();
    render(scene, camera);
    const cpu = performance.now() - start;
    if (query) {
      gl.endQuery(timer.TIME_ELAPSED_EXT);
      state.pending.push(query);
    }
    state.calls += 1;
    if (state.timing) state.cpu.push(cpu);
    const waiters = state.waiters;
    state.waiters = [];
    for (const resolve of waiters) resolve();
  };
  return {
    gl,
    timer,
    state,
    /** Resolves once `render` next runs. */
    nextRender: () => new Promise((resolve) => state.waiters.push(resolve)),
    /** Collects the finished GPU timer queries, in ms. */
    collect() {
      const left = [];
      for (const query of state.pending) {
        if (gl.getQueryParameter(query, gl.QUERY_RESULT_AVAILABLE)) {
          if (!gl.getParameter(timer.GPU_DISJOINT_EXT)) {
            state.gpu.push(gl.getQueryParameter(query, gl.QUERY_RESULT) / 1e6);
          }
          gl.deleteQuery(query);
        } else {
          left.push(query);
        }
      }
      state.pending = left;
    },
  };
}

/** Waits until the GPU has done all the work sent to it: a one-pixel read waits for it. */
function gpuIdle(gl) {
  const pixel = new Uint8Array(4);
  gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
}

/**
 * From `change` until the next drawn frame, with the GPU idle again, in ms. It asks for a frame
 * too, for changes that draw nothing new (a note is page HTML), and gives up after 30 s.
 */
async function untilDrawn(probe, viewer, change) {
  gpuIdle(probe.gl);
  const start = performance.now();
  const drawn = probe.nextRender();
  change();
  viewer.redraw();
  let timer;
  const late = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error('no frame drawn within 30 s')), 30000);
  });
  await Promise.race([drawn, late]);
  clearTimeout(timer);
  gpuIdle(probe.gl);
  return performance.now() - start;
}

async function memory() {
  const out = { jsHeap: performance.memory?.usedJSHeapSize ?? null, uaBytes: null };
  if (globalThis.crossOriginIsolated && performance.measureUserAgentSpecificMemory) {
    try {
      out.uaBytes = (await performance.measureUserAgentSpecificMemory()).bytes;
    } catch {}
  }
  return out;
}

async function run() {
  if (!feature) throw new Error(`no feature ${featureName}`);
  const cinema = await import('./cinema.js');
  mark('module');
  const bytes = new Uint8Array(await (await fetch(`scenes/${sceneName}.golf-transfer`)).arrayBuffer());
  mark('fetched');
  const viewer = cinema.createViewer(document.getElementById('viewer'), {
    ...BASE,
    ...(feature.options ?? {}),
  });
  const { renderer } = viewer.three;
  const probe = instrument(renderer);
  mark('viewer');
  const firstDraw = probe.nextRender();
  const model = await viewer.load(bytes);
  mark('loaded');
  await firstDraw;
  mark('drawnCpu');
  gpuIdle(probe.gl);
  mark('drawnGpu');

  const applyMs = feature.apply ? await untilDrawn(probe, viewer, () => feature.apply(viewer, model)) : 0;
  // A feature with steps, such as moving a section: each step until it is drawn.
  const stepTimes = [];
  for (let i = 0; i < (feature.steps ?? 0); i += 1) {
    stepTimes.push(await untilDrawn(probe, viewer, () => feature.step(viewer, model, i)));
  }
  await new Promise((resolve) => setTimeout(resolve, 50));

  // One frame's counts, with the feature on.
  renderer.info.autoReset = true;
  await untilDrawn(probe, viewer, () => viewer.redraw());
  const info = renderer.info;
  const draw = {
    calls: info.render.calls,
    triangles: info.render.triangles,
    lines: info.render.lines,
    points: info.render.points,
    geometries: info.memory.geometries,
    textures: info.memory.textures,
    programs: info.programs?.length ?? null,
    renderCalls: null,
  };

  // Frames while the camera turns: Cinema JS's `spin` draws each frame through its own path.
  viewer.spin = true;
  for (let i = 0; i < 10; i += 1) await probe.nextRender();
  gpuIdle(probe.gl);
  probe.state.timing = true;
  const callsBefore = probe.state.calls;
  const intervals = [];
  let last = performance.now();
  const start = last;
  let framesDrawn = 0;
  while (framesDrawn < frameCount) {
    await probe.nextRender();
    const now = performance.now();
    intervals.push(now - last);
    last = now;
    framesDrawn += 1;
  }
  gpuIdle(probe.gl);
  const total = performance.now() - start;
  probe.state.timing = false;
  viewer.spin = false;
  draw.renderCalls = (probe.state.calls - callsBefore) / frameCount;
  await new Promise((resolve) => setTimeout(resolve, 100));
  probe.collect();
  const frames = {
    count: frameCount,
    msPerFrame: total / frameCount,
    intervalMedian: median(intervals),
    intervalP95: [...intervals].sort((a, b) => a - b)[Math.floor(intervals.length * 0.95)],
    renderCpuMean: mean(probe.state.cpu),
    gpuMean: probe.timer ? mean(probe.state.gpu) : null,
    gpuSamples: probe.state.gpu.length,
  };

  // Restyles, the same picks every run.
  const list = instances(model);
  const palette = Array.from({ length: 16 }, (_, i) => hue(i * 22.5));
  const restyles = {
    palette16: await untilDrawn(probe, viewer, () => {
      list.forEach((instance, i) => instance.style({ color: palette[i % 16] }));
    }),
    eachInstance: await untilDrawn(probe, viewer, () => {
      list.forEach((instance, i) => instance.style({ color: hue((i * 37) % 360) }));
    }),
    faces1000: await untilDrawn(probe, viewer, () => {
      let n = 0;
      for (const instance of list) {
        for (const id of instance.faceIds) {
          if (n++ % 3 === 0) instance.faces(id).style({ color: '#3a7a3a' });
          if (n >= 3000) return;
        }
      }
    }),
    clear: await untilDrawn(probe, viewer, () => list.forEach((instance) => instance.style(null))),
  };

  window.__result = {
    ok: true,
    scene: sceneName,
    feature: featureName,
    kind: feature.kind,
    instances: list.length,
    marks,
    load: {
      module: marks.module - marks.page,
      viewer: marks.viewer - marks.fetched,
      model: marks.loaded - marks.viewer,
      firstFrameCpu: marks.drawnCpu - marks.loaded,
      firstFrameGpu: marks.drawnGpu - marks.drawnCpu,
      total: marks.drawnGpu - marks.fetched,
    },
    applyMs,
    stepMs: stepTimes.length ? mean(stepTimes) : null,
    draw,
    frames,
    restyles,
    memory: await memory(),
    domNodes: document.getElementsByTagName('*').length,
    gl: {
      renderer: (() => {
        const ext = probe.gl.getExtension('WEBGL_debug_renderer_info');
        return ext ? probe.gl.getParameter(ext.UNMASKED_RENDERER_WEBGL) : probe.gl.getParameter(probe.gl.RENDERER);
      })(),
      timerQuery: Boolean(probe.timer),
    },
  };
}

run().catch((error) => {
  window.__result = { ok: false, scene: sceneName, feature: featureName, error: String(error?.stack ?? error) };
});
