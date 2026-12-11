// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { listenToCanvas } from '../../src/api/canvas-input.ts';
import type { PortInput } from '../../src/api/port.ts';

function setup(consume: (input: PortInput) => boolean = () => false) {
  const holder = new EventTarget() as HTMLElement;
  const canvas = new EventTarget() as HTMLCanvasElement;
  canvas.setPointerCapture = () => {};
  canvas.focus = () => {};
  canvas.getBoundingClientRect = () => ({ left: 0, top: 0 }) as DOMRect;
  canvas.style = {} as CSSStyleDeclaration;
  const inputs: PortInput[] = [];
  const listener = listenToCanvas(holder, canvas, (input) => {
    inputs.push(input);
    return { consumed: consume(input) };
  });
  const send = (type: string, id = 1, x = 10, y = 10, options: Record<string, unknown> = {}) => {
    const event = new Event(type, { cancelable: true });
    Object.assign(
      event,
      {
        pointerId: id,
        pointerType: 'mouse',
        clientX: x,
        clientY: y,
        button: type === 'pointermove' ? -1 : 0,
        buttons: type === 'pointerup' ? 0 : 1,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
        key: 'a',
        code: 'KeyA',
        repeat: false,
        deltaY: 10,
        deltaMode: 0,
      },
      options,
    );
    if (type === 'mousedown') Object.defineProperty(event, 'target', { value: canvas });
    (type === 'blur' || type === 'keyup'
      ? window
      : type === 'mousedown'
        ? holder
        : canvas
    ).dispatchEvent(event);
    return event;
  };
  return { send, inputs, listener };
}

// Node does not provide window; use a real EventTarget for its global key and blur listeners.
function withWindow(run: () => void) {
  const old = (globalThis as { window?: EventTarget }).window;
  (globalThis as { window?: EventTarget }).window = new EventTarget();
  try {
    run();
  } finally {
    if (old) (globalThis as { window?: EventTarget }).window = old;
    else delete (globalThis as { window?: EventTarget }).window;
  }
}

for (const type of ['keydown', 'keyup'])
  test(`canvas keys include all modifiers: ${type}`, () =>
    withWindow(() => {
      const { send, inputs, listener } = setup();
      send(type, 1, 10, 10, {
        shiftKey: true,
        ctrlKey: true,
        altKey: true,
        metaKey: true,
        repeat: true,
      });
      assert.deepEqual(inputs[0], {
        type,
        key: 'a',
        code: 'KeyA',
        shiftKey: true,
        ctrlKey: true,
        altKey: true,
        metaKey: true,
        repeat: true,
      });
      listener.detach();
    }));

test('only consumed wheel and keys prevent browser defaults', () =>
  withWindow(() => {
    const { send, listener } = setup(
      (input) => input.type === 'wheel' || (input.type === 'keydown' && input.key === 'ArrowUp'),
    );
    assert.equal(send('wheel').defaultPrevented, true);
    assert.equal(send('keydown', 1, 10, 10, { key: 'ArrowUp' }).defaultPrevented, true);
    assert.equal(send('keydown', 1, 10, 10, { key: 'x' }).defaultPrevented, false);
    listener.detach();
    const other = setup();
    assert.equal(other.send('wheel').defaultPrevented, false);
    assert.equal(other.send('keydown', 1, 10, 10, { key: 'ArrowUp' }).defaultPrevented, false);
    other.listener.detach();
  }));

test('page text selection keeps copy and native buttons keep keyboard activation', () =>
  withWindow(() => {
    const original = globalThis.getSelection;
    (globalThis as { getSelection: unknown }).getSelection = () => ({ isCollapsed: false });
    try {
      const { send, inputs, listener } = setup(() => true);
      const copy = send('keydown', 1, 10, 10, { key: 'c', ctrlKey: true });
      assert.equal(copy.defaultPrevented, false);
      assert.equal(inputs.length, 0);
      const button = new EventTarget();
      const enter = new Event('keydown', { bubbles: true, cancelable: true });
      Object.assign(enter, { key: 'Enter', code: 'Enter' });
      button.dispatchEvent(enter);
      assert.equal(enter.defaultPrevented, false);
      assert.equal(inputs.length, 0);
      assert.equal(send('keydown', 1, 10, 10, { key: 'ArrowUp' }).defaultPrevented, true);
      listener.detach();
    } finally {
      (globalThis as { getSelection: unknown }).getSelection = original;
    }
  }));

test('unclaimed pointer presses keep text selection and the native context menu', () =>
  withWindow(() => {
    const original = globalThis.getSelection;
    let cleared = 0;
    (globalThis as { getSelection: unknown }).getSelection = () => ({
      removeAllRanges() {
        cleared++;
      },
      isCollapsed: false,
    });
    try {
      const idle = setup();
      idle.send('pointerdown');
      assert.equal(idle.send('mousedown').defaultPrevented, false);
      idle.send('pointerdown', 2, 10, 10, { button: 2, buttons: 2 });
      assert.equal(cleared, 0);
      assert.equal(idle.send('contextmenu').defaultPrevented, false);
      idle.listener.detach();
      const active = setup((input) => input.type === 'pointerdown');
      active.send('pointerdown', 1, 10, 10, { button: 2, buttons: 2 });
      assert.equal(
        active.send('mousedown', 1, 10, 10, { button: 2, buttons: 2 }).defaultPrevented,
        true,
      );
      assert.equal(cleared, 1);
      assert.equal(active.send('contextmenu').defaultPrevented, true);
      active.listener.detach();
    } finally {
      (globalThis as { getSelection: unknown }).getSelection = original;
    }
  }));

