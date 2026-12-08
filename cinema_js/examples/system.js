// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { createSystemInspector, createViewer, loadSystemRecording } from './cinema.js';

const viewer = createViewer(document.querySelector('#view'), {
  theme: 'auto',
  grid: true,
  preloadKernel: false,
});
const error = document.querySelector('#error');
const file = document.querySelector('#file');
const colors = ['#c98a4a', '#9aa6b2', '#5b9bd5', '#6aa84f', '#b4a7d6'];
let playback;
let inspector;

async function open(recording) {
  file.disabled = true;
  inspector?.dispose();
  inspector = undefined;
  if (playback) await playback.dispose();
  playback = undefined;
  playback = await loadSystemRecording(viewer, recording);
  [...playback.models.values()].forEach((model, i) => {
    model.style({ color: colors[i % colors.length] });
  });
  document.querySelector('#title').textContent = playback.recording.metadata.name;
  inspector = createSystemInspector(document.querySelector('#inspector'), playback, { viewer });
  viewer.camera.setView('iso');
  viewer.camera.fit();
  file.disabled = false;
}
file.onchange = async (event) => {
  const chosen = event.target.files[0];
  if (!chosen) return;
  error.textContent = '';
  try {
    await open(JSON.parse(await chosen.text()));
  } catch (e) {
    error.textContent = e.message;
    file.disabled = false;
  }
};
try {
  // A URL: the recording is fetched (JSON or gzipped JSON) and parts given by transfer_url are
  // fetched relative to it.
  await open(new URL('./system-recording.json', location.href));
} catch (e) {
  error.textContent = e.message;
  file.disabled = false;
}
