// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { CameraPolicy } from './actions.ts';
import type {
  BindingCommand,
  BindingContext,
  InputBinding,
  ModifierMatch,
} from './binding-types.ts';
import { compileBindings } from './bindings.ts';

/** Drag smoothing is chosen by action in Controls; the policy keeps wheel and binding overrides. */
export function cameraPolicy(): CameraPolicy {
  return {
    orbitGain: 0.003,
    wheelGain: 1,
    smoothing: 'configured',
    stopEasingOnPress: true,
  };
}

const any: ModifierMatch = { shift: 'ignore', ctrl: 'ignore', alt: 'ignore', meta: 'ignore' };
const keys = (values: ModifierMatch = {}): ModifierMatch => ({ ...any, ...values });

function defaults(): readonly InputBinding[] {
  const entries: InputBinding[] = [];
  const add = (id: string, entry: Omit<InputBinding, 'id'>) =>
    entries.push({ id: `default/${id}`, ...entry });
  const mouse = (mask: number, action: 'roll' | 'orbit' | 'pan', modifiers: ModifierMatch = {}) =>
    add(`mouse/${mask}/${entries.length}`, {
      device: 'mouse',
      phase: 'drag',
      buttons: mask,
      modifiers: keys(modifiers),
      command: { action },
    });
  mouse(2, 'roll', { shift: true });
  mouse(2, 'orbit', { shift: false });
  mouse(4, 'pan');
  add('wheel', { device: 'wheel', phase: 'wheel', modifiers: any, command: { action: 'zoom' } });
  const key = (
    name: string,
    command: BindingCommand,
    modifiers: ModifierMatch = {},
    context: BindingContext = 'canvas',
    repeat?: boolean,
    platform?: 'macos' | 'other',
  ) =>
    add(`key/${name}/${context}/${entries.length}`, {
      device: 'keyboard',
      phase: 'key',
      key: name,
      context,
      modifiers: keys(modifiers),
      command,
      ...(repeat === undefined ? {} : { repeat }),
      ...(platform ? { platform } : {}),
    });
  for (const [name, yaw, pitch, x, y] of [
    ['ArrowLeft', 1, 0, -0.1, 0],
    ['ArrowRight', -1, 0, 0.1, 0],
    ['ArrowUp', 0, 1, 0, -0.1],
    ['ArrowDown', 0, -1, 0, 0.1],
  ] as const) {
    key(
      name,
      { action: 'turn', yaw: (yaw * Math.PI) / 36, pitch: (pitch * Math.PI) / 36 },
      { shift: false },
      'canvas',
      true,
    );
    key(name, { action: 'panStep', x, y }, { shift: true }, 'canvas', true);
  }
  for (const name of ['+', '=']) key(name, { action: 'zoomStep', delta: -48 }, {}, 'canvas', true);
  key('-', { action: 'zoomStep', delta: 48 }, {}, 'canvas', true);
  for (const [name, view] of [
    ['1', 'front'],
    ['2', 'back'],
    ['3', 'right'],
    ['4', 'left'],
    ['5', 'top'],
    ['6', 'bottom'],
    ['i', 'iso'],
    ['I', 'iso'],
  ] as const)
    key(name, { action: 'setView', view }, {}, 'canvas', false);
  key('0', { action: 'fit' }, {}, 'canvas', false);
  for (const name of ['h', 'H']) key(name, { action: 'fit' }, { shift: true }, 'canvas', false);
  key(' ', { action: 'toggleSpin' }, {}, 'canvas', false);
  key('Escape', { action: 'stopMotion' }, {}, 'canvas', false);
  key('c', { action: 'copySelection' }, { ctrl: true, meta: false }, 'selection', false, 'other');
  key('c', { action: 'copySelection' }, { ctrl: false, meta: true }, 'selection', false, 'macos');
  for (const [name, mode, modifiers] of [
    ['Shift', 'chain', { shift: true, alt: false }],
    ['Alt', 'axis', { alt: true, shift: false }],
    ['Alt', 'plane', { alt: true, shift: true }],
    ['Control', 'snap', { ctrl: true }],
    ['Meta', 'snap', { meta: true, ctrl: false }],
  ] as const)
    key(name, { action: 'setMode', mode, activation: 'hold' }, modifiers, 'reference');
  key(
    'Alt',
    { action: 'setMode', mode: 'xraySelect', activation: 'hold' },
    { alt: true },
    'boxSelection',
  );
  key(
    'Control',
    { action: 'setMode', mode: 'inclusiveSelect', activation: 'hold' },
    { ctrl: true },
    'boxSelection',
  );
  key(
    'Meta',
    { action: 'setMode', mode: 'inclusiveSelect', activation: 'hold' },
    { meta: true, ctrl: false },
    'boxSelection',
    undefined,
    'macos',
  );
  add('selection/mouse/toggle', {
    device: 'mouse',
    phase: 'tap',
    buttons: 1,
    context: 'selection',
    modifiers: keys({ shift: true }),
    command: { action: 'selectFace', mode: 'toggle' },
  });
  add('selection/mouse/replace', {
    device: 'mouse',
    phase: 'tap',
    buttons: 1,
    context: 'selection',
    modifiers: keys({ shift: false }),
    command: { action: 'selectFace', mode: 'replaceGroup' },
  });
  add('canvas/mouse/pick', {
    device: 'mouse',
    phase: 'tap',
    buttons: 1,
    modifiers: any,
    command: { action: 'pick' },
  });
  for (const shift of [false, true])
    add(`selection/box/${shift}`, {
      device: 'mouse',
      phase: 'drag',
      buttons: 1,
      context: 'selection',
      modifiers: keys({ shift }),
      command: { action: 'selectBox', mode: shift ? 'add' : 'replaceGroup' },
    });
  add('selection/hover', {
    device: 'mouse',
    phase: 'hover',
    context: 'selection',
    modifiers: any,
    command: { action: 'hoverFace' },
  });
  key('Escape', { action: 'cancel' }, {}, 'selection', false);
  key('Escape', { action: 'cancel' }, {}, 'boxSelection', false);
  key('Escape', { action: 'cancel' }, {}, 'reference', false);
  key('Escape', { action: 'clearMeasure' }, {}, 'measure', false);
  for (const [context, action] of [
    ['reference', 'placeReference'],
    ['measure', 'measureFace'],
  ] as const)
    add(`${context}/tap`, {
      device: 'mouse',
      phase: 'tap',
      buttons: 1,
      context,
      modifiers: any,
      command: { action },
    });
  return entries;
}

/** The former select bindings are the only built-in bindings. */
export const defaultBindings: readonly InputBinding[] = compileBindings(defaults(), {});
