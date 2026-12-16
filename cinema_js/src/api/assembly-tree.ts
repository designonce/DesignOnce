// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { type Model, Node } from './model.ts';

/** Tree targets use names and paths, never owner tokens or object identity. */
export type TreeTarget = { model: string; path?: string };
export interface TreeState {
  selected: TreeTarget | null;
  hidden: readonly TreeTarget[];
}
/** A small state mark drawn after a row's name; `kind` is its `data-mark`, `text` its words. */
export interface TreeMark {
  kind: string;
  text?: string;
  title?: string;
}
export interface TreeRow {
  target: TreeTarget;
  name: string;
  count: number;
  hidden: boolean;
  effectiveHidden: boolean;
  /** The row's own marks, then those of the rows under it, one of each kind. */
  marks: readonly TreeMark[];
  children: readonly TreeRow[];
}
/**
 * A model's label, report and whether it is listed in the tree. A model with `parent`, the name of
 * another listed model, is listed under that model's row, after its parts.
 */
export type ModelInfo = { label: string; report?: string; listed?: boolean; parent?: string };
export interface AssemblyTree {
  readonly state: TreeState;
  readonly rows: readonly TreeRow[];
  /** The target `isolate` showed alone, until the next `hide` or `isolate`. */
  readonly isolated: TreeTarget | null;
  select(target: TreeTarget | null): void;
  hide(target: TreeTarget, hidden: boolean): void;
  /**
   * Hides every listed model and node but `target`, its ancestors and what is under it, and shows
   * those; `null` shows every listed model and node again.
   */
  isolate(target: TreeTarget | null): void;
  setModelInfo(model: string, info: ModelInfo | null): void;
  /**
   * Replaces the marks `source` gives rows, by `treeKey` of their target; `null` removes them.
   * Marks of several sources show together.
   */
  setMarks(source: string, marks: ReadonlyMap<string, readonly TreeMark[]> | null): void;
}

/** The key of a tree target, as `setMarks` takes it and the panel's `data-key` gives it. */
export const treeKey = (target: TreeTarget): string =>
  JSON.stringify([target.model, target.path ?? null]);

export class ViewerTree implements AssemblyTree {
  private selected: TreeTarget | null = null;
  private isolatedTarget: TreeTarget | null = null;
  private readonly info = new Map<string, ModelInfo>();
  private readonly marks = new Map<string, { key: string; rows: Map<string, TreeMark[]> }>();
  private readonly models: () => Model[];
  private readonly visible: (model: string, path: string) => boolean;
  private readonly changed: (models: string[], stateChanged: boolean) => void;
  private readonly check: () => void;
  preview: TreeTarget | null = null;

  constructor(
    models: () => Model[],
    visible: (model: string, path: string) => boolean,
    changed: (models: string[], stateChanged: boolean) => void,
    check: () => void = () => {},
  ) {
    this.models = models;
    this.visible = visible;
    this.changed = changed;
    this.check = check;
  }

  private listed(): Model[] {
    return this.models().filter((model) => this.info.get(model.name)?.listed !== false);
  }

  /** Resolve on each use, so a rebuild cannot leave a saved handle in the tree. */
  private resolve(target: TreeTarget): Model | Node | null {
    const model = this.listed().find((m) => m.name === target.model);
    if (!model) return null;
    if (target.path === undefined) return model;
    if (!target.path) return null;
    try {
      return model.node(target.path);
    } catch {
      return null;
    }
  }

  get state(): TreeState {
    const hidden: TreeTarget[] = [];
    for (const model of this.listed()) {
      if (model.hidden) hidden.push({ model: model.name });
      model.traverse((node) => {
        if (node.hidden) hidden.push({ model: model.name, path: node.path });
      });
    }
    return { selected: this.selected && { ...this.selected }, hidden };
  }

  /** The marks every source gives the row of `target`. */
  private ownMarks(target: TreeTarget): TreeMark[] {
    const key = treeKey(target);
    return [...this.marks.values()].flatMap(({ rows }) => rows.get(key) ?? []);
  }

