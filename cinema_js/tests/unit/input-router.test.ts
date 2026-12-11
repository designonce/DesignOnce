// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { InputRouter } from '../../src/api/input-router.ts';
import type { PortInput } from '../../src/api/port.ts';
import type { InputBinding } from '../../src/core/binding-types.ts';

const click: PortInput = {
  type: 'click',
  id: 1,
  device: 'mouse',
  x: 5,
  y: 6,
  clientX: 5,
  clientY: 6,
  button: 0,
  buttons: 0,
  shiftKey: false,
  ctrlKey: false,
  altKey: false,
  metaKey: false,
};
const escapeInput: PortInput = {
  type: 'keydown',
  key: 'Escape',
  code: 'Escape',
  repeat: false,
  shiftKey: false,
  ctrlKey: false,
  altKey: false,
  metaKey: false,
};

test('a committed box routes its own mode before selection bindings', () => {
  const calls: string[] = [];
  const router = new InputRouter({
    measureActive: () => false,
    measureAt: () => {},
    cancelMeasure: () => false,
    boxActive: () => true,
    selectionActive: () => true,
    cameraActive: () => false,
    bindings: () => [
      {
        id: 'box',
        device: 'keyboard',
        phase: 'key',
        key: 'b',
        context: 'boxSelection',
        command: { action: 'setMode', mode: 'inclusiveSelect', activation: 'toggle' },
      },
      {
        id: 'select',
        device: 'keyboard',
        phase: 'key',
        key: 'b',
        context: 'selection',
        command: { action: 'cancel' },
      },
    ],
    action: (action) => {
      calls.push(action.type);
      return { consumed: true };
    },
    canvas: () => ({ consumed: false }),
  });
  const key: PortInput = { ...escapeInput, key: 'b', code: 'KeyB' };
  assert.equal(router.handle(key, 0).consumed, true);
  assert.deepEqual(calls, ['setMode']);
  router.dispose();
});

test('copy bindings are claimed only by their active handler', () => {
  const calls: string[] = [];
  const router = new InputRouter({
    measureActive: () => false,
    measureAt: () => {},
    cancelMeasure: () => false,
    selectionActive: () => true,
    cameraActive: () => false,
    bindings: () => [
      {
        id: 'copy',
        device: 'keyboard',
        phase: 'key',
        key: 'c',
        context: 'selection',
        modifiers: { ctrl: true },
        command: { action: 'copySelection' },
      },
    ],
    action: (command) => {
      calls.push(command.type);
      return { consumed: calls.length === 2 };
    },
    canvas: () => ({ consumed: false }),
  });
  const copy: PortInput = { ...escapeInput, key: 'c', code: 'KeyC', ctrlKey: true };
  assert.equal(router.handle(copy, 0).consumed, false);
  assert.equal(router.handle(copy, 1).consumed, true);
  assert.equal(router.handle({ ...copy, repeat: true }, 2).consumed, false);
  assert.deepEqual(calls, ['copySelection', 'copySelection']);
  router.dispose();
});

test('a measurement press cannot turn into a selection tap when the tool closes', () => {
  let measuring = true;
  const calls: string[] = [];
  const router = new InputRouter({
    measureActive: () => measuring,
    measureAt: () => calls.push('measure'),
    cancelMeasure: () => {
      measuring = false;
      return true;
    },
    canvas: (input) => {
      calls.push(input.type);
      return { consumed: true };
    },
  });
  const down: PortInput = {
    type: 'pointerdown',
    id: 1,
    device: 'mouse',
    x: 5,
    y: 6,
    button: 0,
    buttons: 1,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  };
  assert.equal(router.handle(down, 0).consumed, true);
  measuring = false;
  assert.equal(router.handle(click, 10).consumed, true);
  assert.deepEqual(calls, []);
  router.dispose();
});

test('a canvas press cannot be retargeted to measurement on release', () => {
  let measuring = false;
  const calls: string[] = [];
  const router = new InputRouter({
    measureActive: () => measuring,
    measureAt: () => calls.push('measure'),
    cancelMeasure: () => true,
    canvas: (input) => {
      calls.push(input.type);
      return { consumed: true };
    },
  });
  router.handle(
    {
      type: 'pointerdown',
      id: 1,
      device: 'mouse',
      x: 5,
      y: 6,
      button: 0,
      buttons: 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    },
    0,
  );
  measuring = true;
  assert.equal(router.handle(click, 10).consumed, true);
  assert.deepEqual(calls, ['pointerdown']);
  router.dispose();
});

