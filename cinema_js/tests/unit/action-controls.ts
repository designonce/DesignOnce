// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Test-only input adapter. Production camera controls accept resolved actions only.
import { Controls as CameraControls, type ControlsHost } from '../../src/core/controls.ts';

export type { InputEvent, PointerInput } from '../../src/core/input.ts';

import type { CameraGesture, Point2 } from '../../src/core/actions.ts';
import type { Camera } from '../../src/core/camera.ts';
import type { InputEvent } from '../../src/core/input.ts';
import {
  Navigation as CameraNavigation,
  type NavigationReply,
  type NavigationView,
} from '../../src/core/navigation.ts';
import { CameraResolver } from '../../src/core/resolve-camera.ts';
import { defaultBindings } from '../../src/core/schemes.ts';

// Replay the old reducer fixture through the input-side resolver and its action entry point.
export class NavigationInput extends CameraNavigation {
  private readonly resolver: CameraResolver;
  private viewInput!: NavigationView;
  private last: NavigationReply = { camera: null, moving: false, pivot: null, panning: false };
  private replayPair: { gesture: CameraGesture; contacts: readonly [Point2, Point2] } | null = null;

  constructor() {
    super();

    this.resolver = new CameraResolver({
      bindings: defaultBindings,
      platform: 'other',
      preparePress: (press) => {
        const view = this.viewInput;
        const pivot =
          view.pivotHit ??
          (view.bounds
            ? (view.bounds.min.map((v, i) => (v + view.bounds.max[i]) / 2) as [
                number,
                number,
                number,
              ])
            : view.camera.target);
        const gesture: CameraGesture = {
          ...press,
          pivot: [...pivot],
          cursorHit: view.cursorHit ? [...view.cursorHit] : null,
        };
        this.last = this.preparePress(gesture, view, press.pressedAt);
        return gesture;
      },
    });
  }

  handle(event: InputEvent, view: NavigationView, now: number): NavigationReply {
    this.viewInput = view;
    if (event.type === 'touchpair') {
      const pair = this.replayPair;
      if (!pair) return this.last;
      const contacts = event.contacts.map(({ x, y }) => [x, y] as Point2) as [Point2, Point2];
      const centre = (points: readonly [Point2, Point2]): Point2 => [
        (points[0][0] + points[1][0]) / 2,
        (points[0][1] + points[1][1]) / 2,
      ];
      this.last = this.action(
        {
          type: 'transformTouch',
          payload: {
            step: 'update',
            ids: event.contacts.map(({ id }) => id),
            start: pair.gesture.at,
            previous: centre(pair.contacts),
            at: centre(contacts),
            gesture: pair.gesture,
            previousContacts: pair.contacts,
            contacts,
            components: ['pan', 'zoom', 'roll'],
          },
        },
        view,
        now,
      );
      pair.contacts = contacts;
      return this.last;
    }
    this.last = { ...this.last, camera: null };
    const input =
      'shiftKey' in event
        ? { shiftKey: false, ctrlKey: false, altKey: false, metaKey: false, ...event }
        : event;
    for (const command of this.resolver.handle(input, now)) {
      if (command.type === 'transformTouch' && command.payload.step === 'begin')
        this.replayPair = { gesture: command.payload.gesture, contacts: command.payload.contacts };
      if (
        command.type === 'fit' ||
        command.type === 'home' ||
        command.type === 'moveCamera' ||
        command.type === 'rollView'
      )
        continue;
      this.last = this.action(command, view, now);
    }
    if (event.type === 'pointerup' && event.device === 'touch') this.replayPair = null;
    return this.last;
  }
}

export class Controls extends CameraControls {
  private readonly resolver: CameraResolver;
  private readonly cameraForFit: Camera;

  constructor(camera: Camera, host: ControlsHost) {
    super(camera, host);
    this.cameraForFit = camera;
    this.resolver = new CameraResolver({
      bindings: defaultBindings,
      platform: 'other',
      preparePress: (press) => this.preparePress(press),
    });
  }

  handle(event: InputEvent, now: number): void {
    if (event.type === 'touchpair')
      throw new Error('Supply pointer contacts to the camera resolver');
    const input =
      'shiftKey' in event
        ? {
            shiftKey: false,
            ctrlKey: false,
            altKey: false,
            metaKey: false,
            ...event,
          }
        : event;
    const commands = this.resolver.handle(input, now);
    if (event.type === 'wheel' && commands.length === 0) this.flushPending(now);
    for (const command of commands) {
      if (command.type === 'fit') {
        this.stop();
        this.cameraForFit.fit();
      } else if (
        command.type !== 'home' &&
        command.type !== 'moveCamera' &&
        command.type !== 'rollView'
      )
        this.action(command, now);
    }
  }

  override stop(): void {
    this.resolver.cancel();
    super.stop();
  }
}
