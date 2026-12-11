// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { GroupColour } from '../api/groups.ts';
import type { PortInput } from '../api/port.ts';
import type {
  Action,
  BoxModes,
  CameraGesture,
  CameraPress,
  Point2,
  ReferenceModes,
} from './actions.ts';
import type { BindingCommand, InputBinding } from './binding-types.ts';
import { type BindingSample, matchBinding } from './bindings.ts';
import type { PointerInput } from './input.ts';
import { CameraResolver } from './resolve-camera.ts';

export type GestureHost = {
  bindings(): readonly InputBinding[];
  platform: 'macos' | 'other';
  group(): GroupColour;
  referenceModes(): ReferenceModes;
  boxModes(): BoxModes;
  toggledMode?(mode: Extract<BindingCommand, { action: 'setMode' }>['mode']): boolean;
  contexts(phase: BindingSample['phase'], copyOnly?: boolean): readonly BindingSample['context'][];
  preparePress(press: CameraPress): CameraGesture;
  cameraEnabled(): boolean;
  boxPress?(input: PointerInput): boolean;
};

type Session = {
  input: PointerInput;
  start: Point2;
  previous: Point2;
  moved: boolean;
  suppressed: boolean;
  contexts: Readonly<Partial<Record<BindingSample['phase'], readonly BindingSample['context'][]>>>;
};

const point = (input: PortInput): Point2 | null =>
  'clientX' in input ? [input.clientX, input.clientY] : 'x' in input ? [input.x, input.y] : null;

function toAction(
  command: BindingCommand,
  input: PortInput,
  host: GestureHost,
  session?: Session,
): Action | null {
  const at = point(input);
  switch (command.action) {
    case 'selectFace':
      return (
        at && {
          type: 'selectFace',
          payload: { at, mode: command.mode ?? 'replaceGroup', group: host.group() },
        }
      );
    case 'placeReference':
      return (
        at && {
          type: 'placeReference',
          payload: { at, modes: host.referenceModes(), group: host.group() },
        }
      );
    case 'measureFace':
      return at && { type: 'measureFace', payload: { at } };
    case 'selectBox':
      return at && 'id' in input
        ? {
            type: 'selectBox',
            payload: {
              step: input.type === 'pointerup' ? 'end' : session?.moved ? 'update' : 'begin',
              ids: [input.id],
              start: session?.start ?? at,
              previous: session?.previous ?? at,
              at,
              mode: command.mode ?? 'replaceGroup',
              group: host.group(),
              modes: host.boxModes(),
            },
          }
        : null;
    case 'pick':
      return at && { type: 'pick', payload: { at } };
    case 'hoverFace':
      return { type: 'hoverFace', payload: { at } };
    case 'copySelection':
    case 'fit':
    case 'home':
    case 'toggleSpin':
    case 'stopMotion':
    case 'clearMeasure':
    case 'cancel':
      return { type: command.action, payload: undefined };
    case 'setMode':
      return {
        type: 'setMode',
        payload: {
          mode: command.mode,
          on: command.activation === 'toggle' ? !host.toggledMode?.(command.mode) : true,
          source: command.activation === 'toggle' ? 'toggle' : 'held',
        },
      };
    case 'toggleTool':
      return { type: 'toggleTool', payload: { tool: command.tool } };
    case 'setGroup':
      return { type: 'setGroup', payload: { group: command.group } };
    case 'turn':
      return { type: 'turn', payload: { yaw: command.yaw, pitch: command.pitch } };
    case 'panStep':
      return { type: 'panStep', payload: { x: command.x, y: command.y } };
    case 'zoomStep':
      return { type: 'zoomStep', payload: { delta: command.delta } };
    case 'setView':
      return { type: 'setView', payload: { view: command.view, transition: 'keyboard' } };
    case 'rollView':
      return { type: 'rollView', payload: { degrees: command.degrees, transition: 'keyboard' } };
    default:
      return null; // The camera helper creates camera motion payloads.
  }
}

