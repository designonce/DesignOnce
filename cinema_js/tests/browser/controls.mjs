// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { createViewer, golf, look, SectionCap } from '/dist/cinema.js';
import {
  cameraState,
  Plane,
  project,
  ReferenceGizmos,
  Scene,
  TransformInput,
  Vec3,
  Vector3,
} from '/dist/internals.js';

const check = (value, message) => {
  if (!value) throw new Error(message);
};
try {
  const canvas = document.querySelector('#view');
  const scene = new Scene(canvas);
  scene.resize(400, 300);
  scene.setCamera({ direction: [0, 0, 1], up: [0, 1, 0], target: [0, 0, 0], height: 40 });
  const input = new TransformInput();
  const section = scene.sections.handles;
  check(section, 'section controls exist');
  section.setInput(input);
  const normal = new Vector3(1, 0, 0);
  const planes = [new Plane(normal, 0)];
  section.set([{ index: 0, mode: 'both' }], () => planes, [{}]);
  section.place(0, new Vector3(), planes[0]);
  const reference = new ReferenceGizmos(
    () => scene.camera,
    canvas,
    () => {},
  );
  reference.set([
    { name: 'datum', kind: 'plane', origin: new Vec3(0, 0, 0), normal: new Vec3(1, 0, 0) },
  ]);
  input.add(
    { id: 'reference-gizmo', kind: 'reference-gizmo', index: 0 },
    reference.handleControl(),
  );
  let sectionMoves = 0;
  let referenceMoves = 0;
  section.onMove = () => sectionMoves++;
  reference.onMove = () => referenceMoves++;
  scene.draw();
  reference.draw(scene.renderer);
  const event = (type, id, x, y) => ({
    type,
    id,
    device: 'touch',
    x,
    y,
    button: 0,
    buttons: type === 'pointerup' ? 0 : 1,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  const hits = input.probe([200, 150]);
  check(
    hits.some((h) => h.kind === 'reference-gizmo') && hits.some((h) => h.kind === 'section'),
    `real controls overlap: ${hits.map((h) => h.kind)}`,
  );
  check(hits[0].kind === 'reference-gizmo', 'reference claims overlap before section');
  input.begin(hits[0], event('pointerdown', 1, 200, 150));
  input.update(event('pointermove', 2, 260, 150));
  check(
    sectionMoves === 0 && referenceMoves === 0,
    'unrelated pointer does not move either control',
  );
  input.update(event('pointermove', 1, 260, 150));
  input.end(event('pointerup', 1, 260, 150), false);
  check(
    sectionMoves === 0 && referenceMoves === 1,
    `only the selected reference changes: section=${sectionMoves}, reference=${referenceMoves}`,
  );
  input.begin(input.probe([200, 150])[0], event('pointerdown', 3, 200, 150));
  input.update(event('pointermove', 3, 240, 150));
  input.end(event('pointercancel', 3, 240, 150), true);
  check(referenceMoves === 1 && sectionMoves === 0, 'capture loss restores the reference');
  reference.set([
    { name: 'datum', kind: 'plane', origin: new Vec3(0, 0, 0), normal: new Vec3(1, 0, 0) },
  ]);
  const changing = input.probe([200, 150])[0];
  check(changing?.kind === 'reference-gizmo', 'reference can start another drag');
  input.begin(changing, event('pointerdown', 4, 200, 150));
  input.update(event('pointermove', 4, 250, 150));
  reference.set([
    { name: 'other', kind: 'plane', origin: new Vec3(0, 0, 0), normal: new Vec3(1, 0, 0) },
  ]);
  input.end(event('pointerup', 4, 250, 150), false);
  check(referenceMoves === 1, 'changing a gizmo does not commit its old drag');
  check(input.probe([200, 150])[0]?.kind === 'reference-gizmo', 'new gizmo is pickable');
  input.dispose();
  reference.dispose();
  scene.dispose();

  // Route real DOM input through a viewer's browser port without moving the camera.
  await golf.ready;
  const viewer = createViewer(document.querySelector('#viewer'), {
    kernel: 'page',
    viewCube: false,
    measure: false,
  });
  const viewerCanvas = document.querySelector('#viewer canvas');
  const hostStyle = document.createElement('style');
  hostStyle.textContent = 'button { min-height:2rem; min-width:3rem }';
  document.head.append(hostStyle);
  const groupButtons = [...document.querySelectorAll('#viewer .golf-group-dots button')];
  check(groupButtons.length === 3, `expected only three group dots, got ${groupButtons.length}`);
  for (const dot of groupButtons) {
    dot.style.display = '';
    const { width, height } = dot.getBoundingClientRect();
    check(width === 22 && height === 22, `group dot stretched to ${width}x${height}`);
  }
  hostStyle.remove();
  check(viewerCanvas.style.touchAction === 'none', 'navigation claims touch by default');
  viewer.set({ controls: false, selectOnClick: false });
  check(viewerCanvas.style.touchAction !== 'none', 'unclaimed touch permits native scrolling');
  viewer.set({ controls: true });
  check(viewerCanvas.style.touchAction === 'none', 'enabling navigation claims touch again');
  viewer.set({ controls: false, selectOnClick: true });
  check(viewerCanvas.style.touchAction === 'none', 'selection claims touch without navigation');
  viewer.set({ controls: true });
  document.querySelector('#viewer button[aria-label="Section"]').click();
  check(
    viewer.userSectionState === null && viewer.sections.length === 0,
    'section stays off without model bounds',
  );
  check(
    document.querySelector('#viewer .golf-measurement-status').textContent.includes('Show a model'),
    'empty section gives a status message',
  );
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'box');
  viewer.camera.setView('bottom');
  viewer.camera.height = 40;
  document.querySelector('#viewer button[aria-label="Section"]').click();
  const user = viewer.sections.find((s) => s.name === 'user');
  check(user && user.options.color === 'part', 'the toolbar section has part-coloured caps');
  const capRect = viewerCanvas.getBoundingClientRect();
  let capPoint;
  for (let x = 175; x < 225 && !capPoint; x += 4) {
    for (let y = 130; y < 170; y += 4) {
      const at = [capRect.left + x, capRect.top + y];
      if (
        viewer.port.capAt(cameraState(viewer.camera), ...at) &&
        !viewer.port.probeHandle(at)?.length
      ) {
        capPoint = at;
        break;
      }
    }
  }
  check(capPoint, 'the user section cap is pickable outside its handle');
  check(
    !viewer.pickAt({ clientX: capPoint[0], clientY: capPoint[1] }).some((h) => h.kind === 'face'),
    'a face behind the cap does not receive the pick',
  );
  const originalHover = viewer.port.setHoverCap.bind(viewer.port);
  let hoverCap;
  let hoverColor;
  viewer.port.setHoverCap = (cap, color) => {
    hoverCap = cap;
    hoverColor = color;
    originalHover(cap, color);
  };
  viewerCanvas.dispatchEvent(
    new PointerEvent('pointermove', {
      pointerId: 42,
      pointerType: 'mouse',
      button: -1,
      buttons: 0,
      clientX: capPoint[0],
      clientY: capPoint[1],
      bubbles: true,
    }),
  );
  await new Promise((resolve) => requestAnimationFrame(resolve));
  check(
    hoverCap?.section === 0 && hoverColor === look.highlight,
    'hover highlights the user section cap in the active group colour',
  );
  const clickCap = () => {
    for (const type of ['pointerdown', 'pointerup'])
      viewerCanvas.dispatchEvent(
        new PointerEvent(type, {
          pointerId: 42,
          pointerType: 'mouse',
          button: 0,
          buttons: type === 'pointerdown' ? 1 : 0,
          clientX: capPoint[0],
          clientY: capPoint[1],
          bubbles: true,
        }),
      );
  };
  clickCap();
  check(viewer.selection[0] instanceof SectionCap, 'click selects the cap');
  check(viewer.selection[0].section === user, 'the selected cap belongs to the user section');
  const capSurface = viewer.port.pickSurface(cameraState(viewer.camera), ...capPoint);
  check(
    capSurface?.id === '' && Math.abs(capSurface.point[2]) < 1e-5,
    'the cap is the nearest surface for reference placement',
  );
  check(Math.abs(capSurface.normal[2] - 1) < 1e-5, 'the cap surface has its plane normal');
  viewer.referenceTool.on = true;
  viewer.referenceTool.kind = 'axis';
  clickCap();
  check(viewer.references.at(-1)?.kind === 'axis', 'an axis can be placed on the cap');
  check(!viewer.references.at(-1).options.on, 'a cap reference has no CAD face attachment');
  viewer.referenceTool.on = false;
  viewer.port.setHoverCap = originalHover;
  user.remove();
  viewer.select(null);
  // Six real DOM right drags from different points must not walk an off-centre model away.
  viewer.set({ motionSmoothing: 'none' });
  const orbitRect = viewerCanvas.getBoundingClientRect();
  const viewport = { width: orbitRect.width, height: orbitRect.height };
  for (const projection of ['orthographic', 'perspective']) {
    viewer.camera.projection = projection;
    viewer.camera.setView('front');
    viewer.camera.target.set(-2, 0, 0);
    viewer.camera.height = 40;
    const beforeOrbit = project(cameraState(viewer.camera), viewport, [0, 0, 0]);
    for (const [i, [x, y]] of [
      [0.2, 0.3],
      [0.7, 0.6],
      [0.35, 0.8],
      [0.8, 0.2],
      [0.45, 0.5],
      [0.65, 0.7],
    ].entries()) {
      const sendOrbit = (type, px, py, buttons) =>
        viewerCanvas.dispatchEvent(
          new PointerEvent(type, {
            pointerId: 900 + i,
            pointerType: 'mouse',
            button: type === 'pointermove' ? -1 : 2,
            buttons,
            clientX: orbitRect.left + px,
            clientY: orbitRect.top + py,
            bubbles: true,
          }),
        );
      const px = x * viewport.width;
      const py = y * viewport.height;
      sendOrbit('pointerdown', px, py, 2);
      sendOrbit('pointermove', px + 8, py + 5, 2);
      sendOrbit('pointermove', px + 16, py + 10, 2);
      sendOrbit('pointerup', px + 16, py + 10, 0);
      const after = project(cameraState(viewer.camera), viewport, [0, 0, 0]);
      const drift = Math.hypot(after.x - beforeOrbit.x, after.y - beforeOrbit.y);
      check(drift < 0.01, `${projection} DOM orbit ${i + 1}: model centre drifted ${drift} px`);
    }
  }
  viewer.camera.setView('top');
  const cut = viewer.addSection({ name: 'cut-a', plane: [1, 0, 0, 0], handle: true });
  const datum = viewer.addReference({
    model: 'shown',
    kind: 'plane',
    group: 'orange',
    origin: new Vec3(0, 0, 0),
    normal: new Vec3(1, 0, 0),
  });
  viewer.redraw();
  await new Promise((resolve) => requestAnimationFrame(resolve));
  const rect = viewerCanvas.getBoundingClientRect();
  let hit;
  for (let y = rect.top + 100; y <= rect.top + 200 && !hit; y += 3) {
    for (let x = rect.left + 100; x <= rect.left + 300; x += 3) {
      const claims = viewer.port.probeHandle([x, y]);
      if (
        claims?.some((h) => h.kind === 'section') &&
        claims.some((h) => h.kind === 'reference-gizmo')
      ) {
        hit = [x, y];
        break;
      }
    }
  }
  check(hit, 'browser port finds overlapping section and reference handles without hover');
  const camera = JSON.stringify(viewer.camera.toJSON());
  const before = JSON.stringify(cut.plane);
  const referenceBefore = JSON.stringify(datum.options);
  let selectionEvents = 0;
  let picks = 0;
  viewer.on('selectionchange', () => selectionEvents++);
  const pickAt = viewer.pickAt.bind(viewer);
  viewer.pickAt = (...args) => {
    picks++;
    return pickAt(...args);
  };
  const events = [];
  const beginHandle = viewer.port.beginHandle;
  const updateHandle = viewer.port.updateHandle;
  const endHandle = viewer.port.endHandle;
  viewer.port.beginHandle = (claim, input) => {
    events.push(`begin:${claim.kind}`);
    beginHandle(claim, input);
  };
  viewer.port.updateHandle = (input) => {
    events.push('update');
    updateHandle(input);
  };
  viewer.port.endHandle = (input, cancel) => {
    events.push(`end:${cancel}`);
    endHandle(input, cancel);
  };
  const send = (type, x, y, buttons) =>
    viewerCanvas.dispatchEvent(
      new PointerEvent(type, {
        pointerId: 71,
        pointerType: 'pen',
        button: 0,
        buttons,
        clientX: x,
        clientY: y,
        bubbles: true,
      }),
    );
  send('pointerdown', hit[0], hit[1], 1);
  send('pointermove', hit[0] + 50, hit[1], 1);
  send('pointerup', hit[0] + 50, hit[1], 0);
  check(JSON.stringify(datum.options) !== referenceBefore, 'the overlapping reference moved');
  check(JSON.stringify(cut.plane) === before, 'the overlapping section did not move');
  check(events.join(',') === 'begin:reference-gizmo,update,end:false', `one DOM owner: ${events}`);
  check(
    viewer.selection.length === 0 && selectionEvents === 0 && picks === 0,
    'the handle did not select or pick a face',
  );
  check(JSON.stringify(viewer.camera.toJSON()) === camera, 'handle drag left the camera unchanged');
  const committed = JSON.stringify(datum.options);
  viewer.redraw();
  await new Promise((resolve) => requestAnimationFrame(resolve));
  let referenceHit;
  for (let y = rect.top + 100; y <= rect.top + 200 && !referenceHit; y += 3) {
    for (let x = rect.left + 100; x <= rect.left + 350; x += 3) {
      if (viewer.port.probeHandle([x, y])?.some((h) => h.kind === 'reference-gizmo')) {
        referenceHit = [x, y];
        break;
      }
    }
  }
  check(referenceHit, 'active reference remains pickable');
  send('pointerdown', referenceHit[0], referenceHit[1], 1);
  send('pointermove', referenceHit[0] + 35, referenceHit[1], 1);
  const second = viewer.addReference({
    model: 'shown',
    kind: 'plane',
    group: 'orange',
    origin: new Vec3(1, 0, 0),
    normal: new Vec3(1, 0, 0),
  });
  check(second.name !== datum.name, 'adding a second reference changes the active gizmo');
  check(
    !viewer.port
      .probeHandle([rect.left + 1, rect.top + 1])
      ?.some((claim) => claim.kind === 'reference-gizmo'),
    'changing active gizmo clears the old claim',
  );
  viewerCanvas.focus();
  const dismissed = viewerCanvas.dispatchEvent(
    new KeyboardEvent('keydown', {
      key: 'Escape',
      code: 'Escape',
      bubbles: true,
      cancelable: true,
    }),
  );
  check(
    !dismissed && viewer.activeReference === null,
    'Escape dismisses the replacement gizmo before release',
  );
  send('pointerup', referenceHit[0] + 35, referenceHit[1], 0);
  check(JSON.stringify(datum.options) === committed, 'old reference did not receive a late move');
  check(
    events.slice(-2).join(',') === 'begin:reference-gizmo,update',
    `the cancelled owner does not receive a late release: ${events}`,
  );
  // Remove references so the section can be tested alone for capture loss.
  datum.remove();
  second.remove();
  check(
    viewer.activeReference === null,
    'removing the active reference does not activate an older one',
  );
  viewer.redraw();
  await new Promise((resolve) => requestAnimationFrame(resolve));
  let movedHit;
  for (let y = rect.top + 100; y <= rect.top + 200 && !movedHit; y += 5) {
    for (let x = rect.left + 100; x <= rect.left + 350; x += 5) {
      if (viewer.port.probeHandle([x, y])?.some((h) => h.kind === 'section')) {
        movedHit = [x, y];
        break;
      }
    }
  }
  check(movedHit, 'moved section remains pickable');
  send('pointerdown', movedHit[0], movedHit[1], 1);
  send('pointermove', movedHit[0] + 30, movedHit[1], 1);
  check(JSON.stringify(cut.plane) !== before, 'translation changes the plane before capture loss');
  viewerCanvas.dispatchEvent(
    new PointerEvent('lostpointercapture', {
      pointerId: 71,
      pointerType: 'pen',
      button: 0,
      buttons: 0,
      clientX: movedHit[0] + 30,
      clientY: movedHit[1],
      bubbles: true,
    }),
  );
  check(JSON.stringify(cut.plane) === before, 'DOM capture loss restores section geometry');
  check(
    events.slice(-3).join(',') === 'begin:section,update,end:true',
    `DOM capture loss releases only the chosen section: ${events}`,
  );
  check(
    viewer.selection.length === 0 && selectionEvents === 0 && picks === 0,
    'capture loss did not select or pick',
  );
  check(JSON.stringify(viewer.camera.toJSON()) === camera, 'capture loss left camera unchanged');
  // The same section gizmo stays available with and without the legacy plane's index offset.
  const frame = async () => {
    viewer.redraw();
    await new Promise((resolve) => requestAnimationFrame(resolve));
  };
  const close = (a, b) => a.length === b.length && a.every((v, i) => Math.abs(v - b[i]) < 1e-7);
  const findHandle = (mode, index = 1) => {
    const centre = viewer.screenPosition(viewer.port.sectionPivot(index));
    const x = rect.left + centre.x,
      y = rect.top + centre.y;
    const radius = mode === 'rotate' ? 60 : 25;
    for (let angle = 0; angle < Math.PI * 2; angle += 0.05) {
      const at = [x + radius * Math.cos(angle), y + radius * Math.sin(angle)];
      if (viewer.port.probeHandle(at)?.some((h) => h.kind === 'section')) return at;
    }
    return null;
  };
  const finish = (kind, p) => {
    if (kind === 'Escape')
      viewerCanvas.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }),
      );
    else send(kind, ...p, 0);
  };
  viewer.camera.setView('iso');
  viewer.camera.height = 40;
  const sectionEvents = [];
  const stopSection = viewer.on('sectionchange', (e) => {
    if (e.section === cut) sectionEvents.push({ final: e.final, plane: cut.plane });
  });
  for (const legacy of [false, true]) {
    viewer.setSection(legacy ? [0, 0, 1, -20] : null);
    cut.set({ plane: [1, 0, 0, 0], handle: true });
    await frame();
    for (const kind of ['translate', 'rotate'])
      check(findHandle(kind, legacy ? 1 : 0), `${kind} is pickable, legacy=${legacy}`);
  }
  for (const mode of ['translate', 'rotate'])
    for (const cancellation of ['Escape', 'pointercancel', 'lostpointercapture']) {
      cut.set({ plane: [1, 0, 0, 0], handle: true });
      await frame();
      const start = cut.plane,
        index = 1;
      const pivot = viewer.port.sectionPivot(index);
      const p = findHandle(mode);
      check(p, `${mode} has a real hit target`);
      const centre = viewer.screenPosition(pivot);
      centre.x += rect.left;
      centre.y += rect.top;
      const dx = p[0] - centre.x,
        dy = p[1] - centre.y;
      const end =
        mode === 'translate'
          ? [p[0] + 25, p[1] - 15]
          : [
              centre.x + dx * Math.cos(0.4) - dy * Math.sin(0.4),
              centre.y + dx * Math.sin(0.4) + dy * Math.cos(0.4),
            ];
      sectionEvents.length = 0;
      send('pointerdown', ...p, 1);
      check(
        !document.querySelector('#viewer .golf-section-panel'),
        'press keeps the section gizmo without opening a panel',
      );
      send('pointermove', ...end, 1);
      check(!close(cut.plane, start), `${mode} really moves before ${cancellation}`);
      check(
        sectionEvents.length && sectionEvents.every((e) => !e.final),
        'drag steps are non-final',
      );
      finish(cancellation, end);
      check(close(cut.plane, start), `${cancellation} restores ${mode} plane`);
      check(close(viewer.port.sectionPivot(index), pivot), `${cancellation} restores pivot`);
      check(sectionEvents.filter((e) => e.final).length === 1, 'cancel has one final restoration');
      await frame();
      sectionEvents.length = 0;
      const untouched = findHandle(mode);
      send('pointerdown', ...untouched, 1);
      finish(cancellation, untouched);
      check(sectionEvents.length === 0, 'unmoved cancel has no section event');
    }
  // Move away from the centre, then rotate twice without a new pivot between rotations.
  cut.set({ plane: [1, 0, 0, 2], handle: true });
  await frame();
  const pivot = viewer.port.sectionPivot(1);
  check(Math.abs(pivot[0] - 2) < 1e-7, 'off-centre plane projects the retained pivot');
  for (let turn = 0; turn < 2; turn++) {
    const p = findHandle('rotate'),
      centre = viewer.screenPosition(pivot);
    centre.x += rect.left;
    centre.y += rect.top;
    const dx = p[0] - centre.x,
      dy = p[1] - centre.y;
    const end = [
      centre.x + dx * Math.cos(0.3) - dy * Math.sin(0.3),
      centre.y + dx * Math.sin(0.3) + dy * Math.cos(0.3),
    ];
    const beforeTurn = cut.plane;
    sectionEvents.length = 0;
    send('pointerdown', ...p, 1);
    send('pointermove', ...end, 1);
    send('pointerup', ...end, 0);
    await frame();
    check(!close(cut.plane, beforeTurn), `rotation ${turn + 1} changes the normal`);
    check(
      close(viewer.port.sectionPivot(1), pivot),
      'successive rotations keep the off-centre pivot',
    );
    check(
      Math.abs(cut.plane.slice(0, 3).reduce((sum, n, i) => sum + n * pivot[i], 0) - cut.plane[3]) <
        1e-7,
      'rotated plane passes through pivot',
    );
    check(
      sectionEvents.at(-1)?.final && sectionEvents.filter((e) => e.final).length === 1,
      'rotation commits once',
    );
  }
  const part = viewer.shown.find('box');
  part.style({ position: [30, 0, 0] });
  await Promise.resolve();
  await frame();
  check(!close(viewer.port.sectionPivot(1), pivot), 'a changed box outside the pivot recentres it');
  part.style(null);
  await Promise.resolve();
  stopSection();
  viewer.setSection(null);
  cut.remove();
  check(
    !document.querySelector('#viewer .golf-section-panel'),
    'removing the section leaves no panel',
  );
  viewer.camera.fit();
  viewer.redraw();
  await new Promise((resolve) => requestAnimationFrame(resolve));
  const face = viewer
    .pickAt({ clientX: rect.left + rect.width / 2, clientY: rect.top + rect.height / 2 })
    .find((item) => item.kind === 'face');
  check(face, 'a face can be selected through the API');
  // A pen-only binding places once without an earlier mouse hover or synthetic mouse click.
  viewer.bindings.set({
    entries: {
      'custom/pen-reference': {
        id: 'custom/pen-reference',
        device: 'pen',
        phase: 'tap',
        buttons: 1,
        context: 'reference',
        command: { action: 'placeReference' },
      },
    },
  });
  viewer.referenceTool.on = true;
  const penAt = [rect.left + rect.width / 2, rect.top + rect.height / 2];
  const countBeforePen = viewer.references.length;
  const penTap = (type, buttons) =>
    viewerCanvas.dispatchEvent(
      new PointerEvent(type, {
        pointerId: 79,
        pointerType: 'pen',
        button: 0,
        buttons,
        clientX: penAt[0],
        clientY: penAt[1],
        bubbles: true,
      }),
    );
  penTap('pointerdown', 1);
  penTap('pointerup', 0);
  check(
    viewer.references.length === countBeforePen + 1 && viewer.references.at(-1)?.kind === 'point',
    'pen binding places one reference without mouse hover',
  );
  check(viewer.selection.length === 0, 'pen placement does not select a face');
  viewer.referenceTool.on = false;
  viewer.references.at(-1).remove();
  viewer.bindings.set({ entries: { 'custom/pen-reference': null } });
  viewer.select(face);
  viewer.set({ controls: false, selectOnClick: false });
  viewerCanvas.focus();
  check(
    viewerCanvas.dispatchEvent(
      new KeyboardEvent('keydown', {
        key: 'Escape',
        code: 'Escape',
        bubbles: true,
        cancelable: true,
      }),
    ) && viewer.selection.length === 1,
    'disabled selection leaves Escape to the page and keeps the selected face',
  );
  viewer.set({ selectOnClick: true });
  check(
    !viewerCanvas.dispatchEvent(
      new KeyboardEvent('keydown', {
        key: 'Escape',
        code: 'Escape',
        bubbles: true,
        cancelable: true,
      }),
    ) && viewer.selection.length === 0,
    'enabled selection clears the selected face and claims Escape',
  );
  // Temporary boundary tubes follow public hover and box gestures without selecting a face.
  const instance = viewer.shown.instance(face.instance);
  instance.faces(face.id).style({ curveShape: 'tube', tubeRadius: 0.75 });
  const tubeMeshes = () =>
    viewer.three.scene.children.filter(
      (child) =>
        child.material?.type === 'MeshBasicMaterial' && child.geometry?.getIndex()?.count > 0,
    );
  const hoverPoint = [rect.left + rect.width / 2, rect.top + rect.height / 2];
  viewerCanvas.dispatchEvent(
    new PointerEvent('pointermove', {
      pointerId: 88,
      pointerType: 'mouse',
      button: -1,
      buttons: 0,
      clientX: hoverPoint[0],
      clientY: hoverPoint[1],
      bubbles: true,
    }),
  );
  await new Promise((resolve) => requestAnimationFrame(resolve));
  check(tubeMeshes().length > 0, 'hovered face has no temporary CAD boundary tubes');
  viewerCanvas.dispatchEvent(
    new PointerEvent('pointerleave', {
      pointerId: 88,
      pointerType: 'mouse',
      button: -1,
      buttons: 0,
      clientX: hoverPoint[0],
      clientY: hoverPoint[1],
      bubbles: true,
    }),
  );
  check(
    tubeMeshes().length === 0 && viewer.selection.length === 0,
    'pointer leave kept the temporary tube or changed selection',
  );
  let boxInfo = 'no preview';
  const setBoxPreview = viewer.port.setBoxPreview;
  viewer.port.setBoxPreview = (...args) => {
    boxInfo = `${args[0]?.length ?? -1} faces, ${args[2]?.length ?? -1} styles`;
    setBoxPreview(...args);
  };
  const start = [rect.left + rect.width * 0.02, rect.top + rect.height * 0.02];
  const end = [rect.left + rect.width * 0.98, rect.top + rect.height * 0.98];
  viewerCanvas.dispatchEvent(
    new PointerEvent('pointerdown', {
      pointerId: 89,
      pointerType: 'mouse',
      button: 0,
      buttons: 1,
      clientX: start[0],
      clientY: start[1],
      bubbles: true,
    }),
  );
  viewerCanvas.dispatchEvent(
    new PointerEvent('pointermove', {
      pointerId: 89,
      pointerType: 'mouse',
      button: -1,
      buttons: 1,
      clientX: end[0],
      clientY: end[1],
      bubbles: true,
    }),
  );
  await new Promise((resolve) => requestAnimationFrame(resolve));
  check(tubeMeshes().length > 0, `box preview has no temporary boundary tubes: ${boxInfo}`);
  viewerCanvas.dispatchEvent(
    new PointerEvent('pointercancel', {
      pointerId: 89,
      pointerType: 'mouse',
      button: 0,
      buttons: 0,
      clientX: end[0],
      clientY: end[1],
      bubbles: true,
    }),
  );
  check(
    tubeMeshes().length === 0 && viewer.selection.length === 0,
    'box cancel kept temporary tubes or changed persistent selection',
  );
  // The default touch path navigates without a Box select control.
  viewer.set({ controls: true, motionSmoothing: 'none' });
  check(!document.querySelector('#viewer [data-control="box-select"]'), 'no Box select button');
  const beforeTouch = JSON.stringify(viewer.camera.toJSON());
  const touchPointer = (type, id, x, y) =>
    viewerCanvas.dispatchEvent(
      new PointerEvent(type, {
        pointerId: id,
        pointerType: 'touch',
        button: type === 'pointermove' ? -1 : 0,
        buttons: type === 'pointerup' ? 0 : 1,
        clientX: rect.left + x,
        clientY: rect.top + y,
        bubbles: true,
      }),
    );
  touchPointer('pointerdown', 90, 40, 30);
  touchPointer('pointermove', 90, 180, 120);
  touchPointer('pointerup', 90, 180, 120);
  check(JSON.stringify(viewer.camera.toJSON()) !== beforeTouch, 'one finger navigates');
  const cameraDirection = () => {
    const { position, target } = viewer.camera.toJSON();
    return JSON.stringify(position.map((value, i) => value - target[i]));
  };
  for (const right of [null, 'pan']) {
    viewer.bindings.mouseButtons.RIGHT = right;
    viewer.camera.setView('front');
    const before = cameraDirection();
    touchPointer('pointerdown', 91, 40, 30);
    touchPointer('pointermove', 91, 180, 120);
    touchPointer('pointerup', 91, 180, 120);
    check(
      cameraDirection() !== before,
      `one finger orbits when the right mouse button is ${right}`,
    );
  }
  viewer.bindings.reset();
  // Focused canvases claim only their own page action. An unclaimed copy stays native.
  const otherHolder = document.createElement('div');
  otherHolder.style.cssText = 'width:320px;height:240px;position:relative';
  document.body.append(otherHolder);
  const other = createViewer(otherHolder, { kernel: 'page' });
  const otherCanvas = otherHolder.querySelector('canvas');
  let firstCopies = 0,
    secondCopies = 0;
  const offFirst = viewer.onAction('copySelection', () => {
    firstCopies++;
    return true;
  });
  const offSecond = other.onAction('copySelection', () => {
    secondCopies++;
    return true;
  });
  const copyKey = /Mac/.test(navigator.platform) ? { metaKey: true } : { ctrlKey: true };
  const pressCopy = (target) =>
    target.dispatchEvent(
      new KeyboardEvent('keydown', {
        key: 'c',
        code: 'KeyC',
        ...copyKey,
        bubbles: true,
        cancelable: true,
      }),
    );
  viewerCanvas.focus();
  check(
    !pressCopy(viewerCanvas) && firstCopies === 1 && secondCopies === 0,
    'first focused canvas owns copy',
  );
  otherCanvas.focus();
  check(
    !pressCopy(otherCanvas) && firstCopies === 1 && secondCopies === 1,
    'second focused canvas owns copy',
  );
  offSecond();
  check(pressCopy(otherCanvas) && secondCopies === 1, 'unclaimed copy stays native');
  offFirst();
  other.dispose();
  otherHolder.remove();
  // Selection alone enables a curved face's contour, and the public camera moves it.
  const curvedHolder = document.createElement('div');
  curvedHolder.style.cssText = 'width:320px;height:240px';
  document.body.append(curvedHolder);
  const curvedViewer = createViewer(curvedHolder, {
    kernel: 'page',
    viewCube: false,
    measure: false,
  });
  try {
    await curvedViewer.show(golf.Part.cylinder(10, 30), 'curved');
    curvedViewer.camera.setView('front');
    const curvedRect = curvedHolder.querySelector('canvas').getBoundingClientRect();
    const side = curvedViewer
      .pickAt({
        clientX: curvedRect.left + curvedRect.width / 2,
        clientY: curvedRect.top + curvedRect.height / 2,
      })
      .find((hit) => hit.kind === 'face');
    check(side, 'the curved face is pickable');
    // Both sides of a cylinder belong to one face and project with opposite winding.
    const frame = await curvedViewer.captureFrame();
    const x = Math.floor(frame.width / 2),
      y = Math.floor(frame.height / 2);
    const walls = frame.pick(x, y, { all: true });
    const preview = await frame.preview(walls);
    check(
      walls.length === 2 && preview.legend[0].colour === preview.legend[1].colour,
      'near and far crossings identify the same wall',
    );
    const wallPixel = async (image) => {
      const bitmap = await createImageBitmap(image);
      const ctx = new OffscreenCanvas(1, 1).getContext('2d');
      ctx.drawImage(bitmap, x, y + 32, 1, 1, 0, 0, 1, 1);
      bitmap.close();
      return ctx.getImageData(0, 0, 1, 1).data.join(',');
    };
    check(
      (await wallPixel(frame.image)) !== (await wallPixel(preview.image)),
      'the wall is tinted away from the pick rings',
    );
    curvedViewer.shown.instance(side.instance).faces(side.id).style({ borderCurves: false });
    const contourStyles = [];
    const setCurvedStyles = curvedViewer.port.setStyles;
    curvedViewer.port.setStyles = (model, body, rows) => {
      contourStyles.push(...rows.flatMap((row) => row.contours ?? []));
      setCurvedStyles(model, body, rows);
    };
    const picture = async () => {
      const bitmap = await createImageBitmap(
        await curvedViewer.capture({ width: 320, height: 240 }),
      );
      const surface = document.createElement('canvas');
      surface.width = 320;
      surface.height = 240;
      const context = surface.getContext('2d', { willReadFrequently: true });
      context.drawImage(bitmap, 0, 0);
      bitmap.close();
      return context.getImageData(0, 0, 320, 240).data;
    };
    const countChanges = (a, b) => {
      let count = 0;
      for (let i = 0; i < a.length; i += 4)
        if (
          Math.abs(a[i] - b[i]) + Math.abs(a[i + 1] - b[i + 1]) + Math.abs(a[i + 2] - b[i + 2]) >
          30
        )
          count++;
      return count;
    };
    for (const view of ['front', 'iso']) {
      curvedViewer.camera.setView(view);
      const plain = await picture();
      contourStyles.length = 0;
      curvedViewer.select(curvedViewer.shown.instance(side.instance).faces(side.id));
      await new Promise((resolve) => requestAnimationFrame(resolve));
      check(
        contourStyles.some((item) => item.id === side.id),
        `selection enables the host face's contour despite borderCurves: false in ${view} view`,
      );
      const selected = await picture();
      check(countChanges(plain, selected) > 20, `selection draws curved face in ${view} view`);
      curvedViewer.select(null);
    }
  } finally {
    curvedViewer.dispose();
    curvedHolder.remove();
  }
  viewer.set({ viewCube: true, measure: true });
  window.__controlsReady = viewer;
  await new Promise((resolve) => {
    window.__controlsRelease = resolve;
  });
  viewer.dispose();
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
