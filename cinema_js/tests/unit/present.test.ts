// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Instance } from '../../src/api/model.ts';
import { Section, type SectionOptions } from '../../src/api/section.ts';
import type { Viewer } from '../../src/api/viewer.ts';
import { StyleTable } from '../../src/core/style.ts';
import type { InspectReport } from '../../src/kernel/inspect.ts';
import { createPresenter, type Presentation } from '../../src/present/present.ts';

/** A load returns its model only once `loading`, if given, settles. */
function fakeViewer(onLoad?: (source: unknown) => void, loading?: Promise<void>) {
  const calls: unknown[][] = [];
  const part = (name: string) => {
    const instance = Object.create(Instance.prototype) as Instance;
    Object.defineProperties(instance, {
      name: { value: name },
      path: { value: name },
      faceIds: { value: ['top'] },
      presentationId: { value: (record: string) => record },
      faces: {
        value: (id: string | string[]) => ({
          style: (value: unknown) => calls.push(['face', name, id, value]),
        }),
      },
      style: { value: (value: unknown) => calls.push(['style', name, value]) },
      bounds: { value: () => ({ min: [0, 0, 0], max: [1, 1, 1] }) },
      centre: { value: () => [0, 0, 0] },
    });
    return instance;
  };
  const models = [
    {
      name: 'main',
      children: [part('a'), part('b')],
      remove: async () => calls.push(['remove', 'main']),
    },
    {
      name: 'ghost',
      children: [part('ghost')],
      remove: async () => calls.push(['remove', 'ghost']),
    },
    { name: 'new', children: [part('new')], remove: async () => calls.push(['remove', 'new']) },
    {
      name: 'extra',
      children: [part('extra')],
      remove: async () => calls.push(['remove', 'extra']),
    },
  ];
  let loads = 0;
  const sections: Section[] = [];
  const viewer = {
    get models() {
      return models.slice(0, loads);
    },
    get sections() {
      return [...sections];
    },
    sectionsChanged: (section: Section) => calls.push(['section', section.plane]),
    dropSection: (section: Section) => {
      sections.splice(sections.indexOf(section), 1);
      calls.push(['section', null]);
    },
    load: async (source: unknown) => {
      calls.push(['load', source]);
      onLoad?.(source);
      if (loading) await loading;
      return models[loads++];
    },
    styles: new StyleTable(),
    hiddenEdges: false,
    applyStyles: (model: string, entries: unknown) => calls.push(['applyStyles', model, entries]),
    restyle: (model: string) => calls.push(['restyle', model]),
    setHiddenEdges: (value: boolean) => calls.push(['hiddenEdges', value]),
    addSection: (value: SectionOptions) => {
      const section = new Section(viewer, value);
      if (value.name && sections.some((s) => s.name === value.name))
        throw new Error('duplicate name');
      sections.push(section);
      calls.push(['section', section.plane]);
      return section;
    },
    annotate: (value: unknown) => {
      calls.push(['annotate', value]);
      return { dispose: () => calls.push(['dispose']) };
    },
    camera: {
      fit: (value: unknown) => calls.push(['fit', value]),
      setView: (view: unknown, options: unknown) => calls.push(['view', view, options]),
    },
  } as unknown as Viewer;
  return { viewer, calls, models };
}

