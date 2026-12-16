// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Writes the assembly comparison browser test's models with golf_js for Node, with meshes:
//   make-comparison-fixture.cjs GOLF_JS OUT_DIR
// OUT_DIR gets before, after and overlay transfer files and refs.json, the occurrence of each
// named placement, read back from each file: export ids differ between runs.
const [golfJs, out] = process.argv.slice(2);
const fs = require('node:fs');
const path = require('node:path');
const golf = require(path.resolve(golfJs, 'golf_js.js'));

const at = (part, x, y = 0, z = 0) => {
  part.move_by(golf.Location.translation(x, y, z));
  return part;
};
const named = (part, name) => {
  part.set_name(name);
  return part;
};
const housing = () => named(golf.Part.cuboid(40, 20, 10), 'housing');
// The motor is one part of two separate bodies: its placement is drawn by two leaves.
const motor = (x) => {
  const part = at(golf.Part.cuboid(10, 10, 10), x, -40);
  part.fuse(at(golf.Part.cuboid(10, 10, 10), x + 20, -40));
  return named(part, 'motor');
};
const hole = () => golf.Part.cylinder(4, 30);

const before = new golf.Group('before').with_group(
  new golf.Group('arm')
    .with_part(housing(), 'housing')
    .with_part(motor(-20), 'motor')
    .with_part(named(at(golf.Part.cuboid(10, 10, 10), 60, 0), 'cover'), 'cover'),
);
const cut = housing();
cut.cut(hole());
const after = new golf.Group('after').with_group(
  new golf.Group('arm')
    .with_part(cut, 'housing')
    .with_part(motor(-10), 'motor')
    .with_part(named(at(golf.Part.cuboid(10, 10, 10), 0, 40), 'bracket'), 'bracket'),
);
// What the worker prepares: the removed cover in the after frame (the frames agree), and the
// housing's removed material, in one overlay.
const overlay = new golf.Group('comparison')
  .with_part(named(at(golf.Part.cuboid(10, 10, 10), 60, 0), 'cover'), 'cover')
  // The hole through the housing, as thick as the housing.
  .with_part(named(golf.Part.cylinder(4, 10), 'removed'), 'removed');

fs.mkdirSync(out, { recursive: true });
const refs = {};
for (const [name, group] of Object.entries({ before, after, overlay })) {
  const bytes = golf.export_transfer(group, 0.1, 15);
  fs.writeFileSync(path.join(out, `${name}.golf-transfer`), bytes);
  refs[name] = {};
  for (const use of golf.import_assembly(bytes).iter_placed_parts()) {
    refs[name][use.part().name()] = use.occurrence_ref();
  }
}
fs.writeFileSync(path.join(out, 'refs.json'), JSON.stringify(refs, null, 2));
