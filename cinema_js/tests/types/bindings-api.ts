// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Viewer } from '../../src/api/viewer.ts';

export function configure(viewer: Viewer): void {
  viewer.bindings.mouseButtons = { MIDDLE: 'orbit' };
  viewer.bindings.mouseButtons.MIDDLE = 'pan';
  viewer.bindings.keys = { a: [{ phase: 'key', command: { action: 'fit' } }] };
  viewer.bindings.keys.a = null;
  viewer.bindings = { mouseButtons: { RIGHT: 'roll' } };
  viewer.set({ bindings: { mouseButtons: { LEFT: 'orbit' } } });
  const middle = viewer.bindings.mouseButtons.MIDDLE;
  const all = viewer.bindings.effectiveBindings;
  void [middle, all];
  // @ts-expect-error Touch binding slots are not supported.
  viewer.bindings.set({ touches: { ONE: 'pan' } });
  viewer.bindings.set({
    entries: {
      'custom/touch': {
        id: 'custom/touch',
        // @ts-expect-error Touch is an input-event device, not a configurable binding device.
        device: 'touch',
        phase: 'drag',
        command: { action: 'orbit' },
      },
    },
  });
  viewer.bindings.set({
    entries: {
      'custom/count': {
        id: 'custom/count',
        device: 'mouse',
        phase: 'drag',
        command: { action: 'orbit' },
        // @ts-expect-error Public bindings cannot configure touch pointer counts.
        pointerCount: 1,
      },
    },
  });
  // @ts-expect-error Camera schemes are not supported.
  viewer.set({ scheme: 'catia' });
  // @ts-expect-error Numeric Three.js mouse enums are not commands.
  viewer.bindings.mouseButtons = { LEFT: 0 };
  // @ts-expect-error Unknown actions do not belong to the public map.
  viewer.bindings.keys = { a: [{ phase: 'key', command: { action: 'fly' } }] };
  viewer.bindings.set({
    // @ts-expect-error Entries must include a device.
    entries: { 'custom/bad': { id: 'custom/bad', phase: 'tap', command: { action: 'pick' } } },
  });
}