test('present reconciles named sections in place and resets omitted options', async () => {
  const { viewer } = fakeViewer();
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  const plane: [number, number, number, number] = [0, 0, 2, 4];
  await presenter.present(
    {
      sections: [
        {
          name: 'cut-a',
          plane,
          handle: true,
          show: true,
          hatch: true,
          ghost: true,
          union: true,
          models: ['main'],
        },
        { name: 'cut-b', plane },
      ],
    },
    1,
  );
  const [a, b] = presenter.sections;
  assert.deepEqual(a.plane, [0, 0, 1, 2]);
  assert.equal(a.options.handle, true);
  assert.deepEqual(viewer.sections, [a, b]);
  a.set({ plane: [1, 0, 0, 3] });
  assert.deepEqual(presenter.sections[0].plane, [1, 0, 0, 3]);
  await presenter.present(
    {
      sections: [
        { name: 'cut-a', plane },
        { name: 'cut-b', remove: true },
      ],
    },
    1,
  );
  assert.deepEqual(presenter.sections, [a]);
  assert.deepEqual(a.plane, [0, 0, 1, 2]);
  assert.equal(a.options.handle, false);
  assert.equal(a.options.show, false);
  assert.equal(a.options.hatch, false);
  assert.equal(a.options.ghost, false);
  assert.equal(a.options.union, false);
  assert.equal(a.options.models, null);
  (presenter.sections as Section[]).length = 0;
  assert.deepEqual(presenter.sections, [a]);
  await presenter.present({}, 1);
  assert.deepEqual(viewer.sections, []);
  assert.deepEqual(presenter.sections, []);
});

test('framing accepts named sections and separate feature cuts, not legacy sections', async () => {
  const { viewer, calls } = fakeViewer();
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  const plane: [number, number, number, number] = [0, 0, 1, 2];
  for (const sections of [undefined, [], [{ name: 'cut', plane }]]) {
    await presenter.present({ frame: ['a'], sections }, 1);
    assert.equal(presenter.sections.length, sections?.length ?? 0);
    assert.ok(calls.some((c) => c[0] === 'applyStyles' && c[1] === 'main'));
  }
  await presenter.present(
    { frame: ['a'], feature_section: { planes: [plane, plane], ghost: true } },
    1,
  );
  assert.equal(viewer.sections.length, 2);
  assert.deepEqual(presenter.sections, []);
  assert.ok(
    viewer.sections.every((s) => s.name === undefined && s.options.ghost && s.options.union),
  );
  for (const section of [plane, [plane]])
    await assert.rejects(
      presenter.present({ section } as unknown as Presentation, 1),
      /replaced by named sections/,
    );
  await assert.rejects(
    presenter.present({ sections: [{ name: 'cut', plane: [0, 0, 0, 0] }] }, 1),
    /nonzero normal/,
  );
});

test('versionless presentations keep the model without resolving a version', async () => {
  const { viewer, calls, models } = fakeViewer();
  const resolved: number[] = [];
  const presenter = createPresenter(viewer, {
    model: (v) => {
      resolved.push(v);
      return `model-${v}`;
    },
  });
  await presenter.present({}, null);
  await presenter.present({}, undefined);
  assert.deepEqual(resolved, []);
  assert.equal(presenter.model, undefined);
  assert.equal(presenter.version, undefined);
  await presenter.present({ sections: [{ name: 'cut', plane: [0, 0, 1, 2] }] }, 1);
  await presenter.present({ parts: ['a'], faces: ['top'] }, null);
  await presenter.present({}, undefined);
  assert.deepEqual(resolved, [1]);
  assert.equal(presenter.model, models[0]);
  assert.equal(presenter.version, 1);
  assert.ok(!calls.some((c) => c[0] === 'remove'));
  assert.ok(calls.some((c) => c[0] === 'face' && c[3] !== null));
  assert.deepEqual(calls.filter((c) => c[0] === 'section').at(-1), ['section', null]);
});

test('faces with two parts shown is an error', async () => {
  const { viewer } = fakeViewer();
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  await assert.rejects(presenter.present({ faces: ['top'] }, 1), {
    message: 'Face IDs need exactly one displayed part',
  });
});

test('compare_version loads a ghost and styles it', async () => {
  const { viewer, calls } = fakeViewer();
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  await presenter.present({ compare_version: 2 }, 1);
  assert.deepEqual(
    calls.filter((c) => c[0] === 'load'),
    [
      ['load', 'model-1'],
      ['load', 'model-2'],
    ],
  );
  assert.deepEqual(
    calls.find((c) => c[0] === 'style' && c[1] === 'ghost'),
    ['style', 'ghost', { color: '#ba9cff', opacity: 0.3, pickable: false }],
  );
});

