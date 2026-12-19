// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Builds the parts of parts.py with golf_js and prints what is measured of them, one JSON line
// each, for check.sh to compare with what parts.py prints through golf_py. Also checks what only
// JavaScript has: objects passed in a list stay usable.

import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { resolve } from "node:path";

const g = createRequire(import.meta.url)(resolve(process.argv[2], "golf_js.js"));

const nums = (xs) => Array.from(xs);

function list(List, items) {
  const out = new List();
  for (const item of items) out.push(item);
  return out;
}

function measured(part) {
  const box = part.bounding_box();
  const record = part.debug_record();
  const kinds = part
    .faces()
    .to_array()
    .map((f) => g.SurfaceKind[f.kind(part)]);
  return {
    volume: part.volume(),
    area: part.area(),
    centre: nums(part.centre()),
    box: nums(box.min()).concat(nums(box.max())),
    faces: part.faces().debug_record_keys().map((key) => key.text()),
    kinds,
    edges: part.edges().length,
    issues: part.validate().map((i) => [g.IssueKind[i.kind()], i.message()]),
    meshed: error(() => part.mesh(0.1, 20)),
    made: record === undefined ? null : record.made_keys().length,
  };
}

function error(make) {
  try {
    make();
  } catch (e) {
    if (e.name !== "GolfError") throw e;
    return [e.kind, e.operation, Array.from(e.debug_record_keys.map(key => key.text()))];
  }
  return null;
}

// Each of the first `count` faces of the box, in a part of its own.
function sheetsApart(count) {
  return box
    .faces()
    .to_array()
    .slice(0, count)
    .map((face) => g.Sheet.from_faces(box, list(g.FaceList, [face])));
}

function facesApart(count) {
  return list(g.PartList, sheetsApart(count));
}

function sewnValues() {
  const sheet = g.Part.sew(facesApart(6), 1e-3);
  const solid = g.Part.sew_solid(facesApart(6), 1e-3);
  const closed = g.Part.sew(facesApart(6), 1e-3);
  const body = closed.sheets().get(0).into_solid(closed, 1e-3).body();
  const defaulted = g.Part.sew_solid(facesApart(6));
  const given = g.Part.sew(facesApart(6), g.Tolerance.given(1e-3));
  const picked = g.Part.sew(facesApart(6), g.Tolerance.DEFAULT);
  picked.sheets().get(0).into_solid(picked);
  // `PartList.to_array` gives forks, so the first part's entities come from the array.
  const apart = sheetsApart(6);
  const limited = g.Part.sew_limited(
    list(g.PartList, apart),
    1e-3,
    apart[0].vertices(),
    apart[0].edges(),
  );
  return [
    sheetValues(sheet, sheet.sheets().to_array()),
    [solid.num_solids(), solid.num_sheets(), solid.volume(), solid.faces().length],
    [body.debug_record_key().text(), closed.num_solids(), closed.num_sheets()],
    [defaulted.num_solids(), defaulted.volume(), given.num_sheets(), picked.num_solids()],
    box.match_faces(box.fork()).length,
    [limited.num_sheets(), limited.edges().length, limited.vertices().length],
  ];
}

// Entity lookups between a plate and an independent copy with a groove across its top, and the
// issues of an ambiguous automatic alignment.
function comparisonValues() {
  const plate = g.Part.cuboid(40, 30, 10);
  const grooved = g.Part.cuboid(40, 30, 10);
  grooved.cut(g.Part.cuboid(4, 40, 2, g.Location.translation(0, 0, 5)));
  const top = plate.faces().highest(plate, g.Axis.Z);
  const matches = plate.compare_entities(grooved, g.Location.IDENTITY);
  const forward = matches.forward_faces(top);
  const edges = matches.forward_edges(top.get(0).edges(plate));
  const vertices = matches.forward_vertices(top.get(0).vertices(plate));
  const sides = [matches.unmatched_before(), matches.unmatched_after()];
  const ambiguous = plate.compare_entities(g.Part.cuboid(40, 30, 10));
  return [
    [matches.complete(), matches.ambiguous(), matches.issues().length],
    nums(matches.transform().position()),
    forward.debug_record_keys().map((key) => key.text()),
    matches.reverse_faces(forward).debug_record_keys().map((key) => key.text()),
    [edges.debug_record_keys().map((key) => key.text()), matches.reverse_edges(edges).debug_record_keys().map((key) => key.text())],
    [vertices.debug_record_keys().map((key) => key.text()), matches.reverse_vertices(vertices).debug_record_keys().map((key) => key.text())],
    sides.map((u) => [u.faces().debug_record_keys().map((key) => key.text()), u.edges().debug_record_keys().map((key) => key.text()), u.vertices().debug_record_keys().map((key) => key.text())]),
    error(() => matches.forward_faces(grooved.faces())),
    [ambiguous.ambiguous(), ambiguous.complete(), nums(ambiguous.transform().position())],
    ambiguous.issues().map((i) => [i.code(), i.side(), i.message(), i.faces().debug_record_keys().map((key) => key.text())]),
  ];
}

// A box with a pin beside it as a second body, the box alone its product.
function boxAndPin() {
  const part = g.Part.union(
    list(g.PartList, [g.Part.cuboid(20, 20, 10), g.Part.cylinder(2, 10, g.Location.translation(30, 0, 0))]),
  );
  part.set_product(list(g.BodyList, [part.bodies().get(0)]), new g.SheetList(), new g.WireframeList());
  return part;
}

// Lookups of a body outside the product, without and with `all_owners`, and of a sliver the
// tolerance cannot decide.
function productComparisonValues() {
  const [before, after] = [boxAndPin(), boxAndPin()];
  const pin = list(
    g.FaceList,
    before
      .faces()
      .to_array()
      .filter((face) => face.kind(before) === g.SurfaceKind.Cylinder),
  );
  const products = before.compare_entities(after, g.Location.IDENTITY);
  const every = before.compare_entities(after, g.Location.IDENTITY, g.Tolerance.DEFAULT, true);
  const fitted = before.compare_entities(after, undefined, undefined, true);
  const block = g.Part.cuboid(10, 10, 10);
  const shifted = g.Part.cuboid(10, 10, 10, g.Location.translation(10 - 5e-4, 0, 0));
  const sliver = block.compare_entities(shifted, g.Location.IDENTITY, 1e-3);
  return [
    [before.bodies().length, before.product_bodies().length],
    error(() => products.forward_faces(pin)),
    products.unmatched_after().faces().debug_record_keys().map((key) => key.text()),
    every.forward_faces(pin).debug_record_keys().map((key) => key.text()),
    [fitted.ambiguous(), fitted.forward_faces(pin).debug_record_keys().map((key) => key.text())],
    sliver.complete(),
    sliver
      .issues()
      .map((i) => [i.code(), i.side(), i.faces().debug_record_keys().map((key) => key.text()), i.edges().debug_record_keys().map((key) => key.text()), i.vertices().debug_record_keys().map((key) => key.text())]),
    error(() => sliver.forward_faces(block.faces().highest(block, g.Axis.Z))),
    sliver.forward_faces(block.faces().lowest(block, g.Axis.X)).debug_record_keys().map((key) => key.text()),
  ];
}

function thickenedValues() {
  const [thick] = facesApart(1).to_array();
  thick.thicken(2);
  const [moved] = facesApart(1).to_array();
  moved.offset(2);
  const creased = g.Part.sew(facesApart(2), 1e-3);
  creased.thicken(1);
  return [
    [thick.num_solids(), thick.num_sheets(), thick.volume(), thick.faces().length],
    [moved.num_solids(), moved.num_sheets(), moved.area()],
    [creased.num_solids(), creased.num_sheets(), creased.volume(), creased.faces().length],
  ];
}

/** A new part holding what `make` adds to it. */
function built(make) {
  const part = g.Part.empty();
  make(part);
  return part;
}

/** A 2 by 2 square sheet about the origin, with the sketch it was made from. */
const squareFace = () => built((p) => g.Sketch.rectangle(p, 2, 2).face(p));

/** A 2 by 3 by 4 bracket about the origin, and a unit cube about (12, 0, 0). */
const bracketAndTool = () =>
  g.Part.union(
    list(g.PartList, [g.Part.cuboid(2, 3, 4), g.Part.cuboid(1, 1, 1, g.Location.translation(12, 0, 0))]),
  );

/** The bracket and the cube of `bracketAndTool`, the cube made a sheet. */
function bracketAndSheet() {
  const part = bracketAndTool();
  part.bodies().get(1).into_sheet(part);
  return part;
}

/** The product's mesh, then each body's and sheet's own mesh, then their closed meshes. */
function ownerMeshValues() {
  const part = bracketAndSheet();
  // A mesh's open edges are one flat list of their ends.
  const counted = (m) => [
    [...new Set(m.unique_faces().to_array().map(f=>f.debug_record_key().text()))].sort(),
    m.triangle_face_indices().length,
    m.issues().length,
    m.open_edges().length / 2,
  ];
  const owners = [...part.bodies().to_array(), ...part.sheets().to_array()];
  return [counted(part.mesh(0.1, 20))]
    .concat(owners.map((o) => counted(o.mesh(part, 0.1, 20))))
    .concat(owners.map((o) => counted(o.closed_mesh(part, 0.1, 20))));
}

function splitBracketMesh() {
  const part = bracketAndTool();
  const bracket = part.bodies().get(0);
  part.cut(g.Part.cuboid(0.2, 10, 10));
  return bracket.mesh(part, 0.1, 20);
}

