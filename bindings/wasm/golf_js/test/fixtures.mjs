// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The parts of oss/golf/comparisons/fixtures.py, written with golf_js, against build123d's results
// on OCCT in comparisons/reference.json. Also checks that errors carry their kind and entities, that
// values passed in lists stay usable, and that a panic throws an error and leaves the module usable.
//
//     node fixtures.mjs PACKAGE_DIR REFERENCE_JSON BORROW_FIXTURE PANIC_FIXTURE
//
// Exits with 1 if a fixture not known to differ differs, or a known one matches.

import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";

const [packageDir, referencePath, borrowDir, panicDir, splitFixturePath] = process.argv.slice(2);
const require = createRequire(import.meta.url);
const g = require(join(packageDir, "golf_js.js"));

// Each instance of the module makes parts in a fresh build of its own.
{
  const modulePath = require.resolve(join(packageDir, "golf_js.js"));
  delete require.cache[modulePath];
  const second = require(modulePath);
  delete require.cache[modulePath];
  const [first, other] = [g, second].map((m) => m.Part.cuboid(1, 1, 1).revision_id().split("."));
  if (!/^[0-9a-f]{48}$/.test(first[0]) || first[0] === other[0]) {
    throw new Error(`two instances share a build: ${first[0]} ${other[0]}`);
  }
}
const reference = JSON.parse(readFileSync(referencePath, "utf8")).fixtures;

const probe = createRequire(import.meta.url)(join(borrowDir, "borrow_fixture.js"));
const location = new probe.Location(7);
if (probe.position() !== 0 || probe.position(location) !== 7 || probe.position(location) !== 7) {
  throw new Error("optional location was lost");
}
const panics = createRequire(import.meta.url)(join(panicDir, "panic_fixture.js"));
const before = new panics.Counter(1);
// A second panic is reported as the first is: the module starts again after each.
for (const message of ["first failure", "second failure"]) {
  try {
    panics.fail(message);
    throw new Error("the panic was not thrown");
  } catch (error) {
    const text = String(error.message);
    if (!text.startsWith("golf panicked at ") || !text.endsWith(message)) throw error;
  }
  if (new panics.Counter(4).step() !== 5) throw new Error("the module did not start again");
}
try {
  before.step();
  throw new Error("an object from before the panic was used");
} catch (error) {
  if (!String(error.message).includes("stale object")) throw error;
}

const firstBox = g.Part.cuboid(1, 1, 1);
const secondBox = g.Part.cuboid(1, 1, 1);
const block = g.Part.cuboid(4, 4, 4);
const [originalBody] = block.bodies().to_array();
if (!originalBody.debug_record_key().text().startsWith("Body(")) throw new Error("missing body id");
function refusedBody(part, kind) {
  try {
    originalBody.colour(part);
  } catch (error) {
    if (error.kind === kind && error.debug_record_keys.map(key => key.text()).includes(originalBody.debug_record_key().text())) return;
    throw error;
  }
  throw new Error("a split or foreign body was accepted as one body");
}
refusedBody(block.fork(), "WrongPart");
block.cut(g.Part.cuboid(1, 8, 8));
const bodies = block.bodies().to_array();
if (bodies.length !== 2 || bodies[0].debug_record_key().text() === bodies[1].debug_record_key().text()) throw new Error("split lost a body");
if (originalBody.resolve(block).length !== 2) throw new Error("the split body lost a piece");
const chosen = block.fork();
const chosenBodies = new g.BodyList();
chosenBodies.push(chosen.bodies().get(0));
chosen.set_product(chosenBodies, new g.SheetList(), new g.WireframeList());
if (chosen.product_is_automatic() || chosen.product_bodies().length !== 1
    || chosen.bodies().length !== 2) {
  throw new Error("the chosen product is not the one body");
}
chosen.set_automatic_product();
if (!chosen.product_is_automatic() || chosen.product_bodies().length !== 2) {
  throw new Error("the automatic product is not both bodies");
}
refusedBody(block, "Ambiguous");
function checkText(result, ...handles) {
  for (const handle of handles) {
    if (String(handle) !== handle.stable_id() || !String(result).includes(handle.stable_id())) {
      throw new Error("missing stable identity in " + String(result));
    }
  }
}
{
  const p = g.Part.empty();
  const sketch = g.Sketch.rectangle(p, 10, 20);
  const chain = g.Chain.polyline(p, [0, 0, 1, 1]);
  const [region] = sketch.extrude(p, 5).regions().to_array();
  checkText(sketch, sketch);
  checkText(chain, chain);
  checkText(region, region.body());
  const sheet = g.Part.cuboid(1, 1, 1);
  const [skin] = sheet.bodies().get(0).into_sheet(sheet).sheets().to_array();
  checkText(skin, skin);
  const a = g.Part.cuboid(10, 20, 30);
  const b = a.fork();
  const [match] = a.match_faces(b);
  if (!String(match).includes(a.faces().get(0).stable_id().split("@")[1])) throw new Error("missing match history");
  b.move_by(g.Location.translation(5, 0, 0));
  const pieces = a.pieces(b);
  const [piece] = pieces.pieces();
  const [shared] = pieces.shared();
  checkText(piece, piece.body());
  checkText(shared, shared.a(), shared.b());
  const [source] = a.diff(b, 1, 15, "mesh").removed()[0].part_with_sources().sources();
  checkText(source, source.face());
  b.move_by(g.Location.translation(20, 0, 0));
  const distance = a.distance_to(b);
  checkText(distance, ...distance.faces().to_array());
}
const firstFace = firstBox.faces().get(0);
const secondFace = secondBox.faces().get(0);
for (const handle of [firstFace, firstBox.edges().get(0), firstBox.vertices().get(0), firstBox.bodies().get(0)]) {
  if (String(handle) !== handle.stable_id()) throw new Error("handle text differs from its stable id");
}
{
  // A list keeps its order and repeats, and shows one history once or every stable ID in full.
  const history = (face) => face.stable_id().split("@").slice(1).join("@");
  const number = (face) => "#" + face.stable_id().split("#")[1].split("@")[0];
  const repeated = new g.FaceList();
  for (const face of [firstFace, firstBox.faces().get(1), firstFace]) repeated.push(face);
  const oneHistory = `FaceList([${repeated.to_array().map(number).join(", ")}], history=${history(firstFace)})`;
  const mixed = new g.FaceList();
  for (const face of [secondFace, firstFace, secondFace]) mixed.push(face);
  const everyId = `FaceList([${mixed.to_array().map((f) => f.stable_id()).join(", ")}])`;
  if (String(repeated) !== oneHistory || String(mixed) !== everyId || String(new g.FaceList()) !== "FaceList([])") {
    throw new Error(`list text: ${repeated}, ${mixed}, ${new g.FaceList()}`);
  }
}
if (firstFace.equals(secondFace) || !firstFace.equals(firstBox.debug_face_by_record_key(firstFace.debug_record_key()))) {
  throw new Error("handle equality lost its stream or entity");
}
firstFace.distance_to(firstBox, secondFace, secondBox);
if (secondFace.area(secondBox) <= 0 || secondBox.num_faces() !== 6) {
  throw new Error("optional part was lost");
}

