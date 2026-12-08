// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// biome-ignore-all lint/suspicious/noExplicitAny: viewer and artifact capabilities are fakes.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { shareSelection } from '../../examples/selection.js';

const wait = (ms = 0) => new Promise((resolve) => setTimeout(resolve, ms));
function need<T>(value: T | undefined): T {
  if (value === undefined) throw Error('Missing test handler');
  return value;
}
function element() {
  const listeners = new Map<string, () => void>();
  return {
    hidden: false,
    textContent: '',
    addEventListener(name: string, fn: () => void) {
      listeners.set(name, fn);
    },
    removeEventListener(name: string) {
      listeners.delete(name);
    },
    click() {
      listeners.get('click')?.();
    },
  };
}
function setup() {
  const handlers = new Map<string, Set<() => void>>();
  const model = { name: 'version-7', children: [] as any[] };
  const viewer = {
    selection: [] as any[],
    on(name: string, fn: () => void) {
      if (!handlers.has(name)) handlers.set(name, new Set());
      need(handlers.get(name)).add(fn);
      return () => need(handlers.get(name)).delete(fn);
    },
    select(...picks: any[]) {
      this.selection = picks;
      for (const fn of handlers.get('selectionchange') ?? []) fn();
    },
    emit(name: string) {
      for (const fn of handlers.get(name) ?? []) fn();
    },
  };
  const listeners = new Set<(feed: any, change: any) => void>();
  const feed = {
    state: { generation: 'g7' },
    subscribe(fn: (feed: any, change: any) => void) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    notify(type = 'generation') {
      for (const fn of listeners) fn(this, { type });
    },
  };
  const presenter: { version: number; model: any } = { version: 7, model };
  const instance = (part: string, name = part, inModel = model) => ({
    name,
    part: { name: part },
    model: inModel,
    faces() {},
    traverse(fn: (n: any) => void) {
      fn(this);
    },
  });
  return { viewer, feed, presenter, model, instance, status: element(), button: element() };
}

function artifact(owner = true, available = 'available_if_opened') {
  const presence: any[] = [],
    writes: any[] = [],
    sends: any[] = [];
  let fail = false,
    failPresence = false;
  const db = {
    doc(path: string) {
      assert.equal(path, 'golf_context/selection');
      return {
        async set(data: any) {
          writes.push(['set', data]);
          if (fail) throw Error('denied');
        },
        async delete() {
          writes.push(['delete']);
        },
      };
    },
  };
  const room = {
    async presence(data: any) {
      presence.push(data);
      if (failPresence) throw Error('room unavailable');
    },
    async canSendToClaudeSession() {
      return available;
    },
    async sendToClaudeSession(data: any) {
      sends.push(data);
    },
  };
  (globalThis as any).claude = {
    async use(name: string) {
      return {
        room,
        db,
        user: {
          async isOwner() {
            return owner;
          },
        },
      }[name as 'room' | 'db' | 'user'];
    },
  };
  return {
    presence,
    writes,
    sends,
    setFail(v: boolean) {
      fail = v;
    },
    failPresence(v: boolean) {
      failPresence = v;
    },
  };
}

async function scope(fn: (s: ReturnType<typeof setup>) => Promise<void>) {
  const s = setup();
  try {
    await fn(s);
  } finally {
    delete (globalThis as any).claude;
  }
}

test('entity ids, definition names, groups, models, occurrences and unsupported sources', async () =>
  scope(async (s) => {
    const a = s.instance('bracket', 'bracket_2');
    const b = s.instance('bracket');
    const pin = s.instance('pin');
    const group = {
      model: s.model,
      traverse(fn: (n: any) => void) {
        fn(a);
        fn(b);
        fn(pin);
      },
    };
    s.model.children = [a, b, pin];
    (s.model as any).traverse = group.traverse;
    const extra = s.instance('extra', 'extra', { name: 'analysis' } as any);
    const playback = s.instance('bracket', 'bracket', { name: 'simulation' } as any);
    const { presence } = artifact();
    const ui = shareSelection(s);
    await wait();
    s.viewer.select(
      { instance: a, ids: ['Face(3v1)', 'Edge(12v1)', 'Vertex(2v1)'] },
      { instance: a, ids: ['Face(3v1)'] },
      group,
      s.model,
      extra,
      playback,
    );
    await wait();
    const record = presence.at(-1).golf_selection;
    assert.equal(record.generation, 'g7');
    assert.equal(record.version, 7);
    assert.equal(typeof record.at, 'number');
    assert.deepEqual(record.selection, [
      { part: 'bracket', instance: 'bracket_2', id: 'Face(3v1)' },
      { part: 'bracket', instance: 'bracket_2', id: 'Edge(12v1)' },
      { part: 'bracket', instance: 'bracket_2', id: 'Vertex(2v1)' },
      { part: 'bracket', instance: 'bracket_2' },
      { part: 'bracket' },
      { part: 'pin' },
    ]);
    assert.equal(record.unsupported, 2);
    assert.equal(record.omitted, 0);
    ui.dispose();
  }));

