// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import type { RenderPort } from '../../src/api/port.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { Camera, cameraState } from '../../src/core/camera.ts';
import { HomeSteps } from '../../src/core/home.ts';
import { depthRange, pixelRay, project, unproject } from '../../src/core/projection.ts';

const close = (a: number, b: number) => assert.ok(Math.abs(a - b) < 1e-8, `${a} != ${b}`);
const viewport = { width: 800, height: 400 };

test('lens formula, aspect, height, and projection switch', () => {
  const c = new Camera({ height: 100 });
  c.projection = 'perspective';
  close(c.height, 100);
  close(c.fov, 50);
  close(Math.hypot(...c.position.toArray()), 50 / Math.tan((25 * Math.PI) / 180));
  c.setFocalLength(50);
  close(c.fov, (360 / Math.PI) * Math.atan(35 / (2 * 50)));
  close(c.getFocalLength(), 50);
  c.attach({ bounds: () => null, aspect: () => 2, upAxis: () => 'z', changed() {} });
  c.setFocalLength(50);
  close(c.fov, (360 / Math.PI) * Math.atan(17.5 / 100));
  close(c.getFocalLength(), 50);
  const photo = new Camera({ projection: 'perspective' });
  photo.setFocalLength(50, 1600 / 1200);
  close(photo.getFocalLength(1600 / 1200), 50);
  assert.throws(() => photo.setFocalLength(50, 0), { code: 'InvalidValue', path: 'aspect' });
  c.height = 120;
  close(c.height, 120);
  close(c.getFocalLength(), 50);
  c.projection = 'orthographic';
  close(c.height, 120);
  c.projection = 'perspective';
  close(c.height, 120);
});

test('capture applies a detached named view and fit at the picture aspect without changing the source', async () => {
  let captured: ReturnType<typeof cameraState> | undefined;
  class CaptureRenderer extends FakeRenderer {
    override async capture(options: Parameters<RenderPort['capture']>[0]): Promise<Blob> {
      captured = options.camera && cameraState(options.camera);
      return new Blob();
    }
  }
  const port = new CaptureRenderer();
  const viewer = createViewer(
    {} as HTMLElement,
    {},
    {
      session: new Session(async () => {
        throw Error('no kernel');
      }, 'page'),
      port: () => port,
    },
  );
  const box = { min: [-2, -1, -1] as const, max: [2, 1, 1] as const };
  const photo = new Camera({
    view: 'front',
    fit: { bounds: () => box },
    projection: 'perspective',
  });
  photo.setFocalLength(50, 1600 / 1200);
  const before = photo.toJSON();
  await viewer.capture({ camera: photo, width: 1600, height: 1200 });
  assert.deepEqual(photo.toJSON(), before);
  assert.ok(captured);
  captured.direction.forEach((value, i) => {
    close(value, [0, 1, 0][i]);
  });
  assert.deepEqual(captured.target, [0, 0, 0]);
  assert.ok(captured.height > 0 && captured.height !== before.height);
  assert.equal(captured.fov, photo.fov);
  viewer.dispose();
});

test('project, unproject and rays for both projections; crop and lens shift', () => {
  for (const projection of ['orthographic', 'perspective'] as const) {
    const c = new Camera({ height: 100 });
    c.projection = projection;
    const state = cameraState(c);
    const p: [number, number, number] = [10, 10, 5];
    const screen = project(state, viewport, p);
    assert.equal(screen.visible, true);
    const restored = unproject(state, viewport, screen.x, screen.y, screen.depth);
    restored.forEach((v, i) => {
      close(v, p[i]);
    });
    const ray = pixelRay(state, viewport, screen.x, screen.y);
    const delta = p.map((v, i) => v - ray.origin[i]);
    close(
      Math.hypot(
        ...delta.map(
          (v, i) =>
            v -
            ray.direction[i] *
              (delta[0] * ray.direction[0] +
                delta[1] * ray.direction[1] +
                delta[2] * ray.direction[2]),
        ),
      ),
      0,
    );
    if (projection === 'perspective') {
      close(ray.origin[1], c.position.y);
      c.setViewOffset(1600, 800, 0, 0, 800, 400);
      const cropped = project(cameraState(c), viewport, [0, 0, 0]);
      close(cropped.x, 800);
      close(cropped.y, 400);
      c.clearViewOffset();
      c.filmOffset = 1;
      assert.ok(project(cameraState(c), viewport, [0, 0, 0]).x < 400);
    } else {
      close(ray.direction[1], 1);
      close(screen.x, 440);
      close(screen.y, 180);
    }
  }
});

