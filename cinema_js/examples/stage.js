// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { openProjectViewer } from './components/viewer.js';
import { openFeed } from './golf-feed.js';
import { createRenderCapture, readiness } from './render-capture.js';
import { runtimeAcknowledgement, shareSelection } from './selection.js';

const stage = document.querySelector('#stage');
let feed;
try {
  feed = await openFeed();
} catch (error) {
  stage.textContent = `Stage feed failed: ${error.message}. Run golf setup diagnose and retry.`;
  stage.dataset.renderer = 'failed';
  throw error;
}

if (feed.host === 'local') {
  const link = document.createElement('a');
  link.id = 'full-page';
  link.href = feed.url('live.html');
  link.textContent = 'Full live page';
  document.body.append(link);
  const event = async (value) => {
    const response = await fetch(feed.url('event'), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(value),
    });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
  };
  // golf-live counts the stage as open while it sends these, as it does the live page.
  const ready = () => event(readiness()).catch(() => {});
  void ready();
  document.addEventListener('visibilitychange', ready);
  const timer = setInterval(ready, 2000);
  // The stage draws the renders golf-live waits for, in the stage's theme.
  const renders = createRenderCapture({ event, theme: () => 'light' });
  let drawing = Promise.resolve();
  const drawAwaited = (_source, change) => {
    if (change?.type === 'generation') renders.reset();
    for (const thread of feed.state.threads ?? [])
      for (const activity of thread.activity ?? []) {
        const draw = renders.next(thread.id, activity);
        if (draw) drawing = drawing.catch(() => {}).then(draw);
      }
  };
  feed.subscribe(drawAwaited);
  drawAwaited();
  window.addEventListener(
    'pagehide',
    () => {
      clearInterval(timer);
      renders.close();
    },
    { once: true },
  );
}
const acknowledge = runtimeAcknowledgement(feed);

const selection = (viewer, presenter) => shareSelection({ feed, viewer, presenter });
const stop = openProjectViewer(stage, feed, { selection, acknowledge });
window.addEventListener('pagehide', stop, { once: true });