// How near golf's measurements must be to build123d's, as compare.py has them.
const RELATIVE = 1e-9;
const CENTRE = 1e-8;
const BOX = 1e-6;
// Fixtures whose swept surfaces or blends' corners OCCT approximates, with how near its
// measurements are, relative for volume and area and in millimetres for the centre and box, as in
// compare.py; their edges are compared by number alone.
const APPROXIMATE = {
  helical_spring: [1e-5, 1e-4],
  helical_vane: [1e-5, 1e-4],
  spline_blade: [1e-4, 1e-3],
  spline_arm: [1e-4, 1e-3],
  mirrored_spring: [1e-5, 1e-4],
  bladed_disc: [1e-4, 1e-3],
  clip_arm: [1e-4, 1e-3],
  rounded_split_ring_top: [1e-7, 1e-6],
};
// Fixtures whose results differ from OCCT's, in order, as in compare.py.
const KNOWN = ["crossed_cylinders", "three_section_loft", "filleted_cylinder_rim", "filleted_thin_cylinder_rim"];

const at = (x, y, z) => g.Location.translation(x, y, z);
// A new part holding what `make` adds to it.
const built = (make) => {
  const part = g.Part.empty();
  make(part);
  return part;
};
const helicalSpring = () => {
  const path = g.Path.helix(2, 6, 3, [0, 0, 0], [0, 0, 1]);
  return built((p) =>
    g.Sketch.circle(p, 0.4)
      .place_on(p, across(path, [1, 0, 0]))
      .sweep(p, path, g.FrameMode.Frenet),
  );
};
// The plane across the path at its start, with its x along `x`, as build123d's
// Plane(path @ 0, x_dir=x, z_dir=path % 0).
const across = (path, x) => new g.Plane(path.start(), x, path.start_direction());
const cuboid = (x, y, z, at) => g.Part.cuboid(x, y, z, at);
const list = (List, items) => {
  const l = new List();
  for (const item of items) l.push(item);
  return l;
};
{
  const p = g.Part.empty();
  const arc = g.SketchCurve.arc_between([1, 0], [0, 1], [0, 0], true);
  const sketch = g.Sketch.from_curves(p, list(g.SketchCurveList, [arc, g.SketchCurve.line([0, 1], [1, 0])]));
  const areaRounding = 1e-12;
  if (Math.abs(sketch.area(p) - (3 * Math.PI / 4 + 0.5)) > areaRounding) throw new Error("wrong arc sweep");
  try {
    g.SketchCurve.arc_between([1, 0], [0, 2], [0, 0], false);
    throw new Error("accepted unequal radii");
  } catch (error) {
    if (error.kind !== "InvalidArgument") throw error;
  }
}
{
  const p = g.Part.cylinder(3, 5);
  const caps = p.faces().parallel_to(p, g.Axis.Z);
  const walls = p.faces().of_kind(p, g.SurfaceKind.Cylinder);
  const rims = p.edges().between(p, caps, walls);
  if (rims.length !== 2 || rims.between(p, walls, walls).length !== 0) throw new Error("wrong shared edges");
}
{
  const p = g.Part.cuboid(20, 20, 30);
  const top = g.Location.translation(0, 0, 15);
  const bottom = g.Location.translation(0, 0, -15).mul(g.Location.rotation(180, 0, 0));
  const holes = p.hole(list(g.LocationList, [top, bottom]), 2.5, 10, 118);
  for (const i of [0, 1]) {
    const walls = holes.bore_faces(i);
    const rim = holes.entry_rim(i);
    if (holes.faces(i).length !== 2 || walls.length !== 1 || !rim) throw new Error("missing drill geometry");
    const tap = p.thread(walls, "M6", 8, undefined, undefined, undefined, rim).groups()[0].thread();
    if (!tap.faces(p).get(0).equals(walls.get(0))) throw new Error("thread on the wrong bore");
  }
  try {
    p.hole(list(g.LocationList, [top]), 1, 5, 180);
    throw new Error("accepted a flat drill point");
  } catch (error) {
    if (error.kind !== "InvalidArgument") throw error;
  }
}
const draftedRoundedBox = () => {
  const part = built((p) => g.Sketch.rounded_rectangle(p, 20, 12, 3).extrude(p, 5));
  part.draft(part.faces().filter_out(part, g.Filter.parallel(g.Axis.Z)), g.Plane.XY, 3);
  return part;
};
const circles = (part) => part.edges().filter_by(part, g.Filter.curve(g.CurveKind.Circle));
const topFace = (part) => {
  const sorted = part.faces().sort_by(part, g.SortBy.axis(g.Axis.Z));
  return list(g.FaceList, [sorted.get(sorted.length - 1)]);
};
// The face of a line from a to b, an arc from b through c to d and a line from d back to a, less
// the circle about hole of radius r, added to part p.
const arcWithHole = (p, a, b, c, d, hole, r) =>
  g.Sketch.from_curves(
    p,
    list(g.SketchCurveList, [g.SketchCurve.line(a, b), g.SketchCurve.arc_through(b, c, d), g.SketchCurve.line(d, a)]),
  ).cut(p, g.Sketch.circle(p, r).translate(p, ...hole));