function sheetBoolean(name) {
  const part = squareFace();
  part[name](built((p) => g.Sketch.rectangle(p, 2, 2).translate(p, 1, 1).face(p)));
  return [part.num_sheets(), part.area(), part.faces().debug_record_keys().map((key) => key.text()), part.edges().length];
}

function sheetValues(part, sheets) {
  const one = (s) => {
    const box = s.bounding_box(part);
    return [
      s.debug_record_key().text(),
      s.faces(part).length,
      s.edges(part).length,
      s.vertices(part).length,
      s.area(part),
      s.is_closed(part),
      nums(box.min()).concat(nums(box.max())),
      s.colour(part) ?? null,
    ];
  };
  return [
    part.sheets().to_array().map((s) => s.debug_record_key().text()),
    [part.num_solids(), part.num_sheets(), part.num_wireframes(), part.wireframes().length],
    sheets.map(one),
  ];
}

function diffTotalsValues() {
  const a = g.Part.cuboid(10, 10, 10);
  const b = g.Part.cuboid(12, 10, 10, g.Location.translation(1, 0, 0));
  return ["exact", "mesh"].map((method) => {
    const totals = g.diff(a, b, 0.01, 15, method).totals();
    const row = [totals.added(), totals.removed(), totals.common(), totals.net()];
    if (row[3] !== row[0] - row[1]) throw new Error("net is not added minus removed");
    return row;
  });
}

function refinedDiffValues() {
  const shell = g.Part.sphere(5);
  shell.cut(g.Part.sphere(4.9, g.Location.translation(0.09, 0, 0)));
  const delta = shell.diff(g.Part.empty(), 0.05, 45, "mesh");
  if (delta.chord() !== 0.0125) throw new Error("mesh did not report its refined chord");
  const region = delta.removed()[0].part_with_sources();
  const sources = new Set(region.sources().flatMap((row) =>
    row.sources(0).to_array().map((face) => face.stable_id())));
  const expected = shell.faces().to_array().map((face) => face.stable_id());
  if (sources.size !== expected.length || !expected.every((face) => sources.has(face))) {
    throw new Error("refinement lost a source face");
  }
  return [delta.chord(), delta.deviation(), delta.fallback(), sources.size, delta.totals().removed()];
}

function featureValues(part) {
  const found = part.features();
  if (found.occlusion_status() !== g.FeatureStatus.Complete) throw new Error(found.skipped().join("; "));
  const axis = (a) => [nums(a.origin()), nums(a.direction())];
  const faces = (handles) => handles.to_array().map((face) => [face.debug_record_key().text(), face.area(part)]);
  return {
    thin_walls: found
      .thin_walls()
      .to_array()
      .map((w) => [
        w
          .faces()
          .to_array()
          .map((f) => f.debug_record_key().text()),
        w.thickness(),
        nums(w.nearest_points()),
      ]),
    holes: found
      .holes()
      .to_array()
      .map((h) => [
        axis(h.axis()),
        h.kind(),
        h.diameter(),
        h.depth(),
        h
          .faces()
          .to_array()
          .map((f) => f.debug_record_key().text()),
        h.entry_occluded(),
        h.exit_occluded(),
        h.steps().map((s) => [
          s.kind(),
          s
            .faces()
            .to_array()
            .map((f) => f.debug_record_key().text()),
          s.min_radius() ?? null,
          s.max_radius() ?? null,
          s.depth() ?? null,
          s.tip_angle() ?? null,
          s.half_angle() ?? null,
          s.start(),
          s.length(),
        ]),
        h.thread() === undefined ? null : faces(h.thread().faces()),
      ]),
    threads: found
      .threads()
      .map((t) => [
        g.ThreadKind[t.kind()],
        axis(t.axis()),
        t.major_diameter(),
        t.minor_diameter(),
        faces(t.major_faces()),
        faces(t.minor_faces()),
        faces(t.flanks()),
        faces(t.faces()),
        t.pitch_diameter(),
        g.ThreadSide[t.side()],
        t.hand() === undefined ? null : g.ThreadHand[t.hand()],
        t.pitch(),
        t.starts(),
        t.flank_angle(),
        t.taper(),
        t.length(),
        t.designation(),
        t.cosmetic() === undefined ? null : t.cosmetic().debug_record_key().text(),
      ]),
    pockets: found.pockets().map((p) => [p.region(), faces(p.floors()), nums(p.up()), faces(p.faces())]),
    fillets: found
      .fillets()
      .map((f) => [faces(f.faces()), f.min_radius(), f.max_radius(), f.is_convex(), f.is_concave()]),
    chamfers: found.chamfers().map((c) => [faces(c.faces()), c.width()]),
    blends: found.blends().map((b) => [
      b.fillets().map((f) => [faces(f.faces()), f.min_radius(), f.max_radius(), f.is_convex(), f.is_concave()]),
      b.chamfers().map((c) => [faces(c.faces()), c.width()]),
      faces(b.others()),
      faces(b.faces()),
    ]),
    occluded: found.occluded().map((o) => faces(o.faces())),
    sharp_corners: found.sharp_corners().map((c) => [
      c
        .vertices()
        .to_array()
        .map((v) => [v.debug_record_key().text(), nums(v.point(part))]),
      faces(c.faces()),
      c
        .edges()
        .to_array()
        .map((e) => [e.debug_record_key().text(), e.length(part)]),
    ]),
    skipped: found.skipped(),
    preparation_skipped: found
      .preparation_skipped()
      .map((s) => [g.FeatureStage[s.stage()], s.debug_record_key().text(), s.message()]),
  };
}

function machinedValues() {
  const depthRounding = 1e-12; // Rounding of the axis extent against the fixture's closed-form depth.
  const block = g.Part.cuboid(10, 10, 10);
  const top = list(g.LocationList, [g.Location.translation(0, 0, 5)]);
  const cutPart = block.fork();
  cutPart.cut(g.Part.cuboid(4, 4, 4, g.Location.translation(0, 0, 4)));
  const countersunk = block.fork();
  countersunk.counter_sink_hole(top, 1, 2);
  const counterbored = block.fork();
  counterbored.counter_bore_hole(top, 1, 2, 1);
  const drilled = block.fork();
  drilled.hole(top, 1, 3);
  const drilled2 = block.fork();
  drilled2.hole(top, 1);
  const cavity = g.Part.cuboid(6, 6, 6);
  cavity.cut(g.Part.cuboid(2, 2, 2));
  const rounded = block.fork();
  rounded.fillet(list(g.EdgeList, [rounded.edges().to_array()[0]]), 1);
  const chamfered = block.fork();
  chamfered.chamfer(list(g.EdgeList, [chamfered.edges().to_array()[0]]), 1);
  const parts = [
    g.Part.cuboid(10, 10, 1),
    drilled2,
    drilled,
    counterbored,
    countersunk,
    cutPart,
    cavity,
    rounded,
    chamfered,
  ];
  const values = parts.map(featureValues);
  const kinds = [["Cylinder"], ["Cylinder", "FlatBase"], ["Counterbore", "Cylinder"], ["Countersink", "Cylinder"]];
  const depths = [10, 3, 10, 10];
  values.slice(1, 5).forEach((row, i) => {
    if (
      row.holes.length !== 1 ||
      JSON.stringify(row.holes[0][7].map((s) => s[0])) !== JSON.stringify(kinds[i]) ||
      Math.abs(row.holes[0][3] - depths[i]) > depthRounding
    ) {
      throw new Error("feature sections or depth differ from fixture");
    }
  });
  if (values[0].thin_walls[0][1] !== 1 || values[5].pockets.length !== 1) throw new Error("missing fixture features");
  const corners = values[5].sharp_corners;
  if (corners.length !== 1 || JSON.stringify(corners[0].map((handles) => handles.length)) !== "[4,5,8]") {
    throw new Error("missing fixture corner geometry");
  }
  const cavityFaces = values[6].occluded;
  if (cavityFaces.length !== 1 || cavityFaces[0].length !== 6) throw new Error("missing fixture cavity faces");
  const filletRows = values[7].fillets;
  if (filletRows.length !== 1 || filletRows[0][0].length !== 1 || filletRows[0][1] !== 1 || !filletRows[0][3]) {
    throw new Error("missing fixture fillet");
  }
  const chamferRows = values[8].chamfers;
  if (chamferRows.length !== 1 || chamferRows[0][0].length !== 1 || Math.abs(chamferRows[0][1] - Math.SQRT2) > 1e-9) {
    throw new Error("missing fixture chamfer");
  }
  return values;
}

function featurelessValues() {
  const values = featureValues(g.Part.cuboid(10, 10, 10));
  if (!Object.values(values).every((v) => v.length === 0)) throw new Error("cube has features");
  return values;
}

