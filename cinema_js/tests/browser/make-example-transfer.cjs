// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Writes the browser tests' transfer file with golf_js for Node: make-transfer.cjs GOLF_JS OUT
const [golfJs, out] = process.argv.slice(2);
const golf = require(require('node:path').resolve(golfJs, 'golf_js.js'));
const block = golf.Part.cuboid(60, 40, 20);
block.set_name('block');
const pin = golf.Part.cylinder(8, 50);
pin.set_name('pin');
pin.move_by(golf.Location.translation(0, 0, 10));
// A small box as `show(clash, 'clash')` writes a clash region: a part in a group of its name.
const clash = golf.Part.cuboid(4, 4, 4);
clash.set_name('clash[0]');
clash.move_by(golf.Location.translation(20, 0, 12));
block.cut(pin);
const group = new golf.Group('assembly')
  .with_part(block)
  .with_part(pin)
  .with_group(new golf.Group('clash').with_part(clash));
require('node:fs').writeFileSync(out, golf.export_transfer(group, 0.1, 15));
