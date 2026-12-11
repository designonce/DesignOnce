// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { ModeName } from './actions.ts';
import type {
  BindingCommand,
  BindingContext,
  BindingOverrides,
  BindingSpec,
  Device,
  InputBinding,
  Modifier,
  Phase,
} from './binding-types.ts';
import { invalid } from './errors.ts';
import type { Modifiers, PointerInput } from './input.ts';
import { VIEW_NAMES } from './views.ts';

export type BindingSample = {
  device: Device | PointerInput['device'];
  phase: Phase;
  buttons: number;
  pointerCount: number;
  modifiers: Modifiers;
  context: BindingContext;
  platform: 'macos' | 'other';
  key?: string;
  keyState?: 'down' | 'up';
  repeat: boolean;
};

const modifiers = ['shift', 'ctrl', 'alt', 'meta'] as const;
const contexts = ['canvas', 'selection', 'boxSelection', 'reference', 'measure'];
const phases = ['press', 'drag', 'tap', 'release', 'wheel', 'key', 'hover'];
const devices = ['mouse', 'pen', 'touch', 'keyboard', 'wheel'];
const mouseSlots = { LEFT: 1, MIDDLE: 4, RIGHT: 2, LEFT_MIDDLE: 5, RIGHT_MIDDLE: 6 } as const;
const dragActions = ['orbit', 'orbitConstrained', 'pan', 'roll', 'zoomDrag'];
const modes = ['chain', 'snap', 'axis', 'plane', 'xraySelect', 'inclusiveSelect'];
const noArgs = [
  'pick',
  'hoverFace',
  'placeReference',
  'measureFace',
  'copySelection',
  'fit',
  'home',
  'toggleSpin',
  'stopMotion',
  'clearMeasure',
  'cancel',
];
const keyActions = [
  'turn',
  'panStep',
  'zoomStep',
  'fit',
  'home',
  'setView',
  'rollView',
  'setGroup',
  'setMode',
  'toggleTool',
  'toggleSpin',
  'stopMotion',
  'clearMeasure',
  'cancel',
  'copySelection',
];
const tapActions = [
  'pick',
  'selectFace',
  'placeReference',
  'measureFace',
  'copySelection',
  'fit',
  'home',
  'toggleSpin',
  'stopMotion',
  'setMode',
];
const dragCommands = [...dragActions, 'selectBox'];
const allowedFields: Record<string, readonly string[]> = {
  selectFace: ['mode'],
  selectBox: ['mode'],
  zoom: ['scale'],
  turn: ['yaw', 'pitch'],
  panStep: ['x', 'y'],
  zoomStep: ['delta'],
  setView: ['view'],
  rollView: ['degrees'],
  setGroup: ['group'],
  setMode: ['mode', 'activation'],
  toggleTool: ['tool'],
};

