// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { invalid, ViewerError } from '../core/errors.ts';
import { toVec3, type Vec3Input } from '../core/vec3.ts';
import type { FaceIdentity } from '../transfer/read.ts';
import { GROUP_COLOURS, type GroupColour } from './groups.ts';
import type { Model } from './model.ts';
import type { ModelOwnerToken } from './model-owner.ts';
import type {
  AnyReference,
  Reference,
  ReferenceData,
  ReferenceKind,
  ReferenceOptions,
  ReferencePatch,
} from './reference-types.ts';

type Data = { [K in ReferenceKind]: ReferenceData<K> }[ReferenceKind];
type Change = 'add' | 'update' | 'remove';
type Listener = (reference: AnyReference, change: Change) => void;
const NO_FACE = (): null => null;
const FIELDS: Record<ReferenceKind, readonly string[]> = {
  point: ['at', 'on', 'snap'],
  line: ['from', 'to'],
  axis: ['anchor', 'direction', 'on'],
  plane: ['origin', 'normal', 'on'],
};

function copy(data: Data): Data {
  const out = { ...data } as Record<string, unknown>;
  for (const field of ['at', 'anchor', 'direction', 'origin', 'normal']) {
    if (field in out) out[field] = toVec3(out[field] as Vec3Input, `reference.${field}`);
  }
  if (out.on) out.on = { ...(out.on as object) };
  return out as Data;
}

