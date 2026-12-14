// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { test } from 'node:test';
import { gzipSync } from 'node:zlib';
import type { Model } from '../../src/api/model.ts';
import {
  fetchSystemRecording,
  loadSystemRecording,
  readSystemRecording,
  recordedSystemVariables,
  SYSTEM_SEGMENT_FIELDS,
  type SystemColumnList,
  type SystemExaggeration,
  type SystemMotionScale,
  SystemPlayback,
  type SystemRecording,
  type SystemRecordingInput,
  sampleSystem,
  sampleSystemBodies,
  systemMotionScales,
  systemTimeRange,
  systemTracePath,
  systemTraceShapes,
  traceSystem,
} from '../../src/api/system.ts';
import { systemDiagramModel } from '../../src/api/system-diagram.ts';
import { describeSystemAction, systemMeasureRows } from '../../src/api/system-panels.ts';
import {
  probeScopes,
  scopeSeries,
  scopeTicks,
  scopeUnitFactor,
} from '../../src/api/system-scopes.ts';
import { SYSTEM_THEMES, type SystemToken } from '../../src/api/system-theme.ts';
import {
  followTheme,
  SYSTEM_STYLE,
  systemColours,
  unitFactor,
  unitKind,
} from '../../src/api/system-ui.ts';
import type { Viewer } from '../../src/api/viewer.ts';
import { golf } from './golf.ts';

const fixture = (name: string) => new URL(`../fixtures/${name}`, import.meta.url);
const handmade = (): SystemRecordingInput =>
  JSON.parse(readFileSync(fixture('system_recording_handmade.json'), 'utf8'));
const close = (a: number | null, b: number, tolerance = 1e-9) =>
  assert.ok(a !== null && Math.abs(a - b) <= tolerance, `${a} is not within ${tolerance} of ${b}`);

/** Version 1 reader input, whose columns are plain lists. */
type PlainRecording = Extract<SystemRecordingInput, { version: 1 }>;
/** Reader input with parts, bodies and every view list, so tests can change them. */
type TestRecording = PlainRecording & Pick<SystemRecording, 'parts' | 'bodies' | 'views'>;

/** A recording with only what a test needs, as JSON gives it (plain arrays). */
function small(): TestRecording {
  return {
    format: 'golf-system-recording',
    version: 1,
    metadata: {
      name: 'small',
      components: [
        { path: 'a', kind: 'group' },
        { path: 'a.b', kind: 'leaf' },
        { path: 'a.c', kind: 'leaf', parent: 'a' },
        { path: 'd', kind: 'leaf' },
      ],
      variables: [
        { id: 'time', kind: 'time', unit: 's', owner: 'run', component: null, readers: ['a.b.x'] },
        {
          id: 'a.b.x',
          kind: 'signal',
          unit: 'm',
          owner: 'signal_graph',
          component: 'a.b',
          readers: ['a.c.y'],
        },
        {
          id: 'a.c.y',
          kind: 'signal',
          unit: 'N',
          owner: 'signal_graph',
          component: 'a.c',
          readers: ['d.z', 'a.c.f'],
        },
        {
          id: 'd.z',
          kind: 'signal',
          unit: 'N',
          owner: 'signal_graph',
          component: 'd',
          readers: ['a.b.x'],
        },
        {
          id: 'a.n.across',
          kind: 'node_across',
          unit: 'm/s',
          owner: 'network',
          component: 'a',
          readers: [],
        },
        {
          id: 'a.n.position',
          kind: 'node_position',
          unit: 'm',
          owner: 'network',
          component: 'a',
          readers: [],
        },
        {
          id: 'a.c.f.through',
          kind: 'element_through',
          unit: 'N',
          owner: 'network',
          component: 'a.c',
          readers: [],
        },
      ],
      parameters: [],
      nodes: [
        { id: 'a.n', domain: 'translational', reference: false },
        { id: 'ground', domain: 'translational', reference: true },
      ],
      elements: [
        {
          id: 'a.c.f',
          kind: 'source',
          component: 'a.c',
          terms: [{ node: 'a.n', ratio: '1', reaction: true }],
        },
        {
          id: 'a.m',
          kind: 'storage',
          component: 'a',
          terms: [{ node: 'a.n', ratio: '1', reaction: true }],
        },
        {
          id: 'd.k',
          kind: 'spring_damper',
          component: 'd',
          terms: [
            { node: 'a.n', ratio: '1', reaction: true },
            { node: 'ground', ratio: '-1', reaction: true },
          ],
        },
      ],
      events: [],
      monitors: [],
      groups: [],
    },
    recording: {
      interval: 1,
      timestep: 0.1,
      end_time: 2,
      series: [
        {
          id: 'a.b.x',
          unit: 'm',
          // Interval 0: min 0 at 0 s, max 1 at 0.9 s, last 1; interval 1: min 2 at 1 s, max 5
          // at 1.5 s, last 3.
          segments: [
            {
              start: 0,
              min: [0, 2],
              max: [1, 5],
              last: [1, 3],
              min_step: [0, 0],
              max_step: [9, 5],
            },
          ],
        },
      ],
      full_rate_times: [0, 0.5, 1, 1.5, 2],
      full_rate: [{ id: 'a.n.position', unit: 'm', values: [0, 0.001, 0.002, 0.003, 0.004] }],
      events: [{ time: 1, id: 'go', actions: [{ action: 'log', message: 'started' }] }],
      complete: true,
    },
    monitors: [],
    energy: null,
    parts: [
      { name: 'slide', transfer: 'AA==' },
      { name: 'arm', transfer: 'AA==' },
    ],
    bodies: [
      {
        part: 'arm',
        parent: 'slide',
        motions: [
          {
            variable: 'a.b.x',
            kind: 'rotate',
            axis: [0, 0, 1],
            origin_mm: [10, 0, 0],
            scale: Math.PI / 2,
            offset: 0,
          },
        ],
      },
      {
        part: 'slide',
        parent: null,
        motions: [
          { variable: 'a.n.position', kind: 'translate', axis: [1, 0, 0], scale: 1000, offset: 0 },
        ],
      },
    ],
    views: { scopes: [], measures: [], traces: [], exaggeration: [] },
  };
}

/** The first series' first segment, to edit a test recording. */
const segment = (r: PlainRecording) => r.recording.series[0].segments[0];

test('the reader copies the recording, fills optional fields and keeps unknown ones', () => {
  const input: PlainRecording & { extra?: number } = small();
  delete input.views;
  input.metadata.groups = undefined;
  input.extra = 4;
  const read = readSystemRecording(input);
  assert.deepEqual(read.views, { scopes: [], measures: [], traces: [], exaggeration: [] });
  assert.deepEqual(read.metadata.groups, []);
  assert.equal((read as unknown as { extra: number }).extra, 4);
  segment(input).last[0] = 99;
  assert.equal(read.recording.series[0].segments[0].last[0], 1);
  assert.ok(read.recording.series[0].segments[0].last instanceof Float64Array);
  const handmadeRead = readSystemRecording(handmade());
  assert.equal(handmadeRead.bodies.length, 2);
  assert.deepEqual(systemTimeRange(handmadeRead), [0, 1]);
});