function checkCommand(
  command: unknown,
  phase: Phase,
  path: string,
): asserts command is BindingCommand {
  if (!command || typeof command !== 'object' || Array.isArray(command))
    throw invalid(path, 'expected a command');
  const value = command as Record<string, unknown>;
  const action = value.action;
  if (
    typeof action !== 'string' ||
    !(
      Object.hasOwn(allowedFields, action) ||
      noArgs.includes(action) ||
      dragActions.includes(action)
    )
  )
    throw invalid(path, 'unknown action');
  const fields = Object.hasOwn(allowedFields, action) ? (allowedFields[action] ?? []) : [];
  if (Object.keys(value).some((key) => key !== 'action' && !fields.includes(key)))
    throw invalid(path, 'unknown command field');
  if (
    dragCommands.includes(action)
      ? phase !== 'drag'
      : action === 'zoom'
        ? phase !== 'wheel'
        : action === 'hoverFace'
          ? phase !== 'hover'
          : action === 'setMode'
            ? !['key', 'press', 'release', 'tap'].includes(phase)
            : phase === 'key'
              ? !keyActions.includes(action)
              : phase === 'tap'
                ? !tapActions.includes(action)
                : true
  )
    throw invalid(path, `action ${action} cannot use ${phase}`);
  const number = (field: string) => {
    if (typeof value[field] !== 'number' || !Number.isFinite(value[field]))
      throw invalid(path, `expected finite ${field}`);
  };
  if (action === 'zoom' && value.scale !== undefined) number('scale');
  if (action === 'zoom' && value.scale !== undefined && (value.scale as number) <= 0)
    throw invalid(path, 'scale must be positive');
  for (const field of action === 'turn'
    ? ['yaw', 'pitch']
    : action === 'panStep'
      ? ['x', 'y']
      : action === 'zoomStep'
        ? ['delta']
        : action === 'rollView'
          ? ['degrees']
          : [])
    number(field);
  const choices: Record<string, readonly string[]> = {
    selectFace: ['replaceGroup', 'add', 'toggle'],
    selectBox: ['replaceGroup', 'add'],
    setView: VIEW_NAMES,
    setGroup: ['orange', 'green', 'blue'],
    setMode: modes,
    toggleTool: ['reference', 'measure'],
  };
  const field =
    action === 'setView'
      ? 'view'
      : action === 'setGroup'
        ? 'group'
        : action === 'setMode'
          ? 'mode'
          : action === 'toggleTool'
            ? 'tool'
            : 'mode';
  if (
    choices[action] &&
    (value[field] !== undefined || !['selectFace', 'selectBox'].includes(action)) &&
    !choices[action].includes(value[field] as string)
  )
    throw invalid(path, `invalid ${field}`);
  if (action === 'setMode' && !['hold', 'toggle'].includes(value.activation as string))
    throw invalid(path, 'invalid activation');
  if (action === 'setMode' && value.activation === 'hold' && phase === 'tap')
    throw invalid(path, 'holds cannot start on a tap');
}

