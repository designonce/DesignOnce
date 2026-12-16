// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Writes the transfers of the follow scenario as one JSON file of base64 strings, with golf_js for
// Node: make-follow-transfers.cjs GOLF_JS OUT
//
// - `before`: the saved model `stand`, a block with a pin through it.
// - `block`: the block as a build places it again, with a second hole.
// - `oldBlock`: the block as `before` has it, placed again by a later build of `after`.
// - `bracket`: a new part the build places.
// - `after`: the saved model the build makes: the new block, the pin and the bracket.
// - `bolt`: a part of a sub-assembly, at the identity: its records place it.
// - `blockChange`: the change transfer golf live writes for the block's second hole: the block it
//   kept and the cylinder it removed. `blockHidden` (JSON) names the faces the page does not draw.
// - `bracketChange`: the change transfer of the new bracket: all of it added.
// - `rack`: a saved model of many parts with many edges: shelves with rows of holes on four posts.
const [golfJs, out] = process.argv.slice(2);
const golf = require(require('node:path').resolve(golfJs, 'golf_js.js'));
const pin = () => {
  const part = golf.Part.cylinder(8, 50);
  part.set_name('pin');
  part.move_by(golf.Location.translation(0, 0, 10));
  return part;
};
const block = (holes) => {
  const part = golf.Part.cuboid(60, 40, 20);
  part.set_name('block');
  part.cut(pin());
  if (holes > 1) {
    const hole = golf.Part.cylinder(5, 50);
    hole.move_by(golf.Location.translation(20, 0, 10));
    part.cut(hole);
  }
  return part;
};
const bracket = () => {
  const part = golf.Part.cuboid(20, 20, 20);
  part.set_name('bracket');
  part.move_by(golf.Location.translation(60, 0, 0));
  return part;
};
const bolt = () => {
  const part = golf.Part.cuboid(10, 10, 10);
  part.set_name('bolt');
  return part;
};
const transfer = (...parts) => {
  let group = new golf.Group('stand');
  for (const part of parts) group = group.with_part(part);
  return Buffer.from(golf.export_transfer(group, 0.1, 15)).toString('base64');
};
const named = (part, name) => {
  const out = part.fork();
  out.set_name(name);
  return out;
};
const change = (...parts) => {
  let group = new golf.Group('change');
  for (const part of parts) group = group.with_part(part);
  return Buffer.from(golf.export_transfer(group, 0.1, 15)).toString('base64');
};
// The material the second hole took out: the cylinder where it crosses the old block.
const removed = (() => {
  const hole = golf.Part.cylinder(5, 50);
  hole.move_by(golf.Location.translation(20, 0, 10));
  hole.intersect(block(1));
  hole.set_name('removed[0]');
  return hole;
})();
// Its round side lies on the wall of the hole the kept block has: golf live does not draw it.
const side = removed
  .faces()
  .to_array()
  .reduce((best, face) => (face.area(removed) > best.area(removed) ? face : best));
// A shelf at `height` with two rows of `holes` holes.
const shelf = (name, height, holes = 12) => {
  const part = golf.Part.cuboid(120, 40, 3);
  for (let row = 0; row < 2; row++)
    for (let i = 0; i < holes; i++) {
      const hole = golf.Part.cylinder(1.5, 10);
      hole.move_by(golf.Location.translation(-55 + (110 * i) / (holes - 1), row ? 10 : -10, 0));
      part.cut(hole);
    }
  part.move_by(golf.Location.translation(0, 0, height));
  part.set_name(name);
  return part;
};
const post = (name, x, y) => {
  const part = golf.Part.cylinder(3, 130);
  part.move_by(golf.Location.translation(x, y, 60));
  part.set_name(name);
  return part;
};
const rack = () => [
  ...[0, 1, 2, 3, 4].map((i) => shelf(`shelf${i}`, i * 30)),
  post('post0', -62, -22),
  post('post1', 62, -22),
  post('post2', -62, 22),
  post('post3', 62, 22),
];
require('node:fs').writeFileSync(
  out,
  JSON.stringify({
    before: transfer(block(1), pin()),
    block: transfer(block(2)),
    oldBlock: transfer(block(1)),
    bracket: transfer(bracket()),
    after: transfer(block(2), pin(), bracket()),
    bolt: transfer(bolt()),
    blockChange: change(named(block(2), 'kept[0]'), removed),
    blockHidden: Buffer.from(
      JSON.stringify({ 'removed[0]': [side.debug_record_key().text()] }),
    ).toString('base64'),
    bracketChange: change(named(bracket(), 'added[0]')),
    rack: transfer(...rack()),
  }),
);