test('converted mouse chords claim defaults only while their buttons are held', () =>
  withWindow(() => {
    const { send, listener } = setup(
      (input) => input.type === 'pointerdown' && input.buttons === 6,
    );
    // Right alone is unclaimed; adding middle claims mask 6.
    send('pointerdown', 1, 10, 10, { button: 2, buttons: 2 });
    assert.equal(send('mousedown', 1, 10, 10, { button: 2, buttons: 2 }).defaultPrevented, false);
    send('pointermove', 1, 10, 10, { button: 1, buttons: 6 });
    assert.equal(send('mousedown', 1, 10, 10, { button: 1, buttons: 6 }).defaultPrevented, true);
    send('pointermove', 1, 10, 10, { button: 1, buttons: 2 });
    assert.equal(send('mousedown', 1, 10, 10, { button: 1, buttons: 2 }).defaultPrevented, false);
    assert.equal(send('contextmenu').defaultPrevented, false);
    listener.detach();
  }));

test('a claimed middle press keeps the right-button context menu closed during an NX chord', () =>
  withWindow(() => {
    const { send, listener } = setup(
      (input) => input.type === 'pointerdown' && (input.buttons === 4 || input.buttons === 6),
    );
    send('pointerdown', 1, 10, 10, { button: 1, buttons: 4 });
    send('pointermove', 1, 10, 10, { button: 2, buttons: 6 });
    assert.equal(send('mousedown', 1, 10, 10, { button: 2, buttons: 6 }).defaultPrevented, true);
    assert.equal(send('contextmenu').defaultPrevented, true);
    send('pointermove', 1, 10, 10, { button: 2, buttons: 4 });
    assert.equal(send('contextmenu').defaultPrevented, false);
    listener.detach();
  }));

test('wheel includes all modifiers', () =>
  withWindow(() => {
    const { send, inputs, listener } = setup();
    send('wheel', 1, 4, 8, { shiftKey: true, ctrlKey: true, altKey: true, metaKey: true });
    assert.deepEqual(inputs[0], {
      type: 'wheel',
      x: 4,
      y: 8,
      deltaY: 10,
      shiftKey: true,
      ctrlKey: true,
      altKey: true,
      metaKey: true,
    });
    listener.detach();
  }));

test('tap origins belong to pointer ids and mouse chords do not tap', () =>
  withWindow(() => {
    const { send, inputs, listener } = setup();
    send('pointerdown', 1, 10, 10);
    send('pointerdown', 2, 80, 80, { pointerType: 'pen' });
    send('pointerup', 1, 10, 10);
    send('pointerup', 2, 80, 80, { pointerType: 'pen' });
    assert.equal(inputs.filter((i) => i.type === 'click').length, 2);
    send('pointerdown', 3, 10, 10, { button: 2, buttons: 2 });
    send('pointerup', 3, 10, 10, { button: 2 });
    assert.equal(inputs.filter((i) => i.type === 'click').length, 2);
    listener.detach();
  }));

for (const order of [
  [1, 2],
  [2, 1],
])
  test(`multi-touch suppresses every release tap: ${order}`, () =>
    withWindow(() => {
      const { send, inputs, listener } = setup();
      send('pointerdown', 1, 10, 10, { pointerType: 'touch' });
      send('pointerdown', 2, 20, 20, { pointerType: 'touch' });
      send('pointerdown', 3, 30, 30, { pointerType: 'touch' });
      for (const id of [3, ...order])
        send('pointerup', id, id * 10, id * 10, { pointerType: 'touch' });
      assert.equal(inputs.filter((i) => i.type === 'click').length, 0);
      send('pointerdown', 1, 10, 10, { pointerType: 'touch' });
      send('pointerup', 1, 10, 10, { pointerType: 'touch' });
      assert.equal(inputs.filter((i) => i.type === 'click').length, 1);
      listener.detach();
    }));

test('travel beyond four pixels never becomes a tap again', () =>
  withWindow(() => {
    const { send, inputs, listener } = setup();
    send('pointerdown');
    send('pointermove', 1, 15);
    send('pointermove', 1, 10);
    send('pointerup');
    assert.equal(inputs.filter((i) => i.type === 'click').length, 0);
    listener.detach();
  }));

for (const release of ['right', 'left'])
  test(`mouse chord suppresses left tap when ${release} releases first`, () =>
    withWindow(() => {
      const { send, inputs, listener } = setup();
      send('pointerdown', 1, 10, 10);
      send('pointermove', 1, 10, 10, { button: 2, buttons: 3 });
      if (release === 'right') {
        send('pointermove', 1, 10, 10, { button: 2, buttons: 1 });
        send('pointerup', 1, 10, 10);
      } else {
        send('pointermove', 1, 10, 10, { button: 0, buttons: 2 });
        send('pointerup', 1, 10, 10, { button: 2 });
      }
      assert.equal(inputs.filter((i) => i.type === 'click').length, 0);
      listener.detach();
    }));

test('losing right-button capture cancels the active press', () =>
  withWindow(() => {
    const { send, inputs, listener } = setup();
    send('pointerdown', 1, 10, 10, { button: 2, buttons: 2 });
    send('lostpointercapture', 1, 10, 10, { button: 2, buttons: 0 });
    assert.deepEqual(
      inputs.map((i) => i.type),
      ['pointerdown', 'pointercancel'],
    );
    listener.detach();
  }));

for (const end of ['pointercancel', 'lostpointercapture', 'blur', 'detach'])
  test(`${end} clears pending taps`, () =>
    withWindow(() => {
      const { send, inputs, listener } = setup();
      send('pointerdown');
      if (end === 'detach') listener.detach();
      else send(end, 1, 10, 10, { buttons: 0 });
      send('pointerup');
      assert.equal(inputs.filter((i) => i.type === 'click').length, 0);
      listener.detach();
    }));
