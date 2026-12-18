// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { AssemblyTree, TreeRow, TreeTarget } from '../api/assembly-tree.ts';
import { treeKey } from '../api/assembly-tree.ts';

/** The built-in assembly control; its state lives in the viewer, not this DOM. */
export class AssemblyTreePanel {
  readonly element = document.createElement('aside');
  private readonly list = document.createElement('div');
  private readonly collapsed = new Set<string>();
  private readonly tree: AssemblyTree;
  private readonly preview: (target: TreeTarget | null) => void;
  private folded = false;
  private focusKey: string | null = null;
  private anchorKey: string | null = null;
  private hoverKey: string | null = null;
  /** What the rows drew last; `refresh` draws them again only when it changes. */
  private drawn = '';

  constructor(
    holder: HTMLElement,
    tree: AssemblyTree,
    preview: (target: TreeTarget | null) => void,
  ) {
    this.tree = tree;
    this.preview = preview;
    this.element.className = 'golf-assembly-tree';
    this.element.setAttribute('aria-label', 'Assembly');
    const header = document.createElement('button');
    header.type = 'button';
    header.className = 'golf-assembly-header';
    header.textContent = 'Assembly';
    header.setAttribute('aria-expanded', 'true');
    header.addEventListener('click', () => {
      this.folded = !this.folded;
      header.setAttribute('aria-expanded', String(!this.folded));
      this.list.hidden = this.folded;
    });
    this.list.setAttribute('role', 'tree');
    this.list.setAttribute('aria-label', 'Assembly');
    this.list.tabIndex = 0;
    this.list.className = 'golf-assembly-list';
    this.list.addEventListener('keydown', (event) => this.keydown(event));
    for (const type of ['pointerdown', 'pointerup', 'click', 'dblclick', 'wheel']) {
      this.element.addEventListener(type, (event) => event.stopPropagation());
    }
    this.element.addEventListener('pointerleave', () => this.preview(null));
    this.element.append(header, this.list);
    holder.append(this.element);
    this.refresh();
  }

  show(on: boolean): void {
    this.element.hidden = !on;
    if (!on) this.preview(null);
  }

  /** Draws the rows again, when they, the selection or the isolated row changed or `force`. */
  refresh(force = false): void {
    const rows = this.tree.rows;
    const drawn = JSON.stringify([rows, this.tree.state.selection, this.tree.isolated]);
    if (!force && drawn === this.drawn) return;
    this.drawn = drawn;
    const current = this.focusKey;
    const active = document.activeElement;
    const buttonClass =
      active && this.list.contains(active) && active.tagName === 'BUTTON' ? active.className : null;
    const hadFocus = this.list.contains(active);
    const scrollTop = this.list.scrollTop;
    this.list.replaceChildren();
    for (const row of rows) this.add(row, this.list, 1);
    this.markHover();
    const focused = current && this.items().find((item) => item.dataset.key === current);
    if (focused) {
      focused.tabIndex = 0;
      if (hadFocus) {
        const button = buttonClass
          ? [...focused.querySelectorAll('button')].find((b) => b.className === buttonClass)
          : undefined;
        (button ?? focused).focus({ preventScroll: true });
      }
    } else if (this.items()[0]) this.items()[0].tabIndex = 0;
    this.list.scrollTop = scrollTop;
  }

  /** Mark the visible row containing the hovered surface, or its closest open ancestor. */
  setHover(target: TreeTarget | null): void {
    const key = target && treeKey(target);
    if (this.hoverKey === key) return;
    this.hoverKey = key;
    this.markHover();
  }

  private markHover(): void {
    for (const item of this.list.querySelectorAll<HTMLElement>('[data-tree-hover]'))
      delete item.dataset.treeHover;
    if (!this.hoverKey) return;
    const visit = (rows: readonly TreeRow[], ancestors: TreeRow[]): TreeRow[] | null => {
      for (const row of rows) {
        const chain = [...ancestors, row];
        if (treeKey(row.target) === this.hoverKey) return chain;
        const found = visit(row.children, chain);
        if (found) return found;
      }
      return null;
    };
    const chain = visit(this.tree.rows, []);
    if (!chain) return;
    for (const row of chain.reverse()) {
      const item = [...this.list.querySelectorAll<HTMLElement>('[role="treeitem"]')].find(
        (candidate) => candidate.dataset.key === treeKey(row.target),
      );
      if (item && item.offsetParent !== null) {
        item.dataset.treeHover = 'true';
        return;
      }
    }
  }