test('the reader names the first wrong field', () => {
  const cases: [(r: TestRecording) => void, RegExp][] = [
    [
      (r) => {
        (r as { format: string }).format = 'other';
      },
      /format/,
    ],
    [
      (r) => {
        (r as { version: number }).version = 3;
      },
      /version/,
    ],
    [
      (r) => {
        r.metadata.components[2].parent = 'missing';
      },
      /components\[2\]\.parent/,
    ],
    [
      (r) => {
        r.metadata.variables[1].id = 'time';
      },
      /repeats the id "time"/,
    ],
    [
      (r) => {
        r.metadata.elements[0].terms[0].node = 'nowhere';
      },
      /elements\[0\]\.terms\[0\]/,
    ],
    [
      (r) => {
        r.recording.interval = 0;
      },
      /recording\.interval/,
    ],
    [
      (r) => {
        r.recording.series[0].segments.push({ ...r.recording.series[0].segments[0], start: 1 });
      },
      /segments\[1\]\.start is not a whole number after the segment before/,
    ],
    [
      (r) => {
        segment(r).min_step[1] = 0.5;
      },
      /segments\[0\]\.min_step\[1\] is not a whole number of steps/,
    ],
    [
      (r) => {
        segment(r).min[1] = 6;
      },
      /interval 1 has min above max/,
    ],
    [
      (r) => {
        (r.recording as { timestep?: number }).timestep = undefined;
      },
      /recording\.timestep/,
    ],
    [
      (r) => {
        (r.recording as { end_time?: number }).end_time = undefined;
      },
      /recording\.end_time/,
    ],
    [
      (r) => {
        r.recording.full_rate[0].values = [0, 0.001, 0.002, 0.003];
      },
      /full_rate\[0\]\.values/,
    ],
    [
      (r) => {
        r.recording.full_rate_times = [0, 0.5, 0.1, 1.5, 2];
      },
      /full_rate_times\[2\]/,
    ],
    [
      (r) => {
        r.bodies[0].motions[0].variable = 'd.z';
      },
      /not a recorded variable: "d\.z"/,
    ],
    [
      (r) => {
        r.bodies[0].motions[0].axis = [0, 0, 2];
      },
      /unit vector/,
    ],
    [
      (r) => {
        r.bodies[1].parent = 'arm';
      },
      /own ancestor/,
    ],
    [
      (r) => {
        r.bodies[0].parent = 'floor';
      },
      /parent with no body/,
    ],
    [
      (r) => {
        r.bodies[0].part = 'missing';
      },
      /bodies\[0\]\.part/,
    ],
    [
      (r) => {
        r.parts[0].transfer = '';
      },
      /parts\[0\]\.transfer/,
    ],
    [
      (r) => {
        r.views.measures.push({ label: 'x', monitor: 'm', limit: null, sense: 'up' as 'max' });
      },
      /sense/,
    ],
  ];
  for (const [edit, message] of cases) {
    const value = small();
    edit(value);
    assert.throws(() => readSystemRecording(value), message);
  }
});

test('sampling interpolates full-rate samples and decimated first and last values', () => {
  const r = readSystemRecording(small());
  close(sampleSystem(r, 'a.n.position', 0.25), 0.0005);
  close(sampleSystem(r, 'a.n.position', -3), 0);
  close(sampleSystem(r, 'a.n.position', 9), 0.004);
  // Series points: the first interval's earliest extreme (0, 0), then each `last` at its
  // interval's end, the final one at the run's `end_time` (2 s): (1, 1) (2, 3).
  close(sampleSystem(r, 'a.b.x', 0.45), 0.45);
  close(sampleSystem(r, 'a.b.x', 1.5), 2);
  close(sampleSystem(r, 'a.b.x', 5), 3);
  assert.equal(sampleSystem(r, 'd.z', 1), null);
  assert.throws(() => sampleSystem(r, 'a.b.x', Number.NaN));
  assert.deepEqual(recordedSystemVariables(r), ['a.n.position', 'a.b.x']);
  // A variable in both lists samples from full rate.
  const both = small();
  both.recording.series.push({ ...both.recording.series[0], id: 'a.n.position' });
  close(sampleSystem(readSystemRecording(both), 'a.n.position', 0.25), 0.0005);
});

test('traces take the interval extremes as their band', () => {
  const r = readSystemRecording(small());
  const trace = traceSystem(r, 'a.b.x', 0, 2, 2);
  assert.ok(trace);
  assert.equal(trace.unit, 'm');
  // Each column takes the intervals inside it and the values at its two ends: column 1 starts
  // at t = 1, where the line is 1, below interval 1's minimum of 2.
  assert.deepEqual([...trace.min], [0, 1]);
  assert.deepEqual([...trace.max], [1, 5]);
  close(trace.value[0], 0.5);
  const outside = traceSystem(r, 'a.b.x', 5, 6, 3);
  assert.ok(outside?.min.every(Number.isNaN));
  const full = traceSystem(r, 'a.n.position', 0, 2, 4);
  assert.ok(full);
  close(full.min[1], 0.001);
  close(full.max[1], 0.002);
  assert.equal(traceSystem(r, 'd.z', 0, 1, 4), null);
});

test('bodies apply their motions after their parent chain', () => {
  const r = readSystemRecording(small());
  // t = 0.5: slide x = 1 mm; a.b.x = 0.5, so the arm turns 45° about z through (10, 0, 0).
  const poses = sampleSystemBodies(r, 0.5);
  const slide = poses.get('slide');
  const arm = poses.get('arm');
  assert.ok(slide && arm);
  close(slide.position_mm[0], 1);
  assert.deepEqual(slide.rotation_xyzw, [0, 0, 0, 1]);
  const angle = Math.PI / 4;
  close(arm.rotation_xyzw[2], Math.sin(angle / 2));
  close(arm.rotation_xyzw[3], Math.cos(angle / 2));
  // p' = R (p - o) + o + slide: the origin of the arm goes to o - R o + slide.
  close(arm.position_mm[0], 10 - 10 * Math.cos(angle) + 1);
  close(arm.position_mm[1], -10 * Math.sin(angle));
  close(arm.position_mm[2], 0);
  // Motions apply in order, each in the parent's frame: translate then rotate about the origin
  // moves the translated point.
  const ordered = small();
  ordered.bodies = [
    {
      part: 'slide',
      parent: null,
      motions: [
        { variable: 'a.n.position', kind: 'translate', axis: [1, 0, 0], scale: 1000, offset: 0 },
        {
          variable: 'a.b.x',
          kind: 'rotate',
          axis: [0, 0, 1],
          origin_mm: [0, 0, 0],
          scale: Math.PI / 2,
          offset: 0,
        },
      ],
    },
  ];
  const turned = sampleSystemBodies(readSystemRecording(ordered), 1).get('slide');
  // x = 2 mm, a.b.x = 1 so 90°: (2, 0, 0) turns to (0, 2, 0).
  close(turned?.position_mm[0] ?? Number.NaN, 0, 1e-12);
  close(turned?.position_mm[1] ?? Number.NaN, 2);
  // offset is subtracted before scaling.
  ordered.bodies[0].motions = [
    { variable: 'a.n.position', kind: 'translate', axis: [0, 1, 0], scale: 1000, offset: 0.001 },
  ];
  close(
    sampleSystemBodies(readSystemRecording(ordered), 0).get('slide')?.position_mm[1] ?? Number.NaN,
    -1,
  );
});

test('the handmade carriage and rotor move with the recorded position and angle', () => {
  const r = readSystemRecording(handmade());
  const t = 0.35;
  const x = sampleSystem(r, 'axis.carriage.x.position', t);
  const angle = sampleSystem(r, 'axis.motor.shaft.position', t);
  assert.ok(x !== null && angle !== null);
  const poses = sampleSystemBodies(r, t);
  close(poses.get('carriage')?.position_mm[0] ?? Number.NaN, x * 1000);
  close(poses.get('rotor')?.position_mm[0] ?? Number.NaN, x * 1000);
  const q = poses.get('rotor')?.rotation_xyzw ?? [0, 0, 0, 1];
  const half = Math.atan2(Math.hypot(q[0], q[1], q[2]), q[3]);
  const wrapped = ((angle % (2 * Math.PI)) + 2 * Math.PI) % (2 * Math.PI);
  const turned = 2 * half * Math.sign(q[0] || 1);
  close(((turned % (2 * Math.PI)) + 2 * Math.PI) % (2 * Math.PI), wrapped, 1e-6);
});

test('playback moves models with bodies and clamps seeks', async () => {
  const styles = new Map<string, Record<string, unknown>[]>();
  const models = new Map(
    ['slide', 'arm'].map((name) => [
      name,
      {
        style: (s: Record<string, unknown>) => styles.set(name, [...(styles.get(name) ?? []), s]),
        remove: async () => {},
      } as unknown as Model,
    ]),
  );
  const player = new SystemPlayback(readSystemRecording(small()), models);
  assert.equal(player.startTime, 0);
  assert.equal(player.endTime, 2);
  player.seek(0.5);
  close((styles.get('slide')?.at(-1)?.position as number[])[0], 1);
  close(player.value('a.b.x'), 0.5);
  player.seek(10);
  assert.equal(player.currentTime, 2);
  assert.throws(
    () =>
      new SystemPlayback(
        readSystemRecording(small()),
        new Map([['slide', models.get('slide') as Model]]),
      ),
  );
  await player.dispose();
  assert.throws(() => player.seek(1));
});

