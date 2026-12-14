// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// biome-ignore-all lint/suspicious/noExplicitAny: mock browser controls and Cinema models.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createRevisions } from '../../examples/components/revisions.js';

function fixture() {
  const listeners = new Map<string, () => void>();
  const picker = {
    hidden: false,
    value: '',
    style: { cssText: '' },
    children: [] as any[],
    setAttribute() {},
    addEventListener(type: string, listener: () => void) {
      listeners.set(type, listener);
    },
    replaceChildren(...children: any[]) {
      this.children = children;
    },
    remove() {},
    change(value: string) {
      this.value = value;
      listeners.get('change')?.();
    },
  };
  const previous = globalThis.document;
  (globalThis as any).document = { createElement: () => picker };
  const oldOption = globalThis.Option;
  (globalThis as any).Option = class FakeOption {
    value: string;
    constructor(_text: string, value: string) {
      this.value = value;
    }
  };
  const models = ['a', 'b', 'standby-a', 'standby-b', 'added', 'other'].map((name) => ({
    name,
    hidden: false,
    traverse(callback: (node: any) => void) {
      callback({ part: {}, path: '/0' });
    },
  }));
  let created = 0;
  let disposed = 0;
  let options: any;
  const suspension = new Map<string, boolean>();
  const events = new Map<string, Set<(event: any) => void>>();
  let controller: any = null;
  const masked = new Set<string>();
  const helpers = new Set<string>();
  const viewer = {
    setDisplayLayer(name: string, entries: any[] | null) {
      const layer = name === 'revision-helpers' ? helpers : masked;
      layer.clear();
      for (const entry of entries ?? []) layer.add(entry.target.name);
    },
    // Cinema returns new Model objects on each read, as here: models only match by name.
    get models() {
      return models.map((model) => ({
        name: model.name,
        get hidden() {
          return model.hidden;
        },
        set hidden(on: boolean) {
          model.hidden = on;
        },
      }));
    },
    on(name: string, listener: (event: any) => void) {
      if (!events.has(name)) events.set(name, new Set());
      events.get(name)?.add(listener);
      return () => {
        events.get(name)?.delete(listener);
      };
    },
    emit(name: string, event: any) {
      for (const listener of events.get(name) ?? []) listener(event);
    },
    revisions(next: any) {
      created++;
      options = next;
      let position = next.position ?? next.stops.length - 1;
      controller = {
        get state() {
          return {
            position,
            from: next.stops[0].key,
            to: next.stops[1].key,
            fraction: position % 1,
          };
        },
        setPosition(value: number) {
          position = value;
        },
        setSuspended(reason: string, on: boolean) {
          suspension.set(reason, on);
        },
        dispose() {
          disposed++;
        },
      };
      return controller;
    },
  };
  const catalog: any = {
    models: { a: { geometry: '/a' }, b: { geometry: '/b' } },
    reports: { older: report(10), newer: report(20) },
  };
  const component = createRevisions({
    viewer: viewer as any,
    stage: { append() {} } as any,
    catalog,
    findSource: (artifact: string, occurrence?: string) =>
      occurrence === '/missing' ? undefined : models.find((m) => m.name === artifact),
    findOverlay: (_report: string, role: string) => models.find((m) => m.name === role),
  });
  return {
    picker,
    viewer,
    models,
    masked,
    helpers,
    catalog,
    component,
    /** Moves the slider as Cinema does: the position changes, then the event is sent. */
    move(position: number) {
      controller.setPosition(position);
      viewer.emit('revisionschange', {
        state: controller.state,
        committed: false,
      });
    },
    commit(position: number, committed: boolean) {
      viewer.emit('revisionschange', {
        state: { from: 'before', to: 'after', fraction: position },
        committed,
      });
    },
    get created() {
      return created;
    },
    get disposed() {
      return disposed;
    },
    get options() {
      return options;
    },
    get suspension() {
      return suspension;
    },
    restore() {
      component.dispose();
      (globalThis as any).document = previous;
      (globalThis as any).Option = oldOption;
    },
  };
}
function report(created_at: number) {
  return {
    status: 'complete',
    error: null,
    stale_inputs: [],
    overlays: {
      'standby-a': { geometry: '/standby-a' },
      'standby-b': { geometry: '/standby-b' },
      added: { geometry: '/added' },
    },
    summary: {
      revision_slider: {
        schema: 1,
        created_at,
        stops: [
          {
            key: 'before',
            label: 'Before',
            input: 'a',
            source: { artifact: 'a', occurrence: '/0' },
            original: 'standby-a',
          },
          {
            key: 'after',
            label: 'After',
            input: 'b',
            source: { artifact: 'b', occurrence: '/0' },
            original: 'standby-b',
          },
        ],
        pairs: [
          {
            from: 'before',
            to: 'after',
            common: null,
            removed: null,
            added: 'added',
            method: 'exact',
            fallback: null,
            deviation: null,
            ignored: 0,
            totals: { common: 0, removed: 0, added: 1, net: 1 },
          },
        ],
      },
    },
  };
}