test('cancellation discards the pending tap without forwarding it to a new owner', () => {
  const calls: string[] = [];
  const router = new InputRouter({
    measureActive: () => false,
    measureAt: () => calls.push('measure'),
    cancelMeasure: () => false,
    canvas: (input) => {
      calls.push(input.type);
      return { consumed: true };
    },
  });
  router.handle(
    {
      type: 'pointerdown',
      id: 1,
      device: 'mouse',
      x: 5,
      y: 6,
      button: 0,
      buttons: 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    },
    0,
  );
  router.cancelAll();
  assert.equal(router.handle(click, 10).consumed, true);
  assert.deepEqual(calls, ['pointerdown']);
  router.dispose();
});

test('competing enabled owners beat a higher-priority selection binding', () => {
  let measure = true;
  let reference = true;
  const calls: string[] = [];
  const bindings: InputBinding[] = [
    {
      id: 'selection',
      device: 'mouse',
      phase: 'tap',
      buttons: 1,
      context: 'selection',
      priority: 1000,
      command: { action: 'selectFace' },
    },
    {
      id: 'reference',
      device: 'mouse',
      phase: 'tap',
      buttons: 1,
      context: 'reference',
      command: { action: 'placeReference' },
    },
    {
      id: 'measure',
      device: 'mouse',
      phase: 'tap',
      buttons: 1,
      context: 'measure',
      command: { action: 'measureFace' },
    },
  ];
  const router = new InputRouter({
    measureActive: () => measure,
    measureAt: () => calls.push('measure'),
    cancelMeasure: () => false,
    referenceActive: () => reference,
    selectionActive: () => true,
    bindings: () => bindings,
    action: (command) => {
      calls.push(command.type);
      return { consumed: true };
    },
    canvas: () => {
      calls.push('canvas');
      return { consumed: true };
    },
  });
  assert.equal(router.handle(click, 0).consumed, true);
  measure = false;
  assert.equal(router.handle(click, 1).consumed, true);
  reference = false;
  assert.equal(router.handle(click, 2).consumed, true);
  assert.deepEqual(calls, ['measure', 'placeReference', 'selectFace']);
  router.dispose();
});

test('an unclaimed bound tap does not use the raw click fallback', () => {
  const calls: string[] = [];
  const router = new InputRouter({
    measureActive: () => false,
    measureAt: () => {},
    cancelMeasure: () => false,
    selectionActive: () => true,
    bindings: () => [
      {
        id: 'tap',
        device: 'mouse',
        phase: 'tap',
        buttons: 1,
        context: 'selection',
        command: { action: 'selectFace' },
      },
    ],
    action: () => {
      calls.push('unclaimed');
      return { consumed: false };
    },
    canvas: () => {
      calls.push('raw');
      return { consumed: true };
    },
  });
  assert.equal(router.handle(click, 0).consumed, false);
  assert.deepEqual(calls, ['unclaimed']);
  router.dispose();
});

test('a bound tap runs once for pointer down, up, and adapter click', () => {
  const calls: string[] = [];
  const router = new InputRouter({
    measureActive: () => false,
    measureAt: () => {},
    cancelMeasure: () => false,
    selectionActive: () => true,
    bindings: () => [
      {
        id: 'tap',
        device: 'mouse',
        phase: 'tap',
        buttons: 1,
        context: 'selection',
        command: { action: 'selectFace' },
      },
    ],
    action: (action) => {
      calls.push(action.type);
      return { consumed: true };
    },
    canvas: () => ({ consumed: false }),
  });
  const down = { ...click, type: 'pointerdown' as const, buttons: 1 };
  const up = { ...down, type: 'pointerup' as const, buttons: 0 };
  router.handle(down, 0);
  router.handle(up, 1);
  router.handle(click, 2);
  assert.deepEqual(calls, ['selectFace']);
  router.dispose();
});

test('an unclaimed higher owner lets a lower owner claim the key', () => {
  const calls: string[] = [];
  const router = new InputRouter({
    measureActive: () => false,
    measureAt: () => {},
    cancelMeasure: () => false,
    referenceActive: () => true,
    cameraActive: () => true,
    bindings: () => [
      {
        id: 'reference',
        device: 'keyboard',
        phase: 'key',
        key: 'Escape',
        context: 'reference',
        command: { action: 'cancel' },
      },
      {
        id: 'camera',
        device: 'keyboard',
        phase: 'key',
        key: 'Escape',
        context: 'canvas',
        command: { action: 'stopMotion' },
      },
    ],
    action: (action) => {
      calls.push(action.type);
      return { consumed: action.type === 'stopMotion' };
    },
    canvas: () => ({ consumed: false }),
  });
  assert.equal(router.handle(escapeInput, 0).consumed, true);
  assert.deepEqual(calls, ['cancel', 'stopMotion']);
  router.dispose();
});

