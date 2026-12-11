// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { PortInput } from '../api/port.ts';
import type { Action, CameraGesture, CameraPress, DragAction, Point2 } from './actions.ts';
import type { InputBinding } from './binding-types.ts';
import { type BindingSample, matchBinding } from './bindings.ts';
import type { Modifiers, PointerInput } from './input.ts';
import { cameraPolicy } from './schemes.ts';

export type CameraCommand = Extract<
  Action,
  {
    type:
      | DragAction
      | 'zoom'
      | 'transformTouch'
      | 'turn'
      | 'panStep'
      | 'zoomStep'
      | 'setView'
      | 'toggleSpin'
      | 'stopMotion'
      | 'fit'
      | 'home'
      | 'moveCamera'
      | 'rollView';
  }
>;

export type CameraResolverHost = {
  bindings: readonly InputBinding[];
  platform: 'macos' | 'other';
  preparePress(press: CameraPress): CameraGesture;
};

type Press = { gesture: CameraGesture; start: Point2; previous: Point2; last: Point2 };
const point = (input: { x: number; y: number }): Point2 => [input.x, input.y];
const buttonBit = (button: number): number =>
  (({ 0: 1, 1: 4, 2: 2 }) as Record<number, number>)[button] ?? 0;

/** Resolve canvas camera input. Camera calculation and smoothing remain outside this class. */
export class CameraResolver {
  private readonly host: CameraResolverHost;
  private press: Press | null = null;
  private buttons = 0;
  private readonly fingers = new Map<number, Point2>();
  private pair: {
    gesture: CameraGesture;
    previous: readonly [Point2, Point2];
    centre: Point2;
  } | null = null;

  constructor(host: CameraResolverHost) {
    this.host = host;
  }

  cancel(): void {
    this.press = null;
    this.pair = null;
    this.fingers.clear();
    this.buttons = 0;
  }

  private sample(
    device: BindingSample['device'],
    phase: BindingSample['phase'],
    modifiers: Modifiers,
    buttons = 0,
    pointerCount = 0,
    key?: string,
    repeat = false,
  ): BindingSample {
    return {
      device,
      phase,
      modifiers,
      buttons,
      pointerCount,
      context: 'canvas',
      platform: this.host.platform,
      key,
      repeat,
    };
  }

  private start(
    input: PointerInput,
    now: number,
    device: 'mouse' | 'pen' | 'touch',
    buttons: number,
  ): void {
    const command =
      device === 'touch'
        ? null
        : matchBinding(this.host.bindings, this.sample(device, 'drag', input, buttons))?.command;
    const action: DragAction | null =
      device === 'touch'
        ? 'orbit'
        : command &&
            ['orbit', 'orbitConstrained', 'pan', 'roll', 'zoomDrag'].includes(command.action)
          ? (command.action as DragAction)
          : null;
    const policy = cameraPolicy();
    const at = point(input);
    const gesture = this.host.preparePress({ id: input.id, at, pressedAt: now, action, policy });
    this.press = { gesture, start: at, previous: at, last: at };
  }

  private drag(step: 'update' | 'end' | 'cancel', at: Point2): readonly CameraCommand[] {
    const press = this.press;
    if (!press) return [];
    const { gesture, start, previous } = press;
    if (step === 'update') {
      press.last = at;
      press.previous = at;
    } else this.press = null;
    // The reducer applies its four-pixel threshold after smoothing. Do not suppress
    // pre-threshold samples or reset the press clock here.
    if (!gesture.action) return [];
    return [
      {
        type: gesture.action,
        payload: { gesture, step, ids: [gesture.id], start, previous, at },
      } as CameraCommand,
    ];
  }

