// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { GroupColour } from '../api/groups.ts';
import type { DragAction, ModeName, SelectionMode, ToolName } from './actions.ts';
import type { ViewName } from './views.ts';

export type Device = 'mouse' | 'pen' | 'keyboard' | 'wheel';
export type Phase = 'press' | 'drag' | 'tap' | 'release' | 'wheel' | 'key' | 'hover';
export type Modifier = 'shift' | 'ctrl' | 'alt' | 'meta';
export type ModifierMatch = Readonly<Partial<Record<Modifier, boolean | 'ignore'>>>;
export type BindingContext = 'canvas' | 'selection' | 'boxSelection' | 'reference' | 'measure';

export type BindingCommand =
  | {
      action:
        | DragAction
        | 'pick'
        | 'hoverFace'
        | 'placeReference'
        | 'measureFace'
        | 'copySelection'
        | 'fit'
        | 'home'
        | 'toggleSpin'
        | 'stopMotion'
        | 'clearMeasure'
        | 'cancel';
    }
  | { action: 'selectFace'; mode?: SelectionMode }
  | { action: 'selectBox'; mode?: 'replaceGroup' | 'add' }
  | { action: 'zoom'; scale?: number }
  | { action: 'turn'; yaw: number; pitch: number }
  | { action: 'panStep'; x: number; y: number }
  | { action: 'zoomStep'; delta: number }
  | { action: 'setView'; view: ViewName }
  | { action: 'rollView'; degrees: number }
  | { action: 'setGroup'; group: GroupColour }
  | { action: 'setMode'; mode: ModeName; activation: 'hold' | 'toggle' }
  | { action: 'toggleTool'; tool: ToolName };

export interface BindingSpec {
  phase: Phase;
  modifiers?: ModifierMatch;
  context?: BindingContext;
  priority?: number;
  keyState?: 'down' | 'up';
  repeat?: boolean;
  command: BindingCommand;
}
export interface InputBinding extends BindingSpec {
  id: string;
  device: Device;
  buttons?: number;
  key?: string;
  platform?: 'all' | 'macos' | 'other';
}
export type MouseSlot = 'LEFT' | 'MIDDLE' | 'RIGHT' | 'LEFT_MIDDLE' | 'RIGHT_MIDDLE';
export type BindingSlot = DragAction | readonly BindingSpec[] | null;
export type MouseButtons = Record<MouseSlot, BindingSlot>;
export type Keys = Record<string, readonly BindingSpec[] | null>;
export interface BindingOverrides {
  mouseButtons?: Partial<MouseButtons>;
  keys?: Keys;
  wheel?: readonly BindingSpec[] | null;
  entries?: Readonly<Record<string, InputBinding | null>>;
}
export interface ViewerBindings {
  get mouseButtons(): MouseButtons;
  set mouseButtons(value: Partial<MouseButtons>);
  get keys(): Keys;
  set keys(value: Keys);
  readonly effectiveBindings: readonly Readonly<InputBinding>[];
  set(overrides: BindingOverrides): this;
  reset(): this;
  dispose(): void;
}