function featureCoverageValues() {
  const part = g.Part.cuboid(6, 3, 4);
  part.cut(g.Part.cuboid(1, 5, 2, g.Location.translation(0, 0, 1.5)));
  part.cut(g.Part.cuboid(4, 5, 2));
  part.cut(g.Part.cylinder(0.3, 1, g.Location.translation(-1.4, 0, -1)));
  const full = part.features(0.2, 20);
  const fast = part.features(0.2, 20, false);
  const empty = g.Part.empty();
  const noFaces = empty.features();
  // A sphere has no planar or cylindrical approach directions.
  const warn = console.warn;
  const warnings = [];
  let failed;
  try {
    console.warn = (message) => warnings.push(message);
    failed = g.Part.sphere(2).features(0.2, 20);
  } finally {
    console.warn = warn;
  }
  if (warnings.length !== 1) throw new Error("incomplete feature search should warn once");
  const failures = failed.stage_failures();
  if (
    failures.length !== 1 ||
    failures[0].stage() !== g.FeatureStage.Approaches ||
    failed.status() !== g.FeatureStatus.Partial ||
    failed.occlusion_status() !== g.FeatureStatus.Failed ||
    failed.skipped().length === 0 ||
    full.occlusion_status() !== g.FeatureStatus.Complete ||
    fast.occlusion_status() !== g.FeatureStatus.Disabled ||
    fast.status() !== g.FeatureStatus.Complete ||
    noFaces.status() !== g.FeatureStatus.Complete ||
    noFaces.occlusion_status() !== g.FeatureStatus.Complete ||
    noFaces.occluded().length !== 0
  ) {
    throw new Error("incorrect feature coverage");
  }
  for (const found of [full, fast]) {
    const [hole] = found.holes().to_array();
    if (!hole.entry_occluded() || hole.exit_occluded()) throw new Error("incorrect hole occlusion");
    if (!found.is_current(part) || !hole.is_current(part) || found.is_current(part.fork())) {
      throw new Error("incorrect feature revision");
    }
  }
  part.set_name("edited");
  if (fast.is_current(part)) throw new Error("an edit kept the recognition result current");
  const disabledError = error(() => fast.occluded());
  const failedError = error(() => failed.occluded());
  if (disabledError?.[0] !== "FeatureUnavailable" || failedError?.[0] !== "FeatureUnavailable") {
    throw new Error("unavailable occlusion returned findings");
  }
  return [
    ...[full, fast, noFaces, failed].map((found) => [
      g.FeatureStatus[found.status()],
      g.FeatureStatus[found.occlusion_status()],
      found.chord(),
      found.angle(),
      found.occlusion_enabled(),
      found.is_current(part),
    ]),
    disabledError,
    failedError,
    failures[0].message(),
    warnings[0],
  ];
}

function inspectionValues() {
  const part = g.Part.cuboid(2, 2, 2);
  const location = g.Location.translation(10, 0, 0);
  const inputs = [{ part }, { part, location }];
  const options = {
    inputs,
    settings: new g.MeasurementSettings(
      undefined, undefined, undefined, undefined, undefined, undefined,
      undefined, undefined, false, false,
    ),
  };
  const report = g.measure([g.MeasurementSelection.part(0), g.MeasurementSelection.part(1)], options);
  const vertices = part.vertices();
  const a = vertices.get(0);
  const b = vertices.get(1);
  vertices.free();
  const first = g.MeasurementSelection.vertex(a, 0);
  const second = g.MeasurementSelection.vertex(a, 1);
  if (error(() => g.measure([first, a], options))?.[0] !== "InvalidArgument") {
    throw new Error("a bare vertex was accepted with two input placements");
  }
  const withSlots = g.measure([first, second], options);
  if (withSlots.minimum_distance !== 10) throw new Error("explicit input slots lost the placement");
  withSlots.free();
  first.free();
  second.free();
  options.settings.free();
  location.free();

  const selected = g.MeasurementSelection.vertex(b);
  const picked = part.measure([a, selected]);
  if (picked.minimum_distance <= 0) throw new Error("mixed typed selections lost the vertex pair");
  if (error(() => part.measure([{}]))?.[0] !== "InvalidArgument") {
    throw new Error("a measurement accepted an object of the wrong kind");
  }
  picked.free();
  a.free();
  b.free();
  selected.free();
  assemblyMeasurementRequiresSlots(part);
  if (report.minimum_distance !== 8) throw new Error("whole-part minimum distance was not 8");
  const minimum = report
    .pairs()[0]
    .measurements()
    .find((m) => m.field() === g.MeasurementField.MinimumDistance);
  return [
    minimum.value(),
    minimum.unit(),
    g.MeasurementStatus[minimum.status()],
    nums(minimum.sources()),
    minimum.witnesses().map((w) => [
      w.occurrence(), w.entity()?.debug_record_key().text() ?? null, nums(w.point()), nums(w.local()),
    ]),
    report.diagnostics().length,
  ];
}

function assemblyMeasurementRequiresSlots(part) {
  const group = new g.Group("box");
  const contained = group.with_part(part);
  const assembly = g.import_assembly(g.export_transfer(contained));
  const [occurrence] = assembly.iter_placed_parts();
  const definition = occurrence.part();
  const vertices = definition.vertices();
  const vertex = vertices.get(0);
  const ref = occurrence.occurrence_ref();
  const failure = error(() => assembly.measure([vertex, vertex], [ref, ref]));
  vertex.free();
  vertices.free();
  definition.free();
  occurrence.free();
  assembly.free();
  contained.free();
  group.free();
  if (failure?.[0] !== "InvalidArgument") {
    throw new Error("a bare vertex was accepted with two assembly inputs");
  }
}

function inspectionPrecisionValues() {
  const rounding = 1e-12;
  const part = g.Part.cuboid(1, 1, 1);
  const settings = new g.MeasurementSettings(
    undefined, undefined, undefined, undefined, undefined, undefined,
    undefined, undefined, false, false,
  );
  const tool = g.measure([
    g.MeasurementSelection.point([0, 0, 0], 0),
    g.MeasurementSelection.point([0.01, 0, 0], 0),
  ], { inputs: [{ part, location: g.Location.translation(1e15, 1e15, 1e15) }], settings });
  const fields = tool.pairs()[0].measurements();
  const minimum = fields.find((m) => m.field() === g.MeasurementField.MinimumDistance);
  const delta = fields.find((m) => m.field() === g.MeasurementField.DeltaX);
  const points = minimum.witnesses().map((w) => nums(w.local()));
  if (
    Math.abs(minimum.value() - 0.01) > rounding ||
    Math.abs(delta.value() - 0.01) > rounding ||
    JSON.stringify(points) !==
      JSON.stringify([
        [0, 0, 0],
        [0.01, 0, 0],
      ])
  ) {
    throw new Error("inspection lost the small local separation under a large placement");
  }
  const planes = g.measure([
    g.MeasurementSelection.plane(g.Plane.XY),
    g.MeasurementSelection.plane(new g.Plane([1e6, 0, 0], [1, 0, 0], [1e-7, 0, 1])),
  ], { settings, pairs: [[0, 1], [1, 0]] });
  if (error(() => planes.minimum_distance)?.[0] !== "Ambiguous") {
    throw new Error("multi-pair report returned an ambiguous convenience value");
  }
  const pairs = planes.pairs();
  if (JSON.stringify(pairs.map((pair) => nums(pair.selections()))) !== "[[0,1],[1,0]]") {
    throw new Error("measurement did not preserve pair order");
  }
  const gaps = pairs.map((p) =>
    p.measurements().find((m) => m.field() === g.MeasurementField.PlaneSeparation),
  );
  if (
    Math.abs(gaps[0].value() - 0.05) > rounding ||
    gaps[0].value() !== gaps[1].value() ||
    JSON.stringify(gaps[0].witnesses().map((w) => nums(w.point()))) !==
      JSON.stringify(
        gaps[1]
          .witnesses()
          .map((w) => nums(w.point()))
          .reverse(),
      )
  ) {
    throw new Error("near-parallel plane reference gaps depend on selection order");
  }
  return [minimum.value(), points, delta.value(), gaps[0].value(), gaps[0].witnesses().map((w) => nums(w.point()))];
}

// How near a measurement must be to its closed form, relative to the larger of it and 1.
const CLOSED_FORM = 1e-9;

function close(found, expected) {
  if (!(Math.abs(found - expected) <= CLOSED_FORM * Math.max(1, Math.abs(expected)))) {
    throw new Error(`${found} is not its closed form ${expected}`);
  }
  return found;
}

function closePoint(found, expected) {
  if (found.length !== expected.length) throw new Error(`${found} is not a point like ${expected}`);
  expected.forEach((e, i) => close(found[i], e));
  return nums(found);
}

function helicalSweepValues() {
  // A 2 by 1 section 4 to 6 out from the z axis, three turns of pitch 2 either way: its area
  // times the length its centre turns through, 2 * 5 * 6 pi.
  const section = (p) => g.Sketch.rectangle(p, 2, 1).translate(p, 5, 0.5).place_on(p, g.Plane.XZ);
  const kinds = (part) =>
    part
      .faces()
      .to_array()
      .map((f) => g.SurfaceKind[f.kind(part)]);
  const right = built((p) => section(p).sweep_helical(p, z, 2, 6));
  const left = built((p) => section(p).sweep_helical(p, z, -2, 6));
  const tapered = built((p) => section(p).sweep_helical_tapered(p, z, 2, 6, 5));
  const sides = built((p) => section(p).sweep_helical_open(p, z, 2, 6));
  const flank = built((p) =>
    g.Chain.polyline(p, [4, 0, 6, 1]).place_on(p, g.Plane.XZ).sweep_helical_open(p, z, 2, 6),
  );
  return [
    close(right.volume(), 60 * Math.PI),
    close(left.volume(), 60 * Math.PI),
    kinds(right),
    [tapered.volume(), kinds(tapered)],
    [sides.num_sheets(), sides.num_solids(), sides.faces().length],
    [flank.num_sheets(), flank.area()],
    error(() => built((p) => section(p).sweep_helical(p, z, 1, 6))),
  ];
}

