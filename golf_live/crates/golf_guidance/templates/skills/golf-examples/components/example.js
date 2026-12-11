// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { loadViewer } from './viewer.js';
import { renderFindings } from './findings.js';

export let review;
const message = document.querySelector('#message');
const { viewer, model, bundle, slot, presenter } = await loadViewer({
  stage: document.querySelector('#stage'),
  message,
  theme: matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light',
});

if (model) {
  // An offline bundle supplies explicit object names and measured pair totals. No catalog is used.
  try {
    const revision = bundle?.revisions;
    const object = (name) => {
      const found = model.findAll(name);
      if (found.length !== 1) throw new Error(`Expected one object named ${name}`);
      return found[0];
    };
    const stops = revision?.stops.map((stop) => {
      const source = object(stop.object);
      return { key: stop.key, label: stop.label, objects: [source],
        base: { model: model.name, path: source.path } };
    });
    const pairs = revision?.pairs.map((pair) => ({
      common: pair.common.map(object), removed: pair.removed.map(object), added: pair.added.map(object),
      method: pair.method, fallback: pair.fallback, deviation: pair.deviation,
      ignored: pair.ignored, totals: pair.totals,
    }));
    const slider = stops && pairs ? viewer.revisions({ stops, pairs }) : null;
    const after = revision?.stops.at(-1)?.object;
    const cards = renderFindings({
      list: document.querySelector('#findings'), presenter, model, version: slot, message,
      findings: [
        { title: 'Inspect the added material', text: 'Replace with measured evidence and a question.',
          presentation: { parts: [revision?.pairs[0]?.added[0] ?? after].filter(Boolean), view: 'iso' } },
        { title: 'Inspect the changed face', text: 'Replace this example with a measured finding.',
          presentation: { parts: after ? [after] : [], faces: after ? [object(after).faceIds[0]] : [], view: 'top' } },
      ],
      onSelect: () => slider?.setPosition(0.5, { commit: true }),
    });
    review = { viewer, model, slider, presenter, cards };
    if (new URL(location.href).searchParams.has('inspect')) window.review = review;
  } catch (error) {
    message.textContent = `Page setup failed: ${error.message}`;
    message.hidden = false;
  }
}
