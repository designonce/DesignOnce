// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { KernelHost } from '../../src/kernel/host.ts';
import { info, inspect, inspectFaces } from '../../src/kernel/inspect.ts';
import type { InspectReport } from '../../src/render/inspection.ts';
import { golf } from './golf.ts';

/** The face of a box whose outward normal is `axis`. */
const faceFacing = (part: ReturnType<typeof golf.Part.cuboid>, axis: number, sign: number) => {
  const face = part
    .faces()
    .to_array()
    .find((f) => Math.sign(f.centre(part)[axis]) === sign && Math.abs(f.centre(part)[axis]) > 4);
  assert.ok(face);
  return face.debug_record_key().text();
};

test('distance between facing faces of two instances, radius, and volume', () => {
  const host = new KernelHost(golf, 'page');
  const box = golf.Part.cuboid(10, 10, 10);
  const { translation } = golf.Location;
  host.showPart('m', 'box', box, { at: [translation(0, 0, 0), translation(20, 0, 0)] });
  const right = faceFacing(box, 0, 1);
  const left = faceFacing(box, 0, -1);
  const between = inspect(
    host,
    { model: 'm', path: '/0/0', ids: [right] },
    { model: 'm', path: '/0/1', ids: [left] },
  );
  assert.ok(Math.abs(between.values.minimumDistance - 10) < 1e-6, JSON.stringify(between));
  assert.equal(
    between.report.pairs[0].measurements.find((m) => m.field === 'MinimumDistance')?.unit,
    'mm',
  );

  const cylinder = golf.Part.cylinder(5, 10);
  host.showPart('c', 'pin', cylinder);
  const side = cylinder
    .faces()
    .to_array()
    .find((f) => f.kind(cylinder) === golf.SurfaceKind.Cylinder);
  assert.ok(side);
  const round = inspect(host, { model: 'c', path: '/0', ids: [side.debug_record_key().text()] });
  assert.ok(Math.abs(round.values.radius - 5) < 1e-6, JSON.stringify(round));

  const values = info(host, { model: 'm', path: '/0/0', ids: [] });
  assert.ok(Math.abs(Number(values.volume) - 1000) < 1e-6);
});

test("inspectFaces gives the measurement tool golf's report, with the points it measured at", () => {
  const host = new KernelHost(golf, 'page');
  const box = golf.Part.cuboid(10, 10, 10);
  const { translation } = golf.Location;
  host.showPart('m', 'box', box, { at: [translation(0, 0, 0), translation(20, 0, 0)] });
  const report = inspectFaces(host, [
    { model: 'm', path: '/0/0', entityId: faceFacing(box, 0, 1) },
    { model: 'm', path: '/0/1', entityId: faceFacing(box, 0, -1) },
  ]) as InspectReport;
  assert.equal(report.items.length, 2);
  assert.equal(report.items[0].kind, 'Plane');
  const gap = report.pairs[0].measurements.find((m) => m.field === 'PlaneSeparation');
  assert.ok(gap && Math.abs((gap.value ?? 0) - 10) < 1e-6, JSON.stringify(report.pairs));
  const nearest = report.pairs[0].measurements.find((m) => m.field === 'MinimumDistance');
  assert.equal(nearest?.witnesses.length, 2);
  assert.deepEqual(
    nearest?.witnesses.map(({ model, path, occurrence }) => [model, path, occurrence]),
    [
      ['m', '/0/0', 0],
      ['m', '/0/1', 1],
    ],
  );
  // The second instance's witness is in the world, where that instance is.
  assert.ok(Math.abs((nearest?.witnesses[1].point[0] ?? 0) - 15) < 1e-6);
});

test('inspection of three selected entities retains kernel totals', () => {
  const host = new KernelHost(golf, 'page');
  const box = golf.Part.cuboid(10, 10, 10);
  host.showPart('m', 'box', box);
  const ids = box
    .faces()
    .to_array()
    .slice(0, 3)
    .map((face) => face.debug_record_key().text());
  const report = inspectFaces(
    host,
    ids.map((entityId) => ({ model: 'm', path: '/0', entityId })),
  );
  assert.equal(report.items.length, 3);
  assert.ok(
    report.totals.some((value) => value.field === 'Area'),
    JSON.stringify(report.totals),
  );
  const whole = inspectFaces(host, [{ model: 'm', path: '/0' }]);
  assert.equal(whole.items.length, 1);
});

test('inspectFaces gives angles in radians, as the measurement tool reads them', () => {
  const host = new KernelHost(golf, 'page');
  const box = golf.Part.cuboid(10, 10, 10);
  host.showPart('m', 'box', box);
  const top = box
    .faces()
    .to_array()
    .find((f) => f.centre(box)[2] > 4);
  assert.ok(top);
  const report = inspectFaces(host, [
    { model: 'm', path: '/0', entityId: top.debug_record_key().text() },
    { model: 'm', path: '/0', entityId: faceFacing(box, 0, 1) },
  ]) as InspectReport;
  const angle = report.pairs[0].measurements.find((m) => m.field === 'Angle');
  assert.ok(angle && Math.abs((angle.value ?? 0) - Math.PI / 2) < 1e-9, JSON.stringify(angle));
  assert.equal(angle.unit, 'rad');
});