function translatedSweepValues() {
  // The rectangle keeps its area across z all the way up: 2 * 3 * 12.
  const prism = built((p) => g.Sketch.rectangle(p, 2, 3).sweep_translated(p, g.Path.line([0, 0, 0], [5, 0, 12])));
  // The open sweeps: a tube of 2 pi * 12 along a spline on one line, and a strip of 3 along x
  // moved up 12 along a bowed spline, whose area is its length times the rise.
  const straight = g.Path.spline([0, 0, 0, 0, 0, 4, 0, 0, 8, 0, 0, 12]);
  const tube = built((p) => g.Sketch.circle(p, 1).sweep_translated_open(p, straight));
  const bowed = g.Path.spline([0, 0, 0, 2, 0, 4, 5, 0, 8, 6, 0, 12]);
  const strip = built((p) => g.Chain.polyline(p, [0, 0, 3, 0]).sweep_translated_open(p, bowed));
  return [
    close(prism.volume(), 72),
    prism.faces().length,
    [close(tube.area(), 24 * Math.PI), tube.num_sheets(), tube.num_solids()],
    [close(strip.area(), 36), strip.num_sheets(), strip.faces().length],
  ];
}

function roundedTaperValues() {
  // A 10 square leaning out 5 degrees over 10: its sections grow by d = z tan 5 with round
  // corners, of area 100 + 40 d + pi d^2.
  const lean = Math.tan((5 * Math.PI) / 180);
  const part = built((p) => g.Sketch.rectangle(p, 10, 10).extrude_tapered_rounded(p, 10, -5));
  const volume = 1000 + 40 * lean * 50 + (Math.PI * lean * lean * 1000) / 3;
  return [close(part.volume(), volume), part.faces().length, part.edges().length];
}

function edgeMomentsValues(edge, part) {
  // A line: its first moment is its length times its middle.
  const m = edge.moments(part);
  const ends = nums(edge.ends(part));
  closePoint(nums(m.first()), [0, 1, 2].map((i) => (m.length() * (ends[i] + ends[3 + i])) / 2));
  return [close(m.length(), edge.length(part)), nums(m.first()), nums(m.squares()), nums(m.products()), m.converged()];
}

function taperedHelixValues() {
  // Three turns from 3 to 4 out from the z axis, each ending on the x axis.
  const paths = [
    g.Path.helix_tapered(2, 6, 3, 4),
    g.Path.helix_tapered_placed(3, 4, 2, 6, g.Location.IDENTITY),
    g.Path.helix_tapered_about(g.Axis.Z, [1, 0, 0], 3, 4, 2, 6),
  ];
  const ends = paths.map((p) => closePoint(p.start(), [3, 0, 0]).concat(closePoint(p.end(), [4, 0, 6])));
  const report = g.measure([g.MeasurementSelection.path(paths[0])]);
  const kind = report.items()[0].kind();
  if (kind !== g.MeasurementShapeKind.Helix) throw new Error(`a tapered helix inspects as ${kind}`);
  return [ends, g.MeasurementShapeKind[kind]];
}

function varyingFilletValues() {
  const part = g.Part.cuboid(10, 10, 10);
  const edge = part.edges().get(0);
  const ends = nums(edge.ends(part));
  const [start, end] = [ends.slice(0, 3), ends.slice(3)];
  part.fillet_varying(list(g.EdgeList, [edge]), 1, 3);
  const points = part
    .vertices()
    .to_array()
    .map((v) => nums(v.point(part)));
  const dist = (p, q) => Math.hypot(p[0] - q[0], p[1] - q[1], p[2] - q[2]);
  const at = (origin, r) => points.filter((p) => Math.abs(dist(p, origin) - r) <= CLOSED_FORM * r).length;
  // The fillet meets each face its radius back from the edge's vertex at each end.
  const counts = [at(start, 1), at(end, 3)];
  if (counts[0] !== 2 || counts[1] !== 2) throw new Error(`varying fillet vertices ${counts}`);
  return [counts, part.faces().length];
}

function lawFilletValues() {
  const part = g.Part.cuboid(10, 10, 10);
  const edge = part.edges().get(0);
  const ends = nums(edge.ends(part));
  const [start, end] = [ends.slice(0, 3), ends.slice(3)];
  part.fillet_law(list(g.EdgeList, [edge]), new Float64Array([0, 0, 0, 1, 1, 1]), new Float64Array([1, 2, 3]));
  const points = part
    .vertices()
    .to_array()
    .map((v) => nums(v.point(part)));
  const dist = (p, q) => Math.hypot(p[0] - q[0], p[1] - q[1], p[2] - q[2]);
  const at = (origin, r) => points.filter((p) => Math.abs(dist(p, origin) - r) <= CLOSED_FORM * r).length;
  // The fillet meets each face its radius back from the edge's vertex at each end.
  const counts = [at(start, 1), at(end, 3)];
  if (counts[0] !== 2 || counts[1] !== 2) throw new Error(`law fillet vertices ${counts}`);
  return [counts, part.faces().length];
}

function lawChamferValues() {
  const part = g.Part.cuboid(10, 10, 10);
  part.chamfer_law(list(g.EdgeList, [part.edges().get(0)]), new Float64Array([0, 0, 1, 1]), new Float64Array([1, 3]));
  // Each slice loses half the square of its setback, which goes from 1 to 3 along 10.
  return [close(part.volume(), 1000 - (10 * 13) / 6), part.faces().length];
}

function filletBetweenValues() {
  const part = g.Part.cuboid(2, 3, 4, at(10, 0, 0));
  const top = part.faces().highest(part, z).get(0);
  const side = part.faces().highest(part, g.Axis.X).get(0);
  const back = g.FilletSide.Back;
  const round = g.Part.fillet_between(part, top, part, side, 0.5, back, back);
  const flat = g.Part.fillet_between(part, top, part, side, 0.5, back, back, g.FilletSection.Flat);
  // A quarter of a cylinder of radius 0.5 along the 3 long edge, and the chord across it.
  const areas = [close(round.area(), (Math.PI / 2) * 0.5 * 3), close(flat.area(), Math.sqrt(0.5) * 3)];
  const kinds = [round, flat].map((p) => g.SurfaceKind[p.faces().get(0).kind(p)]);
  // The quarter mirrored about the chord is about the edge; the longer arc is three quarters.
  const circle = g.FilletSection.Circle;
  const mirror = g.Part.fillet_between(part, top, part, side, 0.5, back, back, circle, g.FilletArc.Mirror);
  const longer = g.Part.fillet_between(part, top, part, side, 0.5, back, back, circle, g.FilletArc.Complement);
  const edge = [11, 0, 2];
  const nearest = nums(mirror.faces().get(0).closest_point(mirror, edge));
  const arcs = [
    close(mirror.area(), (Math.PI / 2) * 0.5 * 3),
    close(Math.hypot(...nearest.map((x, i) => x - edge[i])), 0.5),
    close(longer.area(), ((3 * Math.PI) / 2) * 0.5 * 3),
  ];
  return [areas, kinds, [round, flat].map((p) => p.num_sheets()), arcs];
}

function offsetChamferValues() {
  let part = g.Part.cuboid(10, 10, 10);
  part.chamfer_offsets(list(g.EdgeList, [part.edges().get(0)]), 1, 1);
  const single = close(part.volume(), 1000 - 0.5 * 10);
  part = g.Part.cuboid(10, 10, 10);
  const top = part.faces().highest(part, z).get(0);
  part.chamfer_offsets(top.edges(part), 2, 1, top);
  // The top 2 of the box become a prismatoid from 8 square up top to 10 square, 9 square between.
  return [single, close(part.volume(), 800 + (2 / 6) * (64 + 100 + 4 * 81))];
}

// A 10 by 20 by 30 box, its top at z = 15 marked from (-2, -3) to (3, 4).
function markedBox() {
  const part = g.Part.cuboid(10, 20, 30);
  const top = part.faces().highest(part, z).get(0);
  const made = part.add_mark(top, g.Chain.polyline(part, [-2, -3, 3, 4]).move_by(part, at(0, 0, 15)));
  if (made.length !== 1) throw new Error(`the line made ${made.length} marks`);
  return part;
}

// Each mark's ends, the lower x first, sorted.
function markEnds(part) {
  const order = (a, b) => a[0] - b[0] || a[1] - b[1] || a[2] - b[2];
  return part
    .marks()
    .map((m) => {
      const ends = nums(m.ends(part));
      return [ends.slice(0, 3), ends.slice(3)].sort(order);
    })
    .sort((a, b) => order(a[0], b[0]) || order(a[1], b[1]));
}