  get rows(): readonly TreeRow[] {
    const reports: TreeRow[] = [];
    const ordinary: TreeRow[] = [];
    const listed = this.listed();
    const names = new Set(listed.map((model) => model.name));
    // A model listed under another lists after that model's parts.
    const under = new Map<string, Model[]>();
    for (const model of listed) {
      const parent = this.info.get(model.name)?.parent;
      if (parent === undefined || parent === model.name || !names.has(parent)) continue;
      under.set(parent, [...(under.get(parent) ?? []), model]);
    }
    const nested = new Set([...under.values()].flat().map((model) => model.name));
    const seen = new Set<string>();
    const convertModel = (model: Model, inherited: boolean): TreeRow => {
      seen.add(model.name);
      const convert = (target: Model | Node, inherited: boolean): TreeRow => {
        const hidden = target.hidden;
        const path = target instanceof Node ? target.path : '';
        const effectiveHidden = inherited || hidden || !this.visible(model.name, path);
        const children = target.children.map((child) => convert(child, effectiveHidden));
        if (!path)
          for (const child of under.get(model.name) ?? [])
            if (!seen.has(child.name)) children.push(convertModel(child, effectiveHidden));
        const row = {
          target: path ? { model: model.name, path } : { model: model.name },
          name:
            target instanceof Node ? target.name : (this.info.get(model.name)?.label ?? model.name),
          count: children.length ? children.reduce((n, child) => n + child.count, 0) : path ? 1 : 0,
          hidden,
          effectiveHidden:
            effectiveHidden ||
            (children.length > 0 && children.every((child) => child.effectiveHidden)),
          marks: [] as TreeMark[],
          children,
        };
        const kinds = new Set<string>();
        for (const mark of [...this.ownMarks(row.target), ...children.flatMap((c) => c.marks)]) {
          if (kinds.has(mark.kind)) continue;
          kinds.add(mark.kind);
          row.marks.push(mark);
        }
        return row;
      };
      return convert(model, inherited);
    };
    for (const model of listed) {
      if (nested.has(model.name)) continue;
      (this.info.get(model.name)?.report ? reports : ordinary).push(convertModel(model, false));
    }
    // Models listed under each other in a loop list at the top.
    for (const model of listed)
      if (!seen.has(model.name)) ordinary.push(convertModel(model, false));
    return [
      ...ordinary,
      ...(reports.length
        ? [
            {
              target: { model: '' },
              name: 'Reports',
              count: reports.reduce((n, r) => n + r.count, 0),
              hidden: false,
              effectiveHidden: false,
              marks: [],
              children: reports,
            },
          ]
        : []),
    ];
  }

  get isolated(): TreeTarget | null {
    return this.isolatedTarget && { ...this.isolatedTarget };
  }

  select(target: TreeTarget | null): void {
    this.check();
    if (target && !this.resolve(target)) return;
    if (treeKey(this.selected ?? { model: '' }) === treeKey(target ?? { model: '' })) return;
    const previous = this.selected?.model;
    this.selected = target && { ...target };
    this.changed(
      [previous, target?.model].filter((m): m is string => !!m),
      true,
    );
  }

  hide(target: TreeTarget, hidden: boolean): void {
    this.check();
    const handle = this.resolve(target);
    if (!handle || handle.hidden === hidden) return;
    this.isolatedTarget = null;
    handle.hidden = hidden;
    this.changed([target.model], true);
  }

  isolate(target: TreeTarget | null): void {
    this.check();
    const handle = target && this.resolve(target);
    if (target && !handle) return;
    const changed: string[] = [];
    for (const model of this.listed()) {
      const set = (item: Model | Node, hidden: boolean) => {
        if (item.hidden === hidden) return;
        item.hidden = hidden;
        if (!changed.includes(model.name)) changed.push(model.name);
      };
      const kept = !target || model.name === target.model;
      set(model, !kept);
      if (!kept) continue;
      model.traverse((node) => set(node, false));
      if (!(handle instanceof Node)) continue;
      // Along the path to the target, the other nodes at each level are hidden.
      for (let node: Node | null = handle; node; node = node.parent) {
        const siblings = node.parent ? node.parent.children : model.children;
        for (const sibling of siblings) if (sibling.path !== node.path) set(sibling, true);
      }
    }
    this.isolatedTarget = target && { ...target };
    this.changed(changed, true);
  }

  setMarks(source: string, marks: ReadonlyMap<string, readonly TreeMark[]> | null): void {
    this.check();
    const rows = new Map(
      [...(marks ?? [])].filter(([, list]) => list.length).map(([key, list]) => [key, [...list]]),
    );
    const key = JSON.stringify([...rows]);
    if ((this.marks.get(source)?.key ?? '[]') === key) return;
    if (rows.size) this.marks.set(source, { key, rows });
    else this.marks.delete(source);
    this.changed([], false);
  }

  setModelInfo(model: string, info: ModelInfo | null): void {
    this.check();
    if (JSON.stringify(this.info.get(model) ?? null) === JSON.stringify(info)) return;
    if (info) this.info.set(model, info);
    else this.info.delete(model);
    const wasSelected = this.selected?.model === model && info?.listed === false;
    if (wasSelected) this.selected = null;
    if (this.preview?.model === model && info?.listed === false) this.preview = null;
    this.changed([], wasSelected);
  }

  remap(model: string, paths?: (path: string) => string[]): void {
    const old = this.selected;
    if (old?.model === model) {
      const next =
        old.path === undefined
          ? old
          : paths
            ? (paths(old.path).map((path) => ({ model, path }))[0] ?? null)
            : old;
      this.selected = next && this.resolve(next) ? next : null;
    }
    if (this.preview && !this.resolve(this.preview)) this.preview = null;
    this.changed([], treeKey(old ?? { model: '' }) !== treeKey(this.selected ?? { model: '' }));
  }

  clear(): void {
    this.selected = null;
    this.isolatedTarget = null;
    this.preview = null;
    this.info.clear();
    this.marks.clear();
  }

  remove(model: string): void {
    const selected = this.selected?.model === model;
    if (selected) this.selected = null;
    if (this.preview?.model === model) this.preview = null;
    if (this.isolatedTarget?.model === model) this.isolatedTarget = null;
    this.info.delete(model);
    this.changed([], selected);
  }
}