function checkBinding(entry: InputBinding, path: string): void {
  if (!entry || typeof entry !== 'object' || Array.isArray(entry))
    throw invalid(path, 'expected a binding');
  for (const key of Object.keys(entry))
    if (
      ![
        'id',
        'device',
        'phase',
        'modifiers',
        'context',
        'priority',
        'keyState',
        'repeat',
        'command',
        'buttons',
        'key',
        'platform',
      ].includes(key)
    )
      throw invalid(`${path}.${key}`, 'unknown binding field');
  if (typeof entry.id !== 'string' || !entry.id)
    throw invalid(`${path}.id`, 'expected a nonempty ID');
  if ((entry as { device: string }).device === 'touch')
    throw invalid(`${path}.device`, 'touch bindings are not supported');
  if (!devices.includes(entry.device)) throw invalid(`${path}.device`, 'unknown device');
  if (!phases.includes(entry.phase)) throw invalid(`${path}.phase`, 'unknown phase');
  if (entry.context !== undefined && !contexts.includes(entry.context))
    throw invalid(`${path}.context`, 'unknown context');
  if (entry.platform !== undefined && !['all', 'macos', 'other'].includes(entry.platform))
    throw invalid(`${path}.platform`, 'unknown platform');
  if (
    entry.priority !== undefined &&
    (typeof entry.priority !== 'number' || !Number.isFinite(entry.priority))
  )
    throw invalid(`${path}.priority`, 'expected a finite priority');
  if (entry.modifiers !== undefined) {
    if (!entry.modifiers || typeof entry.modifiers !== 'object' || Array.isArray(entry.modifiers))
      throw invalid(`${path}.modifiers`, 'expected modifiers');
    for (const [key, value] of Object.entries(entry.modifiers))
      if (
        !modifiers.includes(key as Modifier) ||
        ![true, false, 'ignore'].includes(value as boolean | string)
      )
        throw invalid(`${path}.modifiers.${key}`, 'invalid modifier');
  }
  const pointer = ['mouse', 'pen'].includes(entry.device);
  if (
    (pointer && entry.phase === 'key') ||
    (entry.device === 'keyboard' && entry.phase !== 'key') ||
    (entry.device === 'wheel' && entry.phase !== 'wheel') ||
    (entry.phase === 'wheel' && entry.device !== 'wheel')
  )
    throw invalid(`${path}.phase`, 'phase does not match device');
  if (
    entry.buttons !== undefined &&
    (!['mouse', 'pen'].includes(entry.device) || ![1, 2, 4, 5, 6].includes(entry.buttons))
  )
    throw invalid(`${path}.buttons`, 'invalid button mask');
  if (
    entry.device === 'keyboard'
      ? typeof entry.key !== 'string' || !entry.key
      : entry.key !== undefined
  )
    throw invalid(`${path}.key`, 'invalid key');
  if (
    entry.keyState !== undefined &&
    (entry.phase !== 'key' || !['down', 'up'].includes(entry.keyState))
  )
    throw invalid(`${path}.keyState`, 'invalid key state');
  if (entry.repeat !== undefined && (entry.phase !== 'key' || typeof entry.repeat !== 'boolean'))
    throw invalid(`${path}.repeat`, 'invalid repeat');
  if (entry.repeat === true && !['turn', 'panStep', 'zoomStep'].includes(entry.command?.action))
    throw invalid(`${path}.repeat`, 'action cannot repeat');
  if (
    entry.command?.action === 'setMode' &&
    entry.command.activation === 'hold' &&
    entry.keyState === 'up'
  )
    throw invalid(`${path}.keyState`, 'holds use key state snapshots');
  checkCommand(entry.command, entry.phase, `${path}.command`);
  if (
    entry.command.action === 'selectBox' &&
    (entry.context ?? 'canvas') !== 'selection' &&
    entry.context !== 'boxSelection'
  )
    throw invalid(`${path}.command`, 'selectBox requires a selection owner');
  if (
    entry.command.action === 'cancel' &&
    (entry.device !== 'keyboard' || entry.key !== 'Escape' || entry.keyState === 'up')
  )
    throw invalid(`${path}.command`, 'cancel requires Escape keydown');
  if (entry.command.action === 'setMode' && entry.command.activation === 'hold') {
    const modifier = ({ Shift: 'shift', Control: 'ctrl', Alt: 'alt', Meta: 'meta' } as const)[
      entry.key as 'Shift' | 'Control' | 'Alt' | 'Meta'
    ];
    if (
      entry.device !== 'keyboard' ||
      entry.phase !== 'key' ||
      !modifier ||
      entry.modifiers?.[modifier] !== true
    )
      throw invalid(`${path}.command`, 'hold requires its pressed modifier');
  }
}

function freeze(entry: InputBinding): InputBinding {
  const command = { ...entry.command };
  return Object.freeze({
    ...entry,
    modifiers: entry.modifiers && Object.freeze({ ...entry.modifiers }),
    command: Object.freeze(command),
  });
}

function overlap(a: InputBinding, b: InputBinding): boolean {
  if (a.device !== b.device) return false; // A pen-specific entry takes precedence over inherited mouse entries.
  if (
    a.phase !== b.phase ||
    (a.context ?? 'canvas') !== (b.context ?? 'canvas') ||
    (a.priority ?? 0) !== (b.priority ?? 0)
  )
    return false;
  if (
    (a.buttons !== undefined && b.buttons !== undefined && a.buttons !== b.buttons) ||
    (a.key !== undefined && b.key !== undefined && a.key !== b.key)
  )
    return false;
  if (
    (a.platform ?? 'all') !== 'all' &&
    (b.platform ?? 'all') !== 'all' &&
    a.platform !== b.platform
  )
    return false;
  if (a.phase === 'key' && (a.keyState ?? 'down') !== (b.keyState ?? 'down')) return false;
  for (const key of modifiers) {
    const left = a.modifiers?.[key] ?? false;
    const right = b.modifiers?.[key] ?? false;
    if (left !== 'ignore' && right !== 'ignore' && left !== right) return false;
  }
  return true;
}

