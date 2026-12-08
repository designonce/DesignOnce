// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { Model } from '../../src/api/model.ts';
import {
  readSimulation,
  SimulationPlayback,
  type SimulationRecording,
  sampleSimulation,
} from '../../src/api/simulation.ts';

function recording(): SimulationRecording {
  return {
    version: 1,
    kind: 'motion',
    parts: [{ name: 'arm', transfer: 'AA==' }],
    frames: [
      {
        time_seconds: 2,
        parts: [{ name: 'arm', position_mm: [10, 0, 0], rotation_xyzw: [0, 0, 0, 1] }],
        joints: [],
      },
      {
        time_seconds: 4,
        parts: [{ name: 'arm', position_mm: [30, 0, 0], rotation_xyzw: [0, 0, -1, 0] }],
        joints: [],
      },
    ],
    events: [{ time_seconds: 4, parts: ['arm'], message: 'Blocked' }],
  };
}

test('recordings interpolate millimetres and rotations, clamp time, and preserve source values', () => {
  const input = recording();
  const copy = readSimulation(input);
  input.frames[0].parts[0].position_mm[0] = 999;
  const middle = sampleSimulation(copy, 3);
  assert.deepEqual(middle.parts[0].position_mm, [20, 0, 0]);
  const rounding = 1e-14;
  assert.ok(Math.abs(middle.parts[0].rotation_xyzw[2] + Math.SQRT1_2) < rounding);
  assert.ok(Math.abs(middle.parts[0].rotation_xyzw[3] - Math.SQRT1_2) < rounding);
  assert.equal(sampleSimulation(copy, -1).time_seconds, 2);
  assert.equal(sampleSimulation(copy, 10).time_seconds, 4);
  assert.throws(() => sampleSimulation(copy, NaN));
  copy.frames[1].parts[0].rotation_xyzw = [0, 0, 0, -1];
  assert.deepEqual(sampleSimulation(copy, 3).parts[0].rotation_xyzw, [0, 0, 0, 1]);
});

test('invalid versions, times, names, quaternions and events fail before loading', () => {
  for (const edit of [
    (r: SimulationRecording) => {
      r.version = 2 as 1;
    },
    (r: SimulationRecording) => {
      r.frames[1].time_seconds = 1;
    },
    (r: SimulationRecording) => {
      r.frames[1].parts[0].name = 'missing';
    },
    (r: SimulationRecording) => {
      r.frames[1].parts[0].rotation_xyzw = [0, 0, 0, 0];
    },
    (r: SimulationRecording) => {
      r.events[0].time_seconds = 5;
    },
  ]) {
    const value = recording();
    edit(value);
    assert.throws(() => readSimulation(value));
  }
});

test('playback seeks, stops its clock on pause, and removes its models on disposal', async (t) => {
  let now = 0;
  t.mock.method(performance, 'now', () => now);
  const styles: Record<string, unknown>[] = [];
  let removed = false;
  const model = {
    style: (s: Record<string, unknown>) => styles.push(s),
    remove: async () => {
      removed = true;
    },
  } as unknown as Model;
  const player = new SimulationPlayback(readSimulation(recording()), new Map([['arm', model]]));
  player.seek(3);
  assert.deepEqual(styles.at(-1)?.position, [20, 0, 0]);
  const rounding = 1e-12;
  assert.ok(Math.abs((styles.at(-1)?.rotation as number[])[2] + 90) < rounding);
  const originalRequest = globalThis.requestAnimationFrame;
  const originalCancel = globalThis.cancelAnimationFrame;
  let callback: FrameRequestCallback | undefined;
  let cancelled: number | undefined;
  globalThis.requestAnimationFrame = (fn) => {
    callback = fn;
    return 7;
  };
  globalThis.cancelAnimationFrame = (id) => {
    cancelled = id;
  };
  try {
    player.play(2);
    assert.equal(player.playing, true);
    assert.ok(callback);
    now = 1000;
    callback(now);
    assert.equal(player.currentTime, 4);
    assert.equal(player.playing, false);
    assert.equal(cancelled, 7);
    player.play();
    assert.equal(player.currentTime, 2);
    player.pause();
    assert.equal(player.playing, false);
    await player.dispose();
    assert.equal(removed, true);
    assert.throws(() => player.play());
    assert.throws(() => player.seek(3));
  } finally {
    globalThis.requestAnimationFrame = originalRequest;
    globalThis.cancelAnimationFrame = originalCancel;
  }
});

test('an immediate assembly obstruction at duplicate times shows the final state', () => {
  const value = recording();
  value.kind = 'assembly';
  value.frames[1].time_seconds = 2;
  value.events[0].time_seconds = 2;
  assert.deepEqual(sampleSimulation(readSimulation(value), 2).parts[0].position_mm, [30, 0, 0]);
});

