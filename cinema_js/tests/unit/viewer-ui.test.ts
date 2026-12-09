// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { GroupColour } from '../../src/api/groups.ts';
import { References } from '../../src/api/references.ts';
import { OverlayControls } from '../../src/ui/controls.ts';
import { ControlsHint } from '../../src/ui/controls-hint.ts';
import { GroupDots } from '../../src/ui/group-dots.ts';
import { ReferenceBadges } from '../../src/ui/reference-badges.ts';

// The unit runner has no browser. These elements implement the DOM operations the widgets use.
class Element {
  className = '';
  dataset: Record<string, string> = {};
  style = Object.assign(
    {
      setProperty(key: string, value: string) {
        this[key] = value;
      },
      removeProperty(key: string) {
        delete this[key];
      },
    },
    {},
  ) as Record<string, string> & {
    setProperty(key: string, value: string): void;
    removeProperty(key: string): void;
  };
  classList = {
    add: (...names: string[]) => {
      this.className = [...new Set([...this.className.split(' ').filter(Boolean), ...names])].join(
        ' ',
      );
    },
    remove: (name: string) => {
      this.className = this.className
        .split(' ')
        .filter((part) => part !== name)
        .join(' ');
    },
  };
  get ownerDocument() {
    return globalThis.document;
  }
  getRootNode() {
    return globalThis.document;
  }
  getBoundingClientRect() {
    return { left: 0, right: 208, top: 0, bottom: 208, width: 208, height: 208 };
  }
  querySelector(_selector: string): Element | null {
    return null;
  }
  prepend(child: Element) {
    this.append(child);
  }
  textContent = '';
  hidden = false;
  type = '';
  children: Element[] = [];
  parent: Element | null = null;
  get firstElementChild() {
    return this.children[0] ?? null;
  }
  attributes: Record<string, string> = {};
  listeners = new Map<string, Array<() => void>>();
  append(...children: Element[]) {
    for (const child of children) {
      child.remove();
      this.children.push(child);
      child.parent = this;
    }
  }
  replaceChildren(...children: Element[]) {
    for (const child of this.children) child.parent = null;
    this.children = [];
    this.append(...children);
  }
  remove() {
    if (this.parent) this.parent.children = this.parent.children.filter((child) => child !== this);
    this.parent = null;
  }
  setAttribute(key: string, value: string) {
    this.attributes[key] = value;
  }
  getAttribute(key: string) {
    return this.attributes[key] ?? null;
  }
  addEventListener(key: string, listener: () => void) {
    const list = this.listeners.get(key) ?? [];
    list.push(listener);
    this.listeners.set(key, list);
  }
  click() {
    for (const listener of this.listeners.get('click') ?? []) listener();
  }
  find(name: string): Element[] {
    return [
      ...(this.className.split(' ').includes(name) ? [this] : []),
      ...this.children.flatMap((child) => child.find(name)),
    ];
  }
}
function dom(run: (holder: HTMLElement, root: Element) => void) {
  const old = globalThis.document;
  const oldStyle = globalThis.getComputedStyle;
  (globalThis as { document: unknown }).document = {
    createElement: () => new Element(),
    createElementNS: () => new Element(),
    head: new Element(),
  };
  (globalThis as { getComputedStyle: unknown }).getComputedStyle = () => ({
    getPropertyValue: () => '',
    colorScheme: 'light',
  });
  try {
    const root = new Element();
    run(root as unknown as HTMLElement, root);
  } finally {
    (globalThis as { document: unknown }).document = old;
    (globalThis as { getComputedStyle: unknown }).getComputedStyle = oldStyle;
  }
}

test('dots appear after the first selection and pick the group', () =>
  dom((holder, root) => {
    let group: GroupColour = 'orange';
    let selected = false;
    const dots = new GroupDots(
      holder,
      () => group,
      (colour) => {
        group = colour;
        dots.update();
      },
      () => selected,
    );
    assert.equal(root.find('golf-group-dots')[0].hidden, false);
    assert.equal(root.find('golf-group-dots')[0].children[0].style.display, 'none');
    selected = true;
    dots.update();
    const buttons = root.find('golf-group-dots')[0].children.slice(0, 3);
    assert.deepEqual(
      buttons.map((button) => button.dataset.colour),
      ['orange', 'green', 'blue'],
    );
    buttons[1].click();
    assert.equal(group, 'green');
    assert.equal(buttons[1].getAttribute('aria-pressed'), 'true');
    assert.equal(root.find('golf-group-dots')[0].hidden, false);
    dots.dispose();
  }));