test('the diagram nests components by parent or dotted prefix', () => {
  const r = readSystemRecording(small());
  const top = systemDiagramModel(r, null);
  assert.deepEqual(
    top.blocks.filter((b) => b.component).map((b) => [b.id, b.children]),
    [
      ['a', 2],
      ['d', 0],
    ],
  );
  assert.deepEqual(top.crumbs, [{ path: null, label: 'small' }]);
  // a.c.y goes from a to d; d.z from d to a; time is not wired.
  assert.deepEqual(
    top.wires.map((w) => [w.variable, w.from, w.to]),
    [
      ['a.c.y', 'a', 'd'],
      ['d.z', 'd', 'a'],
    ],
  );
  // Node a.n belongs to a; d.k on it joins d to a.
  assert.deepEqual(
    top.junctions.map((j) => [j.node, j.blocks.sort()]),
    [['a.n', ['a', 'd']]],
  );
  const inside = systemDiagramModel(r, 'a');
  assert.deepEqual(
    inside.crumbs.map((c) => c.path),
    [null, 'a'],
  );
  const ids = inside.blocks.map((b) => b.id).sort();
  assert.deepEqual(ids, ['a.b', 'a.c', 'element:a.m', 'in:d.z', 'out:a.c.y', 'physical:a.n']);
  assert.deepEqual(
    inside.wires.map((w) => [w.variable, w.from, w.to]),
    [
      ['a.b.x', 'a.b', 'a.c'],
      ['a.c.y', 'a.c', 'out:a.c.y'],
      ['d.z', 'in:d.z', 'a.b'],
    ],
  );
  // Inside a, the source a.c.f, the storage a.m and d.k outside share a.n.
  assert.deepEqual(
    inside.junctions.map((j) => j.blocks.sort()),
    [['a.c', 'element:a.m', 'physical:a.n']],
  );
  const c = inside.blocks.find((b) => b.id === 'a.c');
  assert.deepEqual([c?.inputs, c?.outputs], [['a.b.x'], ['a.c.y']]);
  // Inports to the left, outports to the right, blocks in signal order.
  const column = (id: string) => inside.blocks.find((b) => b.id === id)?.column ?? -1;
  assert.ok(
    column('in:d.z') < column('a.b') &&
      column('a.b') < column('a.c') &&
      column('a.c') < column('out:a.c.y'),
  );
  // Parameters are wired only when asked for.
  r.metadata.variables.push({
    id: 'a.b.k',
    kind: 'parameter',
    unit: '1',
    owner: 'host',
    component: 'a.b',
    readers: ['a.c.y'],
  });
  assert.ok(!systemDiagramModel(r, 'a').wires.some((w) => w.variable === 'a.b.k'));
  assert.ok(
    systemDiagramModel(r, 'a', { parameters: true }).wires.some((w) => w.variable === 'a.b.k'),
  );
});

test('the handmade diagram wires the axis to the job and the supply', () => {
  const r = readSystemRecording(handmade());
  const top = systemDiagramModel(r, null);
  assert.deepEqual(
    top.blocks.map((b) => b.id),
    ['job', 'axis', 'supply'],
  );
  assert.deepEqual(
    top.wires.map((w) => [w.variable, w.from, w.to]),
    [
      ['job.x_ref', 'job', 'axis'],
      ['axis.motor.drive.power', 'axis', 'supply'],
    ],
  );
  const axis = systemDiagramModel(r, 'axis');
  const wires = axis.wires.map((w) => `${w.from} > ${w.to}`);
  assert.ok(wires.includes('axis.carriage > axis.controller'));
  assert.ok(wires.includes('axis.controller > axis.motor'));
  assert.ok(wires.includes('in:job.x_ref > axis.controller'));
  const shaft = axis.junctions.find((j) => j.node === 'axis.motor.shaft');
  assert.deepEqual(shaft?.blocks.sort(), ['axis.motor', 'element:axis.screw']);
});

test('measures take margins from limits and sense', () => {
  const rows = systemMeasureRows(readSystemRecording(handmade()));
  assert.deepEqual(
    rows.map((r) => [r.monitor, r.pass]),
    [
      ['peak_following_error', true],
      ['peak_drive_power', true],
      ['min_bus_voltage', true],
    ],
  );
  const error = rows[0];
  close(error.margin, 5 - (error.result?.value ?? 0));
  const bus = rows[2];
  close(bus.margin, (bus.result?.value ?? 0) - 44);
  const r = readSystemRecording(handmade());
  r.views.measures = [];
  assert.deepEqual(
    systemMeasureRows(r).map((row) => [row.label, row.sense, row.margin]),
    [
      ['peak_following_error', 'max', null],
      ['peak_drive_power', 'max', null],
      ['min_bus_voltage', 'min', null],
    ],
  );
  assert.equal(
    describeSystemAction({
      action: 'set_mode',
      target: 'brake',
      value: 1,
      queued_for: 0.7,
      queued_as: 'brake_on',
    }),
    'set mode brake = 1 (queued for 0.700 s as brake_on)',
  );
});

test('scope helpers convert units and choose round ticks', () => {
  close(unitFactor('m', 'mm'), 1000);
  close(unitFactor('rad/s', 'rpm'), 60 / (2 * Math.PI));
  assert.equal(unitFactor('m', 'V'), null);
  assert.equal(unitFactor('furlong', 'furlong'), 1);
  assert.deepEqual(scopeTicks(0, 1, 5), [0, 0.2, 0.4, 0.6, 0.8, 1]);
});

test('the exporter fixture, when present, reads and draws', {
  skip: !existsSync(fixture('system_recording_v1.json')),
}, () => {
  const r = readSystemRecording(
    JSON.parse(readFileSync(fixture('system_recording_v1.json'), 'utf8')),
  );
  const [start, end] = systemTimeRange(r);
  assert.ok(end >= start);
  for (const variable of recordedSystemVariables(r)) {
    const value = sampleSystem(r, variable, (start + end) / 2);
    assert.ok(value !== null && Number.isFinite(value), variable);
  }
  sampleSystemBodies(r, end);
  for (const path of [null, ...r.metadata.components.map((c) => c.path)]) {
    const model = systemDiagramModel(r, path);
    const ids = new Set(model.blocks.map((b) => b.id));
    for (const wire of model.wires) assert.ok(ids.has(wire.from) && ids.has(wire.to));
  }
  const rows = systemMeasureRows(r);
  assert.ok(rows.length && rows.every((row) => row.result !== null));
  // The turntable arm with a slider on it (golf_simulation/examples/system/arm_slider.py).
  const top = systemDiagramModel(r, null);
  assert.ok(
    top.wires.some((w) => w.variable === 'arm.node.across' && w.from === 'arm' && w.to === 'motor'),
  );
  assert.deepEqual(top.junctions.find((j) => j.node === 'arm.node')?.blocks.sort(), [
    'arm',
    'bearing',
    'motor',
  ]);
  const motor = top.blocks.find((b) => b.id === 'motor');
  assert.ok(motor?.inputs.includes('motor.command') && motor.outputs.includes('motor.torque'));
  // The slider's body is a child of the arm's: its point turns with the arm angle.
  const t = 1.5;
  const angle = sampleSystem(r, 'arm.node.position', t) ?? Number.NaN;
  const out = ((sampleSystem(r, 'slider.node.position', t) ?? Number.NaN) + 0.1) * 1000;
  const slider = sampleSystemBodies(r, t).get('slider');
  close(slider?.position_mm[0] ?? Number.NaN, out * Math.cos(angle), 1e-6);
  close(slider?.position_mm[1] ?? Number.NaN, out * Math.sin(angle), 1e-6);
});

