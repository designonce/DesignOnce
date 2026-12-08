// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A report page using Cinema JS's `report`: steps that
// focus, hide and ghost, an overlay, pins and a dimension, the explode slider, and the pair.

import { localChannel, report, Thread } from '/dist/cinema.js';

const check = (ok, what) => {
  if (!ok) {
    throw new Error(what);
  }
};
const differs = async (a, b) => {
  const pixels = async (blob) => {
    const image = await createImageBitmap(blob);
    const canvas = new OffscreenCanvas(image.width, image.height);
    const context = canvas.getContext('2d');
    context.drawImage(image, 0, 0);
    return context.getImageData(0, 0, image.width, image.height).data;
  };
  const [p, q] = [await pixels(a), await pixels(b)];
  let changed = 0;
  for (let i = 0; i < p.length; i += 4) {
    if (Math.abs(p[i] - q[i]) + Math.abs(p[i + 1] - q[i + 1]) + Math.abs(p[i + 2] - q[i + 2]) > 30)
      changed += 1;
  }
  return changed;
};

try {
  const page = report({
    model: 'assembly.golf-transfer',
    ghostModel: 'assembly.golf-transfer.b64.txt',
    tags: [
      ['pin', '^pin'],
      ['block', '^block'],
    ],
    explode: { pin: [0, 0, 40] },
    overlays: { stop: [{ type: 'box', min: [20, -5, 0], max: [30, 5, 10], colour: 0xd64541 }] },
    steps: [
      {
        title: 'The block',
        kicker: 'Block',
        text: '<p>The block.</p>',
        view: [1, -1, 0.6],
        target: [0, 0, 0],
        dist: 160,
        focus: ['block'],
      },
      {
        title: 'The pin',
        kicker: 'Pin',
        view: [1, -1, 0.6],
        target: [0, 0, 0],
        dist: 160,
        focus: ['pin'],
        ghost: ['pin'],
        overlays: ['stop'],
        pins: [[[0, 0, 35], 'Pin top']],
        dims: [[[-30, -20, -10], [30, -20, -10], '60 mm']],
      },
    ],
    pair: [{ model: 'assembly.golf-transfer' }, { model: 'assembly.golf-transfer.b64.txt' }],
    pairViews: { side: { view: [0, -1, 0], target: [0, 0, 0], dist: 160 } },
  });
  await page.ready;
  check(document.querySelectorAll('#tour-steps button').length === 2, 'a button for each step');
  check(
    document.querySelector('#tour-caption h3')?.textContent === 'The block',
    'the first step shows',
  );
  const first = await page.tour.capture();

  document.querySelector('#tour-next').click();
  check(
    document.querySelector('#tour-caption h3')?.textContent === 'The pin',
    'Next shows the pin step',
  );
  check(document.querySelectorAll('#tour-stage .pin').length === 2, 'a pin and a dimension label');
  check(
    document.querySelector('#tour-steps button[aria-current=step]')?.textContent === '2',
    'the step button is marked',
  );
  const second = await page.tour.capture();
  check((await differs(first, second)) > 200, 'the pin step draws differently');

  const slider = document.querySelector('#t-explode');
  slider.value = '1';
  slider.dispatchEvent(new Event('input'));
  const exploded = await page.tour.capture();
  check((await differs(second, exploded)) > 50, 'the explode slider moves the pin');

  check(page.pair.length === 2, 'two viewers in the pair');
  check(localStorage.getItem('report-tour-step') === '1', 'the step is remembered');

  // The calls golf-examples' cinema-api.md shows.
  const viewer = page.tour;
  const pin = page.model.find('pin');
  check(pin?.faceIds.length > 0, `the pin is found with its faces: ${pin?.faceIds}`);
  const face = pin.faceIds[0];
  const point = pin.centre(face);
  check(point?.length === 3, 'a face has a centre');
  check(pin.bounds().max[2] > pin.bounds().min[2], 'the pin has bounds');
  const whole = await viewer.capture();
  viewer.setSection([0, 1, 0, 0]);
  check((await differs(whole, await viewer.capture())) > 200, 'the section cuts the view');
  viewer.setSection(null);
  const action = document.createElement('button');
  action.textContent = 'Inspect';
  let actions = 0;
  action.addEventListener('click', () => actions++);
  const note = viewer.annotate({
    point,
    title: 'Datum',
    content: 'A face',
    closable: true,
    headerActions: action,
    maxWidth: 360,
  });
  action.click();
  check(
    actions === 1 && note.element.querySelector('header').contains(action),
    'annotation header action works',
  );
  check(note.element.style.maxWidth.includes('360px'), 'annotation width is configurable');
  check(document.querySelector('#tour-stage')?.contains(note.element), 'the note is on the stage');
  const movedPoint = [point[0] + 10, point[1], point[2]];
  note.setPoint(movedPoint);
  const dot = document.querySelector('#tour-stage .cinema-annotation-line circle');
  const screen = viewer.screenPosition(movedPoint);
  check(
    Number(dot.getAttribute('cx')) === screen.x && Number(dot.getAttribute('cy')) === screen.y,
    'the existing annotation line moves to its new model point',
  );
  note.dispose();
  note.dispose();
  note.setPoint(point);
  check(
    note.disposed && !dot.isConnected && !note.element.isConnected,
    'annotation disposal removes its line and is repeatable',
  );

  const notices = [];
  let stopped = 0;
  const local = localChannel({ key: 'pr2-report-thread' });
  const channel = {
    ...local,
    entries: (...args) => {
      const off = local.entries(...args);
      return () => {
        stopped++;
        off();
      };
    },
    notify: async (_key, _anchor, text) => {
      notices.push(text);
      return { sent: false, status: 'Copied.' };
    },
  };
  const thread = new Thread(channel, 'pr2-pin', {
    anchor: viewer.element,
    context: 'Reviewing pin',
    faces: [face],
    model: page.model,
  });
  viewer.element.append(thread.element);
  const box = thread.element.querySelector('textarea');
  const send = thread.element.querySelector('button');
  check(send.disabled, 'empty thread messages cannot be sent');
  box.value = 'Check this face';
  box.dispatchEvent(new Event('input'));
  check(
    !send.disabled && send.title.includes('Copy'),
    'local composer enables copy for nonempty text',
  );
  await thread.send();
  check(
    notices.length === 1 &&
      notices[0].includes('Reviewing pin\n') &&
      notices[0].includes('Check this face'),
    'thread notification includes its context and message',
  );
  check(box.value === '' && send.disabled, 'saved thread clears and disables the composer');
  thread.dispose();
  thread.dispose();
  check(stopped === 1 && !thread.element.isConnected, 'thread disposes its subscription once');
  localStorage.removeItem('golf-review:pr2-report-thread');
  pin.faces([face]).style({ color: '#d64541' });
  pin.faces([face]).style(null);
  viewer.camera.setView('iso');
  viewer.camera.fit(pin);
  const { values } = await viewer.inspect(pin.faces([face]));
  check(Object.keys(values).length > 0, `golf measures the face: ${JSON.stringify(values)}`);
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
