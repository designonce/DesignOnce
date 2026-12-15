// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A turned engine drawn in the surface grid look: lines 7 mm apart along every face, in cyan on
// dark red, with the lines behind faces fainter. The page's query sets the look's keys, as in
// `surface-grid.html?spacing=6&dim=1&background=transparent`, and `model` names another file.
import { createViewer } from './cinema.js';

const query = new URLSearchParams(location.search);
const number = (key, fallback) => (query.has(key) ? Number(query.get(key)) : fallback);
const viewer = createViewer(document.querySelector('#viewer'), {
  surfaceGrid: {
    spacing: number('spacing', 7),
    dim: number('dim', 0.35),
    width: number('width', 1.25),
    color: query.get('color') ?? '#8ef6e2',
    background: query.get('background') ?? '#2b0f14',
  },
  viewCube: false,
  measure: false,
});
await viewer.load(query.get('model') ?? './engine.golf-transfer');
viewer.camera.setView('iso');
viewer.camera.fit();
document.body.dataset.ready = 'true';
