// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { OrthographicCamera, PerspectiveCamera, Quaternion, Vector3 } from 'three';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { Vec3 } from '../../src/core/vec3.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import {
  alignFrame,
  pickReference,
  REFERENCE_RING_AXES,
  type ReferenceGizmo,
  ROTATION_STEP,
  referenceRingColor,
  referenceRingRadius,
  rotationTicks,
  snapRotation,
} from '../../src/render/reference-gizmos.ts';
import { golf } from './golf.ts';
import { keyInput } from './input.ts';

/** The reference gizmos last sent to the drawing layer. */
function shownGizmos(renderer: FakeRenderer): readonly ReferenceGizmo[] {
  const gizmos = renderer.of('setReferenceGizmos').at(-1)?.[0];
  assert.ok(Array.isArray(gizmos), 'the gizmos were sent');
  return gizmos;
}

test('rotation ticks have 24 angles in the selected ring plane and longer quarter marks', () => {
  for (const axis of ['X', 'Y', 'Z'] as const) {
    const values = rotationTicks(axis, 0.5);
    assert.equal(values.length, 24 * 6 * 3);
    const vertex = (tick: number, corner: number) =>
      Array.from(values.slice(tick * 18 + corner * 3, tick * 18 + corner * 3 + 3));
    const radial = (v: number[]) =>
      axis === 'X' ? [v[1], v[2]] : axis === 'Y' ? [v[0], v[2]] : [v[0], v[1]];
    for (let i = 0; i < 24; i++) {
      const first = vertex(i, 0);
      assert.ok(Math.abs(first[axis === 'X' ? 0 : axis === 'Y' ? 1 : 2]) < 1e-6);
      const [u, v] = radial(first);
      const angle = i * ROTATION_STEP;
      const length = i % 6 === 0 ? 0.11 : i % 3 === 0 ? 0.085 : 0.055;
      assert.ok(Math.abs(u * Math.cos(angle) + v * Math.sin(angle) - 0.5 * (1 - length)) < 1e-6);
      const [outerU, outerV] = radial(vertex(i, 2));
      assert.ok(Math.abs(outerU * Math.cos(angle) + outerV * Math.sin(angle) - 0.5) < 1e-6);
    }
  }
});

test('reference rings stay 2.5 times the 24 CSS pixel orbit radius', () => {
  const ortho = new OrthographicCamera(-5, 5, 4, -4);
  ortho.zoom = 2;
  assert.equal(referenceRingRadius(ortho, new Vector3(), 256), (0.5 * 60) / 32);
  const perspective = new PerspectiveCamera(60);
  perspective.position.set(0, 0, 10);
  perspective.updateMatrixWorld();
  const near = referenceRingRadius(perspective, new Vector3(0, 0, 5), 256);
  const far = referenceRingRadius(perspective, new Vector3(), 256);
  assert.ok(Math.abs(far - near * 2) < 1e-8);
});

test('only effective rotations have rings and the hovered pair turns yellow', () => {
  assert.deepEqual(REFERENCE_RING_AXES, ['X', 'Y']);
  assert.equal(referenceRingColor('X', undefined), 0xff0000);
  assert.equal(referenceRingColor('Y', undefined), 0x00ff00);
  assert.equal(referenceRingColor('X', 'X'), 0xffff00);
  assert.equal(referenceRingColor('Y', 'X'), 0x00ff00);
  assert.equal(referenceRingColor('X', 'Y'), 0xff0000);
  assert.equal(referenceRingColor('Y', 'Y'), 0xffff00);
});

test('rotation rounds to 15 degree steps relative to the drag start', () => {
  assert.equal(snapRotation(ROTATION_STEP * 1.4), ROTATION_STEP);
  assert.equal(snapRotation(-ROTATION_STEP * 2.6), -ROTATION_STEP * 3);
  assert.equal(snapRotation(ROTATION_STEP * 0.4), 0);
});

