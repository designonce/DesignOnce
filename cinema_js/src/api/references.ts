// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Vec3 } from '../core/vec3.ts';
import type { GroupColour } from './groups.ts';

export type FaceRef = { model: string; path: string; instance?: string; id: string };

export type Reference =
  | {
      kind: 'point';
      name: string;
      colour: GroupColour;
      model: string;
      at: Vec3;
      on?: FaceRef;
      snap?: 'edge' | 'vertex';
    }
  | { kind: 'line'; name: string; colour: GroupColour; model: string; from: string; to: string }
  | {
      kind: 'axis';
      name: string;
      colour: GroupColour;
      model: string;
      anchor: Vec3;
      direction: Vec3;
      on?: FaceRef;
    }
  | {
      kind: 'plane';
      name: string;
      colour: GroupColour;
      model: string;
      origin: Vec3;
      normal: Vec3;
      on?: FaceRef;
    };

type BadgeKind = 'point' | 'axis' | 'plane';
type Badge = { colour: GroupColour; kind: BadgeKind; count: number };

export class References {
  private references: Reference[] = [];
  private readonly counts = new Map<string, number>();
  private readonly firstAdded = new Map<string, number>();
  private readonly listeners = new Set<() => void>();
  private sequence = 0;

  add(r: Omit<Reference, 'name'>): Reference {
    const key = referenceKey(r.colour, r.kind);
    const count = (this.counts.get(key) ?? 0) + 1;
    this.counts.set(key, count);
    this.firstAdded.set(key, this.firstAdded.get(key) ?? this.sequence++);
    const reference = { ...r, name: `${r.colour} ${r.kind} ${count}` } as Reference;
    this.references.push(reference);
    this.changed();
    return reference;
  }

  update(name: string, change: Partial<Reference>): void {
    const index = this.references.findIndex((reference) => reference.name === name);
    if (index < 0) return;
    this.references[index] = { ...this.references[index], ...change } as Reference;
    this.changed();
  }

  /** Removes one reference, including lines joined to a removed point. */
  remove(name: string): void {
    const before = this.references.length;
    this.references = this.references.filter(
      (r) => r.name !== name && !(r.kind === 'line' && (r.from === name || r.to === name)),
    );
    if (this.references.length !== before) this.changed();
  }

  removeKind(colour: GroupColour, kind: BadgeKind): void {
    const pointNames = new Set(
      kind === 'point'
        ? this.references
            .filter((reference) => reference.kind === 'point' && reference.colour === colour)
            .map((reference) => reference.name)
        : [],
    );
    const before = this.references.length;
    this.references = this.references.filter(
      (reference) =>
        !(reference.kind === kind && reference.colour === colour) &&
        !(
          reference.kind === 'line' &&
          (pointNames.has(reference.from) || pointNames.has(reference.to))
        ),
    );
    if (this.references.length !== before) this.changed();
  }

  clear(): void {
    if (this.references.length === 0) return;
    this.references = [];
    this.changed();
  }

  list(): readonly Reference[] {
    return this.references;
  }

  badges(): Badge[] {
    const badges = new Map<string, Badge>();
    for (const reference of this.references) {
      if (reference.kind === 'line') continue;
      const key = referenceKey(reference.colour, reference.kind);
      const badge = badges.get(key);
      if (badge) badge.count += 1;
      else badges.set(key, { colour: reference.colour, kind: reference.kind, count: 1 });
    }
    return [...badges.entries()]
      .sort(([a], [b]) => (this.firstAdded.get(a) ?? 0) - (this.firstAdded.get(b) ?? 0))
      .map(([, badge]) => badge);
  }

  onChange(fn: () => void): () => void {
    this.listeners.add(fn);
    return () => {
      this.listeners.delete(fn);
    };
  }

  private changed(): void {
    for (const listener of this.listeners) listener();
  }
}

function referenceKey(colour: GroupColour, kind: Reference['kind']): string {
  return `${colour}:${kind}`;
}
