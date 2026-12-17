// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { GolfPart } from '../../src/kernel/golf-types.ts';
import { meshByFace, sampleCount, sampleEdges } from '../../src/kernel/mesh.ts';
import { golf } from './golf.ts';

test('a box gives six faces, each with its own points and outward normals', () => {
  const result = meshByFace(golf.Part.cuboid(10, 20, 30), 0.12, 15);
  assert.equal(result.faces.length, 6);
  assert.equal(result.closed, true);
  assert.deepEqual(result.openings, new Float32Array());
  assert.deepEqual(result.bounds, { min: [-5, -10, -15], max: [5, 10, 15] });
  for (const face of result.faces) {
    const count = face.positions.length / 3;
    assert.ok(face.triangles.every((i) => i < count));
    for (let i = 0; i < count; i += 1) {
      const p = [0, 1, 2].map((k) => face.positions[i * 3 + k]);
      const n = [0, 1, 2].map((k) => face.normals[i * 3 + k]);
      assert.ok(Math.abs(Math.hypot(...n) - 1) < 1e-5);
      assert.ok(p[0] * n[0] + p[1] * n[1] + p[2] * n[2] > 0);
    }
  }
});

test('face meshes list their edges', () => {
  const box = golf.Part.cuboid(10, 20, 30);
  const edgeIds = new Set(sampleEdges(box, 0.12).map((edge) => edge.id));
  for (const face of meshByFace(box, 0.12, 15).faces) {
    assert.equal(face.edges?.length, 4);
    assert.ok(face.edges?.every((id) => edgeIds.has(id)));
  }
});

test('edges are sampled by kind, and `only` limits faces and edges', () => {
  const box = golf.Part.cuboid(10, 20, 30);
  const edges = sampleEdges(box, 0.12);
  assert.equal(edges.length, 12);
  assert.ok(edges.every((e) => e.points.length === 6));
  const circle = sampleCount(golf.CurveKind.Circle, 2 * Math.PI * 5, 5, 0.12);
  // The tighter of the chord and the 15° turn sets the count.
  const turn = Math.min(2 * Math.acos(1 - 0.12 / 5), (15 * Math.PI) / 180);
  assert.equal(circle, Math.ceil((2 * Math.PI) / turn));
  const cylinder = sampleEdges(golf.Part.cylinder(5, 10), 0.12);
  const round = cylinder.find((e) => e.points.length > 6);
  assert.equal(round?.points.length, (circle + 1) * 3);
  const first = meshByFace(box, 0.12, 15).faces[0].id;
  assert.equal(meshByFace(box, 0.12, 15, new Set([first])).faces.length, 1);
  assert.equal(sampleEdges(box, 0.12, new Set([edges[0].id])).length, 1);
});

test('a face golf cannot mesh is left out with a warning', () => {
  const box = golf.Part.cuboid(10, 10, 10);
  const real = box.mesh(0.12, 15);
  const failing = 'Face(9v9)';
  const stub = Object.assign(Object.create(box), {
    mesh: () => ({
      free: () => {},
      points: () => real.points(),
      triangles: () => real.triangles(),
      unique_faces: () => real.unique_faces(),
      triangle_face_indices: () => real.triangle_face_indices(),
      open_edges: () => new Uint32Array([0, 1]),
      issues: () => [
        {
          kind: () => golf.MeshIssueKind.FaceNotMeshed,
          message: () => 'no domain',
          debug_face_keys: () => [golf.VolatileRecordKey.parse(failing)],
          free: () => {},
        },
      ],
    }),
  }) as GolfPart;
  const result = meshByFace(stub, 0.12, 15);
  assert.equal(result.faces.length, 6);
  assert.equal(result.warnings.length, 1);
  assert.ok(result.warnings[0].includes(failing));
  assert.equal(result.closed, true, 'mesh issues do not change solid ownership');
  assert.deepEqual(result.openings, Float32Array.from(real.points().slice(0, 6)));
  real.free();
  box.free();
});

test('a sheet has no cap even when its mesh is closed', () => {
  const box = golf.Part.cuboid(10, 10, 10);
  const bodies = box.bodies();
  const [body] = bodies.to_array();
  body.into_sheet(box).free();
  assert.equal(meshByFace(box, 0.12, 15).closed, false);
  body.free();
  bodies.free();
  box.free();
});

test("a cylinder's normals point straight out from its axis, with no bands", () => {
  const { faces } = meshByFace(golf.Part.cylinder(4, 20), 0.12, 15);
  const side = faces.find((face) => face.positions.length / 3 > 30);
  assert.ok(side);
  let worst = 0;
  for (let i = 0; i < side.positions.length; i += 3) {
    const [x, y] = [side.positions[i], side.positions[i + 1]];
    const radial = (x * side.normals[i] + y * side.normals[i + 1]) / Math.hypot(x, y);
    worst = Math.max(worst, (Math.acos(Math.min(1, radial)) * 180) / Math.PI);
  }
  // Averaged triangle normals lean up to 4.8° round this axis.
  assert.ok(worst < 0.5, `${worst}°`);
});