test('badges list kinds and an X removes them, the next badge takes the top', () =>
  dom((holder, root) => {
    const references = new References();
    const badges = new ReferenceBadges(holder, references);
    references.add({ kind: 'point', colour: 'orange', at: [0, 0, 0] });
    references.add({ kind: 'axis', colour: 'green', anchor: [0, 0, 0], direction: [0, 0, 1] });
    const rows = root.find('golf-reference-badge');
    assert.equal(rows.length, 2);
    assert.equal(rows[0].children[0].textContent, 'points 1');
    assert.equal(rows[0].style['--golf-reference-colour'].length > 0, true);
    assert.equal(rows[0].children[1].getAttribute('aria-label'), 'Remove orange points');
    assert.equal(rows[1].children[0].textContent, 'axes 1');
    assert.equal(rows[1].children[1].getAttribute('aria-label'), 'Remove green axes');
    rows[0].children[1].click();
    assert.equal(root.find('golf-reference-badge').length, 1);
    assert.equal(root.find('golf-reference-badge')[0], rows[1]);
    assert.equal(root.find('golf-reference-badge')[0].style.transform, 'translateY(30px)');
    badges.dispose();
  }));

test('the fallback wheel has a references path next to measurement', () =>
  dom((holder, root) => {
    const canvas = new Element();
    const controls = new OverlayControls(
      holder,
      canvas as unknown as HTMLCanvasElement,
      () => undefined,
      () => {},
      () => {},
    );
    const toolbar = root.find('golf-cube-toolbar')[0];
    const paths = toolbar.children.map((child) => child.dataset.tool);
    assert.deepEqual(paths, ['theme', 'hidden-edges', 'measurement', 'references']);
    const reference = root
      .find('golf-cube-tool')
      .find((child) => child.getAttribute('aria-label') === 'References');
    assert.ok(reference);
    controls.dispose();
  }));

test('the hint follows the scheme and tool', () =>
  dom((holder, root) => {
    const hint = new ControlsHint(holder);
    const rows = () => root.find('golf-controls-hint')[0].children.map((row) => row.textContent);
    hint.update('select', false);
    assert.deepEqual(rows().slice(0, 3), [
      'Click: Select face',
      'Click + drag: Multi-select',
      'Shift + Click: Modify selection',
    ]);
    hint.setBoxDrag(true);
    assert.deepEqual(rows(), [
      'Shift: Add to selection',
      'Ctrl: Inclusive select',
      'Alt: X-ray select',
    ]);
    hint.setBoxDrag(false);
    assert.equal(rows()[0], 'Click: Select face');
    hint.update('select', true);
    assert.deepEqual(rows().slice(0, 5), [
      'Click: Place point',
      'Shift + Click: Chain points',
      'Ctrl: Snap to edge',
      'Alt: Place surface normal datum',
      'Alt + Shift: Place plane datum',
    ]);
    hint.update('select', false, true, true);
    assert.deepEqual(rows().slice(0, 4), [
      'Click: Measure face',
      'Click again: Compare two faces',
      'Drag: Orbit',
      'Esc: Exit measure tool',
    ]);
    hint.setBoxDrag(true);
    assert.equal(rows()[0], 'Click: Measure face');
    hint.setBoxDrag(false);
    hint.update('default', false);
    assert.ok(rows().includes('Left drag: Orbit'));
    hint.update('select', false, false);
    assert.ok(!rows().includes('Click: Select face'));
    const extra = hint.add({ keys: 'Ctrl + C', text: 'copy selection', highlight: true });
    assert.equal(rows().at(-1), 'Ctrl + C: copy selection');
    assert.equal(
      root.find('golf-controls-hint')[0].children.at(-1)?.style.color,
      'var(--golf-primary, #d35436)',
    );
    extra.set({ text: 'copy faces' });
    assert.equal(rows().at(-1), 'Ctrl + C: copy faces');
    extra.remove();
    assert.ok(!rows().includes('Ctrl + C: copy faces'));
    hint.dispose();
  }));