test('extras load an analysis result over the model and go with the next presentation', async () => {
  const { viewer, calls, models } = fakeViewer();
  const presenter = createPresenter(viewer, {
    model: (v) => `model-${v}`,
    extras: (name) => `extras-${name}`,
    accent: '#123456',
  });
  await presenter.present({ extras: 'size-1' }, 1);
  assert.deepEqual(
    calls.filter((c) => c[0] === 'load'),
    [
      ['load', 'model-1'],
      ['load', 'extras-size-1'],
    ],
  );
  assert.deepEqual(
    calls.find((c) => c[0] === 'style' && c[1] === 'ghost'),
    ['style', 'ghost', { color: '#123456', pickable: false }],
  );
  assert.equal(calls.filter((c) => c[0] === 'remove').length, 0);
  await presenter.present({}, 1);
  assert.deepEqual(
    calls.filter((c) => c[0] === 'remove'),
    [['remove', 'ghost']],
  );
  // Hidden at once, so it goes from the screen even if its removal fails.
  assert.equal((models[1] as { hidden?: boolean }).hidden, true);
});

test('model follows the new version even when a comparison model was loaded', async () => {
  const { viewer, models } = fakeViewer();
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  assert.equal(presenter.model, undefined);
  await presenter.present({ compare_version: 2 }, 1);
  assert.equal(presenter.model, models[0]);
  await presenter.present({}, 3);
  assert.equal(presenter.version, 3);
  assert.equal(presenter.model, models[2]);
});

test('failed version load keeps the previous model, version and sections', async () => {
  const { viewer, models } = fakeViewer((source) => {
    if (source === 'model-2') throw new Error('load failed');
  });
  const user = viewer.addSection({ name: 'user', plane: [0, 0, 1, 0] });
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  await presenter.present({ sections: [{ name: 'old', plane: [1, 0, 0, 0] }] }, 1);
  const agent = presenter.sections[0];
  await assert.rejects(presenter.present({ sections: [{ name: 'user', remove: true }] }, 2), {
    message: 'load failed',
  });
  assert.equal(presenter.model, models[0]);
  assert.equal(presenter.version, 1);
  assert.deepEqual(viewer.sections, [user, agent]);
  assert.deepEqual(presenter.sections, [agent]);
});

test('measurements show native units, precision and status', async (t) => {
  const originalDocument = globalThis.document;
  globalThis.document = {
    createElement: () => {
      const children: { textContent: string }[] = [];
      return {
        append: (...nodes: { textContent: string }[]) => children.push(...nodes),
        get textContent() {
          return children.map((node) => node.textContent).join('');
        },
        set textContent(value: string) {
          children.length = 0;
          children.push({ textContent: value });
        },
      };
    },
  } as unknown as Document;
  t.after(() => {
    globalThis.document = originalDocument;
  });
  const { viewer, calls } = fakeViewer();
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  const report = (
    field: string,
    value: number,
    unit: string,
    status = 'ClosedForm',
    error?: number,
  ): InspectReport => ({
    items: [
      {
        selection: 0,
        kind: 'Plane',
        basis: [],
        measurements: [{ field, value, unit, status, error, sources: [0], witnesses: [] }],
      },
    ],
    pairs: [],
    totals: [],
    diagnostics: [],
  });
  const inspect = (native: InspectReport) => {
    viewer.inspect = async () => ({ values: {}, report: native });
  };
  const measure = (field?: string) =>
    presenter.present({ measurement: { surfaces: [{ part: 'a', face: 'top' }], field } }, 1);
  const content = () => {
    const annotation = calls.filter((c) => c[0] === 'annotate').at(-1)?.[1] as {
      content: HTMLElement;
    };
    return annotation.content.textContent;
  };
  inspect(report('Length', 0.004, 'mm', 'Estimated', 0.0001));
  await measure('length');
  assert.match(content(), /Length: 0\.00400 mm/);
  assert.match(content(), /Estimated/);
  assert.match(content(), /0\.0001/);
  inspect(report('Area', 0, 'mm²'));
  await measure('area');
  assert.equal(content(), 'Area: 0.00 mm²');
  inspect(report('Angle', 12, '°'));
  await measure('angle');
  assert.match(content(), /Angle: 12\.00 °/);
  await assert.rejects(measure('missing'), /Measurement missing is unavailable/);
});

