// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Annotation, type AnnotationOptions, LEADER_RUN } from '../../src/api/annotation.ts';
import { ViewerError } from '../../src/core/errors.ts';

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