const arc = () => g.Path.arc([0, 0, 0], [0, 0, 1], [20, 0, 0], 90);
const circleToSquare = () =>
  built((p) =>
    p.loft(list(g.SketchList, [g.Sketch.circle(p, 4), g.Sketch.rectangle(p, 6, 6).move_by(p, at(0, 0, 10))])),
  );

const fixtures = {
  box: () => cuboid(10, 20, 30),
  cylinder: () => g.Part.cylinder(5, 12),
  sphere: () => g.Part.sphere(7),
  cone: () => g.Part.cone(6, 2, 10),
  torus: () => g.Part.torus(10, 3),
  placed_box: () => cuboid(4, 5, 6, at(5, -3, 2).mul(g.Location.rotation(30, 0, 45))),
  extruded_rectangle: () => built((p) => g.Sketch.rectangle(p, 8, 5).extrude(p, 3)),
  extruded_circle: () => built((p) => g.Sketch.circle(p, 4).extrude(p, 10)),
  extruded_hexagon: () => built((p) => g.Sketch.regular_polygon(p, 5, 6).extrude(p, 2)),
  revolved_profile: () =>
    built((p) => g.Sketch.rectangle(p, 2, 4).translate(p, 6, 0).place_on(p, g.Plane.XZ).revolve(p, g.Axis.Z, 360)),
  revolved_quarter: () =>
    built((p) => g.Sketch.rectangle(p, 2, 4).translate(p, 6, 0).place_on(p, g.Plane.XZ).revolve(p, g.Axis.Z, 90)),
  box_minus_cylinder: () => {
    const cutPart = cuboid(10, 20, 30);
    cutPart.cut(g.Part.cylinder(4, 30));
    return cutPart;
  },
  union_of_boxes: () => {
    const joined = cuboid(10, 10, 10);
    joined.fuse(cuboid(10, 10, 10, at(5, 5, 5)));
    return joined;
  },
  sphere_and_box: () => {
    const part = g.Part.sphere(6);
    part.intersect(cuboid(8, 8, 8));
    return part;
  },
  plate_with_holes: () => {
    let plate = cuboid(40, 30, 4);
    const pin = g.Part.cylinder(2, 4);
    for (const x of [-12, 0, 12]) {
      for (const y of [-8, 8]) {
        const tool = pin.fork();
        tool.move_by(at(x, y, 0));
        plate.cut(tool);
      }
    }
    return plate;
  },
  crossed_cylinders: () => {
    const c = g.Part.cylinder(3, 20);
    const placed = c.fork();
    placed.move_by(g.Location.rotation(90, 0, 0));
    c.fuse(placed);
    return c;
  },
  touching_boxes: () => {
    const joined = cuboid(10, 10, 10);
    joined.fuse(cuboid(10, 10, 10, at(10, 0, 0)));
    return joined;
  },
  boss_on_box: () => {
    const joined = cuboid(10, 10, 10);
    joined.fuse(cuboid(4, 4, 4, at(0, 0, 7)));
    return joined;
  },
  pocketed_box: () => {
    const cutPart = cuboid(10, 10, 10);
    cutPart.cut(cuboid(4, 4, 4, at(0, 0, 3)));
    return cutPart;
  },
  slotted_box: () => {
    const cutPart = cuboid(10, 10, 10);
    cutPart.cut(cuboid(4, 20, 4, at(0, 0, 3)));
    return cutPart;
  },
  filleted_box: () => {
    const part = cuboid(10, 10, 10);
    part.fillet(part.edges(), 1);
    return part;
  },
  filleted_vertical_edges: () => {
    const part = cuboid(10, 20, 5);
    part.fillet(part.edges().filter_by(part, g.Filter.parallel(g.Axis.Z)), 2);
    return part;
  },
  chamfered_box: () => {
    const part = cuboid(10, 10, 10);
    part.chamfer(part.edges().highest(part, g.Axis.Z), 1);
    return part;
  },
  offset_box: () => {
    const part = cuboid(10, 10, 10);
    part.offset(1);
    return part;
  },
  shelled_box: () => {
    const part = cuboid(10, 10, 10);
    part.shell(1, topFace(part));
    return part;
  },
  drafted_box: () => {
    const part = cuboid(10, 10, 10);
    const sides = part.faces().filter_out(part, g.Filter.parallel(g.Axis.Z));
    part.draft(sides, g.Plane.XY.offset(-5), 5);
    return part;
  },
  lofted_circle_to_square: () => circleToSquare(),
  swept_circle: () =>
    built((p) =>
      g.Sketch.circle(p, 2)
        .place_on(p, g.Plane.YZ.moved(at(20, 0, 0)))
        .sweep(p, arc()),
    ),
  box_with_void: () => {
    const cutPart = cuboid(10, 10, 10);
    cutPart.cut(cuboid(4, 4, 4));
    return cutPart;
  },
  three_section_loft: () =>
    built((p) =>
      p.loft(
        list(g.SketchList, [
          g.Sketch.circle(p, 4),
          g.Sketch.circle(p, 2).move_by(p, at(0, 0, 5)),
          g.Sketch.circle(p, 3).move_by(p, at(0, 0, 10)),
        ]),
      ),
    ),
  sweep_off_path_start: () =>
    built((p) =>
      g.Sketch.circle(p, 2)
        .translate(p, 0, 1)
        .place_on(p, g.Plane.YZ.moved(at(20, 0, 0)))
        .sweep(p, arc()),
    ),
  stepped_shell: () => {
    const part = cuboid(20, 10, 10);
    part.fuse(cuboid(10, 10, 5, at(-5, 0, 7.5)));
    part.shell(1, topFace(part));
    return part;
  },
  fillet_beside_arc: () => {
    const part = cuboid(10, 6, 5, at(0, -0.5, 0));
    part.fuse(g.Part.cylinder(5, 5, at(0, 2.5, 0).mul(g.Location.rotation(0, 0, 90))));
    const front = part
      .edges()
      .filter_by(part, g.Filter.parallel(g.Axis.X))
      .to_array()
      .filter((e) => e.centre(part)[1] < -3 && e.centre(part)[2] > 2);
    part.fillet(list(g.EdgeList, front), 1);
    return part;
  },
  filleted_hole_rims: () => {
    const part = cuboid(40, 30, 10);
    part.cut(g.Part.cylinder(6, 10));
    part.fillet(circles(part), 1.5);
    return part;
  },
  filleted_cylinder_rim: () => {
    const part = g.Part.cylinder(3.6, 10);
    part.fillet(circles(part).highest(part, g.Axis.Z), 2);
    return part;
  },
  filleted_thin_cylinder_rim: () => {
    const part = g.Part.cylinder(0.65, 4);
    part.fillet(circles(part).highest(part, g.Axis.Z), 0.6);
    return part;
  },
  chamfered_cylinder_rims: () => {
    const part = g.Part.cylinder(3, 5);
    part.chamfer(circles(part), 1);
    return part;
  },
  filleted_cone_rim: () => {
    const part = g.Part.cone(6, 2, 10);
    part.fillet(circles(part).lowest(part, g.Axis.Z), 1);
    return part;
  },
  filleted_rounded_box_top: () => {
    const part = built((p) => g.Sketch.rounded_rectangle(p, 20, 12, 3).extrude(p, 5));
    part.fillet(part.edges().highest(part, g.Axis.Z), 1);
    return part;
  },
  chamfered_slot_top: () => {
    const part = built((p) => g.Sketch.slot_overall(p, 12, 4).extrude(p, 5));
    part.chamfer(part.edges().highest(part, g.Axis.Z), 0.5);
    return part;
  },
  rounded_ring_ends: () => {
    const part = built((p) =>
      g.Sketch.rectangle(p, 4, 4).translate(p, 8, 2).place_on(p, g.Plane.XZ).revolve(p, g.Axis.Z, 90),
    );
    const upright = part.edges().filter_by(part, g.Filter.parallel(g.Axis.Z));
    const groups = upright.group_by(part, g.SortBy.DISTANCE);
    part.fillet_cut(groups[groups.length - 1], 1);
    return part;
  },
  rounded_split_ring_top: () => {
    let ring = g.Part.cylinder(5, 3);
    ring.cut(g.Part.cylinder(4, 3));
    ring.cut(cuboid(2.5, 1, 5, at(4.75, 0, 0)));
    ring.fillet_cut(ring.edges().highest(ring, g.Axis.Z), 0.2);
    return ring;
  },
  drafted_rounded_box: () => draftedRoundedBox(),
  shelled_rounded_slot: () => {
    let part = built((p) => g.Sketch.slot_overall(p, 20, 8).extrude(p, 5));
    part.fillet(part.edges().highest(part, g.Axis.Z), 1);
    part.shell(0.5, part.faces().lowest(part, g.Axis.Z));
    return part;
  },
  shelled_drafted_box_rounded_top: () => {
    let part = draftedRoundedBox();
    part.shell(1, part.faces().lowest(part, g.Axis.Z));
    part.fillet(part.edges().highest(part, g.Axis.Z), 0.8);
    return part;
  },
  offset_rounded_cylinder: () => {
    const part = g.Part.cylinder(3, 5);
    part.fillet(part.edges().highest(part, g.Axis.Z), 1);
    part.offset(0.5);
    return part;
  },
  mirrored_rounded_box: () => {
    let part = built((p) => g.Sketch.rounded_rectangle(p, 20, 12, 3).extrude(p, 5));
    part.fillet(part.edges().highest(part, g.Axis.Z), 1);
    part.move_by(at(5, 3, 0));
    part.mirror_by(g.Plane.YZ);
    return part;
  },
  mirrored_loft: () => {
    const placed = circleToSquare();
    placed.move_by(at(3, 2, 0));
    placed.mirror_by(g.Plane.XZ);
    return placed;
  },
  mirrored_drafted_box: () => {
    const placed = draftedRoundedBox();
    placed.move_by(at(2, 1, 0));
    placed.mirror_by(g.Plane.XY);
    return placed;
  },
  filleted_boss_foot: () => {
    const part = cuboid(10, 10, 2);
    part.fuse(g.Part.cylinder(2, 5, at(0, 0, 2.5)));
    part.fillet(circles(part).lowest(part, g.Axis.Z), 1);
    return part;
  },
  helical_spring: () => helicalSpring(),
  mirrored_spring: () => {
    const placed = helicalSpring();
    placed.move_by(at(5, 0, 0));
    placed.mirror_by(g.Plane.YZ);
    return placed;
  },
  bladed_disc: () => {
    const path = g.Path.spline([4, 0, 1.5, 7, -2.5, 1.5, 10, -7, 1.5]);
    const blade = built((p) =>
      g.Sketch.rectangle(p, 3, 0.5)
        .translate(p, 1.5, 0)
        .place_on(p, across(path, [0, 0, 1]))
        .sweep(p, path),
    );
    let disc = g.Part.cylinder(14, 1.5, at(0, 0, 0.75));
    for (let i = 0; i < 3; i++) {
      const tool = blade.fork();
      tool.move_by(g.Location.rotation(0, 0, 120 * i));
      disc.fuse(tool);
    }
    return disc;
  },
  clip_arm: () => {
    const ring = g.Part.cylinder(4.2, 6);
    ring.cut(g.Part.cylinder(3.6, 6));
    ring.move_by(at(0, 0, 111));
    const path = g.Path.spline(
      [4.05, 0, 113.5, 4.65, 0, 106, 5.4, 0, 95, 4.9, 0, 86, 4.85, 0, 81],
      [0, 0, -1, 0, 0, -1],
    );
    const arm = built((p) =>
      g.Sketch.rectangle(p, 0.6, 2.4)
        .place_on(p, across(path, [1, 0, 0]))
        .sweep(p, path),
    );
    const pad = g.Part.cylinder(
      0.55,
      2.4,
      at(4.55, 0, 81)
        .mul(g.Location.rotation(90, 0, 0))
        .mul(g.Location.rotation(0, 0, 45)),
    );
    ring.fuse(arm);
    ring.fuse(pad);
    return ring;
  },
  helical_vane: () => {
    const path = g.Path.helix(60, 12, 6, [0, 0, -6], [0, 0, 1]);
    const [x, y] = path.start();
    return built((p) =>
      g.Sketch.rectangle(p, 2, 0.6)
        .place_on(p, across(path, [x, y, 0]))
        .sweep(p, path, g.FrameMode.Frenet),
    );
  },
  spline_blade: () => {
    const path = g.Path.spline([8, 0, 1.5, 14, -5, 1.5, 20, -14, 1.5]);
    return built((p) =>
      g.Sketch.rectangle(p, 6, 1)
        .place_on(p, across(path, [0, 0, 1]))
        .sweep(p, path),
    );
  },
  spline_arm: () => {
    const path = g.Path.spline([4, 0, 50, 4.6, 0, 44, 6, 0, 30, 5.5, 0, 20], [0, 0, -1, 0, 0, -1]);
    return built((p) =>
      g.Sketch.rectangle(p, 0.6, 2.4)
        .place_on(p, across(path, [1, 0, 0]))
        .sweep(p, path),
    );
  },
  extruded_arc_with_hole: () =>
    built((p) => arcWithHole(p, [0, 0], [10, 0], [13, 5], [10, 10], [7, 3], 1.5).extrude(p, 2)),
  extruded_full_arc_both_ways: () =>
    built((p) =>
      g.Sketch.from_curves(p, list(g.SketchCurveList, [g.SketchCurve.arc([1, 2], [4, 2], 360)])).extrude_both_ways(
        p,
        5,
      ),
    ),
  extruded_downwards: () => built((p) => g.Sketch.circle(p, 2).place_on(p, g.Plane.XY.offset(2)).extrude(p, -4)),
  tilted_arc_with_hole_cut_from_box: () => {
    const plane = new g.Plane([3, -2, 5], [1, 1, 0], [-1, 1, 2]);
    const cutter = built((p) =>
      arcWithHole(p, [-3, -3], [3, -3], [5, 0], [3, 3], [1, 0], 0.8)
        .place_on(p, plane)
        .extrude_both_ways(p, 2.5),
    );
    const cutPart = cuboid(14, 14, 14);
    cutPart.cut(cutter);
    return cutPart;
  },
  joined_and_intersected_extrusions: () => {
    const slab = built((p) => g.Sketch.rectangle(p, 10, 6).extrude(p, 4));
    const post = built((p) =>
      g.Sketch.circle(p, 2).translate(p, 2, 0).place_on(p, g.Plane.XY.offset(-1)).extrude(p, 8),
    );
    slab.fuse(post);
    slab.intersect(g.Part.sphere(7, at(0, 0, 1)));
    return slab;
  },
};

