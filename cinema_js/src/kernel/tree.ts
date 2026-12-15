// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// One model's tree, which changes as golf's `Assembly` does (DESIGN.md §4.3, D22): a part shown
// again keeps its place, a new name goes after its group's last child, and removing a part gives
// the later children of its group lower indices.

import { ViewerError } from '../core/errors.ts';
import type { OccurrenceRef } from '../core/occurrence.ts';
import {
  type GolfLocation,
  type GolfPart,
  isolate,
  type LocalBody,
  localBodies,
  releaseBodies,
  snapshot,
} from './golf-types.ts';

/** A node of the tree as plain data. `location` is a column-major 4x4 matrix. */
export type TreeNodeData = {
  path: string;
  name: string;
  kind: 'group' | 'instance';
  parent: string;
  part?: string;
  location?: number[];
  /** The `show` group an instance read from a transfer file was in. */
  group?: string;
  /** The groups an instance read from a transfer file is in, the outermost first. */
  groups?: string[];
  groupRefs?: string[];
  leaf?: string;
  occurrenceRef?: OccurrenceRef;
  ownerKey?: string;
  body?: number;
  definition?: string;
  partToWorld?: number[];
  bodyToPart?: number[];
};

/** What a `show` or `remove` did, by path. */
export type ShowEffect = {
  added: string[];
  replaced: string[];
  removed: string[];
  moved: Array<{ from: string; to: string }>;
};

/** Options of `show`: a colour, a group name, and locations to place the part at. */
export type ShowOptions = { color?: string; group?: string; at?: GolfLocation[] };

/** A shown part: the definition its instances share. */
export type Definition = {
  name: string;
  part: GolfPart;
  previous?: GolfPart;
  bodies?: LocalBody[];
  color?: string;
};

type Entry = {
  id: number;
  name: string;
  kind: 'group' | 'instance';
  part?: string;
  location?: number[];
  /** The golf location the matrix came from, for golf calls that need one. */
  at?: GolfLocation;
  children: Entry[];
};

const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];

/** A golf location as a column-major 4x4 matrix. golf gives the rotation by rows. */
export function locationMatrix(location: GolfLocation): number[] {
  const r = location.matrix();
  const p = location.position();
  return [r[0], r[3], r[6], 0, r[1], r[4], r[7], 0, r[2], r[5], r[8], 0, p[0], p[1], p[2], 1];
}

export function drawingName(name: string, rows: { key: string }[], row: { key: string }): string {
  if (rows.length === 1 && !name.startsWith('\0')) return name;
  return `\0${JSON.stringify(rows.length === 1 ? [name] : [name, row.key])}`;
}

export class ModelTree {
  private cachedNodes?: TreeNodeData[];
  private readonly drawn = new Map<
    string,
    { row: LocalBody; location: GolfLocation; parentLocation?: GolfLocation; owned: boolean }
  >();
  private clearDrawn(): void {
    for (const row of this.drawn.values()) if (row.owned) row.location.free();
    this.drawn.clear();
    this.cachedNodes = undefined;
  }
  private readonly root: Entry[] = [];
  private readonly definitions = new Map<string, Definition>();
  private nextId = 0;
  private readonly origins = new WeakMap<GolfPart, Definition>();

  forkPart(name: string): GolfPart | undefined {
    const definition = this.definitions.get(name);
    if (!definition) {
      for (const entry of this.definitions.values()) {
        const bodies = entry.bodies ?? [];
        const row = bodies.find((row) => drawingName(entry.name, bodies, row) === name);
        if (!row) continue;
        const part = isolate(row).fork();
        part.move_by(row.location);
        this.origins.set(part, entry);
        return part;
      }
      return undefined;
    }
    const part = definition.part.fork();
    this.origins.set(part, definition);
    return part;
  }

  nameOf(part: GolfPart): string {
    const key = part.revision_id();
    const stream = part.part_stream();
    const candidates = this.allDefinitions().filter((d) => d.part.part_stream() === stream);
    if (candidates.length === 1) return candidates[0].name;
    if (!candidates.length) {
      const origin = this.origins.get(part);
      if (origin && this.definitions.get(origin.name) === origin) return origin.name;
    } else {
      const name = part.name();
      const exact = candidates.filter(
        (d) => d.part.revision_id() === key && (name === undefined || d.part.name() === name),
      );
      if (exact.length === 1) return exact[0].name;
    }
    const names = candidates.map((d) => d.name).join(', ') || '(none)';
    throw new ViewerError(
      candidates.length ? 'InvalidValue' : 'NotFound',
      `Part ${key} has candidate definitions ${names}. Pass the definition name as a string.`,
    );
  }

