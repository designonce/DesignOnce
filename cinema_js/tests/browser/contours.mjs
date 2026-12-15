// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import {
  Camera,
  cameraState,
  capture,
  createRenderPort,
  loadGolf,
  meshByFace,
  PickScene,
  pickAt,
  Scene,
  sampleEdges,
} from '/dist/internals.js';

const check = (ok, text) => {
  if (!ok) throw new Error(text);
};
const golf = await loadGolf();
const part = golf.Part.cylinder(10, 30);
const mesh = meshByFace(part, 0.12, 15);
const curved = mesh.faces.find((face) =>
  face.normals.some((n, i) => i % 3 === 0 && Math.abs(n - face.normals[0]) > 0.2),
);
check(curved, 'no curved cylinder face');
const positions = (x) => [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, 0, 0, 1];
const render = {
  blendMode: 'normal',
  depthMode: 'normal',
  side: 'front',
  computedMaterial: 'none',
  outline: null,
};
const row = (color, width, extra = {}) => ({
  face: { opacity: 1, visible: true, surface: 'shaded' },
  faces: [],
  contours: width ? [{ id: curved.id, style: { color, width, shape: 'line' } }] : [],
  edge: { strokeWidth: 1, visible: false, showThrough: false },
  offset: { position: [0, 0, 0], rotation: [0, 0, 0] },
  duration: 0,
  render: { ...render, ...extra },
});
const canvas = document.createElement('canvas');
canvas.style.cssText = 'width:400px;height:300px';
document.body.append(canvas);
const scene = new Scene(canvas);
scene.resize(400, 300);
const view = { direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 120 };
scene.setCamera(view);
const change = {
  model: 'm',
  body: 'cylinder',
  whole: true,
  faces: mesh.faces,
  removedFaces: [],
  edges: sampleEdges(part, 0.12),
  removedEdges: [],
  bounds: mesh.bounds,
  closed: mesh.closed,
  warnings: mesh.warnings,
};
scene.applyChanges(change);
scene.setInstances('m', 'cylinder', [positions(-25), positions(25)]);
const pixels = () => {
  scene.draw();
  const gl = scene.renderer.getContext();
  const raw = new Uint8Array(400 * 300 * 4);
  gl.readPixels(0, 0, 400, 300, gl.RGBA, gl.UNSIGNED_BYTE, raw);
  return raw;
};
const pixelsAtRatio = (ratio) => {
  scene.draw();
  const gl = scene.renderer.getContext();
  const raw = new Uint8Array(400 * ratio * 300 * ratio * 4);
  gl.readPixels(0, 0, 400 * ratio, 300 * ratio, gl.RGBA, gl.UNSIGNED_BYTE, raw);
  return raw;
};
const differenceAtRatio = (a, b, x0, x1, ratio) => {
  let count = 0;
  for (let y = 30 * ratio; y < 270 * ratio; y++)
    for (let x = x0 * ratio; x < x1 * ratio; x++) {
      const p = ((300 * ratio - 1 - y) * 400 * ratio + x) * 4;
      if (
        Math.abs(a[p] - b[p]) + Math.abs(a[p + 1] - b[p + 1]) + Math.abs(a[p + 2] - b[p + 2]) >
        25
      )
        count++;
    }
  return count;
};
const difference = (a, b, x0, x1) => {
  let count = 0;
  for (let y = 30; y < 270; y++)
    for (let x = x0; x < x1; x++) {
      const p = ((299 - y) * 400 + x) * 4;
      if (
        Math.abs(a[p] - b[p]) + Math.abs(a[p + 1] - b[p + 1]) + Math.abs(a[p + 2] - b[p + 2]) >
        25
      )
        count++;
    }
  return count;
};
try {
  check(window.devicePixelRatio === 1, 'pixel ratio');
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), row('#00ff00', 0)]);
  const plain = pixels();
  check(!scene.contourIds.target, 'contour depth target allocated with no contours');
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 5), row('#00ff00', 0)]);
  const styled = pixels();
  check(scene.contourIds.target?.depthTexture, 'visible contour has no depth texture');
  const firstDraw = scene.bodies.get('m\u0000cylinder').instances[0].contourDraws[0];
  const firstBuffer = firstDraw.layer.geometry.getAttribute('instanceStart');
  const firstVersion = firstBuffer.version;
  scene.styleInstances('m', 'cylinder', [row('#0000ff', 7), row('#00ff00', 0)]);
  pixels();
  check(
    scene.bodies.get('m\u0000cylinder').instances[0].contourDraws[0] === firstDraw,
    'style change replaced contour geometry',
  );
  check(firstBuffer.version === firstVersion, 'style change re-uploaded contour segments');
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 5), row('#00ff00', 0)]);
  pixels();
  check(difference(plain, styled, 90, 200) > 10, 'styled cylinder has no side contour');
  check(difference(plain, styled, 201, 310) === 0, 'unstyled placement changed');
  // Selection and the CAD boundary use the same colour. Hover and box previews temporarily
  // replace that colour on the host face and must restore it when they end.
  const preview = {
    model: 'm',
    body: 'cylinder',
    instance: 0,
    face: curved.id,
    style: { color: '#00ff00', width: 5, shape: 'line' },
  };
  for (const name of ['hover', 'box']) {
    scene.setTemporaryContours(name, [preview]);
    const green = pixels();
    check(
      scene.bodies.get('m\u0000cylinder').instances[0].contourDraws[0] === firstDraw &&
        firstBuffer.version === firstVersion,
      `${name} rebuilt unchanged contour`,
    );
    let colored = 0;
    for (let y = 65; y < 235; y++)
      for (let x = 90; x < 200; x++) {
        const i = ((299 - y) * 400 + x) * 4;
        if (Math.abs(styled[i] - plain[i]) + Math.abs(styled[i + 1] - plain[i + 1]) < 40) continue;
        if (green[i + 1] > green[i] + 50) colored++;
      }
    check(colored > 10, `${name} contour does not match green CAD boundary`);
    scene.setTemporaryContours(name, []);
    check(difference(styled, pixels(), 90, 200) === 0, `${name} contour did not clear`);
  }
  // A styled but unselected face has physical CAD boundary tubes and a screen-width contour.
  const edgeIds = curved.edges?.filter((id) => change.edges.some((e) => e.id === id)) ?? [];
  check(edgeIds.length > 0, 'curved face has no CAD boundaries');
  const withTubes = row('#ff0000', 5);
  withTubes.edges = [{ ids: edgeIds, color: '#ff0000', width: 5, shape: 'tube', radius: 0.75 }];
  scene.styleInstances('m', 'cylinder', [withTubes, row('#00ff00', 0)]);
  const tubeCount = () =>
    scene.three.children.filter(
      (child) =>
        child.material?.type === 'MeshBasicMaterial' && child.geometry?.getIndex()?.count > 0,
    ).length;
  check(tubeCount() > 0, 'styled face bounds have no tube');
  scene.styleInstances('m', 'cylinder', [{ ...row('#ff0000', 5), edges: [] }, row('#00ff00', 0)]);
  check(tubeCount() === 0, 'removing face tube style left geometry');

  // A planar cap has a constant normal: its zero gradient must not produce a false line.
  const cap = mesh.faces.find(
    (f) =>
      f.id !== curved.id &&
      f.normals[2] < -0.5 &&
      f.normals.every((n, i) => Math.abs(n - f.normals[i % 3]) < 1e-6),
  );
  check(cap, 'cylinder has no planar cap');
  scene.setCamera({ direction: [0, 0, 1], up: [0, 1, 0], target: [0, 0, 0], height: 120 });
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), row('#00ff00', 0)]);
  const flatPlain = pixels();
  const capCenter = ((299 - 150) * 400 + 137) * 4;
  check(flatPlain[capCenter] < 245, 'planar cap is not visible');
  const flat = row('#ff0000', 0);
  flat.contours = [{ id: cap.id, style: { color: '#ff0000', width: 5, shape: 'line' } }];
  scene.styleInstances('m', 'cylinder', [flat, row('#00ff00', 0)]);
  check(difference(flatPlain, pixels(), 90, 200) === 0, 'zero gradient drew a cap contour');
  // Seen from below, the planar end cap covers part of the side silhouette. Its own
  // face ID must not grant the side contour the large lift reserved for the curved face.
  for (const camera of [
    { direction: [0, 1, 0.65], up: [0, 0, 1], target: [-25, 0, 0], height: 65 },
    cameraState(
      new Camera({
        projection: 'perspective',
        position: [-25, -75, -40],
        target: [-25, 0, 0],
        up: [0, 0, 1],
        fov: 50,
      }),
    ),
  ]) {
    scene.setCamera(camera);
    const tinted = row('#ff0000', 0);
    tinted.faces = [
      { id: cap.id, style: { color: '#00ff00', visible: true, opacity: 1, surface: 'shaded' } },
    ];
    scene.styleInstances('m', 'cylinder', [tinted, row('#00ff00', 0)]);
    const bare = pixels();
    tinted.contours = [{ id: curved.id, style: { color: '#ff0000', width: 6, shape: 'line' } }];
    scene.styleInstances('m', 'cylinder', [tinted, row('#00ff00', 0)]);
    const outlined = pixels();
    let capInterior = 0,
      leaks = 0;
    const green = (image, x, y) => {
      const i = ((299 - y) * 400 + x) * 4;
      return image[i + 1] > image[i] + 35 && image[i + 1] > image[i + 2] + 35;
    };
    for (let y = 40; y < 250; y++)
      for (let x = 100; x < 300; x++) {
        if (!green(bare, x, y)) continue;
        if ([-5, 0, 5].some((d) => !green(bare, x + d, y) || !green(bare, x, y + d))) continue;
        capInterior++;
        const p = ((299 - y) * 400 + x) * 4;
        if (outlined[p] > outlined[p + 1] + 40) leaks++;
      }
    check(capInterior > 20, 'no exposed planar cap to test contour occlusion');
    check(
      leaks === 0,
      `${camera.projection ?? 'orthographic'} side contour crossed planar cap: ${leaks}`,
    );
    check(difference(bare, outlined, 100, 300) > 10, 'side silhouette missing beside planar cap');
  }
  scene.setCamera(view);

  // The surface shader must follow a camera turn, not retain the first view's contour.
  scene.setCamera({ ...view, direction: [1, 1, 0] });
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), row('#00ff00', 0)]);
  const turnedPlain = pixels();
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 5), row('#00ff00', 0)]);
  check(difference(turnedPlain, pixels(), 90, 200) > 10, 'contour missing after camera turn');
  scene.setCamera(view);

  // Clipping must remove the host fragment and its contour together.
  const section = {
    plane: [1, 0, 0, -25],
    models: ['m'],
    cap: null,
    keepEdges: false,
    show: false,
    outline: null,
  };
  scene.setSections([section]);
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), row('#00ff00', 0)]);
  const cutPlain = pixels();
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 5), row('#00ff00', 0)]);
  const cutStyled = pixels();
  check(difference(cutPlain, cutStyled, 90, 135) === 0, 'contour leaks past section');
  check(difference(cutPlain, cutStyled, 140, 200) > 10, 'section removed surviving contour');
  scene.setSections([]);

  // The inverse-transpose of each instance matrix must preserve the contour on a scaled copy.
  const scaled = positions(25);
  scaled[0] = 1.6;
  scaled[5] = 0.55;
  scene.setInstances('m', 'cylinder', [positions(-25), scaled]);
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), row('#00ff00', 0)]);
  const scaledPlain = pixels();
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), row('#00ff00', 5)]);
  check(difference(scaledPlain, pixels(), 200, 340) > 10, 'scaled instance lost contour');
  scene.setInstances('m', 'cylinder', [positions(-25), positions(25)]);

  // Test the same CSS width with a two-pixel device backing store.
  scene.renderer.setPixelRatio(2);
  scene.resize(400, 300);
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), row('#00ff00', 0)]);
  check(
    scene.renderer.getPixelRatio() === 2 && scene.renderer.getContext().drawingBufferWidth === 800,
    'two-pixel backing store is not active',
  );
  const twicePlain = pixelsAtRatio(2);
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 5), row('#00ff00', 0)]);
  const twiceCount = differenceAtRatio(twicePlain, pixelsAtRatio(2), 90, 200, 2);
  const onceCount = difference(plain, styled, 90, 200);
  check(
    twiceCount > onceCount * 1.3 && twiceCount < onceCount * 7,
    `CSS-width contour does not scale with the device backing store: ${onceCount} ${twiceCount}`,
  );
  // Capture has its own DPR. Compare the contour's area in CSS pixels at both resolutions.
  const captured = async (dpr, width) => {
    scene.styleInstances('m', 'cylinder', [row('#ff0000', width), row('#00ff00', 0)]);
    const bitmap = await createImageBitmap(await capture(scene, { width: 400, height: 300, dpr }));
    const canvas = document.createElement('canvas');
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    const context = canvas.getContext('2d', { willReadFrequently: true });
    context.drawImage(bitmap, 0, 0);
    bitmap.close();
    return context.getImageData(0, 0, canvas.width, canvas.height).data;
  };
  const captureCounts = [];
  for (const dpr of [1, 2]) {
    const plainCapture = await captured(dpr, 0);
    const styledCapture = await captured(dpr, 5);
    captureCounts.push(differenceAtRatio(plainCapture, styledCapture, 90, 200, dpr) / (dpr * dpr));
  }
  check(
    captureCounts[0] > captureCounts[1] * 0.6 && captureCounts[0] < captureCounts[1] * 1.5,
    `capture contour width used the live DPR instead of its own: ${captureCounts}`,
  );
  scene.renderer.setPixelRatio(1);
  scene.resize(400, 300);
  // Zoom about a fixed point: ortho contour positions scale by two, but CSS width does not.
  scene.setCamera({ ...view, target: [-25, 0, 0], height: 120 });
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), row('#00ff00', 0)]);
  const zoomPlain = pixels();
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 5), row('#00ff00', 0)]);
  const zoomStyled = pixels();
  const contourBuffer = scene.three.children
    .find((object) => object.visible && object.material?.uniforms?.contourRadius?.value > 0)
    ?.geometry.getAttribute('instanceStart');
  check(contourBuffer, 'contour has no line buffer');
  const beforeZoom = contourBuffer.version;
  scene.setCamera({ ...view, target: [-25, 0, 0], height: 60 });
  pixels();
  check(contourBuffer.version === beforeZoom, 'orthographic zoom re-extracted the contour');
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), row('#00ff00', 0)]);
  const closePlain = pixels();
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 5), row('#00ff00', 0)]);
  const closeStyled = pixels();
  const changed = (a, b, x, y) => {
    const i = ((299 - y) * 400 + x) * 4;
    return (
      Math.abs(a[i] - b[i]) + Math.abs(a[i + 1] - b[i + 1]) + Math.abs(a[i + 2] - b[i + 2]) > 40
    );
  };
  let compared = 0,
    aligned = 0;
  const failures = [];
  for (let y = 125; y < 175; y++)
    for (const side of [-1, 1]) {
      const xs = [];
      const zoomXs = [];
      for (let x = side < 0 ? 155 : 201; x < (side < 0 ? 199 : 245); x++)
        if (changed(zoomPlain, zoomStyled, x, y)) xs.push(x);
      const yy = 150 + 2 * (y - 150);
      for (let x = side < 0 ? 100 : 201; x < (side < 0 ? 199 : 300); x++)
        if (changed(closePlain, closeStyled, x, yy)) zoomXs.push(x);
      if (!xs.length || !zoomXs.length) continue;
      compared++;
      // The centre of the full-width line follows the outline; neither half scales with zoom.
      const centre = (xs[0] + xs.at(-1)) / 2;
      const zoomCentre = (zoomXs[0] + zoomXs.at(-1)) / 2;
      if (
        Math.abs(zoomCentre - (200 + 2 * (centre - 200))) <= 1.5 &&
        Math.abs(xs.length - zoomXs.length) <= 2
      )
        aligned++;
      else if (failures.length < 3)
        failures.push({ y, side, centre, zoomCentre, widths: [xs.length, zoomXs.length] });
    }
  check(
    compared > 10 && aligned / compared > 0.9,
    `orthographic zoom shifted contour or its CSS width: ${aligned}/${compared} ${JSON.stringify(failures)}`,
  );
  scene.setCamera(view);
  const picks = new PickScene();
  picks.updateBody(change);
  picks.setInstances('m', 'cylinder', [
    { path: '/0', matrix: positions(-25) },
    { path: '/1', matrix: positions(25) },
  ]);
  let contourPicked = false;
  for (let y = 118; y < 182 && !contourPicked; y++)
    for (let x = 130; x < 200; x++) {
      const i = ((299 - y) * 400 + x) * 4;
      if (Math.abs(plain[i] - styled[i]) < 25) continue;
      contourPicked = pickAt(picks, view, x, y, { left: 0, top: 0, width: 400, height: 300 }).some(
        (hit) => hit.kind === 'face' && hit.id === curved.id,
      );
      if (contourPicked) break;
    }
  check(contourPicked, 'visible contour did not pick its host face');
  let outsidePicked = false;
  for (let y = 125; y < 175 && !outsidePicked; y++)
    for (let x = 104; x < 125; x++) {
      const p = ((299 - y) * 400 + x) * 4;
      if (plain[p] < 245 || styled[p] <= styled[p + 1] + 40) continue;
      outsidePicked =
        scene.contourHit(x, y, { left: 0, top: 0, width: 400, height: 300 })?.face === curved.id;
      if (outsidePicked) break;
    }
  check(outsidePicked, 'outer half of contour did not resolve to its host face');
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), row('#00ff00', 5)]);
  check(difference(plain, pixels(), 201, 310) > 10, 'second placement has no contour');
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), row('#00ff00', 0)]);
  pixels();
  check(
    scene.contourIds.entries.size === 0 &&
      scene.contourIds.caps.size === 0 &&
      !scene.contourIds.target,
    'contour shutdown retained ID pass resources',
  );
  const faded = row('#ff0000', 5);
  faded.face.opacity = 0.5;
  scene.styleInstances('m', 'cylinder', [faded, row('#00ff00', 0)]);
  const seeThrough = pixels();
  faded.contours = [];
  scene.styleInstances('m', 'cylinder', [faded, row('#00ff00', 0)]);
  check(difference(seeThrough, pixels(), 90, 200) > 10, 'see-through surface has no contour');
  const edgesOnly = row('#ff0000', 5);
  edgesOnly.face.surface = 'edges';
  scene.styleInstances('m', 'cylinder', [edgesOnly, row('#00ff00', 0)]);
  const edges = pixels();
  edgesOnly.contours = [];
  scene.styleInstances('m', 'cylinder', [edgesOnly, row('#00ff00', 0)]);
  check(difference(edges, pixels(), 90, 200) === 0, 'edges-only draws contours');
  const wireframe = row('#ff0000', 5);
  wireframe.face.surface = 'wireframe';
  scene.styleInstances('m', 'cylinder', [wireframe, row('#00ff00', 0)]);
  const wire = pixels();
  wireframe.contours = [];
  scene.styleInstances('m', 'cylinder', [wireframe, row('#00ff00', 0)]);
  check(difference(wire, pixels(), 90, 200) > 10, 'wireframe lost its contour');
  const zeroAlphaWire = row('#ff0000', 5);
  zeroAlphaWire.face.surface = 'wireframe';
  zeroAlphaWire.face.opacity = 0;
  scene.styleInstances('m', 'cylinder', [zeroAlphaWire, row('#00ff00', 0)]);
  const wireZero = pixels();
  zeroAlphaWire.contours = [];
  scene.styleInstances('m', 'cylinder', [zeroAlphaWire, row('#00ff00', 0)]);
  check(difference(wireZero, pixels(), 90, 200) > 10, 'zero-alpha wireframe lost its contour');
  scene.styleInstances('m', 'cylinder', [
    row('#ff0000', 5, { computedMaterial: 'scene-normal' }),
    row('#00ff00', 0),
  ]);
  const normal = pixels();
  scene.styleInstances('m', 'cylinder', [
    row('#ff0000', 0, { computedMaterial: 'scene-normal' }),
    row('#00ff00', 0),
  ]);
  check(difference(normal, pixels(), 90, 200) === 0, 'computed normal draws contours');
  scene.styleInstances('m', 'cylinder', [
    row('#ff0000', 5, { computedMaterial: 'depth-map' }),
    row('#00ff00', 0),
  ]);
  const depth = pixels();
  scene.styleInstances('m', 'cylinder', [
    row('#ff0000', 0, { computedMaterial: 'depth-map' }),
    row('#00ff00', 0),
  ]);
  check(difference(depth, pixels(), 90, 200) === 0, 'computed depth draws contours');
  const photo = new Camera({
    projection: 'perspective',
    position: [0, -120, 0],
    target: [0, 0, 0],
    up: [0, 0, 1],
    fov: 50,
  });
  scene.setCamera(cameraState(photo));
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), row('#00ff00', 0)]);
  const plainPhoto = pixels();
  scene.styleInstances('m', 'cylinder', [row('#ff0000', 5), row('#00ff00', 0)]);
  check(difference(plainPhoto, pixels(), 90, 200) > 10, 'perspective contour is missing');

  // In each projection, a box preview must draw a rear face's contour through the front part,
  // exactly as the front-depth CAD boundary overlay does.
  for (const camera of [view, cameraState(photo)]) {
    scene.setCamera(camera);
    const rear = positions(-25);
    rear[13] = 22;
    const front = positions(-19);
    front[0] = 1.5;
    front[10] = 1.5;
    scene.setInstances('m', 'cylinder', [front, rear]);
    scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), row('#ff0000', 0)]);
    const covered = pixels();
    scene.styleInstances('m', 'cylinder', [row('#ff0000', 5), row('#ff0000', 0)]);
    const selected = pixels();
    check(
      difference(covered, selected, 90, 200) > 10,
      `${camera.projection ?? 'orthographic'} selection did not colour the contour`,
    );
    scene.setTemporaryContours('hover', [
      {
        model: 'm',
        body: 'cylinder',
        instance: 0,
        face: curved.id,
        style: { color: '#00ff00', width: 5, shape: 'line' },
      },
    ]);
    const hovered = pixels();
    let green = 0;
    for (let y = 90; y < 210; y++)
      for (let x = 90; x < 200; x++) {
        const p = ((299 - y) * 400 + x) * 4;
        if (hovered[p + 1] > hovered[p] + 50) green++;
      }
    check(green > 10, `${camera.projection ?? 'orthographic'} hover did not colour the contour`);
    // A colour whose linear and sRGB values differ: the line must show the colour asked for.
    scene.setTemporaryContours('hover', [
      {
        model: 'm',
        body: 'cylinder',
        instance: 0,
        face: curved.id,
        style: { color: '#ff7300', width: 5, shape: 'line' },
      },
    ]);
    const orange = pixels();
    let exact = 0;
    for (let y = 90; y < 210; y++)
      for (let x = 90; x < 200; x++) {
        const p = ((299 - y) * 400 + x) * 4;
        if (
          Math.abs(orange[p] - 0xff) <= 3 &&
          Math.abs(orange[p + 1] - 0x73) <= 3 &&
          Math.abs(orange[p + 2] - 0x00) <= 3
        )
          exact++;
      }
    check(
      exact > 10,
      `${camera.projection ?? 'orthographic'} contour colour is not the requested #ff7300`,
    );
    scene.setTemporaryContours('hover', []);
    scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), row('#ff0000', 5)]);
    check(
      difference(covered, pixels(), 130, 200) === 0,
      `${camera.projection ?? 'orthographic'} hidden contour leaked through front part`,
    );
    const through = row('#ff0000', 5);
    through.edge.showThrough = true;
    scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), through]);
    check(
      difference(covered, pixels(), 130, 200) > 10,
      `${camera.projection ?? 'orthographic'} hidden contour pass is missing`,
    );
    scene.styleInstances('m', 'cylinder', [
      row('#ff0000', 0),
      row('#ff0000', 5, { depthMode: 'xray' }),
    ]);
    check(
      difference(covered, pixels(), 130, 200) > 10,
      `${camera.projection ?? 'orthographic'} x-ray contour is missing`,
    );
    scene.styleInstances('m', 'cylinder', [row('#ff0000', 0), row('#ff0000', 0)]);
    scene.setTemporaryContours('box', [
      {
        model: 'm',
        body: 'cylinder',
        instance: 1,
        face: curved.id,
        style: { color: '#00ff00', width: 5, shape: 'line' },
      },
    ]);
    check(
      difference(covered, pixels(), 130, 200) > 10,
      `${camera.projection ?? 'orthographic'} box preview contour hidden by front part`,
    );
    scene.setTemporaryContours('box', []);
  }
  scene.setInstances('m', 'cylinder', [positions(-25), positions(25)]);
  const bore = golf.Part.torus(14, 5);
  bore.cut(golf.Part.cylinder(3, 30, golf.Location.translation(14, 0, 0)));
  const path = golf.Path.spline([4, 0, 15, 4.6, 0, 9, 6, 0, 0, 5.5, 0, -10], [0, 0, -1, 0, 0, -1]);
  const freeform = golf.Part.empty();
  golf.Sketch.circle(freeform, 0.5)
    .place_on(freeform, new golf.Plane(path.start(), [1, 0, 0], path.start_direction()))
    .sweep(freeform, path, false);
  // These faces include a pointed surface, a ring, a spline sweep and a ring trimmed by a bore.
  for (const [name, shape] of [
    ['sphere', golf.Part.sphere(14)],
    ['cylinder', golf.Part.cylinder(10, 30)],
    ['cone', golf.Part.cone(12, 0, 30)],
    ['torus', golf.Part.torus(14, 5)],
    ['freeform', freeform],
    ['trimmed-bore', bore],
  ]) {
    const surface = meshByFace(shape, 0.12, 15);
    const face = surface.faces.find((f) =>
      f.normals.some((n, i) => Math.abs(n - f.normals[i % 3]) > 0.15),
    );
    check(face, `${name} has no curved face`);
    const other = new Scene(document.createElement('canvas'));
    other.resize(400, 300);
    other.setCamera(
      name === 'trimmed-bore'
        ? { direction: [0, 0, 1], up: [0, 1, 0], target: [0, 0, 0], height: 100 }
        : { direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 100 },
    );
    const shapeChange = {
      model: 'other',
      body: name,
      whole: true,
      faces: surface.faces,
      removedFaces: [],
      edges: [],
      removedEdges: [],
      bounds: surface.bounds,
      closed: surface.closed,
      warnings: surface.warnings,
    };
    other.applyChanges(shapeChange);
    other.setInstances('other', name, [positions(0)]);
    const plainRow = row('#e00000', 0);
    const silhouetteWidth = ['sphere', 'cylinder', 'torus'].includes(name) ? 2 : 5;
    other.styleInstances('other', name, [plainRow]);
    const read = () => {
      other.draw();
      const gl = other.renderer.getContext();
      const image = new Uint8Array(400 * 300 * 4);
      gl.readPixels(0, 0, 400, 300, gl.RGBA, gl.UNSIGNED_BYTE, image);
      return image;
    };
    let without = read();
    if (name === 'trimmed-bore') {
      const uncut = meshByFace(golf.Part.torus(14, 5), 0.12, 15);
      check(surface.faces.length > uncut.faces.length, 'cut did not add a trimmed face');
      other.applyChanges({
        ...shapeChange,
        faces: uncut.faces,
        bounds: uncut.bounds,
        closed: uncut.closed,
        warnings: uncut.warnings,
      });
      check(difference(without, read(), 50, 350) > 10, 'trimmed hole has no pixel difference');
      other.applyChanges(shapeChange);
      other.setCamera({ direction: [0, 1, 1], up: [0, 0, 1], target: [0, 0, 0], height: 100 });
      without = read();
    }
    other.styleInstances('other', name, [
      {
        ...plainRow,
        contours: (['freeform', 'trimmed-bore'].includes(name) ? surface.faces : [face]).map(
          (f) => ({
            id: f.id,
            style: { color: '#e00000', width: silhouetteWidth, shape: 'line' },
          }),
        ),
      },
    ]);
    const orthoStyled = read();
    check(difference(without, orthoStyled, 50, 350) > 10, `${name} has no orthographic contour`);
    const nearCoverageEdge = (image, x, y) => {
      for (let dy = -2; dy <= 2; dy++)
        for (let dx = -2; dx <= 2; dx++) {
          const i = ((299 - y - dy) * 400 + x + dx) * 4;
          if (image[i] > 250 && image[i + 1] > 250 && image[i + 2] > 250) return true;
        }
      return false;
    };
    const silhouettePixels = (base, contour, projection) => {
      if (!['sphere', 'cylinder', 'torus'].includes(name)) return;
      let total = 0,
        edge = 0;
      for (let y = 50; y < 250; y++)
        for (let x = 50; x < 350; x++) {
          const i = ((299 - y) * 400 + x) * 4;
          if (
            Math.abs(base[i] - contour[i]) +
              Math.abs(base[i + 1] - contour[i + 1]) +
              Math.abs(base[i + 2] - contour[i + 2]) <
            55
          )
            continue;
          total++;
          if (nearCoverageEdge(base, x, y)) edge++;
        }
      check(total > 10, `${name} ${projection} has no visible silhouette`);
      if (name !== 'torus')
        check(
          edge / total > 0.9,
          `${name} ${projection} drew contours inside its face: ${edge}/${total}`,
        );
      if (name === 'torus') {
        // On a side-on torus the middle of the front tube faces the eye. A UV stripe there
        // is not a contour, even though a depth step elsewhere in the ring can be one.
        for (let y = 145; y <= 155; y++)
          for (let x = 190; x <= 210; x++) {
            const i = ((299 - y) * 400 + x) * 4;
            if (nearCoverageEdge(base, x, y) || base[i] > 250) continue;
            check(
              Math.abs(base[i] - contour[i]) + Math.abs(base[i + 1] - contour[i + 1]) < 55,
              `torus ${projection} has an interior UV contour at ${x},${y}`,
            );
          }
      }
      if (name === 'sphere') {
        let boundary = 0,
          outlined = 0;
        for (let y = 55; y < 245; y++)
          for (let x = 55; x < 345; x++) {
            const i = ((299 - y) * 400 + x) * 4;
            if (base[i] > 250 && base[i + 1] > 250 && base[i + 2] > 250) continue;
            if (!nearCoverageEdge(base, x, y)) continue;
            boundary++;
            if (
              [-2, -1, 0, 1, 2].some((dy) =>
                [-2, -1, 0, 1, 2].some((dx) => {
                  const p = ((299 - y - dy) * 400 + x + dx) * 4;
                  return (
                    Math.abs(base[p] - contour[p]) +
                      Math.abs(base[p + 1] - contour[p + 1]) +
                      Math.abs(base[p + 2] - contour[p + 2]) >
                    55
                  );
                }),
              )
            )
              outlined++;
          }
        check(
          boundary > 20 && outlined / boundary >= 0.9,
          `${name} ${projection} contour misses coverage edge: ${outlined}/${boundary}`,
        );
      }
    };
    silhouettePixels(without, orthoStyled, 'orthographic');
    if (name === 'sphere' || name === 'cylinder') {
      // A different part in front of the silhouette must not inherit the rear face's large lift.
      // A thin plate's planar front face covers the right-hand outline in both projections.
      const plate = meshByFace(golf.Part.cuboid(20, 2, 36), 0.12, 15);
      const occluder = {
        ...change,
        model: 'plate',
        body: 'front',
        faces: plate.faces,
        edges: [],
        bounds: plate.bounds,
        closed: plate.closed,
        warnings: plate.warnings,
      };
      other.applyChanges(occluder);
      const front = positions(12);
      front[13] = -22;
      other.setInstances('plate', 'front', [front]);
      const plateStyle = row('#00ff00', 0);
      plateStyle.face.color = '#00ff00';
      const testOcclusion = (projection) => {
        const sphereLine = {
          ...plainRow,
          contours: [{ id: face.id, style: { color: '#e00000', width: 5, shape: 'line' } }],
        };
        other.styleInstances('plate', 'front', [plateStyle]);
        other.styleInstances('other', name, [sphereLine]);
        const outlined = read();
        other.styleInstances('other', name, [plainRow]);
        const covered = read();
        other.setInstances('plate', 'front', []);
        const bare = read();
        other.styleInstances('other', name, [sphereLine]);
        const uncovered = read();
        other.setInstances('plate', 'front', [front]);
        other.styleInstances('other', name, [sphereLine]);
        let interior = 0,
          expected = 0,
          hiddenPick = null,
          portPixel = null;
        for (let y = 90; y < 210; y++)
          for (let x = 220; x < 270; x++) {
            const i = ((299 - y) * 400 + x) * 4;
            // Only pixels well inside the green occluder, away from its boundary.
            if (covered[i + 1] <= covered[i] + 8) continue;
            if (
              [-3, 0, 3].some((d) => {
                const p = ((299 - y) * 400 + x + d) * 4;
                return covered[p + 1] <= covered[p] + 8;
              })
            )
              continue;
            if (Math.abs(uncovered[i] - bare[i]) + Math.abs(uncovered[i + 1] - bare[i + 1]) > 40) {
              expected++;
              if (bare[i] > 245 && bare[i + 1] > 245 && bare[i + 2] > 245) portPixel ??= [x, y];
              const hit = other.contourHit(x, y, { left: 0, top: 0, width: 400, height: 300 });
              if (hit?.face === face.id)
                hiddenPick = { x, y, point: hit.point, eye: other.camera.position.toArray() };
            }
            if (
              Math.abs(outlined[i] - covered[i]) + Math.abs(outlined[i + 1] - covered[i + 1]) >
              40
            )
              interior++;
          }
        check(expected > 5, `${projection} cap does not cover ${name} silhouette: ${expected}`);
        check(
          !hiddenPick,
          `${projection} ${name} picked contour behind front part ${JSON.stringify(hiddenPick)}`,
        );
        if (name === 'sphere' && projection === 'orthographic') {
          check(portPixel, 'no outer contour under the unpickable plate');
          const host = document.createElement('div');
          host.style.cssText = 'width:400px;height:300px';
          document.body.append(host);
          const port = createRenderPort(host);
          port.applyChanges(shapeChange);
          port.applyChanges(occluder);
          port.setCamera(view);
          port.setStyles('other', name, [{ ...sphereLine, matrix: positions(0), path: '/sphere' }]);
          port.setStyles('plate', 'front', [
            { ...plateStyle, matrix: front, path: '/plate', pickable: false },
          ]);
          const rect = port.rect();
          const picked = port.pickAt(view, rect.left + portPixel[0], rect.top + portPixel[1]);
          check(
            !picked.some((hit) => hit.kind === 'face' && hit.model === 'other'),
            'port selected a contour behind an unpickable surface',
          );
          port.dispose();
          host.remove();
        }
        check(
          interior === 0,
          `${projection} ${name} contour crossed planar cap: ${interior} pixels`,
        );
        // A front-facing open sheet styled back-only must not write face ID/depth.
        const sheetFace = plate.faces.find((f) => f.normals[1] < -0.9);
        check(sheetFace, 'plate has no front-facing sheet');
        other.applyChanges({ ...occluder, faces: [sheetFace] });
        other.styleInstances('plate', 'front', [
          { ...plateStyle, face: { ...plateStyle.face, side: 'back' } },
        ]);
        const backOnly = read();
        check(
          difference(uncovered, backOnly, 220, 270) === 0,
          `${projection} back-only sheet hid the visible contour`,
        );
        other.applyChanges(occluder);
        other.styleInstances('plate', 'front', [plateStyle]);
        const gl = other.renderer.getContext();
        const getParameter = gl.getParameter;
        try {
          gl.getParameter = (key) =>
            key === gl.MAX_TEXTURE_SIZE ? 200 : getParameter.call(gl, key);
          const fallback = read();
          const draw = other.bodies.get(`other\u0000${name}`).instances[0].contourDraws[0];
          check(
            draw.mesh.material.uniforms.sceneDepthOn.value === 0,
            `${projection} oversized view did not use fixed depth`,
          );
          let leaks = 0;
          for (let y = 90; y < 210; y++)
            for (let x = 220; x < 270; x++) {
              const p = ((299 - y) * 400 + x) * 4;
              if (covered[p + 1] < covered[p] + 8) continue;
              if (fallback[p] > fallback[p + 1] + 40) leaks++;
            }
          check(leaks === 0, `${projection} oversized view bled through front part: ${leaks}`);
        } finally {
          gl.getParameter = getParameter;
        }
      };
      testOcclusion('orthographic');
      // Keep the extra part until after the perspective check below.
      other.setCamera(
        cameraState(
          new Camera({
            projection: 'perspective',
            position: [0, -100, 0],
            target: [0, 0, 0],
            up: [0, 0, 1],
            fov: 50,
          }),
        ),
      );
      testOcclusion('perspective');
      other.setInstances('plate', 'front', []);
      other.setCamera({ direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 100 });
    }
    if (name === 'sphere' || name === 'torus') {
      const wireRow = { ...plainRow, face: { ...plainRow.face, surface: 'wireframe' } };
      other.styleInstances('other', name, [wireRow]);
      const bareWire = read();
      other.styleInstances('other', name, [
        {
          ...wireRow,
          contours: surface.faces.map((f) => ({
            id: f.id,
            style: { color: '#e00000', width: silhouetteWidth, shape: 'line' },
          })),
        },
      ]);
      const outlinedWire = read();
      check(difference(bareWire, outlinedWire, 50, 350) > 10, `${name} wireframe lost its outline`);
      const middle = ((299 - 150) * 400 + 200) * 4;
      if (name === 'sphere')
        check(outlinedWire[middle] > 245, 'wireframe sphere painted a fill at its centre');
    }
    // A perspective eye gives each fragment its own direction, including on the torus.
    other.setCamera(
      cameraState(
        new Camera({
          projection: 'perspective',
          position: [0, -100, 0],
          target: [0, 0, 0],
          up: [0, 0, 1],
          fov: 50,
        }),
      ),
    );
    other.styleInstances('other', name, [plainRow]);
    const perspectivePlain = read();
    other.styleInstances('other', name, [
      {
        ...plainRow,
        contours: surface.faces.map((f) => ({
          id: f.id,
          style: { color: '#e00000', width: silhouetteWidth, shape: 'line' },
        })),
      },
    ]);
    const perspectiveStyled = read();
    check(
      difference(perspectivePlain, perspectiveStyled, 50, 350) > 10,
      `${name} has no perspective contour`,
    );
    silhouettePixels(perspectivePlain, perspectiveStyled, 'perspective');
    if (name === 'cone') {
      // A collapsed apex can carry an invalid normal; it must not paint arbitrary pixels.
      other.applyChanges({
        ...shapeChange,
        faces: surface.faces.map((f) =>
          f.id === face.id ? { ...f, normals: f.normals.map(() => 0) } : f,
        ),
      });
      other.styleInstances('other', name, [plainRow]);
      const degeneratePlain = read();
      other.styleInstances('other', name, [
        {
          ...plainRow,
          contours: [{ id: face.id, style: { color: '#e00000', width: 5, shape: 'line' } }],
        },
      ]);
      check(
        difference(degeneratePlain, read(), 50, 350) === 0,
        'zero normals draw a contour near the apex',
      );
    }
  }
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