function checked(
  kind: ReferenceKind,
  patch: Record<string, unknown>,
  base: Data | null,
  name: string,
  model: string,
): Data {
  const allowed = base ? ['group', ...FIELDS[kind]] : ['kind', 'model', 'group', ...FIELDS[kind]];
  for (const field of Object.keys(patch)) {
    if (!allowed.includes(field)) throw invalid(`reference.${field}`, 'unknown field');
  }
  const out: Record<string, unknown> = { ...(base ?? {}), ...patch, kind, name, model };
  if (!GROUP_COLOURS.includes(out.group as GroupColour))
    throw invalid('reference.group', 'unknown group');
  for (const field of FIELDS[kind]) {
    const value = out[field];
    if (value === undefined) {
      if (['on', 'snap'].includes(field)) continue;
      throw invalid(`reference.${field}`, 'required');
    }
    if (['at', 'anchor', 'direction', 'origin', 'normal'].includes(field)) {
      if (
        typeof value !== 'object' ||
        value === null ||
        (Array.isArray(value)
          ? value.length !== 3
          : !('x' in value && 'y' in value && 'z' in value))
      ) {
        throw invalid(`reference.${field}`, 'needs three finite numbers');
      }
      const vector = toVec3(value as Vec3Input, `reference.${field}`);
      if (field === 'direction' || field === 'normal') {
        // Scale first so a finite vector whose length overflows still has a unit direction.
        const scale = Math.max(Math.abs(vector[0]), Math.abs(vector[1]), Math.abs(vector[2]));
        if (scale === 0) throw invalid(`reference.${field}`, 'needs a nonzero direction');
        const scaled = vector.map((component) => component / scale);
        const length = Math.hypot(...scaled);
        out[field] = toVec3(
          [scaled[0] / length, scaled[1] / length, scaled[2] / length],
          `reference.${field}`,
        );
      } else out[field] = vector;
    } else if (field === 'on') {
      if (
        typeof value !== 'object' ||
        value === null ||
        Array.isArray(value) ||
        Object.keys(value).some((key) => !['path', 'id'].includes(key)) ||
        !Object.hasOwn(value, 'path') ||
        !Object.hasOwn(value, 'id') ||
        typeof (value as { path?: unknown }).path !== 'string' ||
        typeof (value as { id?: unknown }).id !== 'string' ||
        !/^Face(?:\(\d+v\d+\)|#\d+@[0-9a-f]{48}\.[0-9a-f]{16})$/.test((value as { id: string }).id)
      )
        throw invalid('reference.on', 'needs a path and face id');
      const on = value as { path: string; id: string };
      out.on = { path: on.path, id: on.id };
    } else if (field === 'snap') {
      if (value !== 'edge' && value !== 'vertex') throw invalid('reference.snap', 'unknown snap');
    } else if (typeof value !== 'string' || !value)
      throw invalid(`reference.${field}`, 'needs a name');
  }
  return out as Data;
}

class Handle<K extends ReferenceKind> implements Reference<K> {
  removed = false;
  readonly store: ReferenceStore;
  readonly owner: ModelOwnerToken;
  private data: ReferenceData<K>;
  private readonly modelValue: Model;
  identity: FaceIdentity | null;
  revision: number;
  lastProof: object | null = null;
  constructor(
    store: ReferenceStore,
    owner: ModelOwnerToken,
    model: Model,
    data: ReferenceData<K>,
    identity: FaceIdentity | null,
    revision: number,
  ) {
    this.identity = identity;
    this.revision = revision;
    this.store = store;
    this.owner = owner;
    this.modelValue = model;
    this.data = data;
  }
  get kind(): K {
    return this.data.kind;
  }
  get name(): string {
    return this.data.name;
  }
  get model(): Model {
    return this.modelValue;
  }
  get options(): ReferenceData<K> {
    return copy(this.data as unknown as Data) as unknown as ReferenceData<K>;
  }
  set(patch: ReferencePatch<K>): this {
    this.store.update(this, patch);
    return this;
  }
  remove(): void {
    this.store.remove(this);
  }
  current(): ReferenceData<K> {
    return this.data;
  }
  replace(data: ReferenceData<K>): void {
    this.data = data;
  }
}

/** Private checked references for one viewer. Ownership checks are supplied by the viewer. */
export class ReferenceStore {
  private readonly handles: Handle<ReferenceKind>[] = [];
  private readonly counts = new Map<string, number>();
  private readonly firstAdded = new Map<string, number>();
  private sequence = 0;
  private readonly listeners = new Set<Listener>();
  private readonly pending: { handle: Handle<ReferenceKind>; change: Change }[] = [];
  private delivering = false;
  private readonly assertOwner: (owner: ModelOwnerToken) => void;
  private readonly resolveFace: (
    owner: ModelOwnerToken,
    path: string,
    id: string,
  ) => FaceIdentity | null;
  private readonly revisionOf: (owner: ModelOwnerToken) => number;
  readonly modelFor: (owner: ModelOwnerToken) => Model;
  constructor(
    assertOwner: (owner: ModelOwnerToken) => void,
    modelFor: (owner: ModelOwnerToken) => Model,
    resolveFace: (
      owner: ModelOwnerToken,
      path: string,
      id: string,
    ) => FaceIdentity | null = NO_FACE,
    revisionOf: (owner: ModelOwnerToken) => number = () => 0,
  ) {
    this.assertOwner = assertOwner;
    this.modelFor = modelFor;
    this.resolveFace = resolveFace;
    this.revisionOf = revisionOf;
  }

  onChange(listener: Listener): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }
  private emit(handle: Handle<ReferenceKind>, change: Change): void {
    this.emitMany([{ handle, change }]);
  }
  private emitMany(events: { handle: Handle<ReferenceKind>; change: Change }[]): void {
    this.pending.push(...events);
    if (this.delivering) return;
    this.delivering = true;
    let failure: unknown;
    try {
      while (this.pending.length) {
        const event = this.pending.shift();
        if (!event) continue;
        const { handle, change } = event;
        for (const listener of [...this.listeners]) {
          try {
            listener(handle as AnyReference, change);
          } catch (error) {
            failure ??= error;
          }
        }
      }
    } finally {
      this.delivering = false;
    }
    if (failure) throw failure;
  }
  snapshot(): readonly AnyReference[] {
    return Object.freeze([...this.handles] as AnyReference[]);
  }
  /** A detached view for drawing and picking, not part of the public collection. */
  list(): readonly (Data & { colour: GroupColour })[] {
    return this.handles.map((handle) => {
      const data = handle.options as Data;
      return { ...data, colour: data.group };
    });
  }
  badges(): { colour: GroupColour; kind: 'point' | 'axis' | 'plane'; count: number }[] {
    const badges = new Map<
      string,
      { colour: GroupColour; kind: 'point' | 'axis' | 'plane'; count: number }
    >();
    for (const handle of this.handles) {
      if (handle.kind === 'line') continue;
      const data = handle.current();
      const key = `${data.group}:${data.kind}`;
      const badge = badges.get(key);
      if (badge) badge.count++;
      else
        badges.set(key, {
          colour: data.group,
          kind: data.kind as 'point' | 'axis' | 'plane',
          count: 1,
        });
    }
    return [...badges.entries()]
      .sort(([a], [b]) => (this.firstAdded.get(a) ?? 0) - (this.firstAdded.get(b) ?? 0))
      .map(([, badge]) => badge);
  }
  removeKind(colour: GroupColour, kind: 'point' | 'axis' | 'plane'): void {
    const selected = this.handles.filter(
      (handle) => handle.kind === kind && handle.current().group === colour,
    );
    const names = new Set(selected.map((handle) => handle.name));
    const lines =
      kind === 'point'
        ? this.handles.filter((handle) => {
            const data = handle.current() as Data;
            return data.kind === 'line' && (names.has(data.from) || names.has(data.to));
          })
        : [];
    this.removeMany([...lines, ...selected]);
  }
  clear(): void {
    this.removeMany([...this.handles]);
  }
  /** Retain only face attachments whose continuity this committed change proves. */
  reconcileOwner(
    owner: ModelOwnerToken,
    proof?: { successor: (old: FaceIdentity) => FaceIdentity | null },
    revision?: number,
  ): void {
    const updated: Handle<ReferenceKind>[] = [];
    const removed = this.handles.filter((handle) => {
      if (handle.owner !== owner || handle.kind === 'line') return false;
      const on = (handle.current() as Data & { on?: { path: string; id: string } }).on;
      if (!on) return true;
      if (!handle.identity || !proof) return true;
      if (handle.lastProof === proof) {
        if (revision !== undefined && handle.revision !== revision - 1) return true;
        if (
          JSON.stringify(handle.identity) !==
          JSON.stringify(this.resolveFace(owner, handle.identity.path, handle.identity.face))
        )
          return true;
        if (revision !== undefined) handle.revision = revision;
        return false;
      }
      if (revision !== undefined && handle.revision !== revision - 1) return true;
      const next = proof.successor(handle.identity);
      if (
        !next ||
        JSON.stringify(next) !== JSON.stringify(this.resolveFace(owner, next.path, next.face))
      )
        return true;
      handle.identity = next;
      handle.lastProof = proof;
      if (revision !== undefined) handle.revision = revision;
      if (on.path !== next.path) {
        handle.replace({ ...handle.current(), on: { path: next.path, id: next.face } } as Data);
        updated.push(handle);
      }
      return false;
    });
    const names = new Set(removed.map((handle) => handle.name));
    const lines = this.handles.filter((handle) => {
      const data = handle.current() as Data;
      return data.kind === 'line' && (names.has(data.from) || names.has(data.to));
    });
    this.removeMany([...lines, ...removed]);
    for (const handle of updated) this.emit(handle, 'update');
  }

  /** Preflight the full chain before adding either handle or notifying listeners. */
  addChain(
    owner: ModelOwnerToken,
    point: Extract<ReferenceOptions, { kind: 'point' }>,
    from: string,
    to?: string,
  ): Reference<'point'> {
    this.assertOwner(owner);
    const group = point.group ?? 'orange';
    const previous = this.handles.find((h) => h.name === from);
    const name = `${group} point ${(this.counts.get(`${group}:point`) ?? 0) + 1}`;
    if (
      !previous ||
      previous.kind !== 'point' ||
      previous.owner !== owner ||
      previous.current().group !== group ||
      (to && to !== name)
    )
      throw invalid('reference.line', 'invalid chain endpoint');
    const model = this.modelFor(owner);
    const data = checked('point', { ...point, group }, null, name, model.name);
    const on = 'on' in data ? data.on : undefined;
    const identity = on ? this.resolveFace(owner, on.path, on.id) : null;
    if (on && !identity && this.resolveFace !== NO_FACE)
      throw invalid('reference.on', 'face is not present at this path');
    const lineKey = `${group}:line`;
    const lineName = `${group} line ${(this.counts.get(lineKey) ?? 0) + 1}`;
    const line = checked(
      'line',
      { kind: 'line', model: model.name, group, from, to: name },
      null,
      lineName,
      model.name,
    );
    const p = new Handle(this, owner, model, data, identity, this.revisionOf(owner));
    const l = new Handle(this, owner, model, line, null, this.revisionOf(owner));
    this.counts.set(`${group}:point`, (this.counts.get(`${group}:point`) ?? 0) + 1);
    this.counts.set(lineKey, (this.counts.get(lineKey) ?? 0) + 1);
    for (const key of [`${group}:point`, lineKey])
      if (!this.firstAdded.has(key)) this.firstAdded.set(key, this.sequence++);
    this.handles.push(p, l);
    this.emitMany([
      { handle: p, change: 'add' },
      { handle: l, change: 'add' },
    ]);
    return p as Reference<'point'>;
  }

  add<R extends ReferenceOptions>(owner: ModelOwnerToken, options: R): Reference<R['kind']> {
    this.assertOwner(owner);
    if (typeof options !== 'object' || options === null || !Object.hasOwn(FIELDS, options.kind))
      throw invalid('reference.kind', 'unknown kind');
    const group = options.group ?? 'orange';
    const key = `${group}:${options.kind}`;
    const name = `${group} ${options.kind} ${(this.counts.get(key) ?? 0) + 1}`;
    const model = this.modelFor(owner);
    const data = checked(options.kind, { ...options, group }, null, name, model.name);
    this.checkLine(data, owner);
    const on = 'on' in data ? data.on : undefined;
    const identity = on ? this.resolveFace(owner, on.path, on.id) : null;
    if (on && !identity && this.resolveFace !== NO_FACE)
      throw invalid('reference.on', 'face is not present at this path');
    const handle = new Handle(this, owner, model, data, identity, this.revisionOf(owner));
    this.counts.set(key, (this.counts.get(key) ?? 0) + 1);
    if (!this.firstAdded.has(key)) this.firstAdded.set(key, this.sequence++);
    this.handles.push(handle);
    this.emit(handle, 'add');
    return handle as unknown as Reference<R['kind']>;
  }

  private checkLine(data: Data, owner: ModelOwnerToken): void {
    if (data.kind !== 'line') return;
    for (const name of [data.from, data.to]) {
      const endpoint = this.handles.find((h) => h.name === name);
      if (
        !endpoint ||
        endpoint.kind !== 'point' ||
        endpoint.owner !== owner ||
        endpoint.current().group !== data.group
      )
        throw invalid('reference.line', `invalid point ${name}`);
    }
  }

  update<K extends ReferenceKind>(handle: Handle<K>, patch: ReferencePatch<K>): void {
    if (handle.removed) throw new ViewerError('NotFound', `reference ${handle.name} was removed`);
    this.assertOwner(handle.owner);
    if (typeof patch !== 'object' || patch === null || Array.isArray(patch))
      throw invalid('reference', 'needs an object');
    const before = handle.current() as unknown as Data;
    const after = checked(
      handle.kind,
      patch as Record<string, unknown>,
      before,
      handle.name,
      before.model,
    );
    this.checkLine(after, handle.owner);
    if (handle.kind === 'point' && after.group !== before.group) {
      for (const line of this.handles) {
        const data = line.current() as Data;
        if (data.kind === 'line' && (data.from === handle.name || data.to === handle.name))
          throw invalid('reference.group', 'point is attached to a line');
      }
    }
    if (same(before, after)) return;
    const on = 'on' in after ? after.on : undefined;
    const identity = on ? this.resolveFace(handle.owner, on.path, on.id) : null;
    if (on && !identity && this.resolveFace !== NO_FACE)
      throw invalid('reference.on', 'face is not present at this path');
    handle.identity = identity;
    handle.revision = this.revisionOf(handle.owner);
    handle.lastProof = null;
    handle.replace(after as unknown as ReferenceData<K>);
    this.emit(handle as Handle<ReferenceKind>, 'update');
  }

  remove(handle: Handle<ReferenceKind>): void {
    if (handle.removed) return;
    const dependent = this.handles.filter((h) => {
      const data = h.current() as Data;
      return data.kind === 'line' && (data.from === handle.name || data.to === handle.name);
    });
    this.removeMany([...dependent, handle]);
  }
  removeOwner(owner: ModelOwnerToken): void {
    this.removeMany(this.handles.filter((h) => h.owner === owner));
  }
  private removeMany(handles: Handle<ReferenceKind>[]): void {
    if (!handles.length) return;
    const removed = new Set(handles);
    this.handles.splice(0, this.handles.length, ...this.handles.filter((h) => !removed.has(h)));
    for (const handle of handles) handle.removed = true;
    this.emitMany([
      ...handles
        .filter((h) => h.kind === 'line')
        .map((handle) => ({ handle, change: 'remove' as const })),
      ...handles
        .filter((h) => h.kind !== 'line')
        .map((handle) => ({ handle, change: 'remove' as const })),
    ]);
  }
}

function same(a: Data, b: Data): boolean {
  for (const field of ['group', ...FIELDS[a.kind]]) {
    const left = (a as unknown as Record<string, unknown>)[field];
    const right = (b as unknown as Record<string, unknown>)[field];
    if (field === 'on') {
      if (JSON.stringify(left) !== JSON.stringify(right)) return false;
    } else if (Array.isArray(left)) {
      if (
        !Array.isArray(right) ||
        left.length !== right.length ||
        left.some((n, i) => n !== right[i])
      )
        return false;
    } else if (left !== right) return false;
  }
  return true;
}