/** Resolve bindings and recognize pointer sessions. The router owns dispatch. */
export class GestureResolver {
  private readonly sessions = new Map<number, Session>();
  private readonly completed = new Map<number, readonly BindingSample['context'][]>();
  private readonly camera: CameraResolver;
  private readonly host: GestureHost;
  private touchSequence = false;
  private disposed = false;
  constructor(host: GestureHost) {
    this.host = host;
    this.camera = new CameraResolver({
      get bindings() {
        return host.bindings();
      },
      platform: host.platform,
      preparePress: (press) => host.preparePress(press),
    });
  }

  private match(
    input: PortInput,
    phase: BindingSample['phase'],
    copyOnly = false,
    session?: Session,
    contexts?: readonly BindingSample['context'][],
  ): readonly Action[] {
    if (!('shiftKey' in input)) return [];
    const device =
      input.type === 'wheel'
        ? 'wheel'
        : input.type === 'keydown' || input.type === 'keyup'
          ? 'keyboard'
          : 'device' in input
            ? input.device
            : null;
    if (!device) return [];
    const buttons =
      'button' in input && phase === 'tap'
        ? (({ 0: 1, 1: 4, 2: 2 } as Record<number, number>)[input.button] ?? 0)
        : 'buttons' in input
          ? input.buttons
          : 0;
    const sample: Omit<BindingSample, 'context'> = {
      device: device === 'touch' && phase === 'tap' ? 'mouse' : device,
      phase,
      buttons: device === 'touch' && phase === 'tap' ? 1 : buttons,
      pointerCount: 0,
      modifiers: input,
      platform: this.host.platform,
      key: 'key' in input ? input.key : undefined,
      keyState: input.type === 'keyup' ? 'up' : 'down',
      repeat: 'repeat' in input ? input.repeat : false,
    };
    const eligible = session?.contexts[phase] ?? contexts ?? this.host.contexts(phase, copyOnly);
    // A box becomes eligible only after its drag commits, not at pointerdown.
    const active = session && phase === 'drag' ? this.host.contexts('drag') : null;
    const ordered: readonly BindingSample['context'][] = active?.includes('boxSelection')
      ? ['boxSelection', ...eligible.filter((context) => context !== 'boxSelection')]
      : active
        ? eligible.filter((context) => context !== 'boxSelection')
        : eligible;
    return ordered.flatMap((context) => {
      const binding = matchBinding(this.host.bindings(), { ...sample, context });
      if (!binding || (copyOnly && binding.command.action !== 'copySelection')) return [];
      const action = toAction(binding.command, input, this.host, session);
      return action ? [action] : [];
    });
  }

  /** A claimed press suppresses its subsequent tap. */
  suppressTap(id: number): void {
    const session = this.sessions.get(id);
    if (session) session.suppressed = true;
  }

