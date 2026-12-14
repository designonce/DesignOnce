// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { groupHex } from '../../src/api/groups.ts';
import type { Instance } from '../../src/api/model.ts';
import type { InstanceStyle } from '../../src/api/port.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { look } from '../../src/core/look.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { golf } from './golf.ts';

function setup() {
  const port = new FakeRenderer();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer({} as HTMLElement, { kernel: 'page' }, { session, port: () => port });
  const rows = () => {
    viewer.restyle(viewer.shown.name);
    // Flush the queued styles before reading the fake drawing port.
    (viewer as unknown as { sendStyles(): void }).sendStyles();
    const calls = port.of('setStyles');
    return calls.at(-1)?.[2] as InstanceStyle[];
  };
  return { viewer, port, rows };
}

test('curve style writes are checked against the final effective style', async () => {
  const { viewer } = setup();
  try {
    await viewer.show(golf.Part.cuboid(10, 10, 10), 'block');
    const face = (viewer.shown.find('block') as Instance).faces('Face(1v1)');
    assert.equal(face.borderCurves, false);
    assert.equal(face.curveShape, 'line');
    assert.equal(face.tubeRadius, undefined);
    assert.throws(() => face.style({ curveShape: 'tube' }), /tubeRadius/);
    assert.equal(face.curveShape, 'line');
    face.tubeRadius = 0.5;
    face.curveShape = 'tube';
    assert.equal(face.style()?.tubeRadius, 0.5);
    face.style({ curveShape: 'line' });
    face.style({ curveShape: 'tube', tubeRadius: 1 });
    assert.equal(face.tubeRadius, 1);
    assert.throws(() => face.style({ tubeRadius: 0 }), /tubeRadius/);
    assert.throws(() => face.style({ tubeRadius: -1 }), /tubeRadius/);
    assert.throws(() => face.style({ tubeRadius: Infinity }), /tubeRadius/);
    assert.throws(() => face.style({ tubeRadius: NaN }), /tubeRadius/);
    assert.equal(face.tubeRadius, 1);
    assert.throws(() => face.style({ curveShape: 'wrong', color: '#ff0000' }), /curveShape/);
    assert.notEqual(face.color, '#ff0000');
    viewer.shown.style({ tubeRadius: 2 });
    face.style(null);
    face.curveShape = 'tube';
    assert.equal(face.tubeRadius, 2);
    const block = viewer.shown.find('block') as Instance;
    const other = block.faceIds[1];
    face.style({ curveShape: 'line', tubeRadius: 0.5 });
    viewer.shown.style(null);
    // With no inherited radius, only one face has its own radius.
    const pair = block.faces(['Face(1v1)', other]);
    assert.throws(() => pair.style({ curveShape: 'tube' }), /tubeRadius/);
    assert.equal(face.curveShape, 'line');
    assert.equal(block.faces(other).curveShape, 'line');
    viewer.shown.style({ tubeRadius: 3 });
    block.faces(other).style({ curveShape: 'tube' });
    assert.throws(() => viewer.shown.style(null), /tubeRadius/);
    assert.equal(viewer.shown.tubeRadius, 3);
    assert.equal(block.faces(other).curveShape, 'tube');
  } finally {
    viewer.dispose();
  }
});

test('face bounds and contour ownership resolve separately from fill and outline', async () => {
  const { viewer, port, rows } = setup();
  try {
    await viewer.show(golf.Part.cuboid(10, 10, 10), 'block');
    const block = viewer.shown.find('block') as Instance;
    const id = block.faceIds[0];
    const face = block.faces(id);
    const initial = rows()[0];
    assert.equal(initial.contours.length, 0);
    face.style({ color: '#ee1100' });
    assert.equal(rows()[0].contours.length, 0);
    viewer.shown.style({ borderCurves: true, color: '#113355', tubeRadius: 0.5 });
    face.style({ borderCurves: false });
    assert.equal(
      rows()[0].contours.some((c) => c.id === id),
      false,
    );
    face.style({ borderCurves: true, curveShape: 'tube' });
    const styled = rows()[0];
    assert.equal(styled.contours.find((c) => c.id === id)?.style.radius, 0.5);
    assert.equal(styled.faces.find((f) => f.id === id)?.style.color, '#ee1100');
    face.style({ borderCurves: false });
    viewer.select(face, { group: 'green' });
    const selected = rows()[0];
    assert.equal(selected.contours.find((c) => c.id === id)?.style.color, groupHex('green'));
    const selectedContour = selected.contours.find((c) => c.id === id);
    assert.ok(selectedContour);
    assert.equal(selectedContour.style.width > 1, true);
    const edgeId = port
      .of('applyChanges')
      .flatMap((call) => call[0] as Array<{ faces: Array<{ id: string; edges?: string[] }> }>)
      .flatMap((change) => change.faces)
      .find((item) => item.id === id)?.edges?.[0];
    assert.ok(edgeId);
    assert.equal(
      selected.contours.find((c) => c.id === id)?.style.color,
      selected.edges.find((group) => group.ids.includes(edgeId))?.color,
    );
    viewer.select(null);
    assert.equal(
      rows()[0].contours.some((c) => c.id === id),
      false,
    );
  } finally {
    viewer.dispose();
  }
});