test('reset disposes the annotation and clears styles', async () => {
  const { viewer, calls } = fakeViewer();
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  await presenter.present(
    {
      parts: ['a'],
      faces: ['top'],
      sections: [{ name: 'cut', plane: [0, 0, 1, 2] }],
      annotation: 'Note',
    },
    1,
  );
  presenter.reset();
  assert.ok(calls.some((c) => c[0] === 'dispose'));
  assert.ok(calls.some((c) => c[0] === 'style' && c[1] === 'b' && c[2] === null));
  assert.ok(calls.some((c) => c[0] === 'face' && c[1] === 'a' && c[3] === null));
  assert.ok(calls.some((c) => c[0] === 'section' && c[1] === null));
});

test('a present that is no longer current stops before styling', async () => {
  let current = true;
  const { viewer, calls, models } = fakeViewer(() => {
    current = false;
  });
  const presenter = createPresenter(viewer, {
    model: (v) => `model-${v}`,
    isCurrent: () => current,
  });
  await presenter.present({ parts: ['a'], faces: ['top'] }, 1);
  assert.ok(!calls.some((c) => c[0] === 'style' || c[0] === 'face'));
  // The load is kept, hidden, for when the version is asked for again.
  assert.equal((models[0] as { hidden?: boolean }).hidden, true);
  assert.equal(presenter.model, undefined);
  assert.ok(!calls.some((c) => c[0] === 'remove'));
});

test('a version shown again is shown without a new load, and the others are hidden', async () => {
  const { viewer, calls, models } = fakeViewer();
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  await presenter.present({}, 1);
  await presenter.present({}, 2);
  assert.equal((models[0] as { hidden?: boolean }).hidden, true);
  assert.equal((models[1] as { hidden?: boolean }).hidden, false);
  await presenter.present({}, 1);
  assert.deepEqual(
    calls.filter((c) => c[0] === 'load'),
    [
      ['load', 'model-1'],
      ['load', 'model-2'],
    ],
  );
  assert.equal(presenter.model, models[0]);
  assert.equal((models[0] as { hidden?: boolean }).hidden, false);
  assert.equal((models[1] as { hidden?: boolean }).hidden, true);
  assert.ok(!calls.some((c) => c[0] === 'remove'));
});

test('dispose hides and removes cached versions, comparison and extras', async () => {
  const { viewer, calls, models } = fakeViewer();
  const presenter = createPresenter(viewer, {
    model: (v) => `model-${v}`,
    extras: (name) => `extras-${name}`,
  });
  await presenter.present({}, 1);
  await presenter.present({ compare_version: 3, extras: 'result' }, 2);
  presenter.dispose();
  assert.deepEqual(
    calls.filter((c) => c[0] === 'remove'),
    [
      ['remove', 'new'],
      ['remove', 'extra'],
      ['remove', 'main'],
      ['remove', 'ghost'],
    ],
  );
  assert.ok(models.every((model) => (model as typeof model & { hidden?: boolean }).hidden));
  assert.equal(presenter.model, undefined);
  presenter.dispose();
  assert.equal(calls.filter((c) => c[0] === 'remove').length, 4);
});

test('a model load finishing after dispose is removed, not cached', async () => {
  let finish!: () => void;
  const loading = new Promise<void>((resolve) => {
    finish = resolve;
  });
  const { viewer, calls, models } = fakeViewer(undefined, loading);
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  const presenting = presenter.present({}, 1);
  await Promise.resolve();
  presenter.dispose();
  finish();
  await presenting;
  assert.equal((models[0] as (typeof models)[0] & { hidden?: boolean }).hidden, true);
  assert.deepEqual(
    calls.filter((c) => c[0] === 'remove'),
    [['remove', 'main']],
  );
  assert.equal(presenter.model, undefined);
  assert.equal(presenter.version, undefined);
});