  handle(
    input: PortInput,
    now: number,
    copyOnly = false,
    deferTouchTap = false,
  ): readonly Action[] {
    if (this.disposed) return [];
    if (input.type === 'blur') return this.cancel();
    if (input.type === 'pointerleave') return this.match(input, 'hover');
    if (input.type === 'click') {
      const contexts = this.completed.get(input.id);
      this.completed.delete(input.id);
      return this.match(input, 'tap', copyOnly, undefined, contexts);
    }
    if (input.type === 'wheel' || input.type === 'keydown' || input.type === 'keyup') {
      const phase = input.type === 'wheel' ? 'wheel' : 'key';
      const actions = this.match(input, phase, copyOnly);
      if (this.host.cameraEnabled() && !copyOnly && input.type !== 'keyup') {
        const camera = this.camera.handle(input, now);
        return [
          ...actions,
          ...camera.filter((action) => !actions.some((item) => item.type === action.type)),
        ];
      }
      return actions;
    }
    if (
      input.type !== 'pointerdown' &&
      input.type !== 'pointermove' &&
      input.type !== 'pointerup' &&
      input.type !== 'pointercancel'
    )
      return [];
    const at: Point2 = [input.x, input.y];
    const cameraEnabled = this.host.cameraEnabled();
    // A bound box owns the entire mouse drag, including its press.
    const boxPress =
      input.type === 'pointerdown' && input.device !== 'touch' && this.host.boxPress?.(input);
    if (boxPress) this.camera.cancel();
    const cameraActions = cameraEnabled && !boxPress ? this.camera.handle(input, now) : [];
    const camera = cameraActions;
    if (input.type === 'pointerdown') {
      const existing = this.sessions.get(input.id);
      if (existing) {
        if (input.device !== 'touch') {
          // A second mouse button arrives on the same pointer. Keep the camera chord that
          // CameraResolver just started, but do not turn the release into a tap.
          existing.start = at;
          existing.previous = at;
          existing.moved = false;
          existing.suppressed = true;
          return camera;
        }
        this.cancel(input.id);
        return camera;
      }
      this.completed.delete(input.id);
      const session: Session = {
        input,
        start: at,
        previous: at,
        moved: false,
        suppressed: this.touchSequence,
        contexts: {
          press: this.host.contexts('press'),
          tap: this.host.contexts('tap'),
          drag: this.host.contexts('drag'),
          release: this.host.contexts('release'),
        },
      };
      this.sessions.set(input.id, session);
      if (
        input.device === 'touch' &&
        [...this.sessions.values()].filter((s) => s.input.device === 'touch').length > 1
      ) {
        this.touchSequence = true;
        for (const active of this.sessions.values())
          if (active.input.device === 'touch') {
            active.suppressed = true;
            active.start = active.previous;
            active.moved = false;
          }
      }
      return [...camera, ...this.match(input, 'press', false, session)];
    }
    const session = this.sessions.get(input.id);
    if (!session)
      return input.type === 'pointermove' ? [...this.match(input, 'hover'), ...camera] : camera;
    if (input.type === 'pointercancel') return [...this.cancel(input.id), ...camera];
    const contacts =
      input.device === 'touch'
        ? [...this.sessions.entries()].filter(([, active]) => active.input.device === 'touch')
        : [];
    const moved = Math.hypot(at[0] - session.start[0], at[1] - session.start[1]) >= 4;
    if (moved) {
      session.moved = true;
    }
    if (input.type === 'pointermove') {
      const actions =
        session.moved &&
        (contacts.length < 2 || contacts[0]?.[0] === input.id || contacts[1]?.[0] === input.id)
          ? this.match(input, 'drag', false, session)
          : [];
      session.previous = at;
      return [...actions, ...camera];
    }
    this.sessions.delete(input.id);
    if (!session.moved && !session.suppressed)
      this.completed.set(input.id, session.contexts.tap ?? []);
    const release = { ...input, buttons: session.input.buttons };
    const actions =
      contacts.length > 1 && input.device === 'touch'
        ? []
        : session.moved
          ? this.match(release, 'release', false, session)
          : !session.suppressed && input.device === 'touch' && !deferTouchTap
            ? this.match(input, 'tap', false, session)
            : [];
    if (input.device === 'touch' && contacts.length > 1)
      for (const active of this.sessions.values())
        if (active.input.device === 'touch') {
          active.start = active.previous;
          active.moved = false;
        }
    if (![...this.sessions.values()].some((s) => s.input.device === 'touch'))
      this.touchSequence = false;
    return [...actions, ...camera];
  }

  cancel(id?: number): readonly Action[] {
    if (id === undefined) {
      const actions = [...this.sessions.values()].map(
        (): Action => ({ type: 'cancel', payload: undefined }),
      );
      this.sessions.clear();
      this.completed.clear();
      this.touchSequence = false;
      this.camera.cancel();
      return actions;
    }
    const session = this.sessions.get(id);
    if (session) this.sessions.delete(id);
    this.completed.delete(id);
    if (![...this.sessions.values()].some((s) => s.input.device === 'touch'))
      this.touchSequence = false;
    this.camera.cancel();
    return session ? [{ type: 'cancel', payload: undefined }] : [];
  }

  dispose(): void {
    this.cancel();
    this.disposed = true;
  }
}
