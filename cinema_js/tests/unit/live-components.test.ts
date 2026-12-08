// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// biome-ignore-all lint/suspicious/noExplicitAny: the tests fake DOM elements and their listeners.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createDiff, hasDiff } from '../../examples/diff.js';
import { createVersionList, versionSummary } from '../../examples/version-list.js';

function element() {
  const listeners = new Map<string, (event: any) => void>();
  return {
    dataset: {} as Record<string, string>,
    hidden: false,
    children: [] as any[],
    textContent: '',
    attributes: {} as Record<string, string>,
    style: {} as Record<string, string>,
    setAttribute(name: string, value: string) {
      this.attributes[name] = value;
    },
    addEventListener(name: string, callback: (event: any) => void) {
      listeners.set(name, callback);
    },
    removeEventListener(name: string) {
      listeners.delete(name);
    },
    dispatch(name: string, event: any) {
      listeners.get(name)?.(event);
    },
    contains(row: any) {
      return this.children.includes(row);
    },
    append(...rows: any[]) {
      this.children.push(...rows);
    },
    replaceChildren(...rows: any[]) {
      this.children = rows;
    },
    querySelectorAll() {
      return this.children;
    },
  };
}

test('version_list_shows_summary_or_no_comparison and manual_choice_pauses_follow', () => {
  const original = globalThis.document;
  (globalThis as any).document = { createElement: () => element() };
  try {
    const list = element(),
      followButton = element();
    const selected: number[] = [];
    let resumed = 0;
    const component = createVersionList({
      list,
      followButton,
      onSelect: (number: number) => selected.push(number),
      onFollow: () => resumed++,
    });
    const feed = {
      state: {
        generation: 'first',
        versions: [
          { version: 1 },
          {
            version: 2,
            label: 'Thicker plate',
            status: 'passed',
            parameters: { width: { from: 2, to: 3 } },
            parts: [{ name: 'plate', volume: { from: 10, to: 15 } }],
            diff: { added: 5, removed: 0, common: 10, net: 5 },
          },
        ],
      },
    };
    component.render(feed, 2);
    assert.match(list.children[0].children[1].textContent, /No comparison/);
    assert.match(list.children[1].children[1].textContent, /width: 2 → 3/);
    assert.match(versionSummary(feed.state.versions[1]), /Diff: \+5/);
    list.dispatch('click', { target: { closest: () => list.children[0] } });
    assert.deepEqual(selected, [1]);
    assert.equal(component.following, false);
    feed.state.versions.push({ version: 3 } as any);
    component.render(feed, 1);
    assert.equal(component.selected, 1);
    followButton.dispatch('click', {});
    assert.equal(resumed, 1);
    assert.equal(component.following, true);
    feed.state.generation = 'new';
    component.render(feed, 1);
    assert.equal(component.selected, undefined);
  } finally {
    (globalThis as any).document = original;
  }
});

test('diff_and_part_switch hides removed material from the part view', () => {
  const original = globalThis.document;
  (globalThis as any).document = {
    createElement: () => element(),
    createTextNode: (value: string) => value,
  };
  try {
    const part = (name: string) => ({
      name,
      hidden: false,
      styles: [] as any[],
      faces() {},
      style(value: any) {
        this.styles.push(value);
      },
      bounds: () => ({ min: [0, 0, 0], max: [1, 1, 1] }),
    });
    const added = part('delta/added[0]'),
      removed = part('delta/removed[0]'),
      common = part('delta/common[0]');
    const model = { children: [added, removed, common, part('plate')] };
    assert.equal(hasDiff(model), true);
    const controls = element(),
      legend = element();
    controls.children = ['changes', 'after'].map((mode) => {
      const button = element();
      button.dataset.mode = mode;
      return button;
    });
    const diff = createDiff({
      viewer: { camera: { fit() {} } },
      presenter: { model },
      controls,
      legend,
    });
    assert.equal(common.styles.at(-1).opacity, 0.2);
    assert.equal(removed.hidden, false);
    diff.show('after');
    assert.equal(removed.hidden, true);
    assert.equal(added.hidden, false);
    assert.equal(controls.children[1].attributes['aria-pressed'], 'true');
    diff.dispose();
    assert.equal(removed.hidden, false);
  } finally {
    (globalThis as any).document = original;
  }
});