  /** A transfer change keeps the instance paths even when it renames their definitions. */
  prepareReplay(names: string[]): void {
    this.clearDrawn();
    const previous = this.root.map((entry) => this.definitions.get(entry.name));
    this.root.length = 0;
    this.definitions.clear();
    previous.forEach((definition, index) => {
      if (!definition) return;
      if (index < names.length) {
        definition.name = names[index];
        this.definitions.set(definition.name, definition);
      } else {
        releaseBodies(definition.bodies);
        definition.previous?.free();
        definition.part.free();
      }
    });
  }

  dispose(): void {
    this.clearDrawn();
    for (const definition of this.definitions.values()) {
      releaseBodies(definition.bodies);
      definition.previous?.free();
      definition.part.free();
    }
    this.definitions.clear();
  }

  /** The definition shown under a name. */
  definition(name: string): Definition | undefined {
    return this.definitions.get(name);
  }

  /** Every definition. */
  allDefinitions(): Definition[] {
    return [...this.definitions.values()];
  }

  /** Adds a part under a name, or replaces the part shown under it. */
  show(part: GolfPart, name: string, options: ShowOptions, keepPrevious = true): ShowEffect {
    const before = this.pathsById();
    const found = this.find(name);
    const existing = found?.entry;
    const old = this.definitions.get(name);
    const saved = snapshot(part);
    let bodies: LocalBody[] | undefined;
    let locations: number[][] | undefined;
    try {
      const sameStream = old?.part.part_stream() === saved.part_stream();
      bodies = keepPrevious ? localBodies(saved, sameStream ? old?.bodies : undefined) : undefined;
      locations = options.at?.map(locationMatrix);
      if (options.at?.length && bodies?.length) {
        const group = this.root.findIndex(
          (e) => e.kind === 'group' && e.part === undefined && e.name === options.group,
        );
        const path = found
          ? found.path
          : options.group
            ? group < 0
              ? `/${this.root.length}/0`
              : `/${group}/${this.root[group].children.length}`
            : `/${this.root.length}`;
        for (const [i, at] of options.at.entries()) {
          for (const [j, row] of bodies.entries()) {
            try {
              at.mul(row.location).free();
            } catch {
              const leaf = bodies.length === 1 ? `${path}/${i}` : `${path}/${i}/${j}`;
              throw new ViewerError('InvalidValue', `world placement overflow at ${leaf}`);
            }
          }
        }
      }
    } catch (error) {
      releaseBodies(bodies);
      saved.free();
      throw error;
    }
    this.clearDrawn();
    if (old) {
      releaseBodies(old.bodies);
      old.bodies = bodies;
      old.previous?.free();
      old.previous = keepPrevious ? old.part : undefined;
      if (!keepPrevious) old.part.free();
      old.part = saved;
      old.color = options.color;
    } else {
      this.definitions.set(name, { name, part: saved, bodies, color: options.color });
    }
    if (existing) {
      const shape = locations ? locations.length : 0;
      const had = existing.kind === 'group' ? existing.children.length : 0;
      if (shape === had && (existing.kind === 'group') === !!locations) {
        if (locations) {
          existing.children.forEach((child, i) => {
            child.location = locations[i];
            child.at = options.at?.[i];
          });
        }
      } else {
        const fresh = this.entry(name, locations, options.at);
        existing.kind = fresh.kind;
        existing.part = fresh.part;
        existing.location = fresh.location;
        existing.children = fresh.children;
      }
    } else {
      const siblings = options.group ? this.group(options.group).children : this.root;
      siblings.push(this.entry(name, locations, options.at));
    }
    const effect = this.effect(before);
    if (existing) {
      effect.replaced = this.instancesOf(name).filter((path) => !effect.added.includes(path));
    }
    return effect;
  }

  /** Takes out the part shown under a name. */
  remove(name: string): ShowEffect {
    this.clearDrawn();
    const before = this.pathsById();
    const old = this.definitions.get(name);
    releaseBodies(old?.bodies);
    old?.previous?.free();
    old?.part.free();
    this.definitions.delete(name);
    const drop = (list: Entry[]): boolean => {
      const i = list.findIndex((e) => e.name === name && e.part === name);
      if (i >= 0) {
        list.splice(i, 1);
        return true;
      }
      return list.some((e) => e.kind === 'group' && drop(e.children));
    };
    drop(this.root);
    return this.effect(before);
  }