test('caps entries and UTF-8 bytes, reports omitted picks', async () =>
  scope(async (s) => {
    const { presence } = artifact();
    const ui = shareSelection(s);
    await wait();
    const part = s.instance('bracket');
    s.viewer.select({ instance: part, ids: Array.from({ length: 90 }, (_, n) => `Face(${n}v1)`) });
    await wait();
    let value = presence.at(-1).golf_selection;
    assert.equal(value.selection.length, 64);
    assert.equal(value.omitted, 26);
    s.viewer.select({
      instance: part,
      ids: Array.from({ length: 40 }, (_, n) => `Face(${n}${'é'.repeat(90)}v1)`),
    });
    await wait();
    value = presence.at(-1).golf_selection;
    assert.ok(value.omitted > 0);
    assert.ok(new TextEncoder().encode(JSON.stringify(value)).length <= 3072);
    assert.match(s.status.textContent, /omitted/);
    ui.dispose();
  }));

test('presence, owner db, clear and pending writes on version, model, generation and dispose', async () =>
  scope(async (s) => {
    const { presence, writes } = artifact();
    const ui = shareSelection(s);
    await wait();
    const a = s.instance('bracket');
    s.viewer.select({ instance: a, ids: ['Face(3v1)'] });
    await wait(170);
    assert.deepEqual(writes.at(-1)?.[1]?.golf_selection.selection, [
      { part: 'bracket', id: 'Face(3v1)' },
    ]);
    assert.match(s.status.textContent, /included with your next chat message/);
    s.presenter.version = 8;
    await wait(110);
    assert.deepEqual(presence.at(-1), { golf_selection: null });
    assert.deepEqual(writes.at(-1), ['delete']);
    s.presenter.version = 7;
    await wait(110);
    s.viewer.select({ instance: a, ids: ['Edge(2v1)'] });
    s.presenter.model = { name: 'replaced' };
    await wait(110);
    assert.deepEqual(writes.at(-1), ['delete']);
    s.presenter.model = s.model;
    await wait(110);
    s.viewer.select({ instance: a, ids: ['Face(1v1)'] });
    s.feed.state.generation = 'g8';
    s.feed.notify();
    await wait();
    assert.deepEqual(writes.at(-1), ['delete']);
    s.viewer.select({ instance: a, ids: ['Face(2v1)'] });
    ui.dispose();
    await wait(180);
    assert.deepEqual(writes.at(-1), ['delete']);
    assert.deepEqual(presence.at(-1), { golf_selection: null });
  }));

test('only owner writes db; button sends label alone only for available_if_opened', async () =>
  scope(async (s) => {
    const { writes, sends } = artifact(false);
    const ui = shareSelection(s);
    await wait();
    s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(3v1)', 'Face(4v1)'] });
    await wait(170);
    assert.deepEqual(writes, []);
    assert.equal(s.button.hidden, false);
    s.button.click();
    await wait();
    assert.deepEqual(sends, [{ label: '2 faces on bracket' }]);
    ui.dispose();
  }));

test('a second share of one viewer reuses the first and shows it in the new elements', async () =>
  scope(async (s) => {
    const { writes, sends } = artifact();
    const sets = () => writes.filter((w) => w[0] === 'set');
    // As loadViewer starts it: no status line or button.
    const first = shareSelection({ feed: s.feed, viewer: s.viewer, presenter: s.presenter });
    let third: { dispose(): void } | undefined;
    try {
      await wait();
      s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(3v1)'] });
      await wait(170);
      assert.equal(sets().length, 1, 'the share without elements writes the record');
      const second = shareSelection(s);
      assert.equal(second, first, 'the same share comes back');
      await wait();
      assert.match(s.status.textContent, /1 face on bracket/);
      assert.equal(s.button.hidden, false);
      s.button.click();
      await wait();
      assert.deepEqual(sends, [{ label: '1 face on bracket' }]);
      s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(4v1)'] });
      await wait(170);
      assert.equal(sets().length, 2, 'one writer: one write for each change');
      first.dispose();
      await wait(20);
      assert.deepEqual(writes.at(-1), ['delete']);
      // Once disposed, a new share starts.
      third = shareSelection(s);
      assert.notEqual(third, first);
    } finally {
      first.dispose();
      third?.dispose();
    }
  }));

test('no send button beside a chat; failed presence reports not shared', async () =>
  scope(async (s) => {
    const platform = artifact(false, 'available');
    const ui = shareSelection(s);
    await wait();
    s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(3v1)'] });
    await wait();
    assert.equal(s.button.hidden, true);
    platform.failPresence(true);
    s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(4v1)'] });
    await wait();
    assert.match(s.status.textContent, /Selection not shared/);
    ui.dispose();
  }));

