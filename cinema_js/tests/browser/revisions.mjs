// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Real browser: slider events and geometry, including fading the edge shaders with a region.
import { createViewer } from '/dist/cinema.js';
import { loadGolf, meshByFace, Scene, sampleEdges } from '/dist/internals.js';

const check = (value, message) => {
  if (!value) throw new Error(message);
};
const tick = () =>
  new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
const identity = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 1];
let viewer;
try {
  viewer = createViewer(document.getElementById('view'), {
    kernel: 'worker',
    preloadKernel: false,
  });
  const a = await viewer.load('assembly.golf-transfer');
  const b = await viewer.load('assembly.golf-transfer');
  const common = await viewer.load('assembly.golf-transfer');
  const removed = await viewer.load('assembly.golf-transfer');
  const added = await viewer.load('assembly.golf-transfer');
  const base = (model) => ({ model: model.name, path: model.children[0].path });
  const options = {
    stops: [
      { key: 'first', label: 'Rev A', objects: [a], base: base(a) },
      { key: 'last', label: 'Rev B', objects: [b], base: base(b) },
    ],
    pairs: [
      {
        common: [common],
        removed: [removed],
        added: [added],
        method: 'mesh',
        fallback: null,
        deviation: 0.1,
        ignored: 0,
        totals: { common: 100, removed: 12, added: 20, net: 8 },
      },
    ],
  };
  const events = [];
  viewer.on('revisionschange', (event) => events.push(event));
  const controller = viewer.revisions(options);
  const range = document.querySelector('.golf-revisions input[type=range]');
  check(range && range.value === '1', 'the viewer shows a range at the last stop');
  const panel = document.querySelector('.golf-revisions');
  check(
    panel.firstElementChild.className === 'golf-revisions-labels' &&
      panel.querySelector('.golf-revisions-labels').textContent === 'Rev ARev B' &&
      !/%|mm³|estimate/.test(panel.textContent),
    `the stop labels sit above the range, with no position, totals or method: ${panel.textContent}`,
  );
  const [left, right] = panel.querySelectorAll('.golf-revisions-label');
  const bar = range.getBoundingClientRect();
  check(
    left.getBoundingClientRect().bottom <= bar.top + 1 &&
      Math.abs(left.getBoundingClientRect().left - bar.left) <= 2 &&
      Math.abs(right.getBoundingClientRect().right - bar.right) <= 2,
    'each label sits over its end of the range',
  );
  const nodes = [...panel.querySelectorAll('.golf-revisions-node')].map((node) =>
    node.getBoundingClientRect(),
  );
  check(
    nodes.length === 2 &&
      Math.abs(nodes[0].left + nodes[0].width / 2 - (bar.left + 6)) <= 1 &&
      Math.abs(nodes[1].left + nodes[1].width / 2 - (bar.right - 6)) <= 1 &&
      nodes.every((node) => Math.abs(node.top + node.height / 2 - (bar.top + bar.height / 2)) <= 1),
    `a node sits on the track at each stop: ${JSON.stringify(nodes)}`,
  );
  check(
    panel.querySelectorAll('.golf-revisions-node[data-current="true"]').length === 1 &&
      panel.querySelectorAll('.golf-revisions-node')[1].dataset.current === 'true',
    'the node the slider sits on is current',
  );
  check(
    [...panel.querySelectorAll('.golf-revisions-badge')].every(
      (badge) => badge.getAttribute('aria-pressed') === 'true',
    ),
    'each region badge starts on',
  );
  const initialHeight = viewer.camera.height;
  range.value = '0.5';
  range.dispatchEvent(new Event('input', { bubbles: true }));
  await tick();
  check(
    controller.state.fraction === 0.5 && events.at(-1).committed === false,
    'input is continuous and uncommitted',
  );
  check(range.getAttribute('aria-valuetext')?.includes('50%'), 'range announces the pair fraction');
  range.dispatchEvent(new Event('change', { bubbles: true }));
  check(events.at(-1).committed === true && controller.state.fraction === 0.5, 'release commits');
  range.dispatchEvent(
    new KeyboardEvent('keydown', { key: 'Home', bubbles: true, cancelable: true }),
  );
  await tick();
  check(controller.state.position === 0 && events.at(-1).committed, 'Home commits the first stop');
  check(viewer.camera.height === initialHeight, 'the camera never refits while dragging');
  document.querySelectorAll('.golf-revisions-label')[1].click();
  check(controller.state.position === 1 && events.at(-1).committed, 'a stop label commits');
  controller.dispose();
  check(!document.querySelector('.golf-revisions'), 'dispose removes slider UI');

  // Edges in the drawn image. Each solid stands apart, left to right: the prior stop, the later
  // stop, then the common, removed and added regions, so each column holds one of them.
  const golf = await loadGolf();
  for (const model of viewer.models) await model.remove();
  const solid = (x) =>
    viewer.load(
      golf.export_transfer(
        new golf.Group('root').with_part(
          golf.Part.cuboid(14, 14, 14, golf.Location.translation(x, 0, 0)),
        ),
        0.1,
        15,
      ),
    );
  const columns = [-60, -30, 0, 30, 60];
  const solids = [];
  for (const x of columns) solids.push(await solid(x));
  const stopOf = (model, key) => ({
    key,
    label: key,
    objects: [model],
    base: {
      model: model.name,
      path: viewer.nodes(model.name).find((n) => n.part !== undefined).path,
    },
  });
  const split = viewer.revisions({
    stops: [stopOf(solids[0], 'A'), stopOf(solids[1], 'B')],
    pairs: [{ ...options.pairs[0], common: [solids[2]], removed: [solids[3]], added: [solids[4]] }],
    position: 0,
  });
  viewer.camera.setView('front');
  viewer.camera.fit({ bounds: () => ({ min: [-70, -7, -10], max: [70, 7, 10] }) });
  // Per column: pixels unlike the background, and dark grey pixels, which only edges draw (the
  // surfaces are light or saturated).
  const image = async () => {
    await tick();
    const canvas = [...document.querySelectorAll('#view canvas')].sort(
      (a, b) => b.width * b.height - a.width * a.height,
    )[0];
    if (canvas.getContext('webgl2')?.isContextLost()) {
      await new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error('WebGL context was not restored')), 5000);
        canvas.addEventListener(
          'webglcontextrestored',
          () => {
            clearTimeout(timer);
            resolve();
          },
          { once: true },
        );
      });
      await tick();
    }
    const copy = new OffscreenCanvas(canvas.width, canvas.height).getContext('2d');
    copy.drawImage(canvas, 0, 0);
    const { data } = copy.getImageData(0, 0, canvas.width, canvas.height);
    const scale = canvas.width / canvas.clientWidth;
    return columns.map((x) => {
      const a = viewer.screenPosition([x - 7, 0, 7]);
      const b = viewer.screenPosition([x + 7, 0, -7]);
      const [x0, x1] = [a.x * scale - 3, b.x * scale + 3].map(Math.round);
      const [y0, y1] = [a.y * scale - 3, b.y * scale + 3].map(Math.round);
      let drawn = 0;
      let dark = 0;
      for (let y = Math.max(0, y0); y <= Math.min(canvas.height - 1, y1); y++)
        for (let px = Math.max(0, x0); px <= Math.min(canvas.width - 1, x1); px++) {
          const i = (y * canvas.width + px) * 4;
          if ([0, 1, 2].some((k) => Math.abs(data[k] - data[i + k]) > 30)) drawn += 1;
          if (Math.max(data[i], data[i + 1], data[i + 2]) < 90) dark += 1;
        }
      return { drawn, dark, area: (x1 - x0 + 1) * (y1 - y0 + 1) };
    });
  };
  const atStop = await image();
  check(atStop[0].dark > 20, `the detector finds a stop's edges: ${JSON.stringify(atStop[0])}`);
  check(atStop[0].drawn > atStop[0].area * 0.5, 'the prior stop is drawn whole at its stop');
  check(
    atStop.slice(1).every((c) => c.drawn === 0),
    'only the stop is drawn at a stop',
  );
  for (const at of [0.02, 0.25, 0.5, 0.75, 0.98]) {
    split.setPosition(at);
    const seen = await image();
    check(seen[2].drawn > seen[2].area * 0.3, `the common region is drawn at ${at}`);
    for (const [i, name] of [
      [2, 'common'],
      [3, 'removed'],
      [4, 'added'],
    ])
      check(
        seen[i].dark === 0,
        `the ${name} region draws no edges at ${at}: ${JSON.stringify(seen[i])}`,
      );
    // Between the surface fades a stop draws at most its edges: the prior's while the removed
    // material is still mostly there (to 0.5), the later one's once the added mostly is (from 0.5).
    if (at > 0.05 && at < 0.95)
      for (const [i, name, shown] of [
        [0, 'prior', at <= 0.5],
        [1, 'later', at >= 0.5],
      ])
        check(
          (!shown || seen[i].drawn > 20) && seen[i].drawn < seen[i].area * 0.3,
          `the ${name} stop draws only its edges at ${at}: ${JSON.stringify(seen[i])}`,
        );
  }
  // The badges turn off each kind of region's surfaces; the stops' edges stay.
  split.setPosition(0.5);
  const badge = (name) =>
    [...document.querySelectorAll('.golf-revisions-badge')].find((b) => b.textContent === name);
  const allOn = await image();
  badge('Removed').click();
  const noRemoved = await image();
  check(
    badge('Removed').getAttribute('aria-pressed') === 'false' &&
      allOn[3].drawn > allOn[3].area * 0.3 &&
      noRemoved[3].drawn === 0 &&
      noRemoved[2].drawn === allOn[2].drawn &&
      noRemoved[4].drawn === allOn[4].drawn,
    `the Removed badge removes only the removed region: ${JSON.stringify([allOn, noRemoved])}`,
  );
  badge('Added').click();
  badge('Shared').click();
  split.setPosition(0.4);
  const none = await image();
  check(
    none.slice(2).every((c) => c.drawn === 0) &&
      none.slice(0, 2).every((c) => c.drawn > 20 && c.drawn < c.area * 0.3),
    `with every badge off only the stops' edges are drawn: ${JSON.stringify(none)}`,
  );
  split.setPosition(0);
  const stopOff = await image();
  check(stopOff[0].drawn === atStop[0].drawn, 'a stop is drawn whole with every badge off');
  for (const name of ['Added', 'Removed', 'Shared']) badge(name).click();
  // The toggle turns the comparison off: the user's visibility shows the sources, the regions stay
  // hidden, and the control keeps its row of badges but not its track.
  const toggle = document.querySelector('.golf-revisions-toggle');
  toggle.click();
  const off = await image();
  check(
    !viewer.revisionsShown &&
      document.querySelector('.golf-revisions-track').offsetParent === null &&
      toggle.offsetParent !== null &&
      badge('Added').offsetParent !== null,
    'off, the track is hidden and the badges stay',
  );
  check(
    off.slice(0, 2).every((c) => c.drawn > c.area * 0.5) &&
      off.slice(2).every((c) => c.drawn === 0),
    `off, both sources are drawn and no region: ${JSON.stringify(off)}`,
  );
  toggle.click();
  check((await image())[1].drawn === 0, 'on again, the stop hides the other source');
  split.dispose();
  for (const model of solids) await model.remove();

  // One isolated region: check edge and highlighted-edge shader opacity, not just surface colour.
  const part = golf.Part.cuboid(10, 20, 30);
  const mesh = meshByFace(part, 0.12, 15);
  const canvas = document.createElement('canvas');
  canvas.width = 400;
  canvas.height = 300;
  document.body.append(canvas);
  const scene = new Scene(canvas);
  scene.resize(400, 300);
  scene.setCamera({ direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 120 });
  scene.applyChanges({
    model: 'region',
    body: 'box',
    whole: true,
    faces: mesh.faces,
    removedFaces: [],
    edges: sampleEdges(part, 0.12),
    removedEdges: [],
    bounds: mesh.bounds,
    closed: mesh.closed,
    warnings: mesh.warnings,
  });
  scene.setInstances('region', 'box', [identity]);
  const edge = scene.object('region', 'box');
  check(edge, 'region rendered');
  scene.setEdgeHighlight('region', 'box', 0, [
    {
      ids: sampleEdges(part, 0.12)
        .slice(0, 1)
        .map((e) => e.id),
      color: '#db2924',
      width: 2,
    },
  ]);
  scene.setEdgeStyle('region', 'box', 0, { opacity: 0.5, showThrough: true });
  const meshes = scene.three.children.filter(
    (item) => item.material?.uniforms?.opacity && item !== edge,
  );
  check(
    meshes.some(
      (item) =>
        Math.abs(item.material.uniforms.opacity.value - 0.5) < 0.001 && !item.material.depthWrite,
    ),
    'normal and highlighted edges fade without writing depth',
  );
  check(
    meshes.some(
      (item) => item.visible && Math.abs(item.material.uniforms.opacity.value - 0.15) < 0.001,
    ),
    'hidden edges also fade',
  );
  scene.setEdgeStyle('region', 'box', 0, { opacity: 0 });
  check(
    meshes.every((item) => !item.visible || item.material.uniforms.opacity.value === 0),
    'zero-opacity edges are hidden',
  );
  scene.dispose();
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
} finally {
  viewer?.dispose();
}