test('camera wheel bindings remain available while a tool is enabled', () => {
  const calls: string[] = [];
  const router = new InputRouter({
    measureActive: () => true,
    measureAt: () => calls.push('measure'),
    cancelMeasure: () => true,
    cameraActive: () => true,
    bindings: () => [
      {
        id: 'wheel',
        device: 'wheel',
        phase: 'wheel',
        context: 'canvas',
        command: { action: 'zoom' },
      },
    ],
    action: (command) => {
      calls.push(command.type);
      return { consumed: true };
    },
    canvas: () => {
      calls.push('legacy');
      return { consumed: false };
    },
  });
  assert.equal(
    router.handle(
      {
        type: 'wheel',
        x: 1,
        y: 2,
        deltaY: 3,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
      },
      0,
    ).consumed,
    true,
  );
  assert.deepEqual(calls, ['zoom']);
  router.dispose();
});

test('a handle press without hover outranks measurement and its release cannot select', () => {
  const calls: string[] = [];
  const claim = { id: 'reference', kind: 'reference-gizmo' as const, index: 0 };
  let active = false;
  const router = new InputRouter({
    measureActive: () => true,
    bindings: () => [
      {
        id: 'dismiss',
        device: 'keyboard',
        phase: 'key',
        key: 'Escape',
        context: 'measure',
        command: { action: 'clearMeasure' },
      },
    ],
    measureAt: () => calls.push('measure'),
    cancelMeasure: () => {
      calls.push('dismiss');
      return true;
    },
    action: (action) => {
      if (action.type === 'clearMeasure') {
        calls.push('dismiss');
        return { consumed: true };
      }
      return { consumed: false };
    },
    canvas: () => {
      calls.push('canvas');
      return { consumed: true };
    },
    handles: {
      probe: () => [claim],
      begin: () => {
        active = true;
        calls.push('begin');
      },
      update: () => calls.push('update'),
      end: (_input, cancel) => {
        active = false;
        calls.push(cancel ? 'cancel' : 'end');
      },
      cancel: () => {
        active = false;
        calls.push('cancel');
        return true;
      },
    },
  });
  const down: PortInput = {
    type: 'pointerdown',
    id: 1,
    device: 'pen',
    x: 5,
    y: 6,
    button: 0,
    buttons: 1,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  };
  assert.equal(router.handle(down, 0).consumed, true);
  assert.equal(active, true);
  assert.equal(router.handle({ ...down, type: 'pointermove', id: 2 }, 1).consumed, true);
  assert.equal(router.handle(escapeInput, 2).consumed, true);
  assert.equal(active, false);
  assert.equal(router.handle({ ...down, type: 'pointermove' }, 3).consumed, true);
  assert.equal(router.handle({ ...down, type: 'pointerup', buttons: 0 }, 3).consumed, true);
  assert.equal(router.handle(click, 3).consumed, true);
  assert.equal(router.handle(escapeInput, 4).consumed, true);
  assert.deepEqual(calls, ['begin', 'cancel', 'dismiss']);
  router.dispose();
});

test('port cancellation releases the old handle owner before Escape, but suppresses its click', () => {
  const calls: string[] = [];
  const claim = { id: 'reference-gizmo', kind: 'reference-gizmo' as const, index: 0 };
  const router = new InputRouter({
    measureActive: () => false,
    measureAt: () => {},
    cancelMeasure: () => false,
    selectionActive: () => true,
    bindings: () => [
      {
        id: 'dismiss',
        device: 'keyboard',
        phase: 'key',
        key: 'Escape',
        context: 'selection',
        command: { action: 'cancel' },
      },
    ],
    canvas: (input) => {
      if (input.type === 'keydown' && input.key === 'Escape') calls.push('dismiss');
      if (input.type === 'click') calls.push('click');
      return { consumed: input.type === 'keydown' };
    },
    handles: {
      probe: () => [claim],
      begin: () => calls.push('begin'),
      update: () => {},
      end: () => calls.push('end'),
      cancel: () => {
        calls.push('cancel');
        return false;
      },
    },
  });
  const down = { ...click, type: 'pointerdown' as const, buttons: 1 };
  router.handle(down, 0);
  // The port has already cancelled A while replacing it with B.
  router.handleCancelled();
  assert.equal(router.handle(escapeInput, 1).consumed, true);
  assert.equal(router.handle({ ...down, type: 'pointerup', buttons: 0 }, 2).consumed, true);
  assert.equal(router.handle(click, 3).consumed, true);
  assert.deepEqual(calls, ['begin', 'dismiss']);
  router.dispose();
});

