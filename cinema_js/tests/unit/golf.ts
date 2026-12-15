// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// golf_js for Node (wasm-bindgen --target nodejs, a CommonJS module), for the unit tests.

import { createRequire } from 'node:module';
import type { GolfModule } from '../../src/kernel/golf-types.ts';

export const golf = createRequire(import.meta.url)('../../golf_js/golf_js.js') as GolfModule;

/**
 * A part of colour `colour` holding a 2 mm cube at (x, -6, 0), a line wireframe from (x, -1, 0) to
 * (x, 9, 0) and a point wireframe at (x + 4, 4, 0).
 */
export function wireAndPoint(x: number, colour: number[]) {
  const box = golf.Part.cuboid(2, 2, 2, golf.Location.translation(x, -6, 0));
  const corner = box.vertices().highest(box, golf.Axis.Z).to_array()[0];
  const [cx, cy, cz] = corner.point(box);
  const only = (vertex: typeof corner) => {
    const list = new golf.VertexList();
    list.push(vertex);
    return list;
  };
  // A vertex turned about an axis through it stays a point.
  const axis = new golf.Axis(Float64Array.of(cx, cy, cz), Float64Array.of(0, 0, 1));
  const pointed = box
    .revolve_entities(new golf.FaceList(), new golf.EdgeList(), only(corner), axis, 90)
    .part();
  const corners = pointed.vertices().highest(pointed, golf.Axis.Z);
  const peak = corners.get(0);
  if (!peak) throw new Error('expected a vertex on the revolved point');
  const part = pointed
    .extrude_entities(
      new golf.FaceList(),
      new golf.EdgeList(),
      only(peak),
      Float64Array.of(0, 1, 0),
      10,
    )
    .part();
  peak.free();
  corners.free();
  for (const wireframe of part.wireframes().to_array()) {
    const line = wireframe.edges(part).length > 0;
    wireframe.move_by(
      part,
      line
        ? golf.Location.translation(x - cx, -1 - cy, -cz)
        : golf.Location.translation(x + 4 - cx, 4 - cy, -cz),
    );
  }
  // The cube, the wire and the point all make up the part, so all three are shown.
  part.set_product(part.bodies(), part.sheets(), part.wireframes());
  part.set_colour(Float64Array.from(colour));
  return part;
}