test('user and page sections survive omission, reset, model switch and disposal', async () => {
  const { viewer } = fakeViewer();
  const user = viewer.addSection({ name: 'user', plane: [0, 0, 1, 3], handle: true });
  const page = viewer.addSection({ name: 'page', plane: [1, 0, 0, 0] });
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  const cut: Presentation = { sections: [{ name: 'cut', plane: [0, 1, 0, 1] }] };
  await presenter.present(cut, 1);
  await presenter.present({}, 1);
  assert.deepEqual(viewer.sections, [user, page]);
  await presenter.present(cut, 1);
  presenter.reset();
  assert.deepEqual(viewer.sections, [user, page]);
  await presenter.present(cut, 1);
  await presenter.present({}, 2);
  assert.deepEqual(viewer.sections, [user, page]);
  await presenter.present(cut, 2);
  presenter.dispose();
  assert.deepEqual(viewer.sections, [user, page]);
  assert.deepEqual(presenter.sections, []);
  assert.deepEqual(user.plane, [0, 0, 1, 3]);
});

test('explicit user entries update, remove and enable without agent ownership', async () => {
  const { viewer } = fakeViewer();
  const user = viewer.addSection({ name: 'user', plane: [0, 0, 1, 0] });
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  await presenter.present({ sections: [{ name: 'user', plane: [1, 0, 0, 2], handle: true }] }, 1);
  assert.deepEqual(viewer.sections, [user]);
  assert.deepEqual(user.plane, [1, 0, 0, 2]);
  assert.equal(user.options.handle, true);
  assert.deepEqual(presenter.sections, []);
  await presenter.present({ sections: [{ name: 'user', remove: true }] }, 1);
  assert.deepEqual(viewer.sections.slice(), []);
  await presenter.present({ sections: [{ name: 'user', plane: [0, 1, 0, 4] }] }, 1);
  presenter.dispose();
  assert.equal(viewer.sections[0].name, 'user');
});

test('ownership follows section identity, not a reused name', async () => {
  const { viewer } = fakeViewer();
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  const cut: Presentation = { sections: [{ name: 'cut', plane: [0, 0, 1, 0] }] };
  await presenter.present(cut, 1);
  presenter.sections[0].remove();
  assert.deepEqual(presenter.sections, []);
  const page = viewer.addSection({ name: 'cut', plane: [1, 0, 0, 0] });
  await assert.rejects(presenter.present(cut, 1), /belongs to page code/);
  await presenter.present({ sections: [{ name: 'cut', remove: true }] }, 1);
  presenter.dispose();
  assert.deepEqual(viewer.sections, [page]);
});

test('models names shown viewer models, not parts or cached hidden models', async () => {
  const { viewer } = fakeViewer();
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  await presenter.present({}, 1);
  for (const models of [['a'], ['missing']])
    await assert.rejects(
      presenter.present({ sections: [{ name: 'cut', plane: [0, 0, 1, 0], models }] }, 1),
      /not shown/,
    );
  await presenter.present(
    {
      compare_version: 2,
      sections: [{ name: 'cut', plane: [0, 0, 1, 0], models: ['main', 'ghost'] }],
    },
    1,
  );
  assert.deepEqual(presenter.sections[0].options.models, ['main', 'ghost']);
  await presenter.present({}, 3);
  await assert.rejects(
    presenter.present({ sections: [{ name: 'cut', plane: [0, 0, 1, 0], models: ['main'] }] }, 3),
    /not shown/,
  );
  assert.deepEqual(presenter.sections, []);
});

test('failed presentation clears its cuts but never applies its user removal', async () => {
  const { viewer } = fakeViewer();
  const user = viewer.addSection({ name: 'user', plane: [0, 0, 1, 0] });
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  await presenter.present({ sections: [{ name: 'old', plane: [1, 0, 0, 0] }] }, 1);
  await assert.rejects(
    presenter.present(
      {
        feature_section: { planes: [[0, 1, 0, 0]], ghost: true },
        sections: [
          { name: 'user', remove: true },
          { name: 'new', plane: [1, 0, 0, 2] },
        ],
        parts: ['missing'],
      },
      1,
    ),
    /unavailable/,
  );
  assert.deepEqual(viewer.sections, [user]);
  assert.deepEqual(presenter.sections, []);
});