const SURFACES = {
  [g.SurfaceKind.Plane]: "PLANE",
  [g.SurfaceKind.Cylinder]: "CYLINDER",
  [g.SurfaceKind.Cone]: "CONE",
  [g.SurfaceKind.Sphere]: "SPHERE",
  [g.SurfaceKind.Torus]: "TORUS",
  [g.SurfaceKind.Revolution]: "REVOLUTION",
  [g.SurfaceKind.Extrusion]: "EXTRUSION",
  [g.SurfaceKind.Loft]: "BSPLINE",
  [g.SurfaceKind.Sweep]: "BSPLINE",
  [g.SurfaceKind.Offset]: "OFFSET",
  [g.SurfaceKind.Nurbs]: "BSPLINE",
};
const CURVES = {
  [g.CurveKind.Line]: "LINE",
  [g.CurveKind.Circle]: "CIRCLE",
  [g.CurveKind.Ellipse]: "ELLIPSE",
  [g.CurveKind.Nurbs]: "BSPLINE",
  [g.CurveKind.Helix]: "HELIX",
};

function counted(part, shapes, names) {
  const counts = {};
  for (const s of shapes.to_array()) {
    const name = names[s.kind(part)] ?? "OTHER";
    counts[name] = (counts[name] ?? 0) + 1;
  }
  return JSON.stringify(Object.fromEntries(Object.entries(counts).sort()));
}