test('revision catalog uses real sources, empty roles, newest and stable polls', () => {
  const f = fixture();
  try {
    assert.equal(f.component.state?.report, 'newer');
    assert.deepEqual(f.options.pairs[0].common, []);
    assert.equal(f.options.stops[0].objects[0], f.models[0]);
    assert.equal(f.helpers.has('standby-a'), true);
    assert.equal(f.masked.has('other'), false, 'a stop leaves unrelated models to the tree');
    f.move(0.5);
    assert.equal(f.masked.has('other'), true, 'between stops only the regions show');
    assert.equal(f.models[5].hidden, false, 'mask does not change user visibility');
    assert.equal(f.models[0].hidden, false, 'a source model is matched by name');
    assert.equal(f.models[4].hidden, false, 'an active region is not masked');
    f.move(0);
    assert.equal(f.masked.has('other'), false);
    f.move(0.5);
    f.component.update(structuredClone(f.catalog));
    assert.equal(f.created, 1);
    f.picker.change('older');
    assert.equal(f.component.state?.report, 'older');
    assert.equal(f.created, 2);
    f.component.update(structuredClone(f.catalog));
    assert.equal(f.component.state?.report, 'older');
    f.move(0.5);
    f.component.setSuspended('presentation', true);
    f.component.setSuspended('playback', true);
    assert.equal(f.masked.has('other'), false);
    assert.equal(f.helpers.has('standby-a'), true);
    f.component.setSuspended('presentation', false);
    assert.equal(f.masked.has('other'), false);
    f.component.setSuspended('playback', false);
    assert.equal(f.masked.has('other'), true);
    f.catalog.reports.older.status = 'failed';
    f.catalog.reports.newer.status = 'running';
    f.component.update(f.catalog);
    assert.equal(f.component.state, null);
    assert.equal(f.helpers.has('standby-a'), true);
    assert.equal(f.masked.has('other'), false);
  } finally {
    f.restore();
  }
});

test('revision sharing retains a commit during drag and clears on report replacement', () => {
  const f = fixture();
  try {
    const commits: any[] = [];
    // Read again at each check: the state changes between them.
    const sharing = () => f.component.sharingState;
    f.component.onCommit(() => commits.push(sharing()));
    assert.equal(sharing(), null);
    f.viewer.emit('revisionschange', {
      state: { from: 'before', to: 'after', fraction: 0.4 },
      committed: false,
    });
    assert.equal(commits.length, 0);
    f.viewer.emit('revisionschange', {
      state: { from: 'before', to: 'after', fraction: 0.4 },
      committed: true,
    });
    assert.deepEqual(sharing(), {
      report: 'newer',
      from: 'before',
      to: 'after',
      fraction: 0.4,
    });
    f.viewer.emit('revisionschange', {
      state: { from: 'before', to: 'after', fraction: 0.6 },
      committed: false,
    });
    assert.equal(sharing()?.fraction, 0.4);
    f.component.update(structuredClone(f.catalog));
    assert.equal(sharing()?.fraction, 0.4);
    f.catalog.reports.newer.summary.revision_slider.created_at++;
    f.component.update(f.catalog);
    assert.equal(sharing(), null, 'replaced report clears its old commit');
    f.viewer.emit('revisionschange', {
      state: { from: 'after', to: 'after', fraction: 0 },
      committed: true,
    });
    f.catalog.reports.newer.status = 'failed';
    f.component.update(f.catalog);
    assert.equal(sharing(), null);
    assert.equal(commits.length, 4);
  } finally {
    f.restore();
  }
});