/** Apply slot replacements and ID overrides as one validated, detached result. */
export function compileBindings(
  base: readonly InputBinding[],
  overrides: BindingOverrides,
): readonly InputBinding[] {
  if (!overrides || typeof overrides !== 'object' || Array.isArray(overrides))
    throw invalid('bindings', 'expected overrides');
  for (const key of Object.keys(overrides))
    if (!['mouseButtons', 'keys', 'wheel', 'entries'].includes(key))
      throw invalid(`bindings.${key}`, 'unknown override');
  const entries = new Map<string, InputBinding>();
  const put = (entry: InputBinding, path: string) => {
    checkBinding(entry, path);
    if (entries.has(entry.id)) throw invalid(`${path}.id`, 'duplicate ID');
    entries.set(entry.id, entry);
  };
  base.forEach((entry, index) => {
    put(entry, `bindings.base[${index}]`);
  });
  const slotMap = (field: 'mouseButtons' | 'keys', values: object | undefined) => {
    if (values === undefined) return;
    if (!values || typeof values !== 'object' || Array.isArray(values))
      throw invalid(`bindings.${field}`, 'expected a map');
    for (const [slot, specs] of Object.entries(values)) {
      const path = `bindings.${field}.${slot}`;
      if (field !== 'keys' && !(slot in mouseSlots)) throw invalid(path, 'unknown slot');
      if (field === 'keys' && !slot) throw invalid(path, 'empty key');
      const prefix = field === 'mouseButtons' ? `mouse/${slot}/` : `key/${slot}/`;
      for (const [id, entry] of entries) {
        const belongs =
          field === 'mouseButtons'
            ? entry.device === 'mouse' &&
              entry.buttons === mouseSlots[slot as keyof typeof mouseSlots]
            : entry.device === 'keyboard' && entry.key === slot;
        if (belongs || id.startsWith(prefix)) entries.delete(id);
      }
      if (specs === null) continue;
      const list: readonly BindingSpec[] =
        typeof specs === 'string' && field !== 'keys' && dragActions.includes(specs)
          ? [
              {
                phase: 'drag',
                modifiers: { shift: 'ignore', ctrl: 'ignore', alt: 'ignore', meta: 'ignore' },
                context: 'canvas',
                command: { action: specs } as BindingCommand,
              },
            ]
          : (specs as readonly BindingSpec[]);
      if (!Array.isArray(list)) throw invalid(path, 'expected binding specs');
      list.forEach((spec, index) => {
        const at = `${path}[${index}]`;
        if (!spec || typeof spec !== 'object' || Array.isArray(spec))
          throw invalid(at, 'expected binding spec');
        for (const key of Object.keys(spec))
          if (
            ![
              'phase',
              'modifiers',
              'context',
              'priority',
              'keyState',
              'repeat',
              'command',
            ].includes(key)
          )
            throw invalid(`${at}.${key}`, 'unknown slot field');
        const entry: InputBinding = {
          ...spec,
          id: `${prefix}${index}`,
          device: field === 'mouseButtons' ? 'mouse' : 'keyboard',
          ...(field === 'mouseButtons'
            ? { buttons: mouseSlots[slot as keyof typeof mouseSlots] }
            : { key: slot }),
        };
        put(entry, at);
      });
    }
  };
  slotMap('mouseButtons', overrides.mouseButtons);
  slotMap('keys', overrides.keys);
  if (overrides.wheel !== undefined) {
    for (const [id, entry] of entries)
      if (entry.device === 'wheel' || id.startsWith('wheel/')) entries.delete(id);
    if (overrides.wheel !== null) {
      if (!Array.isArray(overrides.wheel)) throw invalid('bindings.wheel', 'expected specs');
      overrides.wheel.forEach((spec, index) => {
        put({ ...spec, id: `wheel/${index}`, device: 'wheel' }, `bindings.wheel[${index}]`);
      });
    }
  }
  if (overrides.entries !== undefined) {
    if (
      !overrides.entries ||
      typeof overrides.entries !== 'object' ||
      Array.isArray(overrides.entries)
    )
      throw invalid('bindings.entries', 'expected a map');
    for (const [id, entry] of Object.entries(overrides.entries)) {
      const path = `bindings.entries.${id}`;
      entries.delete(id);
      if (entry !== null) {
        if (entry?.id !== id) throw invalid(`${path}.id`, 'ID must match entry key');
        put(entry, path);
      }
    }
  }
  const result = [...entries.values()];
  for (const [i, left] of result.entries())
    for (const right of result.slice(i + 1))
      if (overlap(left, right))
        throw invalid(`bindings.${right.id}`, `overlaps ${left.id} at equal priority`);
  return Object.freeze(result.map(freeze));
}

