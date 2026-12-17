// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// biome-ignore-all lint/suspicious/noExplicitAny: mock browser elements and Cinema models.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  assemblyComparisonReport,
  COMPARISON_COLOURS,
  createAssemblyComparison,
} from '../../examples/components/assembly-comparison.js';

class FakeElement {
  tag: string;
  children: FakeElement[] = [];
  hidden = false;
  disabled = false;
  textContent = '';
  title = '';
  type = '';
  value = '';
  className = '';
  style = { cssText: '' };
  dataset: Record<string, string> = {};
  attributes: Record<string, string> = {};
  listeners = new Map<string, () => void>();
  removed = false;
  constructor(tag: string) {
    this.tag = tag;
  }
  get options() {
    return this.children;
  }
  setAttribute(name: string, value: string) {
    this.attributes[name] = value;
  }
  addEventListener(type: string, listener: () => void) {
    this.listeners.set(type, listener);
  }
  append(...children: FakeElement[]) {
    this.children.push(...children);
  }
  replaceChildren(...children: FakeElement[]) {
    this.children = children;
  }
  remove() {
    this.removed = true;
  }
  click() {
    this.listeners.get('click')?.();
  }
  /** Every element below this one, depth first. */
  all(): FakeElement[] {
    return this.children.flatMap((child) => [child, ...child.all()]);
  }
}

const ref = (root: string, ...path: string[]) => ({ root, path });

/** A drawn model whose occurrence `root/<id>` has the leaves listed for the id. */
function model(name: string, occurrences: Record<string, number>) {
  const self: any = {
    name,
    hidden: false,
    // Paths the user hid, as Node.hidden reports them.
    hiddenPaths: new Set<string>(),
    node(path: string) {
      return { hidden: self.hiddenPaths.has(path) };
    },
    resolveOccurrence(reference: { root: string; path: string[] }) {
      if (reference.root !== name) return [];
      const count = occurrences[reference.path.join('/')] ?? 0;
      return Array.from({ length: count }, (_, i) => ({
        model: self,
        path: `/${reference.path.join('/')}/${i}`,
        bounds: () => ({ min: [0, 0, 0], max: [1, 1, 1] }),
      }));
    },
  };
  return self;
}