test('unsupported-only picks stay off presence; failed loads clear the saved selection', async () =>
  scope(async (s) => {
    const { presence, writes } = artifact();
    const ui = shareSelection(s);
    await wait();
    s.viewer.select(s.instance('simulation', 'simulation', { name: 'playback' } as any));
    await wait();
    assert.deepEqual(presence.at(-1), { golf_selection: null });
    assert.match(s.status.textContent, /1 unsupported/);
    s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(1v1)'] });
    s.viewer.emit('error');
    await wait(180);
    assert.deepEqual(presence.at(-1), { golf_selection: null });
    assert.deepEqual(writes.at(-1), ['delete']);
    ui.dispose();
  }));

test('clear queues a delete behind an in-flight write, never restores a stale record', async () =>
  scope(async (s) => {
    const { presence, writes } = artifact();
    let release!: () => void;
    let started!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const began = new Promise<void>((resolve) => {
      started = resolve;
    });
    (globalThis as any).claude.use = async (name: string) => {
      if (name === 'user')
        return {
          async isOwner() {
            return true;
          },
        };
      if (name === 'room')
        return {
          async presence(data: any) {
            presence.push(data);
          },
          async canSendToClaudeSession() {
            return 'available';
          },
        };
      return {
        doc() {
          return {
            async set(data: any) {
              writes.push(['set', data]);
              started();
              await gate;
            },
            async delete() {
              writes.push(['delete']);
            },
          };
        },
      };
    };
    const ui = shareSelection(s);
    await wait();
    s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(3v1)'] });
    await began;
    s.presenter.version = 8;
    await wait(110);
    release();
    await wait();
    assert.deepEqual(
      writes.map(([kind]) => kind),
      ['delete', 'set', 'delete'],
    );
    assert.deepEqual(presence.at(-1), { golf_selection: null });
    ui.dispose();
  }));

test('presence serializes picks and sends a final clear after a delayed write', async () =>
  scope(async (s) => {
    const calls: any[] = [];
    let release!: () => void;
    const blocked = new Promise<void>((resolve) => {
      release = resolve;
    });
    const { writes } = artifact();
    (globalThis as any).claude.use = async (name: string) =>
      name === 'room'
        ? {
            async presence(data: any) {
              calls.push(data);
              if (data.golf_selection?.selection[0]?.id === 'Face(1v1)') await blocked;
            },
            async canSendToClaudeSession() {
              return 'available';
            },
          }
        : name === 'user'
          ? {
              async isOwner() {
                return false;
              },
            }
          : undefined;
    const ui = shareSelection(s);
    await wait();
    s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(1v1)'] });
    await wait();
    s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(2v1)'] });
    await wait();
    assert.equal(
      calls.some((call) => call.golf_selection?.selection[0]?.id === 'Face(2v1)'),
      false,
    );
    s.presenter.version = 8;
    await wait(110);
    ui.dispose();
    release();
    await wait();
    assert.deepEqual(calls.at(-1), { golf_selection: null });
    assert.equal(
      calls.some((call) => call.golf_selection?.selection[0]?.id === 'Face(2v1)'),
      false,
    );
    assert.equal(writes.length, 0);
  }));

test('owner db clears after early close even when room or send availability stalls', async () => {
  for (const slow of ['room', 'send', 'db']) {
    await scope(async (s) => {
      const { writes } = artifact();
      let release!: () => void;
      const blocked = new Promise<void>((resolve) => {
        release = resolve;
      });
      const originalUse = (globalThis as any).claude.use;
      (globalThis as any).claude.use = async (name: string) => {
        if (name === slow && slow !== 'send') await blocked;
        const result = await originalUse(name);
        if (name === 'room' && slow === 'send')
          result.canSendToClaudeSession = async () => {
            await blocked;
            return 'available';
          };
        return result;
      };
      const ui = shareSelection(s);
      s.viewer.select({ instance: s.instance('bracket'), ids: ['Face(1v1)'] });
      ui.dispose();
      await wait();
      if (slow !== 'db') assert.deepEqual(writes.at(-1), ['delete'], slow);
      release();
      await wait();
      assert.deepEqual(writes.at(-1), ['delete'], slow);
      assert.equal(
        writes.some(([kind]) => kind === 'set'),
        false,
        slow,
      );
    });
  }
});

test('off-artifact copies a single pasteable line, never posts to a server', async () =>
  scope(async (s) => {
    const old = (globalThis as any).navigator;
    const copied: string[] = [];
    Object.defineProperty(globalThis, 'navigator', {
      configurable: true,
      value: {
        clipboard: {
          async writeText(line: string) {
            copied.push(line);
          },
        },
      },
    });
    try {
      const ui = shareSelection(s);
      s.viewer.select(
        { instance: s.instance('bracket', 'bracket_2'), ids: ['Face(2v1)'] },
        { instance: s.instance('bracket'), ids: ['Face(2v1)'] },
      );
      s.button.click();
      await wait();
      assert.deepEqual(copied, [
        'golf selection g7 v7: bracket_2 (bracket) Face(2v1), bracket Face(2v1)',
      ]);
      assert.match(s.status.textContent, /copy and paste into chat/);
      ui.dispose();
    } finally {
      Object.defineProperty(globalThis, 'navigator', { configurable: true, value: old });
    }
  }));
