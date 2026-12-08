// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A STEP file in a viewer: click a face to colour it and see its id.
import { createViewer } from './cinema.js';

const viewer = createViewer(document.querySelector('#viewer'));
const model = await viewer.load('./torus_holes.step.b64.txt');
const status = document.querySelector('#status');

viewer.on('pick', (event) => {
  const hit = event.hits.find((h) => h.kind === 'face');
  if (!hit) {
    return;
  }
  model.instance(hit.instance).faces(hit.id).style({ color: '#d33' });
  status.textContent = `${hit.model} ${hit.instance} ${hit.id}`;
});