test('compact series: segments, step times, last values at interval ends', () => {
  const r = small();
  r.recording.interval = 0.01;
  r.recording.timestep = 0.001;
  r.recording.end_time = 0.074;
  r.recording.full_rate_times = [];
  r.recording.full_rate = [];
  r.bodies = [];
  r.recording.events = [];
  // Intervals 2-3, a gap, then 6-7: the run's last sample is at step 4 of interval 7.
  r.recording.series[0].segments = [
    { start: 2, min: [1, 3], max: [2, 4], last: [2, 4], min_step: [3, 0], max_step: [9, 9] },
    { start: 6, min: [5, 6], max: [6, 8], last: [6, 7], min_step: [0, 1], max_step: [9, 4] },
  ];
  const read = readSystemRecording(r);
  const [first, second] = read.recording.series[0].segments;
  for (const field of SYSTEM_SEGMENT_FIELDS) assert.ok(first[field] instanceof Float64Array);
  assert.equal(second.start, 6);
  // Points: each segment starts at its first interval's earliest extreme (0.023 s and 0.06 s);
  // `last` stands at the interval's end, the run's final interval at the run's `end_time`.
  const [start, end] = systemTimeRange(read);
  close(start, 0.023);
  close(end, 0.074);
  close(sampleSystem(read, 'a.b.x', 0.023), 1);
  close(sampleSystem(read, 'a.b.x', 0.03), 2);
  close(sampleSystem(read, 'a.b.x', 0.04), 4);
  // Across the gap, from (0.04, 4) to (0.06, 5).
  close(sampleSystem(read, 'a.b.x', 0.05), 4.5);
  close(sampleSystem(read, 'a.b.x', 0.07), 6);
  close(sampleSystem(read, 'a.b.x', 0.074), 7);
  close(sampleSystem(read, 'a.b.x', 0.072), 6.5);
  // Bands cover each interval with a sample, the final one up to the run's end.
  const trace = traceSystem(read, 'a.b.x', 0.02, 0.08, 6);
  assert.ok(trace);
  assert.deepEqual([...trace.min.slice(0, 2)], [1, 2]);
  assert.deepEqual([...trace.max.slice(0, 2)], [2, 4]);
  // In the gap only the line counts; the final column has interval 7's maximum.
  close(trace.min[2], 4);
  close(trace.max[2], 4.5);
  assert.equal(trace.max[5], 8);
  // The final interval ends at `end_time`, whatever the steps of its extremes, and at most at the
  // interval's own end.
  for (const [endTime, expected] of [
    [0.0725, 0.0725],
    [0.09, 0.08],
  ]) {
    const ended = structuredClone(r);
    ended.recording.end_time = endTime;
    const read = readSystemRecording(ended);
    close(systemTimeRange(read)[1], expected);
    close(sampleSystem(read, 'a.b.x', expected), 7);
  }
  // Older layouts are refused with a message, and a column of the wrong length names itself.
  const old = small() as unknown as { recording: { series: Record<string, unknown>[] } };
  old.recording.series[0] = { id: 'a.b.x', unit: 'm', first: [0], last: [0] };
  assert.throws(() => readSystemRecording(old), /older layout without segments/);
  const short = small();
  segment(short).max = [1];
  assert.throws(
    () => readSystemRecording(short),
    /series\[0\]\.segments\[0\]\.max has 1 entries, not 2/,
  );
});

test('full-rate samples count only inside their windows; series fill the gaps', () => {
  const r = small() as unknown as {
    recording: Record<string, unknown> & { full_rate: unknown[]; full_rate_times: unknown };
  };
  // Full rate over [0, 0.5] and [1.5, 2]; a.b.x also has a series, a.n.position does not.
  r.recording.full_rate_times = [0, 0.25, 0.5, 1.5, 1.75, 2];
  r.recording.full_rate = [
    { id: 'a.n.position', unit: 'm', values: [0, 1, 2, 3, 4, 5] },
    { id: 'a.b.x', unit: 'm', values: [10, 10, 10, 10, 10, 10] },
  ];
  r.recording.full_rate_windows = [
    [1.5, 2],
    [0, 0.5],
  ];
  const read = readSystemRecording(r);
  assert.deepEqual(read.recording.full_rate_windows, [
    [0, 0.5],
    [1.5, 2],
  ]);
  // Inside a window: full rate. Between windows: the series' point (1, 1), and the line from
  // the last full-rate sample (0.5, 10) to it.
  close(sampleSystem(read, 'a.b.x', 0.25), 10);
  close(sampleSystem(read, 'a.b.x', 0.7), 10 + ((1 - 10) * 0.2) / 0.5);
  close(sampleSystem(read, 'a.b.x', 1), 1);
  close(sampleSystem(read, 'a.b.x', 1.75), 10);
  // Full rate only: the value holds across the gap and the scope draws nothing there.
  close(sampleSystem(read, 'a.n.position', 1), 2);
  close(sampleSystem(read, 'a.n.position', 1.49), 2);
  close(sampleSystem(read, 'a.n.position', 1.625), 3.5);
  const trace = traceSystem(read, 'a.n.position', 0, 2, 8);
  assert.ok(trace);
  assert.ok(Number.isNaN(trace.value[3]) && Number.isNaN(trace.value[4]));
  assert.ok(Number.isFinite(trace.value[0]) && Number.isFinite(trace.value[7]));
  // A sample outside every window is left out where a series can stand in.
  const outside = small() as unknown as typeof r;
  outside.recording.full_rate_times = [0, 1, 2];
  outside.recording.full_rate = [
    { id: 'a.n.position', unit: 'm', values: [0, 1, 2] },
    { id: 'a.b.x', unit: 'm', values: [7, 7, 7] },
  ];
  outside.recording.full_rate_windows = [[0, 0.5]];
  close(sampleSystem(readSystemRecording(outside), 'a.b.x', 1), 1);
  // No windows, or an empty list: the whole run.
  for (const windows of [undefined, []]) {
    const whole = small() as unknown as typeof r;
    if (windows) whole.recording.full_rate_windows = windows;
    assert.deepEqual(readSystemRecording(whole).recording.full_rate_windows, [[0, 2]]);
  }
  const bad = small() as unknown as typeof r;
  bad.recording.full_rate_windows = [[1, 0]];
  assert.throws(
    () => readSystemRecording(bad),
    /full_rate_windows\[0\] is not a \[start, end\] pair/,
  );
});

test('parts are inline or by URL, never both', () => {
  const linked = small();
  linked.parts = [
    { name: 'slide', transfer_url: 'parts/slide.golf' },
    { name: 'arm', transfer: 'AA==' },
  ];
  assert.equal(readSystemRecording(linked).parts[0].transfer_url, 'parts/slide.golf');
  for (const part of [{ name: 'slide' }, { name: 'slide', transfer: 'AA==', transfer_url: 'x' }]) {
    const bad = small();
    bad.parts[0] = part;
    assert.throws(() => readSystemRecording(bad), /parts\[0\] needs exactly one of transfer/);
  }
});

/** Answers `fetch` from a table of URLs while `body` runs, recording what was asked. */
async function withFetch<T>(
  answers: Record<string, Uint8Array | string>,
  body: (asked: string[]) => Promise<T>,
): Promise<T> {
  const original = globalThis.fetch;
  const asked: string[] = [];
  globalThis.fetch = (async (input: string | URL) => {
    const url = String(input);
    asked.push(url);
    const answer = answers[url];
    if (answer === undefined) return new Response('missing', { status: 404 });
    return new Response(answer as BodyInit);
  }) as typeof fetch;
  try {
    return await body(asked);
  } finally {
    globalThis.fetch = original;
  }
}

/** A viewer stand-in that records what it loads; its models record their poses and removal. */
function fakeViewer() {
  const loaded: unknown[] = [];
  const removed: string[] = [];
  const overlays = new Map<string, unknown[] | null>();
  const viewer = {
    async load(source: unknown) {
      loaded.push(source);
      const name = `model-${loaded.length}`;
      return {
        name,
        style: () => {},
        remove: async () => {
          removed.push(name);
        },
      } as unknown as Model;
    },
    setOverlay(name: string, shapes: unknown[] | null) {
      overlays.set(name, shapes);
      return viewer;
    },
    themeName: () => 'light' as const,
  };
  return { viewer: viewer as unknown as Viewer, loaded, removed, overlays };
}

