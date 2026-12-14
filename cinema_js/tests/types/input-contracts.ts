// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { ModelOwnerToken, OwnerCommit } from '../../src/api/model-owner.ts';
import type {
  Action,
  ActionMap,
  CameraGesture,
  Dispatch,
  ModeName,
  SelectionMode,
  ViewTransition,
} from '../../src/core/actions.ts';
import type {
  BindingCommand,
  BindingOverrides,
  MouseButtons,
  ViewerBindings,
} from '../../src/core/binding-types.ts';
import type { InputEvent } from '../../src/core/input.ts';

type Assert<T extends true> = T;
type Equal<A, B> =
  (<T>() => T extends A ? 1 : 2) extends <T>() => T extends B ? 1 : 2 ? true : false;

type KeyDown = Extract<InputEvent, { type: 'keydown' }>;
type KeydownIsDistinct = Assert<Equal<KeyDown['type'], 'keydown'>>;
type AllActionsAreDiscriminated = Assert<
  Equal<Action, { [K in keyof ActionMap]: { type: K; payload: ActionMap[K] } }[keyof ActionMap]>
>;
type EveryPayloadIsAccessible = Assert<
  Equal<{ [K in Action['type']]: Extract<Action, { type: K }>['payload'] }, ActionMap>
>;
type AxisIsNotAMode = Assert<'axis' extends ModeName ? false : true>;
type SetModeRejectsAxis = Assert<
  { action: 'setMode'; mode: 'axis'; activation: 'hold' } extends BindingCommand ? false : true
>;
type ReferenceOwnerIsOpaque = Assert<Equal<ModelOwnerToken['session'], symbol>>;
type GeometryCommitHasRevision = Assert<Equal<OwnerCommit['revision'], number>>;
type GestureHasPivot = Assert<Equal<CameraGesture['pivot'], readonly [number, number, number]>>;
type SelectionCanToggle = Assert<'toggle' extends SelectionMode ? true : false>;
type TransitionCanBeWidget = Assert<'widget' extends ViewTransition ? true : false>;
type DispatchReturnsConsumption = Assert<Equal<ReturnType<Dispatch>, boolean>>;

// Type checks only: no code in this file is executed by the unit runner.
declare const bindings: ViewerBindings;
const middleOnly: Partial<MouseButtons> = { MIDDLE: 'pan' };
bindings.mouseButtons = middleOnly;
const allMouseButtons: MouseButtons = bindings.mouseButtons;
const override: BindingOverrides = { mouseButtons: middleOnly };
void [allMouseButtons, override];

const setSnap: Action = {
  type: 'setMode',
  payload: { mode: 'snap', on: true, source: 'held' },
};
void setSnap;
// @ts-expect-error an unknown command must not be accepted
const unknownCommand: BindingCommand = { action: 'fly' };
// @ts-expect-error setMode needs its activation
const incompleteCommand: BindingCommand = { action: 'setMode', mode: 'snap' };
// @ts-expect-error setView requires a view and a transition
const incompleteAction: Action = { type: 'setView', payload: { view: 'front' } };
// @ts-expect-error mode names cannot be used as action names
const wrongAction: Action = { type: 'axis', payload: undefined };
void [unknownCommand, incompleteCommand, incompleteAction, wrongAction];
export type ContractAssertions = [
  KeydownIsDistinct,
  AllActionsAreDiscriminated,
  EveryPayloadIsAccessible,
  AxisIsNotAMode,
  SetModeRejectsAxis,
  ReferenceOwnerIsOpaque,
  GeometryCommitHasRevision,
  GestureHasPivot,
  SelectionCanToggle,
  TransitionCanBeWidget,
  DispatchReturnsConsumption,
];