test('joint telemetry survives sampling without interpolation or shared mutable arrays', () => {
  const input = recording();
  input.parts.push({ name: 'base', transfer: 'AA==', body: 'fixed' });
  for (const frame of input.frames)
    frame.parts.push({ name: 'base', position_mm: [0, 0, 0], rotation_xyzw: [0, 0, 0, 1] });
  input.joints = [
    { name: 'hinge', parent: 'base', child: 'arm', kind: 'revolute', limits: [-90, 90] },
  ];
  input.settings = { gravity_mm_s2: [0, 0, -9810], timestep_seconds: 1 / 240 };
  input.frames[0].joints = [
    {
      name: 'hinge',
      kind: 'revolute',
      position: 0,
      target: 30,
      anchor_mm: [1, 2, 3],
      axis: [0, 0, 1],

      motor_effort: null,
    },
  ];
  input.frames[1].joints = [
    { name: 'hinge', kind: 'revolute', position: 30, target: 30, motor_effort: 9.81 },
  ];
  const copy = readSimulation(input);
  const sample = sampleSimulation(copy, 3);
  assert.equal(sample.joints[0].motor_effort, null);
  assert.equal(sample.joints[0].target, 30);
  assert.ok(sample.joints[0].anchor_mm);
  sample.joints[0].anchor_mm[0] = 99;
  assert.equal(copy.frames[0].joints[0].anchor_mm?.[0], 1);
  assert.equal(sampleSimulation(copy, 4).joints[0].motor_effort, 9.81);
  for (const edit of [
    (r: SimulationRecording) => {
      r.frames[1].joints[0].motor_effort = NaN;
    },
    (r: SimulationRecording) => {
      r.frames[1].joints[0].max_effort = -1;
    },
    (r: SimulationRecording) => {
      assert.ok(r.joints);
      r.joints[0].child = 'missing';
    },
    (r: SimulationRecording) => {
      r.frames[1].joints[0].axis = [2, 0, 0];
    },
    (r: SimulationRecording) => {
      assert.ok(r.settings);
      r.settings.timestep_seconds = 0;
    },
  ]) {
    const invalid = structuredClone(copy);
    edit(invalid);
    assert.throws(() => readSimulation(invalid));
  }
});

test('load gizmos use colored cones and a continuous near-zero length curve', async () => {
  const { simulationGizmoShapes } = await import('../../src/api/simulation-gizmos.ts');
  const frame = recording().frames[0];
  frame.joints = [
    {
      name: 'slide',
      kind: 'prismatic',
      position: 0,
      anchor_mm: [10, 20, 30],
      axis: [0, 1, 0],
      motor_effort: 0,
    },
  ];
  const options = {
    joints: false,
    forceFullScaleN: 10,
    torqueFullScaleNm: 10,
    maxLoadLengthMm: 40,
  };
  const roundingMm = 1e-10;
  const pointsOf = (shapes: ReturnType<typeof simulationGizmoShapes>) =>
    shapes.flatMap((shape) =>
      shape.type === 'line' || shape.type === 'polygon' ? shape.points : [],
    );
  for (const [effort, length] of [
    [0.005, 0.2],
    [0.01, 0.4],
    [0.1, 10],
    [5.05, 25],
    [10, 40],
    [20, 40],
  ]) {
    frame.joints[0].motor_effort = effort;
    const shapes = simulationGizmoShapes(frame, options);
    const actual = Math.max(...pointsOf(shapes).map((point) => point[1])) - 20;
    assert.ok(Math.abs(actual - length) < roundingMm);
    assert.ok(shapes.every((shape) => shape.style.color === '#f59b55' && shape.type !== 'label'));
  }
  for (const boundary of [0.01, 0.1]) {
    const lengths = [-1e-10, 1e-10].map((offset) => {
      frame.joints[0].motor_effort = boundary + offset;
      return (
        Math.max(...pointsOf(simulationGizmoShapes(frame, options)).map((point) => point[1])) - 20
      );
    });
    assert.ok(Math.abs(lengths[0] - lengths[1]) < 1e-6);
  }
  frame.joints[0].motor_effort = -5.05;
  const force = simulationGizmoShapes(frame, options);
  assert.ok(Math.abs(Math.min(...pointsOf(force).map((point) => point[1])) + 5) < roundingMm);
  const coneTips = (shapes: ReturnType<typeof simulationGizmoShapes>) =>
    new Set(
      shapes.flatMap((shape) =>
        shape.type === 'polygon' && shape.points.length === 3
          ? [JSON.stringify(shape.points[0])]
          : [],
      ),
    );
  assert.equal(coneTips(force).size, 1);
  assert.ok(
    force.some((shape) => shape.type === 'polygon' && shape.points.length > 3),
    'force cone has a closed base',
  );
  frame.joints[0].kind = 'revolute';
  const torque = simulationGizmoShapes(frame, options);
  assert.equal(coneTips(torque).size, 3);
  const curved = torque.find((shape) => shape.type === 'line' && shape.points.length > 2);
  assert.ok(curved?.type === 'line');
  assert.ok(curved.points.every((point) => point[1] === 20));
  frame.joints[0].motor_effort = 5.05;
  const reversed = simulationGizmoShapes(frame, options).find(
    (shape) => shape.type === 'line' && shape.points.length > 2,
  );
  assert.ok(reversed?.type === 'line');
  assert.notDeepEqual(curved.points[1], reversed.points[1]);
  assert.ok(torque.every((shape) => shape.style.color === '#5a9bff' && shape.type !== 'label'));
  assert.ok(Math.abs(Math.min(...pointsOf(torque).map((point) => point[1])) + 5) < roundingMm);
  frame.joints[0].motor_effort = null;
  assert.deepEqual(simulationGizmoShapes(frame, options), []);
  frame.joints[0].motor_effort = 0;
  assert.deepEqual(simulationGizmoShapes(frame, options), []);
  assert.throws(() => simulationGizmoShapes(frame, { forceFullScaleN: 0 }));
  assert.throws(() => simulationGizmoShapes(frame, { maxLoadLengthMm: -1 }));
});