test('aligning to an unchanged normal keeps the ring directions', () => {
  const frame = new Quaternion().setFromAxisAngle(new Vector3(1, 1, 0).normalize(), 0.7);
  const xBefore = new Vector3(1, 0, 0).applyQuaternion(frame);
  const normal = new Vector3(0, 0, 1).applyQuaternion(frame);
  alignFrame(frame, normal);
  assert.ok(new Vector3(1, 0, 0).applyQuaternion(frame).distanceTo(xBefore) < 1e-9);
  const tilted = new Vector3(0.2, -0.3, 1).normalize();
  alignFrame(frame, tilted);
  assert.ok(new Vector3(0, 0, 1).applyQuaternion(frame).distanceTo(tilted) < 1e-9);
});

async function setup() {
  const renderer = new FakeRenderer();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'page' },
    { session, port: () => renderer },
  );
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'box');
  viewer.camera.setView('top');
  viewer.referenceTool.on = true;
  return { viewer, renderer };
}

function click(renderer: FakeRenderer, x = 200, y = 150) {
  renderer.send({ type: 'click', x, y, clientX: x, clientY: y });
}

test('an axis move keeps its anchor', async () => {
  const { viewer, renderer } = await setup();
  const axis = viewer.addReference({
    model: 'shown',
    kind: 'axis',
    group: 'orange',
    anchor: new Vec3(2, 3, 4),
    direction: new Vec3(0, 0, 1),
  });
  renderer.moveReference?.(axis.name, new Vec3(20, 30, 40), new Vec3(1, 0, 0));
  const moved = viewer.references.find((r) => r.name === axis.name);
  assert.equal(moved?.kind, 'axis');
  if (moved?.kind === 'axis') {
    assert.deepEqual(moved.options.anchor.toArray(), [2, 3, 4]);
    assert.deepEqual(moved.options.direction.toArray(), [1, 0, 0]);
  }
  viewer.dispose();
});

test('a plane move changes origin only along its normal', async () => {
  const { viewer, renderer } = await setup();
  const plane = viewer.addReference({
    model: 'shown',
    kind: 'plane',
    group: 'orange',
    origin: new Vec3(2, 3, 4),
    normal: new Vec3(0, 0, 1),
  });
  renderer.moveReference?.(plane.name, new Vec3(12, 13, 9), new Vec3(0, 0, 1));
  const moved = viewer.references.find((r) => r.name === plane.name);
  assert.equal(moved?.kind, 'plane');
  if (moved?.kind === 'plane') assert.deepEqual(moved.options.origin.toArray(), [2, 3, 9]);
  viewer.dispose();
});

test('clicking an axis shows its gizmo', async () => {
  const { viewer, renderer } = await setup();
  const axis = viewer.addReference({
    model: 'shown',
    kind: 'axis',
    group: 'orange',
    anchor: new Vec3(0, 0, 5),
    direction: new Vec3(1, 0, 0),
  });
  click(renderer, 205, 150);
  assert.deepEqual(renderer.of('setReferenceGizmos').at(-1)?.[0], [
    { name: axis.name, kind: 'axis', origin: axis.options.anchor, normal: axis.options.direction },
  ]);
  click(renderer, 390, 280);
  assert.deepEqual(renderer.of('setReferenceGizmos').at(-1)?.[0], []);
  click(renderer, 205, 150);
  assert.equal(shownGizmos(renderer)[0]?.name, axis.name);
  viewer.dispose();
});

test('Escape dismisses the active gizmo before clearing selection', async () => {
  const { viewer, renderer } = await setup();
  try {
    viewer.referenceTool.on = false;
    const model = viewer.models[0];
    const instance = model.find('box');
    assert.ok(instance && 'faces' in instance);
    viewer.select(instance.faces(instance.faceIds[0]));
    const plane = viewer.addReference({
      model: 'shown',
      kind: 'plane',
      group: 'orange',
      origin: new Vec3(0, 0, 5),
      normal: new Vec3(0, 0, 1),
    });
    click(renderer);
    assert.equal(shownGizmos(renderer)[0]?.name, plane.name);
    const selectionSize = viewer.selection.length;
    assert.ok(selectionSize);
    assert.equal(renderer.send(keyInput('keydown', 'Escape')).consumed, true);
    assert.equal(shownGizmos(renderer).length, 0);
    assert.equal(viewer.selection.length, selectionSize);
    renderer.send(keyInput('keydown', 'Escape'));
    assert.equal(viewer.selection.length, 0);
  } finally {
    viewer.dispose();
  }
});

