// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { loadViewer } from './viewer.js';
import { createDiff } from './diff.js';
import { renderFindings } from './findings.js';

export let review;
const message = document.querySelector('#message');
const { viewer, model, slot, presenter } = await loadViewer({
  stage: document.querySelector('#stage'),
  message,
  fallback: document.querySelector('#fallback'),
  theme: matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light',
});

if (model) {
  // Replace these names with the part names in your saved model. Diff region names use delta/added[0].
  const before = 'bodyA';
  const after = 'bodyB';
  const controls = document.querySelector('#modes');
  try {
    const diff = createDiff({ viewer, model, controls,
      legend: document.querySelector('#legend'), before, after });
    let cards;
    controls.addEventListener('click', (event) => {
      if (event.target.closest('[data-mode]')) {
        presenter.reset();
        cards?.clear();
      }
    }, { capture: true });
    cards = renderFindings({
      list: document.querySelector('#findings'), presenter, model, version: slot, message,
      findings: [
        { title: 'Inspect the added material', text: 'Replace with measured evidence and a question.',
          presentation: { parts: [diff.groups.added[0]?.name ?? after], view: 'iso' } },
        { title: 'Inspect the changed face', text: 'Replace this example with a measured finding.',
          presentation: { parts: [after], faces: [model.find(after).faceIds[0]], view: 'top' } },
      ],
      onSelect: () => diff.show('changes'),
    });
    review = { viewer, model, diff, presenter, cards };
    if (new URL(location.href).searchParams.has('inspect')) window.review = review;
  } catch (error) {
    message.textContent = `Page setup failed: ${error.message}`;
    message.hidden = false;
    document.querySelector('#fallback').hidden = false;
  }
}
