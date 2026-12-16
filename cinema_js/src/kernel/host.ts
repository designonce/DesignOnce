// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The kernel: golf_js and the models it holds, answering one request at a time in arrival order
// (DESIGN.md §7.1, §7.5). It runs in a worker, or on the page in page mode.

import { invalid, ViewerError } from '../core/errors.ts';
import type { OccurrenceRef } from '../core/occurrence.ts';
import { bodyChanges } from './changes.ts';
import {
  type GolfLocation,
  type GolfModule,
  type GolfPart,
  type LocalBody,
  snapshot,
} from './golf-types.ts';
import { errorRecord, type KernelEvent, type Reply, type Request } from './protocol.ts';
import {
  drawingName,
  ModelTree,
  type ShowEffect,
  type ShowOptions,
  type ModelTree as Tree,
} from './tree.ts';

/** The payload of a `show` request. In worker mode a part from the page arrives as STEP bytes. */
export type ShowPayload = {
  model: string;
  name: string;
  part: GolfPart | Uint8Array;
  options?: { color?: string; group?: string; at?: Array<GolfLocation | number[]> };
};

/** The mesh tolerance the kernel sends: chord in model units, angle in degrees. */
const CHORD = 0.12;
const ANGLE = 15;

type Handler = (payload: unknown) => unknown | Promise<unknown>;

/** What happens after each request that changed a model: the kernel tells the viewer. */
export type ModelChange = {
  model: string;
  effect: ShowEffect;
  changedParts: string[];
  /** The part shown under that name before this change, if any. */
  before?: GolfPart;
  beforeBodies?: Pick<LocalBody, 'part' | 'key' | 'scope' | 'threads'>[];
};

function releaseBefore(change: ModelChange): void {
  change.before?.free();
  for (const row of change.beforeBodies ?? []) row.part.free();
}

/** Two instances, each with the matrix it is drawn at, and where their Boolean goes. */
export type CombinePayload = {
  op: 'difference' | 'intersection';
  a: { model: string; path: string; matrix: number[] };
  b: { model: string; path: string; matrix: number[] };
  into: { model: string; name: string };
};

export class KernelHost {
  readonly golf: GolfModule;
  readonly mode: 'worker' | 'page';
  private readonly models = new Map<string, Tree>();
  private readonly handlers = new Map<string, Handler>();
  private queue: Promise<unknown> = Promise.resolve();
  private pendingChanges: ModelChange[] = [];
  /**
   * For parts read from a transfer file, the file's id of each of the kernel's ids, by model and
   * part, so the scene and callers keep the file's ids.
   */
  private readonly fileIds = new Map<
    string,
    Map<
      string,
      {
        fromFile: Map<string, string[]>;
        toFile: Map<string, string>;
        occurrence?: OccurrenceRef;
        partToWorld?: number[];
      }
    >
  >();
  /** Receives the events the kernel sends after a request's result. */
  emit: (event: KernelEvent) => void = () => {};
  /**
   * Turns the changes of one request into events: one tree per model, then each changed body's
   * meshes against the part it had before the request, however often the request showed it.
   */
  afterRequest: (changes: ModelChange[]) => void = (changes) => {
    const byModel = new Map<string, Map<string, ModelChange>>();
    for (const change of changes) {
      let parts = byModel.get(change.model);
      if (!parts) {
        parts = new Map();
        byModel.set(change.model, parts);
      }
      for (const name of change.changedParts) {
        if (!parts.has(name)) {
          parts.set(name, change);
        }
      }
    }
    for (const [model, parts] of byModel) {
      this.emit({ v: 1, kind: 'tree', payload: this.treeOf(model) });
      const tree = this.models.get(model);
      for (const [name, { before, beforeBodies }] of parts) {
        const definition = tree?.definition(name);
        if (!definition) continue;
        const rows = definition.bodies;
        if (!rows?.length) {
          // No rows: the part's product is empty, so it draws as an empty part.
          const drawn = rows ? this.golf.Part.empty() : definition.part;
          try {
            const change = bodyChanges(model, name, before, drawn, CHORD, ANGLE);
            if (change) this.emit({ v: 1, kind: 'changes', payload: this.withFileIds(change) });
          } finally {
            if (rows) drawn.free();
          }
          continue;
        }
        const sameStream = before?.part_stream() === definition.part.part_stream();
        const old = sameStream ? (beforeBodies ?? []) : [];
        const previousParts = new Map(old.map((r) => [drawingName(name, old, r), r]));
        for (const row of rows) {
          const id = drawingName(name, rows, row);
          const previous = previousParts.get(id);
          const change = bodyChanges(
            model,
            id,
            previous?.key === row.key ? previous.part : undefined,
            row.part,
            CHORD,
            ANGLE,
            sameStream,
            previous?.scope,
            row,
            previous?.key === row.key ? previous.threads : [],
          );
          if (change) this.emit({ v: 1, kind: 'changes', payload: this.withFileIds(change) });
        }
      }
    }
  };