function marksValues() {
  const part = markedBox();
  const top = part.faces().highest(part, z).get(0);
  const mark = part.marks()[0];
  if (String(mark) !== mark.stable_id()) throw new Error("mark text");
  if (!mark.equals(top.marks(part)[0]) || !mark.face(part).equals(top)) throw new Error("the mark is not the top's");
  const found = nums(mark.ends(part));
  const ends = [closePoint(found.slice(0, 3), [-2, -3, 15]), closePoint(found.slice(3), [3, 4, 15])];
  const middle = closePoint(nums(mark.point_at(part, 0.5)), [0.5, 0.5, 15]);
  // Splitting across x = 0 cuts the mark where it crosses, at y = -0.2.
  const split = part.fork();
  split.split(g.Plane.YZ, g.Keep.Both);
  const halves = markEnds(split);
  const expected = [
    [
      [-2, -3, 15],
      [0, -0.2, 15],
    ],
    [
      [0, -0.2, 15],
      [3, 4, 15],
    ],
  ];
  if (halves.length !== 2) throw new Error(`the split left ${halves.length} marks`);
  halves.forEach((half, i) => half.forEach((p, j) => closePoint(p, expected[i][j])));
  // A circle marks the face as one closed mark; the face keeps its area.
  const ring = g.Part.cuboid(10, 20, 30);
  const ringTop = ring.faces().highest(ring, z).get(0);
  const circle = ring.add_mark_sketch(ringTop, g.Sketch.circle(ring, 2).move_by(ring, at(0, 0, 15)));
  // An offset moves the top off its surface, so its mark is dropped and recorded.
  const grown = part.fork();
  grown.offset(1);
  const record = grown.debug_record();
  return [
    ends,
    middle,
    [mark.is_closed(part), part.faces().length, part.edges().length, part.is_valid()],
    [split.num_solids(), split.marks().length, mark.resolve(split).length, split.is_valid()],
    [circle.length, circle[0].is_closed(ring), close(ring.area(), 2 * (200 + 300 + 600))],
    [grown.marks().length, record.dropped_marks().map((s) => s.from_entity().text()), nums(record.dropped_mark_counts())],
  ];
}

const at = g.Location.translation;
const z = g.Axis.Z;

// The text a list of handles prints, made from their stable IDs.
function printedText(name, handles) {
  const ids = handles.map((h) => h.stable_id());
  const histories = new Set(ids.map((i) => i.split("@").slice(1).join("@")));
  if (ids.length === 0) return `${name}([])`;
  if (histories.size > 1) return `${name}([${ids.join(", ")}])`;
  const numbers = ids.map((i) => "#" + i.split("#")[1].split("@")[0]).join(", ");
  return `${name}([${numbers}], history=${[...histories][0]})`;
}

function printedValues() {
  const first = g.Part.cuboid(10, 20, 30);
  const second = g.Part.cuboid(10, 20, 30);
  const faces = first.faces();
  const mixed = first
    .faces()
    .highest(first, z)
    .union(second.faces().lowest(second, z))
    .union(first.faces().lowest(first, z));
  const empty = faces.difference(faces);
  const body = first.bodies().get(0);
  const singles = [faces.get(0), first.edges().get(0), first.vertices().get(0), body];
  const mixedArray = mixed.to_array();
  return [
    singles.map((h) => h.toString() === h.stable_id()),
    singles.map((h) => h.stable_id().split("#")[0]),
    faces.toString() === printedText("FaceList", faces.to_array()),
    first.edges().toString() === printedText("EdgeList", first.edges().to_array()),
    first.vertices().toString() === printedText("VertexList", first.vertices().to_array()),
    [
      mixed.toString() === printedText("FaceList", mixedArray),
      mixed.length,
      new Set(mixedArray.map((h) => h.stable_id().split("@").slice(1).join("@"))).size,
    ],
    empty.toString(),
    JSON.stringify(faces.stable_ids()) === JSON.stringify(faces.to_array().map((h) => h.stable_id())),
  ];
}

let box = g.Part.cuboid(10, 20, 30);
let plate = box.fork();
plate.cut(g.Part.cylinder(2, 40));
const parts = {
  text: () => {
    const font = readFileSync(resolve(process.env.GOLF_TEST_FONTS, "Abel-Regular.ttf"));
    return built((p) => g.Sketch.text(p, "OA", new Uint8Array(font), 12.7).extrude(p, 2));
  },
  cuboid: () => box,
  fillet: () => {
    box.fillet(box.edges().parallel_to(box, z), 2);
    return box;
  },
  chamfer: () => {
    box.chamfer(box.edges().highest(box, z), 1);
    return box;
  },
  cut_all: () => {
    box.cut_all(list(g.PartList, [g.Part.cylinder(3, 40), g.Part.cylinder(2, 40, at(3, 5, 0))]));
    return box;
  },
  fuse_placed: () => {
    box.fuse_all(list(g.PartList, g.Part.cylinder(1, 34).placed_at(g.Location.polar(3, 4))));
    return box;
  },
  revolve: () =>
    built((p) => g.Sketch.rectangle(p, 2, 4).translate(p, 6, 0).place_on(p, g.Plane.XZ).revolve(p, z)),
  revolve_about: () =>
    built((p) =>
      g.Sketch.rectangle(p, 2, 4)
        .translate(p, 4, 2)
        .revolve_about(p, new g.Axis([10, 1, 2], [1, 0, 0]), [0, 1, 0]),
    ),
  loft: () =>
    built((p) =>
      p.loft(list(g.SketchList, [g.Sketch.circle(p, 4), g.Sketch.rectangle(p, 6, 6).move_by(p, at(0, 0, 10))])),
    ),
  loft_ruled: () =>
    built((p) =>
      p.loft(
        list(g.SketchList, [
          g.Sketch.rectangle(p, 2, 2),
          g.Sketch.rectangle(p, 4, 4).move_by(p, at(0, 0, 1)),
          g.Sketch.rectangle(p, 2, 2).move_by(p, at(0, 0, 2)),
        ]),
        true,
        true,
      ),
    ),
  skin: () =>
    g.Part.skin(
      list(
        g.PathLoopList,
        [0, 3].map(
          (h) =>
            new g.PathLoop(
              list(g.PathList, [
                g.Path.line([-1, 0, h], [1, 0, h]),
                g.Path.nurbs(2, [1, 0, h, 1, 2, h + 1, -1, 2, h - 1, -1, 0, h], [1, 0.5, 0.5, 1], [0, 0, 0, 0.5, 1, 1, 1]),
              ]),
            ),
        ),
      ),
      true,
      true,
    ),
  shell: () => {
    box.shell(1, box.faces().highest(box, z));
    return box;
  },
  shell_outward: () => {
    box.shell_outward(1, box.faces().highest(box, z));
    return box;
  },
  shell_outward_sharp: () => {
    box.shell_outward_sharp(1, box.faces().highest(box, z));
    return box;
  },
  offset_sharp: () => {
    box.offset_sharp(1);
    return box;
  },
  imprint: () => {
    box.imprint(g.Part.cuboid(10, 20, 30, at(5, 5, 5)));
    return box;
  },
  split_face: () => {
    box.split_face(box.faces().highest(box, z).get(0), g.Sketch.rectangle(box, 4, 40).move_by(box, at(0, 0, 15)));
    return box;
  },
  project: () => {
    box.project(g.Sketch.rectangle(box, 4, 40).move_by(box, at(0, 0, 40)));
    return box;
  },
  holes: () => {
    box.hole(g.Location.grid(4, 8, 2, 2), 1, undefined);
    return box;
  },
  counter_bore: () => {
    box.counter_bore_hole(list(g.LocationList, [at(0, 0, 15)]), 1, 2, 1, 10);
    return box;
  },
  tapped_hole: () => {
    box.tapped_hole(list(g.LocationList, [at(0, 0, 15)]), "M4", 10, 6);
    return box;
  },
  threaded_rod: () => g.Part.threaded_rod(g.ThreadSpec.named("M3", true), 6, at(0, 0, 3)),
  mirrored: () => {
    const placed = box.fork();
    placed.move_by(at(5, 3, 0));
    placed.mirror_by(g.Plane.YZ);
    return placed;
  },
  spring: () =>
    built((p) =>
      g.Sketch.circle(p, 0.4)
        .place_on(p, new g.Plane(g.Path.helix(2, 6, 3).start(), [0, 0, 1], [0, 1, 0]))
        .sweep(p, g.Path.helix(2, 6, 3)),
    ),
  spline: () =>
    built((p) =>
      g.Sketch.rectangle(p, 0.6, 2.4)
        .place_on(p, new g.Plane([4, 0, 50], [1, 0, 0], [0, 0, -1]))
        .sweep(p, g.Path.spline([4, 0, 50, 4.6, 0, 44, 6, 0, 30, 5.5, 0, 20], [0, 0, -1, 0, 0, -1])),
    ),
  builder: () =>
    built((p) =>
      g.Sketch.circle(p, 0.5)
        .place_on(p, new g.Plane([0, 0, 0], [0, 1, 0], [1, 0, 0]))
        .sweep(
          p,
          g.Path.spline_from(
            new g.PathSplineBuilder()
              .points([0, 0, 0, 5, 1, 0, 10, -1, 2, 15, 0, 3])
              .start(g.EndCondition.derivative([5, 0, 0]))
              .end(g.EndCondition.ESTIMATED),
          ),
        ),
    ),
  aligned: () => {
    box.align(g.Align.Min, undefined, g.Align.Max);
    return box;
  },
  split: () => {
    box.split(g.Plane.XY, g.Keep.Above);
    return box;
  },
  split_by: () => {
    box.split_by(sheetAt(0), g.Keep.Above);
    return box;
  },
  scaled: () => box.scaled(2),
  "sketch corners": () =>
    built((p) =>
      g.Sketch.circle(p, 10)
        .cut(p, g.Sketch.circle(p, 6))
        .split(p, [0, 0], [1, 0], g.Keep.Above)
        .fillet_corners(p, 1)
        .offset(p, 0.5)
        .extrude(p, 2),
    ),
  "sketch extended offset": () =>
    built((p) => g.Sketch.regular_polygon(p, 5, 5).offset_with(p, 1, g.Corners.Extend).extrude(p, 1)),
  "sketch outline": () =>
    built((p) => g.Sketch.rectangle(p, 10, 6).outline(p, 1, g.OutlineSide.Both, g.Corners.Extend).extrude(p, 1)),
  remove_hole_across_edge: () => {
    const part = box.fork();
    const cut = part.cut(g.Part.cylinder(2, 12, at(5, 0, 15)));
    part.remove_faces(cut.tool_faces());
    return part;
  },
  remove_fillet: () => {
    const part = box.fork();
    const edge = part.edges().parallel_to(part, g.Axis.Y).highest(part, z).highest(part, g.Axis.X);
    const filleted = part.fillet(edge, 2);
    part.remove_faces(filleted.treatment_faces());
    return part;
  },
};
const slot = () => built((p) => g.Sketch.slot(p, 8, 2).extrude(p, 1));
const errors = {
  "negative box": () => g.Part.cuboid(-1, 1, 1),
  "large sketch fillet": () => built((p) => g.Sketch.rectangle(p, 2, 2).fillet_corners(p, 1.5)),
  "missing id": () => box.debug_face_by_record_key(g.VolatileRecordKey.parse("Face(999v1)")),
  "bad id": () => box.debug_face_by_record_key(g.VolatileRecordKey.parse("a face")),
  "bad stable id": () => box.face_by_id("Face#1"),
  "stable id of a fork": () => box.fork().face_by_id(box.faces().get(0).stable_id()),
  "stable id of another kind": () => box.face_by_id(box.edges().get(0).stable_id()),
  "two sides": () => g.Sketch.regular_polygon(g.Part.empty(), 1, 2),
  "outer face removed": () => box.remove_faces(box.faces().highest(box, z)),
  "three tangents": () => g.Path.spline([0, 0, 0, 1, 1, 0], [1, 0, 0, 1, 0, 0, 1, 0, 0]),
  "curved fillet": () =>
    ((part) => {
      part.fillet(part.edges().of_kind(part, g.CurveKind.Circle), 0.5);
      return part;
    })(slot()),
  "short point": () => new g.Axis([0, 0], [1, 0, 0]),
  "short colour": () => {
    const coloured = box.fork();
    coloured.set_colour([1, 0]);
    return coloured;
  },
  "huge colour": () => {
    const coloured = box.fork();
    coloured.set_colour([1e100, 0, 0]);
    return coloured;
  },
  "negative colour": () => {
    const coloured = box.fork();
    coloured.set_colour([-0.1, 0, 0]);
    return coloured;
  },
  "opacity above one": () => {
    const coloured = box.fork();
    coloured.set_colour([1, 0, 0, 1.5]);
    return coloured;
  },
  "short sketch point": () => g.Sketch.polygon(g.Part.empty(), [0, 0, 1, 0, 1]),
  "sheet from no faces": () => g.Sheet.from_faces(box, new g.FaceList()),
  "sheet of another part": () => box.fork().bodies().get(0).into_sheet(box),
  "open faces sewn into a solid": () => g.Part.sew_solid(facesApart(5), 1e-3),
  "open sheet into a solid": () => {
    const part = g.Part.sew(facesApart(5), 1e-3);
    return part.sheets().get(0).into_solid(part, 1e-3);
  },
  "sewing tolerance": () => g.Part.sew(facesApart(2), 0),
  "negative sewing tolerance": () => g.Part.sew_solid(facesApart(2), -1e-3),
  "tolerance that is not a number": () => {
    const part = g.Part.sew(facesApart(6), 1e-3);
    return part.sheets().get(0).into_solid(part, NaN);
  },
  "matching tolerance of zero": () => box.match_faces(box.fork(), 0),
  "comparison tolerance of zero": () => box.compare_entities(box.fork(), g.Location.IDENTITY, 0),
  "automatic alignment with an empty part": () => box.compare_entities(g.Part.empty()),
  "tolerance that is a string": () => box.match_faces(box.fork(), "1e-3"),
  "tolerance that is a part": () => g.Part.sew(facesApart(2), box),
  "given tolerance of zero": () => g.Tolerance.given(0),
  "unlisted thread": () => g.ThreadSpec.named("M6x1.25"),
  "thread that is a part": () => g.Part.threaded_rod(box, 5),
  "mark outside its face": () => {
    const part = box.fork();
    return part.add_mark(
      part.faces().highest(part, z).get(0),
      g.Chain.polyline(part, [20, 0, 30, 0]).move_by(part, at(0, 0, 15)),
    );
  },
  "sewing limited to another part's vertex": () =>
    g.Part.sew_limited(facesApart(2), 1e-3, box.vertices(), list(g.EdgeList, [])),
  "thickened solid": () => box.fork().thicken(1),
  "thickened closed sheet": () => g.Part.sew(facesApart(6), 1e-3).thicken(1),
  "pieces of a sheet": () => box.pieces(squareFace()),
  "entities swept along no direction": () =>
    box.extrude_entities(
      box.faces().highest(box, z),
      list(g.EdgeList, []),
      list(g.VertexList, []),
      [0, 0, 0],
      5,
    ),
  "sheets not in one plane": () =>
    squareFace().fuse_sheets(squareFace().placed_at(list(g.LocationList, [at(0, 0, 1)]))[0]),
  "sheet inside a solid": () => {
    const part = box.fork();
    part.split_by(squareFace(), g.Keep.Both);
    return part;
  },
  "tool that cuts no solid": () => {
    const part = box.fork();
    part.split_by(sheetAt(100), g.Keep.Above);
    return part;
  },
  "mesh of a split body": splitBracketMesh,
};
const defaults = {
  plane: () => nums(new g.Plane().z_dir()).concat(nums(new g.Plane().x_dir())),
  polar: () =>
    g.Location.polar(5, 3)
      .to_array()
      .map((loc) => nums(loc.position())),
  revolve: () =>
    built((p) => g.Sketch.rectangle(p, 1, 1).translate(p, 3, 0).place_on(p, g.Plane.XZ).revolve(p, z)).volume(),
  helix: () => nums(g.Path.helix(2, 6, 3).end()),
  colour: () => {
    const coloured = box.fork();
    coloured.set_colour([1, 0.5, 0]);
    return nums(coloured.colour().slice(0, 3));
  },
  "colour again": () => {
    const coloured = box.fork();
    coloured.set_colour([1, 0.5, 0]);
    const coloured2 = box.fork();
    coloured2.set_colour(coloured.colour());
    return nums(coloured2.colour().slice(0, 3));
  },
};

