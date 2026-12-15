// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Writes the surface grid example's model, a turned jet engine with a fan, as a transfer file:
//   make-engine.cjs GOLF_JS OUT
// The nacelle and hub are planes, cones, cylinders and tori, the nose a sphere, the blades boxes.
// Each blade starts inside the hub's cone and is fused into the hub, so its root ends where it
// meets the cone. Its tip stops 1 mm short of the nacelle's inner wall.
const [golfJs, out] = process.argv.slice(2);
const golf = require(require('node:path').resolve(golfJs, 'golf_js.js'));
const turn = (pts, round) => {
  let sketch = golf.Sketch.polygon(Float64Array.from(pts));
  if (round) sketch = sketch.fillet_corners(round);
  return sketch.placed_on(golf.Plane.XZ).revolve(golf.Axis.Z);
};
const nacelle = turn(
  [40, 0, 47, 0, 50, 20, 50, 70, 42, 120, 36, 150, 31, 150, 39, 120, 45, 70, 44, 20],
  1.2,
);
nacelle.set_name('nacelle');
const hub = turn([0, 10, 14, 10, 18, 30, 18, 110, 6, 165, 0, 165]);
hub.set_name('hub');
const nose = golf.Part.sphere(14, golf.Location.translation(0, 0, 12));
hub.fuse(nose);
// The cone's radius is about 16 to 18 mm where the blades cross it, so a root at 12 mm is buried.
// The blades sit half a step off the cone's seam: with a blade on the seam, golf's fuse of the
// last blade left the hub unchanged without an error. A fuse that adds nothing stops the script.
for (let k = 0; k < 14; k++) {
  const blade = golf.Part.cuboid(31, 7, 1.4);
  blade.move_by(golf.Location.translation(27.5, 0, 24).mul(golf.Location.rotation(50, 0, 0)));
  blade.move_by(golf.Location.about(golf.Axis.Z, (360 * (k + 0.5)) / 14));
  const before = hub.volume();
  hub.fuse(blade);
  if (hub.volume() - before < 1) throw new Error(`fusing blade ${k} into the hub added nothing`);
}
const parts = [nacelle, hub];
// Turned to lie along x.
for (const p of parts) p.move_by(golf.Location.rotation(0, -90, 0));
let group = new golf.Group('engine');
for (const p of parts) group = group.with_part(p);
require('node:fs').writeFileSync(out, golf.export_transfer(group, 0.05, 15));