  private items(): HTMLElement[] {
    return [...this.list.querySelectorAll<HTMLElement>('[role="treeitem"]')].filter(
      (el) => el.offsetParent !== null,
    );
  }

  private add(row: TreeRow, parent: HTMLElement, level: number): void {
    const heading = !row.target.model;
    const key = treeKey(row.target);
    const open = !this.collapsed.has(key);
    const item = document.createElement('div');
    item.className = 'golf-assembly-row';
    item.setAttribute('role', 'treeitem');
    item.setAttribute('aria-level', String(level));
    item.dataset.key = key;
    if (!heading) {
      item.dataset.model = row.target.model;
      if (row.target.path !== undefined) item.dataset.path = row.target.path;
    }
    item.style.paddingLeft = `${4 + (level - 1) * 12}px`;
    item.tabIndex = this.focusKey === key ? 0 : -1;
    if (row.children.length) item.setAttribute('aria-expanded', String(open));
    if (!heading) {
      item.setAttribute(
        'aria-selected',
        String(this.tree.state.selection.some((target) => treeKey(target) === key)),
      );
      item.setAttribute('aria-disabled', String(row.effectiveHidden));
      item.addEventListener('pointerenter', () => this.preview(row.target));
    }
    const arrow = document.createElement('button');
    arrow.type = 'button';
    arrow.className = 'golf-assembly-chevron';
    arrow.textContent = row.children.length ? (open ? '▾' : '▸') : '';
    arrow.setAttribute('aria-label', `${open ? 'Collapse' : 'Expand'} ${row.name}`);
    arrow.disabled = !row.children.length;
    arrow.addEventListener('click', () => this.toggle(key));
    const name = document.createElement('span');
    name.className = 'golf-assembly-name';
    name.textContent = row.name;
    item.title = row.effectiveHidden && !row.hidden ? 'Hidden by parent or style' : row.name;
    const count = document.createElement('span');
    count.className = 'golf-assembly-count';
    count.textContent = row.count > 1 ? String(row.count) : '';
    item.append(arrow, name);
    if (row.marks.length) {
      const marks = document.createElement('span');
      marks.className = 'golf-assembly-marks';
      for (const mark of row.marks) {
        const span = document.createElement('span');
        span.className = 'golf-assembly-mark';
        span.dataset.mark = mark.kind;
        span.textContent = mark.text ?? mark.kind;
        if (mark.title) span.title = mark.title;
        marks.append(span);
      }
      item.dataset.marks = row.marks.map((mark) => mark.kind).join(' ');
      item.append(marks);
    }
    item.append(count);
    if (!heading) {
      item.addEventListener('click', (event) => {
        if ((event.target as Element).closest('button')) return;
        this.selectRow(row.target, key, event.shiftKey, event.ctrlKey || event.metaKey);
      });
      const eye = document.createElement('button');
      eye.type = 'button';
      eye.className = 'golf-assembly-eye';
      eye.innerHTML =
        '<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><path d="M2 12s4-6 10-6 10 6 10 6-4 6-10 6S2 12 2 12Z"/><circle cx="12" cy="12" r="2.5"/>' +
        (row.hidden ? '<path d="M3 21 21 3"/>' : '') +
        '</svg>';
      eye.setAttribute('aria-label', `${row.hidden ? 'Show' : 'Hide'} ${row.name}`);
      eye.setAttribute('aria-pressed', String(row.hidden));
      eye.addEventListener('click', () => {
        this.focusKey = key;
        this.tree.hide(row.target, !row.hidden);
      });
      const isolated = treeKey(this.tree.isolated ?? { model: '' }) === key;
      const isolate = document.createElement('button');
      isolate.type = 'button';
      isolate.className = 'golf-assembly-isolate';
      isolate.innerHTML =
        '<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><path d="M3 7V5a2 2 0 0 1 2-2h2M17 3h2a2 2 0 0 1 2 2v2M21 17v2a2 2 0 0 1-2 2h-2M7 21H5a2 2 0 0 1-2-2v-2"/><rect x="8" y="8" width="8" height="8" rx="1"/></svg>';
      isolate.setAttribute(
        'aria-label',
        `${isolated ? 'Show all, not only' : 'Isolate'} ${row.name}`,
      );
      isolate.title = isolate.getAttribute('aria-label') ?? '';
      isolate.setAttribute('aria-pressed', String(isolated));
      isolate.addEventListener('click', () => {
        this.focusKey = key;
        this.tree.isolate(isolated ? null : row.target);
      });
      item.append(eye, isolate);
    } else name.addEventListener('click', () => this.toggle(key));
    item.addEventListener('focusin', () => {
      if (this.focusKey !== key) {
        this.items()
          .find((candidate) => candidate.dataset.key === this.focusKey)
          ?.setAttribute('tabindex', '-1');
      }
      this.focusKey = key;
      item.tabIndex = 0;
    });
    parent.append(item);
    if (row.children.length) {
      const children = document.createElement('div');
      children.setAttribute('role', 'group');
      children.hidden = !open;
      for (const child of row.children) this.add(child, children, level + 1);
      parent.append(children);
    }
  }