test('clicking an earlier axis changes the visible gizmo', async () => {
  const { viewer, renderer } = await setup();
  const first = viewer.addReference({
    model: 'shown',
    kind: 'axis',
    group: 'orange',
    anchor: new Vec3(0, 0, 5),
    direction: new Vec3(1, 0, 0),
  });
  viewer.addReference({
    model: 'shown',
    kind: 'axis',
    group: 'orange',
    anchor: new Vec3(2, 3, 5),
    direction: new Vec3(0, 1, 0),
  });
  click(renderer, 200, 150);
  assert.equal(shownGizmos(renderer)[0]?.name, first.name);
  viewer.dispose();
});

test('a plane nearer than the orthographic target can be picked', () => {
  const state = {
    target: [0, 0, 0] as [number, number, number],
    direction: [0, 0, -1] as [number, number, number],
    up: [0, 1, 0] as [number, number, number],
    height: 20,
  };
  assert.equal(
    pickReference(
      [
        {
          name: 'near',
          kind: 'plane',
          origin: new Vec3(0, 0, 5),
          normal: new Vec3(0, 0, 1),
          size: 4,
        },
      ],
      state,
      200,
      150,
      { left: 0, top: 0, width: 400, height: 300 },
    ),
    'near',
  );
});

test('a dismissed near plane can be reselected in select mode', async () => {
  const { viewer, renderer } = await setup();
  viewer.referenceTool.on = false;
  const plane = viewer.addReference({
    kind: 'plane',
    group: 'orange',
    model: 'shown',
    origin: new Vec3(0, 0, 5),
    normal: new Vec3(0, 0, 1),
  });
  click(renderer, 390, 280);
  assert.deepEqual(renderer.of('setReferenceGizmos').at(-1)?.[0], []);
  click(renderer);
  assert.equal(shownGizmos(renderer)[0]?.name, plane.name);
  assert.equal(viewer.selection.length, 0);
  viewer.dispose();
});

test('perspective plane in front of an axis wins off centre', () => {
  const state = {
    projection: 'perspective' as const,
    target: [0, 0, 0] as [number, number, number],
    direction: [0, 0, 1] as [number, number, number],
    up: [0, 1, 0] as [number, number, number],
    height: 10,
    distance: 10,
  };
  const rect = { left: 0, top: 0, width: 400, height: 300 };
  const gizmos = [
    {
      name: 'axis',
      kind: 'axis' as const,
      origin: new Vec3(-5, 0, 0),
      normal: new Vec3(0, 1, 0),
      size: 4,
    },
    {
      name: 'plane',
      kind: 'plane' as const,
      origin: new Vec3(-4.5, 0, -1),
      normal: new Vec3(0, 0, 1),
      size: 4,
    },
  ];
  assert.equal(pickReference(gizmos, state, 350, 150, rect), 'plane');
});

test('a drag on a gizmo does not move the camera', async () => {
  const { viewer, renderer } = await setup();
  viewer.addReference({
    model: 'shown',
    kind: 'axis',
    group: 'orange',
    anchor: new Vec3(0, 0, 5),
    direction: new Vec3(1, 0, 0),
  });
  click(renderer, 205, 150);
  const before = viewer.camera.toJSON();
  renderer.handleClaim = { id: 'reference-gizmo', kind: 'reference-gizmo', index: 0 };
  renderer.send({
    type: 'pointerdown',
    id: 1,
    device: 'mouse',
    x: 205,
    y: 150,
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
    x: 290,
    y: 190,
    button: 0,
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
    x: 290,
    y: 190,
    button: 0,
    buttons: 0,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  assert.deepEqual(viewer.camera.toJSON(), before);
  assert.equal(renderer.of('beginHandle').length, 1);
  assert.equal(renderer.of('endHandle').length, 1);
  viewer.dispose();
});