function differences(part, name, theirs) {
  const [relative, apart] = APPROXIMATE[name] ?? [RELATIVE, null];
  const centre = apart ?? CENTRE;
  const boxAllowed = apart ?? BOX;
  const found = [];
  for (const [key, ours] of [
    ["volume", part.volume()],
    ["area", part.area()],
  ]) {
    if (Math.abs(ours - theirs[key]) > relative * Math.max(Math.abs(theirs[key]), 1)) {
      found.push(`${key} ${ours} against ${theirs[key]}`);
    }
  }
  const box = part.bounding_box();
  for (const [key, allowed, ours, b] of [
    ["centre", centre, part.centre(), theirs.centre],
    ["box min", boxAllowed, box.min(), theirs.box[0]],
    ["box max", boxAllowed, box.max(), theirs.box[1]],
  ]) {
    if (ours.some((x, i) => Math.abs(x - b[i]) > allowed)) {
      found.push(`${key} ${ours} against ${b}`);
    }
  }
  const sorted = (o) => JSON.stringify(Object.fromEntries(Object.entries(o).sort()));
  for (const [key, ours, names] of [
    ["faces", part.faces(), SURFACES],
    ["edges", part.edges(), CURVES],
  ]) {
    const total = (o) => Object.values(o).reduce((a, b) => a + b, 0);
    const differ =
      key === "edges" && apart !== null
        ? total(JSON.parse(counted(part, ours, names))) !== total(theirs[key])
        : counted(part, ours, names) !== sorted(theirs[key]);
    if (differ) {
      found.push(`${key} ${counted(part, ours, names)} against ${sorted(theirs[key])}`);
    }
  }
  if (part.validate().length > 0) found.push("issues");
  return found;
}

