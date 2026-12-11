// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { type Model, Node } from './model.ts';

/** Tree targets use names and paths, never owner tokens or object identity. */
export type TreeTarget = { model: string; path?: string };
export interface TreeState {
  selected: TreeTarget | null;
  hidden: readonly TreeTarget[];
}
export interface TreeRow {
  target: TreeTarget;
  name: string;
  count: number;
  hidden: boolean;
  effectiveHidden: boolean;
  children: readonly TreeRow[];
}
/** A model's label, report and whether it is listed in the tree. */
export type ModelInfo = { label: string; report?: string; listed?: boolean };
export interface AssemblyTree {
  readonly state: TreeState;
  readonly rows: readonly TreeRow[];
  select(target: TreeTarget | null): void;
  hide(target: TreeTarget, hidden: boolean): void;
  setModelInfo(model: string, info: ModelInfo | null): void;
}

export const treeKey = (target: TreeTarget): string =>
  JSON.stringify([target.model, target.path ?? null]);

export class ViewerTree implements AssemblyTree {
  private selected: TreeTarget | null = null;
  private readonly info = new Map<string, ModelInfo>();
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

  get rows(): readonly TreeRow[] {
    const reports: TreeRow[] = [];
    const ordinary: TreeRow[] = [];
    for (const model of this.listed()) {
      const convert = (target: Model | Node, inherited = false): TreeRow => {
        const hidden = target.hidden;
        const path = target instanceof Node ? target.path : '';
        const effectiveHidden = inherited || hidden || !this.visible(model.name, path);
        const children = target.children.map((child) => convert(child, effectiveHidden));
        return {
          target: path ? { model: model.name, path } : { model: model.name },
          name:
            target instanceof Node ? target.name : (this.info.get(model.name)?.label ?? model.name),
          count: children.length ? children.reduce((n, child) => n + child.count, 0) : path ? 1 : 0,
          hidden,
          effectiveHidden:
            effectiveHidden ||
            (children.length > 0 && children.every((child) => child.effectiveHidden)),
          children,
        };
      };
      (this.info.get(model.name)?.report ? reports : ordinary).push(convert(model));
    }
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
              children: reports,
            },
          ]
        : []),
    ];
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
    handle.hidden = hidden;
    this.changed([target.model], true);
  }

  setModelInfo(model: string, info: ModelInfo | null): void {
    this.check();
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
    this.preview = null;
    this.info.clear();
  }

  remove(model: string): void {
    const selected = this.selected?.model === model;
    if (selected) this.selected = null;
    if (this.preview?.model === model) this.preview = null;
    this.info.delete(model);
    this.changed([], selected);
  }
}
