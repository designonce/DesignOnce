// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { readSidecars, readSource, sidecarNames } from '../../src/api/sources.ts';
import { KernelHost } from '../../src/kernel/host.ts';
import { registerLoad } from '../../src/kernel/load.ts';
import { golf } from './golf.ts';

const data = (name: string) =>
  new Uint8Array(readFileSync(new URL(`../data/${name}`, import.meta.url)));

const kernel = () => {
  const host = new KernelHost(golf, 'page');
  registerLoad(host);
  let id = 0;
  const load = (name: string, bytes: Uint8Array) =>
    host.handle({ v: 1, id: ++id, kind: 'load', payload: { model: 'm', name, bytes } });
  return { host, load };
};

test('a STEP file loads each part as one instance, named as the file names it', async () => {
  const { host, load } = kernel();
  const reply = await load('torus_holes.step', data('torus_holes.step'));
  assert.equal(reply.kind, 'result');
  const { parts } = reply.payload as { parts: string[] };
  const nodes = host.model('m')?.nodes() ?? [];
  assert.ok(parts.length > 0);
  assert.deepEqual(
    nodes.filter((n) => n.part).map((n) => n.part),
    parts,
  );
});

test('an STL file loads as one part', async () => {
  const { host, load } = kernel();
  const reply = await load('cube.stl', data('cube.stl'));
  assert.deepEqual(reply.payload, { parts: ['cube'], warnings: [] });
  assert.ok((host.model('m')?.definition('cube')?.part.num_faces() ?? 0) > 0);
});

test('bad files reject, and a good load afterwards works', async () => {
  const { host, load } = kernel();
  const step = data('torus_holes.step');
  const bad: Array<[string, Uint8Array]> = [
    ['empty.step', new Uint8Array(0)],
    ['image.step', Uint8Array.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a])],
    ['half.step', step.subarray(0, step.length >> 1)],
  ];
  for (const [name, bytes] of bad) {
    const reply = await load(name, bytes);
    assert.equal(reply.kind, 'error', name);
    const error = reply.payload as { code?: string; name: string };
    assert.ok(
      error.code === 'InvalidValue' || error.name === 'GolfError',
      `${name}: ${error.name}`,
    );
  }
  assert.equal(host.model('m')?.nodes().length ?? 0, 0);
  assert.equal((await load('torus_holes.step', step)).kind, 'result');
});

test('a .b64.txt source decodes to the file it holds', async () => {
  const step = data('torus_holes.step');
  const text = Buffer.from(step).toString('base64');
  const saved = globalThis.fetch;
  globalThis.fetch = async () => new Response(text);
  try {
    const { name, bytes } = await readSource('https://example.com/models/x.step.b64.txt');
    assert.equal(name, 'x.step');
    assert.deepEqual(bytes, step);
  } finally {
    globalThis.fetch = saved;
  }
});

test('features of another run are left out with a warning', () => {
  assert.deepEqual(sidecarNames('bracket.step'), {
    model: 'bracket.model.json',
    features: 'bracket.features.json',
  });
  const features = [{ part: 'bracket', name: 'bore', ids: ['Face(12v4)'] }];
  const other = readSidecars({ version: 3 }, { version: 4, features });
  assert.equal(other.features.length, 0);
  assert.ok(other.warnings[0].includes('3') && other.warnings[0].includes('4'));
  const same = readSidecars({ version: 4, source: 'bracket.py' }, { version: 4, features });
  assert.deepEqual(same.features, features);
  assert.equal(same.warnings.length, 0);
});