function cosmeticThreadValues() {
  const keys = (threads) => threads.to_array().map((t) => t.debug_record_key().text());
  const part = g.Part.cuboid(20, 10, 10);
  const taps = part.tapped_hole(list(g.LocationList, [at(-5, 0, 5), at(5, 0, 5)]), "M4", undefined, 6).groups();
  const holes = taps.map((group) => group.thread());
  const rod = g.Part.threaded_rod("M3", 6, at(0, 0, 3));
  const threads = rod.threads();
  if (threads.length !== 1) throw new Error("the rod has one thread");
  const facts = (t, p) => {
    const a = t.axis(p);
    return [
      t.debug_record_key().text(),
      t.spec(p).designation(),
      g.ThreadSide[t.side(p)],
      [...nums(a.origin()), ...nums(a.direction())],
      nums(t.band(p)),
      t.length(p),
      t
        .faces(p)
        .to_array()
        .map((f) => f.debug_record_key().text()),
    ];
  };
  const recorded = holes.map((t) => facts(t, part));
  const cut = part.model_threads(list(g.CosmeticThreadList, [holes[0]]));
  const changes = cut.changes();
  const chamfered = g.Part.threaded_rod("M3", 6, at(0, 0, 3), g.ThreadEnd.Chamfer);
  const plate = g.Part.cuboid(10, 10, 6);
  plate.tapped_hole(list(g.LocationList, [at(0, 0, 3)]), "M3");
  const bolt = g.Part.threaded_rod("M3", 10);
  const shaft = g.Part.cylinder(1.5, 6);
  const cylinder = shaft.faces().of_kind(shaft, g.SurfaceKind.Cylinder);
  const shaftGroup = shaft.thread(cylinder, "M3", undefined, g.ThreadEnd.Chamfer).groups()[0];
  const shaftThread = shaftGroup.thread();
  const m4 = g.ThreadSpec.named("M4");
  const drilled = g.Part.cuboid(10, 10, 6);
  drilled.hole(list(g.LocationList, [at(0, 0, 3)]), m4.minor_diameter(g.ThreadSide.Internal) / 2);
  const [hole] = drilled.features().holes().to_array();
  const holeThread = drilled.thread(hole, m4).groups()[0].thread();
  const opened = g.Part.cuboid(20, 10, 6);
  const tapped = opened.tapped_hole(list(g.LocationList, [at(-5, 0, 3), at(5, 0, 3)]), "M3").groups().map((group) => group.thread());
  const opening = opened.bore_clearance(list(g.CosmeticThreadList, [tapped[0], tapped[0]]));
  const cleared = opening.changes();
  const widened = opened.bore_clearance(list(g.CosmeticThreadList, [tapped[1]]), g.ClearanceFit.Medium, 3.6).changes();
  const cutPlate = g.Part.cuboid(10, 10, 6);
  const made = cutPlate.cut(bolt).threads_made();
  const rods = list(g.PartList, [rod]);
  return [
    recorded,
    taps.map((group) => group.drill_faces().length),
    shaftGroup.chamfer_faces().length,
    opening.groups().map((group) => keys(group.clearance_faces())),
    cut.groups().map((group) => [group.major_faces().length, group.minor_faces().length, group.run_out().length]),
    facts(threads.get(0), rod),
    keys(changes.removed().threads()),
    cut.groups()[0].flanks().to_array().map((f) => f.debug_record_key().text()),
    keys(part.threads()),
    holes[0].resolve(part).length,
    [chamfered.threads().length, chamfered.faces().length, rod.with_threads_modelled().faces().length],
    [shaftThread.toString() === shaftThread.stable_id(), shaft.threads().length, shaft.faces().length],
    [
      holeThread.debug_record_key().text(),
      holeThread
        .faces(drilled)
        .to_array()
        .map((f) => f.debug_record_key().text()),
    ],
    [keys(cleared.dropped_threads()), keys(widened.dropped_threads()), opened.threads().length, opened.faces().length],
    [
      m4.clearance_diameter(),
      m4.clearance_diameter(g.ClearanceFit.Fine),
      m4.clearance_diameter(g.ClearanceFit.ExtraCoarse),
      m4.tap_drill_diameter(),
    ],
    keys(made),
    [g.step_text(rods).includes("SHAPE_ASPECT("), g.step_text(rods, g.ThreadOutput.Modelled).includes("SHAPE_ASPECT(")],
    plate
      .overlap(bolt)
      .thread_fits()
      .flatMap((f) => {
        for (const thread of f.threads().to_array()) {
          if (!String(f).includes(thread.stable_id())) throw new Error("thread fit text");
        }
        return keys(f.threads());
      }),
  ];
}