function meta(overrides: any = {}) {
  return {
    schema: 1,
    created_at: 20,
    before: { input: 'so100', label: 'SO100', artifact: 'so100', fingerprint: 'f-before' },
    after: { input: 'so101', label: 'SO101', artifact: 'so101', fingerprint: 'f-after' },
    frame: {
      after_to_before: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1],
      source: 'identity',
    },
    automatic: true,
    import: {
      before: { is_complete: true, faces_skipped: 0, warnings: [] },
      after: { is_complete: false, faces_skipped: 3, warnings: ['NotPlaced'], repairs: 0 },
    },
    placements: [
      // A motor drawn by two leaves (two bodies), moved and modified.
      {
        id: 'p0',
        before: ref('so100', 'motor'),
        after: ref('so101', 'motor'),
        statuses: ['moved', 'modified'],
        relationship: 'one_to_one',
        group: null,
        movement: { translation: 2, rotation: 0 },
        reasons: ['pose differs'],
        detail: 'd0',
      },
      {
        id: 'p1',
        label: 'Base_08q',
        before: ref('so100', 'base'),
        after: ref('so101', 'base'),
        statuses: ['unchanged'],
        relationship: 'one_to_one',
        group: null,
        movement: null,
        reasons: [],
        detail: 'd1',
      },
      {
        id: 'p2',
        before: ref('so100', 'horn'),
        after: null,
        statuses: ['removed'],
        relationship: 'removed',
        group: null,
        movement: null,
        reasons: [],
        detail: null,
      },
      {
        id: 'p3',
        before: ref('so100', 'case'),
        after: ref('so101', 'case'),
        statuses: ['uncertain', 'moved'],
        relationship: 'split',
        group: 'g0',
        confirmed: false,
        movement: { translation: 1, rotation: 1.2, orientation_uncertain: true },
        reasons: [],
        detail: 'd2',
      },
    ],
    contexts: {
      after: { overlay: 'shared', placements: { p2: [ref('shared', 'removed-horn')] } },
      before: { overlay: null, placements: {} },
    },
    details: [
      {
        id: 'd0',
        placements: ['p0'],
        status: 'exact',
        method: 'exact',
        deviation: null,
        fallback: null,
        skipped: 0,
        ignored: 0,
        totals: { common: 10, removed: 1, added: 2, net: 1 },
        error: null,
        views: {
          after: {
            // The same overlay as the after context: each view claims its own leaves.
            overlay: 'shared',
            regions: {
              removed: [ref('shared', 'd0-removed')],
              added: [ref('shared', 'd0-added')],
              common: [],
            },
            replaces: [ref('so101', 'motor')],
          },
        },
      },
      {
        id: 'd1',
        placements: ['p1'],
        status: 'failed',
        method: null,
        deviation: null,
        fallback: null,
        skipped: 0,
        ignored: 0,
        totals: null,
        error: 'Boolean failed',
        views: {},
      },
      {
        id: 'd2',
        placements: ['p3'],
        status: 'mesh',
        method: 'mesh',
        deviation: 0.05,
        fallback: 'exact failed',
        skipped: 1,
        ignored: 0,
        totals: { common: 5, removed: 0.5, added: 0.25, net: -0.25 },
        error: null,
        views: {
          after: {
            overlay: 'shared',
            regions: { removed: [ref('shared', 'missing')], added: [], common: [] },
            replaces: [ref('so101', 'case')],
          },
        },
      },
    ],
    hypotheses: [
      // The case may have split into itself and the motor: both are after placements.
      {
        kind: 'split',
        before: [ref('so100', 'case')],
        after: [ref('so101', 'case'), ref('so101', 'motor')],
        reasons: ['shared volume'],
      },
    ],
    issues: ['Six servo locations need inspection.'],
    ...overrides,
  };
}

function report(summary: any, status = 'complete') {
  return {
    status,
    error: null,
    stale_inputs: [],
    summary: { assembly_comparison: summary },
    overlays: { shared: { geometry: '/shared', fingerprint: 's' } },
  };
}

function catalogWith(summary: any) {
  return {
    models: {
      so100: { geometry: '/so100', fingerprint: 'f-before' },
      so101: { geometry: '/so101', fingerprint: 'f-after' },
    },
    reports: { compare: report(summary) },
  };
}

function fixture(catalog: any = catalogWith(meta()), loaded = ['so100', 'so101']) {
  // Later renders create elements too, so the fake document stays for the whole test file.
  (globalThis as any).document = { createElement: (tag: string) => new FakeElement(tag) };
  (globalThis as any).Option = class extends FakeElement {
    constructor(text: string, value: string) {
      super('option');
      this.textContent = text;
      this.value = value;
    }
  };
  const models: Record<string, any> = {
    so100: model('so100', { motor: 2, base: 1, horn: 1, case: 1 }),
    so101: model('so101', { motor: 2, base: 1, case: 1 }),
  };
  const shared = model('shared', { 'removed-horn': 1, 'd0-removed': 1, 'd0-added': 2 });
  const layers = new Map<string, any[] | null>();
  const selected: any[] = [];
  const events = new Map<string, Set<() => void>>();
  const viewer = {
    on(name: string, listener: () => void) {
      if (!events.has(name)) events.set(name, new Set());
      events.get(name)?.add(listener);
      return () => events.get(name)?.delete(listener);
    },
    setDisplayLayer(name: string, rows: any[] | null) {
      layers.set(name, rows);
    },
    select(targets: any[]) {
      selected.push(targets);
    },
    camera: { fit() {} },
  };
  const stage = new FakeElement('div');
  const component = createAssemblyComparison({
    viewer: viewer as any,
    stage: stage as any,
    catalog,
    findModel: (artifact: string) => (loaded.includes(artifact) ? models[artifact] : undefined),
    findOverlay: (_report: string, name: string) => (name === 'shared' ? shared : undefined),
  });
  /** The style the comparison layer gives a model or one of its leaves. */
  const style = (name: string, path = '') =>
    layers
      .get('assembly-comparison')
      ?.find(
        (row) =>
          (row.target.model?.name ?? row.target.name) === name && (row.target.path ?? '') === path,
      )?.style;
  const panel = stage.children.find((child) => child.className === 'golf-assembly-comparison');
  // `state` is null without a report; the tests read it after one is chosen.
  return {
    component: component as any,
    layers,
    style,
    stage,
    panel: panel as FakeElement,
    selected,
    shared,
    models,
    emit: (name: string) => {
      for (const listener of events.get(name) ?? []) listener();
    },
    listening: (name: string) => events.get(name)?.size ?? 0,
  };
}

