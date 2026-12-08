// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { invalid } from '../core/errors.ts';
import type { Model } from './model.ts';
import { loadPartModels, PlaybackClock, rotationDegrees } from './playback.ts';
import type { Viewer } from './viewer.ts';

type Triple = [number, number, number];
type Quaternion = [number, number, number, number];
export type SimulationPose = { name: string; position_mm: Triple; rotation_xyzw: Quaternion };
export type SimulationJoint = {
  name: string;
  kind: 'revolute' | 'prismatic';
  position: number;
  anchor_mm?: Triple;
  axis?: Triple;
  target?: number | null;
  max_effort?: number | null;
  response_hz?: number | null;
  damping_ratio?: number | null;
  motor_effort?: number | null;
};
export type SimulationJointDefinition = {
  name: string;
  parent: string;
  child: string;
  kind: 'revolute' | 'prismatic';
  limits: [number, number];
};
export type SimulationFrame = {
  time_seconds: number;
  parts: SimulationPose[];
  joints: SimulationJoint[];
};
export type SimulationEvent = { time_seconds: number; parts: string[]; message: string };
export type SimulationRecording = {
  version: 1;
  kind: 'motion' | 'assembly';
  parts: { name: string; transfer: string; body?: 'fixed' | 'dynamic'; mass_kg?: number | null }[];
  joints?: SimulationJointDefinition[];
  settings?: { gravity_mm_s2: Triple; timestep_seconds: number };
  frames: SimulationFrame[];
  events: SimulationEvent[];
};

/** Validates and copies a recording before loading geometry or changing the viewer. */
export function readSimulation(input: unknown): SimulationRecording {
  const fail = () => {
    throw invalid('simulation', 'needs a valid version 1 simulation recording');
  };
  if (!input || typeof input !== 'object') return fail();
  const value = input as SimulationRecording;
  if (
    value.version !== 1 ||
    !['motion', 'assembly'].includes(value.kind) ||
    !Array.isArray(value.parts) ||
    !Array.isArray(value.frames) ||
    !value.frames.length ||
    !Array.isArray(value.events)
  )
    return fail();
  const names = new Set<string>();
  for (const part of value.parts) {
    if (
      !part ||
      typeof part.name !== 'string' ||
      names.has(part.name) ||
      typeof part.transfer !== 'string' ||
      !part.transfer.length
    )
      return fail();
    if (part.body !== undefined && !['fixed', 'dynamic'].includes(part.body)) return fail();
    if (part.mass_kg != null && (!Number.isFinite(part.mass_kg) || part.mass_kg <= 0))
      return fail();
    names.add(part.name);
  }
  let previous = -Infinity;
  const vector = (v: unknown, size: number): v is number[] =>
    Array.isArray(v) && v.length === size && v.every(Number.isFinite);
  const definitions = new Map<string, SimulationJointDefinition>();
  if (value.joints !== undefined) {
    if (!Array.isArray(value.joints)) return fail();
    for (const joint of value.joints) {
      if (
        !joint ||
        typeof joint.name !== 'string' ||
        definitions.has(joint.name) ||
        !names.has(joint.parent) ||
        !names.has(joint.child) ||
        joint.parent === joint.child ||
        !['revolute', 'prismatic'].includes(joint.kind) ||
        !vector(joint.limits, 2) ||
        joint.limits[0] >= joint.limits[1]
      )
        return fail();
      definitions.set(joint.name, joint);
    }
  }
  if (
    value.settings !== undefined &&
    (!value.settings ||
      !vector(value.settings.gravity_mm_s2, 3) ||
      !Number.isFinite(value.settings.timestep_seconds) ||
      value.settings.timestep_seconds <= 0)
  )
    return fail();
  let jointKinds: Map<string, string> | undefined;
  for (const frame of value.frames) {
    if (
      !frame ||
      !Number.isFinite(frame.time_seconds) ||
      frame.time_seconds < 0 ||
      frame.time_seconds < previous ||
      !Array.isArray(frame.parts) ||
      frame.parts.length !== names.size ||
      !Array.isArray(frame.joints)
    )
      return fail();
    previous = frame.time_seconds;
    const seen = new Set<string>();
    for (const pose of frame.parts) {
      if (
        !pose ||
        !names.has(pose.name) ||
        seen.has(pose.name) ||
        !vector(pose.position_mm, 3) ||
        !vector(pose.rotation_xyzw, 4) ||
        Math.abs(Math.hypot(...pose.rotation_xyzw) - 1) > 1e-6
      )
        return fail();
      seen.add(pose.name);
    }
    const joints = new Set<string>();
    for (const joint of frame.joints) {
      if (
        !joint ||
        typeof joint.name !== 'string' ||
        joints.has(joint.name) ||
        !['revolute', 'prismatic'].includes(joint.kind) ||
        !Number.isFinite(joint.position)
      )
        return fail();
      if (
        value.joints &&
        (!definitions.has(joint.name) || definitions.get(joint.name)?.kind !== joint.kind)
      )
        return fail();
      if (joint.anchor_mm !== undefined && !vector(joint.anchor_mm, 3)) return fail();
      if (
        joint.axis !== undefined &&
        (!vector(joint.axis, 3) || Math.abs(Math.hypot(...joint.axis) - 1) > 1e-6)
      )
        return fail();
      for (const field of [
        'target',
        'max_effort',
        'response_hz',
        'damping_ratio',
        'motor_effort',
      ] as const) {
        const number = joint[field];
        if (
          number != null &&
          (!Number.isFinite(number) ||
            (field !== 'target' && field !== 'motor_effort' && number < 0))
        )
          return fail();
      }
      joints.add(joint.name);
    }
    if (
      jointKinds &&
      (frame.joints.length !== jointKinds.size ||
        frame.joints.some((joint) => jointKinds?.get(joint.name) !== joint.kind))
    )
      return fail();
    jointKinds ??= new Map(frame.joints.map((joint) => [joint.name, joint.kind]));
  }
  for (const event of value.events) {
    if (
      !event ||
      !Number.isFinite(event.time_seconds) ||
      event.time_seconds < value.frames[0].time_seconds ||
      event.time_seconds > previous ||
      typeof event.message !== 'string' ||
      !Array.isArray(event.parts) ||
      event.parts.some((name) => !names.has(name))
    )
      return fail();
  }
  return structuredClone(value);
}

