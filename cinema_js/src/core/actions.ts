// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { GroupColour } from '../api/groups.ts';
import type { CameraState } from './camera.ts';
import type { Vec3Input } from './vec3.ts';
import type { ViewName } from './views.ts';

export type ModeName = 'chain' | 'snap' | 'xraySelect' | 'inclusiveSelect';
export type ToolName = 'reference' | 'measure';
export type Point2 = readonly [number, number];
export type Point3 = readonly [number, number, number];
export type GestureStep = 'begin' | 'update' | 'end' | 'cancel';
export type DragPayload = {
  step: GestureStep;
  ids: readonly number[];
  start: Point2;
  previous: Point2;
  at: Point2;
};
export type DragAction = 'orbit' | 'orbitConstrained' | 'pan' | 'roll' | 'zoomDrag';
export type SelectionMode = 'replaceGroup' | 'add' | 'toggle';
export type ReferenceModes = Readonly<{
  chain: boolean;
  snap: boolean;
  kind: 'point' | 'axis' | 'plane';
}>;
export type BoxModes = Readonly<{ xray: boolean; inclusive: boolean }>;
export type CameraPolicy = Readonly<{
  orbitGain: number;
  wheelGain: number;
  smoothing: 'configured' | 'immediate';
  stopEasingOnPress: boolean;
}>;
export type CameraPress = Readonly<{
  id: number;
  at: Point2;
  pressedAt: number;
  action: DragAction | null;
  policy: CameraPolicy;
}>;
export type CameraGesture = CameraPress & Readonly<{ pivot: Point3; cursorHit: Point3 | null }>;
export type CameraDragPayload = DragPayload & { gesture: CameraGesture };
export type ViewTransition = 'keyboard' | 'widget' | 'instant';

export interface ActionMap {
  orbit: CameraDragPayload;
  orbitConstrained: CameraDragPayload;
  pan: CameraDragPayload;
  roll: CameraDragPayload;
  zoomDrag: CameraDragPayload;
  zoom: { at: Point2; delta: number; policy: CameraPolicy };
  transformTouch: CameraDragPayload & {
    previousContacts: readonly [Point2, Point2];
    contacts: readonly [Point2, Point2];
    components: readonly ('pan' | 'zoom' | 'roll')[];
  };
  turn: { yaw: number; pitch: number };
  panStep: { x: number; y: number };
  zoomStep: { delta: number };
  fit: undefined;
  home: undefined;
  setView: { view: ViewName; transition: ViewTransition };
  moveCamera: { camera: CameraState; transition: ViewTransition };
  rollView: { degrees: number; transition: ViewTransition };
  toggleSpin: undefined;
  stopMotion: undefined;
  pick: { at: Point2 };
  hoverFace: { at: Point2 | null };
  selectFace: { at: Point2; mode: SelectionMode; group: GroupColour; rollingLimit?: number };
  selectBox: DragPayload & { mode: 'replaceGroup' | 'add'; group: GroupColour; modes: BoxModes };
  copySelection: undefined;
  placeReference: { at: Point2; modes: ReferenceModes; group: GroupColour };
  previewReference: { at: Point2 | null; modes: ReferenceModes; group: GroupColour };
  measureFace: { at: Point2 };
  clearMeasure: undefined;
  activateReference: { name: string | null };
  moveReference: { name: string; origin: Vec3Input; normal: Vec3Input };
  moveSection: { index: number; plane: readonly [number, number, number, number] };
  setGroup: { group: GroupColour };
  setMode: { mode: ModeName; on: boolean; source: 'held' | 'toggle' };
  setTool: { tool: ToolName; on: boolean };
  toggleTool: { tool: ToolName };
  removeReferences: { group: GroupColour; kind: 'point' | 'axis' | 'plane' };
  setTheme: { theme: 'light' | 'dark' };
  cancel: undefined;
}

export type Action = {
  [K in keyof ActionMap]: { type: K; payload: ActionMap[K] };
}[keyof ActionMap];
export type Dispatch = (action: Action) => boolean;
