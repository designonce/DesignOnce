// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// biome-ignore-all lint/suspicious/noExplicitAny: viewer and artifact capabilities are fakes.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  ARTIFACT_LIMITS,
  copyLine,
  OPEN_LIMITS,
  readSelection,
  record,
  rendererFailureMessage,
  runtimeAcknowledgement,
  selectionAttachment,
  shareSelection as startShare,
} from '../../examples/selection.js';

test('renderer failure text and runtime acknowledgement distinguish health from storage', async () => {
  const writes: any[] = [];
  const documents = new Map<string, any>();
  const feed = { host: 'artifact', state: { generation: 'run', catalog_id: 'catalog' } };
  const previous = (globalThis as any).claude;
  (globalThis as any).claude = {
    use: () =>
      Promise.resolve({
        doc: (path: string) => ({
          set: async (record: any) => {
            documents.set(path, record);
            writes.push({ path, ...record.golf_runtime });
          },
          get: async () => ({ data: () => documents.get(path) }),
        }),
      }),
  };
  try {
    const ack = runtimeAcknowledgement(feed as any);
    ack(null, 'catalog', {}, 0, { status: 'failed', error: 'WebGL context lost' });
    await new Promise((resolve) => setTimeout(resolve, 10));
    assert.equal(writes.length, 2);
    assert.equal(writes[0].path, 'golf_context/runtime_failure');
    assert.equal(writes[1].status, 'failed');
    assert.equal(
      writes[1].renderer_message,
      rendererFailureMessage('WebGL context lost', 'artifact', 'other'),
    );
    assert.equal(
      rendererFailureMessage('', 'artifact', 'context_create'),
      'This app or browser cannot show the 3D view. Open this page in a browser with WebGL 2.',
    );
    assert.match(rendererFailureMessage('', 'local', 'context_create'), /golf live status/);
    assert.match(rendererFailureMessage('', 'site', 'context_create'), /on this Site/);
    assert.match(rendererFailureMessage('', 'artifact', 'context_lost'), /lost its WebGL context/);
    ack(null, 'catalog', {}, 0, { status: 'ready', error: null });
    await new Promise((resolve) => setTimeout(resolve, 10));
    assert.equal(writes.length, 4);
    assert.ok(writes[2].recovered_at);
    assert.equal(writes[3].renderer_message, undefined);
    assert.equal(writes[3].viewer_id, writes[0].viewer_id);
  } finally {
    (globalThis as any).claude = previous;
  }
});

test('client label keeps the app token without the full user agent', async () => {
  const previous = (globalThis as any).claude;
  const navigator = Object.getOwnPropertyDescriptor(globalThis, 'navigator');
  const writes: any[] = [];
  Object.defineProperty(globalThis, 'navigator', {
    configurable: true,
    value: { userAgent: 'Mozilla/5.0 (X11; Linux x86_64) Chrome/156.0 Claude/19.9903.1' },
  });
  (globalThis as any).claude = {
    use: async () => ({
      doc: () => ({
        set: async (value: any) => {
          writes.push(value.golf_runtime);
        },
      }),
    }),
  };
  try {
    const { runtimeAcknowledgement: fromApp } = await import(
      new URL('../../examples/selection.js?claude-client', import.meta.url).href
    );
    const ack = fromApp({ host: 'artifact', state: { generation: 'g1' } } as any);
    ack(null, 'catalog', {}, 0, { status: 'failed', error: 'blocked' }, 'g1', 'context_create');
    await new Promise((resolve) => setTimeout(resolve, 10));
    assert.equal(writes[0].client, 'Claude / Linux');
    assert.equal(writes[1].client, 'Claude / Linux');
    ack.dispose();
  } finally {
    (globalThis as any).claude = previous;
    if (navigator) Object.defineProperty(globalThis, 'navigator', navigator);
    else Reflect.deleteProperty(globalThis, 'navigator');
  }
});

test('another viewer cannot close or overwrite the latest failure on recovery', async () => {
  const previous = (globalThis as any).claude;
  const documents = new Map<string, any>();
  (globalThis as any).claude = {
    use: async () => ({
      doc: (path: string) => ({
        set: async (value: any) => {
          documents.set(path, structuredClone(value));
        },
        get: async () => ({ data: () => documents.get(path) }),
      }),
    }),
  };
  try {
    const second = await import(
      new URL('../../examples/selection.js?second-viewer', import.meta.url).href
    );
    const feed = { host: 'artifact', state: { generation: 'g1' } } as any;
    const firstAck = runtimeAcknowledgement(feed);
    const secondAck = second.runtimeAcknowledgement(feed);
    firstAck(null, 'catalog', {}, 0, { status: 'failed', error: 'first' }, 'g1', 'context_create');
    await new Promise((resolve) => setTimeout(resolve, 10));
    const firstFailure = structuredClone(
      documents.get('golf_context/runtime_failure').golf_runtime,
    );
    secondAck(null, 'catalog', {}, 0, { status: 'ready', error: null });
    await new Promise((resolve) => setTimeout(resolve, 10));
    assert.notEqual(
      documents.get('golf_context/runtime').golf_runtime.viewer_id,
      firstFailure.viewer_id,
    );
    assert.deepEqual(documents.get('golf_context/runtime_failure').golf_runtime, firstFailure);
    secondAck(
      null,
      'catalog',
      {},
      0,
      { status: 'failed', error: 'second' },
      'g1',
      'context_create',
    );
    await new Promise((resolve) => setTimeout(resolve, 10));
    const secondFailure = structuredClone(
      documents.get('golf_context/runtime_failure').golf_runtime,
    );
    firstAck(null, 'catalog', {}, 0, { status: 'ready', error: null });
    await new Promise((resolve) => setTimeout(resolve, 10));
    assert.deepEqual(documents.get('golf_context/runtime_failure').golf_runtime, secondFailure);
    firstAck.dispose();
    secondAck.dispose();
  } finally {
    (globalThis as any).claude = previous;
  }
});

test('runtime acknowledgement retries a transient write and stops after disposal', async () => {
  const writes: any[] = [];
  const previous = (globalThis as any).claude;
  let attempts = 0;
  (globalThis as any).claude = {
    use: () =>
      Promise.resolve({
        doc: () => ({
          set: async (value: any) => {
            attempts++;
            if (attempts <= 3) throw Error('temporary storage outage');
            writes.push(value.golf_runtime);
          },
        }),
      }),
  };
  try {
    const ack = runtimeAcknowledgement({ host: 'artifact', state: { generation: 'g1' } } as any);
    ack(null, 'catalog', {}, 0, { status: 'failed', error: 'WebGL context lost' });
    await new Promise((resolve) => setTimeout(resolve, 1700));
    assert.equal(writes.length, 2);
    assert.equal(writes[0].renderer.status, 'failed');
    ack.dispose();
    const before = attempts;
    await new Promise((resolve) => setTimeout(resolve, 1100));
    assert.equal(attempts, before);
  } finally {
    (globalThis as any).claude = previous;
  }
});

test('disposed acknowledgement does not write after acquiring the database', async () => {
  const previous = (globalThis as any).claude;
  let release!: (db: any) => void;
  let writes = 0;
  (globalThis as any).claude = {
    use: () =>
      new Promise((resolve) => {
        release = resolve;
      }),
  };
  try {
    const ack = runtimeAcknowledgement({ host: 'artifact', state: { generation: 'g1' } } as any);
    ack(null, 'catalog', {}, 0, { status: 'failed', error: 'lost' });
    ack.dispose();
    release({
      doc: () => ({
        set: async () => {
          writes++;
        },
      }),
    });
    await new Promise((resolve) => setTimeout(resolve, 10));
    assert.equal(writes, 0);
  } finally {
    (globalThis as any).claude = previous;
  }
});

test('a late runtime write from a disposed viewer cannot replace its successor', async () => {
  const previous = (globalThis as any).claude;
  let release!: () => void;
  let started!: () => void;
  const writing = new Promise<void>((resolve) => {
    started = resolve;
  });
  const stored: any[] = [];
  (globalThis as any).claude = {
    use: () =>
      Promise.resolve({
        doc: (path: string) => ({
          get: async () => ({
            data: () => (path === 'golf_context/runtime_failure' ? stored.at(-1) : undefined),
          }),
          set: async (record: any) => {
            if (path === 'golf_context/runtime_failure') return;
            if (record.golf_runtime.renderer.status === 'failed') {
              started();
              await new Promise<void>((resolve) => {
                release = resolve;
              });
            }
            stored.push(record.golf_runtime);
          },
        }),
      }),
  };
  try {
    const feed = { host: 'artifact', state: { generation: 'new' } } as any;
    const old = runtimeAcknowledgement(feed);
    old(null, 'catalog', {}, 0, { status: 'failed', error: 'lost' });
    await writing;
    old.dispose();
    const current = runtimeAcknowledgement(feed);
    current(null, 'catalog', {}, 0, { status: 'ready', error: null });
    await new Promise((resolve) => setTimeout(resolve, 10));
    assert.equal(stored.length, 0, 'new write waits for the in-flight old write');
    release();
    await new Promise((resolve) => setTimeout(resolve, 20));
    assert.deepEqual(
      stored.map((record) => record.renderer.status),
      ['failed', 'ready'],
    );
    current.dispose();
  } finally {
    (globalThis as any).claude = previous;
  }
});

const activeShares = new Set<{ dispose(): void }>();
function shareSelection(...args: Parameters<typeof startShare>) {
  const share = startShare(...args);
  activeShares.add(share);
  return share;
}

import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { groupHex } from '../../src/api/groups.ts';
import { InputRouter } from '../../src/api/input-router.ts';
import type { Instance } from '../../src/api/model.ts';
import type { CubeActions } from '../../src/api/port.ts';
import { applyRender } from '../../src/api/render-request.ts';
import { SectionCap } from '../../src/api/section.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { createPresenter } from '../../src/present/present.ts';
import { golf } from './golf.ts';
import { keyboard, keyInput } from './input.ts';

const wait = (ms = 0) => new Promise((resolve) => setTimeout(resolve, ms));
async function until(predicate: () => boolean, description: string) {
  const deadline = Date.now() + 5000;
  while (!predicate()) {
    if (Date.now() >= deadline) throw new Error(`Timed out waiting for ${description}`);
    await wait(10);
  }
}