  /** Every node, depth first, with its path. */
  nodes(): TreeNodeData[] {
    if (this.cachedNodes) return this.cachedNodes;
    const out: TreeNodeData[] = [];
    const walk = (list: Entry[], parent: string) => {
      list.forEach((e, i) => {
        const path = `${parent}/${i}`;
        const definition = e.part;
        const rows =
          e.kind === 'instance' && e.part !== undefined
            ? this.definitions.get(e.part)?.bodies
            : undefined;
        if (rows && definition !== undefined && rows.length > 0) {
          if (rows.length > 1) out.push({ path, parent, name: e.name, kind: 'group' });
          rows.forEach((row, index) => {
            const leaf = rows.length === 1 ? path : `${path}/${index}`;
            const applied = e.at ? e.at.mul(row.location) : row.location;
            const matrix = locationMatrix(applied);
            out.push({
              path: leaf,
              parent: rows.length === 1 ? parent : path,
              name: e.name,
              kind: 'instance',
              definition: e.part,
              partToWorld: e.location ?? IDENTITY,
              bodyToPart: locationMatrix(row.location),
              part: drawingName(definition, rows, row),
              location: matrix,
            });
            this.drawn.set(leaf, {
              row,
              location: applied,
              parentLocation: e.at,
              owned: !!e.at,
            });
          });
          return;
        }
        out.push({
          path,
          name: e.name,
          kind: e.kind,
          parent,
          part: e.part,
          location: e.kind === 'instance' ? (e.location ?? IDENTITY) : undefined,
        });
        walk(e.children, path);
      });
    };
    walk(this.root, '');
    this.cachedNodes = out;
    return out;
  }

  /** The paths of every instance of a definition. */
  instancesOf(name: string): string[] {
    return this.nodes()
      .filter((n) => n.kind === 'instance' && (n.definition ?? n.part) === name)
      .map((n) => n.path);
  }

  /** Placement of the original part, whose own body placement is already stored on it. */
  partLocation(path: string): GolfLocation | undefined {
    this.nodes();
    const local = this.drawn.get(path);
    if (local) return local.parentLocation;
    return this.instance(path)?.location;
  }

  /** The part and golf location of the instance at a path. */
  instance(path: string): { part: GolfPart; location?: GolfLocation } | undefined {
    if (!this.nodes().some((node) => node.path === path && node.kind === 'instance')) {
      return undefined;
    }
    const local = this.drawn.get(path);
    if (local) return { part: isolate(local.row), location: local.location };
    let list = this.root;
    let entry: Entry | undefined;
    for (const step of path.split('/').slice(1)) {
      entry = list[Number(step)];
      if (!entry) {
        return undefined;
      }
      list = entry.children;
    }
    const part =
      entry?.kind === 'instance' && entry.part ? this.definitions.get(entry.part) : undefined;
    return part && { part: part.part, location: entry?.at };
  }

  private entry(name: string, locations?: number[][], at?: GolfLocation[]): Entry {
    if (!locations) {
      return { id: this.nextId++, name, kind: 'instance', part: name, children: [] };
    }
    const children = locations.map((location, i) => ({
      id: this.nextId++,
      name,
      kind: 'instance' as const,
      part: name,
      location,
      at: at?.[i],
      children: [],
    }));
    return { id: this.nextId++, name, kind: 'group', part: name, children };
  }

  private group(name: string): Entry {
    let g = this.root.find((e) => e.kind === 'group' && e.name === name && e.part === undefined);
    if (!g) {
      g = { id: this.nextId++, name, kind: 'group', children: [] };
      this.root.push(g);
    }
    return g;
  }

  private find(
    name: string,
    list = this.root,
    parent = '',
  ): { entry: Entry; path: string } | undefined {
    for (const [i, entry] of list.entries()) {
      const path = `${parent}/${i}`;
      if (entry.part === name) return { entry, path };
      if (entry.kind === 'group' && entry.part === undefined) {
        const found = this.find(name, entry.children, path);
        if (found) return found;
      }
    }
    return undefined;
  }

  private pathsById(): Map<string, string> {
    const out = new Map<string, string>();
    const walk = (list: Entry[], parent: string) => {
      list.forEach((e, i) => {
        const path = `${parent}/${i}`;
        const rows =
          e.kind === 'instance' && e.part !== undefined
            ? this.definitions.get(e.part)?.bodies
            : undefined;
        if (rows?.length) {
          if (rows.length > 1) out.set(`${e.id}/group`, path);
          for (const [j, row] of rows.entries()) {
            out.set(`${e.id}/${row.key}`, rows.length === 1 ? path : `${path}/${j}`);
          }
        } else {
          out.set(String(e.id), path);
        }
        walk(e.children, path);
      });
    };
    walk(this.root, '');
    return out;
  }

  private effect(before: Map<string, string>): ShowEffect {
    const after = this.pathsById();
    const effect: ShowEffect = { added: [], replaced: [], removed: [], moved: [] };
    for (const [id, path] of after) {
      const old = before.get(id);
      if (old === undefined) {
        effect.added.push(path);
      } else if (old !== path) {
        effect.moved.push({ from: old, to: path });
      }
    }
    for (const [id, path] of before) {
      if (!after.has(id)) {
        effect.removed.push(path);
      }
    }
    return effect;
  }
}