  constructor(golf: GolfModule, mode: 'worker' | 'page') {
    this.golf = golf;
    this.mode = mode;
    this.register('show', (p) => this.show(p as ShowPayload));
    this.register('remove', (p) => {
      const { model, name } = p as { model: string; name: string };
      return this.removePart(model, name);
    });
    this.register('drop', (p) => this.dropModel((p as { model: string }).model));
    // golf's Boolean of two instances where they are drawn, shown as a part of another model.
    this.register('combine', (p) => {
      const { op, a, b, into } = p as CombinePayload;
      const placed = ({ model, path, matrix }: CombinePayload['a']) => {
        const found = this.models.get(model)?.instance(path);
        if (!found) {
          throw new ViewerError('NotFound', `model ${model} has no instance ${path}`);
        }
        return { part: found.part, location: this.locationOf(matrix) };
      };
      const [first, second] = [placed(a), placed(b)];
      const result =
        op === 'difference'
          ? first.part.difference_at(first.location, second.part, second.location)
          : first.part.intersection_at(first.location, second.part, second.location);
      return { effect: this.showPart(into.model, into.name, result) };
    });
    // A part as STEP bytes, to copy it to the page's own golf.
    this.register('toStep', (p) => {
      const { model, name } = p as { model: string; name: string };
      const part = this.models.get(model)?.forkPart(name);
      if (!part) {
        throw new ViewerError('NotFound', `model ${model} has no part ${name}`);
      }
      const list = new this.golf.PartList();
      try {
        list.push(part);
        return this.golf.export_step(list);
      } finally {
        list.free();
        part.free();
      }
    });
  }

  /** Adds or replaces the handler of a request kind. */
  register(kind: string, handler: Handler): void {
    this.handlers.set(kind, handler);
  }

  /** The model with a name, if the kernel holds one. */
  model(name: string): Tree | undefined {
    return this.models.get(name);
  }

  /** The model with a name, made empty if there is none yet. */
  modelOrNew(name: string): Tree {
    let tree = this.models.get(name);
    if (!tree) {
      tree = new ModelTree();
      this.models.set(name, tree);
    }
    return tree;
  }

  /** Every model's name. */
  modelNames(): string[] {
    return [...this.models.keys()];
  }

  /** Records that a request changed a model, for `afterRequest`. */
  noteChange(change: ModelChange): void {
    this.pendingChanges.push(change);
  }

  /** The tree of a model as plain data. */
  treeOf(model: string): { model: string; nodes: ReturnType<Tree['nodes']> } {
    const nodes = this.models.get(model)?.nodes() ?? [];
    const entries = this.fileIds.get(model);
    return {
      model,
      nodes: entries
        ? nodes.map((node) => ({
            ...node,
            occurrenceRef: entries.get(node.name)?.occurrence,
          }))
        : nodes,
    };
  }