function matchesModifiers(binding: InputBinding, values: Modifiers): boolean {
  return modifiers.every((key) => {
    const expected = binding.modifiers?.[key] ?? false;
    return expected === 'ignore' || expected === values[`${key}Key`];
  });
}

function eligible(binding: InputBinding, sample: BindingSample): boolean {
  return (
    (binding.device === sample.device || (binding.device === 'mouse' && sample.device === 'pen')) &&
    binding.phase === sample.phase &&
    (binding.context ?? 'canvas') === sample.context &&
    (binding.platform ?? 'all') !== (sample.platform === 'macos' ? 'other' : 'macos') &&
    (binding.buttons === undefined || binding.buttons === sample.buttons) &&
    (binding.key === undefined || binding.key === sample.key) &&
    (binding.phase !== 'key' || (binding.keyState ?? 'down') === (sample.keyState ?? 'down')) &&
    (!sample.repeat ||
      binding.repeat === true ||
      (binding.repeat === undefined &&
        ['turn', 'panStep', 'zoomStep'].includes(binding.command.action))) &&
    matchesModifiers(binding, sample.modifiers)
  );
}

/** Match only within the already eligible owner/context. */
export function matchBinding(
  bindings: readonly InputBinding[],
  sample: BindingSample,
): InputBinding | null {
  let best: InputBinding | null = null;
  for (const binding of bindings)
    if (
      eligible(binding, sample) &&
      (!best ||
        (sample.device === 'pen' && binding.device === 'pen' && best.device === 'mouse') ||
        (binding.device === best.device && (binding.priority ?? 0) > (best.priority ?? 0)))
    )
      best = binding;
  return best;
}

/** Derive active holds from a complete modifier snapshot, not keydown history. */
export function resolveHolds(
  bindings: readonly InputBinding[],
  values: Modifiers,
  context: BindingContext,
  platform: 'macos' | 'other',
): ReadonlySet<ModeName> {
  const active = new Set<ModeName>();
  for (const entry of bindings) {
    if (
      entry.command.action !== 'setMode' ||
      entry.command.activation !== 'hold' ||
      (entry.context ?? 'canvas') !== context ||
      (entry.platform ?? 'all') === (platform === 'macos' ? 'other' : 'macos')
    )
      continue;
    if (!matchesModifiers(entry, values)) continue;
    // A key-bound hold must be down even when its modifier pattern ignores other keys.
    const key = (
      { Shift: 'shiftKey', Control: 'ctrlKey', Alt: 'altKey', Meta: 'metaKey' } as const
    )[entry.key as 'Shift' | 'Control' | 'Alt' | 'Meta'];
    if (entry.device === 'keyboard' && key && !values[key]) continue;
    active.add(entry.command.mode);
  }
  // A frozen Set still permits add/delete/clear. Keep the mutable set private.
  const snapshot: ReadonlySet<ModeName> = Object.freeze({
    get size() {
      return active.size;
    },
    has: (mode: ModeName) => active.has(mode),
    entries: () => active.entries(),
    keys: () => active.keys(),
    values: () => active.values(),
    [Symbol.iterator]: () => active[Symbol.iterator](),
    forEach(
      callback: (value: ModeName, key: ModeName, set: ReadonlySet<ModeName>) => void,
      thisArg?: unknown,
    ) {
      active.forEach((value) => {
        callback.call(thisArg, value, value, snapshot);
      });
    },
    [Symbol.toStringTag]: 'Set',
  });
  return snapshot;
}
