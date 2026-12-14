// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { ViewerError } from '../../src/core/errors.ts';

function internals(viewer: ReturnType<typeof createViewer>) {
  return viewer as unknown as {
    modes: {
      referenceModes(): { chain: boolean };
      toggled(mode: 'snap'): boolean;
    };
    navigation: { stop(): void };
  };
}

function setup() {
  const renderer = new FakeRenderer();
  const viewer = createViewer({} as HTMLElement, {}, { port: () => renderer });
  return { viewer, renderer };
}

const pointer = (type: 'pointerdown' | 'pointerup', x = 20) => ({
  type,
  id: 71,
  device: 'mouse' as const,
  x,
  y: 20,
  button: 0,
  buttons: type === 'pointerup' ? 0 : 1,
  shiftKey: false,
  ctrlKey: false,
  altKey: false,
  metaKey: false,
});

test('binding overrides retain their facade and reset to the select defaults', () => {
  const { viewer, renderer } = setup();
  try {
    const facade = viewer.bindings;
    facade.mouseButtons = { MIDDLE: 'orbit' };
    assert.equal(facade.mouseButtons.MIDDLE, 'orbit');
    assert.ok(facade.mouseButtons.LEFT !== undefined);
    viewer.set({ orbitSensitivity: 2 });
    assert.equal(viewer.bindings, facade);
    assert.equal(facade.mouseButtons.MIDDLE, 'orbit');
    facade.reset();
    assert.notEqual(facade.mouseButtons.MIDDLE, 'orbit');
    assert.ok(facade.effectiveBindings.some((e) => e.command.action === 'selectBox'));
    assert.ok(renderer.of('setViewerControls').length > 0);
  } finally {
    viewer.dispose();
  }
});

test('invalid combined writes leave controls, camera and notifications unchanged', () => {
  const { viewer, renderer } = setup();
  try {
    const before = viewer.bindings.effectiveBindings;
    const camera = [...viewer.camera.position];
    const calls = renderer.calls.length;
    for (const scalar of [
      { controls: false },
      { theme: 'dark' as const },
      { orbitSensitivity: 2 },
    ]) {
      assert.throws(
        () => viewer.set({ ...scalar, bindings: { mouseButtons: { MIDDLE: 'bad' as 'orbit' } } }),
        (error: unknown) => error instanceof ViewerError && error.code === 'InvalidValue',
      );
      assert.equal(viewer.bindings.effectiveBindings, before);
      assert.equal(renderer.calls.length, calls);
      assert.equal(viewer.controls, true);
      assert.equal(viewer.theme, 'auto');
      assert.equal(viewer.orbitSensitivity, 1);
      assert.deepEqual([...viewer.camera.position], camera);
    }
  } finally {
    viewer.dispose();
  }
});