const failures = [];
const differing = [];
for (const [name, build] of Object.entries(fixtures)) {
  let found;
  try {
    found = differences(build(), name, reference[name]);
  } catch (e) {
    found = [`error: ${e.message}`];
  }
  if (found.length > 0) {
    differing.push(name);
    console.log(`${name}:\n    ${found.join("\n    ")}`);
  }
}
if (JSON.stringify(differing) !== JSON.stringify(KNOWN)) {
  failures.push(`differing fixtures ${differing}, expected ${KNOWN}`);
}
const missing = Object.keys(reference).filter((n) => !(n in fixtures));
if (missing.length > 0) failures.push(`fixtures of reference.json not here: ${missing}`);

const unpainted = cuboid(1, 2, 3);
const oldKey = unpainted.revision_id();
const oldFace = unpainted.faces().get(0);
const result = unpainted.set_face_colour(oldFace, [1, 0, 0]);
if (result !== undefined || unpainted.revision_id() === oldKey || !unpainted.faces().debug_record_keys().map((key) => key.text()).includes(oldFace.debug_record_key().text())
    || JSON.stringify(unpainted.debug_record().changed_keys().map(k=>k.text())) !== JSON.stringify([oldFace.debug_record_key().text()])) {
  failures.push("recolouring must advance the part and report the selected face under its existing id");
}

// An error carries its kind, operation and entities.
const invalidFillet = cuboid(1, 2, 3);
const filletEdges = invalidFillet.edges();
try {
  invalidFillet.fillet(filletEdges, -1);
  failures.push("a fillet with a negative radius was accepted");
} catch (e) {
  const got = JSON.stringify([e.name, e.kind, e.operation, e.debug_record_keys.map(key => key.text())]);
  const expected = JSON.stringify(["GolfError", "InvalidArgument", "fillet", filletEdges.debug_record_keys().map((key) => key.text())]);
  if (got !== expected) failures.push(`error ${got}, expected ${expected}`);
}

const selfTool = cuboid(2, 2, 2);
const volume = selfTool.volume();
const selfResult = selfTool.intersect(selfTool);
if (!(selfResult instanceof g.BooleanEdit) || selfTool.volume() !== volume) {
  failures.push("intersecting a part with itself must preserve its volume");
}

// Values passed in a list stay usable, and a list can be passed again.
const holes = g.Part.cylinder(1, 4).placed_at(g.Location.grid(10, 10, 2, 2));
const once = cuboid(20, 20, 4);
once.cut_all(list(g.PartList, holes));
const twice = cuboid(20, 20, 4);
twice.cut_all(list(g.PartList, holes));
if (once.volume() !== twice.volume() || holes[0].volume() <= 0) {
  failures.push("a list of parts was not usable twice");
}