  /** Answers a request, after every request before it. */
  handle(request: Request): Promise<Reply> {
    const run = async (): Promise<Reply> => {
      const handler = this.handlers.get(request.kind);
      try {
        if (!handler) {
          throw new ViewerError('CapabilityMissing', `the kernel has no request ${request.kind}`);
        }
        const value = await handler(request.payload);
        const changes = this.pendingChanges;
        this.pendingChanges = [];
        const reply: Reply = { v: 1, id: request.id, kind: 'result', payload: value };
        queueMicrotask(() => {
          try {
            this.afterRequest(changes);
          } finally {
            for (const change of changes) releaseBefore(change);
          }
        });
        return reply;
      } catch (error) {
        for (const change of this.pendingChanges) releaseBefore(change);
        this.pendingChanges = [];
        return { v: 1, id: request.id, kind: 'error', payload: errorRecord(error) };
      }
    };
    const next = this.queue.then(run, run);
    this.queue = next;
    return next;
  }

  /** A golf part from what a request gives: the part itself, or STEP bytes from the page. */
  partOf(value: GolfPart | Uint8Array): GolfPart {
    if (value instanceof Uint8Array) {
      const imported = this.golf.import_step(value);
      if (!imported.num_parts()) {
        throw invalid('part', 'the STEP bytes hold no part');
      }
      return imported.fork_part(0);
    }
    return value;
  }

  /** A golf location from a location or a column-major matrix. */
  locationOf(value: GolfLocation | number[]): GolfLocation {
    if (!Array.isArray(value)) {
      return value;
    }
    if (value.length !== 16 || !value.every(Number.isFinite)) {
      throw invalid('at', 'needs golf Location values or column-major 4x4 matrices');
    }
    const m = value;
    // Allow the rounding from a Float32Array supplied by the renderer.
    const tolerance = 1e-6;
    const dot = (i: number, j: number) => m[i] * m[j] + m[i + 1] * m[j + 1] + m[i + 2] * m[j + 2];
    const determinant =
      m[0] * (m[5] * m[10] - m[6] * m[9]) +
      m[1] * (m[6] * m[8] - m[4] * m[10]) +
      m[2] * (m[4] * m[9] - m[5] * m[8]);
    if (
      m[3] !== 0 ||
      m[7] !== 0 ||
      m[11] !== 0 ||
      m[15] !== 1 ||
      ![0, 4, 8].every((i) => Math.abs(dot(i, i) - 1) <= tolerance) ||
      ![dot(0, 4), dot(4, 8), dot(8, 0)].every((d) => Math.abs(d) <= tolerance) ||
      !(determinant > 0)
    ) {
      throw invalid('at', 'needs a proper rigid placement');
    }
    const column = (i: number) => new Float64Array(m.slice(i, i + 3));
    const plane = new this.golf.Plane(column(12), column(0), column(8));
    try {
      return plane.location();
    } finally {
      plane.free();
    }
  }

  private show(payload: ShowPayload): { effect: ShowEffect } {
    const part = this.partOf(payload.part);
    const options: ShowOptions = {
      color: payload.options?.color,
      group: payload.options?.group,
      at: payload.options?.at?.map((l) => this.locationOf(l)),
    };
    return { effect: this.showPart(payload.model, payload.name, part, options) };
  }

  /** With `record` false, updates the kernel without replacing a transfer file's existing drawing. */
  showPart(
    model: string,
    name: string,
    part: GolfPart,
    options: ShowOptions = {},
    record = true,
  ): ShowEffect {
    const tree = this.models.get(model) ?? new ModelTree();
    const beforeBodies = record
      ? tree.definition(name)?.bodies?.map((row) => ({
          key: row.key,
          scope: row.scope,
          threads: row.threads,
          part: snapshot(row.part),
        }))
      : undefined;
    let effect: ShowEffect;
    try {
      effect = tree.show(part, name, options, record);
    } catch (error) {
      for (const row of beforeBodies ?? []) row.part.free();
      throw error;
    }
    this.models.set(model, tree);
    if (record) {
      this.fileIds.get(model)?.delete(name);
      const previous = tree.definition(name)?.previous;
      this.noteChange({
        model,
        effect,
        changedParts: [name],
        before: previous && snapshot(previous),
        beforeBodies,
      });
    }
    return effect;
  }