test('finished handle releases restore hover while suppressing one late click', () => {
  for (const finish of ['release', 'escape', 'capture loss', 'reconfiguration', 'blur'] as const) {
    const calls: string[] = [];
    const claim = { id: 'reference-gizmo', kind: 'reference-gizmo' as const, index: 0 };
    const router = new InputRouter({
      measureActive: () => false,
      measureAt: () => {},
      cancelMeasure: () => false,
      canvas: (input) => {
        calls.push(input.type);
        return { consumed: false };
      },
      handles: {
        probe: () => {
          calls.push('probe');
          return calls.includes('begin') ? [] : [claim];
        },
        begin: () => calls.push('begin'),
        update: () => calls.push('update'),
        end: (_input, cancel) => calls.push(cancel ? 'cancel' : 'end'),
        cancel: () => {
          calls.push('cancel');
          return true;
        },
      },
    });
    const down = { ...click, type: 'pointerdown' as const, buttons: 1 };
    const move = { ...down, type: 'pointermove' as const, x: 35 };
    const up = { ...move, type: 'pointerup' as const, buttons: 0 };
    router.handle(down, 0);
    router.handle(move, 1);
    if (finish === 'escape') router.handle(escapeInput, 2);
    if (finish === 'reconfiguration') router.cancelPending();
    if (finish === 'blur') router.handle({ type: 'blur' }, 3);
    else router.handle(finish === 'capture loss' ? { ...up, type: 'pointercancel' } : up, 3);
    const before = calls.filter((call) => call === 'probe').length;
    router.handle({ ...move, x: 90, buttons: 0 }, 4);
    assert.equal(
      calls.filter((call) => call === 'probe').length,
      before + 1,
      `${finish}: hover probes again`,
    );
    const canvasClicks = calls.filter((call) => call === 'click').length;
    if (finish === 'release') router.cancelPending();
    assert.equal(router.handle(click, 5).consumed, true, `${finish}: late click consumed`);
    assert.equal(
      calls.filter((call) => call === 'click').length,
      canvasClicks,
      `${finish}: no selection click`,
    );
    router.dispose();
  }
});

test('capture loss ends only the selected control, not another pointer', () => {
  const calls: string[] = [];
  const claim = { id: 'section:0', kind: 'section' as const, index: 0 };
  const router = new InputRouter({
    measureActive: () => false,
    measureAt: () => {},
    cancelMeasure: () => false,
    canvas: () => {
      calls.push('canvas');
      return { consumed: true };
    },
    handles: {
      probe: () => [claim],
      begin: () => calls.push('begin'),
      update: () => calls.push('update'),
      end: (_input, cancel) => calls.push(cancel ? 'cancel' : 'end'),
      cancel: () => {
        calls.push('cancel');
        return true;
      },
    },
  });
  const down: PortInput = {
    type: 'pointerdown',
    id: 1,
    device: 'touch',
    x: 5,
    y: 6,
    button: 0,
    buttons: 1,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  };
  router.handle(down, 0);
  router.handle({ ...down, type: 'pointercancel', id: 2 }, 1);
  router.handle({ ...down, type: 'pointercancel' }, 2);
  router.handle(click, 3);
  assert.deepEqual(calls, ['begin', 'cancel']);
  router.dispose();
});

test('measurement consumes a click before selection and references, including misses', () => {
  const calls: string[] = [];
  const router = new InputRouter({
    bindings: () => [
      {
        id: 'measure',
        device: 'mouse',
        phase: 'tap',
        buttons: 1,
        context: 'measure',
        command: { action: 'measureFace' },
      },
      {
        id: 'dismiss',
        device: 'keyboard',
        phase: 'key',
        key: 'Escape',
        context: 'measure',
        command: { action: 'clearMeasure' },
      },
    ],
    measureActive: () => true,
    measureAt: () => calls.push('measure'),
    cancelMeasure: () => {
      calls.push('cancel');
      return true;
    },
    action: (action) => {
      if (action.type === 'clearMeasure') {
        calls.push('cancel');
        return { consumed: true };
      }
      return { consumed: false };
    },
    canvas: () => {
      calls.push('canvas');
      return { consumed: true };
    },
  });
  assert.equal(router.handle(click, 0).consumed, true);
  assert.deepEqual(calls, ['measure']);
  assert.equal(router.handle(escapeInput, 0).consumed, true);
  assert.deepEqual(calls, ['measure', 'cancel']);
  router.dispose();
  assert.equal(router.handle(click, 0).consumed, false);
});
