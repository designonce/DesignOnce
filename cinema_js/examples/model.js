// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A golf script for the viewer's kernel: a plate and two bolts, with the plate's thickness as a
// method the page calls (DESIGN.md §5.2).
import { Location, Part, show } from 'golf';

let thickness = 10;

function build() {
  show(Part.cuboid(80, 60, thickness), 'plate');
  show(Part.cylinder(3, 20), 'bolt', {
    at: [Location.translation(-30, -20, 0), Location.translation(30, -20, 0)],
  });
}

export function setThickness(value) {
  thickness = value;
  build();
}

build();