test('direct edge styles take precedence over face boundary styles', async () => {
  const { viewer, port, rows } = setup();
  try {
    await viewer.show(golf.Part.cuboid(10, 10, 10), 'block');
    const block = viewer.shown.find('block') as Instance;
    const faceId = block.faceIds[0];
    const body = port
      .of('applyChanges')
      .flatMap((c) => c[0] as Array<{ faces: Array<{ id: string; edges?: string[] }> }>)
      .find((c) => c.faces.some((f) => f.id === faceId));
    const edgeId = body?.faces.find((f) => f.id === faceId)?.edges?.[0];
    assert.ok(edgeId);
    block.faces(faceId).style({ borderCurves: true, color: '#123456', strokeWidth: 3 });
    assert.equal(rows()[0].edges.find((e) => e.ids.includes(edgeId))?.color, '#123456');
    block
      .edges(edgeId)
      .style({ color: '#654321', strokeWidth: 4, curveShape: 'tube', tubeRadius: 0.75 });
    assert.equal(rows()[0].edges.find((e) => e.ids.includes(edgeId))?.shape, 'tube');
    assert.equal(rows()[0].edges.find((e) => e.ids.includes(edgeId))?.radius, 0.75);
    assert.equal(rows()[0].edges.find((e) => e.ids.includes(edgeId))?.color, '#654321');
    assert.equal(rows()[0].edges.find((e) => e.ids.includes(edgeId))?.width, 4);
    viewer.select(block.faces(faceId), { group: 'green' });
    assert.equal(rows()[0].contours.find((c) => c.id === faceId)?.style.color, groupHex('green'));
    assert.equal(rows()[0].edges.find((e) => e.ids.includes(edgeId))?.color, '#654321');
    viewer.select(block.edges(edgeId), { group: 'blue', add: true });
    assert.equal(rows()[0].edges.find((e) => e.ids.includes(edgeId))?.color, groupHex('blue'));
    assert.equal(rows()[0].edges.find((e) => e.ids.includes(edgeId))?.width, look.highlightWidth);
    block.edges(edgeId).style({ curveShape: 'line' });
    assert.equal(rows()[0].edges.find((e) => e.ids.includes(edgeId))?.shape, undefined);
  } finally {
    viewer.dispose();
  }
});

test('face contours stay with their occurrence and go away when the face is removed', async () => {
  const { viewer, rows } = setup();
  try {
    await viewer.show(golf.Part.cuboid(10, 10, 10), 'block', {
      at: [golf.Location.translation(0, 0, 0), golf.Location.translation(30, 0, 0)],
    });
    const [first, second] = viewer.shown.findAll('block');
    assert.ok(first && second);
    const id = first.faceIds[0];
    first.faces(id).style({ borderCurves: true, curveShape: 'tube', tubeRadius: 0.5 });
    const styled = rows();
    assert.equal(
      styled.find((r) => r.path === first.path)?.contours.find((c) => c.id === id)?.style.shape,
      'tube',
    );
    assert.equal(styled.find((r) => r.path === second.path)?.contours.length, 0);
    first.faces(id).style(null);
    assert.equal(rows().find((r) => r.path === first.path)?.contours.length, 0);
    viewer.shown.style({ borderCurves: true });
    await viewer.show(golf.Part.cylinder(4, 10), 'block');
    const current = viewer.shown.find('block') as Instance;
    const live = new Set(current.faceIds);
    assert.equal(
      rows().every((r) => r.contours.every((c) => live.has(c.id))),
      true,
    );
  } finally {
    viewer.dispose();
  }
});
