// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { createSimulationInspector, createViewer, loadSimulation } from './cinema.js';

const viewer = createViewer(document.querySelector('#view'), {
  theme: 'dark',
  grid: true,
  preloadKernel: false,
});
const error = document.querySelector('#error');
let playback;
let inspector;

async function open(recording) {
  document.querySelector('#file').disabled = true;
  inspector?.dispose();
  inspector = undefined;
  if (playback) await playback.dispose();
  playback = undefined;
  const loaded = await loadSimulation(viewer, recording);
  playback = loaded;
  for (const [name, color] of Object.entries({
    base: '#46515d',
    upper_arm: '#e98a32',
    forearm: '#dce3e8',
    gripper: '#46515d',
    left_finger: '#596778',
    right_finger: '#596778',
    lift_carriage: '#a8b4c0',
    floor: '#303a46',
    pickup_stand: '#687787',
    box: '#7ac74f',
  })) {
    loaded.models.get(name)?.style({ color });
  }
  inspector = createSimulationInspector(document.querySelector('#inspector'), loaded, { viewer });
  viewer.camera.fit();
  document.querySelector('#file').disabled = false;
}
document.querySelector('#file').onchange = async (event) => {
  const file = event.target.files[0];
  if (!file) return;
  error.textContent = '';
  try {
    await open(JSON.parse(await file.text()));
  } catch (e) {
    error.textContent = e.message;
    document.querySelector('#file').disabled = false;
  }
};
try {
  const response = await fetch('./robot-arm.json');
  if (!response.ok) throw new Error(`Recording request failed: ${response.status}`);
  await open(await response.json());
} catch (e) {
  error.textContent = e.message;
  document.querySelector('#file').disabled = false;
}