test('invalid combined writes preserve a handle owner and reference hold', () => {
  const { viewer, renderer } = setup();
  const facade = viewer.bindings;
  renderer.handleClaim = { id: 'reference-gizmo', kind: 'reference-gizmo', index: 0 };
  try {
    viewer.referenceTool.on = true;
    renderer.send({
      type: 'keydown',
      key: 'Shift',
      code: 'ShiftLeft',
      repeat: false,
      shiftKey: true,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    assert.equal(internals(viewer).modes.referenceModes().chain, true);
    renderer.send(pointer('pointerdown'));
    assert.equal(renderer.of('beginHandle').length, 1);
    const bindings = facade.effectiveBindings;
    const camera = [...viewer.camera.position];
    const calls = renderer.calls.length;
    for (const scalar of [
      { controls: false },
      { theme: 'dark' as const },
      { orbitSensitivity: 2 },
    ]) {
      assert.throws(
        () => viewer.set({ ...scalar, bindings: { touches: { ONE: 'invalid' } } as never }),
        (error: unknown) => error instanceof ViewerError && error.code === 'InvalidValue',
      );
      assert.equal(facade.effectiveBindings, bindings);
      assert.equal(renderer.calls.length, calls);
      assert.equal(internals(viewer).modes.referenceModes().chain, true);
      assert.deepEqual([...viewer.camera.position], camera);
      assert.equal(viewer.controls, true);
      assert.equal(viewer.theme, 'auto');
      assert.equal(viewer.orbitSensitivity, 1);
    }
    renderer.send({ ...pointer('pointerdown', 25), type: 'pointermove' });
    assert.equal(renderer.of('updateHandle').length, 1, 'the handle still owns the pointer');
    viewer.set({ bindings: { mouseButtons: { MIDDLE: 'orbit' } } });
    assert.deepEqual(renderer.of('endHandle'), [[true]], 'a valid write cancels the owner once');
    assert.equal(internals(viewer).modes.referenceModes().chain, false);
  } finally {
    viewer.dispose();
  }
});

test('unbound keys do not expose inherited Object properties', () => {
  const { viewer } = setup();
  try {
    assert.equal(viewer.bindings.keys.toString, null);
    assert.equal(viewer.bindings.keys.constructor, null);
    assert.equal(viewer.bindings.keys.__proto__, null);
  } finally {
    viewer.dispose();
  }
});

test('dispose removes public listeners and rejects public writes', () => {
  const { viewer, renderer } = setup();
  let calls = 0;
  viewer.on('selectionchange', () => calls++);
  viewer.dispose();
  const events = (viewer as unknown as { events: { has(name: 'selectionchange'): boolean } })
    .events;
  assert.equal(events.has('selectionchange'), false);
  const before = renderer.calls.length;
  assert.throws(
    () => {
      viewer.selectionGroup = 'blue';
    },
    { code: 'NotFound' },
  );
  assert.throws(() => viewer.clearSelection(), { code: 'NotFound' });
  assert.throws(() => viewer.redraw(), { code: 'NotFound' });
  assert.throws(
    () => {
      viewer.measureTool.on = true;
    },
    { code: 'NotFound' },
  );
  assert.throws(() => viewer.onAction('copySelection', () => true), { code: 'NotFound' });
  assert.throws(() => viewer.addEventListener('selectionchange', () => {}), { code: 'NotFound' });
  assert.equal(viewer.selectionGroup, 'orange');
  assert.equal(renderer.calls.length, before);
  assert.equal(calls, 0);
});

test('valid combined writes notify controls once', () => {
  const { viewer, renderer } = setup();
  try {
    const before = renderer.of('setViewerControls').length;
    viewer.set({ bindings: { mouseButtons: { MIDDLE: 'orbit' } } });
    assert.equal(renderer.of('setViewerControls').length, before + 1);
    assert.equal(viewer.bindings.mouseButtons.MIDDLE, 'orbit');
  } finally {
    viewer.dispose();
  }
});

test('the viewer routes remapped input to its own measurement owner', () => {
  const { viewer, renderer } = setup();
  try {
    viewer.bindings.set({
      entries: {
        'custom/measure': {
          id: 'custom/measure',
          device: 'mouse',
          phase: 'tap',
          buttons: 1,
          context: 'measure',
          priority: 100,
          command: { action: 'measureFace' },
        },
      },
    });
    renderer.setMeasureActive(true);
    renderer.send(pointer('pointerdown'));
    renderer.send(pointer('pointerup'));
    renderer.send({
      type: 'click',
      id: 71,
      device: 'mouse',
      button: 0,
      buttons: 0,
      x: 20,
      y: 20,
      clientX: 20,
      clientY: 20,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    assert.equal(renderer.of('measureAt').length, 1);
  } finally {
    viewer.dispose();
  }
});

test('disabled left taps do not pick or select faces through raw input', () => {
  const { viewer, renderer } = setup();
  try {
    let picks = 0;
    viewer.on('pick', () => {
      picks++;
    });
    viewer.bindings.mouseButtons = { LEFT: null };
    renderer.send(pointer('pointerdown'));
    renderer.send(pointer('pointerup'));
    renderer.send({ ...pointer('pointerup'), type: 'click', clientX: 20, clientY: 20 });
    assert.equal(picks, 0);
    assert.equal(
      viewer.selectionGroups.some((group) => group.selection.length > 0),
      false,
    );
  } finally {
    viewer.dispose();
  }
});

test('measurement follows the effective tap binding, including disabled slots', () => {
  const { viewer, renderer } = setup();
  try {
    let picks = 0;
    viewer.on('pick', () => {
      picks++;
    });
    renderer.setMeasureActive(true);
    viewer.bindings.mouseButtons = { LEFT: null };
    renderer.send(pointer('pointerdown'));
    renderer.send(pointer('pointerup'));
    renderer.send({ ...pointer('pointerup'), type: 'click', clientX: 20, clientY: 20 });
    assert.equal(renderer.of('measureAt').length, 0);
    assert.equal(picks, 0);
  } finally {
    viewer.dispose();
  }
});

test('bound group and measure commands run only when their owner can act', () => {
  const { viewer, renderer } = setup();
  try {
    viewer.bindings.keys = {
      g: [{ phase: 'key', command: { action: 'setGroup', group: 'blue' } }],
      x: [{ phase: 'key', context: 'measure', command: { action: 'clearMeasure' } }],
    };
    const key = (name: string) => ({
      type: 'keydown' as const,
      key: name,
      code: `Key${name.toUpperCase()}`,
      repeat: false,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    assert.equal(renderer.send(key('g')).consumed, true);
    assert.equal(viewer.selectionGroup, 'blue');
    assert.equal(renderer.send(key('x')).consumed, false);
    renderer.setMeasureActive(true);
    assert.equal(renderer.send(key('x')).consumed, true);
    assert.equal(renderer.isMeasureActive(), false);
  } finally {
    viewer.dispose();
  }
});

test('binding writes and reset stop queued camera motion like viewer.set', () => {
  const { viewer, renderer } = setup();
  try {
    let stops = 0;
    const navigation = internals(viewer).navigation;
    const original = navigation.stop.bind(navigation);
    navigation.stop = () => {
      stops++;
      original();
    };
    viewer.bindings.mouseButtons.LEFT = null;
    assert.equal(stops, 1);
    viewer.bindings.reset();
    assert.equal(stops, 2);
    viewer.set({ bindings: { mouseButtons: { LEFT: null } } });
    assert.equal(stops, 3, 'viewer.set must stop only once');
    assert.ok(renderer.of('setViewerControls').length > 0);
  } finally {
    viewer.dispose();
  }
});

test('pointer toggle uses the resulting mode state, and key toggles agree', () => {
  const { viewer, renderer } = setup();
  try {
    viewer.bindings.mouseButtons.LEFT = [
      {
        phase: 'press',
        context: 'selection',
        command: {
          action: 'setMode',
          mode: 'snap',
          activation: 'toggle',
        },
      },
    ];
    viewer.bindings.keys = {
      g: [
        {
          phase: 'key',
          context: 'selection',
          command: {
            action: 'setMode',
            mode: 'snap',
            activation: 'toggle',
          },
        },
      ],
    };
    assert.equal(renderer.send(pointer('pointerdown')).consumed, true);
    assert.equal(internals(viewer).modes.toggled('snap'), true);
    renderer.send(pointer('pointerup'));
    assert.equal(renderer.send({ ...pointer('pointerdown'), id: 72 }).consumed, true);
    assert.equal(internals(viewer).modes.toggled('snap'), false);
    assert.equal(
      renderer.send({
        type: 'keydown',
        key: 'g',
        code: 'KeyG',
        repeat: false,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
      }).consumed,
      true,
    );
    assert.equal(internals(viewer).modes.toggled('snap'), true);
  } finally {
    viewer.dispose();
  }
});

test('effective bindings are detached and disposal rejects later writes', () => {
  const { viewer } = setup();
  const facade = viewer.bindings;
  const first = facade.effectiveBindings[0];
  assert.ok(first);
  assert.throws(() => (first.command.action = 'pan'));
  facade.dispose();
  facade.dispose();
  assert.throws(
    () => facade.set({ mouseButtons: { MIDDLE: 'orbit' } }),
    (error: unknown) =>
      error instanceof ViewerError &&
      error.code === 'InvalidValue' &&
      /viewer is disposed/.test(error.message),
  );
  viewer.dispose();
});