const repeated = list(g.PartList, [selfTool, selfTool]);
selfTool.fuse_all(repeated);
const original = repeated.get(0);
original.move_by(at(8, 0, 0));
const again = repeated.to_array();
again[0].move_by(at(-3, 0, 0));
if (selfTool.volume() !== volume || repeated.get(0).bounding_box().min()[0] !== -1) {
  failures.push("repeated tools and forks from a PartList must remain independent");
}

// A stepped hole is found. golf_js draws no images, so the views of features are Python's alone.
const drilled = cuboid(10, 10, 10);
drilled.cut(g.Part.cylinder(1, 4, at(0, 0, 3)));
drilled.cut(g.Part.cylinder(2, 2, at(0, 0, 4)));
if (!drilled.features().holes().get(0)) {
  failures.push("the stepped hole was not found");
}

// Faces of a box apart, sewn: all six close into a solid; five give their sheet back in the error.
{
  const box = g.Part.cuboid(2, 2, 2);
  const apart = box
    .faces()
    .to_array()
    .map((face) => g.Sheet.from_faces(box, list(g.FaceList, [face])));
  const solid = g.Part.sew_solid(list(g.PartList, apart), 1e-3);
  if (solid.num_solids() !== 1 || solid.num_sheets() !== 0 || Math.abs(solid.volume() - 8) > 1e-9) {
    failures.push("six faces of a box did not sew into its solid");
  }
  try {
    g.Part.sew_solid(list(g.PartList, apart.slice(0, 5)), 1e-3);
    failures.push("five faces of a box were sewn into a solid");
  } catch (e) {
    const sheets = e.sheets ?? [];
    if (e.kind !== "Opened" || e.operation !== "sew_solid" || sheets.length !== 1
        || e.part.num_sheets() !== 1 || e.part.num_solids() !== 0
        || sheets[0].faces(e.part).length !== 5 || sheets[0].is_closed(e.part)) {
      failures.push(`sewing an open set gave ${JSON.stringify([e.kind, e.operation, sheets.length])}`);
    }
  }
  const closed = g.Part.sew(list(g.PartList, apart), 1e-3);
  const body = closed.sheets().get(0).into_solid(closed, 1e-3).body();
  if (closed.bodies().get(0).debug_record_key().text() !== body.debug_record_key().text() || closed.num_sheets() !== 0) {
    failures.push("a closed sheet did not become a solid");
  }
  const openPart = g.Part.sew(list(g.PartList, apart.slice(0, 5)), 1e-3);
  const [openSheet] = openPart.sheets().to_array();
  try {
    openSheet.into_solid(openPart, 1e-3);
    failures.push("an open sheet was made a solid");
  } catch (e) {
    const sheets = e.sheets ?? [];
    if (e.kind !== "Opened" || JSON.stringify(e.debug_record_keys.map(key => key.text())) !== JSON.stringify([openSheet.debug_record_key().text()])
        || sheets.length !== 1 || sheets[0].debug_record_key().text() !== openSheet.debug_record_key().text()
        || sheets[0].faces(e.part).length !== 5 || openPart.num_sheets() !== 1) {
      failures.push(`an open sheet into a solid gave ${JSON.stringify([e.kind, e.debug_record_keys.map(key => key.text())])}`);
    }
  }
}

// A count that is negative or not whole is refused, not wrapped round to a large one.
for (const [what, make] of [
  ["regular_polygon", () => g.Sketch.regular_polygon(g.Part.empty(), 5, -1)],
  ["grid", () => g.Location.grid(1, 1, 2.5, 2)],
  ["polar", () => g.Location.polar(1, -3, 0, 360, false)],
]) {
  try {
    make();
    failures.push(`${what} accepted a count that is not one`);
  } catch (e) {
    const got = JSON.stringify([e.name, e.kind, e.operation]);
    const expected = JSON.stringify(["GolfError", "InvalidArgument", what]);
    if (got !== expected) failures.push(`error ${got}, expected ${expected}`);
  }
}

// An ambiguous automatic alignment warns once, where the comparison is made, and keeps the same
// issue; reading it, an explicit transform and errors of the new kinds do not warn.
{
  const warned = [];
  const warn = console.warn;
  console.warn = (...args) => warned.push(args.join(" "));
  let matches;
  try {
    const plate = g.Part.cuboid(40, 30, 10);
    matches = plate.compare_entities(g.Part.cuboid(40, 30, 10));
    matches.issues();
    matches.ambiguous();
    plate.compare_entities(g.Part.cuboid(40, 30, 10), g.Location.IDENTITY);
    const full = plate.compare_entities(g.Part.cuboid(40, 30, 10), undefined, undefined, false, true);
    if (!full.ambiguous() || warned.pop() !== full.issues()[0].message()) {
      failures.push("freeform alignment did not preserve box symmetry");
    }
    try {
      plate.compare_entities(g.Part.empty());
      failures.push("an automatic alignment with an empty part succeeded");
    } catch (e) {
      if (e.name !== "GolfError" || e.kind !== "Alignment") {
        failures.push(`an empty alignment gave ${JSON.stringify([e.name, e.kind])}`);
      }
    }
  } finally {
    console.warn = warn;
  }
  const issues = matches.issues().map((i) => [i.code(), i.message()]);
  if (!matches.ambiguous() || issues.length !== 1 || issues[0][0] !== "ambiguous_alignment"
      || JSON.stringify(warned) !== JSON.stringify([issues[0][1]])) {
    failures.push(`an ambiguous alignment warned ${JSON.stringify(warned)} with ${JSON.stringify(issues)}`);
  }
}

