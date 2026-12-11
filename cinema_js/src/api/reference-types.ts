// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Vec3, Vec3Input } from '../core/vec3.ts';
import type { GroupColour } from './groups.ts';
import type { Model } from './model.ts';

export type ReferenceKind = 'point' | 'line' | 'axis' | 'plane';
export type ReferenceFace = { path: string; id: string };
export interface ReferenceFields {
  point: { at: Vec3Input; on?: ReferenceFace; snap?: 'edge' | 'vertex' };
  line: { from: string; to: string };
  axis: { anchor: Vec3Input; direction: Vec3Input; on?: ReferenceFace };
  plane: { origin: Vec3Input; normal: Vec3Input; on?: ReferenceFace };
}
export type ReferenceOptions = {
  [K in ReferenceKind]: {
    kind: K;
    model: Model | string;
    group?: GroupColour;
  } & ReferenceFields[K];
}[ReferenceKind];
export type ReferencePatch<K extends ReferenceKind> = Partial<ReferenceFields[K]> & {
  group?: GroupColour;
};
export interface ReferenceVectors {
  point: { at: Vec3; on?: ReferenceFace; snap?: 'edge' | 'vertex' };
  line: { from: string; to: string };
  axis: { anchor: Vec3; direction: Vec3; on?: ReferenceFace };
  plane: { origin: Vec3; normal: Vec3; on?: ReferenceFace };
}
export type ReferenceData<K extends ReferenceKind> = Readonly<
  {
    kind: K;
    name: string;
    model: string;
    group: GroupColour;
  } & ReferenceVectors[K]
>;
export interface Reference<K extends ReferenceKind> {
  readonly kind: K;
  readonly name: string;
  readonly model: Model;
  readonly removed: boolean;
  readonly options: ReferenceData<K>;
  set(options: ReferencePatch<K>): this;
  remove(): void;
}
export type AnyReference = { [K in ReferenceKind]: Reference<K> }[ReferenceKind];