/** A status fill with the outline of a proposed group's member. */
const proposed = (colour: string) => ({ color: colour, outline: COMPARISON_COLOURS.proposed });

test('comparison issues are counted in a closed list on the local panel', () => {
  const { panel } = fixture(catalogWith(meta({ issues: ['First issue', 'Second issue'] })));
  const list = panel
    .all()
    .find(
      (element) =>
        element.tag === 'details' && element.children[0]?.textContent === '2 comparison issues',
    );
  assert.ok(list);
  assert.equal(list.attributes.open, undefined);
  assert.deepEqual(
    list.children[1]?.children.map((item) => item.textContent),
    ['First issue', 'Second issue'],
  );
});

test('the report is presented only when complete, current and well formed', () => {
  const catalog = catalogWith(meta());
  assert.ok(assemblyComparisonReport(catalog.reports.compare, catalog));
  const rejected: [string, any][] = [
    ['future schema', { ...meta(), schema: 2 }],
    ['unknown status', meta({ placements: [{ ...meta().placements[0], statuses: ['gone'] }] })],
    ['failed without error', meta({ details: [{ ...meta().details[1], error: null }] })],
    [
      'path that is not a list',
      meta({ placements: [{ ...meta().placements[0], after: { root: 'so101', path: 'motor' } }] }),
    ],
    [
      'detail of an unknown placement',
      meta({ details: [{ ...meta().details[0], placements: ['p9'] }] }),
    ],
    [
      'placement of an unknown detail',
      meta({ placements: [{ ...meta().placements[0], detail: 'd9' }] }),
    ],
    ['empty label', meta({ placements: [{ ...meta().placements[1], label: '' }] })],
    [
      'non-boolean orientation',
      meta({
        placements: [
          {
            ...meta().placements[0],
            movement: { translation: 1, rotation: 0, orientation_uncertain: 1 },
          },
        ],
      }),
    ],
    [
      'non-boolean confirmation',
      meta({ placements: [{ ...meta().placements[3], confirmed: 'yes' }] }),
    ],
    ['short transform', meta({ frame: { after_to_before: [1, 0, 0], source: 'identity' } })],
    [
      'view of an unknown side',
      meta({
        details: [{ ...meta().details[0], views: { middle: meta().details[0].views.after } }],
      }),
    ],
  ];
  for (const [why, summary] of rejected) {
    const next = catalogWith(summary);
    assert.equal(assemblyComparisonReport(next.reports.compare, next), null, why);
  }
  // Either side rebuilt since the comparison: the report is stale in both directions.
  for (const side of ['so100', 'so101'] as const) {
    const next: any = catalogWith(meta());
    next.models[side].fingerprint = 'rebuilt';
    assert.equal(assemblyComparisonReport(next.reports.compare, next), null, side);
  }
  const stale: any = catalogWith(meta());
  stale.reports.compare.stale_inputs = ['so101'];
  assert.equal(assemblyComparisonReport(stale.reports.compare, stale), null);
  assert.equal(assemblyComparisonReport(report(meta(), 'failed'), catalog), null);
});

