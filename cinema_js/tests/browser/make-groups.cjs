// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

const [golfJs, out] = process.argv.slice(2);
const golf = require(require('node:path').resolve(golfJs, 'golf_js.js'));
const bolt = golf.Part.cuboid(2, 2, 2);
bolt.set_name('bolt');
let group = new golf.Group('root');
for (const x of [0, 20]) {
  const placed = bolt;
  placed.move_by(golf.Location.translation(x, 0, 0));
  group = group.with_group(new golf.Group('same').with_part(placed).with_part(placed));
}
require('node:fs').writeFileSync(out, golf.export_transfer(group, 0.1, 15));
