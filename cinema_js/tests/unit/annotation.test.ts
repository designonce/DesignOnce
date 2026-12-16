// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Annotation, type AnnotationOptions, LEADER_RUN } from '../../src/api/annotation.ts';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { ViewerError } from '../../src/core/errors.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { golf } from './golf.ts';

// The unit runner has no browser. These elements implement the DOM operations an annotation uses.
// Text is 8 px a character and 16 px tall, so `R 3.000` with its half-character padding at each
// end is 64 px wide.
class Element {
  className = '';
  textContent = '';
  style: Record<string, string> = {};
  attributes: Record<string, string> = {};
  children: Element[] = [];
  parent: Element | null = null;
  clientWidth = 400;
  clientHeight = 300;
  get offsetWidth() {
    return this.style.display === 'none' ? 0 : (this.textContent.length + 1) * 8;
  }
  get offsetHeight() {
    return this.style.display === 'none' ? 0 : 16;
  }
  get firstElementChild() {
    return this.children[0] ?? null;
  }
  setAttribute(key: string, value: string) {
    this.attributes[key] = value;
  }
  addEventListener() {}
  append(...children: Element[]) {
    for (const child of children) {
      child.parent = this;
      this.children.push(child);
    }
  }
  remove() {
    if (this.parent) this.parent.children = this.parent.children.filter((c) => c !== this);
    this.parent = null;
  }
}

type Screen = { x: number; y: number; visible: boolean };

function leader(options: Partial<AnnotationOptions>, screen: Screen) {
  const old = globalThis.document;
  const oldStyle = globalThis.getComputedStyle;
  (globalThis as { document: unknown }).document = {
    createElement: () => new Element(),
    createElementNS: () => new Element(),
  };
  (globalThis as { getComputedStyle: unknown }).getComputedStyle = () => ({
    getPropertyValue: () => '',
  });
  const view = new Element();
  let camera = () => {};
  try {
    const annotation = new Annotation(
      {
        element: view as unknown as HTMLElement,
        screenPosition: () => screen,
        onCamera: (listener) => {
          camera = listener;
          return () => {
            camera = () => {};
          };
        },
      },
      { point: [0, 0, 0], content: 'R 3.000', kind: 'leader', ...options },
    );
    const [svg, label] = view.children as [Element, Element];
    const points = () =>
      (svg.children[0] as Element).attributes.points
        .split(' ')
        .map((p) => p.split(',').map(Number));
    return { annotation, view, svg, label, points, camera: () => camera() };
  } finally {
    (globalThis as { document: unknown }).document = old;
    (globalThis as { getComputedStyle: unknown }).getComputedStyle = oldStyle;
  }
}