  private touch(input: PointerInput, now: number): readonly CameraCommand[] {
    const at = point(input);
    if (input.type === 'pointerdown') {
      if (this.fingers.size >= 2) return [];
      this.fingers.set(input.id, at);
      if (this.fingers.size === 1) this.start(input, now, 'touch', 0);
      else {
        this.press = null;
        const contacts = [...this.fingers.values()] as [Point2, Point2];
        const centre: Point2 = [
          (contacts[0][0] + contacts[1][0]) / 2,
          (contacts[0][1] + contacts[1][1]) / 2,
        ];
        const policy = cameraPolicy();
        const gesture = this.host.preparePress({
          id: -1,
          at: centre,
          pressedAt: now,
          action: null,
          policy,
        });
        this.pair = { gesture, previous: contacts, centre };
        return [
          {
            type: 'transformTouch',
            payload: {
              step: 'begin',
              ids: [...this.fingers.keys()],
              start: centre,
              previous: centre,
              at: centre,
              gesture,
              previousContacts: contacts,
              contacts,
              components: ['pan', 'zoom', 'roll'],
            },
          },
        ];
      }
      return [];
    }
    if (!this.fingers.has(input.id)) return [];
    this.fingers.set(input.id, at);
    if (this.fingers.size === 1) {
      const commands =
        input.type === 'pointermove'
          ? this.drag('update', at)
          : this.drag(input.type === 'pointercancel' ? 'cancel' : 'end', at);
      if (input.type !== 'pointermove') this.fingers.delete(input.id);
      return commands;
    }
    const pair = this.pair;
    if (!pair) return [];
    const contacts = [...this.fingers.values()] as [Point2, Point2];
    const centre: Point2 = [
      (contacts[0][0] + contacts[1][0]) / 2,
      (contacts[0][1] + contacts[1][1]) / 2,
    ];
    const result: CameraCommand[] = [
      {
        type: 'transformTouch',
        payload: {
          step:
            input.type === 'pointermove'
              ? 'update'
              : input.type === 'pointercancel'
                ? 'cancel'
                : 'end',
          ids: [...this.fingers.keys()],
          start: pair.gesture.at,
          previous: pair.centre,
          at: centre,
          gesture: pair.gesture,
          previousContacts: pair.previous,
          contacts,
          components: ['pan', 'zoom', 'roll'],
        },
      },
    ];
    pair.previous = contacts;
    pair.centre = centre;
    if (input.type !== 'pointermove') {
      this.fingers.delete(input.id);
      this.pair = null;
      const [id, remaining] = [...this.fingers][0] ?? [];
      if (remaining !== undefined && id !== undefined) {
        this.start(
          { ...input, id, type: 'pointerdown', x: remaining[0], y: remaining[1] },
          now,
          'touch',
          0,
        );
        const resumed = this.press;
        if (resumed?.gesture.action)
          result.push({
            type: resumed.gesture.action,
            payload: {
              step: 'begin',
              ids: [id],
              start: remaining,
              previous: remaining,
              at: remaining,
              gesture: resumed.gesture,
            },
          } as CameraCommand);
      }
    }
    return result;
  }

  handle(input: PortInput, now: number): readonly CameraCommand[] {
    if (input.type === 'blur') {
      this.cancel();
      return [];
    }
    if (
      input.type === 'pointerdown' ||
      input.type === 'pointermove' ||
      input.type === 'pointerup' ||
      input.type === 'pointercancel'
    ) {
      if (input.device === 'touch') return this.touch(input, now);
      if (input.type === 'pointerdown') {
        this.buttons |= buttonBit(input.button);
        this.start(input, now, input.device, this.buttons);
        return [];
      }
      if (this.press?.gesture.id !== input.id) {
        if (input.type === 'pointerup' && this.buttons !== 0) {
          this.buttons &= ~buttonBit(input.button);
          if (this.buttons === 0) return [{ type: 'stopMotion', payload: undefined }];
        }
        return [];
      }
      if (input.type === 'pointermove') return this.drag('update', point(input));
      this.buttons = input.type === 'pointercancel' ? 0 : this.buttons & ~buttonBit(input.button);
      return this.drag(input.type === 'pointercancel' ? 'cancel' : 'end', point(input));
    }
    if (input.type === 'wheel') {
      const command = matchBinding(
        this.host.bindings,
        this.sample('wheel', 'wheel', input),
      )?.command;
      if (command?.action !== 'zoom') return [];
      const policy = cameraPolicy();
      return [
        {
          type: 'zoom',
          payload: {
            at: point(input),
            delta: input.deltaY * (command.scale ?? 1) * policy.wheelGain,
            policy,
          },
        },
      ];
    }
    if (input.type !== 'keydown') return [];
    const command = matchBinding(
      this.host.bindings,
      this.sample('keyboard', 'key', input, 0, 0, input.key, input.repeat),
    )?.command;
    if (!command) return [];
    switch (command.action) {
      case 'turn':
        return [{ type: 'turn', payload: { yaw: command.yaw, pitch: command.pitch } }];
      case 'panStep':
        return [{ type: 'panStep', payload: { x: command.x, y: command.y } }];
      case 'zoomStep':
        return [{ type: 'zoomStep', payload: { delta: command.delta } }];
      case 'setView':
        return [{ type: 'setView', payload: { view: command.view, transition: 'keyboard' } }];
      case 'fit':
        return [{ type: 'fit', payload: undefined }];
      case 'home':
        return [{ type: 'home', payload: undefined }];
      case 'toggleSpin':
        return [{ type: 'toggleSpin', payload: undefined }];
      case 'stopMotion':
        return [{ type: 'stopMotion', payload: undefined }];
      default:
        return [];
    }
  }
}
