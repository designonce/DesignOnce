// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { InputBinding } from '../../src/core/binding-types.ts';
import {
  type BindingSample,
  compileBindings,
  matchBinding,
  resolveHolds,
} from '../../src/core/bindings.ts';
import { checkOptions, defaultOptions } from '../../src/core/options.ts';

const none = { shiftKey: false, ctrlKey: false, altKey: false, metaKey: false };
const sample: BindingSample = {
  device: 'mouse',
  phase: 'drag',
  buttons: 4,
  pointerCount: 1,
  modifiers: none,
  context: 'canvas',
  platform: 'other',
  repeat: false,
};
const drag = (
  id: string,
  buttons: number,
  modifiers?: InputBinding['modifiers'],
  priority?: number,
): InputBinding => ({
  id,
  device: 'mouse',
  phase: 'drag',
  buttons,
  modifiers,
  priority,
  command: { action: 'pan' },
});

test('scheme options and touch bindings are refused while mouse overrides work', () => {
  assert.throws(
    () => checkOptions({ scheme: 'select' }, defaultOptions, true),
    /scheme: camera schemes are no longer supported/,
  );
  assert.throws(() => compileBindings([], { touches: { ONE: null } } as never), /touches/);
  assert.throws(
    () =>
      compileBindings([], {
        entries: {
          tap: { id: 'tap', device: 'touch' as never, phase: 'tap', command: { action: 'pick' } },
        },
      }),
    /touch/,
  );
  assert.equal(compileBindings([], { mouseButtons: { MIDDLE: 'pan' } })[0]?.command.action, 'pan');
});

test('compiler rejects commands that have no owner in their phase', () => {
  assert.throws(
    () => compileBindings([], { keys: { g: [{ phase: 'key', command: { action: 'cancel' } }] } }),
    { code: 'InvalidValue', path: 'bindings.keys.g[0].command' },
  );
  for (const phase of ['tap', 'release'] as const)
    assert.throws(
      () =>
        compileBindings([], {
          mouseButtons: { LEFT: [{ phase, command: { action: 'clearMeasure' } }] },
        }),
      { code: 'InvalidValue', path: 'bindings.mouseButtons.LEFT[0].command' },
    );
  assert.throws(
    () =>
      compileBindings([], {
        mouseButtons: {
          LEFT: [{ phase: 'drag', context: 'canvas', command: { action: 'selectBox' } }],
        },
      }),
    { code: 'InvalidValue', path: 'bindings.mouseButtons.LEFT[0].command' },
  );
});

test('omitted modifiers match exactly; ignored modifiers match either value', () => {
  assert.equal(matchBinding([drag('plain', 4)], sample)?.id, 'plain');
  assert.equal(
    matchBinding([drag('plain', 4)], { ...sample, modifiers: { ...none, altKey: true } }),
    null,
  );
  assert.equal(
    matchBinding([drag('any', 4, { alt: 'ignore' })], {
      ...sample,
      modifiers: { ...none, altKey: true },
    })?.id,
    'any',
  );
});

test('button chords use exact masks', () => {
  const bindings = [4, 5, 6].map((n) => drag(String(n), n));
  for (const n of [4, 5, 6])
    assert.equal(matchBinding(bindings, { ...sample, buttons: n })?.id, String(n));
  assert.equal(matchBinding(bindings, { ...sample, buttons: 7 }), null);
});

test('overlapping equal priority bindings are rejected', () => {
  assert.throws(
    () =>
      compileBindings(
        [drag('exact', 4, { alt: false }), drag('ignored', 4, { alt: 'ignore' })],
        {},
      ),
    { code: 'InvalidValue' },
  );
});

test('higher priority wins within one eligible context', () => {
  const bindings = compileBindings(
    [drag('low', 4, undefined, 0), drag('high', 4, undefined, 2)],
    {},
  );
  assert.equal(matchBinding(bindings, sample)?.id, 'high');
  assert.equal(matchBinding(bindings, { ...sample, context: 'measure' }), null);
});

test('slot replacement is atomic and keeps unrelated entries', () => {
  const base = [drag('mouse/MIDDLE/0', 4), drag('scheme/right', 2)];
  const compiled = compileBindings(base, { mouseButtons: { MIDDLE: 'orbit' } });
  assert.equal(matchBinding(compiled, sample)?.command.action, 'orbit');
  assert.ok(compiled.some((entry) => entry.id === 'scheme/right'));
  assert.throws(
    () =>
      compileBindings(compiled, {
        mouseButtons: { MIDDLE: [{ phase: 'drag', command: { action: 'pick' } }] },
      }),
    { code: 'InvalidValue', path: 'bindings.mouseButtons.MIDDLE[0].command' },
  );
  assert.equal(matchBinding(compiled, sample)?.command.action, 'orbit');
  assert.ok(Object.isFrozen(compiled));
});

test('scheme slot replacements, entry removals and key repeat use one snapshot', () => {
  const base: InputBinding[] = [
    drag('scheme/middle', 4),
    { id: 'scheme/key', device: 'keyboard', phase: 'key', key: 'a', command: { action: 'fit' } },
  ];
  const compiled = compileBindings(base, {
    mouseButtons: { MIDDLE: 'pan' },
    keys: { a: null },
    entries: { 'scheme/middle': null },
  });
  assert.equal(matchBinding(compiled, sample)?.command.action, 'pan');
  assert.equal(
    compiled.some((entry) => entry.id.startsWith('scheme/')),
    false,
  );
  const keys = compileBindings([], {
    keys: {
      a: [{ phase: 'key', command: { action: 'fit' } }],
      ArrowUp: [{ phase: 'key', command: { action: 'turn', yaw: 1, pitch: 0 } }],
    },
  });
  const keySample: BindingSample = {
    ...sample,
    device: 'keyboard',
    phase: 'key',
    context: 'canvas',
    key: 'a',
    buttons: 0,
    pointerCount: 0,
    repeat: true,
  };
  assert.equal(matchBinding(keys, keySample), null);
  assert.equal(matchBinding(keys, { ...keySample, key: 'ArrowUp' })?.command.action, 'turn');
});