test('a superseded presentation cannot install or clear the newer sections', async () => {
  const { viewer } = fakeViewer();
  const user = viewer.addSection({ name: 'user', plane: [0, 0, 1, 0] });
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  await presenter.present({}, 1);
  const load = viewer.load.bind(viewer);
  let finish!: () => void;
  const loading = new Promise<void>((resolve) => {
    finish = resolve;
  });
  viewer.load = async (...args) => {
    await loading;
    return load(...args);
  };
  const stale = presenter.present(
    {
      compare_version: 2,
      sections: [
        { name: 'user', remove: true },
        { name: 'stale', plane: [1, 0, 0, 0] },
      ],
    },
    1,
  );
  await Promise.resolve();
  await presenter.present({ sections: [{ name: 'latest', plane: [0, 1, 0, 0] }] }, 1);
  const latest = presenter.sections[0];
  finish();
  await stale;
  assert.deepEqual(viewer.sections, [user, latest]);
  assert.deepEqual(presenter.sections, [latest]);
});

test('reset or cancellation while loading extras cannot leave partial cuts', async () => {
  for (const reset of [false, true]) {
    let current = true;
    let finish!: (data: Uint8Array) => void;
    const { viewer } = fakeViewer();
    const user = viewer.addSection({ name: 'user', plane: [0, 0, 1, 0] });
    const presenter = createPresenter(viewer, {
      model: (v) => `model-${v}`,
      extras: () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
      isCurrent: () => current,
    });
    await presenter.present({ sections: [{ name: 'old', plane: [1, 0, 0, 0] }] }, 1);
    const pending = presenter.present(
      {
        extras: 'pending',
        feature_section: { planes: [[0, 1, 0, 0]], ghost: true },
        sections: [
          { name: 'user', remove: true },
          { name: 'stale', plane: [1, 0, 0, 2] },
        ],
      },
      1,
    );
    assert.ok(viewer.sections.some((section) => section.name === undefined));
    if (reset) presenter.reset();
    else current = false;
    finish(new Uint8Array());
    await pending;
    assert.deepEqual(viewer.sections, [user]);
    assert.deepEqual(presenter.sections, []);
  }
});

test('invalid entries are rejected before any user change', async () => {
  const { viewer } = fakeViewer();
  const user = viewer.addSection({ name: 'user', plane: [0, 0, 1, 0] });
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}` });
  const cut = { name: 'cut', plane: [0, 0, 1, 0] };
  for (const sections of [
    [cut, cut],
    [{ ...cut, name: '__private' }],
    [{ ...cut, name: '' }],
    [{ ...cut, name: 'é'.repeat(33) }],
    [{ ...cut, handle: 'bad' }],
    [{ ...cut, remove: true }],
    [{ ...cut, extra: true }],
    Array.from({ length: 9 }, (_, i) => ({ ...cut, name: String(i) })),
  ])
    await assert.rejects(presenter.present({ sections } as Presentation, 1));
  assert.deepEqual(viewer.sections, [user]);
});

test('past keep, the version shown longest ago is removed', async () => {
  const { viewer, calls, models } = fakeViewer();
  const presenter = createPresenter(viewer, { model: (v) => `model-${v}`, keep: 2 });
  await presenter.present({}, 1);
  await presenter.present({}, 2);
  await presenter.present({}, 1);
  await presenter.present({}, 3);
  // Version 2 was shown longest ago; version 1 was shown again after it.
  assert.deepEqual(
    calls.filter((c) => c[0] === 'remove'),
    [['remove', 'ghost']],
  );
  assert.equal(presenter.model, models[2]);
  assert.throws(() => createPresenter(viewer, { model: (v) => `model-${v}`, keep: 0 }), /keep/);
});
