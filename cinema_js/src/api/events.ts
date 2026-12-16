// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Camera } from '../core/camera.ts';
import type { GroupColour, SelectedObject, SelectionGroup } from './groups.ts';
import type { Model } from './model.ts';
import type { AnyReference } from './reference-types.ts';
import type { Section } from './section.ts';
import type { Viewer, ViewerHit } from './viewer.ts';

type Base<K extends string> = { type: K; target: Viewer };
export interface SelectionChangeEvent extends Base<'selectionchange'> {
  selection: readonly SelectedObject[];
  group: GroupColour;
  groups: readonly SelectionGroup[];
}
export interface ReferenceChangeEvent extends Base<'referencechange'> {
  reference: AnyReference;
  change: 'add' | 'update' | 'remove';
}
/** A stored hidden/shown change, or a change in an attached reference's effective visibility. */
export interface ModelVisibilityChangeEvent extends Base<'modelvisibilitychange'> {
  model: Model;
  /** Paths changed; an empty path denotes the whole model. */
  paths: readonly string[];
  revision: number;
}
export interface ViewerEventMap {
  pick: Base<'pick'> & { hits: readonly ViewerHit[] };
  hover: Base<'hover'> & { hits: readonly ViewerHit[] };
  themechange: Base<'themechange'> & { theme: 'light' | 'dark' };
  camerachange: Base<'camerachange'> & { camera: Camera };
  spinchange: Base<'spinchange'> & { spin: boolean };
  navigationstart: Base<'navigationstart'>;
  change: Base<'change'> & { model: Model };
  sectionchange: Base<'sectionchange'> & {
    section: Section;
    change: 'add' | 'update' | 'remove';
    final: boolean;
  };
  selectionchange: SelectionChangeEvent;
  treechange: Base<'treechange'> & { state: import('./assembly-tree.ts').TreeState };
  revisionschange: Base<'revisionschange'> & {
    state: import('./revisions.ts').RevisionState;
    committed: boolean;
  };
  contextchange: Base<'contextchange'> & { lost: boolean };
  draw: Base<'draw'> & { error: unknown | null };
  kernelchange: Base<'kernelchange'> & { recovered: boolean };
  referencechange: ReferenceChangeEvent;
  modelvisibilitychange: ModelVisibilityChangeEvent;
  warning: Base<'warning'> & { message: string };
  error: Base<'error'> & { message: string };
}
export type ViewerEventName = keyof ViewerEventMap;
export type ViewerEvent = ViewerEventMap[ViewerEventName];

type Listener = (event: never) => void;

export class Events {
  private readonly listeners = new Map<ViewerEventName, Set<Listener>>();
  private readonly target: Viewer;
  private active = true;
  constructor(target: Viewer) {
    this.target = target;
  }

  on<K extends ViewerEventName>(name: K, listener: (event: ViewerEventMap[K]) => void): () => void {
    this.add(name, listener);
    return () => this.remove(name, listener);
  }

  add<K extends ViewerEventName>(name: K, listener: (event: ViewerEventMap[K]) => void): void {
    let set = this.listeners.get(name);
    if (!set) {
      set = new Set();
      this.listeners.set(name, set);
    }
    set.add(listener as Listener);
  }

  remove<K extends ViewerEventName>(name: K, listener: (event: ViewerEventMap[K]) => void): void {
    this.listeners.get(name)?.delete(listener as Listener);
  }

  has(name: ViewerEventName): boolean {
    return (this.listeners.get(name)?.size ?? 0) > 0;
  }

  clear(): void {
    this.active = false;
    this.listeners.clear();
  }

  emit<K extends ViewerEventName>(name: K, data: Omit<ViewerEventMap[K], 'type' | 'target'>): void {
    if (!this.active) return;
    const event = { type: name, target: this.target, ...data };
    let failure: unknown;
    for (const listener of [...(this.listeners.get(name) ?? [])]) {
      try {
        listener(event as never);
      } catch (error) {
        failure ??= error;
      }
    }
    if (name === 'warning' && !this.has('warning'))
      console.warn(`cinema: ${String('message' in data ? data.message : '')}`);
    if (failure) throw failure;
  }
}