// `undefined` takes the transform's and tolerance's defaults before `all_owners`; a sliver the
// tolerance cannot decide throws an `IncompleteMatch` error naming the looked-up face.
{
  const pinned = () => {
    const parts = new g.PartList();
    parts.push(g.Part.cuboid(20, 20, 10));
    parts.push(g.Part.cylinder(2, 10, g.Location.translation(30, 0, 0)));
    return g.Part.union(parts);
  };
  const [before, after] = [pinned(), pinned()];
  const pins = new g.FaceList();
  for (const face of before.faces().to_array()) {
    if (face.kind(before) === g.SurfaceKind.Cylinder) pins.push(face);
  }
  const warn = console.warn;
  console.warn = () => {};
  let every;
  try {
    every = before.compare_entities(after, undefined, undefined, true);
  } finally {
    console.warn = warn;
  }
  if (every.forward_faces(pins).length !== 1) failures.push("all_owners after undefined defaults was lost");
  const block = g.Part.cuboid(10, 10, 10);
  const shifted = g.Part.cuboid(10, 10, 10, g.Location.translation(10 - 5e-4, 0, 0));
  const sliver = block.compare_entities(shifted, g.Location.IDENTITY, 1e-3);
  const top = block.faces().highest(block, g.Axis.Z);
  try {
    sliver.forward_faces(top);
    failures.push("an undecided sliver was looked up");
  } catch (e) {
    const got = JSON.stringify([e.name, e.kind, e.operation, Array.from(e.entities, (face) => face.stable_id())]);
    const expected = JSON.stringify(["GolfError", "IncompleteMatch", "forward_faces", top.stable_ids()]);
    if (got !== expected) failures.push(`sliver lookup gave ${got}, expected ${expected}`);
  }
  const issues = sliver.issues();
  if (sliver.complete() || issues.length !== 2 || issues.some((i) => i.code() !== "sliver" || i.faces().length === 0)) {
    failures.push(`a sliver gave ${JSON.stringify(issues.map((i) => [i.code(), i.side(), i.faces().stable_ids()]))}`);
  }
}

// join_transfer joins a split model index and its part files (as Map or Record) into whole Model
// bytes identical to write_view_transfer, and refuses missing/corrupted parts or invalid arguments.
{
  const fixture = JSON.parse(readFileSync(splitFixturePath, "utf8"));
  const fromBase64 = (text) => new Uint8Array(Buffer.from(text, "base64"));
  const whole = fromBase64(fixture.whole);
  const index = fromBase64(fixture.index);
  const partsRecord = Object.fromEntries(
    Object.entries(fixture.parts).map(([sha, text]) => [sha, fromBase64(text)]),
  );
  const partsMap = new Map(Object.entries(partsRecord));
  const nullProto = Object.assign(Object.create(null), partsRecord);
  const bytesEqual = (a, b) => a.length === b.length && a.every((v, i) => v === b[i]);

  for (const [label, parts] of [
    ["Map", partsMap],
    ["Record", partsRecord],
    ["null-prototype Record", nullProto],
  ]) {
    const joined = g.join_transfer(index, parts);
    if (!bytesEqual(joined, whole)) {
      failures.push(`join_transfer(${label}) bytes differ from write_view_transfer`);
    }
    const imported = g.import_transfer(joined);
    try {
      const importedParts = imported.fork_parts();
      if (importedParts.length !== 4) {
        failures.push(`join_transfer(${label}) imported ${importedParts.length} parts, expected 4`);
      }
      for (const p of importedParts) p.free();
    } finally {
      imported.free();
    }
    const assembly = g.import_assembly(joined);
    try {
      const placed = assembly.iter_placed_parts();
      if (placed.length !== 4) {
        failures.push(`join_transfer(${label}) placed ${placed.length} parts, expected 4`);
      }
      for (const p of placed) p.free();
    } finally {
      assembly.free();
    }
  }

  const shas = Object.keys(partsRecord);
  const expectError = (label, fn, expectedKind) => {
    try {
      fn();
      failures.push(`join_transfer(${label}) succeeded unexpectedly`);
    } catch (error) {
      if (error.kind !== expectedKind) {
        failures.push(`join_transfer(${label}) threw kind ${error.kind}, expected ${expectedKind}: ${error.message}`);
      }
    }
  };
  const missing = new Map(partsMap);
  missing.delete(shas[0]);
  expectError("missing part", () => g.join_transfer(index, missing), "Io");

  const corrupted = new Uint8Array(partsRecord[shas[0]]);
  corrupted[corrupted.length - 1] ^= 0xff;
  expectError("digest mismatch", () => g.join_transfer(index, { ...partsRecord, [shas[0]]: corrupted }), "Io");

  expectError("non-index transfer", () => g.join_transfer(whole, partsMap), "InvalidArgument");
  expectError("invalid parts container", () => g.join_transfer(index, null), "InvalidArgument");
  expectError("non-Uint8Array entry", () => g.join_transfer(index, { ...partsRecord, [shas[0]]: "bad" }), "InvalidArgument");
}

for (const f of failures) console.log(f);
console.log(`${failures.length} failures`);
process.exit(failures.length > 0 ? 1 : 0);