test('the overview colours every leaf of each placement in the after assembly', () => {
  const { component, style, layers } = fixture();
  assert.equal(component.state.mode, 'overview');
  assert.equal(component.state.context, 'after');
  // The before model is hidden as a whole; the after model keeps its own styles.
  assert.deepEqual(style('so100'), { hidden: true });
  assert.equal(style('so101'), undefined);
  // Moved and modified shows one colour on both leaves; the panel keeps both statuses.
  // The motor and case are members of a proposed split: an outline, with the status fill kept.
  assert.deepEqual(style('so101', '/motor/0'), proposed(COMPARISON_COLOURS.modified));
  assert.deepEqual(style('so101', '/motor/1'), proposed(COMPARISON_COLOURS.modified));
  assert.equal(style('so101', '/base/0'), undefined, 'unchanged keeps its file colours');
  assert.deepEqual(style('so101', '/case/0'), proposed(COMPARISON_COLOURS.uncertain));
  // The removed horn comes from the after context's overlay; nothing else in it is shown.
  assert.deepEqual(style('shared'), { hidden: true });
  assert.deepEqual(style('shared', '/removed-horn/0'), { color: COMPARISON_COLOURS.removed });
  assert.equal(
    style('shared', '/d0-added/0'),
    undefined,
    'detail regions wait for the details view',
  );
  assert.deepEqual(
    layers.get('assembly-comparison-helpers'),
    [],
    'the active overlay is not masked',
  );
  assert.deepEqual(component.state.placements, { p0: 2, p1: 1, p2: 1, p3: 1 });
});

test('two exports with the same assembly name have distinct context buttons', () => {
  const report = meta();
  report.before.label = report.after.label = 'Arm';
  const { panel } = fixture(catalogWith(report));
  const labels = panel.all().map((element) => element.textContent);
  assert.ok(labels.includes('Before'));
  assert.ok(labels.includes('After'));
});

test('details replace only the compared leaves and report each detail state', () => {
  const { component, style, panel } = fixture();
  component.setView({ mode: 'details' });
  assert.deepEqual(component.state.details, { d0: 'shown', d1: 'failed', d2: 'unavailable' });
  assert.equal(style('so101', '/motor/0')?.hidden, true);
  assert.equal(style('so101', '/motor/1')?.hidden, true);
  assert.deepEqual(style('shared', '/d0-removed/0'), { color: COMPARISON_COLOURS.removed });
  assert.deepEqual(style('shared', '/d0-added/1'), { color: COMPARISON_COLOURS.added });
  // The unavailable detail keeps its overview highlight and does not hide its source.
  assert.deepEqual(style('so101', '/case/0'), proposed(COMPARISON_COLOURS.uncertain));
  // The failed detail keeps the overview: unchanged has no highlight.
  assert.equal(style('so101', '/base/0'), undefined);
  const text = panel
    .all()
    .map((element) => element.textContent)
    .join('\n');
  assert.match(text, /Detail d1 failed: Boolean failed/);
  assert.match(text, /Detail d2 cannot be shown: its removed region is missing/);
  assert.match(text, /mesh fallback \(accuracy ±0.050 mm\)/);
  assert.match(text, /SO101 import is incomplete .* absences are provisional/);
  assert.match(text, /potential split \(g0\)/);
  // A labelled placement is named by its label; a symmetric move claims no angle.
  assert.match(text, /Base_08q/);
  assert.match(text, /moved 2.00 mm, 0.00°/);
  assert.match(text, /moved 1.00 mm, orientation uncertain/);
  assert.doesNotMatch(text, /68.8°/);
  // Totals add d0 and d2's values and leave the failed detail out.
  assert.match(
    text,
    /2 details: removed 1.500 mm³, added 2.250 mm³, net 0.7500 mm³; 1 without values excluded/,
  );
  component.setView({ mode: 'overview' });
  assert.deepEqual(style('so101', '/motor/0'), proposed(COMPARISON_COLOURS.modified));
  assert.equal(style('shared', '/d0-added/0'), undefined);
});

