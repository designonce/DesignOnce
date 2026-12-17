// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { AssemblyTree } from '../../src/api/assembly-tree.ts';
import { createBindings } from '../../src/api/bindings.ts';
import type { GroupColour } from '../../src/api/groups.ts';
import type { Model } from '../../src/api/model.ts';
import { ReferenceStore } from '../../src/api/reference-store.ts';
import { AssemblyTreePanel } from '../../src/ui/assembly-tree.ts';
import { OverlayControls } from '../../src/ui/controls.ts';
import { ControlsHint, describeBindings } from '../../src/ui/controls-hint.ts';
import { EDGE_ICONS, SECTION_ICON, THEME_ICONS } from '../../src/ui/cube-icons.ts';
import { GroupDots } from '../../src/ui/group-dots.ts';
import { ReferenceBadges } from '../../src/ui/reference-badges.ts';
import { RevisionControl } from '../../src/ui/revisions.ts';
import { bindWheelHover } from '../../src/ui/wheel-hover.ts';

// The unit runner has no browser. These elements implement the DOM operations the widgets use.
class Element {
  className = '';
  dataset: Record<string, string> = {};
  style = Object.assign(
    {
      setProperty(this: Record<string, string>, key: string, value: string) {
        this[key] = value;
      },
      removeProperty(this: Record<string, string>, key: string) {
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
    toggle: (name: string, on: boolean) => {
      if (on) this.classList.add(name);
      else this.classList.remove(name);
      return on;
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
  querySelectorAll(selector: string): Element[] {
    if (selector === '[role="treeitem"]')
      return this.walk().filter((element) => element.getAttribute('role') === 'treeitem');
    if (selector === '[data-tree-hover]')
      return this.walk().filter((element) => element.dataset.treeHover === 'true');
    return [];
  }
  private walk(): Element[] {
    return this.children.flatMap((child) => [child, ...child.walk()]);
  }
  contains(element: Element | null): boolean {
    return element !== null && (element === this || this.walk().includes(element));
  }
  get offsetParent(): Element | null {
    if (this.hidden || this.parent?.hidden) return null;
    return this.parent?.offsetParent ?? this;
  }
  focus() {
    (globalThis.document as unknown as { activeElement: Element }).activeElement = this;
  }
  closest(selector: string): Element | null {
    return selector === '.golf-view-cube' && this.className.split(' ').includes('golf-view-cube')
      ? this
      : (this.parent?.closest(selector) ?? null);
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
  toggleAttribute(key: string, on: boolean) {
    if (on) this.attributes[key] = '';
    else delete this.attributes[key];
  }
  removeAttribute(key: string) {
    delete this.attributes[key];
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
function dom(run: (holder: HTMLElement, root: Element) => void | Promise<void>) {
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
  const restore = () => {
    (globalThis as { document: unknown }).document = old;
    (globalThis as { getComputedStyle: unknown }).getComputedStyle = oldStyle;
  };
  try {
    const root = new Element();
    const result = run(root as unknown as HTMLElement, root);
    if (result instanceof Promise) return result.finally(restore);
    restore();
  } catch (error) {
    restore();
    throw error;
  }
}

test('section button toggles the user section without opening a panel', () =>
  dom((holder, root) => {
    const controls = new OverlayControls(
      holder,
      {} as HTMLCanvasElement,
      () => {},
      () => {},
    );
    let on = false;
    controls.setSectionUi({
      state: () => ({ section: null, userOn: on, bounds: null, pivot: [0, 0, 0] }),
      toggle: () => {
        on = !on;
        controls.refreshSectionUi();
        return true;
      },
      edit: () => {},
    });
    assert.equal(root.find('golf-section-panel').length, 0);
    controls.section.click();
    assert.equal(controls.section.getAttribute('aria-pressed'), 'true');
    controls.section.click();
    assert.equal(controls.section.getAttribute('aria-pressed'), 'false');
    controls.dispose();
  }));

test('the viewer cursor rule includes tools and overrides their inline cursor styles', () =>
  dom((holder) => {
    const controls = new OverlayControls(
      holder,
      {} as HTMLCanvasElement,
      () => undefined,
      () => {},
    );
    const head = holder.ownerDocument.head as unknown as Element;
    assert.match(
      head.children[0].textContent,
      /\.golf-viewer-ui\.golf-no-cursor, \.golf-viewer-ui\.golf-no-cursor \* \{cursor:none !important\}/,
    );
    controls.dispose();
  }));

test('reference choices use outer SVG hits below the cube, pressed buttons and tool lifetime', () =>
  dom((holder, root) => {
    const controls = new OverlayControls(
      holder,
      {} as HTMLCanvasElement,
      () => {},
      () => {},
    );
    let kind: 'point' | 'axis' | 'plane' = 'point';
    controls.onReferenceChoice = (choice) => {
      kind = choice;
      controls.setReferenceChoices(true, kind);
    };
    controls.setReferenceChoices(true, kind);
    const ring = root.find('golf-reference-ring')[0];
    assert.equal(ring.parent, root);
    const buttons = root.find('golf-reference-choice');
    assert.equal(buttons[0].getAttribute('aria-pressed'), 'true');
    assert.ok(Number.parseFloat(buttons[1].style.top) + 13 > 208);
    const tool = root.find('golf-cube-toolbar')[0].children[1].getAttribute('d') ?? '';
    const reference = ring.children[0].children[1].getAttribute('d') ?? '';
    const arc = (d: string) => {
      const match = /M([\d.,-]+) A([\d.]+) \2 0 0 1 ([\d.,-]+) L[\d.,-]+ A([\d.]+) \4/.exec(d);
      assert.ok(match, d);
      const [x, y] = match[1].split(',').map(Number);
      const [endX, endY] = match[3].split(',').map(Number);
      const radius = Number(match[2]);
      const start = Math.atan2(y - 104, x - 104);
      const end = Math.atan2(endY - 104, endX - 104);
      return { length: radius * (end - start), thickness: radius - Number(match[4]) };
    };
    assert.ok(Math.abs(arc(tool).length - arc(reference).length) < 0.01);
    assert.equal(arc(tool).thickness, arc(reference).thickness);
    assert.match(reference, /A130 130/);
    assert.match(buttons[1].style.left, /px/);
    ring.children[0].children[1].click();
    assert.equal(kind, 'axis');
    assert.equal(buttons[1].getAttribute('aria-pressed'), 'true');
    buttons[2].focus();
    buttons[2].click();
    assert.equal(kind, 'plane');
    controls.setReferenceChoices(false, 'point');
    assert.equal(ring.hidden, true);
    controls.setReferenceChoices(true, 'point');
    assert.equal(buttons[0].getAttribute('aria-pressed'), 'true');
    controls.dispose();
  }));

test('wheel segment and icon share pointer hover and keyboard focus', () => {
  const button = Object.assign(new Element(), { matches: () => true });
  const path = new Element();
  bindWheelHover(
    button as unknown as HTMLButtonElement,
    path as unknown as SVGPathElement,
    new AbortController().signal,
  );
  const fire = (element: Element, type: string) => {
    for (const listener of element.listeners.get(type) ?? []) listener();
  };
  for (const hovered of [button, path]) {
    fire(hovered, 'pointerenter');
    assert.equal(button.getAttribute('data-hover'), '');
    assert.equal(path.getAttribute('data-hover'), '');
    fire(hovered, 'pointerleave');
    assert.equal(button.getAttribute('data-hover'), null);
    assert.equal(path.getAttribute('data-hover'), null);
  }
  fire(button, 'focus');
  assert.equal(path.getAttribute('data-focus'), '');
  fire(button, 'blur');
  assert.equal(path.getAttribute('data-focus'), null);
});

test('wheel icons distinguish the crescent, cut plane and edge modes', () => {
  assert.match(THEME_ICONS.dark, /stroke-width="1\.6" d="M20 15\.5A8\.5 8\.5/);
  assert.match(SECTION_ICON, /stroke-dasharray="2\.5 2" d="M10 3H3v18h7"/);
  assert.match(SECTION_ICON, /d="M12 1v22"/);
  assert.match(SECTION_ICON, /d="M14 3h7v18h-7"/);
  assert.doesNotMatch(EDGE_ICONS.visible, /stroke-dasharray/);
  assert.match(EDGE_ICONS.hidden, /stroke-dasharray="2\.5 2"/);
  assert.match(EDGE_ICONS.wireframe, /<g stroke-width="1\.3">/);
  assert.doesNotMatch(EDGE_ICONS.wireframe, /stroke-dasharray/);
});

test('tree rows select from names, counts and empty space while retaining modifiers', () =>
  dom((holder, root) => {
    const target = { model: 'plate' };
    const selected: Array<{ target: unknown; options?: unknown }> = [];
    const tree = {
      state: { selected: null, selection: [], hidden: [] },
      rows: [
        {
          target,
          name: 'Plate',
          count: 2,
          hidden: false,
          effectiveHidden: false,
          children: [],
          marks: [{ kind: 'warning' }],
        },
      ],
      select: (next: unknown, options?: unknown) => selected.push({ target: next, options }),
    } as unknown as AssemblyTree;
    const panel = new AssemblyTreePanel(holder, tree, () => {});
    const row = root.find('golf-assembly-row')[0];
    const click = (target: Element, modifiers: Partial<MouseEvent> = {}) =>
      (row.listeners.get('click')?.[0] as unknown as (event: MouseEvent) => void)({
        target,
        shiftKey: false,
        ctrlKey: false,
        metaKey: false,
        ...modifiers,
      } as MouseEvent);
    click(root.find('golf-assembly-count')[0]);
    click(row, { ctrlKey: true });
    assert.deepEqual(selected, [
      { target, options: undefined },
      { target, options: { add: true } },
    ]);
    panel.dispose();
  }));

test('the tree eye updates after a queued refresh, and later reads external visibility', () =>
  dom(async (holder, root) => {
    let hidden = false;
    let panel: AssemblyTreePanel;
    const tree = {
      state: { selected: null, selection: [], hidden: [] },
      get rows() {
        return [
          {
            target: { model: 'plate' },
            name: 'Plate',
            count: 0,
            hidden,
            effectiveHidden: hidden,
            children: [],
            marks: [],
          },
        ];
      },
      hide: (_target: unknown, value: boolean) => {
        hidden = value;
        queueMicrotask(() => panel.refresh());
      },
    } as unknown as AssemblyTree;
    panel = new AssemblyTreePanel(holder, tree, () => {});
    root.find('golf-assembly-eye')[0].click();
    assert.equal(root.find('golf-assembly-eye')[0].getAttribute('aria-pressed'), 'false');
    await Promise.resolve();
    assert.equal(root.find('golf-assembly-eye')[0].getAttribute('aria-pressed'), 'true');
    hidden = false;
    panel.refresh();
    assert.equal(root.find('golf-assembly-eye')[0].getAttribute('aria-pressed'), 'false');
    panel.dispose();
  }));

test('tree refresh keeps scroll position, and surface hover marks the closest visible row', () =>
  dom((holder, root) => {
    const leaf = {
      target: { model: 'plate', path: '/0' },
      name: 'Leaf',
      count: 1,
      hidden: false,
      effectiveHidden: false,
      children: [],
      marks: [],
    };
    const rows = [
      {
        target: { model: 'plate' },
        name: 'Plate',
        count: 1,
        hidden: false,
        effectiveHidden: false,
        children: [leaf],
        marks: [],
      },
    ];
    const tree = {
      state: { selected: null, selection: [], hidden: [] },
      rows,
      isolated: null,
    } as unknown as AssemblyTree;
    const panel = new AssemblyTreePanel(holder, tree, () => {});
    const list = root.find('golf-assembly-list')[0];
    (list as Element & { scrollTop: number }).scrollTop = 37;
    panel.setHover(leaf.target);
    assert.equal(root.find('golf-assembly-row')[1].dataset.treeHover, 'true');
    root.find('golf-assembly-chevron')[0].click();
    assert.equal(root.find('golf-assembly-row')[0].dataset.treeHover, 'true');
    assert.equal((list as Element & { scrollTop: number }).scrollTop, 37);
    panel.setHover(null);
    assert.equal(root.find('golf-assembly-row')[0].dataset.treeHover, undefined);
    panel.dispose();
  }));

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

test('group dots hide and restore their inline flex display on existing and later widgets', () =>
  dom((holder, root) => {
    let group: GroupColour = 'orange';
    for (let i = 0; i < 2; i++) {
      const dots = new GroupDots(
        holder,
        () => group,
        (next) => {
          group = next;
        },
        () => true,
      );
      dots.setVisible(false);
      assert.equal(root.find('golf-group-dots')[0].style.display, 'none');
      dots.update();
      (dots.element.children[1] as unknown as Element).click();
      assert.equal(group, 'green');
      dots.setVisible(true);
      assert.equal(root.find('golf-group-dots')[0].style.display, 'flex');
      dots.dispose();
    }
  }));

test('the group dots contain no Box select button', () =>
  dom((holder, root) => {
    const dots = new GroupDots(
      holder,
      () => 'orange',
      () => {},
      () => false,
    );
    const buttons = root.find('golf-group-dots')[0].children;
    assert.equal(buttons.length, 3);
    assert.ok(buttons.every((button) => button.dataset.control !== 'box-select'));
    dots.dispose();
  }));

test('badges list kinds and an X removes them, the next badge takes the top', () =>
  dom((holder, root) => {
    const owner = { session: Symbol(), incarnation: Symbol() };
    const store = new ReferenceStore(
      () => {},
      () => ({ name: 'shown' }) as Model,
    );
    const badges = new ReferenceBadges(holder, store);
    store.add(owner, { kind: 'point', model: 'shown', group: 'orange', at: [0, 0, 0] });
    store.add(owner, {
      kind: 'axis',
      model: 'shown',
      group: 'green',
      anchor: [0, 0, 0],
      direction: [0, 0, 1],
    });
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

test('measurement cancels without clearing the shared selection', () =>
  dom((holder) => {
    const controls = new OverlayControls(
      holder,
      new Element() as unknown as HTMLCanvasElement,
      () => {},
      () => {},
    );
    controls.show(true);
    controls.setActive(true);
    controls.setSelection([]);
    assert.equal(controls.cancelMeasure(), true);
    assert.equal(controls.cancelMeasure(), false);
    controls.setSelection([]);
    controls.dispose();
  }));

test('Escape in the measurement panel closes it without taking button or editable keys', () =>
  dom((holder, root) => {
    const controls = new OverlayControls(
      holder,
      new Element() as unknown as HTMLCanvasElement,
      () => {},
      () => {},
    );
    controls.show(true);
    controls.setActive(true);
    const panel = root
      .find('golf-inspection')
      .find((p) => p.getAttribute('aria-label') === 'Surface inspection');
    assert.ok(panel);
    const button = panel.children[0].children[1];
    const send = (key: string, target: Element) => {
      let prevented = false;
      let stopped = false;
      for (const listener of panel.listeners.get('keydown') ?? [])
        (listener as (event: unknown) => void)({
          key,
          target,
          preventDefault() {
            prevented = true;
          },
          stopPropagation() {
            stopped = true;
          },
        });
      return { prevented, stopped };
    };
    assert.equal(send('Enter', button).prevented, false);
    assert.equal(send(' ', button).prevented, false);
    assert.equal(controls.measuring, true);
    const originalHTMLElement = globalThis.HTMLElement;
    (globalThis as { HTMLElement: unknown }).HTMLElement = Element;
    try {
      (button as Element & { isContentEditable: boolean }).isContentEditable = true;
      assert.equal(send('Escape', button).prevented, false);
      assert.equal(controls.measuring, true);
      (button as Element & { isContentEditable: boolean }).isContentEditable = false;
      assert.deepEqual(send('Escape', button), { prevented: true, stopped: true });
    } finally {
      (globalThis as { HTMLElement: unknown }).HTMLElement = originalHTMLElement;
    }
    assert.equal(controls.measuring, false);
    controls.dispose();
  }));

test('measurement inspects once on activation and reports unsupported picks without losing results', async () => {
  const pending: Array<{ resolve(value: unknown): void; picks: unknown[] }> = [];
  let root!: Element;
  let controls!: OverlayControls;
  await dom(async (holder, element) => {
    root = element;
    controls = new OverlayControls(
      holder,
      new Element() as unknown as HTMLCanvasElement,
      () => {},
      () => {},
    );
    controls.setInspector(
      (picks) =>
        new Promise((resolve) => {
          pending.push({ resolve, picks });
        }),
    );
    controls.show(true);
    const picks = [
      { model: 'part', path: '/0', entityId: 'Face(1v1)' },
      { model: 'part', path: '/0', entityId: 'Cap:section' },
      { model: 'part', path: '/0', entityId: 'Mark(1)' },
    ];
    controls.setSelection(picks);
    controls.onActiveChange = () => controls.setSelection([...picks]);
    controls.setActive(true);
    assert.equal(pending.length, 1, 'activation callback must not duplicate inspection');
    assert.deepEqual(pending[0].picks, [picks[0]], 'only measurable picks reach the kernel');
    controls.setSelection([...picks], true);
    assert.equal(pending.length, 2, 'a changed model forces a fresh request');
    const item = {
      selection: 0,
      kind: 'Plane',
      basis: [],
      measurements: [
        { field: 'Area', value: 4, unit: 'mm²', status: 'Complete', sources: [0], witnesses: [] },
      ],
    };
    pending[1].resolve({ items: [item], pairs: [], totals: [], diagnostics: [] });
    await Promise.resolve();
    assert.ok(
      root.find('golf-inspection-row').length > 0,
      `the face still has results: ${root.find('golf-measurement-status')[0].textContent}`,
    );
    assert.match(root.find('golf-measurement-status')[0].textContent, /Cap:section.*Mark\(1\)/);
    pending[0].resolve({ items: [], pairs: [], totals: [], diagnostics: [] });
    await Promise.resolve();
    assert.ok(root.find('golf-inspection-row').length > 0, 'stale replies cannot erase results');
    controls.dispose();
  });
});

test('cancelled measurement ignores late inspection replies and errors', async () => {
  const pending: Array<{ resolve(value: unknown): void; reject(error: Error): void }> = [];
  let controls!: OverlayControls;
  let root!: Element;
  dom((holder, element) => {
    root = element;
    controls = new OverlayControls(
      holder,
      new Element() as unknown as HTMLCanvasElement,
      () => {},
      () => {},
    );
    controls.setInspector(
      () =>
        new Promise((resolve, reject) => {
          pending.push({ resolve, reject });
        }),
    );
    controls.show(true);
    controls.setActive(true);
    controls.setSelection([{ model: 'part', path: '/0', entityId: 'Face(1v1)' }]);
    assert.equal(pending.length, 1);
    assert.equal(controls.cancelMeasure(), true);
  });
  pending[0].resolve({ diagnostics: [], measurements: [] });
  await Promise.resolve();
  assert.equal(root.find('golf-inspection-row').length, 0);
  assert.equal(root.find('golf-measurement-status')[0].textContent, '');
  let disposedStatus!: Element;
  dom((holder, element) => {
    // A new instance tests disposal while the request is still running.
    root = element;
    controls = new OverlayControls(
      holder,
      new Element() as unknown as HTMLCanvasElement,
      () => {},
      () => {},
    );
    controls.setInspector(
      () =>
        new Promise((resolve, reject) => {
          pending.push({ resolve, reject });
        }),
    );
    controls.show(true);
    controls.setActive(true);
    controls.setSelection([{ model: 'part', path: '/0', entityId: 'Face(1v1)' }]);
    disposedStatus = root.find('golf-measurement-status')[0];
    controls.dispose();
  });
  pending[1].reject(new Error('late failure'));
  await Promise.resolve();
  assert.equal(root.find('golf-inspection-row').length, 0);
  assert.equal(disposedStatus.textContent, '');
});

test('the fallback wheel has a references path next to measurement', () =>
  dom((holder, root) => {
    const canvas = new Element();
    const controls = new OverlayControls(
      holder,
      canvas as unknown as HTMLCanvasElement,
      () => {},
      () => {},
    );
    const toolbar = root.find('golf-cube-toolbar')[0];
    const paths = toolbar.children.map((child) => child.dataset.tool);
    assert.deepEqual(paths, ['theme', 'hidden-edges', 'measurement', 'references', 'section']);
    const reference = root
      .find('golf-cube-tool')
      .find((child) => child.getAttribute('aria-label') === 'References');
    assert.ok(reference);
    controls.dispose();
  }));

test('fallback cube buttons request one widget action per activation', () =>
  dom((holder, root) => {
    const actions: string[] = [];
    const controls = new OverlayControls(
      holder,
      new Element() as unknown as HTMLCanvasElement,
      () => {},
      (theme) => actions.push(`theme:${theme}`),
    );
    controls.show(true, undefined, {
      move: () => actions.push('move'),
      roll: (degrees) => actions.push(`roll:${degrees}`),
      home: () => actions.push('home'),
      homeStep: () => 'orientation',
    });
    const home = root.find('golf-cube-home')[0];
    const rollLeft = root.find('golf-cube-roll-left')[0];
    const rollRight = root.find('golf-cube-roll-right')[0];
    const theme = root.find('golf-cube-tool')[0];
    home.click();
    rollLeft.click();
    rollRight.click();
    theme.click();
    assert.deepEqual(actions, ['home', 'roll:-45', 'roll:45', 'theme:dark']);
    assert.equal(home.getAttribute('aria-label'), 'Reset Orientation');
    controls.dispose();
  }));

test('measurement button requests a tool action before changing state', () =>
  dom((holder) => {
    const controls = new OverlayControls(
      holder,
      new Element() as unknown as HTMLCanvasElement,
      () => {},
      () => {},
    );
    controls.show(true);
    const requests: boolean[] = [];
    controls.onMeasureRequest = (on) => requests.push(on);
    controls.measure.click();
    assert.deepEqual(requests, [true]);
    assert.equal(controls.measuring, false);
    controls.setActive(true);
    controls.measure.click();
    assert.deepEqual(requests, [true, false]);
    assert.equal(controls.measuring, true);
    controls.dispose();
  }));

test('effective hints describe remapped modes and remove stale labels', () =>
  dom((holder, root) => {
    const bindings = createBindings(() => {});
    const hint = new ControlsHint(holder);
    const rows = () => root.find('golf-controls-hint')[0].children.map((row) => row.textContent);
    bindings.mouseButtons.LEFT_MIDDLE = 'orbit';
    hint.update(true, true, false, true, 'other', bindings.effectiveBindings);
    assert.ok(rows().some((row) => row.includes('Point / Axis / Plane')));
    assert.ok(!rows().some((row) => row.includes('Alt')));
    assert.ok(rows().some((row) => row.includes('Left + Middle drag')));
    bindings.keys = {
      Alt: null,
      z: [
        {
          phase: 'key',
          modifiers: { alt: true },
          context: 'reference',
          command: { action: 'setMode', mode: 'snap', activation: 'toggle' },
        },
      ],
    };
    hint.update(true, true, false, true, 'other', bindings.effectiveBindings);
    assert.ok(rows().some((row) => row.includes('z + Alt: Snap to edges')));
    assert.ok(!rows().some((row) => row.includes('Surface plane')));
    const copy = hint.add({ keys: 'Ctrl + C', text: 'Copy selection', highlight: true });
    copy.set({ keys: 'Cmd + C' });
    assert.equal(rows().at(-1), 'Cmd + C: Copy selection');
    copy.remove();
    assert.ok(!rows().some((row) => row.includes('Copy selection')));
    const described = describeBindings(bindings.effectiveBindings, 'reference');
    assert.ok(described.every((row) => row.ariaLabel.includes(row.text)));
    hint.dispose();
    bindings.dispose();
  }));

test('camera hints include combined modifiers and platform Meta chords', () =>
  dom((holder, root) => {
    const hint = new ControlsHint(holder);
    const bindings = createBindings(() => {});
    const rows = () => root.find('golf-controls-hint')[0].children.map((row) => row.textContent);
    bindings.mouseButtons.MIDDLE = [
      { phase: 'drag', modifiers: { shift: true, ctrl: true }, command: { action: 'orbit' } },
    ];
    hint.update(false, true, false, true, 'other', bindings.effectiveBindings);
    assert.ok(rows().includes('Shift + Ctrl + Middle drag: Orbit'));
    bindings.mouseButtons.MIDDLE = [
      { phase: 'drag', modifiers: { shift: true, meta: true }, command: { action: 'orbit' } },
    ];
    hint.update(false, true, false, true, 'macos', bindings.effectiveBindings);
    assert.ok(rows().includes('Shift + Cmd + Middle drag: Orbit'));
    assert.ok(!rows().includes('Shift + Ctrl + Middle drag: Orbit'));
    bindings.dispose();
    hint.dispose();
  }));

test('hints reject touch bindings and keep page rows in vertical order', () =>
  dom((holder, root) => {
    const bindings = createBindings(() => {});
    const hint = new ControlsHint(holder);
    const rows = () => root.find('golf-controls-hint')[0].children.map((row) => row.textContent);
    const copy = hint.add({ keys: 'Ctrl + C', text: 'Copy selection', highlight: true });
    hint.update(false, true, false, true, 'other', bindings.effectiveBindings);
    assert.ok(!rows().some((row) => /finger|long press/i.test(row ?? '')));
    assert.throws(
      () =>
        bindings.set({
          entries: {
            'custom/hold-box': {
              id: 'custom/hold-box',
              // @ts-expect-error Touch input cannot be configured as a binding.
              device: 'touch',
              phase: 'tap',
              context: 'selection',
              command: { action: 'selectFace' },
            },
          },
        }),
      /touch/,
    );
    assert.ok(!rows().some((row) => /finger|long press/i.test(row ?? '')));
    assert.equal(rows().at(-1), 'Ctrl + C: Copy selection');
    assert.ok(hint.element.style.cssText.includes('flex-direction:column'));
    assert.ok(hint.element.style.cssText.includes('text-align:left'));
    hint.update(false, true, false, true, 'other', bindings.effectiveBindings);
    assert.ok(!rows().some((row) => row.includes('long press')));
    assert.equal(rows().at(-1), 'Ctrl + C: Copy selection');
    copy.remove();
    assert.ok(!rows().some((row) => row?.includes('Copy selection')));
    hint.dispose();
    bindings.dispose();
  }));

test('the hint follows the current tool and effective bindings', () =>
  dom((holder, root) => {
    const hint = new ControlsHint(holder);
    const rows = () => root.find('golf-controls-hint')[0].children.map((row) => row.textContent);
    hint.update(false);
    assert.ok(rows().some((row) => row.includes('Left click: Select face')));
    assert.ok(rows().some((row) => row.includes('Shift + Left click: Select face')));
    hint.setBoxDrag(true);
    assert.ok(rows().some((row) => row.includes('Inclusive select')));
    assert.ok(rows().some((row) => row.includes('X-ray select')));
    hint.setBoxDrag(false);
    assert.ok(rows().some((row) => row.includes('Select face')));
    hint.update(true);
    assert.ok(rows().some((row) => row.includes('Place reference')));
    assert.ok(rows().some((row) => row.includes('Point / Axis / Plane')));
    hint.update(false, true, true);
    assert.ok(rows().some((row) => row.includes('Measure face')));
    hint.setBoxDrag(true);
    assert.ok(rows().some((row) => row.includes('Measure face')));
    hint.setBoxDrag(false);
    hint.update(false);
    assert.ok(rows().includes('Right drag: Orbit'));
    assert.ok(rows().includes('Shift + Right drag: Roll'));
    assert.ok(rows().includes('Middle drag: Pan'));
    assert.ok(!rows().some((row) => /finger|long press/i.test(row ?? '')));
    hint.update(false, false, false, true, 'macos', []);
    assert.ok(!rows().some((row) => row.includes('drag:')));
    hint.update(false, false, false, false, 'macos');
    assert.ok(
      !rows().some((row) => row.includes('drag: Orbit') || row.includes('drag: Pan')),
      'disabled camera controls have no camera drag rows',
    );
    hint.update(false, false);
    assert.ok(!rows().some((row) => row.includes('Select face')));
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

test('the revision slider shows labels, nodes on the track and region badges, nothing more', () =>
  dom((holder, root) => {
    const totals = { common: 100, removed: 12, added: 20, net: 8 };
    const pair = {
      common: [],
      removed: [],
      added: [],
      method: 'mesh' as const,
      fallback: null,
      deviation: 0.1,
      ignored: 0,
      totals,
    };
    const base = { model: 'a', path: '/0' };
    const moves: Array<[number, boolean]> = [];
    const shown: Array<[string, boolean]> = [];
    const compared: boolean[] = [];
    const control = new RevisionControl(
      holder,
      {
        stops: [
          { key: 'a', label: 'Rev A', objects: [], base },
          { key: 'b', label: 'Rev B', objects: [], base },
          { key: 'c', label: 'Rev C', objects: [], base },
        ],
        pairs: [pair, pair],
      },
      (position, commit) => moves.push([position, commit]),
      { added: true, removed: false, common: true },
      (region, on) => shown.push([region, on]),
      true,
      (on) => compared.push(on),
    );
    const panel = root.find('golf-revisions')[0];
    assert.deepEqual(
      panel.children.map((child) => child.className),
      ['golf-revisions-labels', 'golf-revisions-track', 'golf-revisions-legend'],
      'labels, then the track, then the badges',
    );
    const labels = root.find('golf-revisions-label');
    assert.deepEqual(
      labels.map((label) => label.textContent),
      ['Rev A', 'Rev B', 'Rev C'],
    );
    assert.equal(labels[0].style.left, '0', 'the first label starts at the left end');
    assert.equal(labels[2].style.right, '0', 'the last label ends at the right end');
    assert.equal(labels[1].style.transform, 'translateX(-50%)', 'a middle label is centred');
    const [range, ...nodes] = root.find('golf-revisions-track')[0].children;
    assert.equal(range.type, 'range');
    assert.equal(nodes.length, 3, 'one node per stop');
    assert.deepEqual(
      nodes.map((node) => node.style.left),
      [0, 0.5, 1].map((at) => `calc(6px + (100% - 12px) * ${at})`),
      'each node sits where the thumb centre reaches its stop',
    );

    // Badges: one per kind of region, showing the viewer's state and toggling it.
    const [toggle, ...others] = root.find('golf-revisions-toggle');
    assert.equal(others.length, 0);
    const badges = root.find('golf-revisions-badge').filter((badge) => badge !== toggle);
    assert.equal(
      root.find('golf-revisions-legend')[0].children.at(-1),
      toggle,
      'the comparison toggle is at the other end of the badges',
    );
    assert.deepEqual(
      badges.map((badge) => badge.children[1].textContent),
      ['Added', 'Removed', 'Shared'],
    );
    assert.ok(badges.every((badge) => badge.children[0].className === 'golf-revisions-swatch'));
    assert.deepEqual(
      badges.map((badge) => badge.getAttribute('aria-pressed')),
      ['true', 'false', 'true'],
    );
    badges[0].click();
    badges[1].click();
    badges[2].click();
    assert.deepEqual(shown, [
      ['added', false],
      ['removed', true],
      ['common', false],
    ]);
    assert.deepEqual(
      badges.map((badge) => badge.getAttribute('aria-pressed')),
      ['false', 'true', 'false'],
    );
    control.setRegions({ added: true, removed: true, common: false });
    assert.deepEqual(
      badges.map((badge) => badge.getAttribute('aria-pressed')),
      ['true', 'true', 'false'],
    );

    // The toggle turns the whole comparison off; then the slider and region badges are hidden.
    assert.equal(toggle.getAttribute('aria-pressed'), 'true');
    assert.equal(panel.dataset.shown, 'true');
    toggle.click();
    assert.deepEqual(compared, [false]);
    assert.equal(toggle.getAttribute('aria-pressed'), 'false');
    assert.equal(panel.dataset.shown, 'false');
    control.setShown(true);
    assert.equal(panel.dataset.shown, 'true');
    assert.deepEqual(compared, [false], 'the viewer setting the state does not call back');

    control.update({ position: 0.4, from: 'a', to: 'b', fraction: 0.4 });
    assert.equal(range.getAttribute('aria-valuetext'), 'Rev A → Rev B · 40%');
    assert.ok(
      nodes.every((node) => node.dataset.current === 'false'),
      'no node is current',
    );
    const text = (element: Element): string =>
      element.textContent + element.children.map(text).join('');
    assert.doesNotMatch(text(panel), /%|mm³|estimate|exact/, 'no position, totals or method');
    control.update({ position: 1, from: 'b', to: 'b', fraction: 0 });
    assert.equal(range.getAttribute('aria-valuetext'), 'Rev B');
    assert.deepEqual(
      nodes.map((node) => node.dataset.current),
      ['false', 'true', 'false'],
      'the node the slider sits on is current',
    );
    labels[0].click();
    assert.deepEqual(moves.at(-1), [0, true]);

    // Release snaps onto a stop within 8% of a pair, and keeps any other position.
    const release = (value: number) => {
      (range as unknown as { value: string }).value = String(value);
      for (const listener of range.listeners.get('change') ?? []) listener();
      return moves.at(-1);
    };
    assert.deepEqual(release(1.07), [1, true]);
    assert.deepEqual(release(1.93), [2, true]);
    assert.deepEqual(release(1.2), [1.2, true]);

    // Arrow steps land exactly on a stop.
    (range as unknown as { value: string }).value = String(0.1 + 0.2 + 0.65);
    const key = (name: string) => {
      for (const listener of range.listeners.get('keydown') ?? [])
        (listener as unknown as (event: object) => void)({ key: name, preventDefault() {} });
      return moves.at(-1);
    };
    assert.deepEqual(key('ArrowRight'), [1, true]);
    assert.deepEqual(key('End'), [2, true]);
    control.dispose();
    assert.equal(root.find('golf-revisions').length, 0);
  }));