test('transfer_url parts are fetched relative to the recording, or given by a resolver', async () => {
  const transfer = golf.export_transfer(
    new golf.Group('').with_part(golf.Part.cuboid(4, 4, 4)),
    0.1,
    15,
  );
  const linked = small();
  linked.parts = [
    { name: 'slide', transfer_url: 'parts/slide.golf' },
    { name: 'arm', transfer_url: '../shared/arm.txt' },
  ];
  const base64 = btoa(String.fromCharCode(...transfer));
  const recordingText = JSON.stringify(linked);
  await withFetch(
    {
      'https://host.test/jobs/run.json.gz': gzipSync(recordingText),
      'https://host.test/jobs/parts/slide.golf': transfer,
      'https://host.test/shared/arm.txt': `${base64.slice(0, 40)}\n${base64.slice(40)}\n`,
    },
    async (asked) => {
      const { viewer, loaded } = fakeViewer();
      const playback = await loadSystemRecording(viewer, 'https://host.test/jobs/run.json.gz');
      assert.deepEqual(asked, [
        'https://host.test/jobs/run.json.gz',
        'https://host.test/jobs/parts/slide.golf',
        'https://host.test/shared/arm.txt',
      ]);
      // The transfer file itself, and the same bytes decoded from base64 text.
      assert.deepEqual(loaded, [transfer, transfer]);
      assert.equal(playback.recording.metadata.name, 'small');
      const fetched = await fetchSystemRecording('https://host.test/jobs/run.json.gz');
      assert.equal(fetched.url, 'https://host.test/jobs/run.json.gz');
    },
  );
  // A resolver gets each part and its URL resolved against `url`.
  const { viewer, loaded } = fakeViewer();
  const seen: [string, string | null][] = [];
  await loadSystemRecording(viewer, linked, {
    url: 'https://cdn.test/a/b.json',
    partSource: async (part, url) => {
      seen.push([part.name, url]);
      return new Uint8Array([seen.length]);
    },
  });
  assert.deepEqual(seen, [
    ['slide', 'https://cdn.test/a/parts/slide.golf'],
    ['arm', 'https://cdn.test/shared/arm.txt'],
  ]);
  assert.equal(loaded.length, 2);
});

test('scope views take series, limits and plain variables', () => {
  const r = small();
  r.views.scopes = [
    { title: 'plain', variables: ['a.b.x'], unit: null },
    {
      title: 'styled',
      series: [
        { variable: 'a.b.x', label: 'command', style: 'dashed', colour: 'teal' },
        { variable: 'a.n.position' },
      ],
      limits: [{ value: 3, label: 'max' }],
    },
  ];
  const [plain, styled] = readSystemRecording(r).views.scopes;
  assert.deepEqual(plain.series, [{ variable: 'a.b.x' }]);
  assert.deepEqual(plain.limits, []);
  assert.deepEqual(styled.variables, ['a.b.x', 'a.n.position']);
  assert.equal(styled.unit, null);
  assert.deepEqual(scopeSeries({ title: 'x', variables: ['v'] }), [{ variable: 'v' }]);
  const cases: [(r: TestRecording) => void, RegExp][] = [
    [
      (r) =>
        r.views.scopes.push({
          title: 'x',
          series: [{ variable: 'a.b.x', style: 'dotted' as 'dashed' }],
        }),
      /style is not solid or dashed/,
    ],
    [
      (r) => r.views.scopes.push({ title: 'x', variables: [], limits: [{ value: Number.NaN }] }),
      /limits\[0\] needs a finite value/,
    ],
    [(r) => r.views.scopes.push({ title: 'x' }), /list of variables or series/],
    [
      (r) => r.views.traces.push({ part: 'nothing', point_mm: [0, 0, 0] }),
      /traces\[0\]\.part names no part/,
    ],
    [
      (r) =>
        r.views.traces.push({
          part: 'arm',
          point_mm: [0, 0] as unknown as [number, number, number],
        }),
      /point_mm is not a point/,
    ],
    [
      (r) => r.views.exaggeration.push({ label: 'x', motions: [['arm', 1]], factor: 10, about: 0 }),
      /has no motion 1/,
    ],
    [
      (r) =>
        r.views.exaggeration.push({ label: 'x', motions: [['floor', 0]], factor: 10, about: 0 }),
      /names no body/,
    ],
    [
      (r) => r.views.exaggeration.push({ label: 'x', motions: [], factor: 0, about: 0 }),
      /factor is not a positive number/,
    ],
    [
      (r) => r.views.exaggeration.push({ label: 'x', motions: [], factor: 2, about: Number.NaN }),
      /about is not a finite number/,
    ],
  ];
  for (const [edit, message] of cases) {
    const value = small();
    value.views.traces = [];
    value.views.exaggeration = [];
    edit(value);
    assert.throws(() => readSystemRecording(value), message);
  }
});

test('units convert within their kind, % to 1 included, and the probe has one axis per kind', () => {
  close(unitFactor('%', '1'), 0.01);
  close(unitFactor('1', '%'), 100);
  close(unitFactor('kV', 'V'), 1000);
  close(unitFactor('µs', 'ms'), 1e-3);
  assert.equal(unitFactor('%', 'm'), null);
  assert.equal(unitKind('mm'), unitKind('m'));
  assert.notEqual(unitKind('mm'), unitKind('N'));
  assert.equal(unitKind('furlong'), 'unit:furlong');
  const units: Record<string, string> = { a: 'mm', b: 'N', c: 'm', d: '%', e: '1' };
  const rows = probeScopes(['a', 'b', 'c', 'd', 'e'], (v) => units[v]);
  assert.deepEqual(
    rows.map((row) => [row.title, row.variables, row.unit]),
    [
      ['Probe (mm)', ['a', 'c'], 'mm'],
      ['Probe (N)', ['b'], 'N'],
      ['Probe (%)', ['d', 'e'], '%'],
    ],
  );
  assert.deepEqual(
    probeScopes(['a', 'c'], (v) => units[v]),
    [{ title: 'Probe', variables: ['a', 'c'], unit: null }],
  );
});

