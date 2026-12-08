// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Writes the benchmark's scenes as transfer files, with golf_js for Node:
// make-scenes.cjs GOLF_JS DATA OUT_DIR. Each scene is written once by Buck; the same inputs give the
// same files. The STEP scenes are golf's test models; the `blocks` scenes repeat one small part, so
// their cost grows with the number of bodies alone.
const path = require('node:path');
const fs = require('node:fs');
const [golfJs, data, out] = process.argv.slice(2);
const golf = require(path.resolve(golfJs, 'golf_js.js'));

const CHORD = 0.1;
const ANGLE = 15;

function step(name, file) {
  const parts = golf.import_step(fs.readFileSync(path.join(data, file))).fork_parts();
  let group = new golf.Group(name);
  for (const part of parts) group = group.with_part(part);
  return { group, bodies: parts.length };
}

/** `side` × `side` blocks, each a cuboid with a hole and a pin through it. */
function blocks(name, side) {
  const block = golf.Part.cuboid(30, 20, 10);
block.cut(golf.Part.cylinder(4, 30));
  const pin = golf.Part.cylinder(4, 24);
  let group = new golf.Group(name);
  for (let i = 0; i < side; i += 1) {
    for (let j = 0; j < side; j += 1) {
      const at = golf.Location.translation(i * 40, j * 30, 0);
      const placedBlock = block.fork();
      placedBlock.move_by(at);
      placedBlock.set_name(`block-${i}-${j}`);
      const placedPin = pin.fork();
      placedPin.move_by(at);
      placedPin.set_name(`pin-${i}-${j}`);
      group = group.with_part(placedBlock).with_part(placedPin);
    }
  }
  return { group, bodies: 2 * side * side };
}

const scenes = {
  multifeature: () => step('multifeature', 'admix/multifeature2.step'),
  boiler: () => step('boiler', 'onshape-la-pavoni/Boiler 4.0.step'),
  thread: () => step('thread', 'admix/12-24 UNC - 2B.step'),
  'blocks-100': () => blocks('blocks-100', 7),
  'blocks-1000': () => blocks('blocks-1000', 22),
};

fs.mkdirSync(out, { recursive: true });
const index = {};
for (const [name, make] of Object.entries(scenes)) {
  const { group, bodies } = make();
  const bytes = golf.export_transfer(group, CHORD, ANGLE);
  fs.writeFileSync(path.join(out, `${name}.golf-transfer`), bytes);
  index[name] = { file: `${name}.golf-transfer`, bodies, bytes: bytes.length };
}
fs.writeFileSync(path.join(out, 'scenes.json'), `${JSON.stringify(index, null, 2)}\n`);