function possibleThreadValues() {
  const plate = g.Part.cuboid(20, 20, 20);
  plate.hole(list(g.LocationList, [at(0, 0, 10)]), 2.5);
  const rod = g.Part.cylinder(4, 20);
  const facts = (part) =>
    part
      .possible_threads()
      .to_array()
      .map((t) => [
        t.diameter(),
        g.ThreadSide[t.side()],
        t.length(),
        t
          .faces()
          .to_array()
          .map((f) => f.debug_record_key().text()),
        t
          .guesses()
          .to_array()
          .map((guess) => [
            guess.spec().designation(),
            g.ThreadGuessStrength[guess.strength()],
            guess.length() ?? null,
            guess
              .reasons()
              .to_array()
              .map((r) => [g.ThreadReasonKind[r.kind()], r.text()]),
          ]),
      ]);
  const found = facts(plate);
  const bolt = g.Part.cylinder(3, 30);
  const pair = g.import_assembly(g.export_transfer(new g.Group("pair").with_part(plate).with_part(bolt)));
  const reports = pair.possible_threads();
  const instances = pair.iter_placed_parts();
  if (!reports.every((r, i) => g.same_occurrence(r.occurrence_ref(), instances[i].occurrence_ref()))) {
    throw new Error("thread report occurrence mismatch");
  }
  const placed = reports
    .map((report) =>
      report.threads().to_array().flatMap((t) =>
        t
          .guesses()
          .to_array()
          .map((guess) => [guess.spec().designation(), g.ThreadGuessStrength[guess.strength()]]),
      ),
    );
  const thread = plate.possible_threads().get(0);
  plate.thread(thread.faces(), thread.guesses().get(0).spec());
  const source = plate.source();
  return [
    found,
    facts(rod),
    placed,
    plate.possible_threads().length,
    [source.name() ?? null, source.program() ?? null],
    plate
      .faces()
      .to_array()
      .map((f) => f.notes(plate).length),
  ];
}

function splitChangeValues() {
  const part = g.Part.cuboid(12, 8, 4);
  const before = part.bodies().get(0);
  const split = part.split(g.Plane.YZ, g.Keep.Both);
  const change = split.changes();
  const row = change.continuations().to_array().find((row) => {
    const source = row.before();
    return source instanceof g.Body && source.equals(before);
  });
  const removed = part.remove_body(split.below().get(0)).removed().bodies().get(0);
  return [
    split.above().length,
    split.below().length,
    change.created().faces().length,
    change.modified().bodies().length,
    row.after().bodies().length,
    change.unresolved().bodies().length,
    removed.resolve(part).length,
  ];
}

