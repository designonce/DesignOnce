// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The viewer's events (DESIGN.md §5.7): `on` returns a function that removes the listener;
// `addEventListener` and `removeEventListener` do the same as on an EventTarget.

export type ViewerEventName =
  | 'pick'
  | 'hover'
  | 'themechange'
  | 'camerachange'
  | 'change'
  | 'sectionchange'
  | 'selectionchange'
  | 'warning'
  | 'error';

/** What a listener gets: the type, the viewer, and the event's data. */
export type ViewerEvent = { type: ViewerEventName; target: unknown; [data: string]: unknown };

type Listener = (event: ViewerEvent) => void;

export class Events {
  private readonly listeners = new Map<string, Set<Listener>>();
  private readonly target: unknown;

  constructor(target: unknown) {
    this.target = target;
  }

  on(name: ViewerEventName, listener: Listener): () => void {
    this.add(name, listener);
    return () => this.remove(name, listener);
  }

  add(name: string, listener: Listener): void {
    let set = this.listeners.get(name);
    if (!set) {
      set = new Set();
      this.listeners.set(name, set);
    }
    set.add(listener);
  }

  remove(name: string, listener: Listener): void {
    this.listeners.get(name)?.delete(listener);
  }

  /** Whether anything listens for an event. */
  has(name: ViewerEventName): boolean {
    return (this.listeners.get(name)?.size ?? 0) > 0;
  }

  emit(name: ViewerEventName, data: Record<string, unknown> = {}): void {
    const event: ViewerEvent = { type: name, target: this.target, ...data };
    for (const listener of [...(this.listeners.get(name) ?? [])]) {
      listener(event);
    }
    if (name === 'warning' && !this.has('warning')) {
      console.warn(`cinema: ${String(data.message)}`);
    }
  }
}
