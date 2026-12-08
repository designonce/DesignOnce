// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Each run's STEP file in two viewports with the experiment's page theme: experiment-JS's viewer
// (golf-live rc10's report skill) as its playground page makes it, and Cinema JS with its defaults.
// `window.__result` lists what each side did; the driver screenshots `#<label>-experiment` and
// `#<label>-cinema`.

import { startDebugLog, zoomReadout } from './debug-log.mjs';
import { createViewer } from './dist/cinema.js';
import { Golf } from './experiment/cinema.js';

// `?orbitPivot=modelCenter` turns the views about the model's centre, not the middle of the view.
const orbitPivot = new URL(location.href).searchParams.get('orbitPivot') ?? 'viewCenter';
// `?modelClickPivot=1` turns an orbit that starts on the model about the point pressed.
const modelClickPivot = new URL(location.href).searchParams.get('modelClickPivot') === '1';
// `?motionSmoothing=none`, `light` (the default) or `full` (as experiment-JS).
const motionSmoothing = new URL(location.href).searchParams.get('motionSmoothing') ?? 'light';
const debug = startDebugLog();
const runs = await (await fetch('./models.json')).json();
const result = { runs: [] };

function viewport(id, label) {
  const element = document.createElement('div');
  element.className = 'viewport';
  element.id = id;
  element.innerHTML = `<span class="view-label">${label}</span><div class="view-footer"><span>Drag to orbit · right-drag to pan · scroll to zoom</span><span>Z ↑</span></div>`;
  return element;
}

for (const run of runs) {
  // The assembly's STEP file when there is one, as an agent would load it.
  const file = run.files.find((f) => f.endsWith('/assembly.step')) ?? run.files[0];
  const entry = { label: run.label, file, experiment: {}, cinema: {} };
  result.runs.push(entry);
  const pair = document.createElement('section');
  pair.className = 'pair';
  const left = viewport(`${run.label}-experiment`, `EXPERIMENT-JS / ${run.label}`);
  const right = viewport(`${run.label}-cinema`, `CINEMA JS / ${run.label}`);
  pair.append(left, right);
  document.getElementById('runs').append(pair);
  const bytes = new Uint8Array(await (await fetch(file)).arrayBuffer());

  try {
    const start = performance.now();
    const viewer = Golf.viewer(left, { projection: 'orthographic' });
    debug.register(`${run.label} experiment`, () => ({ renderer: viewer.renderer }));
    const models = await viewer.scene.load(bytes, { name: run.label });
    viewer.fit(models);
    entry.experiment = {
      ms: Math.round(performance.now() - start),
      bodies: models.length,
      faces: models.reduce((sum, body) => sum + new Set(body.faceIds).size, 0),
      controls: [...left.querySelectorAll('button, [role=button]')].map(
        (b) => b.getAttribute('aria-label') || b.title || b.textContent.trim(),
      ),
    };
  } catch (error) {
    entry.experiment.error = String(error?.stack ?? error);
  }

  try {
    const start = performance.now();
    const viewer = createViewer(right, { orbitPivot, modelClickPivot, motionSmoothing });
    debug.register(`${run.label} cinema`, () => viewer.three, viewer);
    const model = await viewer.load(file);
    zoomReadout(viewer, right);
    let instances = 0;
    model.traverse((node) => {
      instances += 'part' in node ? 1 : 0;
    });
    entry.cinema = {
      ms: Math.round(performance.now() - start),
      instances,
      controls: [...right.querySelectorAll('button, [role=button]')].map(
        (b) => b.getAttribute('aria-label') || b.title || b.textContent.trim(),
      ),
    };
  } catch (error) {
    entry.cinema.error = String(error?.stack ?? error);
  }
}
await new Promise((resolve) => setTimeout(resolve, 1500));
window.__result = result;