  /** Releases shown parts after the last queued request finishes. */
  close(): void {
    void this.queue.finally(() => {
      for (const name of this.models.keys()) this.dropModel(name);
    });
  }

  /** Forgets a model. */
  dropModel(model: string): void {
    this.models.get(model)?.dispose();
    this.models.delete(model);
    this.fileIds.delete(model);
  }

  prepareTransfer(model: string, names: string[], replay: boolean): void {
    if (!replay) this.dropModel(model);
    else {
      this.models.get(model)?.prepareReplay(names);
      this.fileIds.delete(model);
    }
  }

  /** Records all literal file IDs and their imported kernel records. */
  setFileIds(
    model: string,
    part: string,
    rows: Array<{ file: string; kernel: string }>,
    occurrence?: OccurrenceRef,
    partToWorld?: number[],
  ): void {
    const parts = this.fileIds.get(model) ?? new Map();
    const toFile = new Map<string, string>();
    const fromFile = new Map<string, string[]>();
    for (const row of rows) {
      if (!toFile.has(row.kernel)) toFile.set(row.kernel, row.file);
      const keys = fromFile.get(row.file) ?? [];
      if (!keys.includes(row.kernel)) keys.push(row.kernel);
      fromFile.set(row.file, keys);
    }
    parts.set(part, { fromFile, toFile, occurrence, partToWorld });
    this.fileIds.set(model, parts);
  }

  /** The kernel records a file ID names at a displayed occurrence, in mapping order. */
  kernelIds(model: string, path: string, id: string): string[] {
    return this.transferAt(model, path)?.fromFile.get(id) ?? [id];
  }

  kernelId(model: string, path: string, id: string): string {
    const ids = this.kernelIds(model, path, id);
    if (ids.length !== 1)
      throw invalid('selection', 'point selection has multiple imported records');
    return ids[0];
  }

  fileId(model: string, path: string, key: string): string {
    return this.transferAt(model, path)?.toFile.get(key) ?? key;
  }

  occurrenceRef(model: string, path: string): OccurrenceRef | undefined {
    return this.transferAt(model, path)?.occurrence;
  }

  /** Undo the rigid placement baked into each imported transfer leaf. */
  definitionPoint(model: string, path: string, point: number[]): number[] {
    const m = this.transferAt(model, path)?.partToWorld;
    if (!m) return point;
    const x = point[0] - m[12];
    const y = point[1] - m[13];
    const z = point[2] - m[14];
    return [0, 4, 8].map((i) => x * m[i] + y * m[i + 1] + z * m[i + 2]);
  }

  private transferAt(model: string, path: string) {
    const name = this.models
      .get(model)
      ?.nodes()
      .find((node) => node.path === path)?.name;
    return name === undefined ? undefined : this.fileIds.get(model)?.get(name);
  }

  private withFileIds<T extends { model: string; body: string }>(changes: T): T {
    const ids = this.fileIds.get(changes.model)?.get(changes.body)?.toFile;
    if (!ids) {
      return changes;
    }
    const file = (id: string) => ids.get(id) ?? id;
    const c = changes as unknown as import('./mesh.ts').BodyChanges;
    return {
      ...c,
      faces: c.faces.map((f) => ({ ...f, id: file(f.id), edges: f.edges?.map(file) })),
      removedFaces: c.removedFaces.map(file),
      edges: c.edges.map((e) => ({ ...e, id: file(e.id), vertices: e.vertices.map(file) })),
      removedEdges: c.removedEdges.map(file),
      points: c.points?.map((p) => ({ ...p, id: file(p.id) })),
    } as unknown as T;
  }

  /** Removes a part from a model. */
  removePart(model: string, name: string): { effect: ShowEffect } {
    const tree = this.models.get(model);
    if (!tree?.definition(name)) {
      throw new ViewerError('NotFound', `model ${model} has no part ${name}`);
    }
    const effect = tree.remove(name);
    this.fileIds.get(model)?.delete(name);
    this.noteChange({ model, effect, changedParts: [name] });
    return { effect };
  }
}