function slerp(a: Quaternion, b: Quaternion, t: number): Quaternion {
  let dot = a.reduce((sum, x, i) => sum + x * b[i], 0);
  const sign = dot < 0 ? -1 : 1;
  dot = Math.min(1, Math.abs(dot));
  const angle = Math.acos(dot);
  const linear = dot > 0.9995;
  const left = linear ? 1 - t : Math.sin((1 - t) * angle) / Math.sin(angle);
  const right = linear ? t : Math.sin(t * angle) / Math.sin(angle);
  const q = a.map((x, i) => left * x + right * sign * b[i]) as Quaternion;
  const length = Math.hypot(...q);
  return q.map((x) => x / length) as Quaternion;
}

/** Interpolates translation and quaternion rotation; joint readings stay at the preceding recorded frame. */
export function sampleSimulation(recording: SimulationRecording, seconds: number): SimulationFrame {
  if (!Number.isFinite(seconds)) throw invalid('simulation.seek', 'needs finite seconds');
  const frames = recording.frames;
  let low = 0;
  let high = frames.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    if (frames[mid].time_seconds <= seconds) low = mid + 1;
    else high = mid;
  }
  const a = frames[Math.max(0, low - 1)];
  const b = frames[Math.min(frames.length - 1, low)];
  const span = b.time_seconds - a.time_seconds;
  const t = span > 0 ? Math.max(0, Math.min(1, (seconds - a.time_seconds) / span)) : 0;
  const next = new Map(b.parts.map((pose) => [pose.name, pose]));
  return {
    time_seconds: Math.max(
      frames[0].time_seconds,
      Math.min(frames[frames.length - 1].time_seconds, seconds),
    ),
    parts: a.parts.map((pose) => {
      const end = next.get(pose.name);
      if (!end) throw invalid('simulation', 'missing a recorded part pose');
      return {
        name: pose.name,
        position_mm: pose.position_mm.map((x, i) => x + (end.position_mm[i] - x) * t) as Triple,
        rotation_xyzw: slerp(pose.rotation_xyzw, end.rotation_xyzw, t),
      };
    }),
    joints: structuredClone(a.joints),
  };
}

export class SimulationPlayback extends PlaybackClock {
  private readonly recording: SimulationRecording;
  readonly models: ReadonlyMap<string, Model>;

  constructor(recording: SimulationRecording, models: ReadonlyMap<string, Model>) {
    const copy = readSimulation(recording);
    super(
      'simulation',
      copy.frames[0].time_seconds,
      copy.frames[copy.frames.length - 1].time_seconds,
    );
    this.recording = copy;
    this.models = new Map(models);
    if (copy.parts.some((part) => !models.has(part.name))) {
      throw invalid('simulation', 'missing a model for a recorded part');
    }
    this.seek(this.startTime);
  }

  /** A detached copy of the recording, including optional physics metadata. */
  get data(): SimulationRecording {
    return structuredClone(this.recording);
  }

  get frame(): SimulationFrame {
    return sampleSimulation(this.recording, this.currentTime);
  }
  get events(): SimulationEvent[] {
    return structuredClone(this.recording.events);
  }

  protected apply(seconds: number): number {
    const frame = sampleSimulation(this.recording, seconds);
    for (const pose of frame.parts) {
      const model = this.models.get(pose.name);
      if (!model) throw invalid('simulation', 'missing a model for a recorded part');
      model.style({
        position: pose.position_mm,
        rotation: rotationDegrees(pose.rotation_xyzw),
        duration: 0,
      });
    }
    return frame.time_seconds;
  }

  async dispose(): Promise<void> {
    if (!this.stop()) return;
    await Promise.all([...this.models.values()].map((model) => model.remove()));
  }
}

/** Loads the recording's unplaced CAD geometry. Dispose the returned playback before disposing the viewer. */
export async function loadSimulation(viewer: Viewer, input: unknown): Promise<SimulationPlayback> {
  const recording = readSimulation(input);
  const models = await loadPartModels(viewer, recording.parts);
  try {
    return new SimulationPlayback(recording, models);
  } catch (error) {
    await Promise.all([...models.values()].map((model) => model.remove()));
    throw error;
  }
}