test('a leader goes up and right at 45 degrees to a shoulder as wide as its text', () => {
  const { svg, label, points } = leader({ color: '#123456' }, { x: 100, y: 200, visible: true });
  assert.deepEqual(points(), [
    [100, 200],
    [100 + LEADER_RUN, 200 - LEADER_RUN],
    [100 + LEADER_RUN + 64, 200 - LEADER_RUN],
  ]);
  // The text sits on the shoulder, from its start.
  assert.equal(label.style.left, `${100 + LEADER_RUN}px`);
  assert.equal(label.style.top, `${200 - LEADER_RUN - 16}px`);
  assert.equal(label.textContent, 'R 3.000');
  assert.match(label.style.cssText ?? '', /pointer-events:none/);
  assert.match(label.style.cssText ?? '', /color:#123456/);
  assert.doesNotMatch(label.style.cssText ?? '', /font|background|border/);
  assert.equal((svg.children[0] as Element).style.stroke, '#123456');
  assert.equal(svg.children.length, 1, 'a leader has no dot');
});

test('a leader turns left when its text would pass the right edge', () => {
  const { label, points } = leader({}, { x: 330, y: 200, visible: true });
  assert.deepEqual(points(), [
    [330, 200],
    [330 - LEADER_RUN, 200 - LEADER_RUN],
    [330 - LEADER_RUN - 64, 200 - LEADER_RUN],
  ]);
  assert.equal(label.style.left, `${330 - LEADER_RUN - 64}px`);
});

test('a leader starts its shoulder at `position`, pointing away from the point', () => {
  const right = leader({ position: { x: 150, y: 120 } }, { x: 100, y: 200, visible: true });
  assert.deepEqual(right.points().slice(1), [
    [150, 120],
    [214, 120],
  ]);
  const left = leader({ position: { x: 60, y: 120 } }, { x: 100, y: 200, visible: true });
  assert.deepEqual(left.points().slice(1), [
    [60, 120],
    [-4, 120],
  ]);
  right.annotation.setPosition(380, 120);
  assert.deepEqual(right.points().slice(1), [
    [380, 120],
    [316, 120],
  ]);
});

test('a leader hides while its point is not visible', () => {
  const screen = { x: 100, y: 200, visible: false };
  const { svg, label, points, camera } = leader({}, screen);
  assert.equal(svg.style.display, 'none');
  assert.equal(label.style.display, 'none');
  screen.visible = true;
  camera();
  assert.equal(svg.style.display, '');
  assert.equal(label.style.display, '');
  assert.equal(points()[2]?.[0], 100 + LEADER_RUN + 64);
});

test('dispose removes a leader', () => {
  const { annotation, view } = leader({}, { x: 100, y: 200, visible: true });
  annotation.dispose();
  assert.equal(view.children.length, 0);
  assert.ok(annotation.disposed);
});

test('automatic leaders share the view, avoid positioned text and reflow after disposal', () => {
  const old = globalThis.document;
  const oldStyle = globalThis.getComputedStyle;
  (globalThis as { document: unknown }).document = {
    createElement: () => new Element(),
    createElementNS: () => new Element(),
  };
  (globalThis as { getComputedStyle: unknown }).getComputedStyle = () => ({
    getPropertyValue: () => '',
  });
  const view = new Element();
  const host = {
    element: view as unknown as HTMLElement,
    screenPosition: (point: readonly number[]) => ({
      x: point[0],
      y: point[1],
      visible: point[2] !== 0,
    }),
    onCamera: (_listener: () => void) => () => {},
  };
  try {
    const first = new Annotation(host, { kind: 'leader', point: [100, 200], content: 'R 3.000' });
    const second = new Annotation(host, { kind: 'leader', point: [100, 200], content: 'R 3.000' });
    const firstBox = () => ({
      x: Number.parseFloat(first.element.style.left),
      y: Number.parseFloat(first.element.style.top),
    });
    const secondBox = () => ({
      x: Number.parseFloat(second.element.style.left),
      y: Number.parseFloat(second.element.style.top),
    });
    assert.notDeepEqual(firstBox(), secondBox());
    assert.deepEqual(firstBox(), { x: 140, y: 144 });
    assert.deepEqual(secondBox(), { x: 140, y: 224 });
    const hidden = new Annotation(host, {
      kind: 'leader',
      point: [100, 200, 0],
      content: 'R 3.000',
    });
    assert.equal(hidden.element.style.display, 'none');
    assert.deepEqual(firstBox(), { x: 140, y: 144 });
    hidden.setPoint([100, 200, 1]);
    assert.equal(hidden.element.style.display, '');
    assert.notDeepEqual(hidden.element.style.left, first.element.style.left);
    hidden.setPoint([100, 200, 0]);

    const fixed = new Annotation(host, {
      kind: 'leader',
      point: [100, 200],
      content: 'R 3.000',
      position: { x: 140, y: 160 },
    });
    assert.equal(fixed.element.style.left, '140px');
    assert.equal(fixed.element.style.top, '144px');
    assert.notDeepEqual(firstBox(), { x: 140, y: 144 });
    assert.notDeepEqual(secondBox(), { x: 140, y: 144 });
    fixed.dispose();
    assert.notDeepEqual(firstBox(), secondBox());
    second.dispose();
    assert.ok(Number.isFinite(firstBox().x));
    first.dispose();
    hidden.dispose();
    assert.equal(view.children.length, 0);
  } finally {
    (globalThis as { document: unknown }).document = old;
    (globalThis as { getComputedStyle: unknown }).getComputedStyle = oldStyle;
  }
});

test('disposing a viewer removes its leaders and disconnects observers before reusing the element', (t) => {
  t.mock.method(performance, 'now', () => 1000);
  const old = globalThis.document;
  const oldStyle = globalThis.getComputedStyle;
  const oldObserver = globalThis.ResizeObserver;
  let disconnected = 0;
  class Observer {
    observe() {}
    disconnect() {
      disconnected++;
    }
  }
  (globalThis as { document: unknown }).document = {
    createElement: () => new Element(),
    createElementNS: () => new Element(),
  };
  (globalThis as { getComputedStyle: unknown }).getComputedStyle = () => ({
    position: 'relative',
    getPropertyValue: () => '',
  });
  (globalThis as { ResizeObserver: unknown }).ResizeObserver = Observer;
  const host = new Element();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const make = () =>
    createViewer(
      host as unknown as HTMLElement,
      { kernel: 'page' },
      { session, port: () => new FakeRenderer() },
    );
  try {
    const first = make();
    const oldLeader = first.annotate({ kind: 'leader', point: [0, 0, 0], content: 'old' });
    const oldNote = first.annotate({ point: [0, 0, 0], content: 'note' });
    const firstPlace = [oldLeader.element.style.left, oldLeader.element.style.top];
    const concurrent = make();
    const otherLeader = concurrent.annotate({ kind: 'leader', point: [0, 0, 0], content: 'new' });
    assert.deepEqual([otherLeader.element.style.left, otherLeader.element.style.top], firstPlace);
    concurrent.dispose();
    assert.equal(disconnected, 1);
    first.dispose();
    assert.ok(oldLeader.disposed);
    assert.ok(oldNote.disposed);
    assert.equal(disconnected, 2);
    assert.equal(
      host.children.filter((child) => child.className === 'cinema-annotation-leader').length,
      0,
    );
    const second = make();
    const newLeader = second.annotate({ kind: 'leader', point: [0, 0, 0], content: 'new' });
    assert.equal(
      host.children.filter((child) => child.className === 'cinema-annotation-leader').length,
      1,
    );
    assert.deepEqual([newLeader.element.style.left, newLeader.element.style.top], firstPlace);
    second.dispose();
    assert.ok(newLeader.disposed);
    assert.equal(disconnected, 3);
  } finally {
    (globalThis as { document: unknown }).document = old;
    (globalThis as { getComputedStyle: unknown }).getComputedStyle = oldStyle;
    (globalThis as { ResizeObserver: unknown }).ResizeObserver = oldObserver;
  }
});

test('setPosition removes a leader from automatic placement', () => {
  const { annotation, label } = leader({}, { x: 100, y: 200, visible: true });
  annotation.setPosition(150, 120);
  assert.equal(label.style.left, '150px');
  assert.equal(label.style.top, '104px');
  annotation.dispose();
});

test('a leader refuses the options only a note takes', () => {
  const screen = { x: 100, y: 200, visible: true };
  const cases: Array<[Partial<AnnotationOptions>, string]> = [
    [{ title: 'Radius' }, 'annotate.title'],
    [{ closable: true }, 'annotate.closable'],
    [{ headerActions: new Element() as unknown as HTMLElement }, 'annotate.headerActions'],
    [{ maxWidth: 200 }, 'annotate.maxWidth'],
    [{ content: new Element() as unknown as HTMLElement }, 'annotate.content'],
    [{ kind: 'box' as 'note' }, 'annotate.kind'],
  ];
  for (const [options, path] of cases) {
    assert.throws(
      () => leader(options, screen),
      (error) =>
        error instanceof ViewerError && error.code === 'InvalidValue' && error.path === path,
      path,
    );
  }
});