test('the before context shows the before assembly and details not prepared for it', () => {
  const { component, style, layers } = fixture();
  component.setView({ context: 'before', mode: 'details' });
  assert.deepEqual(style('so101'), { hidden: true });
  assert.equal(style('so100'), undefined);
  assert.deepEqual(style('so100', '/horn/0'), { color: COMPARISON_COLOURS.removed });
  // Before members draw through their own placements.
  assert.deepEqual(style('so100', '/case/0'), proposed(COMPARISON_COLOURS.uncertain));
  assert.deepEqual(style('so100', '/motor/1'), proposed(COMPARISON_COLOURS.modified));
  assert.deepEqual(component.state.details, {
    d0: 'not-prepared',
    d1: 'failed',
    d2: 'not-prepared',
  });
  // No view uses the shared overlay here, so it stays masked as a whole.
  assert.deepEqual(
    layers.get('assembly-comparison-helpers')?.map((row) => row.target.name),
    ['shared'],
  );
  assert.throws(() => component.setView({ context: 'middle' }));
});

test('a confirmed group is not labelled potential', () => {
  // Without a proposed group, so only the placement's own relationship is described.
  const summary = meta({ hypotheses: [] });
  summary.placements[3].confirmed = true;
  const { panel } = fixture(catalogWith(summary));
  const text = panel
    .all()
    .map((element) => element.textContent)
    .join('\n');
  assert.match(text, /; split \(g0\)/);
  assert.doesNotMatch(text, /potential/);
});

test('a placement row selects all of its leaves', () => {
  const { panel, selected } = fixture();
  const row = panel.all().find((element) => element.dataset.placement === 'p0');
  row?.children.find((child) => child.className === 'golf-comparison-focus')?.click();
  assert.deepEqual(
    selected[0].map((leaf: any) => leaf.path),
    ['/motor/0', '/motor/1'],
  );
});

test('missing models, stale reports and suspension leave the scene to the page', () => {
  const missing = fixture(undefined, ['so101']);
  assert.equal(missing.component.state.error, 'The compared models are not loaded.');
  assert.equal(missing.layers.get('assembly-comparison'), null);
  assert.equal(missing.stage.dataset.comparison, 'unavailable');

  const stale: any = catalogWith(meta());
  stale.models.so101.fingerprint = 'rebuilt';
  const hidden = fixture(stale);
  assert.equal(hidden.component.state, null);
  assert.equal(hidden.panel.hidden, true);
  // A rejected report's overlays stay masked: they are regions, not ordinary geometry.
  assert.deepEqual(
    hidden.layers.get('assembly-comparison-helpers')?.map((row) => row.target.name),
    ['shared'],
  );

  const shown = fixture();
  shown.component.setSuspended('playback', true);
  assert.equal(shown.layers.get('assembly-comparison'), null);
  shown.component.setSuspended('playback', false);
  assert.deepEqual(shown.style('so100'), { hidden: true });
  assert.throws(() => shown.component.setSuspended('other', true));
  shown.component.dispose();
  assert.equal(shown.layers.get('assembly-comparison'), null);
  assert.equal(shown.layers.get('assembly-comparison-helpers'), null);
  assert.equal(shown.panel.removed, true);
  assert.equal(shown.stage.dataset.comparison, undefined);
});

test('the newest valid report is chosen and an update keeps the view', () => {
  const catalog: any = catalogWith(meta());
  catalog.reports.older = report(meta({ created_at: 5 }));
  const { component, panel } = fixture(catalog);
  assert.equal(component.state.report, 'compare');
  const picker = panel.children.find((child) => child.tag === 'select');
  assert.equal(picker?.hidden, false);
  component.setView({ mode: 'details' });
  component.update(catalog);
  assert.equal(component.state.mode, 'details');
  delete catalog.reports.compare;
  component.update(catalog);
  assert.equal(component.state.report, 'older');
  assert.equal(component.state.mode, 'overview', 'another report starts at its overview');
});