test('fit contains the sphere at narrow aspect and with view offset', () => {
  const c = new Camera({ projection: 'perspective' });
  c.attach({
    bounds: () => ({ min: [-1, -1, -1], max: [1, 1, 1] }),
    aspect: () => 0.5,
    upAxis: () => 'z',
    changed() {},
  });
  c.setViewOffset(400, 400, 100, 0, 200, 400);
  c.fit();
  close(c.zoom, 1);
  const d = Math.hypot(...c.position.toArray());
  assert.ok(d > Math.sqrt(3) / Math.sin(Math.atan(Math.tan((c.fov * Math.PI) / 360) * 0.5)));
  assert.ok(depthRange(cameraState(c), { min: [-1, -1, -1], max: [1, 1, 1] }).near > 0);
});

test('fit and home frame all eight corners with a crop and lens shift', () => {
  const box = { min: [-1, -1, -1] as const, max: [1, 1, 1] as const };
  const c = new Camera({ projection: 'perspective' });
  c.attach({ bounds: () => box, aspect: () => 2, upAxis: () => 'z', changed() {} });
  const home = new HomeSteps();
  for (const mode of ['crop', 'shift', 'both'] as const) {
    c.clearViewOffset();
    c.filmOffset = mode === 'crop' ? 0 : 100;
    if (mode !== 'shift') c.setViewOffset(800, 400, 0, 0, 200, 400);
    c.fit();
    close(c.zoom, 1);
    const state = cameraState(c);
    const size = mode === 'shift' ? viewport : { width: 200, height: 400 };
    const middle = project(state, size, [0, 0, 0]);
    close(middle.x, size.width / 2);
    close(middle.y, size.height / 2);
    for (let i = 0; i < 8; i++) {
      const corner: [number, number, number] = [0, 1, 2].map((axis) =>
        i & (1 << axis) ? box.max[axis] : box.min[axis],
      ) as [number, number, number];
      const p = project(state, size, corner);
      assert.ok(p.visible, `${mode}: corner ${i} at ${p.x}, ${p.y}`);
      assert.ok(p.x > 0 && p.x < size.width && p.y > 0 && p.y < size.height);
    }
    c.height *= 0.5;
    assert.equal(home.take(c, { direction: [0, 1, 0], up: [0, 0, 1] }), 'zoom');
    close(c.zoom, 1);
    close(project(cameraState(c), size, [0, 0, 0]).x, size.width / 2);
  }
});

test('perspective clipping stays ordered for the minimum eye distance and bounds behind it', () => {
  const c = new Camera({ projection: 'perspective', position: [0, -0.0001, 0] });
  for (const bounds of [null, { min: [-0.001, -1, -0.001], max: [0.001, -0.5, 0.001] }] as const) {
    const { near, far } = depthRange(cameraState(c), bounds);
    assert.ok(Number.isFinite(far) && far > near && near > 0, `${near}, ${far}`);
  }
});

test('JSON compatibility, clone, state and invalid lens inputs', () => {
  const old = {
    position: [0, -40, 0] as [number, number, number],
    target: [0, 0, 0] as [number, number, number],
    up: [0, 0, 1] as [number, number, number],
    height: 40,
  };
  assert.deepEqual(Camera.fromJSON(old).toJSON(), old);
  const c = new Camera({ projection: 'perspective', height: 40 });
  c.setFocalLength(45);
  c.setViewOffset(1600, 800, 400, 0, 800, 400);
  const restored = Camera.fromJSON(JSON.parse(JSON.stringify(c)));
  assert.deepEqual(restored.toJSON(), c.toJSON());
  assert.deepEqual(c.clone().toJSON(), c.toJSON());
  assert.deepEqual(new Camera().setState(cameraState(c)).toJSON(), c.toJSON());
  for (const v of [0, -1, Infinity, NaN, 180])
    assert.throws(() => {
      c.fov = v;
    });
  assert.throws(() => c.setFocalLength(0));
  for (const value of [0, -1, NaN, Infinity])
    assert.throws(
      () => {
        c.zoom = value;
      },
      { code: 'InvalidValue', path: 'zoom' },
    );
  const original = c.toJSON();
  assert.throws(() => c.setState({ ...cameraState(c), distance: undefined }), {
    code: 'InvalidValue',
    path: 'camera',
  });
  assert.deepEqual(c.toJSON(), original);
  assert.throws(() => c.setViewOffset(100, 100, 90, 0, 20, 100));
  assert.throws(() => Camera.fromJSON({ ...c.toJSON(), distance: 0 }));
  assert.throws(() =>
    new Camera().setState({ direction: [0, 0, 0], up: [0, 0, 1], target: [0, 0, 0], height: 1 }),
  );
});