test('the themes have the same colours, and components use only theme properties', () => {
  const light = Object.keys(SYSTEM_THEMES.light);
  assert.deepEqual(Object.keys(SYSTEM_THEMES.dark), light);
  // One definition per token, with light-dark(); the host's data-theme sets its color-scheme.
  for (const name of light) {
    const token = name as SystemToken;
    assert.ok(SYSTEM_STYLE.includes(`--${name}:var(--system-${name},var(--_${name}))`), name);
    assert.ok(
      SYSTEM_STYLE.includes(
        `--_${name}:light-dark(${SYSTEM_THEMES.light[token]}, ${SYSTEM_THEMES.dark[token]});`,
      ),
      name,
    );
    assert.equal(SYSTEM_STYLE.split(`--_${name}:`).length, 2, name);
  }
  assert.match(SYSTEM_STYLE, /:host \{ color-scheme:light;/);
  assert.match(SYSTEM_STYLE, /:host\(\[data-theme=dark\]\) \{ color-scheme:dark; \}/);
  // Colours are written only in system-theme.ts.
  for (const file of [
    'system.ts',
    'system-ui.ts',
    'system-scopes.ts',
    'system-diagram.ts',
    'system-panels.ts',
    'system-inspector.ts',
  ]) {
    const code = readFileSync(new URL(`../../src/api/${file}`, import.meta.url), 'utf8');
    assert.deepEqual(code.match(/#[0-9a-fA-F]{3,8}\b|rgba?\(\d/g), null, file);
  }
});

test('a trace follows a point fixed in a body, up to the playback time', () => {
  const r = readSystemRecording(small());
  const trace = { part: 'arm', point_mm: [20, 5, 1] as [number, number, number] };
  const path = systemTracePath(r, trace);
  // At least one recording interval apart (1 s here): t = 0, 1, 2.
  assert.deepEqual([...path.times], [0, 1, 2]);
  path.times.forEach((t, i) => {
    const pose = sampleSystemBodies(r, t).get('arm');
    assert.ok(pose);
    const [x, y, z, w] = pose.rotation_xyzw;
    // p' = R p + t for the unit quaternion (x, y, z, w).
    const [px, py, pz] = trace.point_mm;
    const rx = (1 - 2 * (y * y + z * z)) * px + 2 * (x * y - z * w) * py + 2 * (x * z + y * w) * pz;
    const ry = 2 * (x * y + z * w) * px + (1 - 2 * (x * x + z * z)) * py + 2 * (y * z - x * w) * pz;
    close(path.points[3 * i], rx + pose.position_mm[0]);
    close(path.points[3 * i + 1], ry + pose.position_mm[1]);
    close(path.points[3 * i + 2], pz + pose.position_mm[2]);
  });
  // Up to 1.5 s: the samples at 0 and 1, then the point halfway to the one at 2, and a dot there.
  const shapes = systemTraceShapes(path, 1.5);
  assert.equal(shapes.length, 2);
  const line = shapes[0] as { type: 'line'; points: number[][] };
  assert.equal(line.type, 'line');
  assert.equal(line.points.length, 3);
  const half = [3, 4, 5].map((k) => (path.points[k] + path.points[k + 3]) / 2);
  line.points[2].forEach((v, k) => {
    close(v, half[k]);
  });
  assert.deepEqual((shapes[1] as { position: number[] }).position, line.points[2]);
  // Before the start: only the dot.
  assert.deepEqual(
    systemTraceShapes(path, -1).map((s) => s.type),
    ['point'],
  );
  // A part with no body does not move.
  const still = small();
  still.bodies = [still.bodies[1]];
  const fixed = systemTracePath(readSystemRecording(still), trace);
  assert.deepEqual([...fixed.points.slice(0, 3)], [20, 5, 1]);
  assert.deepEqual([...fixed.points.slice(-3)], [20, 5, 1]);
});

test('exaggeration scales listed motions about their about value, not their offset', async () => {
  const input = small();
  // The offset places the slide 100 mm out; the value 0.001 m is the rest the entry scales about.
  input.bodies[1].motions[0].offset = -0.1;
  input.views.exaggeration = [
    { label: 'slide x', motions: [['slide', 0]], factor: 1000, about: 0.001 },
    // No about in the file: 0.
    {
      label: 'both',
      motions: [
        ['slide', 0],
        ['arm', 0],
      ],
      factor: 10,
    } as SystemExaggeration,
  ];
  const r = readSystemRecording(input);
  assert.equal(r.views.exaggeration[1].about, 0);
  const scales = systemMotionScales(r, [100, 2]);
  // slide x: 0.001 + (v − 0.001) · 100 = 100 v − 0.099; then both: 2 · that = 200 v − 0.198.
  const [slide] = scales.get('slide') ?? [];
  assert.equal(slide.factor, 200);
  close(slide.shift, -0.198, 1e-15);
  assert.deepEqual(scales.get('arm'), [{ factor: 2, shift: 0 }]);
  const slideX = (t: number, s?: Map<string, SystemMotionScale[]>) =>
    sampleSystemBodies(r, t, s).get('slide')?.position_mm[0] ?? Number.NaN;
  // t = 1: x = 0.002 m, 102 mm out. slide x at ×100 alone: 0.001 + 0.001 · 100 = 0.101 m, 201 mm.
  close(slideX(1), 102);
  close(slideX(1, systemMotionScales(r, [100, 1])), 201);
  // Both entries: 0.101 · 2 = 0.202 m, 302 mm.
  close(slideX(1, scales), 302);
  // t = 0.5: x = 0.001 m, the about value, so ×100 leaves the slide at 101 mm; ×2 about 0 doubles it.
  close(slideX(0.5, systemMotionScales(r, [100, 1])), 101);
  close(slideX(0.5, scales), 102);
  // The arm's angle doubles: a.b.x = 0.5 at 0.5 s, so 0.5·(π/2)·2.
  const q = sampleSystemBodies(r, 0.5, scales).get('arm')?.rotation_xyzw ?? [0, 0, 0, 1];
  close(2 * Math.atan2(q[2], q[3]), 0.5 * Math.PI);
  // The playback applies it to the models, the traces and its poses.
  const styles: Record<string, unknown>[] = [];
  const models = new Map(
    ['slide', 'arm'].map((name) => [
      name,
      {
        style: (s: Record<string, unknown>) => styles.push(s),
        remove: async () => {},
      } as unknown as Model,
    ]),
  );
  input.views.traces = [{ part: 'slide', point_mm: [0, 0, 0] }];
  const { viewer, overlays } = fakeViewer();
  const player = new SystemPlayback(readSystemRecording(input), models, { viewer });
  player.seek(1);
  close(player.poses.get('slide')?.position_mm[0] ?? Number.NaN, 102);
  // 0.001 + 0.001 · 50 = 0.051 m, 151 mm out.
  player.setExaggeration('slide x', 50);
  close(player.poses.get('slide')?.position_mm[0] ?? Number.NaN, 151);
  assert.deepEqual(
    player.exaggeration.map((e) => e.value),
    [50, 1],
  );
  const shapes = [...overlays.values()][0] as { type: string; position?: number[] }[];
  close(shapes.at(-1)?.position?.[0] ?? Number.NaN, 151);
  player.traces = false;
  assert.equal([...overlays.values()][0], null);
  assert.throws(() => player.setExaggeration('missing', 2), /no exaggeration entry/);
  await player.dispose();
  assert.equal(overlays.size, 1);
});

test('dispose removes only the models the playback loaded, without the kernel', async () => {
  // Models the caller gave: left alone, even when removing them would fail.
  const given = new Map(
    ['slide', 'arm'].map((name) => [
      name,
      {
        style: () => {},
        remove: async () => {
          throw new Error('needs the kernel');
        },
      } as unknown as Model,
    ]),
  );
  await new SystemPlayback(readSystemRecording(small()), given).dispose();
  // loadSystemRecording with one model given: removes only the one it loaded.
  const { viewer, removed } = fakeViewer();
  const playback = await loadSystemRecording(viewer, small(), {
    models: new Map([['slide', given.get('slide') as Model]]),
  });
  assert.equal(playback.models.get('slide'), given.get('slide'));
  await playback.dispose();
  assert.deepEqual(removed, ['model-1']);
  // A real viewer that never starts its kernel: loading transfer parts and disposing work.
  const { createViewer } = await import('../../src/api/viewer.ts');
  const { FakeRenderer } = await import('../../src/api/fake-renderer.ts');
  const { Session } = await import('../../src/api/session.ts');
  let kernels = 0;
  const session = new Session(async () => {
    kernels += 1;
    throw new Error('this page carries no kernel');
  }, 'worker');
  const real = createViewer(
    {} as HTMLElement,
    { kernel: 'worker', preloadKernel: false },
    { session, port: () => new FakeRenderer() },
  );
  try {
    const transfer = golf.export_transfer(
      new golf.Group('').with_part(golf.Part.cuboid(4, 4, 4)),
      0.1,
      15,
    );
    const base64 = btoa(String.fromCharCode(...transfer));
    const withParts = small();
    withParts.parts = withParts.parts.map((p) => ({ name: p.name, transfer: base64 }));
    const loaded = await loadSystemRecording(real, withParts);
    assert.equal(real.models.length, 2);
    loaded.seek(1);
    await loaded.dispose();
    assert.deepEqual(real.models, []);
    assert.equal(kernels, 0);
  } finally {
    real.dispose();
  }
});

test('colours resolve inside the component, follow its color-scheme and clear on theme changes', () => {
  // A stand-in for the browser: computed colours depend on the probe's colour scheme, which it
  // inherits from the host's data-theme, as :host([data-theme=dark]) { color-scheme:dark } does.
  type Node = { dataset: Record<string, string>; children: Probe[] };
  type Probe = { style: Record<string, string> & { cssText: string }; isConnected: boolean };
  const host: Node = { dataset: {}, children: [] };
  const computed = (css: string, scheme: string): string => {
    const both = /^light-dark\((.+), (.+)\)$/.exec(css);
    if (both) return computed(scheme === 'dark' ? both[2] : both[1], scheme);
    const vars: Record<string, string> = { 'var(--series-1)': 'light-dark(red, blue)' };
    if (vars[css]) return computed(vars[css], scheme);
    return { red: 'rgb(255, 0, 0)', blue: 'rgb(0, 0, 255)', green: 'rgb(0, 128, 0)' }[css] ?? '';
  };
  let reads = 0;
  const globals = globalThis as unknown as Record<string, unknown>;
  const saved = { document: globals.document, getComputedStyle: globals.getComputedStyle };
  globals.document = {
    createElement: () => {
      let colour = '';
      const style = {
        cssText: '',
        get color() {
          return colour;
        },
        // The browser drops text that is not a colour.
        set color(value: string) {
          colour = /^(light-dark\(|var\(|red|blue|green)/.test(value) ? value : '';
        },
      };
      return {
        style,
        isConnected: false,
        setAttribute() {},
      };
    },
  };
  globals.getComputedStyle = (probe: Probe) => {
    reads += 1;
    return { color: computed(probe.style.color, host.dataset.theme ?? 'light') };
  };
  try {
    const root = {
      append(probe: Probe) {
        probe.isConnected = true;
        host.children.push(probe);
      },
    };
    const colours = systemColours(root as unknown as ShadowRoot);
    host.dataset.theme = 'light';
    assert.equal(colours.resolve('light-dark(red, blue)'), 'rgb(255, 0, 0)');
    assert.equal(colours.resolve('var(--series-1)'), 'rgb(255, 0, 0)');
    assert.equal(colours.resolve('green'), 'rgb(0, 128, 0)');
    assert.equal(colours.resolve('not a colour; x', 'rgb(1, 2, 3)'), 'rgb(1, 2, 3)');
    assert.equal(host.children.length, 1);
    // Cached until cleared.
    const before = reads;
    host.dataset.theme = 'dark';
    assert.equal(colours.resolve('light-dark(red, blue)'), 'rgb(255, 0, 0)');
    assert.equal(reads, before);
    colours.clear();
    assert.equal(colours.resolve('light-dark(red, blue)'), 'rgb(0, 0, 255)');
    assert.equal(colours.resolve('var(--series-1)'), 'rgb(0, 0, 255)');
  } finally {
    globals.document = saved.document;
    globals.getComputedStyle = saved.getComputedStyle;
  }
  // followTheme sets data-theme and calls back when it changes, and on every new option, so
  // that setTheme also resolves the colours again.
  const element = {
    dataset: {} as Record<string, string>,
    parentElement: null,
    getRootNode: () => ({}),
  };
  let changes = 0;
  const follower = followTheme(element as unknown as HTMLElement, 'dark', () => {
    changes += 1;
  });
  assert.equal(element.dataset.theme, 'dark');
  assert.equal(changes, 1);
  follower.set('dark');
  assert.equal(changes, 2);
  follower.set('light');
  assert.equal(element.dataset.theme, 'light');
  assert.equal(changes, 3);
  follower.stop();
});

test('scope series colours are CSS colour text', () => {
  for (const colour of [
    '#c2410c',
    'light-dark(#c2410c, #f2914a)',
    'var(--series-2)',
    'oklch(70% 0.1 40)',
  ]) {
    const r = small();
    r.views.scopes = [{ title: 'x', series: [{ variable: 'a.b.x', colour }] }];
    assert.equal(readSystemRecording(r).views.scopes[0].series?.[0].colour, colour);
  }
  for (const colour of ['', '  ', 'red; background: url(x)', 'red}', 3]) {
    const r = small();
    r.views.scopes = [{ title: 'x', series: [{ variable: 'a.b.x', colour: colour as string }] }];
    assert.throws(() => readSystemRecording(r), /series\[0\]\.colour is not a CSS colour/);
  }
});

test('caller-owned models are used and never removed, also when shared between recordings', async () => {
  const { viewer, loaded, removed } = fakeViewer();
  // `sharedModels`: the first recording loads both parts into the caller's map; the second, and
  // one loading at the same time, reuse them. No dispose removes them.
  const shared = new Map<string, Model>();
  const [a, b] = await Promise.all([
    loadSystemRecording(viewer, small(), { sharedModels: shared }),
    loadSystemRecording(viewer, small(), { sharedModels: shared }),
  ]);
  assert.equal(loaded.length, 2);
  assert.deepEqual([...shared.keys()].sort(), ['arm', 'slide']);
  assert.equal(a.models.get('slide'), shared.get('slide'));
  assert.equal(b.models.get('slide'), shared.get('slide'));
  await a.dispose();
  const c = await loadSystemRecording(viewer, small(), { sharedModels: shared });
  assert.equal(loaded.length, 2);
  c.seek(1);
  await Promise.all([b.dispose(), c.dispose()]);
  assert.deepEqual(removed, []);
  // `models` the caller loaded: used for bodies, moved, never removed or loaded again.
  const styles: unknown[] = [];
  const own = new Map(
    ['slide', 'arm'].map((name) => [
      name,
      {
        name,
        style: (style: unknown) => styles.push(style),
        remove: async () => {
          throw new Error(`${name} belongs to the caller`);
        },
      } as unknown as Model,
    ]),
  );
  const d = await loadSystemRecording(viewer, small(), { models: own });
  d.seek(0.5);
  assert.ok(styles.length > 0);
  await d.dispose();
  assert.equal(loaded.length, 2);
  assert.deepEqual(removed, []);
  // A failed load leaves the shared models in place.
  const broken = small();
  broken.parts.push({ name: 'extra', transfer: 'AA==' });
  const failing = await loadSystemRecording(viewer, broken, {
    sharedModels: shared,
    partSource: (part) => {
      if (part.name === 'extra') throw new Error('no extra');
      return 'unused';
    },
  }).catch((error: Error) => error);
  assert.ok(failing instanceof Error);
  assert.deepEqual([...shared.keys()].sort(), ['arm', 'slide']);
  assert.deepEqual(removed, []);
});

/**
 * A recording the size of the router's rapids job (54 s at 10 ms, 77 variables), as parsed JSON
 * with plain arrays.
 */
function large(variables = 77, intervals = 5427): TestRecording {
  const r = small();
  const step = 0.01;
  r.recording.interval = step;
  r.recording.timestep = step / 10;
  r.recording.end_time = intervals * step;
  r.recording.full_rate_times = [];
  r.recording.full_rate = [];
  r.bodies = [];
  r.recording.series = Array.from({ length: variables }, (_, v) => {
    const column = (f: (i: number) => number) => Array.from({ length: intervals }, (_, i) => f(i));
    const value = (t: number) => Math.sin(t * (1 + v / 10)) * (v + 1);
    return {
      id: `v${v}`,
      unit: 'm',
      segments: [
        {
          start: 0,
          last: column((i) => value((i + 1) * step)),
          min: column((i) => Math.min(value(i * step), value((i + 1) * step)) - 0.01),
          min_step: column(() => 5),
          max: column((i) => Math.max(value(i * step), value((i + 1) * step)) + 0.01),
          max_step: column(() => 4),
        },
      ],
    };
  });
  r.metadata.variables.push(
    ...r.recording.series.map((s) => ({
      id: s.id,
      kind: 'signal',
      unit: 'm',
      owner: 'signal_graph',
      component: 'd',
      readers: [],
    })),
  );
  return r;
}

test('a playback of a recording the size of the router rapids job keeps its columns as typed arrays', () => {
  const input = large();
  const playback = new SystemPlayback(input, new Map());
  // The first sample of each variable builds its search arrays.
  for (const series of input.recording.series) playback.value(series.id);
  playback.seek(30);
  // 0.42 M intervals, 2.1 M numbers. Per-interval objects, or a structuredClone of the parsed
  // arrays, made this size take 0.35-1.8 s in the router; Float64Array columns take about 55 ms.
  // The layout is checked, not the time, so a busy runner cannot fail the test.
  for (const series of playback.recording.recording.series) {
    assert.equal(series.segments.length, 1);
    for (const field of SYSTEM_SEGMENT_FIELDS) {
      const column = series.segments[0][field];
      assert.ok(column instanceof Float64Array, `${series.id}.${field} is not a Float64Array`);
      assert.equal(column.length, 5427);
    }
  }
  close(playback.value('v3'), Math.sin(30 * 1.3) * 4, 0.05);
});

test('compact recordings preserve samples and plot envelopes at every zoom', () => {
  const source = small();
  const block = (column: SystemColumnList) => ({ blocks: [Array.from(column)] });
  const input: SystemRecordingInput = {
    ...source,
    version: 2,
    recording: {
      ...source.recording,
      full_rate_times: { blocks: [{ exponent: -2, first: 0, deltas: [50, 50, 50, 50] }] },
      full_rate: [
        {
          ...source.recording.full_rate[0],
          values: { blocks: [{ exponent: -3, first: 0, deltas: [1, 1, 1, 1] }] },
        },
      ],
      series: source.recording.series.map((series) => ({
        ...series,
        segments: series.segments.map((segment) => ({
          ...segment,
          min: block(segment.min),
          max: block(segment.max),
          last: block(segment.last),
        })),
      })),
    },
  };
  const plain = readSystemRecording(source);
  const compact = readSystemRecording(input);
  assert.deepEqual(compact.recording, plain.recording);
  for (const t of [0, 0.001, 0.25, 0.501, 0.999, 1]) {
    for (const variable of recordedSystemVariables(plain)) {
      assert.equal(sampleSystem(compact, variable, t), sampleSystem(plain, variable, t));
      for (const span of [0.001, 0.1, 1, 10]) {
        assert.deepEqual(
          traceSystem(compact, variable, t, t + span, 30),
          traceSystem(plain, variable, t, t + span, 30),
        );
      }
    }
  }
});

test('playback duration uses the run end even with sparse or absent recording windows', () => {
  for (const times of [[], [4, 5], Array.from({ length: 100001 }, (_, i) => i / 10000)]) {
    const source = small();
    source.recording.end_time = 10;
    source.recording.series = [];
    source.recording.events = [];
    source.recording.full_rate_times = Float64Array.from(times);
    source.recording.full_rate[0].values = Float64Array.from(times);
    source.recording.full_rate_windows = times.length === 2 ? [[4, 5]] : [];
    source.bodies = [];
    const playback = new SystemPlayback(source, new Map());
    assert.equal(playback.startTime, 0);
    assert.equal(playback.endTime, 10);
    playback.seek(10);
    assert.equal(playback.currentTime, 10);
  }
});

test('a coarse interval cannot widen a scope inside an exact full-rate span', () => {
  const r = small() as unknown as {
    recording: {
      series: { id: string; unit: string; segments: unknown[] }[];
      full_rate: unknown[];
      full_rate_times: number[];
      full_rate_windows: number[][];
      timestep: number;
      interval: number;
      end_time: number;
    };
  };
  r.recording.timestep = 0.25;
  r.recording.interval = 1;
  r.recording.end_time = 1;
  r.recording.series = [
    {
      id: 'a.b.x',
      unit: 'm',
      segments: [
        {
          start: 0,
          min: [0, 0],
          max: [100, 0],
          last: [0, 0],
          min_step: [0, 0],
          max_step: [2, 0],
        },
      ],
    },
  ];
  r.recording.full_rate_times = [0, 0.25, 0.5, 0.75, 1];
  r.recording.full_rate = [
    { id: 'a.b.x', unit: 'm', values: [0, 0, 100, 0, 0] },
    { id: 'a.n.position', unit: 'm', values: [0, 0, 0, 0, 0] },
  ];
  r.recording.full_rate_windows = [[0, 1]];
  const read = readSystemRecording(r);
  const beforeSpike = traceSystem(read, 'a.b.x', 0, 0.1, 1);
  const spike = traceSystem(read, 'a.b.x', 0.4, 0.6, 1);
  assert.ok(beforeSpike && spike);
  assert.deepEqual([...beforeSpike.max], [0]);
  assert.deepEqual([...spike.max], [100]);

  // A window that ends before the spike still leaves the coarse extrema available outside it.
  r.recording.full_rate_windows = [[0, 0.25]];
  const mixed = readSystemRecording(r);
  const mixedBeforeSpike = traceSystem(mixed, 'a.b.x', 0, 0.1, 1);
  const mixedSpike = traceSystem(mixed, 'a.b.x', 0.4, 0.6, 1);
  assert.ok(mixedBeforeSpike && mixedSpike);
  assert.deepEqual([...mixedBeforeSpike.max], [0]);
  assert.deepEqual([...mixedSpike.max], [100]);
});

test('scope conversion understands compound model units and rejects incompatible axes', () => {
  close(scopeUnitFactor('accel', 'm/s²', 'mm/s^2'), 1000);
  close(scopeUnitFactor('force', 'kg·m·s⁻²', 'N'), 1);
  close(scopeUnitFactor('flow', 'm³/s', 'mm^3/s'), 1e9, 1e-6);
  close(scopeUnitFactor('resistance', 'ohm', 'Ω'), 1);
  close(scopeUnitFactor('capacitance', 'μF', 'F'), 1e-6);
  assert.throws(() => scopeUnitFactor('accel', 'm/s²', 'N'), /cannot convert/);
  assert.throws(() => scopeUnitFactor('accel', 'm/s²', 'unknown'), /cannot convert/);
});

test('rounded grid endpoints stay in their full-rate window for sampling and traces', () => {
  const r = small() as unknown as {
    recording: {
      series: unknown[];
      full_rate: unknown[];
      full_rate_times: number[];
      full_rate_windows: number[][];
      timestep: number;
      interval: number;
      end_time: number;
    };
  };
  // Native output from recording t² with dt=0.1 and window [0.1, 0.3].
  const times = [0.1, 0.2, 3 * 0.1];
  r.recording.timestep = 0.1;
  r.recording.interval = 1;
  r.recording.end_time = 1;
  r.recording.series = [
    {
      id: 'a.b.x',
      unit: 's²',
      segments: [
        {
          start: 0,
          min: [0, 1],
          max: [0.81, 1],
          last: [0.81, 1],
          min_step: [0, 0],
          max_step: [9, 0],
        },
      ],
    },
  ];
  r.recording.full_rate_times = times;
  r.recording.full_rate = [
    { id: 'a.b.x', unit: 's²', values: times.map((t) => t * t) },
    { id: 'a.n.position', unit: 'm', values: times },
  ];
  r.recording.full_rate_windows = [[0.1, 0.3]];
  const read = readSystemRecording(r);
  close(sampleSystem(read, 'a.b.x', 0.3), 0.09);
  const trace = traceSystem(read, 'a.b.x', 0.24, 0.26, 1);
  assert.ok(trace);
  close(trace.max[0], 0.07);
  close(trace.min[0], 0.06);
  // Times outside the recorder's snap still do not contribute.
  r.recording.full_rate_times = [...times, 0.3 + 2e-7];
  r.recording.full_rate = [
    { id: 'a.b.x', unit: 's²', values: [...times.map((t) => t * t), 100] },
    { id: 'a.n.position', unit: 'm', values: [...times, 0.3 + 2e-7] },
  ];
  const outside = traceSystem(readSystemRecording(r), 'a.b.x', 0.24, 0.26, 1);
  assert.ok(outside);
  close(outside.max[0], 0.07);
});

test('probe axes keep named angular, cyclic and mechanical quantities distinct', () => {
  const units = ['rpm', 'rad/s', 'Hz', 'kHz', 'rad', 'deg', '1', '%', 'N*m', 'mN·m', 'J', 'kJ'];
  const rows = probeScopes(units, (unit) => unit);
  assert.deepEqual(
    rows.map((row) => row.variables),
    [
      ['rpm', 'rad/s'],
      ['Hz', 'kHz'],
      ['rad', 'deg'],
      ['1', '%'],
      ['N*m', 'mN·m'],
      ['J', 'kJ'],
    ],
  );
  close(unitFactor('rpm', 'rad/s'), (2 * Math.PI) / 60);
  close(unitFactor('deg', 'rad'), Math.PI / 180);
  close(unitFactor('N m', 'mN·m'), 1000);
  close(unitFactor('N*m', 'Nm'), 1);
  close(unitFactor('J', 'Wh'), 1 / 3600);
  assert.equal(unitFactor('rpm', 'Hz'), null);
  assert.equal(unitFactor('rad', '1'), null);
  assert.equal(unitFactor('N*m', 'J'), null);
});

test('scope conversion accepts explicit signed model exponents', () => {
  close(unitFactor('m/s^+2', 'mm/s²'), 1000);
  close(unitFactor('m/s^(+2)', 'mm/s²'), 1000);
  close(unitFactor('m*s^(-2)', 'mm/s²'), 1000);
});