test('committed state is independent of an uncommitted drag, and clears on invalidation', () => {
  const f = fixture();
  try {
    const before = f.component.committedState;
    f.commit(0.4, false);
    assert.deepEqual(f.component.committedState, before);
    f.commit(0.5, true);
    assert.equal(f.component.committedState?.fraction, 0.5);
    f.catalog.reports.older.status = 'failed';
    f.catalog.reports.newer.status = 'failed';
    f.component.update(f.catalog);
    assert.equal(f.component.committedState, null);
  } finally {
    f.restore();
  }
});

test('playback and presentation release masks before saving visibility and restore it before resuming', () => {
  const f = fixture();
  try {
    const unrelated = f.models[5];
    f.move(0.5);
    assert.equal(f.masked.has('other'), true);
    assert.equal(unrelated.hidden, false);
    f.component.setSuspended('presentation', true);
    f.component.setSuspended('playback', true);
    assert.equal(f.masked.has('other'), false);
    f.component.update(structuredClone(f.catalog));
    assert.equal(f.masked.has('other'), false);
    f.component.setSuspended('playback', false);
    assert.equal(f.masked.has('other'), false);
    f.component.setSuspended('presentation', false);
    assert.equal(f.masked.has('other'), true);
    f.catalog.reports.older.status = 'failed';
    f.catalog.reports.newer.status = 'failed';
    f.component.update(f.catalog);
    assert.equal(unrelated.hidden, false);
  } finally {
    f.restore();
  }
});

test('automatic selection tracks new reports but a picker choice remains explicit', () => {
  const f = fixture();
  try {
    f.catalog.reports.latest = report(30);
    f.component.update(f.catalog);
    assert.equal(f.component.state?.report, 'latest');
    f.picker.change('older');
    f.catalog.reports.future = report(40);
    f.component.update(f.catalog);
    assert.equal(f.component.state?.report, 'older');
    delete f.catalog.reports.older;
    f.component.update(f.catalog);
    assert.equal(f.component.state?.report, 'future');
  } finally {
    f.restore();
  }
});

test('invalid revision reports hide all helper geometry even with opt-out', () => {
  const f = fixture();
  try {
    for (const meta of [{ schema: 2 }, { schema: 1, stops: 'bad' }]) {
      f.catalog.reports = { invalid: { ...report(30), summary: { revision_slider: meta } } };
      f.component.update(f.catalog);
      assert.equal(f.component.state, null);
      assert.equal(f.helpers.has('standby-a'), true);
      assert.equal(f.helpers.has('added'), true);
    }
  } finally {
    f.restore();
  }
});

test('source-backed model stops do not require an occurrence path', () => {
  const f = fixture();
  try {
    delete f.catalog.reports.newer.summary.revision_slider.stops[0].source.occurrence;
    f.component.update(f.catalog);
    assert.equal(f.component.state?.report, 'newer');
    assert.equal(f.options.stops[0].objects[0], f.models[0]);
  } finally {
    f.restore();
  }
});

test('malformed source references cannot masquerade as an absent model', () => {
  const f = fixture();
  try {
    f.catalog.reports.newer.summary.revision_slider.stops[0].source = { artifact: 10 };
    f.component.update(f.catalog);
    assert.equal(f.component.state?.report, 'older');
    assert.equal(f.options.stops[0].objects[0], f.models[0]);
  } finally {
    f.restore();
  }
});

test('committed fallback stop reports unsupported source faces', () => {
  const f = fixture();
  try {
    delete f.catalog.models.a;
    f.component.update(f.catalog);
    f.viewer.emit('revisionschange', {
      state: { from: 'before', to: 'before', fraction: 0 },
      committed: true,
    });
    assert.deepEqual(f.component.sharingState, {
      report: 'newer',
      from: 'before',
      to: 'before',
      fraction: 0,
      faceSharing: 'unsupported',
    });
    f.catalog.reports.newer.status = 'failed';
    f.component.update(f.catalog);
    assert.equal(f.component.sharingState, null);
  } finally {
    f.restore();
  }
});

test('absent sources use standby originals; present but invalid occurrences do not', () => {
  const f = fixture();
  try {
    delete f.catalog.models.a;
    f.component.update(f.catalog);
    assert.equal(f.options.stops[0].objects[0], f.models[2]);
    f.catalog.models.a = { geometry: '/a' };
    f.catalog.reports.newer.summary.revision_slider.stops[0].source.occurrence = '/missing';
    f.component.update(f.catalog);
    assert.equal(f.component.state, null);
    assert.equal(f.helpers.has('standby-a'), true);
    f.component.dispose();
    assert.equal(f.models[5].hidden, false);
  } finally {
    f.restore();
  }
});