test('import evidence: repaired voids alone leave absences firm, other warnings do not', () => {
  const firm = meta();
  firm.import.after = {
    is_complete: true,
    faces_skipped: 0,
    warnings: ['void repaired', 'void repaired'],
    repairs: 2,
  };
  const text = (summary: any) =>
    fixture(catalogWith(summary))
      .panel.all()
      .map((element) => element.textContent)
      .join('\n');
  const repaired = text(firm);
  assert.doesNotMatch(repaired, /absences are provisional/);
  assert.match(
    repaired,
    /SO101 import repaired 2 voids and validated them; absences are not provisional/,
  );
  assert.match(repaired, /SO101 import: void repaired/, 'each warning is still shown');
  const partly = meta();
  partly.import.after = {
    is_complete: true,
    faces_skipped: 0,
    warnings: ['void repaired', 'unknown entity'],
    repairs: 1,
  };
  assert.match(text(partly), /SO101 import is incomplete .* absences are provisional/);
  const missing = meta();
  missing.import.after = { is_complete: true, faces_skipped: 0, warnings: ['x'] };
  assert.match(text(missing), /absences are provisional/, 'repairs default to 0');
  for (const repairs of [-1, 1.5, 2]) {
    const bad = meta();
    bad.import.after = { is_complete: true, faces_skipped: 0, warnings: ['x'], repairs };
    const catalog = catalogWith(bad);
    assert.equal(assemblyComparisonReport(catalog.reports.compare, catalog), null, String(repairs));
  }
});

test('a proposed group is listed as unconfirmed with every member', () => {
  const { panel, selected } = fixture();
  const proposal = panel.all().find((element) => element.dataset.hypothesis === 'h0');
  assert.ok(proposal);
  const button = proposal.children[0];
  assert.equal(button.textContent, 'Potential split (not confirmed): case → case + motor');
  button.click();
  // The housing (case) and the motor's two leaves: the primary member is not dropped.
  assert.deepEqual(selected[0].map((leaf: any) => leaf.path).sort(), [
    '/case/0',
    '/motor/0',
    '/motor/1',
  ]);
  const row = panel.all().find((element) => element.dataset.placement === 'p0');
  assert.match(row?.children.at(-1)?.textContent ?? '', /member of potential split h0/);
  for (const hypotheses of [
    [{ kind: 'guess', before: [], after: [ref('so101', 'case')] }],
    [{ kind: 'merge', before: [], after: [] }],
  ]) {
    const catalog = catalogWith(meta({ hypotheses }));
    assert.equal(assemblyComparisonReport(catalog.reports.compare, catalog), null);
  }
});

test('off releases the scene and reports when the comparison draws', () => {
  const { component, layers } = fixture();
  const changes: boolean[] = [];
  component.onActiveChange((on: boolean) => changes.push(on));
  assert.equal(component.active, true);
  component.setView({ mode: 'off' });
  assert.equal(component.active, false);
  assert.equal(layers.get('assembly-comparison'), null);
  assert.deepEqual(
    layers.get('assembly-comparison-helpers')?.map((row) => row.target.name),
    ['shared'],
  );
  component.setView({ mode: 'overview' });
  component.setSuspended('playback', true);
  component.setSuspended('playback', false);
  component.dispose();
  assert.deepEqual(changes, [false, true, false, true, false]);
});