const values = {
  "split changes": splitChangeValues,
  "cosmetic threads": cosmeticThreadValues,
  "possible threads": possibleThreadValues,
  "owner meshes": ownerMeshValues,
  sweep_translated: translatedSweepValues,
  sweep_helical: helicalSweepValues,
  extrude_tapered_rounded: roundedTaperValues,
  helix_tapered: taperedHelixValues,
  fillet_varying: varyingFilletValues,
  fillet_law: lawFilletValues,
  chamfer_law: lawChamferValues,
  fillet_between: filletBetweenValues,
  chamfer_offsets: offsetChamferValues,
  marks: marksValues,
  diff_totals_values: diffTotalsValues,
  refined_diff_values: refinedDiffValues,
  machined_values: machinedValues,
  featureless_values: featurelessValues,
  feature_coverage_values: featureCoverageValues,
  inspection: inspectionValues,
  "printed identity": printedValues,
  "inspection precision": inspectionPrecisionValues,
  matrix: () => nums(g.Location.about(z, 30).matrix()),
  ends: () => nums(box.edges().get(0).ends(box)),
  "edge moments": () => edgeMomentsValues(box.edges().get(0), box),
  normal: () =>
    box
      .faces()
      .to_array()
      .map((f) => nums(f.normal(box))),
  groups: () =>
    box
      .faces()
      .group_along(box, z)
      .map((group) => group.debug_record_keys().map((key) => key.text())),
  "colour ends": () => {
    const coloured = box.fork();
    coloured.set_colour([1, 1, 1, 1]);
    const coloured2 = box.fork();
    coloured2.set_colour([0, 0, 0, 0]);
    return nums(coloured2.colour()).concat(nums(coloured.colour()));
  },
  sources: () => {
    const target = box.fork();
    const tool = g.Part.cylinder(2, 40);
    const origins = [target.revision_id(), tool.revision_id()];
    if (origins[0] === origins[1]) throw new Error("independent inputs share a part key");
    target.cut(tool);
    return target
      .debug_record()
      .sources()
      .map((source) => {
        const origin = origins.indexOf(source.part());
        if (origin < 0) throw new Error("source does not name an input part version");
        return [source.entity().text(), origin, source.from_entity().text()];
      });
  },
  step: () => {
    const placed = box.fork();
    placed.move_by(at(20, 0, 0));
    return g
      .import_step(g.export_step(list(g.PartList, [box, placed])))
      .fork_parts()
      .map((p) => p.volume());
  },
  distance: () => {
    const placed = box.fork();
    placed.move_by(at(20, 0, 0));
    return ((d) => [d.distance(), nums(d.points()), d.faces().to_array().map(f=>f.debug_record_key().text())])(box.distance_to(placed));
  },
  "face distance": () => box.faces().get(0).distance_to(box, box.faces().get(1)).distance(),
  "sketch face": () =>
    ((part) => [part.area(), part.num_solids(), part.faces().debug_record_keys().map((key) => key.text()), part.edges().length])(
      built((p) =>
        g.Sketch.rectangle(p, 4, 4)
          .cut(p, g.Sketch.circle(p, 1))
          .fuse(p, g.Sketch.circle(p, 1).translate(p, 6, 0))
          .face(p),
      ),
    ),
  "open builders": () =>
    [
      built((p) => g.Sketch.rectangle(p, 4, 4).cut(p, g.Sketch.circle(p, 1)).extrude_open(p, 3)),
      built((p) => g.Sketch.rectangle(p, 2, 4).translate(p, 6, 0).place_on(p, g.Plane.XZ).revolve_open(p, z, 90)),
      built((p) =>
        g.Sketch.rectangle(p, 2, 2)
          .place_on(p, g.Plane.YZ)
          .sweep_open(p, g.Path.polyline([0, 0, 0, 10, 0, 0])),
      ),
      built((p) =>
        p.loft_open(
          list(g.SketchList, [g.Sketch.circle(p, 4), g.Sketch.rectangle(p, 6, 6).move_by(p, at(0, 0, 10))]),
        ),
      ),
    ].map((part) => [part.area(), part.num_solids(), part.num_sheets(), part.faces().debug_record_keys().map((key) => key.text()), part.edges().length]),
  "open chains": () =>
    [
      built((p) => g.Chain.polyline(p, [0, 0, 3, 0, 3, 2]).extrude_open(p, 5)),
      built((p) =>
        g.Chain.from_curves(p, list(g.SketchCurveList, [g.SketchCurve.arc([3, 0], [3, -1], 180)]))
          .place_on(p, g.Plane.XZ)
          .revolve_open(p, z, 90),
      ),
      built((p) =>
        g.Chain.polyline(p, [0, 0, 1, 0, 1, 1])
          .place_on(p, g.Plane.YZ)
          .sweep_open(p, g.Path.polyline([0, 0, 0, 10, 0, 0])),
      ),
      built((p) =>
        p.loft_open_chains(
          list(g.ChainList, [
            g.Chain.polyline(p, [-2, 0, 2, 0]),
            g.Chain.polyline(p, [1, 0, -1, 0]).move_by(p, at(0, 0, 10)),
          ]),
        ),
      ),
    ].map((part) => [part.area(), part.num_solids(), part.num_sheets(), part.faces().debug_record_keys().map((key) => key.text()), part.edges().length]),
  "chain offsets": () => {
    const part = g.Part.empty();
    const l = g.Chain.polyline(part, [0, 0, 2, 0, 2, 1]);
    const all = (found) => (Array.isArray(found) ? found : found.to_array());
    const sheetArea = (c) =>
      all(c.extrude_open(part, 1).sheets()).reduce((total, s) => total + s.area(part), 0);
    const loops = g.Chain.polyline(part, [-0.5, 4, -0.5, 2, -2, 2, -2, 0, 2, 0, 2, 2, 0.5, 2, 0.5, 4]).offset_both(
      part,
      0.6,
      g.Corners.Round,
    );
    return [
      ...[
        [0.5, g.Corners.Round],
        [-0.5, g.Corners.Round],
        [-0.5, g.Corners.Extend],
      ].map(([d, corners]) =>
        all(l.offset(part, d, corners).chains()).map((c) => [all(c.curves(part)).length, sheetArea(c)]),
      ),
      all(l.offset_both(part, 0.5, g.Corners.Extend).chains()).map((c) => all(c.curves(part)).length),
      [all(loops.chains()).length, all(loops.loops()).map((s) => s.area(part))],
      all(
        g.trim_offsets(
          part,
          list(g.SketchCurveList, [g.SketchCurve.line([0, 0.5], [2, 0.5]), g.SketchCurve.line([1.5, 0], [1.5, 1])]),
          list(g.ChainList, [l]),
          0.5,
        ),
      ).length,
    ];
  },
  "closest point": () => nums(box.faces().get(0).closest_point(box, [100, 100, 100])),
  axis: () => [
    nums(new g.Axis([1, 2, 3], [0, 0, 1]).closest_point([5, 6, 7])),
    g.Axis.X.angle_to(new g.Axis([0, 0, 0], [1, 1, 0])),
  ],
  difference: () => box.edges().difference(box.edges().parallel_to(box, z)).debug_record_keys().map((key) => key.text()),
  overlap: () => {
    const placed = box.fork();
    placed.move_by(at(5, 0, 0));
    return ((c) => [c.method(), c.volume(), c.uncertainty(), c.regions().map((r) => r.volume())])(
      box.overlap(placed),
    );
  },
  "region sources": () => {
    const placed = box.fork();
    placed.move_by(at(5, 0, 0));
    return box
      .diff(placed, 1.0, 15.0, "mesh")
      .removed()[0].part_with_sources()
      .sources()
      .map((f) => [f.face().debug_record_key().text(), ...[0,1].map(i=>f.sources(i).to_array().map(h=>h.debug_record_key().text()))]);
  },
  "step placements": () => {
    const placed = box.fork();
    placed.move_by(at(20, 0, 0));
    return g.import_step(g.export_step(list(g.PartList, [box, placed]))).num_parts();
  },
  "face shape": () =>
    plate
      .faces()
      .to_array()
      .map((f) => [
        ...nums(f.extent_along(plate, z)),
        f.angular_range(plate) ?? null,
        g.Curvature[f.curvature(plate)] ?? null,
      ]),
  coaxial: () => {
    const round = plate.faces().of_kind(plate, g.SurfaceKind.Cylinder).get(0);
    const rims = plate.edges().of_kind(plate, g.CurveKind.Circle);
    return plate
      .faces()
      .to_array()
      .map((f) => round.is_coaxial(plate, f))
      .concat([rims.get(0).is_coaxial(plate, rims.get(1))]);
  },
  sheets: () => sheetValues(box, box.bodies().get(0).into_sheet(box).sheets().to_array()),
  "trimmed sheet": () => {
    const part = built((p) => g.Sketch.rectangle(p, 10, 20).face(p));
    const tool = g.Sketch.rectangle(part, 4, 40).move_by(part, at(0, 0, 5));
    return sheetValues(part, part.sheets().get(0).trim(part, tool, [3, 0, 0]).sheets().to_array());
  },
  "sheet from faces": () => {
    const part = g.Sheet.from_faces(box, list(g.FaceList, box.faces().to_array().slice(0, 5)));
    return [
      part.num_solids(),
      part.faces().debug_record_keys().map((key) => key.text()),
      part.sheets().to_array().map((s) => [s.debug_record_key().text(), s.is_closed(part), s.area(part)]),
      part
        .edges()
        .to_array()
        .map((e) => [e.is_boundary(part), e.is_free(part)]),
    ];
  },
  sewn: sewnValues,
  thickened: thickenedValues,
  "entity comparison": comparisonValues,
  "entity comparison of products": productComparisonValues,
  "sheet booleans": () => ["fuse_sheets", "cut_sheets", "intersect_sheets"].map(sheetBoolean),
  pieces: () =>
    ((pieces) => [
      pieces.part().num_solids(),
      pieces.part().volume(),
      ((part) => {
        part.cut(g.Part.cuboid(2, 2, 2));
        return part.volume();
      })(pieces.part()),
      pieces.pieces().map((p) => [p.body().debug_record_key().text(), p.in_target(), p.in_tool()]),
      pieces.shared().map((s) => [s.a().debug_record_key().text(), s.b().debug_record_key().text()]),
    ])(box.pieces(g.Part.cuboid(10, 20, 30, at(5, 5, 5)))),
  "entities swept": () => [
    ((pieces) => [
      pieces.part().num_solids(),
      pieces.part().volume(),
      pieces.pieces().map((p) => [p.body().debug_record_key().text(), p.in_target(), p.in_tool()]),
      pieces.shared().map((s) => [s.a().debug_record_key().text(), s.b().debug_record_key().text()]),
    ])(
      box.extrude_entities(
        box.faces().highest(box, z),
        list(g.EdgeList, []),
        list(g.VertexList, []),
        [0, 0, 1],
        5,
      ),
    ),
    ((pieces) => {
      const wire = pieces.part().wireframes().get(0);
      if (String(wire) !== wire.stable_id()) throw new Error("wireframe text");
      return [pieces.part().num_wireframes(), pieces.part().edges().length];
    })(
      box.revolve_entities(
        list(g.FaceList, []),
        list(g.EdgeList, []),
        list(g.VertexList, [box.vertices().highest(box, z).to_array()[0]]),
        z,
        90,
      ),
    ),
    ((pieces) => [pieces.part().num_sheets(), pieces.part().area()])(
      box.extrude_entities(
        box.faces().highest(box, z),
        list(g.EdgeList, []),
        list(g.VertexList, []),
        [1, 0, 0],
        5,
      ),
    ),
  ],
  imprinted: () =>
    ((made) => [made.edges().debug_record_keys().map((key) => key.text()), made.faces().debug_record_keys().map((key) => key.text()), box.num_faces()])(
      box.imprint(g.Part.cuboid(10, 20, 30, at(5, 5, 5))),
    ),
  "imprinted by a sheet": () =>
    ((part) => [part.imprint(sheetAt(0)).edges().debug_record_keys().map((key) => key.text()), part.num_faces()])(box.fork()),
  "pieces by a sheet": () =>
    ((pieces) => [
      pieces.part().num_solids(),
      pieces.part().volume(),
      pieces.pieces().map((p) => [p.body().debug_record_key().text(), p.in_target(), p.in_tool()]),
      pieces.shared().map((s) => [s.a().debug_record_key().text(), s.b().debug_record_key().text()]),
      pieces.sheets().to_array().map((s) => s.debug_record_key().text()),
      pieces.part().area(),
    ])(box.pieces(sheetAt(0))),
  "cookie cut": () =>
    [g.Combine.Fuse, g.Combine.Cut, g.Combine.Intersect].map((op) =>
      ((part) => [
        part.cookie_cut(g.Part.cuboid(10, 20, 30, at(5, 5, 5)), op).sheets().to_array().map((s) => s.debug_record_key().text()),
        part.num_solids(),
        part.faces().debug_record_keys().map((key) => key.text()),
        part.area(),
      ])(box.fork()),
    ),
};

/** A 40 by 40 square sheet in the plane at height `z`. */
function sheetAt(z) {
  return built((p) => g.Sketch.rectangle(p, 40, 40).face(p)).placed_at(list(g.LocationList, [at(0, 0, z)]))[0];
}

function resetParts() {
  box = g.Part.cuboid(10, 20, 30);
  const cutPart = box.fork();
  cutPart.cut(g.Part.cylinder(2, 40));
  plate = cutPart;
}

for (const [name, make] of Object.entries(parts)) {
  resetParts();
  try {
    const part = make();
    console.log(JSON.stringify({ part: name, ...measured(part) }));
  } catch (e) {
    if (typeof e.kind !== "string") throw e;
    console.log(JSON.stringify({ part: name, raised: [e.kind, e.operation, e.debug_record_keys.map(key => key.text())] }));
  }
}
for (const [name, make] of Object.entries(errors)) {
  resetParts();
  console.log(JSON.stringify({ error: name, raised: error(make) }));
}
for (const [name, make] of Object.entries(defaults)) {
  resetParts();
  console.log(JSON.stringify({ default: name, value: make() }));
}
for (const [name, make] of Object.entries(values)) {
  resetParts();
  console.log(JSON.stringify({ value: name, is: make() }));
}

// Objects pushed into a list and passed to a function stay usable.
const tool = g.Part.cylinder(3, 40);
resetParts();
const edges = box.edges().parallel_to(box, z);
box.fork().cut_all(list(g.PartList, [tool]));
const edgeLength = edges.get(0).length(box);
box.fillet(edges, 1);
if (tool.volume() <= 0 || edges.length !== 4 || Math.abs(edgeLength - 30) > 1e-9) {
  console.error("an object passed in a list was used up");
  process.exit(1);
}