function boxViewer(xraySelect = false) {
  const renderer = new FakeRenderer();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'page', xraySelect },
    { session, port: () => renderer },
  );
  const drag = () => {
    const pointer = (type: 'pointerdown' | 'pointermove' | 'pointerup', x: number, y: number) => ({
      type,
      id: 1,
      device: 'mouse' as const,
      x,
      y,
      button: 0,
      buttons: type === 'pointerup' ? 0 : 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    renderer.send(pointer('pointerdown', 1, 1));
    renderer.send(pointer('pointermove', 399, 299));
    renderer.send(pointer('pointerup', 399, 299));
  };
  return { viewer, renderer, drag };
}

test('changing bindings and tools cancels taps from the old owner', () => {
  const { viewer, renderer } = boxViewer();
  let picks = 0;
  viewer.on('pick', () => {
    picks++;
  });
  const down = {
    type: 'pointerdown' as const,
    id: 1,
    device: 'mouse' as const,
    x: 5,
    y: 6,
    button: 0,
    buttons: 1,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  };
  const click = { ...down, type: 'click' as const, buttons: 0, clientX: 5, clientY: 6 };
  try {
    renderer.send(down);
    viewer.bindings.mouseButtons.LEFT = null;
    assert.equal(renderer.send(click).consumed, true);
    assert.equal(picks, 0);
    viewer.bindings.reset();
    renderer.send(down);
    viewer.measureTool.on = true;
    assert.equal(renderer.send(click).consumed, true);
    assert.equal(picks, 0);
  } finally {
    viewer.dispose();
  }
});

test('enabled reference and measure tools outrank a higher-priority selection binding', () => {
  const { viewer } = boxViewer();
  const calls: string[] = [];
  const router = new InputRouter({
    measureActive: () => viewer.measureTool.on,
    measureAt: () => calls.push('measure'),
    cancelMeasure: () => false,
    referenceActive: () => viewer.referenceTool.on,
    selectionActive: () => true,
    bindings: () => [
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
    ],
    action: (action) => {
      calls.push(action.type);
      return { consumed: true };
    },
    canvas: () => {
      calls.push('legacy');
      return { consumed: true };
    },
  });
  const click = {
    type: 'click' as const,
    id: 1,
    device: 'mouse' as const,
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
  try {
    viewer.referenceTool.on = true;
    assert.equal(router.handle(click, 0).consumed, true);
    viewer.measureTool.on = true;
    assert.equal(viewer.referenceTool.on, false);
    assert.equal(router.handle(click, 1).consumed, true);
    assert.deepEqual(calls, ['placeReference', 'measure']);
    assert.equal(viewer.selection.length, 0);
  } finally {
    router.dispose();
    viewer.dispose();
  }
});

test('copy claim cleanup leaves unclaimed keyboard copies to the page', () => {
  const { viewer, renderer } = boxViewer();
  const copy = () =>
    renderer.send({
      type: 'keydown',
      key: 'c',
      code: 'KeyC',
      repeat: false,
      shiftKey: false,
      ctrlKey: true,
      altKey: false,
      metaKey: false,
    }).consumed;
  let count = 0;
  try {
    assert.equal(copy(), false);
    const off = viewer.onAction('copySelection', () => {
      count++;
      return true;
    });
    assert.equal(copy(), true);
    assert.equal(count, 1);
    off();
    assert.equal(copy(), false);
    assert.equal(count, 1);
  } finally {
    viewer.dispose();
  }
});

test('only handled legacy camera commands consume keyboard and wheel input', () => {
  const { viewer, renderer } = boxViewer();
  const key = (value: string, repeat = false) =>
    renderer.send({
      type: 'keydown',
      key: value,
      code: value,
      repeat,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    }).consumed;
  const wheel = (ctrlKey: boolean) =>
    renderer.send({
      type: 'wheel',
      x: 10,
      y: 10,
      deltaY: 20,
      shiftKey: false,
      ctrlKey,
      altKey: false,
      metaKey: false,
    }).consumed;
  try {
    assert.equal(key('Home'), false);
    assert.equal(key('f'), false);
    assert.equal(key('ArrowUp'), true);
    assert.equal(
      renderer.send({
        type: 'keydown',
        key: 'ArrowUp',
        code: 'ArrowUp',
        repeat: false,
        shiftKey: false,
        ctrlKey: true,
        altKey: true,
        metaKey: true,
      }).consumed,
      true,
      'default camera keys ignore non-Shift modifiers',
    );
    assert.equal(key('1'), true);
    assert.equal(key('1', true), false);
    assert.equal(wheel(false), true);
    assert.equal(wheel(true), true);
    viewer.set({ controls: false });
    assert.equal(wheel(true), false);
    assert.equal(key('ArrowUp'), false);
  } finally {
    viewer.dispose();
  }
});

test('viewer routes keyboard and cube actions with distinct timing and repeat policy', () => {
  const { viewer, renderer } = boxViewer();
  try {
    viewer.set({ motionSmoothing: 'full', navigationAnimation: 200 });
    viewer.camera.setView('iso');
    const key = (key: string, repeat: boolean) =>
      renderer.send({
        type: 'keydown',
        key,
        code: key,
        repeat,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
      });
    const start = performance.now();
    assert.equal(key('1', false).consumed, true);
    assert.equal(key('1', true).consumed, false);
    renderer.tick(start + 250);
    assert.ok(
      renderer.camera?.direction.every((value, index) => Math.abs(value - [0, 1, 0][index]) < 1e-9),
      'keyboard view finishes in 200 ms',
    );
    const actions = (viewer as unknown as { cubeActions: () => CubeActions }).cubeActions();
    assert.ok(renderer.camera);
    actions.move({ ...renderer.camera, direction: [1, 0, 0] }, 'view');
    const moving = performance.now();
    renderer.tick(moving + 250);
    const halfway = renderer.camera?.direction.slice();
    renderer.tick(moving + 600);
    assert.notDeepEqual(
      renderer.camera?.direction,
      halfway,
      'cube view continues beyond keyboard timing',
    );
  } finally {
    viewer.dispose();
  }
});

test('lost capture, blur and tool changes stop camera motion', () => {
  for (const end of ['pointercancel', 'blur', 'tool'] as const) {
    const { viewer, renderer } = boxViewer();
    try {
      viewer.set({ motionSmoothing: 'full' });
      const pointer = (type: 'pointerdown' | 'pointermove' | 'pointercancel', x: number) => ({
        type,
        id: 1,
        device: 'mouse' as const,
        x,
        y: 100,
        button: 2,
        buttons: type === 'pointercancel' ? 0 : 2,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
      });
      const initial = renderer.camera?.direction.slice();
      renderer.send(pointer('pointerdown', 100));
      renderer.send(pointer('pointermove', 180));
      renderer.tick(performance.now() + 80);
      assert.notDeepEqual(renderer.camera?.direction, initial, 'the drag must move the camera');
      if (end === 'blur') renderer.send({ type: 'blur' });
      else if (end === 'tool') viewer.measureTool.on = true;
      else renderer.send(pointer('pointercancel', 180));
      const stopped = renderer.camera?.direction.slice();
      renderer.tick(performance.now() + 1000);
      assert.deepEqual(renderer.camera?.direction, stopped, `${end} must stop easing`);
    } finally {
      viewer.dispose();
    }
  }
});

test('removing the left box binding prevents a box even without a camera drag', () => {
  const { viewer, renderer } = boxViewer();
  try {
    viewer.bindings.mouseButtons = { LEFT: null };
    renderer.send({
      type: 'pointerdown',
      id: 1,
      device: 'mouse',
      x: 1,
      y: 1,
      button: 0,
      buttons: 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    renderer.send({
      type: 'pointermove',
      id: 1,
      device: 'mouse',
      x: 100,
      y: 100,
      button: -1,
      buttons: 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    renderer.send({
      type: 'pointerup',
      id: 1,
      device: 'mouse',
      x: 100,
      y: 100,
      button: 0,
      buttons: 0,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    assert.equal(renderer.of('setSelectionBox').length, 0);
  } finally {
    viewer.dispose();
  }
});

test('removing a box binding cancels its active rectangle', () => {
  const { viewer, renderer } = boxViewer();
  try {
    renderer.send({
      type: 'pointerdown',
      id: 1,
      device: 'mouse',
      x: 1,
      y: 1,
      button: 0,
      buttons: 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    renderer.send({
      type: 'pointermove',
      id: 1,
      device: 'mouse',
      x: 100,
      y: 100,
      button: -1,
      buttons: 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    assert.ok(renderer.of('setSelectionBox').some(([box]) => box !== null));
    viewer.bindings.mouseButtons.LEFT = null;
    assert.equal((viewer as any).boxDrag, null);
    assert.equal(renderer.of('setSelectionBox').at(-1)?.[0], null);
    renderer.send({
      type: 'pointerup',
      id: 1,
      device: 'mouse',
      x: 100,
      y: 100,
      button: 0,
      buttons: 0,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    assert.equal(viewer.selection.length, 0);
  } finally {
    viewer.dispose();
  }
});

test('a custom left box binding overrides the default box drag', () => {
  const { viewer, renderer } = boxViewer();
  try {
    viewer.bindings.set({
      entries: {
        'custom/box': {
          id: 'custom/box',
          device: 'mouse',
          phase: 'drag',
          buttons: 1,
          context: 'selection',
          priority: 100,
          command: { action: 'selectBox' },
        },
      },
    });
    const before = [...viewer.camera.position];
    renderer.send({
      type: 'pointerdown',
      id: 1,
      device: 'mouse',
      x: 1,
      y: 1,
      button: 0,
      buttons: 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    renderer.send({
      type: 'pointermove',
      id: 1,
      device: 'mouse',
      x: 100,
      y: 100,
      button: -1,
      buttons: 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    assert.ok(renderer.of('setSelectionBox').some(([box]) => box !== null));
    assert.deepEqual([...viewer.camera.position], before);
  } finally {
    viewer.dispose();
  }
});

test('removing Escape leaves selection and measurement to the page', async () => {
  const { viewer, renderer } = boxViewer();
  try {
    await viewer.show(golf.Part.cuboid(10, 10, 2), 'block');
    const camera = renderer.camera;
    assert.ok(camera);
    const face = renderer.facesInBox(camera, {
      left: 1,
      top: 1,
      right: 399,
      bottom: 299,
    })[0];
    assert.ok(face);
    const instance = viewer.models[0].instance(face.instance);
    assert.ok(instance);
    viewer.select(instance.faces(face.id));
    viewer.bindings.keys = { Escape: null };
    const escapeInput = {
      type: 'keydown' as const,
      key: 'Escape',
      code: 'Escape',
      repeat: false,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    };
    assert.equal(renderer.send(escapeInput).consumed, false);
    assert.equal(viewer.selection.length, 1);
    renderer.setMeasureActive(true);
    assert.equal(renderer.send(escapeInput).consumed, false);
    assert.equal(renderer.isMeasureActive(), true);
  } finally {
    viewer.dispose();
  }
});

test('Escape cancels a box before it clears the selected face', async () => {
  const { viewer, renderer } = boxViewer();
  try {
    await viewer.show(golf.Part.cuboid(10, 10, 2), 'block');
    viewer.camera.setView('top');
    viewer.camera.fit();
    const camera = renderer.camera;
    assert.ok(camera);
    const face = renderer.facesInBox(camera, {
      left: 1,
      top: 1,
      right: 399,
      bottom: 299,
    })[0];
    assert.ok(face);
    const instance = viewer.models[0].instance(face.instance);
    assert.ok(instance);
    viewer.select(instance.faces(face.id));
    const before = viewer.selection.length;
    assert.ok(before);
    renderer.send({
      type: 'pointerdown',
      id: 1,
      device: 'mouse',
      x: 1,
      y: 1,
      button: 0,
      buttons: 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    renderer.send({
      type: 'pointermove',
      id: 1,
      device: 'mouse',
      x: 399,
      y: 299,
      button: -1,
      buttons: 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    assert.equal(renderer.send(keyInput('keydown', 'Escape')).consumed, true);
    assert.equal(viewer.selection.length, before);
    renderer.send(keyInput('keydown', 'Escape'));
    assert.equal(viewer.selection.length, 0);
  } finally {
    viewer.dispose();
  }
});

test('Escape is unclaimed when selected faces cannot be cleared', async () => {
  const { viewer, renderer } = boxViewer();
  try {
    await viewer.show(golf.Part.cuboid(10, 10, 2), 'block');
    const camera = renderer.camera;
    assert.ok(camera);
    const face = renderer.facesInBox(camera, {
      left: 1,
      top: 1,
      right: 399,
      bottom: 299,
    })[0];
    assert.ok(face);
    const instance = viewer.models[0].instance(face.instance);
    assert.ok(instance);
    viewer.select(instance.faces(face.id));
    viewer.set({ controls: false, selectOnClick: false });
    assert.equal(renderer.send(keyInput('keydown', 'Escape')).consumed, false);
    assert.equal(viewer.selection.length, 1);
    viewer.set({ selectOnClick: true });
    assert.equal(renderer.send(keyInput('keydown', 'Escape')).consumed, true);
    assert.equal(viewer.selection.length, 0);
  } finally {
    viewer.dispose();
  }
});

test('canvas pointer presses need a tool, selection or navigation owner', () => {
  const { viewer, renderer } = boxViewer();
  const press = (button: number, buttons: number) =>
    renderer.send({
      type: 'pointerdown',
      id: 1,
      device: 'mouse',
      x: 20,
      y: 30,
      button,
      buttons,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    }).consumed;
  try {
    viewer.set({ controls: false, selectOnClick: false });
    assert.equal(press(0, 1), false);
    assert.equal(press(2, 2), false);
    viewer.set({ controls: true });
    assert.equal(press(2, 2), true);
  } finally {
    viewer.dispose();
  }
});

test('fit keys consume only dispatched non-repeat commands', () => {
  const { viewer, renderer } = boxViewer();
  try {
    for (const [key, shiftKey] of [
      ['0', false],
      ['H', true],
      ['h', true],
      ['1', false],
      ['2', false],
      ['3', false],
      ['4', false],
      ['5', false],
      ['6', false],
      ['i', false],
      ['I', false],
      [' ', false],
    ] as const) {
      assert.equal(renderer.send(keyInput('keydown', key, { shiftKey })).consumed, true);
      assert.equal(
        renderer.send(keyInput('keydown', key, { shiftKey, repeat: true })).consumed,
        false,
      );
    }
    assert.equal(renderer.send(keyInput('keydown', 'h')).consumed, false);
  } finally {
    viewer.dispose();
  }
});

test('inspection derives faces and edges from the same selected groups', async () => {
  const { viewer, renderer } = boxViewer();
  try {
    await viewer.show(golf.Part.cuboid(10, 10, 2), 'block');
    const instance = viewer.models[0].find('block') as Instance;
    const face = instance.faces(instance.faceIds[0]);
    const edge = instance.edges(instance.edgeIds[0]);
    viewer.select(face);
    viewer.select(edge, { add: true, group: 'green' });
    viewer.select(face, { add: true, group: 'blue' });
    const selection = renderer.of('setMeasureSelection').at(-1)?.[0] as Array<{
      entityId?: string;
    }>;
    assert.deepEqual(
      selection.map((item) => item.entityId),
      [instance.faceIds[0], instance.edgeIds[0]],
    );
    viewer.measureTool.on = true;
    assert.equal(viewer.selection.length, 3);
    viewer.measureTool.on = false;
    assert.equal(viewer.selection.length, 3);
  } finally {
    viewer.dispose();
  }
});

test('measure clicks use select-mode group actions for faces, misses and section caps', async () => {
  const { viewer, renderer } = boxViewer();
  try {
    await viewer.show(golf.Part.cuboid(10, 10, 2), 'block');
    viewer.camera.setView('top');
    viewer.camera.fit();
    viewer.measureTool.on = true;
    const click = (x: number, y: number, shiftKey = false) =>
      renderer.send({
        type: 'click',
        id: 1,
        device: 'mouse',
        x,
        y,
        clientX: x,
        clientY: y,
        button: 0,
        buttons: 0,
        shiftKey,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
      }).consumed;
    assert.equal(click(200, 150), true);
    assert.equal(viewer.selection.length, 1);
    assert.equal(click(0, 0, true), true);
    assert.equal(viewer.selection.length, 1, 'Shift-click on empty space retains selection');
    assert.equal(click(0, 0), true);
    assert.equal(viewer.selection.length, 0, 'empty click clears the active group');
    const instance = viewer.models[0].find('block') as Instance;
    const section = viewer.addSection({ plane: [0, 0, 1, 1] });
    const originalPick = renderer.pickAt;
    renderer.pickAt = () => [];
    (renderer as any).capAt = () => ({
      section: 0,
      model: instance.model.name,
      path: instance.path,
    });
    assert.equal(click(200, 150), true);
    assert.equal(viewer.selection.length, 1, 'cap is selectable in measure mode');
    assert.match((renderer.of('setMeasureSelection').at(-1)?.[0] as any[])[0].entityId, /^Cap:/);
    renderer.pickAt = originalPick;
    section.remove();
  } finally {
    viewer.dispose();
  }
});

test('cap hover and clicks select one section and instance with normal group actions', async () => {
  const { viewer, renderer } = boxViewer();
  try {
    await viewer.show(golf.Part.cuboid(10, 10, 2), 'block');
    const instance = viewer.models[0].find('block') as Instance;
    const a = viewer.addSection({ plane: [0, 0, 1, 0] });
    const b = viewer.addSection({ plane: [0, 1, 0, 0] });
    renderer.pickAt = () => [];
    let hovered: unknown;
    (renderer as any).setHoverCap = (cap: unknown) => {
      hovered = cap;
    };
    (renderer as any).capAt = () => ({
      model: instance.model.name,
      path: instance.path,
      section: 1,
    });
    renderer.send({
      type: 'pointermove',
      id: 1,
      device: 'mouse',
      button: -1,
      buttons: 0,
      x: 200,
      y: 150,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    renderer.tick(1);
    assert.deepEqual(hovered, {
      model: instance.model.name,
      path: instance.path,
      section: 1,
    });
    const click = (shiftKey = false) =>
      renderer.send({
        type: 'click',
        x: 200,
        y: 150,
        clientX: 200,
        clientY: 150,
        shiftKey,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
      });
    click();
    assert.ok(viewer.selection[0] instanceof SectionCap);
    assert.equal((viewer.selection[0] as SectionCap).section, b);
    assert.equal((viewer.selection[0] as SectionCap).instance.path, instance.path);
    assert.equal(viewer.selectionGroupOf(new SectionCap(a, instance)), undefined);
    click(true);
    assert.equal(viewer.selection.length, 0, 'Shift-click toggles the cap off');
    click(true);
    assert.equal(viewer.selection.length, 1, 'Shift-click adds the cap back');
  } finally {
    viewer.dispose();
  }
});

test('plain measure clicks retain the two most recent selected faces', async () => {
  const { viewer, renderer } = boxViewer();
  try {
    await viewer.show(golf.Part.cuboid(10, 10, 2), 'block');
    const instance = viewer.models[0].find('block') as Instance;
    const ids = instance.faceIds.slice(0, 3);
    renderer.pickAt = (_state, clientX) => [
      {
        model: instance.model.name,
        instance: instance.path,
        kind: 'face',
        id: ids[Math.round(clientX / 10) - 1] ?? ids[0],
        point: [0, 0, 0],
        depth: 0,
      },
    ];
    viewer.measureTool.on = true;
    const click = (x: number, shiftKey = false) =>
      renderer.send({
        type: 'click',
        id: 1,
        device: 'mouse',
        x,
        y: 150,
        clientX: x,
        clientY: 150,
        button: 0,
        buttons: 0,
        shiftKey,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
      });
    const selected = () => viewer.selection.flatMap((item) => (item as { ids: string[] }).ids);
    click(10);
    assert.deepEqual(selected(), [ids[0]]);
    click(20);
    assert.deepEqual(selected(), [ids[0], ids[1]]);
    click(30);
    assert.deepEqual(selected(), [ids[1], ids[2]]);
    click(30);
    assert.deepEqual(selected(), [ids[2]], 'a selected face retains normal replacement behaviour');
    click(20);
    assert.deepEqual(selected(), [ids[2], ids[1]]);
    click(20, true);
    assert.deepEqual(selected(), [ids[2]], 'Shift-click retains toggle behaviour');
  } finally {
    viewer.dispose();
  }
});

test('measure refreshes selected geometry and placement even with unchanged selection IDs', async () => {
  const { viewer, renderer } = boxViewer();
  try {
    await viewer.show(golf.Part.cuboid(10, 10, 2), 'block');
    const instance = viewer.models[0].find('block') as Instance;
    viewer.select(instance.faces(instance.faceIds[0]));
    viewer.measureTool.on = true;
    const before = renderer.of('setMeasureSelection').length;
    await viewer.show(golf.Part.cuboid(10, 10, 3), 'block');
    const changes = renderer.of('setMeasureSelection').slice(before);
    assert.ok(
      changes.some(([, force]) => force === true),
      'body edit invalidates inspection',
    );
    assert.equal(viewer.selection.length, 1);
    const placedBefore = renderer.of('setMeasureSelection').length;
    await viewer.show(golf.Part.cuboid(10, 10, 3), 'block', {
      at: [golf.Location.translation(0, 0, 5)],
    });
    assert.ok(
      renderer.of('setMeasureSelection').length > placedBefore,
      'tree placement refreshes inspection',
    );
  } finally {
    viewer.dispose();
  }
});

test('measure mode uses the same box selection and highlight as select mode', async () => {
  const { viewer, renderer, drag } = boxViewer();
  try {
    await viewer.show(golf.Part.cuboid(10, 10, 2), 'block');
    viewer.camera.setView('top');
    viewer.camera.fit();
    viewer.measureTool.on = true;
    drag();
    assert.ok(viewer.selection.length > 0);
    const ids = () => viewer.selection.map((item) => ('ids' in item ? item.ids : []));
    const selected = ids();
    viewer.measureTool.on = false;
    assert.deepEqual(ids(), selected);
    await new Promise<void>((resolve) => queueMicrotask(resolve));
    const rows = renderer.of('setStyles').at(-1)?.[2] as Array<{
      faces: Array<{ style: { color: string } }>;
    }>;
    assert.ok(
      rows.some((row) => row.faces.some((face) => face.style.color === groupHex('orange'))),
    );
  } finally {
    viewer.dispose();
  }
});

test('box previews visible faces in the current group and clears on exit', async () => {
  const { viewer, renderer } = boxViewer();
  try {
    await viewer.show(golf.Part.cuboid(10, 10, 2), 'block');
    viewer.camera.setView('top');
    viewer.camera.fit();
    const pointer = (
      type: 'pointerdown' | 'pointermove' | 'pointerup' | 'pointercancel',
      x: number,
      y: number,
      shiftKey = false,
    ) =>
      renderer.send({
        type,
        id: 1,
        device: 'mouse',
        x,
        y,
        button: 0,
        buttons: type === 'pointerup' || type === 'pointercancel' ? 0 : 1,
        shiftKey,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
      });
    const box = { left: 1, top: 1, right: 399, bottom: 299 };
    const camera = renderer.camera;
    assert.ok(camera);
    const expected = renderer.visibleFaces(camera, box, renderer.facesInBox(camera, box));
    assert.ok(expected.length);
    pointer('pointerdown', 1, 1);
    pointer('pointermove', 399, 299);
    pointer('pointermove', 398, 298);
    assert.equal(renderer.of('setBoxPreview').length, 0, 'no GPU read before a frame');
    pointer('pointermove', 399, 299);
    renderer.tick(0);
    assert.deepEqual(renderer.of('setBoxPreview').at(-1), [expected, groupHex('orange')]);
    viewer.selectionGroup = 'green';
    renderer.tick(1);
    assert.deepEqual(renderer.of('setBoxPreview').at(-1), [expected, groupHex('green')]);
    pointer('pointerup', 399, 299);
    assert.deepEqual(renderer.of('setBoxPreview').at(-1), [null, groupHex('green')]);
    pointer('pointerdown', 1, 1, true);
    pointer('pointermove', 399, 299, true);
    renderer.tick(2);
    assert.deepEqual(
      renderer.of('setBoxPreview').at(-1),
      [[], groupHex('green')],
      'Shift omits already selected faces',
    );
    renderer.send(keyInput('keydown', 'Escape'));
    assert.deepEqual(renderer.of('setBoxPreview').at(-1), [null, groupHex('green')]);
    pointer('pointerdown', 1, 1);
    pointer('pointermove', 399, 299);
    pointer('pointercancel', 399, 299);
    renderer.tick(3);
    assert.deepEqual(renderer.of('setBoxPreview').at(-1), [null, groupHex('green')]);
    pointer('pointerdown', 1, 1);
    pointer('pointermove', 399, 299);
    renderer.send({ type: 'blur' });
    renderer.tick(4);
    assert.deepEqual(renderer.of('setBoxPreview').at(-1), [null, groupHex('green')]);
    pointer('pointerdown', 1, 1);
    pointer('pointermove', 399, 299);
    renderer.tick(5);
    viewer.referenceTool.on = true;
    assert.deepEqual(renderer.of('setBoxPreview').at(-1), [null, groupHex('green')]);
    viewer.referenceTool.on = false;
    pointer('pointerdown', 1, 1);
    pointer('pointermove', 399, 299);
    renderer.tick(6);
    viewer.dispose();
    assert.deepEqual(renderer.of('setBoxPreview').at(-1), [null, groupHex('green')]);
  } finally {
    viewer.dispose();
  }
});

test('pointercancel and blur discard an active box and keep the selection', async () => {
  const { viewer, renderer } = boxViewer();
  try {
    await viewer.show(golf.Part.cuboid(10, 10, 2), 'block');
    const block = viewer.shown.find('block') as Instance;
    assert.ok(block);
    viewer.select(block.faces(block.faceIds[0]));
    const faceIds = () => viewer.selection.map((item) => ('ids' in item ? item.ids : []));
    const selected = faceIds();
    const pointer = (type: 'pointerdown' | 'pointermove' | 'pointercancel', x: number, y: number) =>
      renderer.send({
        type,
        id: 1,
        device: 'mouse',
        x,
        y,
        button: 0,
        buttons: type === 'pointercancel' ? 0 : 1,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
      });
    for (const cancel of ['pointercancel', 'blur'] as const) {
      pointer('pointerdown', 1, 1);
      pointer('pointermove', 399, 299);
      assert.deepEqual(renderer.of('setSelectionBox').at(-1), [
        { left: 1, top: 1, right: 399, bottom: 299 },
      ]);
      renderer.tick(0);
      assert.ok(renderer.of('setBoxPreview').at(-1)?.[0] !== null);
      if (cancel === 'blur') renderer.send({ type: 'blur' });
      else pointer(cancel, 399, 299);
      assert.deepEqual(renderer.of('setSelectionBox').at(-1), [null]);
      assert.deepEqual(renderer.of('setBoxPreview').at(-1), [null, groupHex('orange')]);
      renderer.tick(1);
      assert.equal(renderer.of('setBoxPreview').at(-1)?.[0], null);
      assert.deepEqual(faceIds(), selected);
    }
  } finally {
    viewer.dispose();
  }
});

test('box skips a face hidden behind another', async () => {
  const { viewer, renderer, drag } = boxViewer();
  await viewer.show(golf.Part.cuboid(10, 10, 2), 'far');
  await viewer.show(golf.Part.cuboid(10, 10, 2), 'near', {
    at: [golf.Location.translation(0, 0, 5)],
  });
  viewer.camera.setView('top');
  viewer.camera.fit();
  const camera = renderer.camera;
  assert.ok(camera);
  const front = renderer.pickAt(camera, 200, 150).find((h) => h.kind === 'face');
  assert.ok(front);
  const bounds = { left: 1, top: 1, right: 399, bottom: 299 };
  const candidates = renderer.facesInBox(camera, bounds);
  const visible = renderer.visibleFaces(camera, bounds, candidates);
  const far = candidates.find((f) => f.instance !== front.instance && f.id === front.id);
  assert.ok(far, 'a second front face lies behind the near box');
  assert.ok(visible.some((f) => f.instance === front.instance && f.id === front.id));
  assert.ok(!visible.some((f) => f.instance === far.instance && f.id === far.id));
  drag();
  const selected = viewer.selection.flatMap((s) => {
    const pick = s as { instance: { path: string }; ids: string[] };
    return pick.ids.map((id) => [pick.instance.path, id]);
  });
  assert.deepEqual(selected, [[front.instance, front.id]], 'only the near face is selected');
  viewer.dispose();
});

test('x-ray box previews and selects hidden faces without a visibility pass', async () => {
  const { viewer, renderer, drag } = boxViewer(true);
  try {
    assert.equal(viewer.xraySelect, true, 'constructor option');
    await viewer.show(golf.Part.cuboid(10, 10, 2), 'far');
    await viewer.show(golf.Part.cuboid(10, 10, 2), 'near', {
      at: [golf.Location.translation(0, 0, 5)],
    });
    viewer.camera.setView('top');
    viewer.camera.fit();
    const camera = renderer.camera;
    assert.ok(camera);
    const box = { left: 1, top: 1, right: 399, bottom: 299 };
    const candidates = renderer.facesInBox(camera, box);
    const visible = renderer.visibleFaces(camera, box, candidates);
    assert.ok(candidates.length > visible.length, 'the far box has faces behind the near box');
    let calls = 0;
    renderer.visibleFaces = () => {
      calls++;
      return [];
    };
    renderer.send({
      type: 'pointerdown',
      id: 1,
      device: 'mouse',
      x: 1,
      y: 1,
      button: 0,
      buttons: 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    renderer.send({
      type: 'pointermove',
      id: 1,
      device: 'mouse',
      x: 399,
      y: 299,
      button: 0,
      buttons: 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    renderer.tick(0);
    assert.deepEqual(renderer.of('setBoxPreview').at(-1), [candidates, groupHex('orange')]);
    viewer.set({ xraySelect: false });
    renderer.tick(1);
    assert.deepEqual(renderer.of('setBoxPreview').at(-1), [[], groupHex('orange')]);
    assert.equal(calls, 1, 'turning x-ray off updates the drag preview');
    viewer.xraySelect = true;
    renderer.tick(2);
    assert.deepEqual(renderer.of('setBoxPreview').at(-1), [candidates, groupHex('orange')]);
    renderer.send({
      type: 'pointerup',
      id: 1,
      device: 'mouse',
      x: 399,
      y: 299,
      button: 0,
      buttons: 0,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    assert.equal(calls, 1, 'x-ray release skips the visibility pass');
    const selected = viewer.selection.flatMap((s) => {
      const pick = s as { instance: { path: string }; ids: string[] };
      return pick.ids.map((id) => `${pick.instance.path}:${id}`);
    });
    assert.deepEqual(selected.sort(), candidates.map((f) => `${f.instance}:${f.id}`).sort());
    drag();
    assert.equal(calls, 1);
  } finally {
    viewer.dispose();
  }
});

test('contained and inclusive boxes combine with x-ray', async () => {
  const { viewer, renderer } = boxViewer();
  try {
    await viewer.show(golf.Part.cuboid(20, 20, 2), 'far');
    await viewer.show(golf.Part.cuboid(20, 20, 2), 'near', {
      at: [golf.Location.translation(0, 0, 5)],
    });
    viewer.camera.setView('top');
    viewer.camera.fit();
    const state = renderer.camera;
    assert.ok(state);
    const box = { left: 160, top: 110, right: 240, bottom: 190 };
    const contained = renderer.facesInBox(state, box);
    const touching = renderer.facesTouchingBox(state, box);
    assert.equal(contained.length, 0, 'the box crosses the large faces without enclosing them');
    assert.ok(touching.length > 0, 'triangle overlap finds the crossing faces');
    const visible = renderer.visibleFaces(state, box, touching);
    assert.ok(visible.length > 0 && touching.length > visible.length);
    const pointer = (type: 'pointerdown' | 'pointermove' | 'pointerup') =>
      renderer.send({
        type,
        id: 1,
        device: 'mouse',
        x: type === 'pointerdown' ? 160 : 240,
        y: type === 'pointerdown' ? 110 : 190,
        button: 0,
        buttons: type === 'pointerup' ? 0 : 1,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
      });
    for (const [inclusiveSelect, xraySelect, expected] of [
      [false, false, []],
      [false, true, []],
      [true, false, visible],
      [true, true, touching],
    ] as const) {
      viewer.set({ inclusiveSelect, xraySelect });
      pointer('pointerdown');
      pointer('pointermove');
      renderer.tick(0);
      assert.deepEqual(renderer.of('setBoxPreview').at(-1)?.[0], expected);
      pointer('pointerup');
      const selected = viewer.selection.flatMap((s) => {
        const item = s as { instance: { path: string }; ids: string[] };
        return item.ids.map((id) => `${item.instance.path}:${id}`);
      });
      assert.deepEqual(selected.sort(), expected.map((f) => `${f.instance}:${f.id}`).sort());
    }
  } finally {
    viewer.dispose();
  }
});

test('remapped box holds replace the old Alt and Ctrl keys during a real box', () => {
  const { viewer, renderer } = boxViewer();
  const pointer = (type: 'pointerdown' | 'pointermove' | 'pointerup') =>
    renderer.send({
      type,
      id: 97,
      device: 'mouse',
      x: type === 'pointerdown' ? 10 : 90,
      y: 10,
      button: 0,
      buttons: type === 'pointerup' ? 0 : 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
  const press = keyboard();
  const key = (name: string, on: boolean) => renderer.send(press(on ? 'keydown' : 'keyup', name));
  try {
    viewer.bindings.set({
      keys: {
        Alt: null,
        Control: null,
        Shift: [
          {
            phase: 'key',
            context: 'boxSelection',
            modifiers: { shift: true, meta: 'ignore' },
            command: { action: 'setMode', mode: 'xraySelect', activation: 'hold' },
          },
        ],
        Meta: [
          {
            phase: 'key',
            context: 'boxSelection',
            modifiers: { meta: true, shift: 'ignore' },
            command: { action: 'setMode', mode: 'inclusiveSelect', activation: 'hold' },
          },
        ],
      },
    });
    pointer('pointerdown');
    pointer('pointermove');
    const modes = () => (viewer as any).modes.boxModes();
    assert.deepEqual(modes(), { xray: false, inclusive: false });
    key('Alt', true);
    key('Control', true);
    assert.deepEqual(modes(), { xray: false, inclusive: false }, 'old holds no longer apply');
    key('Alt', false);
    key('Control', false);
    key('Shift', true);
    assert.deepEqual(modes(), { xray: true, inclusive: false });
    key('Meta', true);
    assert.deepEqual(modes(), { xray: true, inclusive: true });
    key('Shift', false);
    assert.deepEqual(modes(), { xray: false, inclusive: true });
    pointer('pointerup');
    assert.deepEqual(modes(), { xray: false, inclusive: false }, 'holds end with the box');
  } finally {
    viewer.dispose();
  }
});

test('Ctrl and Alt invert box toggles; Meta only does so on macOS', async () => {
  const { viewer, renderer } = boxViewer();
  try {
    await viewer.show(golf.Part.cuboid(20, 20, 2), 'far');
    await viewer.show(golf.Part.cuboid(20, 20, 2), 'near', {
      at: [golf.Location.translation(0, 0, 5)],
    });
    viewer.camera.setView('top');
    viewer.camera.fit();
    const state = renderer.camera;
    assert.ok(state);
    const box = { left: 160, top: 110, right: 240, bottom: 190 };
    const touching = renderer.facesTouchingBox(state, box);
    const visible = renderer.visibleFaces(state, box, touching);
    const pointer = (
      type: 'pointerdown' | 'pointermove' | 'pointerup',
      ctrlKey = false,
      altKey = false,
      metaKey = false,
    ) =>
      renderer.send({
        type,
        id: 1,
        device: 'mouse',
        x: type === 'pointerdown' ? 160 : 240,
        y: type === 'pointerdown' ? 110 : 190,
        button: 0,
        buttons: type === 'pointerup' ? 0 : 1,
        shiftKey: false,
        ctrlKey,
        altKey,
        metaKey,
      });
    const press = keyboard();
    const key = (type: 'keydown' | 'keyup', name: string) => renderer.send(press(type, name));
    const preview = () => renderer.of('setBoxPreview').at(-1)?.[0];
    pointer('pointerdown');
    pointer('pointermove');
    renderer.tick(0);
    assert.deepEqual(preview(), []);
    key('keydown', 'Control');
    renderer.tick(1);
    assert.deepEqual(preview(), visible, 'Ctrl touches visible faces without pointer motion');
    key('keydown', 'Alt');
    renderer.tick(2);
    assert.deepEqual(preview(), touching, 'Alt includes hidden faces without pointer motion');
    key('keyup', 'Alt');
    renderer.tick(3);
    assert.deepEqual(preview(), visible);
    key('keyup', 'Control');
    renderer.tick(4);
    assert.deepEqual(preview(), []);
    key('keydown', 'Meta');
    renderer.tick(5);
    assert.deepEqual(preview(), [], 'Meta alone is not a box hold off macOS');
    key('keyup', 'Meta');
    const platform = Object.getOwnPropertyDescriptor(globalThis.navigator, 'platform');
    try {
      Object.defineProperty(globalThis.navigator, 'platform', {
        configurable: true,
        value: 'MacIntel',
      });
      key('keydown', 'Meta');
      renderer.tick(6);
      assert.deepEqual(preview(), visible, 'macOS Meta acts as Ctrl');
      key('keyup', 'Meta');
    } finally {
      if (platform) Object.defineProperty(globalThis.navigator, 'platform', platform);
      else Reflect.deleteProperty(globalThis.navigator, 'platform');
    }
    viewer.set({ inclusiveSelect: true, xraySelect: true });
    renderer.tick(6);
    assert.deepEqual(preview(), touching);
    key('keydown', 'Control');
    key('keydown', 'Alt');
    renderer.tick(7);
    assert.deepEqual(preview(), [], 'held keys invert both enabled toggles');
    key('keyup', 'Control');
    renderer.tick(8);
    assert.deepEqual(preview(), visible, 'only Alt still inverts x-ray');
    pointer('pointerup', false, true);
    const selected = viewer.selection.flatMap((s) => {
      const item = s as { instance: { path: string }; ids: string[] };
      return item.ids.map((id) => `${item.instance.path}:${id}`);
    });
    assert.deepEqual(
      selected.sort(),
      visible.map((f) => `${f.instance}:${f.id}`).sort(),
      'release uses held Alt',
    );
  } finally {
    viewer.dispose();
  }
});

test('x-ray box leaves out hidden models and faces styled invisible', async () => {
  const { viewer, renderer, drag } = boxViewer(true);
  try {
    const part = golf.Part.cuboid(10, 10, 2);
    await viewer.show(part, 'shown');
    await viewer.show(part, 'hidden', { at: [golf.Location.translation(0, 0, 5)] });
    viewer.camera.setView('top');
    viewer.camera.fit();
    const hidden = viewer.shown.find('hidden') as Instance;
    hidden.hidden = true;
    drag(); // Send the new visibility style before reading candidates directly.
    const shown = viewer.shown.find('shown') as Instance;
    const camera = renderer.camera;
    assert.ok(camera);
    const box = { left: 1, top: 1, right: 399, bottom: 299 };
    const candidates = renderer.facesInBox(camera, box);
    assert.ok(candidates.length > 0 && candidates.every((f) => f.instance === shown.path));
    const invisible = candidates[0];
    shown.faces(invisible.id).style({ visible: false });
    const transparent = candidates[1];
    shown.faces(transparent.id).style({ opacity: 0 });
    // Styles are sent before the box read.
    drag();
    const selected = viewer.selection.flatMap((s) => (s as { ids: string[] }).ids);
    assert.ok(!selected.includes(invisible.id));
    assert.ok(!selected.includes(transparent.id));
    assert.equal(selected.length, candidates.length - 2);
    viewer.inclusiveSelect = true;
    drag();
    const inclusive = viewer.selection.flatMap((s) => (s as { ids: string[] }).ids);
    assert.ok(!inclusive.includes(invisible.id));
    assert.ok(!inclusive.includes(transparent.id));
    const touching = renderer.facesTouchingBox(camera, box);
    assert.deepEqual(inclusive.sort(), touching.map((face) => face.id).sort());
    shown.style({ surface: 'wireframe' });
    drag();
    assert.deepEqual(viewer.selection, [], 'a wireframe instance draws no selectable faces');
  } finally {
    viewer.dispose();
  }
});

test('box keeps a face whose centre is hidden but an edge shows', async () => {
  const { viewer, renderer, drag } = boxViewer();
  await viewer.show(golf.Part.cuboid(20, 20, 2), 'large');
  await viewer.show(golf.Part.cuboid(4, 4, 2), 'small', {
    at: [golf.Location.translation(0, 0, 5)],
  });
  viewer.camera.setView('top');
  viewer.camera.fit();
  const camera = renderer.camera;
  assert.ok(camera);
  const candidates = renderer.facesInBox(camera, {
    left: 1,
    top: 1,
    right: 399,
    bottom: 299,
  });
  const hits = renderer.pickAt(camera, 200, 150).filter((h) => h.kind === 'face');
  const [near] = hits;
  assert.ok(near);
  const large = candidates.find((f) => f.instance !== near.instance && f.id === near.id);
  assert.ok(large, 'the same face on the large box is behind the small one at its centre');
  const visible = renderer.visibleFaces(
    camera,
    { left: 1, top: 1, right: 399, bottom: 299 },
    candidates,
  );
  assert.ok(
    visible.some((f) => f.instance === large.instance && f.id === large.id),
    'the visible edge of the large face is selected',
  );
  drag();
  const selected = viewer.selection
    .flatMap((s) => {
      const pick = s as { instance: { path: string }; ids: string[] };
      return pick.ids.map((id) => [pick.instance.path, id]);
    })
    .sort((a, b) => a[0].localeCompare(b[0]));
  assert.deepEqual(
    selected,
    [
      [large.instance, large.id],
      [near.instance, near.id],
    ].sort((a, b) => a[0].localeCompare(b[0])),
    'both the near and exposed far face are selected',
  );
  viewer.dispose();
});

test('box ignores faces a section cuts away', async () => {
  const { viewer, renderer, drag } = boxViewer();
  const part = golf.Part.cuboid(10, 10, 10);
  await viewer.show(part, 'part');
  viewer.camera.setView('top');
  viewer.camera.fit();
  const camera = renderer.camera;
  assert.ok(camera);
  const box = { left: 1, top: 1, right: 399, bottom: 299 };
  const before = renderer
    .visibleFaces(camera, box, renderer.facesInBox(camera, box))
    .map((face) => face.id);
  const cut = part
    .faces()
    .to_array()
    .find((face) => face.centre(part)[2] > 4)
    ?.debug_record_key()
    .text();
  const retained = part
    .faces()
    .to_array()
    .find((face) => face.centre(part)[2] < -4)
    ?.debug_record_key()
    .text();
  assert.ok(cut && retained);
  assert.deepEqual(before, [cut], 'only the cut-away face is visible before the section');
  viewer.setSection([0, 0, -1, 0]);
  viewer.xraySelect = true;
  const candidates = renderer.facesInBox(camera, box).map((face) => face.id);
  drag();
  const selected = viewer.selection.flatMap((s) => (s as { ids?: string[] }).ids ?? []);
  viewer.inclusiveSelect = true;
  drag();
  const inclusive = viewer.selection.flatMap((s) => (s as { ids?: string[] }).ids ?? []);
  for (const ids of [candidates, selected, inclusive]) {
    assert.ok(!ids.includes(cut), 'the cut-away face is absent');
    assert.ok(ids.includes(retained), 'the retained face is present');
  }
  viewer.dispose();
});
function need<T>(value: T | undefined): T {
  if (value === undefined) throw Error('Missing test handler');
  return value;
}
function element() {
  const listeners = new Map<string, () => void>();
  return {
    hidden: false,
    textContent: '',
    addEventListener(name: string, fn: () => void) {
      listeners.set(name, fn);
    },
    removeEventListener(name: string) {
      listeners.delete(name);
    },
    click() {
      listeners.get('click')?.();
    },
  };
}
function setup() {
  const handlers = new Map<string, Set<(event?: unknown) => void>>();
  const model = { name: 'version-7', tokenValue: {}, children: [] as any[] };
  const hints: any[] = [];
  const claims = new Set<() => boolean>();
  const viewer = {
    get copyClaimCount() {
      return claims.size;
    },
    onAction(_name: string, handler: () => boolean) {
      claims.add(handler);
      return () => {
        claims.delete(handler);
      };
    },
    dispatchCopy(event: any) {
      if (event.key !== 'c' || !event.ctrlKey || event.altKey || event.metaKey || event.repeat)
        return false;
      for (const claim of claims) if (claim()) return true;
      return false;
    },
    addHint(options: any) {
      const hint = {
        ...options,
        remove() {
          hints.splice(hints.indexOf(hint), 1);
        },
        set(next: any) {
          Object.assign(hint, next);
        },
      };
      hints.push(hint);
      return hint;
    },
    selection: [] as any[],
    selectionGroups: [] as { colour: string; selection: any[] }[],
    models: [model] as any[],
    _references: [] as any[],
    get references() {
      return this._references;
    },
    set references(items: any[]) {
      this._references = items.map((item) =>
        item.model
          ? item
          : {
              ...item,
              model: item.options.model
                ? this.models.find((owner) => owner.name === item.options.model)
                : model,
            },
      );
    },
    on(name: string, fn: (event?: unknown) => void) {
      if (!handlers.has(name)) handlers.set(name, new Set());
      need(handlers.get(name)).add(fn);
      return () => need(handlers.get(name)).delete(fn);
    },
    select(...picks: any[]) {
      this.selection = picks;
      this.selectionGroups = [{ colour: 'orange', selection: picks }];
      for (const fn of handlers.get('selectionchange') ?? []) fn();
    },
    emit(name: string, event?: any) {
      for (const fn of handlers.get(name) ?? []) fn(event);
    },
  };
  const listeners = new Set<(feed: any, change: any) => void>();
  const feed = {
    state: { generation: 'g7' },
    subscribe(fn: (feed: any, change: any) => void) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    notify(type = 'generation') {
      for (const fn of listeners) fn(this, { type });
    },
  };
  const presenter: { version: number; model: any } = { version: 7, model };
  const instance = (part: string, name = part, inModel = model) => ({
    name,
    part: { name: part },
    model: inModel,
    faces() {},
    traverse(fn: (n: any) => void) {
      fn(this);
    },
  });
  return { viewer, feed, presenter, model, instance, status: element(), hints };
}

function artifact(owner = true, available = 'available_if_opened') {
  const presence: any[] = [],
    writes: any[] = [],
    sends: any[] = [];
  let fail = false,
    failPresence = false;
  const db = {
    doc(path: string) {
      assert.equal(path, 'golf_context/selection');
      return {
        async set(data: any) {
          writes.push(['set', data]);
          if (fail) throw Error('denied');
        },
        async delete() {
          writes.push(['delete']);
        },
      };
    },
  };
  const room = {
    async presence(data: any) {
      presence.push(data);
      if (failPresence) throw Error('room unavailable');
    },
    async canSendToClaudeSession() {
      return available;
    },
    async sendToClaudeSession(data: any) {
      sends.push(data);
    },
  };
  (globalThis as any).claude = {
    async use(name: string) {
      return {
        room,
        db,
        user: {
          async isOwner() {
            return owner;
          },
        },
      }[name as 'room' | 'db' | 'user'];
    },
  };
  return {
    presence,
    writes,
    sends,
    setFail(v: boolean) {
      fail = v;
    },
    failPresence(v: boolean) {
      failPresence = v;
    },
  };
}

async function scope(fn: (s: ReturnType<typeof setup>) => Promise<void>) {
  const s = setup();
  try {
    await fn(s);
  } finally {
    for (const share of activeShares) share.dispose();
    activeShares.clear();
    delete (globalThis as any).claude;
  }
}

test('a live reference handle records and copies plain format 6', async () => {
  const { viewer } = boxViewer();
  try {
    const model = await viewer.show(golf.Part.cuboid(10, 10, 10), 'plate');
    const instance = model.find('plate') as Instance;
    const face = instance.faceIds[0];
    const handle = viewer.addReference({
      kind: 'point',
      model,
      group: 'green',
      at: [1, 2, 3],
      on: { path: instance.path, id: face },
    });
    const value = record(
      viewer,
      { host: 'artifact', state: { generation: 'g7' } },
      { model, version: 7 },
    );
    assert.ok(value);
    assert.deepEqual(value.groups[0].references, [
      {
        kind: 'point',
        name: handle.name,
        at: [1, 2, 3],
        on: { part: 'plate', id: face, instance: instance.path },
      },
    ]);
    assert.equal(value.groups[0].colour, 'green');
    assert.equal(readSelection(value).format, 6);
    assert.match(copyLine(value), /green: point \(1,2,3\)/);
  } finally {
    viewer.dispose();
  }
});

test('reference handles use current owners, faces and plain format-6 vectors', () => {
  const s = setup();
  const owner = { ...s.model, tokenValue: {} };
  const other = { name: owner.name, tokenValue: {} };
  const part = {
    ...s.instance('plate', 'plate', owner),
    path: '/plate',
    faceIds: ['Face(12v4)'],
    visible: true,
  };
  (owner as any).traverse = (fn: (item: any) => void) => fn(part);
  (s.viewer as any).models = [owner];
  (s.presenter as any).identify = (model: any) =>
    model.tokenValue === owner.tokenValue
      ? { artifact: 'plate', fingerprint: 'current' }
      : undefined;
  (s.presenter as any).current = () => 'current';
  const point = {
    options: {
      kind: 'point',
      group: 'orange',
      model: owner.name,
      name: 'point',
      at: Object.assign([1, 2, 3], { onChange() {} }),
      on: { path: '/plate', id: 'Face(12v4)' },
    },
    model: owner,
  };
  s.viewer.references = [
    point,
    { ...point, model: other },
    { ...point, options: { ...point.options, on: { instance: '/plate', id: 'Face(12v4)' } } },
  ];
  const value = record(s.viewer, s.feed, s.presenter);
  assert.equal(value?.unsupported, 2);
  assert.deepEqual(value?.groups[0].references, [
    {
      artifact: 'plate',
      fingerprint: 'current',
      occurrence: '/plate',
      kind: 'point',
      name: 'point',
      at: [1, 2, 3],
      on: { part: 'plate', id: 'Face(12v4)', instance: '/plate' },
    },
  ]);
  assert.equal(readSelection(value).format, 6);
  assert.match(copyLine(value), /orange: point \(1,2,3\)/);
  part.visible = false;
  assert.equal(record(s.viewer, s.feed, s.presenter)?.unsupported, 3);
  part.visible = true;
  part.faceIds = ['Face(1v1)'];
  assert.equal(record(s.viewer, s.feed, s.presenter)?.unsupported, 3);
});

test('a line is omitted when an attached endpoint is hidden', () => {
  const s = setup();
  const part = { ...s.instance('plate'), path: '/plate', faceIds: ['Face(1v1)'], visible: false };
  (s.model as any).traverse = (fn: (item: any) => void) => fn(part);
  s.viewer.references = [
    {
      options: {
        kind: 'point',
        name: 'start',
        model: s.model.name,
        group: 'orange',
        at: [1, 2, 3],
        on: { path: '/plate', id: 'Face(1v1)' },
      },
    },
    {
      options: { kind: 'point', name: 'end', model: s.model.name, group: 'orange', at: [4, 5, 6] },
    },
    {
      options: {
        kind: 'line',
        name: 'between',
        model: s.model.name,
        group: 'orange',
        from: 'start',
        to: 'end',
      },
    },
  ];
  const value = record(s.viewer, s.feed, s.presenter);
  assert.equal(value?.unsupported, 2);
  assert.deepEqual(
    value?.groups[0].references.map((ref: any) => ref.name),
    ['end'],
  );
});

test('visibility changes publish and disposal stops the subscription', async () =>
  scope(async (s) => {
    const { presence } = artifact();
    const owner = { ...s.model, tokenValue: {} };
    (s.viewer as any).models = [owner];
    (s.presenter as any).identify = (model: any) =>
      model.tokenValue === owner.tokenValue
        ? { artifact: 'plate', fingerprint: 'current' }
        : undefined;
    s.viewer.references = [
      {
        model: owner,
        options: {
          kind: 'point',
          group: 'orange',
          name: 'point',
          model: owner.name,
          at: [1, 2, 3],
        },
      },
    ];
    const ui = shareSelection(s);
    s.viewer.emit('referencechange');
    await until(
      () => presence.at(-1)?.golf_selection?.groups?.[0]?.references?.length === 1,
      'reference publication',
    );
    (owner as any).hidden = true;
    s.viewer.emit('modelvisibilitychange', { model: owner, paths: [''], revision: 1 });
    await until(
      () => presence.at(-1)?.golf_selection?.unsupported === 1,
      'hidden reference removal',
    );
    assert.equal(presence.at(-1).golf_selection.groups.length, 0);
    (owner as any).hidden = false;
    s.viewer.emit('modelvisibilitychange', { model: owner, paths: [''], revision: 2 });
    await until(
      () => presence.at(-1)?.golf_selection?.groups?.[0]?.references?.length === 1,
      'visible reference publication',
    );
    ui.dispose();
    const before = presence.length;
    (owner as any).hidden = true;
    s.viewer.emit('modelvisibilitychange', { model: owner, paths: [''], revision: 3 });
    await wait();
    assert.equal(presence.length, before);
  }));

test('record groups faces and references by colour; references carry model-space coordinates', () => {
  const s = setup();
  const part = s.instance('plate');
  s.viewer.selectionGroups = [
    { colour: 'orange', selection: [{ instance: part, ids: ['Face(12v4)'] }] },
    { colour: 'blue', selection: [] },
  ];
  s.viewer.references = [
    {
      kind: 'point',
      colour: 'orange',
      name: 'orange point 1',
      at: [1, 2, 3],
      model: 'version-7',
      snap: 'edge',
    },
    {
      kind: 'plane',
      colour: 'blue',
      name: 'blue plane 1',
      model: 'version-7',
      origin: [0, 0, 12],
      normal: [0, 0, 1],
    },
  ].map((options) => ({ options: { ...options, group: options.colour } }));
  const value = record(s.viewer, s.feed, s.presenter, ARTIFACT_LIMITS);
  assert.equal(value?.format, 6);
  assert.deepEqual(
    value?.groups.map((group: any) => group.colour),
    ['orange', 'blue'],
  );
  assert.deepEqual(value?.groups[0].references[0], {
    kind: 'point',
    name: 'orange point 1',
    at: [1, 2, 3],
    snap: 'edge',
  });
  assert.deepEqual(value?.groups[1].references[0].origin, [0, 0, 12]);
});

test('sections alone report user first, including off, and only presenter-owned current planes', async () => {
  const { viewer } = boxViewer();
  const presenter = createPresenter(viewer, { model: async () => assert.fail('unexpected load') });
  try {
    viewer.addSection({ name: 'page', plane: [0, 0, 1, 0] });
    const model = await viewer.show(golf.Part.cuboid(10, 10, 10), 'plate');
    const rendered = applyRender(viewer, model, { section: [[0, 1, 0, 0]] });
    const user = viewer.addSection({ name: 'user', plane: [0, 0, 1, 2] });
    await presenter.present({ sections: [{ name: 'cut', plane: [1, 0, 0, 3] }] }, null);
    presenter.sections[0].set({ plane: [0, 1, 0, 4] });
    user.remove();
    const value = record(viewer, { host: 'artifact', state: { generation: 'g7' } }, presenter);
    assert.ok(value);
    assert.deepEqual(value.groups, []);
    assert.deepEqual(value.sections, [
      { name: 'user', plane: [0, 0, 1, 2], by: 'user', on: false },
      { name: 'cut', plane: [0, 1, 0, 4], by: 'agent', on: true },
    ]);
    assert.equal(readSelection(value), value);
    assert.match(copyLine(value), /Section "user" \(user, off\): \[0,0,1,2\]/);
    const attachment = selectionAttachment(value, 'sections');
    assert.ok(attachment);
    assert.match(attachment.selection, /Section "cut" \(agent, on\): \[0,1,0,4\]/);
    rendered.clear();
  } finally {
    presenter.dispose();
    viewer.dispose();
  }
});

test('section names, ownership, exact fields and serialized unit normals are checked', () => {
  const s = setup();
  const section = { name: 'user', plane: [0, 0, 1, 2], by: 'user', on: false };
  (s.viewer as any).userSectionState = { plane: section.plane, on: false };
  const value = record(s.viewer, s.feed, s.presenter);
  assert.ok(value);
  for (const entry of [
    { ...section, extra: true },
    { ...section, name: '' },
    { ...section, name: '__reserved' },
    { ...section, name: 'é'.repeat(33) },
    { ...section, by: 'agent' },
    { ...section, name: 'cut', by: 'agent' },
    { ...section, on: 0 },
    { ...section, plane: [0, 0, 2, 0] },
    { ...section, plane: [0, 0, 1, Infinity] },
    { ...section, plane: [0, 0, Math.sqrt(1 + 2e-12), 0] },
  ])
    assert.throws(
      () => readSelection({ ...value, sections: [entry] }),
      /selection requires a valid format 6 record or null/,
    );
  for (const patch of [
    { extra: true },
    { generation: '' },
    { version: -1 },
    { groups: [{ colour: 'orange', entities: {}, references: [] }] },
  ])
    assert.throws(
      () => readSelection({ ...value, ...patch }),
      /selection requires a valid format 6 record or null/,
    );
  for (const sections of [undefined, [section, section], Array(9).fill(section)])
    assert.throws(
      () => readSelection({ ...value, sections }),
      /selection requires a valid format 6 record or null/,
    );
  assert.equal(
    readSelection({ ...value, sections: [{ ...section, plane: [0, 0, Math.sqrt(1 + 5e-13), 0] }] })
      .format,
    6,
  );
  (s.presenter as any).sections = [
    { name: 'é'.repeat(32), plane: [1, 0, 0, 1] },
    { name: 'é'.repeat(33), plane: [1, 0, 0, 1] },
    { name: 'é'.repeat(32), plane: [1, 0, 0, 2] },
    { name: 'user', plane: [1, 0, 0, 1] },
    { name: '__internal', plane: [1, 0, 0, 1] },
  ];
  assert.equal(record(s.viewer, s.feed, s.presenter)?.sections.length, 2);
  assert.equal(record(s.viewer, s.feed, s.presenter)?.unsupported, 4);
});

test('sections reserve byte and entry space before faces, references, tree and revisions', () => {
  const s = setup();
  (s.viewer as any).userSectionState = { plane: [0, 0, 1, 2], on: false };
  (s.presenter as any).sections = Array.from({ length: 9 }, (_, i) => ({
    name: `cut-${i}`,
    plane: [1, 0, 0, i],
  }));
  s.viewer.select({
    instance: s.instance('plate'),
    ids: Array.from({ length: 4096 }, (_, i) => `Face(${i}v1)`),
  });
  s.viewer.references = [
    { options: { kind: 'point', name: 'point', group: 'orange', at: [0, 0, 0] } },
  ];
  (s.viewer as any).tree = {
    state: { selected: { model: 'version-7' }, hidden: [{ model: 'version-7' }] },
  };
  (s.presenter as any).identifyTree = () => ({ artifact: 'plate', fingerprint: 'sha' });
  (s.presenter as any).currentTree = () => true;
  (s.presenter as any).revisions = { report: 'history', from: 'a', to: 'a', fraction: 0 };
  for (const limits of [ARTIFACT_LIMITS, OPEN_LIMITS, { entries: 8, bytes: 3072 }]) {
    const value = record(s.viewer, s.feed, s.presenter, limits);
    assert.ok(value);
    assert.equal(value.sections.length, 8);
    assert.equal(value.sections[0].name, 'user');
    assert.ok(new TextEncoder().encode(JSON.stringify(value)).length <= limits.bytes);
    const count =
      value.sections.length +
      Number(value.tree.selected !== null) +
      value.tree.hidden.length +
      Number(value.revisions !== null) +
      value.groups.reduce(
        (n: number, g: any) =>
          n + g.references.length + g.entities.reduce((m: number, f: any) => m + f.ids.length, 0),
        0,
      );
    assert.ok(count <= limits.entries);
    assert.equal(value.omitted, 4110 - count);
    assert.equal(readSelection(value), value);
  }
  assert.equal(record(s.viewer, s.feed, s.presenter, { entries: 0, bytes: 3072 }), null);
  assert.equal(record(s.viewer, s.feed, s.presenter, { entries: 8, bytes: 200 }), null);
});

test('section sharing publishes final changes only, copies off state and clears', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout', 'setInterval', 'Date'], now: 1000 });
  const flush = async () => {
    for (let i = 0; i < 20; i++) await Promise.resolve();
  };
  const requests: any[] = [];
  t.mock.method(globalThis, 'fetch', async (_url: any, init: any) => {
    requests.push(JSON.parse(init.body));
    return { ok: true };
  });
  await scope(async (s) => {
    (s.feed as any).host = 'local';
    (s.feed as any).url = () => 'http://localhost/section-final-event';
    const storage = artifact(true, 'available');
    const ui = shareSelection(s);
    await flush();
    (s.viewer as any).userSectionState = { plane: [0, 0, 1, 2], on: true };
    s.viewer.emit('sectionchange', { final: false });
    t.mock.timers.tick(1000);
    await flush();
    assert.equal(requests.length, 0);
    s.viewer.emit('sectionchange', { final: true });
    await flush();
    assert.equal(requests.length, 1);
    assert.equal(requests[0].value.sections[0].on, true);
    (s.viewer as any).userSectionState.on = false;
    s.viewer.emit('sectionchange', { final: true });
    await flush();
    t.mock.timers.tick(250);
    await flush();
    assert.equal(requests.length, 2);
    assert.equal(requests[1].value.sections[0].on, false);
    assert.equal(s.viewer.dispatchCopy({ key: 'c', ctrlKey: true }), true);
    await flush();
    assert.match(storage.sends.at(-1).selection, /Section "user" \(user, off\)/);
    ui.clear();
    t.mock.timers.tick(250);
    await flush();
    assert.equal(requests.at(-1).value, null);
    assert.equal(storage.presence.at(-1).golf_selection, null);
    ui.dispose();
    s.viewer.emit('sectionchange', { final: true });
    await flush();
    assert.equal(requests.at(-1).value, null);
  });
});

test('sharing observes presenter ownership after add and the moved agent plane before removal', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout', 'setInterval', 'Date'], now: 1000 });
  const flush = async () => {
    for (let i = 0; i < 20; i++) await Promise.resolve();
  };
  const { viewer } = boxViewer();
  const presenter = createPresenter(viewer, { model: async () => assert.fail('unexpected load') });
  try {
    await scope(async (s) => {
      const storage = artifact();
      const ui = shareSelection({ feed: s.feed, viewer, presenter });
      await flush();
      viewer.addSection({ name: 'page', plane: [0, 0, 1, 0] });
      await flush();
      assert.equal(storage.presence.at(-1).golf_selection, null);
      await presenter.present({ sections: [{ name: 'cut', plane: [1, 0, 0, 3] }] }, null);
      await flush();
      assert.deepEqual(storage.presence.at(-1).golf_selection.sections, [
        { name: 'cut', plane: [1, 0, 0, 3], by: 'agent', on: true },
      ]);
      presenter.sections[0].set({ plane: [0, 1, 0, 4] });
      await flush();
      assert.deepEqual(storage.presence.at(-1).golf_selection.sections[0].plane, [0, 1, 0, 4]);
      await presenter.present({}, null);
      await flush();
      assert.equal(storage.presence.at(-1).golf_selection, null);
      ui.dispose();
    });
  } finally {
    presenter.dispose();
    viewer.dispose();
  }
});

test('an existing remembered user section is shared when the component starts', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout', 'setInterval', 'Date'], now: 1000 });
  await scope(async (s) => {
    const storage = artifact();
    (s.viewer as any).userSectionState = { plane: [0, 0, 1, 2], on: false };
    const ui = shareSelection(s);
    for (let i = 0; i < 20; i++) await Promise.resolve();
    assert.equal(storage.presence.at(-1).golf_selection.sections[0].on, false);
    assert.equal(storage.writes.at(-1)[1].golf_selection.sections[0].on, false);
    ui.dispose();
  });
});

test('tree-only target and explicit hide share without face picks or inherited hides', () => {
  const s = setup();
  const tree = {
    selected: { model: 'version-7', path: '/2' },
    hidden: [{ model: 'version-7' }, { model: 'version-7', path: '/frame' }],
  };
  (s.viewer as any).tree = { state: tree };
  (s.presenter as any).identifyTree = () => ({ artifact: 'bracket', fingerprint: 'sha' });
  (s.presenter as any).currentTree = () => true;
  (s.presenter as any).treeLabels = (target: any) =>
    target.path ? { part: 'lid', instance: 'lid_2' } : {};
  const value = record(s.viewer, s.feed, s.presenter, ARTIFACT_LIMITS);
  assert.deepEqual(value?.tree, {
    selected: {
      artifact: 'bracket',
      fingerprint: 'sha',
      model: 'version-7',
      occurrence: '/2',
      part: 'lid',
      instance: 'lid_2',
    },
    hidden: [
      { artifact: 'bracket', fingerprint: 'sha', model: 'version-7' },
      {
        artifact: 'bracket',
        fingerprint: 'sha',
        model: 'version-7',
        occurrence: '/frame',
        part: 'lid',
        instance: 'lid_2',
      },
    ],
  });
  assert.deepEqual(value?.groups, []);
  assert.equal(value?.revisions, null);
  assert.match(copyLine(value), /Tree selection:/);
  assert.match(copyLine(value), /Hidden:/);
  tree.selected = null as any;
  tree.hidden = [];
  assert.equal(record(s.viewer, s.feed, s.presenter), null);
});

test('revision-only commits share on each route, retain last commit during drag and clear on disposal', async () => {
  const original = globalThis.fetch;
  const requests: any[] = [];
  (globalThis as any).fetch = async (_url: string, options: any) => {
    requests.push(JSON.parse(options.body));
    return { ok: true };
  };
  try {
    for (const host of ['artifact', 'local', 'site']) {
      await scope(async (s) => {
        (s.feed as any).host = host;
        (s.feed as any).url = (path: string) => `http://localhost/${path}`;
        (s.feed as any).status = { kind: 'live' };
        const storage = host === 'artifact' ? artifact() : null;
        let committed: any = null;
        (s.presenter as any).revisions = null;
        const ui = shareSelection(s);
        const next = { report: 'history', from: 'accepted', to: 'working', fraction: 0.4 };
        committed = next;
        (s.presenter as any).revisions = committed;
        s.viewer.emit('revisionschange', { committed: false });
        await wait(10);
        assert.equal(requests.length, 0, 'drag does not post');
        // The project component notifies sharing on release, not on intermediate frames.
        ui.refresh();
        await wait(20);
        const value =
          host === 'artifact'
            ? (storage ?? assert.fail('missing artifact store')).presence.at(-1).golf_selection
            : host === 'local'
              ? requests.at(-1).value
              : requests.at(-1);
        assert.deepEqual(value.revisions, next);
        assert.deepEqual(value.groups, []);
        assert.match(copyLine(value), /Revision: history \/ accepted → working · 40%/);
        (s.presenter as any).revisions = {
          report: 'history',
          from: 'working',
          to: 'working',
          fraction: 0,
        };
        s.viewer.emit('selectionchange');
        await wait(300);
        const stop =
          host === 'artifact'
            ? (storage ?? assert.fail('missing artifact store')).presence.at(-1).golf_selection
            : host === 'local'
              ? requests.at(-1).value
              : requests.at(-1);
        assert.equal(stop.revisions.fraction, 0);
        assert.equal(stop.revisions.from, stop.revisions.to);
        ui.dispose();
      });
      requests.length = 0;
    }
  } finally {
    (globalThis as any).fetch = original;
  }
});

test('revision and tree entries share the byte and entry budgets', () => {
  const s = setup();
  (s.presenter as any).revisions = { report: 'history', from: 'a', to: 'b', fraction: 0.5 };
  s.viewer.selectionGroups = [
    {
      colour: 'orange',
      selection: [
        {
          instance: s.instance('plate'),
          ids: Array.from({ length: 4096 }, (_, i) => `Face(${i}v1)`),
        },
      ],
    },
  ];
  const value = record(s.viewer, s.feed, s.presenter, OPEN_LIMITS);
  assert.ok(value);
  assert.equal(value.groups[0].entities[0].ids.length, 4095);
  assert.equal(value.omitted, 1);
  assert.ok(new TextEncoder().encode(JSON.stringify(value)).length <= OPEN_LIMITS.bytes);
  assert.equal(
    record(s.viewer, s.feed, s.presenter, { entries: 1, bytes: 3072 })?.revisions?.report,
    'history',
  );
});

test('tree candidates and revision face sharing count unsupported before the byte check', () => {
  const s = setup();
  (s.presenter as any).identifyTree = () => ({ artifact: 'bracket', fingerprint: 'sha' });
  (s.presenter as any).currentTree = (target: any) => target.model === 'valid';
  const hidden = Array.from({ length: 9 }, (_, i) => ({ model: `invalid-${i}` }));
  (s.viewer as any).tree = { state: { selected: { model: 'valid' }, hidden } };
  const measure = (value: any) => new TextEncoder().encode(JSON.stringify(value)).length;
  (s.presenter as any).treeLabels = () => ({ instance: label });
  let label = '';
  const initial = record(s.viewer, s.feed, s.presenter, ARTIFACT_LIMITS);
  assert.ok(initial?.tree.selected);
  label = 'x'.repeat(ARTIFACT_LIMITS.bytes - measure(initial) - 1);
  const nine = record(s.viewer, s.feed, s.presenter, ARTIFACT_LIMITS);
  assert.equal(nine?.unsupported, 9);
  assert.ok(nine?.tree.selected);
  assert.equal(measure(nine), ARTIFACT_LIMITS.bytes - 1);
  hidden.push({ model: 'invalid-9' });
  const ten = record(s.viewer, s.feed, s.presenter, ARTIFACT_LIMITS);
  assert.equal(ten?.unsupported, 10);
  assert.equal(ten?.tree.selected, null);
  assert.ok(measure(ten) <= ARTIFACT_LIMITS.bytes);

  (s.viewer as any).tree = { state: { selected: null, hidden: [] } };
  (s.presenter as any).revisions = {
    report: 'history',
    from: 'a',
    to: 'b',
    fraction: 0.5,
    faceSharing: 'unsupported',
  };
  const revision = record(s.viewer, s.feed, s.presenter, ARTIFACT_LIMITS);
  assert.equal(revision?.unsupported, 1);
  const revisionLimit = { entries: 256, bytes: measure(revision) };
  assert.ok(record(s.viewer, s.feed, s.presenter, revisionLimit)?.revisions);
  assert.ok(measure(record(s.viewer, s.feed, s.presenter, revisionLimit)) <= revisionLimit.bytes);
});

test('tree events share an artifact record and send a final clear', async () =>
  scope(async (s) => {
    const tree = { selected: null as any, hidden: [] as any[] };
    (s.viewer as any).tree = { state: tree };
    (s.presenter as any).identifyTree = () => ({ artifact: 'bracket', fingerprint: 'sha' });
    (s.presenter as any).currentTree = () => true;
    const { presence } = artifact();
    const ui = shareSelection(s);
    tree.selected = { model: 'version-7' };
    assert.ok(
      record(s.viewer, s.feed, s.presenter)?.tree.selected,
      'tree target is valid before sharing',
    );
    s.viewer.emit('treechange');
    await wait();
    assert.ok(presence.at(-1)?.golf_selection, JSON.stringify(presence));
    assert.deepEqual(presence.at(-1).golf_selection.tree.selected, {
      artifact: 'bracket',
      fingerprint: 'sha',
      model: 'version-7',
    });
    tree.selected = null;
    s.viewer.emit('treechange');
    await wait();
    assert.equal(presence.at(-1).golf_selection, null);
    ui.dispose();
  }));

test('references use the displayed model identity, or the placed-on model identity', () => {
  const s = setup();
  const plate = s.instance('plate');
  (plate as any).path = '/plate';
  (plate as any).faceIds = ['Face(12v4)'];
  (s.viewer as any).models = [s.model];
  s.model.children = [plate];
  (s.model as any).traverse = (fn: (item: any) => void) => fn(plate);
  (s.presenter as any).identify = (model: any) => ({ artifact: model.name, fingerprint: 'built' });
  s.viewer.references = [
    {
      kind: 'point',
      colour: 'orange',
      name: 'orange point 1',
      at: [1, 2, 3],
      model: 'version-7',
      on: { path: '/plate', id: 'Face(12v4)' },
    },
    {
      kind: 'plane',
      colour: 'blue',
      name: 'blue plane 1',
      model: 'version-7',
      origin: [0, 0, 12],
      normal: [0, 0, 1],
    },
  ].map((options) => ({ options: { ...options, group: options.colour } }));
  const value = record(s.viewer, s.feed, s.presenter, ARTIFACT_LIMITS);
  assert.deepEqual(value?.groups[0].references[0], {
    artifact: 'version-7',
    fingerprint: 'built',
    occurrence: '/plate',
    kind: 'point',
    name: 'orange point 1',
    at: [1, 2, 3],
    on: { part: 'plate', id: 'Face(12v4)', instance: '/plate' },
  });
  assert.deepEqual(value?.groups[1].references[0], {
    artifact: 'version-7',
    fingerprint: 'built',
    kind: 'plane',
    name: 'blue plane 1',
    origin: [0, 0, 12],
    normal: [0, 0, 1],
  });
});

test('a plane on the second model does not acquire the first model identity', () => {
  const s = setup();
  const second = { name: 'second', tokenValue: {} };
  (s.viewer as any).models = [s.model, second];
  (s.presenter as any).identify = (model: any) => ({ artifact: model.name, fingerprint: 'built' });
  s.viewer.references = [
    {
      kind: 'plane',
      colour: 'blue',
      name: 'plane',
      model: 'second',
      origin: [1, 2, 3],
      normal: [0, 0, 1],
    },
  ].map((options) => ({ options: { ...options, group: options.colour } }));
  assert.deepEqual(record(s.viewer, s.feed, s.presenter)?.groups[0].references[0], {
    artifact: 'second',
    fingerprint: 'built',
    kind: 'plane',
    name: 'plane',
    origin: [1, 2, 3],
    normal: [0, 0, 1],
  });
});

test('artifact record keeps 256 entries and 3072 bytes; live record caps at 4096 entries', () => {
  const s = setup();
  s.viewer.selectionGroups = [
    {
      colour: 'orange',
      selection: [
        {
          instance: s.instance('plate'),
          ids: Array.from({ length: 5000 }, (_, i) => `Face(${i}v1)`),
        },
      ],
    },
  ];
  const live = record(s.viewer, s.feed, s.presenter, OPEN_LIMITS);
  assert.equal(live?.groups[0].entities[0].ids.length, 4096);
  assert.equal(live?.omitted, 904);
  const artifactValue = record(s.viewer, s.feed, s.presenter, ARTIFACT_LIMITS);
  assert.equal(artifactValue?.groups[0].entities[0].ids.length, 139);
  assert.ok(new TextEncoder().encode(JSON.stringify(artifactValue)).length <= 3072);
});

test('a 64-character fingerprint is stored once and 134 faces fit in an artifact', () => {
  const s = setup();
  const model = s.instance('plate');
  (model as any).path = '/plate';
  (s.presenter as any).identify = () => ({ artifact: 'stand', fingerprint: 'a'.repeat(64) });
  s.viewer.selectionGroups = [
    {
      colour: 'orange',
      selection: [{ instance: model, ids: Array.from({ length: 300 }, (_, i) => `Face(${i}v1)`) }],
    },
  ];
  const value = record(s.viewer, { ...s.feed, host: 'artifact' } as any, s.presenter);
  assert.ok(value);
  assert.deepEqual(value.groups[0].entities[0].artifact, 'stand');
  assert.equal(value.groups[0].entities[0].fingerprint, 'a'.repeat(64));
  assert.equal(value.groups[0].entities[0].ids.length, 134);
  assert.equal(value.omitted, 166);
  assert.ok(new TextEncoder().encode(JSON.stringify(value)).length <= 3072);
  const all = record(s.viewer, s.feed, s.presenter, { entries: 256, bytes: 1048576 });
  assert.ok(all);
  assert.equal(all.groups[0].entities[0].ids.length, 256);
  assert.equal(all.omitted, 44);
});

test('a single saved pick copies the CLI placement and exact inspect argument', () => {
  const s = setup();
  const instance = { ...s.instance('spacer_left', 'spacer_right'), path: '/2' };
  const selection = {
    schema: 'golf.selection.v1',
    model: 'pair',
    fingerprint: 'build',
    definition: 'shared',
    id: 'Face#0',
    occurrence: { root: 'pair', path: ['right'] },
  };
  Object.assign(s.model, {
    owner: { transferSelections: () => ({ record: () => 0, selection: () => selection }) },
    resolveSelection: () => ({ instance }),
  });
  Object.assign(s.presenter, { identify: () => ({ artifact: 'pair', fingerprint: 'build' }) });
  s.viewer.select({ instance, ids: [selection.id] });
  const value = record(s.viewer, s.feed, s.presenter);
  assert.ok(value);
  assert.equal(value.groups[0].entities[0].part, 'spacer_left');
  assert.equal(value.groups[0].entities[0].ids[0].instance, 'spacer_right');
  const [label, argument] = copyLine(value).split('\n');
  assert.equal(label, 'orange: spacer_right');
  assert.deepEqual(JSON.parse(argument), selection);
  assert.ok(copyLine(value).length < JSON.stringify(value).length / 2);
  value.omitted = 1;
  assert.deepEqual(JSON.parse(copyLine(value).split('\n')[1]).golf_selection, value);
});

test('older formats are refused; copyLine writes a line per group', () => {
  for (const format of [1, 2, 3, 4, 5, 7])
    assert.throws(() => readSelection({ format }), /requires format 6; reload the page/);
  for (const value of [
    { format: 6 },
    { format: 6, groups: {}, tree: {} },
    { format: 6, groups: [], tree: [] },
    { format: 6, groups: [], tree: null },
  ])
    assert.throws(() => readSelection(value), /selection requires a valid format 6 record or null/);
  const s = setup();
  s.viewer.selectionGroups = [
    { colour: 'orange', selection: [{ instance: s.instance('plate'), ids: ['Face(1v1)'] }] },
    { colour: 'green', selection: [] },
  ];
  s.viewer.references = [
    { kind: 'point', colour: 'green', name: 'green point 1', at: [1, 2, 3] },
  ].map((options) => ({ options: { ...options, group: options.colour } }));
  const selection = record(s.viewer, s.feed, s.presenter);
  assert.ok(selection);
  const line = copyLine(selection);
  assert.equal(
    line,
    `orange: plate Face(1v1)\ngreen: point (1,2,3)\n${JSON.stringify({ golf_selection: selection })}`,
  );
});

test('a changed artifact fingerprint drops old faces but keeps references', async () =>
  scope(async (s) => {
    const { presence } = artifact();
    const part = s.instance('plate');
    (part as any).path = '/plate';
    (s.presenter as any).identify = () => ({ artifact: 'stand', fingerprint: fingerprint });
    (s.presenter as any).current = () => fingerprint;
    let fingerprint = 'stand-before';
    let notify = () => {};
    notify = () => s.viewer.emit('referencechange');
    const ui = shareSelection(s);
    s.viewer.select({ instance: part, ids: ['Face(1v1)'] });
    await wait();
    assert.equal(presence.at(-1).golf_selection.groups[0].entities[0].fingerprint, 'stand-before');
    fingerprint = 'stand-edited';
    s.viewer.emit('change');
    await wait();
    assert.deepEqual(presence.at(-1), { golf_selection: null });
    s.viewer.references = [{ kind: 'point', colour: 'orange', name: 'point 1', at: [1, 2, 3] }].map(
      (options) => ({ options: { ...options, group: options.colour } }),
    );
    notify();
    await wait();
    assert.deepEqual(presence.at(-1).golf_selection.groups[0].entities, []);
    assert.equal(presence.at(-1).golf_selection.groups[0].references.length, 1);
    ui.dispose();
  }));

test('a generation reset does not republish old tree targets before the new catalog', async () =>
  scope(async (s) => {
    const { presence } = artifact();
    (s.presenter as any).identifyTree = () => ({
      artifact: 'old-part',
      fingerprint: 'old-fingerprint',
    });
    (s.presenter as any).currentTree = () => true;
    (s.presenter as any).catalogGeneration = 'g7';
    (s.viewer as any).tree = { state: { selected: { model: 'version-7' }, hidden: [] } };
    const ui = shareSelection(s);
    s.viewer.emit('treechange');
    await wait();
    assert.equal(presence.at(-1).golf_selection.tree.selected.artifact, 'old-part');
    s.feed.state.generation = 'g8';
    s.feed.notify();
    await wait();
    assert.deepEqual(presence.at(-1), { golf_selection: null });
    s.viewer.emit('treechange');
    await wait();
    assert.deepEqual(presence.at(-1), { golf_selection: null });
    (s.presenter as any).catalogGeneration = 'g8';
    ui.refresh();
    await wait();
    assert.equal(presence.at(-1).golf_selection.generation, 'g8');
    ui.dispose();
  }));

test('project sharing accepts the first catalog after generation changes and invalidates a replaced fingerprint', async () =>
  scope(async (s) => {
    const { presence } = artifact();
    const part = s.instance('plate');
    (part as any).path = '/plate';
    let fingerprint = 'before';
    (s.presenter as any).identify = () => ({ artifact: 'plate', fingerprint });
    (s.presenter as any).current = () => fingerprint;
    const ui = shareSelection(s);
    s.feed.state.generation = 'next';
    s.feed.notify();
    s.viewer.select({ instance: part, ids: ['Face(1v1)'] });
    await wait();
    assert.equal(presence.at(-1).golf_selection.groups[0].entities[0].fingerprint, 'before');
    fingerprint = 'after';
    ui.refresh();
    await wait();
    assert.deepEqual(presence.at(-1), { golf_selection: null });
    ui.dispose();
  }));

test('a colour change cannot restore a face invalidated by its fingerprint', async () =>
  scope(async (s) => {
    const { presence } = artifact();
    const part = s.instance('plate');
    (part as any).path = '/plate';
    let fingerprint = 'before';
    (s.presenter as any).identify = () => ({ artifact: 'plate', fingerprint });
    (s.presenter as any).current = () => fingerprint;
    const ui = shareSelection(s);
    s.viewer.select({ instance: part, ids: ['Face(1v1)'] });
    await wait();
    fingerprint = 'after';
    s.viewer.emit('change');
    s.viewer.selectionGroups = [{ colour: 'orange', selection: s.viewer.selection }];
    s.viewer.emit('selectionchange');
    await wait();
    assert.deepEqual(presence.at(-1), { golf_selection: null });
    (s.viewer as any).selectionGroup = 'orange';
    (s.viewer as any).models = [s.model];
    (s.model as any).traverse = (fn: (item: any) => void) => fn(part);
    s.viewer.emit('pick', { hits: [{ id: 'Face(1v1)', model: 'version-7', instance: '/plate' }] });
    s.viewer.emit('selectionchange');
    await wait();
    assert.equal(presence.at(-1).golf_selection.groups[0].entities[0].fingerprint, 'after');
    ui.dispose();
  }));

test('a fresh Viewer click shares a face after the stale selection was cleared', async () => {
  const { viewer, renderer } = boxViewer();
  try {
    const { presence } = artifact();
    const model = await viewer.show(golf.Part.cuboid(10, 10, 10), 'plate');
    // Page-mode golf parts have no definition name; the shared record needs one.
    (viewer as any).part = (_model: string, name: string) => ({ name });
    const presenter: any = {
      model,
      version: 1,
      identify: () => ({ artifact: 'plate', fingerprint }),
      current: () => fingerprint,
    };
    let fingerprint = 'before';
    const feed = setup().feed;
    const share = shareSelection({ viewer, feed, presenter });
    viewer.camera.setView('top');
    viewer.camera.fit();
    const click = () =>
      renderer.send({ type: 'click', x: 200, y: 150, clientX: 200, clientY: 150 });
    click();
    assert.ok(viewer.selection.length, 'the viewer picked a face');
    await wait();
    assert.equal(presence.at(-1).golf_selection.groups[0].entities[0].fingerprint, 'before');
    fingerprint = 'after';
    viewer.select(null);
    await wait();
    assert.deepEqual(presence.at(-1), { golf_selection: null });
    click();
    await wait();
    assert.equal(presence.at(-1).golf_selection.groups[0].entities[0].fingerprint, 'after');
    share.dispose();
  } finally {
    for (const share of activeShares) share.dispose();
    activeShares.clear();
    delete (globalThis as any).claude;
    viewer.dispose();
  }
});

test('a generation change waits for model presentation before sharing references', async () =>
  scope(async (s) => {
    const { presence } = artifact();
    s.viewer.references = [{ kind: 'point', colour: 'blue', name: 'point', at: [1, 2, 3] }].map(
      (options) => ({ options: { ...options, group: options.colour } }),
    );
    let notify = () => {};
    notify = () => s.viewer.emit('referencechange');
    const ui = shareSelection(s);
    notify();
    await wait();
    s.feed.state.generation = 'g8';
    s.feed.notify();
    await wait();
    assert.deepEqual(presence.at(-1), { golf_selection: null });
    s.presenter.model = { name: 'version-8', children: [] };
    s.presenter.version = 8;
    s.viewer.emit('change');
    await wait();
    assert.equal(presence.at(-1).golf_selection.generation, 'g8');
    ui.dispose();
  }));

test('all omitted entries still report their count', () => {
  const s = setup();
  s.viewer.selectionGroups = [
    { colour: 'orange', selection: [{ instance: s.instance('plate'), ids: ['Face(1v1)'] }] },
  ];
  const value = record(s.viewer, s.feed, s.presenter, { entries: 0, bytes: 3072 });
  assert.deepEqual(value?.groups, []);
  assert.equal(value?.omitted, 1);
});

test('a reference keeps coordinates without guessing the model identity', () => {
  const s = setup();
  (s.presenter as any).identify = (model: any) => ({ artifact: model.name, fingerprint: 'built' });
  s.viewer.selectionGroups = [
    {
      colour: 'orange',
      selection: [
        { instance: s.instance('plate', 'plate', { name: 'missing' } as any), ids: ['Face(1v1)'] },
      ],
    },
  ];
  s.viewer.references = [
    {
      kind: 'plane',
      colour: 'blue',
      name: 'plane',
      model: 'missing',
      origin: [1, 2, 3],
      normal: [0, 0, 1],
    },
  ].map((options) => ({ options: { ...options, group: options.colour } }));
  assert.equal(record(s.viewer, s.feed, s.presenter)?.unsupported, 2);
});

test('a reference with a missing occurrence is omitted', () => {
  const s = setup();
  (s.viewer as any).models = [s.model];
  (s.presenter as any).identify = (model: any) => ({ artifact: model.name, fingerprint: 'built' });
  s.viewer.references = [
    {
      kind: 'point',
      colour: 'orange',
      name: 'point',
      model: 'version-7',
      at: [1, 2, 3],
      on: { path: '/vanished', id: 'Face(12v4)' },
    },
  ].map((options) => ({ options: { ...options, group: options.colour } }));
  const value = record(s.viewer, s.feed, s.presenter);
  assert.equal(value?.unsupported, 1);
  assert.equal(value?.groups.length, 0);
});

test('a record with only references is written; copy shows on the artifact host too', async () =>
  scope(async (s) => {
    const { presence } = artifact();
    (s.feed as any).host = 'artifact';
    s.viewer.references = [
      {
        kind: 'axis',
        colour: 'blue',
        name: 'blue axis 1',
        anchor: [0, 0, 5],
        direction: [0, 0, 1],
      },
    ].map((options) => ({ options: { ...options, group: options.colour } }));
    let notify = () => {};
    notify = () => s.viewer.emit('referencechange');
    const ui = shareSelection(s);
    notify();
    await wait();
    assert.equal(presence.at(-1).golf_selection.groups[0].references[0].name, 'blue axis 1');
    assert.equal(s.hints[0]?.text, 'Copy selection');
    assert.equal(s.hints[0]?.highlight, true);
    ui.dispose();
  }));

test('a new model version omits references from the old owner', async () =>
  scope(async (s) => {
    const { presence } = artifact();
    const part = s.instance('plate');
    let notify = () => {};
    s.viewer.references = [
      { kind: 'point', colour: 'orange', name: 'orange point 1', at: [1, 2, 3] },
    ].map((options) => ({ options: { ...options, group: options.colour } }));
    notify = () => s.viewer.emit('referencechange');
    const ui = shareSelection(s);
    s.viewer.select({ instance: part, ids: ['Face(1v1)'] });
    notify();
    s.presenter.model = { name: 'version-8', children: [] };
    s.presenter.version = 8;
    s.feed.state.generation = 'g8';
    s.feed.notify();
    await wait();
    assert.equal(presence.at(-1).golf_selection.groups.length, 0);
    assert.equal(presence.at(-1).golf_selection.unsupported, 2);
    assert.equal(presence.at(-1).golf_selection.version, 8);
    assert.equal(presence.at(-1).golf_selection.generation, 'g8');
    ui.dispose();
  }));

test('dispose posts a final clear past the rate limit and after an in-flight POST on local and Site', async () => {
  const original = globalThis.fetch;
  try {
    for (const host of ['local', 'site']) {
      const requests: any[] = [];
      let release!: () => void;
      let started!: () => void;
      const blocked = new Promise<void>((resolve) => {
        release = resolve;
      });
      const began = new Promise<void>((resolve) => {
        started = resolve;
      });
      (globalThis as any).fetch = async (url: string, options: any) => {
        requests.push({ url, body: JSON.parse(options.body) });
        if (requests.length === 1) {
          started();
          await blocked;
        }
        return { ok: true };
      };
      await scope(async (s) => {
        (s.feed as any).host = host;
        (s.feed as any).url = (path: string) => `http://localhost/${path}`;
        (s.feed as any).status = { kind: 'live' };
        const ui = shareSelection(s);
        s.viewer.select({ instance: s.instance('plate'), ids: ['Face(1v1)'] });
        await began;
        ui.dispose();
        assert.equal(requests.length, 1, 'the clear waits for the in-flight selection');
        release();
        await wait(20);
        assert.equal(requests.length, 2, 'the clear does not wait for the rate limit');
        assert.equal(
          requests.at(-1).url,
          host === 'local' ? 'http://localhost/event' : '/api/selection',
        );
        assert.deepEqual(
          requests.at(-1).body,
          host === 'local' ? { action: 'selection', value: null } : null,
        );
      });
    }
  } finally {
    (globalThis as any).fetch = original;
  }
});

test('an old viewer cannot delete a newer viewer selection while its DB write is delayed', async () =>
  scope(async (a) => {
    const { writes } = artifact();
    const other = setup();
    const use = (globalThis as any).claude.use;
    let release!: () => void;
    const blocked = new Promise<void>((resolve) => {
      release = resolve;
    });
    (globalThis as any).claude.use = async (name: string) => {
      const result = await use(name);
      if (name !== 'db') return result;
      return {
        doc(path: string) {
          const doc = result.doc(path);
          return {
            ...doc,
            async set(value: any) {
              await doc.set(value);
              if (value.golf_selection.groups[0].entities[0].ids[0].id === 'Face(1v1)')
                await blocked;
            },
          };
        },
      };
    };
    const first = shareSelection(a);
    a.viewer.select({ instance: a.instance('plate'), ids: ['Face(1v1)'] });
    await until(
      () =>
        writes.some(
          ([kind, data]) =>
            kind === 'set' && data.golf_selection.groups[0].entities[0].ids[0].id === 'Face(1v1)',
        ),
      'old DB write starts',
    );
    first.dispose();
    const second = shareSelection(other);
    other.viewer.select({ instance: other.instance('plate'), ids: ['Face(2v1)'] });
    release();
    await until(
      () =>
        writes.some(
          ([kind, data]) =>
            kind === 'set' && data.golf_selection.groups[0].entities[0].ids[0].id === 'Face(2v1)',
        ),
      'new DB write',
    );
    assert.deepEqual(
      writes.at(-1)?.[1]?.golf_selection.groups[0].entities[0].ids[0].id,
      'Face(2v1)',
    );
    assert.equal(
      writes.some(([kind]) => kind === 'delete'),
      false,
    );
    second.dispose();
  }));

test('an old viewer cannot post a null after a newer viewer selection', async () => {
  const original = globalThis.fetch;
  try {
    for (const host of ['local', 'site']) {
      await scope(async (a) => {
        const other = setup();
        const requests: any[] = [];
        let release!: () => void;
        const blocked = new Promise<void>((resolve) => {
          release = resolve;
        });
        (globalThis as any).fetch = async (_url: string, options: any) => {
          const body = JSON.parse(options.body);
          requests.push(body);
          if (requests.length === 1) await blocked;
          return { ok: true };
        };
        for (const s of [a, other]) {
          (s.feed as any).host = host;
          (s.feed as any).status = { kind: 'live' };
          (s.feed as any).url = (path: string) => `http://localhost/${path}`;
        }
        const first = shareSelection(a);
        a.viewer.select({ instance: a.instance('plate'), ids: ['Face(1v1)'] });
        await until(() => requests.length === 1, 'old POST starts');
        first.dispose();
        const second = shareSelection(other);
        other.viewer.select({ instance: other.instance('plate'), ids: ['Face(2v1)'] });
        release();
        await until(() => requests.length === 2, 'new POST');
        assert.equal(
          (host === 'local' ? requests[1].value : requests[1]).groups[0].entities[0].ids[0].id,
          'Face(2v1)',
        );
        assert.equal(
          requests.some((body) => body === null || body.value === null),
          false,
        );
        second.dispose();
      });
    }
  } finally {
    (globalThis as any).fetch = original;
  }
});

test('local posts the latest selection and a clear; Site posts only while live', async () => {
  const original = globalThis.fetch;
  const requests: Array<{ url: string; body: any }> = [];
  (globalThis as any).fetch = async (url: string, options: any) => {
    requests.push({ url, body: JSON.parse(options.body) });
    return { ok: true };
  };
  try {
    await scope(async (s) => {
      (s.feed as any).host = 'local';
      (s.feed as any).url = (path: string) => `http://localhost/${path}`;
      const ui = shareSelection(s);
      s.viewer.select({ instance: s.instance('plate'), ids: ['Face(1v1)'] });
      s.viewer.select({ instance: s.instance('plate'), ids: ['Face(2v1)'] });
      await wait(300);
      assert.equal(requests.at(-1)?.url, 'http://localhost/event');
      assert.equal(requests.at(-1)?.body.value.groups[0].entities[0].ids[0].id, 'Face(2v1)');
      ui.clear();
      await wait(300);
      assert.deepEqual(requests.at(-1)?.body, { action: 'selection', value: null });
      ui.dispose();
    });
    requests.length = 0;
    await scope(async (s) => {
      (s.feed as any).host = 'site';
      (s.feed as any).url = (path: string) => `https://site.example/${path}`;
      (s.feed as any).status = { kind: 'not-live' };
      const ui = shareSelection(s);
      (s.feed as any).status.kind = 'live';
      s.feed.notify('status');
      await wait();
      assert.equal(requests.length, 0, 'an idle tab must not clear another Site selection');
      (s.feed as any).status.kind = 'not-live';
      s.viewer.select({ instance: s.instance('plate'), ids: ['Face(1v1)'] });
      await wait();
      assert.equal(requests.length, 0);
      (s.feed as any).status.kind = 'live';
      s.feed.notify('status');
      await wait();
      assert.equal(requests[0].body.groups[0].entities[0].ids[0].id, 'Face(1v1)');

      s.viewer.select({ instance: s.instance('plate'), ids: ['Face(2v1)'] });
      await until(() => requests.length === 2, 'updated Site selection');
      assert.equal(requests.at(-1)?.url, '/api/selection');
      assert.equal(requests.at(-1)?.body.groups[0].entities[0].ids[0].id, 'Face(2v1)');
      ui.clear();
      await wait(300);
      assert.equal(requests.at(-1)?.body, null);
      ui.dispose();
    });
  } finally {
    (globalThis as any).fetch = original;
  }
});

test('entity ids, definition names, groups, models, occurrences and unsupported sources', async () =>
  scope(async (s) => {
    const a = s.instance('bracket', 'bracket_2');
    const b = s.instance('bracket');
    const pin = s.instance('pin');
    const group = {
      model: s.model,
      traverse(fn: (n: any) => void) {
        fn(a);
        fn(b);
        fn(pin);
      },
    };
    s.model.children = [a, b, pin];
    (s.model as any).traverse = group.traverse;
    const extra = s.instance('extra', 'extra', { name: 'analysis' } as any);
    const playback = s.instance('bracket', 'bracket', { name: 'simulation' } as any);
    const { presence } = artifact();
    const ui = shareSelection(s);
    await wait();
    s.viewer.select(
      { instance: a, ids: ['Face(3v1)', 'Edge(12v1)', 'Vertex(2v1)'] },
      { instance: a, ids: ['Face(3v1)'] },
      group,
      s.model,
      extra,
      playback,
    );
    await wait();
    const record = presence.at(-1).golf_selection;
    assert.equal(record.format, 6);
    assert.equal(record.generation, 'g7');
    assert.equal(record.version, 7);
    assert.equal(typeof record.at, 'number');
    assert.deepEqual(record.groups, [
      {
        colour: 'orange',
        entities: [{ part: 'bracket', ids: [{ instance: 'bracket_2', id: 'Face(3v1)' }] }],
        references: [],
      },
    ]);
    assert.equal(record.unsupported, 6);
    assert.equal(record.omitted, 0);
    ui.dispose();
  }));

test('caps entries and UTF-8 bytes, reports omitted picks', async () =>
  scope(async (s) => {
    const { presence } = artifact();
    (s.feed as any).host = 'artifact';
    const ui = shareSelection(s);
    await wait();
    const part = s.instance('bracket');
    s.viewer.select({ instance: part, ids: Array.from({ length: 90 }, (_, n) => `Face(${n}v1)`) });
    await wait();
    let value = presence.at(-1).golf_selection;
    assert.equal(value.groups[0].entities[0].ids.length, 90);
    assert.equal(value.omitted, 0);
    s.viewer.select({
      instance: part,
      ids: Array.from({ length: 40 }, (_, n) => `Face(${n}${'é'.repeat(90)}v1)`),
    });
    await wait();
    value = presence.at(-1).golf_selection;
    assert.ok(value.omitted > 0);
    assert.ok(new TextEncoder().encode(JSON.stringify(value)).length <= 3072);
    assert.match(s.status.textContent, /omitted/);
    ui.dispose();
  }));

test('presence, owner db, clear and pending writes on version, model, generation and dispose', async () =>
  scope(async (s) => {
    const { presence, writes } = artifact();
    (s.feed as any).host = 'artifact';
    const ui = shareSelection(s);
    await wait();
    const a = s.instance('bracket');
    s.viewer.select({ instance: a, ids: ['Face(3v1)'] });
    await until(
      () =>
        writes.at(-1)?.[1]?.golf_selection.groups[0].entities?.[0]?.ids?.[0]?.id === 'Face(3v1)',
      'first DB selection',
    );
    assert.deepEqual(writes.at(-1)?.[1]?.golf_selection.groups[0].entities, [
      { part: 'bracket', ids: [{ id: 'Face(3v1)' }] },
    ]);
    assert.match(s.status.textContent, /included with your next chat message/);
    s.presenter.version = 8;
    await until(() => presence.at(-1)?.golf_selection?.version === 8, 'version 8 presence');
    assert.equal(presence.at(-1).golf_selection.version, 8);
    s.presenter.version = 7;
    await until(() => presence.at(-1)?.golf_selection?.version === 7, 'version 7 presence');
    s.viewer.select({ instance: a, ids: ['Edge(2v1)'] });
    s.presenter.model = { name: 'replaced' };
    await until(
      () => writes.at(-1)?.[1]?.golf_selection?.unsupported === 1,
      'unsupported DB selection',
    );
    assert.equal(writes.at(-1)?.[1]?.golf_selection.unsupported, 1);
    s.presenter.model = s.model;
    s.viewer.emit('change');
    s.viewer.select({ instance: a, ids: ['Face(1v1)'] });
    s.feed.state.generation = 'g8';
    s.feed.notify();
    await wait();
    assert.deepEqual(presence.at(-1), { golf_selection: null });
    s.presenter.version = 9;
    s.presenter.model = { name: 'version-9' };
    s.viewer.emit('change');
    await wait();
    s.viewer.select({ instance: a, ids: ['Face(2v1)'] });
    ui.dispose();
    await until(() => writes.at(-1)?.[0] === 'delete', 'final DB delete');
    assert.deepEqual(writes.at(-1), ['delete']);
    assert.deepEqual(presence.at(-1), { golf_selection: null });
  }));

test('only owner writes db; button sends label alone only for available_if_opened', async () =>
  scope(async (s) => {
    const { writes, sends } = artifact(false);
    const ui = shareSelection(s);
    await wait();
    s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(3v1)', 'Face(4v1)'] });
    await until(() => s.hints.length === 1, 'selection hint');
    assert.deepEqual(writes, []);
    assert.equal(s.hints[0]?.text, 'Copy selection');
    assert.deepEqual(sends, []);
    ui.dispose();
  }));

test('a second share of one viewer reuses the first and shows it in the new elements', async () =>
  scope(async (s) => {
    const { writes, sends } = artifact();
    const sets = () => writes.filter((w) => w[0] === 'set');
    // As loadViewer starts it: no status line or button.
    const first = shareSelection({ feed: s.feed, viewer: s.viewer, presenter: s.presenter });
    let third: { dispose(): void } | undefined;
    try {
      await wait();
      s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(3v1)'] });
      await until(() => sets().length === 1, 'first DB write');
      assert.equal(sets().length, 1, 'the share without elements writes the record');
      const second = shareSelection(s);
      assert.equal(second, first, 'the same share comes back');
      assert.equal(s.viewer.copyClaimCount, 1, 'one claim for both calls');
      await wait();
      assert.match(s.status.textContent, /1 face on bracket/);
      assert.equal(s.hints.length, 1);
      assert.deepEqual(sends, []);
      s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(4v1)'] });
      await until(() => sets().length === 2, 'second DB write');
      assert.equal(sets().length, 2, 'one writer: one write for each change');
      first.dispose();
      assert.equal(s.viewer.copyClaimCount, 0, 'disposal releases the claim');
      await wait(20);
      assert.deepEqual(writes.at(-1), ['delete']);
      // Once disposed, a new share starts.
      third = shareSelection(s);
      assert.notEqual(third, first);
      assert.equal(s.viewer.copyClaimCount, 1, 'restart adds one claim');
    } finally {
      first.dispose();
      third?.dispose();
    }
  }));

test('no send button beside a chat; failed presence reports not shared', async () =>
  scope(async (s) => {
    const platform = artifact(false, 'available');
    const ui = shareSelection(s);
    await wait();
    s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(3v1)'] });
    await wait();
    assert.equal(s.hints.length, 1);
    platform.failPresence(true);
    s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(4v1)'] });
    await wait();
    assert.match(s.status.textContent, /Selection not shared/);
    ui.dispose();
  }));

test('unsupported edges, vertices, nodes and models make a nonempty format 6 record', () => {
  const s = setup();
  const part = s.instance('plate');
  s.viewer.select({ instance: part, ids: ['Edge(1v1)', 'Vertex(2v1)'] }, part, s.model);
  const value = record(s.viewer, s.feed, s.presenter);
  assert.equal(value?.format, 6);
  assert.deepEqual(value?.groups, []);
  assert.equal(value?.unsupported, 4);
  s.viewer.select();
  assert.equal(record(s.viewer, s.feed, s.presenter), null);
});

test('unsupported-only picks produce a format 6 record; failed loads clear the saved selection', async () =>
  scope(async (s) => {
    const { presence, writes } = artifact();
    const ui = shareSelection(s);
    await wait();
    s.viewer.select(s.instance('simulation', 'simulation', { name: 'playback' } as any));
    const unsupported = record(s.viewer, s.feed, s.presenter);
    assert.equal(unsupported?.format, 6);
    assert.deepEqual(unsupported?.groups, []);
    assert.equal(unsupported?.unsupported, 1);
    await wait();
    // Each record is stamped when it is made, so compare everything but the time.
    const { at: _shared, ...shared } = presence.at(-1).golf_selection;
    const { at: _made, ...made } = unsupported ?? {};
    assert.deepEqual(shared, made);
    assert.match(s.status.textContent, /1 unsupported/);
    s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(1v1)'] });
    s.viewer.emit('error');
    await until(() => writes.at(-1)?.[0] === 'delete', 'error clears DB');
    assert.deepEqual(presence.at(-1), { golf_selection: null });
    assert.deepEqual(writes.at(-1), ['delete']);
    ui.dispose();
  }));

test('clear queues a delete behind an in-flight write, never restores a stale record', async () =>
  scope(async (s) => {
    const { presence, writes } = artifact();
    let release!: () => void;
    let started!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const began = new Promise<void>((resolve) => {
      started = resolve;
    });
    (globalThis as any).claude.use = async (name: string) => {
      if (name === 'user')
        return {
          async isOwner() {
            return true;
          },
        };
      if (name === 'room')
        return {
          async presence(data: any) {
            presence.push(data);
          },
          async canSendToClaudeSession() {
            return 'available';
          },
        };
      return {
        doc() {
          return {
            async set(data: any) {
              writes.push(['set', data]);
              started();
              await gate;
            },
            async delete() {
              writes.push(['delete']);
            },
          };
        },
      };
    };
    const ui = shareSelection(s);
    await wait();
    s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(3v1)'] });
    await began;
    ui.clear();
    release();
    await wait();
    assert.deepEqual(
      writes.map(([kind]) => kind),
      ['delete', 'set', 'delete'],
    );
    assert.deepEqual(presence.at(-1), { golf_selection: null });
    ui.dispose();
  }));

test('presence serializes picks and sends a final clear after a delayed write', async () =>
  scope(async (s) => {
    const calls: any[] = [];
    let release!: () => void;
    const blocked = new Promise<void>((resolve) => {
      release = resolve;
    });
    const { writes } = artifact();
    (globalThis as any).claude.use = async (name: string) =>
      name === 'room'
        ? {
            async presence(data: any) {
              calls.push(data);
              if (data.golf_selection?.groups[0]?.entities[0]?.ids[0]?.id === 'Face(1v1)')
                await blocked;
            },
            async canSendToClaudeSession() {
              return 'available';
            },
          }
        : name === 'user'
          ? {
              async isOwner() {
                return false;
              },
            }
          : undefined;
    const ui = shareSelection(s);
    await wait();
    s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(1v1)'] });
    await wait();
    s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(2v1)'] });
    await wait();
    assert.equal(
      calls.some((call) => call.golf_selection?.groups[0]?.entities[0]?.ids[0]?.id === 'Face(2v1)'),
      false,
    );
    s.presenter.version = 8;
    s.viewer.emit('change');
    ui.dispose();
    release();
    await wait();
    assert.deepEqual(calls.at(-1), { golf_selection: null });
    assert.equal(
      calls.some((call) => call.golf_selection?.groups[0]?.entities[0]?.ids[0]?.id === 'Face(2v1)'),
      false,
    );
    assert.equal(writes.length, 0);
  }));

test('owner db clears after early close even when room or send availability stalls', async () => {
  for (const slow of ['room', 'send', 'db']) {
    await scope(async (s) => {
      const { writes } = artifact();
      let release!: () => void;
      const blocked = new Promise<void>((resolve) => {
        release = resolve;
      });
      const originalUse = (globalThis as any).claude.use;
      (globalThis as any).claude.use = async (name: string) => {
        if (name === slow && slow !== 'send') await blocked;
        const result = await originalUse(name);
        if (name === 'room' && slow === 'send')
          result.canSendToClaudeSession = async () => {
            await blocked;
            return 'available';
          };
        return result;
      };
      const ui = shareSelection(s);
      s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(1v1)'] });
      ui.dispose();
      await wait();
      if (slow !== 'db') assert.deepEqual(writes.at(-1), ['delete'], slow);
      release();
      await wait();
      assert.deepEqual(writes.at(-1), ['delete'], slow);
      assert.equal(
        writes.some(([kind]) => kind === 'set'),
        false,
        slow,
      );
    });
  }
});

test('external focus sends copy to one live viewer and keeps native keys', async () => {
  const oldDoc = (globalThis as any).document;
  const oldWindow = (globalThis as any).window;
  const oldNavigator = (globalThis as any).navigator;
  const listeners = new Map<string, (event: any) => void>();
  const copies: string[] = [];
  const first = setup();
  const second = setup();
  const controls = [{}, {}];
  const holders = controls.map((control) => ({
    contains: (target: unknown) => target === control,
  }));
  (first.viewer as any).element = holders[0];
  (second.viewer as any).element = holders[1];
  (globalThis as any).document = {
    activeElement: null,
    addEventListener(name: string, listener: (event: any) => void) {
      listeners.set(name, listener);
    },
    removeEventListener(name: string) {
      listeners.delete(name);
    },
  };
  (globalThis as any).window = { getSelection: () => ({ isCollapsed: true }) };
  Object.defineProperty(globalThis, 'navigator', {
    configurable: true,
    value: {
      clipboard: {
        async writeText(line: string) {
          copies.push(line);
        },
      },
    },
  });
  const send = (target: any, extra: Record<string, unknown> = {}) => {
    let prevented = false;
    listeners.get('focusin')?.({ target });
    listeners.get('keydown')?.({
      key: 'c',
      ctrlKey: true,
      target,
      repeat: false,
      preventDefault() {
        prevented = true;
      },
      ...extra,
    });
    return prevented;
  };
  let one: { dispose(): void } | undefined;
  let two: { dispose(): void } | undefined;
  try {
    one = shareSelection(first);
    two = shareSelection(second);
    assert.equal(send(controls[0]), false, 'an empty share does not claim copy');
    first.viewer.select({ instance: first.instance('first'), ids: ['Face(1v1)'] });
    second.viewer.select({ instance: second.instance('second'), ids: ['Face(2v1)'] });
    assert.equal(send(controls[0]), true);
    assert.equal(send(controls[1]), true);
    await wait();
    assert.equal(copies.length, 2);
    assert.match(copies[0], /first Face\(1v1\)/);
    assert.match(copies[1], /second Face\(2v1\)/);
    for (const tag of ['input', 'textarea', 'select', '[contenteditable]']) {
      assert.equal(send({ closest: () => ({ tagName: tag }) }), false, `${tag} keeps copy`);
    }
    (globalThis as any).window.getSelection = () => ({ isCollapsed: false });
    assert.equal(send(controls[0]), false, 'selected page text keeps copy');
    (globalThis as any).window.getSelection = () => ({ isCollapsed: true });
    assert.equal(send(controls[0], { repeat: true }), false, 'copy does not repeat');
    assert.equal(copies.length, 2);
    assert.ok(one);
    one.dispose();
    one = undefined;
    assert.equal(send(controls[0]), true, 'the remaining active share owns external copy');
    await wait();
    assert.equal(copies.length, 3);
    assert.match(copies[2], /second Face\(2v1\)/);
    assert.ok(two);
    two.dispose();
    two = undefined;
    assert.equal(listeners.has('keydown'), false, 'the final share removes the document listener');
  } finally {
    one?.dispose();
    two?.dispose();
    for (const share of activeShares) share.dispose();
    activeShares.clear();
    (globalThis as any).document = oldDoc;
    (globalThis as any).window = oldWindow;
    Object.defineProperty(globalThis, 'navigator', { configurable: true, value: oldNavigator });
  }
});

test('off-artifact copies readable lines and the full record, never posts to a server', async () =>
  scope(async (s) => {
    const old = (globalThis as any).navigator;
    const oldDoc = (globalThis as any).document;
    const oldWindow = (globalThis as any).window;
    let onKey: (event: any) => void = () => {};
    (globalThis as any).document = {
      activeElement: null,
      addEventListener(type: string, fn: (event: any) => void) {
        if (type === 'keydown') onKey = fn;
      },
      removeEventListener(type: string) {
        if (type === 'keydown') onKey = () => {};
      },
    };
    (globalThis as any).window = { getSelection: () => ({ isCollapsed: true }) };
    const pressCopy = (target: any = null) =>
      onKey({ key: 'c', ctrlKey: true, target, preventDefault() {} });
    const copied: string[] = [];
    Object.defineProperty(globalThis, 'navigator', {
      configurable: true,
      value: {
        clipboard: {
          async writeText(line: string) {
            copied.push(line);
          },
        },
      },
    });
    try {
      const ui = shareSelection(s);
      pressCopy();
      assert.equal(copied.length, 0, 'no selection leaves the browser copy shortcut intact');
      s.viewer.select(
        { instance: s.instance('bracket', 'bracket_2'), ids: ['Face(2v1)'] },
        { instance: s.instance('bracket'), ids: ['Face(2v1)'] },
      );
      pressCopy({ closest: () => ({ tagName: 'INPUT' }) });
      assert.equal(copied.length, 0, 'text input retains its copy shortcut');
      (globalThis as any).window.getSelection = () => ({ isCollapsed: false });
      pressCopy();
      assert.equal(copied.length, 0, 'selected page text retains its copy shortcut');
      (globalThis as any).window.getSelection = () => ({ isCollapsed: true });
      pressCopy();
      await wait();
      assert.equal(copied.length, 1);
      const [summary, json] = copied[0].split('\n');
      assert.equal(summary, 'orange: bracket_2 Face(2v1), bracket Face(2v1)');
      assert.deepEqual(
        JSON.parse(json).golf_selection.groups[0].entities.flatMap((face: any) =>
          face.ids.map((pick: any) => pick.id),
        ),
        ['Face(2v1)', 'Face(2v1)'],
      );
      assert.match(s.status.textContent, /copy and paste into chat/);
      ui.dispose();
    } finally {
      Object.defineProperty(globalThis, 'navigator', { configurable: true, value: old });
      (globalThis as any).document = oldDoc;
      (globalThis as any).window = oldWindow;
    }
  }));

test('chat attachments omit oversized records and fall back to clipboard for oversized summaries', () => {
  const base = {
    format: 6,
    sections: [],
    generation: 'g7',
    version: 7,
    at: 1,
    tree: { selected: null, hidden: [] },
    revisions: null,
    omitted: 0,
    unsupported: 0,
  };
  const largeRecord = {
    ...base,
    groups: [
      {
        colour: 'orange',
        entities: [
          {
            part: 'plate',
            artifact: 'plate',
            occurrence: '/plate',
            fingerprint: 'x'.repeat(4100),
            ids: [{ id: 'Face(1v1)' }],
          },
        ],
        references: [],
      },
    ],
  };
  assert.deepEqual(selectionAttachment(largeRecord, 'plate'), {
    label: 'plate',
    selection: 'orange: plate Face(1v1)',
  });
  const largeSummary = {
    ...base,
    groups: [
      {
        colour: 'orange',
        entities: [{ part: 'plate', ids: [{ id: `Face(${'x'.repeat(4100)})` }] }],
        references: [],
      },
    ],
  };
  assert.equal(selectionAttachment(largeSummary, 'plate'), undefined);
});

test('beside a conversation, the copy key stages the selection as one chat attachment', async () =>
  scope(async (s) => {
    const fake = artifact(true, 'available');
    const oldDoc = (globalThis as any).document;
    const oldWindow = (globalThis as any).window;
    const old = (globalThis as any).navigator;
    let onKey: (event: any) => void = () => {};
    (globalThis as any).document = {
      activeElement: null,
      addEventListener(type: string, fn: (event: any) => void) {
        if (type === 'keydown') onKey = fn;
      },
      removeEventListener() {},
    };
    (globalThis as any).window = { getSelection: () => ({ isCollapsed: true }) };
    const copied: string[] = [];
    Object.defineProperty(globalThis, 'navigator', {
      configurable: true,
      value: {
        clipboard: {
          async writeText(line: string) {
            copied.push(line);
          },
        },
      },
    });
    try {
      const ui = shareSelection({ feed: s.feed, viewer: s.viewer, presenter: s.presenter });
      await until(() => fake.sends.length === 0, 'room setup');
      s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(2v1)'] });
      await until(() => s.hints.length === 1, 'selection hint');
      await wait();
      onKey({ key: 'c', ctrlKey: true, target: null, preventDefault() {} });
      await until(() => fake.sends.length === 1, 'chat attachment without status');
      assert.equal(copied.length, 0, 'nothing goes to the clipboard');
      const sent = fake.sends.at(-1);
      assert.equal(sent.label, '1 face on bracket');
      assert.equal(sent.selection, 'orange: bracket Face(2v1)');
      assert.deepEqual(
        sent.golf_selection.groups[0].entities.flatMap((face: any) =>
          face.ids.map((pick: any) => pick.id),
        ),
        ['Face(2v1)'],
      );
      assert.equal(s.status.textContent, '', 'no status element was supplied');
      assert.equal(shareSelection(s), ui);
      await until(() => s.status.textContent.includes('added to your chat'), 'status after reuse');
      ui.dispose();
    } finally {
      Object.defineProperty(globalThis, 'navigator', { configurable: true, value: old });
      (globalThis as any).document = oldDoc;
      (globalThis as any).window = oldWindow;
    }
  }));