test('a detail is hidden with a part the user hid, also while details are shown', () => {
  const { component, style, models, emit, listening, panel } = fixture();
  component.setView({ mode: 'details' });
  assert.equal(component.state.details.d0, 'shown');
  // The user hides the motor's first leaf; the detail and its regions follow.
  models.so101.hiddenPaths.add('/motor/0');
  emit('modelvisibilitychange');
  assert.equal(component.state.details.d0, 'hidden');
  assert.equal(style('shared', '/d0-removed/0'), undefined, 'the removed region is not drawn');
  assert.notEqual(style('so101', '/motor/1')?.hidden, true, 'the other leaf is not replaced');
  assert.match(
    panel
      .all()
      .map((element) => element.textContent)
      .join('\n'),
    /Detail d0 is hidden with a part you hid/,
  );
  // An ancestor's hide counts as well.
  models.so101.hiddenPaths.clear();
  models.so101.hiddenPaths.add('/motor');
  emit('modelvisibilitychange');
  assert.equal(component.state.details.d0, 'hidden');
  models.so101.hiddenPaths.clear();
  emit('modelvisibilitychange');
  assert.equal(component.state.details.d0, 'shown');
  assert.deepEqual(style('shared', '/d0-removed/0'), { color: COMPARISON_COLOURS.removed });
  component.dispose();
  assert.equal(listening('modelvisibilitychange'), 0, 'disposal stops listening');
});

test('a detail without regions needs no overlay, and one with regions does', () => {
  const zero = meta();
  zero.details[0].views.after = {
    overlay: null,
    regions: { removed: [], added: [], common: [] },
    replaces: [ref('so101', 'motor')],
  };
  const { component, style } = fixture(catalogWith(zero));
  component.setView({ mode: 'details' });
  // Zero change: the motor is replaced by nothing, and no overlay is claimed for it.
  assert.equal(component.state.details.d0, 'shown');
  assert.equal(style('so101', '/motor/0')?.hidden, true);
  const dangling = meta();
  dangling.details[0].views.after.overlay = null;
  const catalog = catalogWith(dangling);
  assert.equal(assemblyComparisonReport(catalog.reports.compare, catalog), null);
});

test('regions that could not be made into geometry are reported, with their totals kept', () => {
  const summary = meta();
  // As the worker writes it: totals, no view, an error and the count of skipped regions.
  summary.details[0] = {
    ...summary.details[0],
    skipped: 2,
    error: 'Cannot display 2 material regions',
    views: {},
  };
  const { component, panel } = fixture(catalogWith(summary));
  component.setView({ mode: 'details' });
  assert.equal(component.state.details.d0, 'unavailable');
  const text = panel
    .all()
    .map((element) => element.textContent)
    .join('\n');
  assert.match(text, /Detail d0 cannot be shown: Cannot display 2 material regions\./);
  assert.match(text, /detail: unavailable/);
  assert.match(text, /2 details: removed 1.500 mm³/, 'its totals still count');
  const partial = meta();
  partial.details[0].skipped = 1;
  const drawn = fixture(catalogWith(partial));
  drawn.component.setView({ mode: 'details' });
  assert.match(
    drawn.panel
      .all()
      .map((element) => element.textContent)
      .join('\n'),
    /Detail d0 is drawn without 1 region that could not be made into geometry/,
  );
  for (const skipped of [-1, 0.5]) {
    const bad = meta();
    bad.details[0].skipped = skipped;
    const catalog = catalogWith(bad);
    assert.equal(assemblyComparisonReport(catalog.reports.compare, catalog), null);
  }
});

test('in details a row selects the regions that replace its placement', () => {
  const { component, panel, selected } = fixture();
  component.setView({ mode: 'details' });
  const row = panel.all().find((element) => element.dataset.placement === 'p0');
  row?.children.find((child) => child.className === 'golf-comparison-focus')?.click();
  assert.deepEqual(selected[0].map((leaf: any) => `${leaf.model.name}${leaf.path}`).sort(), [
    'shared/d0-added/0',
    'shared/d0-added/1',
    'shared/d0-removed/0',
  ]);
  component.setView({ mode: 'overview' });
  panel
    .all()
    .find((element) => element.dataset.placement === 'p0')
    ?.children.find((child) => child.className === 'golf-comparison-focus')
    ?.click();
  assert.deepEqual(
    selected[1].map((leaf: any) => leaf.path),
    ['/motor/0', '/motor/1'],
  );
});
