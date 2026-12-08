// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { KernelHost } from '../../src/kernel/host.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import type { KernelEvent, RequestKind } from '../../src/kernel/protocol.ts';
import { ScriptHost } from '../../src/kernel/scripts.ts';
import { golf } from './golf.ts';

const bracket = `
import { Part, show } from 'golf';
let thickness = 10;
const build = () => show(Part.cuboid(80, 60, thickness), 'plate');
build();
export function setThickness(t) { thickness = t; build(); build(); }
export async function later(t) { await new Promise((r) => setTimeout(r, 5)); return t * 2; }
`;

const kernel = () => {
  const host = new KernelHost(golf, 'page');
  new ScriptHost(host, dataModuleLoader);
  const events: KernelEvent[] = [];
  host.emit = (event) => events.push(event);
  let id = 0;
  const send = (kind: RequestKind, payload: unknown) =>
    host.handle({ v: 1, id: ++id, kind, payload });
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
  return { host, events, send, settle };
};

test('a script runs, shows its part and gives its exports', async () => {
  const { host, send } = kernel();
  const reply = await send('run', { name: 'bracket', text: bracket });
  assert.deepEqual(reply.payload, { exports: ['later', 'setThickness'] });
  assert.equal(host.model('bracket')?.nodes()[0].name, 'plate');
});

test('a call replaces the part and sends one set of changes; async exports are awaited', async () => {
  const { host, events, send, settle } = kernel();
  await send('run', { name: 'bracket', text: bracket });
  await settle();
  events.length = 0;
  const reply = await send('call', { name: 'bracket', exportName: 'setThickness', args: [12] });
  assert.equal(reply.kind, 'result');
  await settle();
  assert.deepEqual(
    events.map((e) => e.kind),
    ['tree', 'changes'],
  );
  const part = host.model('bracket')?.definition('plate')?.part;
  assert.ok(Math.abs((part?.volume() ?? 0) - 80 * 60 * 12) < 1e-6);
  const later = await send('call', { name: 'bracket', exportName: 'later', args: [4] });
  assert.equal(later.payload, 8);
});

test('the function form gives the same exports', async () => {
  const { host, send } = kernel();
  const fn = `({ Part, show }, args) => {
    show(Part.cuboid(args.size, 10, 10), 'plate');
    return { setThickness(t) { show(Part.cuboid(10, 10, t), 'plate'); } };
  }`;
  const reply = await send('run', { name: 'f', fn, args: { size: 20 } });
  assert.deepEqual(reply.payload, { exports: ['setThickness'] });
  assert.ok(Math.abs((host.model('f')?.definition('plate')?.part.volume() ?? 0) - 2000) < 1e-6);
});

test('a script reads and replaces a part of another model', async () => {
  const { host, send } = kernel();
  host.showPart('revA', 'plate', golf.Part.cuboid(10, 10, 10));
  const text = `
    import { model, show, Location } from 'golf';
    const plate = model('revA').part('plate');
    plate.move_by(Location.translation(5, 0, 0));
    show(plate, 'plate', { model: 'revA' });
  `;
  const edit = await send('run', { name: 'edit', text });
  assert.equal(edit.kind, 'result', JSON.stringify(edit.payload));
  const moved = host.model('revA')?.definition('plate')?.part;
  assert.equal(moved?.bounding_box().min()[0], 0);
});

test('bad scripts reject and leave no model', async () => {
  const { host, send } = kernel();
  const bad = [
    `import { Part, show } from 'golf'; show(Part.cuboid(1, 1, 1), 'a'); export function model() {}`,
    `import x from './x.js';`,
    `import { Part, show } from 'golf'; show(Part.cuboid(1, 1, 1), 'a'); throw new Error('top');`,
  ];
  for (const [i, text] of bad.entries()) {
    const reply = await send('run', { name: `bad${i}`, text });
    assert.equal(reply.kind, 'error', text);
    assert.equal(host.model(`bad${i}`), undefined);
  }
});