test('pen inherits mouse until an explicit pen entry overrides it', () => {
  const bindings = compileBindings(
    [drag('mouse', 4), { ...drag('custom/pen', 4), device: 'pen', command: { action: 'roll' } }],
    {},
  );
  assert.equal(matchBinding(bindings, { ...sample, device: 'pen' })?.command.action, 'roll');
});

test('holds must be representable by modifier snapshots across release and blur', () => {
  for (const entry of [
    {
      id: 'custom/x',
      device: 'keyboard',
      phase: 'key',
      key: 'x',
      context: 'reference',
      command: { action: 'setMode', mode: 'axis', activation: 'hold' },
    },
    {
      id: 'custom/button',
      device: 'mouse',
      phase: 'press',
      buttons: 1,
      context: 'reference',
      command: { action: 'setMode', mode: 'axis', activation: 'hold' },
    },
  ] as InputBinding[]) {
    assert.throws(() => compileBindings([], { entries: { [entry.id]: entry } }), {
      code: 'InvalidValue',
      path: `bindings.entries.${entry.id}.command`,
      message: /hold requires its pressed modifier/,
    });
  }
  const alt = compileBindings([], {
    entries: {
      'custom/alt': {
        id: 'custom/alt',
        device: 'keyboard',
        phase: 'key',
        key: 'Alt',
        modifiers: { alt: true },
        context: 'reference',
        command: { action: 'setMode', mode: 'axis', activation: 'hold' },
      },
    },
  });
  assert.deepEqual(
    [...resolveHolds(alt, { ...none, altKey: true }, 'reference', 'other')],
    ['axis'],
  );
  assert.deepEqual([...resolveHolds(alt, none, 'reference', 'other')], []); // release
  assert.deepEqual([...resolveHolds(alt, none, 'reference', 'other')], []); // blur
});

test('holds use exact omitted modifiers and explicit ignores for resolution and overlap', () => {
  const alt: InputBinding = {
    id: 'alt',
    device: 'keyboard',
    phase: 'key',
    key: 'Alt',
    context: 'reference',
    modifiers: { alt: true },
    command: { action: 'setMode', mode: 'axis', activation: 'hold' },
  };
  const shift = { ...none, altKey: true, shiftKey: true };
  assert.deepEqual([...resolveHolds([alt], shift, 'reference', 'other')], []);
  assert.equal(
    matchBinding([alt], {
      ...sample,
      device: 'keyboard',
      phase: 'key',
      key: 'Alt',
      buttons: 0,
      pointerCount: 0,
      context: 'reference',
      modifiers: shift,
    }),
    null,
  );
  const ignored = { ...alt, modifiers: { alt: true, shift: 'ignore' as const } };
  assert.deepEqual([...resolveHolds([ignored], shift, 'reference', 'other')], ['axis']);
  assert.throws(() => compileBindings([alt, ignored], {}), { code: 'InvalidValue' });
});

test('pen entries beat higher-priority inherited mouse bindings', () => {
  const bindings = compileBindings(
    [
      drag('mouse', 4, undefined, 10),
      { ...drag('pen', 4, undefined, 0), device: 'pen', command: { action: 'roll' } },
    ],
    {},
  );
  assert.equal(matchBinding(bindings, { ...sample, device: 'pen' })?.command.action, 'roll');
  assert.equal(matchBinding(bindings, sample)?.command.action, 'pan');
});

test('JSON invalid actions report the command path', () => {
  for (const action of ['constructor', 'toString']) {
    const entry = JSON.parse(
      JSON.stringify({
        id: 'custom/bad',
        device: 'keyboard',
        phase: 'key',
        key: 'x',
        command: { action, extra: 1 },
      }),
    ) as InputBinding;
    assert.throws(() => compileBindings([], { entries: { 'custom/bad': entry } }), {
      code: 'InvalidValue',
      path: 'bindings.entries.custom/bad.command',
    });
  }
});

test('hold snapshots cannot be mutated at runtime', () => {
  const snapshot = resolveHolds([], none, 'reference', 'other');
  assert.throws(() => (snapshot as Set<string>).add('plane'), TypeError);
  assert.deepEqual([...snapshot], []);
});

test('invalid phases and repeat toggles have exact paths', () => {
  assert.throws(
    () =>
      compileBindings([], {
        keys: {
          x: [
            {
              phase: 'key',
              repeat: true,
              command: { action: 'setMode', mode: 'axis', activation: 'toggle' },
            },
          ],
        },
      }),
    { code: 'InvalidValue', path: 'bindings.keys.x[0].repeat' },
  );
  assert.throws(
    () =>
      compileBindings([], {
        entries: {
          a: { id: 'a', device: 'mouse', buttons: 1, phase: 'tap', command: { action: 'orbit' } },
        },
      }),
    { code: 'InvalidValue', path: 'bindings.entries.a.command' },
  );
});