  private selectRow(target: TreeTarget, key: string, shift: boolean, add: boolean): void {
    this.focusKey = key;
    if (shift && this.anchorKey) {
      const visible = this.items().filter((item) => item.dataset.model);
      const start = visible.findIndex((item) => item.dataset.key === this.anchorKey);
      const end = visible.findIndex((item) => item.dataset.key === key);
      if (start >= 0 && end >= 0) {
        this.tree.select(target, {
          range: visible
            .slice(Math.min(start, end), Math.max(start, end) + 1)
            .flatMap((item) => this.find(this.tree.rows, item.dataset.key ?? '')?.target ?? []),
        });
      } else this.tree.select(target);
    } else if (add) this.tree.select(target, { add: true });
    else {
      // A plain click on the only selected row clears it; on any other row, selects that row alone.
      const selection = this.tree.state.selection;
      const only = selection.length === 1 && treeKey(selection[0]) === key;
      this.tree.select(only ? null : target);
    }
    if (!shift) this.anchorKey = key;
    this.items()
      .find((item) => item.dataset.key === key)
      ?.focus({ preventScroll: true });
  }

  private toggle(key: string): void {
    this.focusKey = key;
    if (this.collapsed.has(key)) this.collapsed.delete(key);
    else this.collapsed.add(key);
    this.refresh(true);
    this.items()
      .find((item) => item.dataset.key === key)
      ?.focus({ preventScroll: true });
  }

  private keydown(event: KeyboardEvent): void {
    const items = this.items();
    const active = document.activeElement as HTMLElement;
    const item = active.closest<HTMLElement>('[role="treeitem"]');
    const index = item ? items.indexOf(item) : -1;
    if (!item || index < 0) return;
    const key = item.dataset.key ?? '';
    this.focusKey = key;
    const row = this.find(this.tree.rows, key);
    if (!row) return;
    const move = (next: HTMLElement | undefined) => {
      if (!next) return;
      item.tabIndex = -1;
      next.tabIndex = 0;
      next.focus();
    };
    switch (event.key) {
      case 'ArrowDown':
        move(items[index + 1]);
        break;
      case 'ArrowUp':
        move(items[index - 1]);
        break;
      case 'ArrowRight':
        if (row.children.length && this.collapsed.has(key)) this.toggle(key);
        else move(items[index + 1]);
        break;
      case 'ArrowLeft':
        if (row.children.length && !this.collapsed.has(key)) this.toggle(key);
        else
          move(
            items
              .slice(0, index)
              .reverse()
              .find(
                (candidate) =>
                  candidate.getAttribute('aria-level') ===
                  String(Number(item.getAttribute('aria-level')) - 1),
              ),
          );
        break;
      case 'Enter':
        if (row.target.model)
          this.selectRow(row.target, key, event.shiftKey, event.ctrlKey || event.metaKey);
        else this.toggle(key);
        break;
      case ' ':
      case 'h':
      case 'H':
        if (row.target.model) {
          item.focus({ preventScroll: true });
          this.tree.hide(row.target, !row.hidden);
        }
        break;
      case 'i':
      case 'I':
        if (row.target.model) {
          const isolated = treeKey(this.tree.isolated ?? { model: '' }) === key;
          this.tree.isolate(isolated ? null : row.target);
        }
        break;
      case 'Escape':
        this.tree.select(null);
        this.preview(null);
        break;
      default:
        return;
    }
    event.preventDefault();
    event.stopPropagation();
  }

  private find(rows: readonly TreeRow[], key: string): TreeRow | undefined {
    for (const row of rows) {
      if (treeKey(row.target) === key) return row;
      const child = this.find(row.children, key);
      if (child) return child;
    }
    return undefined;
  }

  dispose(): void {
    this.preview(null);
    this.element.remove();
  }
}
