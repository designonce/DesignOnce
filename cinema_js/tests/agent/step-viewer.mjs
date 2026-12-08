// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The STEP files golf-live wrote, each run in its own viewer, using only what cinema.js exports, as
// an agent's page does. `./models.json` lists the runs; `window.__result` gives what each viewer
// drew, picked and measured.

import { startDebugLog, zoomReadout } from './debug-log.mjs';
import { createViewer } from './dist/cinema.js';

const debug = startDebugLog();

const kernel = new URL(location.href).searchParams.get('kernel') ?? 'worker';
// `?orbitPivot=modelCenter` turns the views about the model's centre, not the middle of the view.
const orbitPivot = new URL(location.href).searchParams.get('orbitPivot') ?? 'viewCenter';
// `?modelClickPivot=1` turns an orbit that starts on the model about the point pressed.
const modelClickPivot = new URL(location.href).searchParams.get('modelClickPivot') === '1';
// `?motionSmoothing=none`, `light` (the default) or `full` (as experiment-JS).
const motionSmoothing = new URL(location.href).searchParams.get('motionSmoothing') ?? 'light';
const runs = await (await fetch('./models.json')).json();
const result = { kernel, runs: [], ok: true };

for (const run of runs) {
  const entry = { label: run.label, files: run.files, models: [], captures: {}, errors: [] };
  result.runs.push(entry);
  const box = document.createElement('div');
  box.className = 'run';
  box.innerHTML = `<div>${run.label}</div><div class="viewer"></div>`;
  document.getElementById('runs').append(box);
  try {
    const viewer = createViewer(box.querySelector('.viewer'), {
      kernel,
      orbitPivot,
      modelClickPivot,
      motionSmoothing,
    });
    debug.register(run.label, () => viewer.three, viewer);
    viewer.on('warning', (event) => entry.errors.push(`warning: ${event.message}`));
    const start = performance.now();
    // The assembly's STEP file when there is one, as an agent would load it.
    const assembly = run.files.find((f) => f.endsWith('/assembly.step'));
    for (const file of assembly ? [assembly] : run.files) {
      const model = await viewer.load(file);
      const instances = [];
      model.traverse((node) => {
        if ('part' in node) {
          instances.push(node);
        }
      });
      const infos = await Promise.all(instances.map((instance) => instance.info()));
      entry.models.push({
        file,
        name: model.name,
        instances: instances.map((instance, i) => ({
          path: instance.path,
          name: instance.name,
          volume: infos[i].volume,
          faces: infos[i].faces,
        })),
      });
    }
    entry.loadMs = Math.round(performance.now() - start);
    const readout = zoomReadout(viewer, box.querySelector('.viewer'));
    for (const view of ['iso', 'front']) {
      viewer.camera.setView(view);
      const png = await viewer.capture({ width: 480, height: 360 });
      entry.captures[view] = await new Promise((resolve) => {
        const reader = new FileReader();
        reader.onload = () => resolve(reader.result);
        reader.readAsDataURL(png);
      });
    }
    viewer.camera.setView('iso');
    readout.reset();
    await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    const rect = box.querySelector('canvas').getBoundingClientRect();
    entry.pick = viewer
      .pickAt({ clientX: rect.left + rect.width / 2, clientY: rect.top + rect.height / 2 })
      .slice(0, 4)
      .map((hit) => ({ kind: hit.kind, model: hit.model, instance: hit.instance, id: hit.id }));
  } catch (error) {
    entry.errors.push(String(error?.stack ?? error));
    result.ok = false;
  }
}
window.__result = result;
