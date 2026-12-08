// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import {
  createSystemDiagram,
  createSystemInspector,
  createSystemScopes,
  createViewer,
  loadSystemRecording,
  SYSTEM_THEMES,
  sampleSystem,
} from '/dist/cinema.js';

const check = (ok, message) => {
  if (!ok) throw new Error(message);
};
const frame = () => new Promise(requestAnimationFrame);
const near = (a, b, tolerance) => Math.abs(a - b) <= tolerance;
/** A CSS colour as `rgb(r, g, b)`, as computed styles give it. */
const rgb = (css) => {
  const context = document.createElement('canvas').getContext('2d');
  context.fillStyle = css;
  context.fillRect(0, 0, 1, 1);
  const [r, g, b] = context.getImageData(0, 0, 1, 1).data;
  return `rgb(${r}, ${g}, ${b})`;
};
/** Pixels of a canvas within a small distance of `colour` (`rgb(r, g, b)`). */
const pixelsOf = (canvas, colour) => {
  const [r, g, b] = colour.match(/\d+/g).map(Number);
  const data = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data;
  let count = 0;
  for (let i = 0; i < data.length; i += 4)
    if (
      data[i + 3] > 200 &&
      Math.abs(data[i] - r) + Math.abs(data[i + 1] - g) + Math.abs(data[i + 2] - b) < 40
    )
      count += 1;
  return count;
};
const degrees = (radians) => (((((radians * 180) / Math.PI) % 360) + 540) % 360) - 180;
let viewer;
let playback;
try {
  const recording = await (await fetch('/system_recording_v1.json')).json();
  viewer = createViewer(document.querySelector('#view'), { preloadKernel: false });
  playback = await loadSystemRecording(viewer, recording);
  check(playback.models.size === 2, 'the arm and the slider load');
  viewer.camera.setView('iso');
  viewer.camera.fit();
  const initial = await viewer.capture({ width: 600, height: 400 });

  // The slider's body is a child of the arm's: it moves out along the turning arm.
  const t = 1.5;
  playback.seek(t);
  const angle = sampleSystem(playback.recording, 'arm.node.position', t);
  const out = (sampleSystem(playback.recording, 'slider.node.position', t) + 0.1) * 1000;
  const slider = playback.models.get('slider');
  const arm = playback.models.get('arm');
  const toleranceMm = 1e-6;
  check(
    near(slider.position.x, out * Math.cos(angle), toleranceMm) &&
      near(slider.position.y, out * Math.sin(angle), toleranceMm),
    `slider sits ${out.toFixed(2)} mm out along the arm at ${degrees(angle).toFixed(1)}°`,
  );
  const toleranceDegrees = 1e-6;
  check(
    near(degrees((arm.rotation.z * Math.PI) / 180), degrees(angle), toleranceDegrees),
    'the arm turns by its recorded angle',
  );
  const final = await viewer.capture({ width: 600, height: 400 });
  const first = new Uint8Array(await initial.arrayBuffer());
  const last = new Uint8Array(await final.arrayBuffer());
  check(
    first.length !== last.length || first.some((x, i) => x !== last[i]),
    'render changes after seeking',
  );

  // Exaggeration triples the spring's stretch about its rest (0 m), not about the motion's
  // offset, which places the slider 100 mm out; the trace follows it.
  check(playback.tracePaths().length === 1, 'the slider centre has a trace');
  const [stretch] = playback.exaggeration;
  check(stretch.label === 'Spring stretch' && stretch.about === 0, 'the stretch scales about 0 m');
  playback.setExaggeration('Spring stretch', 3);
  const out3 = (3 * sampleSystem(playback.recording, 'slider.node.position', t) + 0.1) * 1000;
  check(
    near(slider.position.x, out3 * Math.cos(angle), 1e-6) &&
      near(slider.position.y, out3 * Math.sin(angle), 1e-6),
    `exaggeration ×3 puts the slider at ${out3.toFixed(2)} mm, on the arm`,
  );
  check(out3 > 0 && out3 < 210, 'the exaggerated slider stays on the 210 mm arm');
  const traced = playback.tracePaths()[0];
  check(traced.points.length >= 3, 'the trace has points');
  playback.setExaggeration('Spring stretch', 1);

  const host = document.querySelector('#ui');
  const inspector = createSystemInspector(host, playback, { viewer });
  await frame();
  // Light page: light theme; the colours are custom properties a page can override.
  check(inspector.element.dataset.theme === 'light', 'the inspector follows the light page');
  const bgOf = (element) =>
    getComputedStyle(element.shadowRoot.querySelector('.frame')).backgroundColor;
  check(
    bgOf(inspector.diagram.element) === rgb(SYSTEM_THEMES.light.bg),
    'light diagram background',
  );
  check(
    getComputedStyle(inspector.scopes.element).colorScheme === 'light',
    'the light theme sets color-scheme light',
  );
  host.style.setProperty('--system-bg', 'rgb(1, 2, 3)');
  check(bgOf(inspector.scopes.element) === 'rgb(1, 2, 3)', 'a page sets --system-bg');
  // One light-dark() value covers both themes; setTheme switches the inspector and its parts.
  host.style.setProperty('--system-bg', 'light-dark(rgb(1, 2, 3), rgb(4, 5, 6))');
  check(bgOf(inspector.scopes.element) === 'rgb(1, 2, 3)', 'light-dark --system-bg, light');
  inspector.setTheme('dark');
  check(
    inspector.scopes.element.dataset.theme === 'dark' &&
      getComputedStyle(inspector.scopes.element).colorScheme === 'dark',
    'setTheme dark reaches the scopes',
  );
  check(bgOf(inspector.scopes.element) === 'rgb(4, 5, 6)', 'light-dark --system-bg, dark');
  check(bgOf(inspector.measures.element) === 'rgb(4, 5, 6)', 'the measures follow the theme too');
  inspector.setTheme('auto');
  check(inspector.scopes.element.dataset.theme === 'light', 'auto returns to the light page');
  host.style.removeProperty('--system-bg');
  // Traces and exaggeration controls.
  const motion = inspector.element.shadowRoot.querySelector('#motion');
  check(!motion.hidden, 'the motion controls show');
  motion.querySelector('#traces').click();
  check(!playback.traces, 'the Traces button hides the traces');
  motion.querySelector('#traces').click();
  const exaggerate = motion.querySelector('input[data-exaggeration="0"]');
  exaggerate.value = '1';
  exaggerate.dispatchEvent(new Event('input'));
  check(playback.exaggeration[0].value === 3, 'the slider sets the exaggeration factor');
  exaggerate.value = '0';
  exaggerate.dispatchEvent(new Event('input'));
  check(playback.exaggeration[0].value === 1, 'the slider returns to the true motion');
  const diagram = inspector.diagram.element.shadowRoot;
  const scopes = inspector.scopes.element.shadowRoot;
  check(diagram.querySelectorAll('g.block').length === 5, 'five components at the top level');
  const value = diagram.querySelector('text[data-value="arm.node.across"]');
  check(value?.textContent.includes('rad/s'), 'arm speed shows on its wire with its unit');
  const before = value.textContent;
  playback.seek(0.3);
  await frame();
  await frame();
  check(value.textContent !== before, 'wire values follow the playback time');
  diagram
    .querySelector('g.wire[data-variable="arm.node.across"]')
    .dispatchEvent(new MouseEvent('click', { bubbles: true }));
  check(inspector.scopes.probes.includes('arm.node.across'), 'clicking a wire probes it');
  check(
    scopes.querySelector('[data-probe] [data-variable="arm.node.across"]'),
    'the probe scope plots the wire',
  );
  diagram
    .querySelector('g.block[data-id="motor"]')
    .dispatchEvent(new MouseEvent('click', { bubbles: true }));
  check(diagram.querySelector('g.block.selected[data-id="motor"]'), 'clicking a block selects it');
  check(
    [...scopes.querySelectorAll('.scope')].some((scope) => scope.dataset.title.startsWith('motor')),
    'a selected block plots its outputs',
  );
  diagram.querySelector('svg').dispatchEvent(new MouseEvent('click', { bubbles: true }));
  await frame();
  check(
    scopes.querySelector('.scope[data-title="Arm speed"]'),
    'clearing the selection shows the recording scopes',
  );
  // Series labels, a dashed series and a limit line in the legend.
  const armScope = scopes.querySelector('.scope[data-title="Arm speed"]');
  check(
    [...armScope.querySelectorAll('.series')]
      .map((e) => e.textContent)
      .join('|')
      .includes('T/c'),
    'series labels show in the legend',
  );
  check(armScope.querySelector('.swatch.dashed'), 'the dashed series has a dashed swatch');
  check(
    armScope.querySelector('.limit')?.textContent.includes('top speed limit'),
    'the limit is listed',
  );
  // The scope plots pixels and clicking it seeks.
  const canvas = scopes.querySelector('.scope[data-title="Arm speed"] canvas');
  const pixels = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data;
  let drawn = 0;
  for (let i = 3; i < pixels.length; i += 4) if (pixels[i] > 0) drawn += 1;
  check(drawn > 500, 'the arm speed scope draws its trace');
  // The limit line is drawn at 12 rad/s in the light limit colour.
  const limitPixels = pixelsOf(canvas, rgb(SYSTEM_THEMES.light.limit));
  check(limitPixels > 100, `the limit line is drawn (${limitPixels} pixels)`);
  playback.seek(0.25);
  await frame();
  const cursor = armScope.querySelector('.cursor');
  const beforeCursor = cursor.style.transform;
  const beforePlot = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data;
  playback.seek(0.75);
  await frame();
  const afterPlot = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data;
  check(!cursor.hidden && cursor.style.transform !== beforeCursor, 'seeking moves the plot cursor');
  check(
    beforePlot.every((value, i) => value === afterPlot[i]),
    'seeking preserves the cached plot pixels',
  );
  check(!armScope.querySelector('.label output'), 'the chart legend has no live readouts');
  const chartBox = canvas.getBoundingClientRect();
  const scopeHeight = armScope.getBoundingClientRect().height;
  canvas.dispatchEvent(
    new PointerEvent('pointermove', {
      clientX: chartBox.left + chartBox.width / 2,
      clientY: chartBox.top + chartBox.height / 2,
    }),
  );
  const inspection = armScope.querySelector('.inspection');
  check(
    !inspection.hidden && inspection.textContent.includes('rad/s'),
    'the cursor inspects chart values with units',
  );
  const inspected = inspection.textContent;
  playback.seek(0.5);
  await frame();
  check(inspection.textContent === inspected, 'playback does not change the inspected values');
  check(
    armScope.getBoundingClientRect().height === scopeHeight,
    'inspection does not reflow the chart',
  );
  canvas.dispatchEvent(new PointerEvent('pointerleave'));
  check(inspection.hidden, 'leaving the chart hides the inspected values');
  // Probing wires of two kinds of unit gives one probe row per kind.
  const other = inspector.diagram.model.wires.find(
    (w) => w.unit && !['rad/s', 'deg/s', 'rpm'].includes(w.unit),
  );
  if (other) {
    diagram
      .querySelector(`g.wire[data-variable="${other.variable}"]`)
      .dispatchEvent(new MouseEvent('click', { bubbles: true }));
    check(
      scopes.querySelectorAll('[data-probe]').length === 2,
      `rad/s and ${other.unit} probe on separate axes`,
    );
    inspector.scopes.probe(other.variable);
  }
  const rect = canvas.getBoundingClientRect();
  const at = {
    bubbles: true,
    pointerId: 1,
    clientX: rect.left + 58 + (rect.width - 66) * 0.75,
    clientY: rect.top + 40,
  };
  canvas.dispatchEvent(new PointerEvent('pointerdown', at));
  canvas.dispatchEvent(new PointerEvent('pointerup', at));
  check(
    near(playback.currentTime, 1.5, 0.02),
    `clicking three quarters along the scope seeks to 1.5 s, not ${playback.currentTime}`,
  );
  canvas.dispatchEvent(
    new WheelEvent('wheel', { bubbles: true, cancelable: true, deltaY: -100, clientX: at.clientX }),
  );
  const [from, to] = inspector.scopes.range;
  check(to - from < 2 && from <= 1.5 && to >= 1.5, 'the wheel zooms in time around the pointer');
  inspector.scopes.fit();
  // Events and measures.
  const events = inspector.events.element.shadowRoot;
  const event = recording.recording.events[0];
  events.querySelector('#events button').click();
  check(playback.currentTime === event.time && !playback.playing, 'an event seeks to its time');
  check(
    events.querySelector('tr[aria-current=true]')?.dataset.event === event.id,
    'the event is current',
  );
  const measures = inspector.measures.element.shadowRoot;
  check(measures.querySelectorAll('#measures tbody tr').length === 2, 'two measures');
  check(measures.querySelectorAll('#measures .pass').length === 2, 'both measures pass');
  // Transport.
  const root = inspector.element.shadowRoot;
  const timeSlider = root.querySelector('#time');
  timeSlider.value = '1.2';
  timeSlider.dispatchEvent(new Event('input'));
  check(
    playback.currentTime === 1.2 && root.querySelector('#clock').textContent === '1.200 s',
    'the time slider seeks',
  );
  playback.seek(0);
  root.querySelector('#play').click();
  while (playback.currentTime === 0) await frame();
  root.querySelector('#play').click();
  check(!playback.playing && root.querySelector('#play').textContent === 'Play', 'play and pause');
  inspector.dispose();
  check(!host.children.length, 'disposing removes the inspector');

  // A recording without parts or playback: a nested diagram opens level by level.
  const handmade = await (await fetch('/system_recording_handmade.json')).json();
  const standalone = createSystemScopes(host, handmade, { theme: 'dark' });
  check(standalone.element.dataset.theme === 'dark', 'an explicit dark theme');
  check(bgOf(standalone.element) === rgb(SYSTEM_THEMES.dark.bg), 'dark scope background');
  const plain = createSystemDiagram(host, handmade, { scopes: standalone });
  const shadow = plain.element.shadowRoot;
  check(
    [...shadow.querySelectorAll('g.block')].map((g) => g.dataset.id).join() === 'job,axis,supply',
    'the handmade model shows job, axis and supply',
  );
  shadow
    .querySelector('g.block[data-id="axis"]')
    .dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
  check(
    plain.path === 'axis' && shadow.querySelector('#crumbs b').textContent === 'X axis',
    'double-click opens a component',
  );
  check(
    shadow.querySelector('g.block[data-id="axis.controller"]'),
    'the axis shows its controller',
  );
  check(
    shadow.querySelector('g.block[data-id="in:job.x_ref"]'),
    'the reference enters the axis through an inport',
  );
  check(
    shadow.querySelector('g.group[data-group~="axis.carriage.x"]'),
    'the screw transformer group is drawn around its node lanes',
  );
  // In a narrow container the text keeps its size and the diagram scrolls.
  host.style.width = '320px';
  plain.fit();
  const viewport = shadow.querySelector('#viewport');
  check(plain.scale >= 1, `text is not shrunk below 10 px (scale ${plain.scale})`);
  check(viewport.scrollWidth > viewport.clientWidth, 'the narrow diagram scrolls sideways');
  const before2 = plain.scale;
  plain.zoom(1.25);
  check(near(plain.scale, before2 * 1.25, 1e-9), 'zoom in');
  host.style.width = '900px';
  shadow.querySelector('#crumbs button').click();
  check(plain.path === null, 'the breadcrumb returns to the top level');
  plain.dispose();
  standalone.dispose();

  // Invalid axis units must not leave a partially installed scope.
  const childCount = host.childElementCount;
  let invalidUnit;
  try {
    createSystemScopes(host, handmade, {
      scopes: [{ title: 'Incompatible units', unit: 'm', variables: ['axis.carriage.x.across'] }],
    });
  } catch (error) {
    invalidUnit = error;
  }
  check(
    invalidUnit?.message.includes('cannot convert m/s to m'),
    'incompatible units are rejected',
  );
  check(host.childElementCount === childCount, 'invalid units do not install a scope');

  // Series colours: light-dark() and var() resolve inside the component for the canvas, and
  // again when the theme changes, from the option or from the page.
  host.style.setProperty('--page-series', 'light-dark(rgb(0, 160, 0), rgb(160, 0, 160))');
  const coloured = createSystemScopes(host, handmade, {
    probe: false,
    height: 120,
    scopes: [
      {
        title: 'Colours',
        unit: null,
        series: [
          { variable: 'job.x_ref', colour: 'light-dark(rgb(255, 0, 0), rgb(0, 0, 255))' },
          { variable: 'axis.controller.error', colour: 'var(--page-series)' },
        ],
      },
    ],
  });
  const colourCanvas = () => coloured.element.shadowRoot.querySelector('canvas');
  await frame();
  await frame();
  const counts = () => ({
    red: pixelsOf(colourCanvas(), 'rgb(255, 0, 0)'),
    blue: pixelsOf(colourCanvas(), 'rgb(0, 0, 255)'),
    green: pixelsOf(colourCanvas(), 'rgb(0, 160, 0)'),
    purple: pixelsOf(colourCanvas(), 'rgb(160, 0, 160)'),
  });
  let seen = counts();
  check(
    seen.red > 50 && seen.green > 50 && !seen.blue && !seen.purple,
    `light: the light sides are drawn (${JSON.stringify(seen)})`,
  );
  coloured.setTheme('dark');
  await frame();
  await frame();
  seen = counts();
  check(
    seen.blue > 50 && seen.purple > 50 && !seen.red && !seen.green,
    `dark: the dark sides are drawn (${JSON.stringify(seen)})`,
  );
  // auto follows a page that switches its color-scheme on <html>.
  coloured.setTheme('auto');
  document.documentElement.style.colorScheme = 'dark';
  for (let i = 0; i < 5 && coloured.element.dataset.theme !== 'dark'; i++) await frame();
  check(coloured.element.dataset.theme === 'dark', 'auto follows the page to dark');
  await frame();
  await frame();
  seen = counts();
  check(seen.blue > 50 && !seen.red, `auto dark draws the dark side (${JSON.stringify(seen)})`);
  document.documentElement.style.colorScheme = '';
  for (let i = 0; i < 5 && coloured.element.dataset.theme !== 'light'; i++) await frame();
  check(coloured.element.dataset.theme === 'light', 'auto follows the page back to light');
  coloured.dispose();
  host.style.removeProperty('--page-series');

  // Models the caller owns, shared between recordings: loaded once, never removed by a
  // playback; a light-dark() trace colour resolves for the viewer's theme.
  const shared = new Map();
  const sharedA = await loadSystemRecording(viewer, recording, {
    sharedModels: shared,
    traceColour: 'light-dark(rgb(255, 0, 0), rgb(0, 0, 255))',
  });
  check(viewer.models.length === 4, 'the shared parts load beside the first playback');
  const compact = structuredClone(recording);
  compact.version = 2;
  for (const series of compact.recording.series) {
    for (const segment of series.segments) {
      for (const key of ['min', 'max', 'last']) {
        const values = segment[key];
        if (values.length && values.length <= 1024 && values.every((v) => Object.is(v, values[0])))
          segment[key] = { blocks: [{ count: values.length, value: values[0] }] };
      }
    }
  }
  const sharedB = await loadSystemRecording(viewer, compact, { sharedModels: shared });
  check(
    sampleSystem(sharedB.recording, 'slider.node.position', 0.7) ===
      sampleSystem(sharedA.recording, 'slider.node.position', 0.7),
    'compact recordings preserve the sampled position',
  );
  check(viewer.models.length === 4 && shared.size === 2, 'a second recording reuses them');
  check(sharedB.models.get('arm') === shared.get('arm'), 'the same arm model');
  sharedA.seek(1);
  await sharedA.dispose();
  await sharedB.dispose();
  check(viewer.models.length === 4, 'disposing the playbacks leaves the shared models');
  await Promise.all([...shared.values()].map((model) => model.remove()));
  check(viewer.models.length === 2, 'the caller removes them');

  await playback.dispose();
  playback = undefined;
  check(viewer.models.length === 0, 'dispose removes the models it loaded, with no kernel');
  viewer.dispose();
  viewer = undefined;

  // The example page at phone width and at desktop width.
  for (const width of [375, 1100]) {
    const demo = document.createElement('iframe');
    demo.width = String(width);
    demo.height = '900';
    demo.src = '/dist/system.html';
    const loaded = new Promise((resolve) => {
      demo.onload = resolve;
    });
    document.body.append(demo);
    await loaded;
    const page = demo.contentDocument;
    while (!page.querySelector('#inspector section')?.shadowRoot) {
      check(!page.querySelector('#error').textContent, page.querySelector('#error').textContent);
      await frame();
    }
    await frame();
    const overflow = page.documentElement.scrollWidth - page.documentElement.clientWidth;
    check(
      overflow <= 0,
      `the example has no horizontal scroll at ${width} px (${overflow} px over)`,
    );
    const inner = page.querySelector('#inspector section').shadowRoot;
    check(
      inner.querySelector('#clock').textContent === '0.000 s',
      'the example starts at the beginning',
    );
    const grid = getComputedStyle(inner.querySelector('.grid')).gridTemplateColumns.split(
      ' ',
    ).length;
    check(grid === (width < 820 ? 1 : 2), `the inspector has ${grid} columns at ${width} px`);
    demo.remove();
  }
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
} finally {
  if (playback) await playback.dispose();
  viewer?.dispose();
}
