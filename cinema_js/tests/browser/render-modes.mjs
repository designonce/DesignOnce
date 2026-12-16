// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Blend modes, depth modes, sides and computed looks in a browser. The camera looks along +y with
// z up, 120 mm high on a 400×300 canvas, the origin at pixel (200, 150). Two copies of a 10 × 20
// × 30 mm box, one instanced mesh: copy 0 at y = 0, copy 1 behind it at y = 40, so the front copy
// hides the back one where the camera looks, at pixel (200, 150).

import { capture, loadGolf, meshByFace, Scene, sampleEdges } from '/dist/internals.js';

const W = 400;
const H = 300;
const check = (ok, what) => {
  if (!ok) throw new Error(what);
};

const golf = await loadGolf();
const box = golf.Part.cuboid(10, 20, 30);
const mesh = meshByFace(box, 0.12, 15);
const changes = {
  model: 'm',
  body: 'box',
  whole: true,
  faces: mesh.faces,
  removedFaces: [],
  edges: sampleEdges(box, 0.12),
  removedEdges: [],
  bounds: mesh.bounds,
  closed: mesh.closed,
  warnings: mesh.warnings,
};
const at = (y) => [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, y, 0, 1];
const PLAIN = { blendMode: 'normal', depthMode: 'normal', side: 'front', computedMaterial: 'none' };

/** A row of styles for one copy. */
const row = (color, render = {}) => ({
  face: { color, opacity: 1, visible: true, surface: 'shaded' },
  faces: [],
  edge: { strokeWidth: 1, visible: false, showThrough: false },
  offset: { position: [0, 0, 0], rotation: [0, 0, 0] },
  duration: 0,
  render: { ...PLAIN, ...render },
});

const draw = (rows, background = '#ffffff') => drawn(rows, background).px(200, 150);

/** The scene drawn with these rows, and its pixels. */
const drawn = (rows, background = '#ffffff', animationTime) => {
  const canvas = document.createElement('canvas');
  canvas.style.cssText = `width:${W}px;height:${H}px;display:block`;
  document.body.append(canvas);
  const scene = new Scene(canvas, background, animationTime);
  scene.resize(W, H);
  scene.setCamera({ direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 120 });
  scene.applyChanges(changes);
  scene.setInstances('m', 'box', [at(0), at(40)]);
  scene.styleInstances('m', 'box', rows);
  scene.draw();
  return { scene, px: readScene(scene) };
};

/** Read the current frame once, then sample it in canvas coordinates. */
const readScene = (scene) => {
  const gl = scene.renderer.getContext();
  const w = gl.drawingBufferWidth;
  const h = gl.drawingBufferHeight;
  const raw = new Uint8Array(w * h * 4);
  gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, raw);
  const px = (x, y) => {
    const i = ((h - 1 - y) * w + x) * 4;
    return [raw[i], raw[i + 1], raw[i + 2]];
  };
  return px;
};

/** Lit colours: the strongest channel by a margin. */
const red = ([r, g, b]) => r > g + 60 && r > b + 60;
const blue = ([r, g, b]) => b > r + 50 && b > g + 40;

try {
  check(window.devicePixelRatio === 1, `device pixel ratio ${window.devicePixelRatio}`);
  const plain = draw([row('#2040e0'), row('#e02020')]);
  check(blue(plain), `the front copy hides the back one: ${plain}`);

  const xray = draw([row('#2040e0'), row('#e02020', { depthMode: 'xray' })]);
  check(red(xray), `an x-ray copy draws through the front one: ${xray}`);

  const overlay = draw([row('#2040e0'), row('#e02020', { depthMode: 'overlay' })]);
  check(red(overlay), `an overlay copy draws over the front one: ${overlay}`);

  // The front copy, light blue, blended over the red copy behind it: multiplied, darker than
  // screened, and showing the red.
  const multiplied = draw([row('#8080ff', { blendMode: 'multiply' }), row('#e02020')]);
  const screened = draw([row('#8080ff', { blendMode: 'screen' }), row('#e02020')]);
  const sum = (c) => c[0] + c[1] + c[2];
  check(
    sum(multiplied) < sum(screened),
    `multiply is darker than screen: ${multiplied} ${screened}`,
  );
  check(multiplied[0] > multiplied[1], `multiply shows the red behind: ${multiplied}`);

  const normals = draw([row('#2040e0', { computedMaterial: 'scene-normal' }), row('#e02020')]);
  // The front face points in world -Y, regardless of which way the camera faces.
  check(
    normals[1] < 30 && Math.abs(normals[0] - 128) < 5 && Math.abs(normals[2] - 128) < 5,
    `world -Y normal: ${normals}`,
  );
  const turned = drawn([row('#2040e0', { computedMaterial: 'scene-normal' }), row('#e02020')]);
  turned.scene.setCamera({
    direction: [0.2, 1, 0.1],
    up: [0, 0, 1],
    target: [0, 0, 0],
    height: 120,
  });
  turned.scene.draw();
  const glNormal = turned.scene.renderer.getContext();
  const rotatedNormal = new Uint8Array(4);
  glNormal.readPixels(
    200,
    glNormal.drawingBufferHeight - 151,
    1,
    1,
    glNormal.RGBA,
    glNormal.UNSIGNED_BYTE,
    rotatedNormal,
  );
  check(
    normals.every((v, i) => Math.abs(v - rotatedNormal[i]) <= 3),
    `orbit changes world normal ${normals} -> ${[...rotatedNormal]}`,
  );

  turned.scene.setCamera({
    direction: [0, 1, 0],
    up: [1, 0, 0],
    target: [0, 0, 0],
    height: 120,
    projection: 'perspective',
    distance: 130,
  });
  turned.scene.draw();
  glNormal.readPixels(
    200,
    glNormal.drawingBufferHeight - 151,
    1,
    1,
    glNormal.RGBA,
    glNormal.UNSIGNED_BYTE,
    rotatedNormal,
  );
  check(
    normals.every((v, i) => Math.abs(v - rotatedNormal[i]) <= 3),
    `roll and projection change world normal ${normals} -> ${[...rotatedNormal]}`,
  );
  turned.scene.setCamera({ direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 120 });
  const angle = Math.PI / 4;
  const placedNormal = [
    Math.cos(angle),
    Math.sin(angle),
    0,
    0,
    -Math.sin(angle),
    Math.cos(angle),
    0,
    0,
    0,
    0,
    1,
    0,
    0,
    0,
    0,
    1,
  ];
  turned.scene.setInstances('m', 'box', [placedNormal]);
  turned.scene.draw();
  glNormal.readPixels(
    200,
    glNormal.drawingBufferHeight - 151,
    1,
    1,
    glNormal.RGBA,
    glNormal.UNSIGNED_BYTE,
    rotatedNormal,
  );
  check(
    Math.abs(rotatedNormal[0] - normals[0]) > 60 && rotatedNormal[1] > normals[1] + 20,
    `rotated instance normal did not change: ${normals} -> ${[...rotatedNormal]}`,
  );

  const depth = draw([row('#2040e0', { computedMaterial: 'depth-map' }), row('#e02020')]);
  check(Math.max(...depth) - Math.min(...depth) > 40, `depth map has a colour gradient: ${depth}`);
  const sample = (scene, x = 200, y = 150) => {
    scene.draw();
    const gl = scene.renderer.getContext();
    const p = new Uint8Array(4);
    gl.readPixels(x, gl.drawingBufferHeight - y - 1, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, p);
    return [...p.slice(0, 3)];
  };
  const depthView = drawn([
    row('#ffffff', { computedMaterial: 'depth-map' }),
    row('#ffffff', { computedMaterial: 'depth-map' }),
  ]);
  const backRight = at(40);
  backRight[12] = 30;
  depthView.scene.setInstances('m', 'box', [at(0), backRight]);
  for (const projection of ['orthographic', 'perspective']) {
    depthView.scene.setCamera({
      direction: [0, 1, 0],
      up: [0, 0, 1],
      target: [0, 0, 0],
      height: 120,
      projection,
      distance: 130,
    });
    const near = sample(depthView.scene, 200);
    const far = sample(depthView.scene, 275);
    check(
      near.some((v, i) => Math.abs(v - far[i]) > 60),
      `${projection} depth map has no colour spread: ${near} ${far}`,
    );
  }

  // Only back faces: the front copy's inner far wall is drawn where its front face was.
  const back = draw([row('#2040e0', { side: 'back' }), row('#e02020')], '#ffffff');
  check(blue(back), `the inside of the front copy is drawn: ${back}`);

  // Outlines, on the front copy only (a mesh of its own): just outside its left side, x = -5 mm,
  // pixel 187.5, beside the face.
  const outside = (px) => [183, 184, 185, 186].map((x) => px(x, 150));
  const green = ([r, g, b]) => g > r + 60 && g > b + 60;
  const plainEdge = outside(drawn([row('#2040e0'), row('#e02020')]).px);
  check(!plainEdge.some(green), `no outline when none is set: ${JSON.stringify(plainEdge)}`);
  const lined = drawn([row('#2040e0', { outline: '#10c020' }), row('#e02020')]);
  check(
    outside(lined.px).some(green),
    `a green outline beside the copy: ${JSON.stringify(outside(lined.px))}`,
  );
  check(blue(lined.px(200, 150)), `the copy itself is drawn as before: ${lined.px(200, 150)}`);
  const dark = outside(drawn([row('#2040e0', { outline: '#000000' }), row('#e02020')]).px);
  check(
    dark.some(([r, g, b]) => r + g + b < 200),
    `a black outline darkens the white round it: ${JSON.stringify(dark)}`,
  );
  // An outline only where it shows: the back copy, moved 6 mm right (x 1 to 11 mm), is outlined. Its
  // left side, x = 1 mm (pixel 202.5), is behind the front copy and gets no line, nor a dark one;
  // its right side, x = 11 mm (pixel 227.5), shows and is outlined. The front copy's edges are
  // drawn, and do not hide the line.
  const half = drawn([row('#2040e0'), row('#e02020', { outline: '#10c020' })]);
  half.scene.setInstances('m', 'box', [at(0), [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 6, 40, 0, 1]]);
  half.scene.styleInstances('m', 'box', [
    { ...row('#2040e0'), edge: { strokeWidth: 1, visible: true, showThrough: false } },
    row('#e02020', { outline: '#10c020' }),
  ]);
  for (const view of [
    { direction: [0, 1, 0], up: [0, 0, 1] },
    { direction: [0.05, 1, 0.03], up: [0, 0, 1] },
    { direction: [-0.04, 1, -0.05], up: [0, 0, 1] },
  ]) {
    half.scene.setCamera({ ...view, target: [0, 0, 0], height: 120 });
    half.scene.draw();
    const g = half.scene.renderer.getContext();
    const read = (x, y) => {
      const out = new Uint8Array(4);
      g.readPixels(x, g.drawingBufferHeight - 1 - y, 1, 1, g.RGBA, g.UNSIGNED_BYTE, out);
      return [...out.slice(0, 3)];
    };
    const hidden = [200, 201, 202, 203, 204, 205].flatMap((x) =>
      [130, 150, 170].map((y) => read(x, y)),
    );
    check(
      hidden.every(blue),
      `no line where the back copy is hidden, ${JSON.stringify(view)}: ${JSON.stringify(hidden)}`,
    );
    const shown = Array.from({ length: 22 }, (_, x) => read(214 + x, 150));
    check(
      shown.some(green),
      `a line where it shows, ${JSON.stringify(view)}: ${JSON.stringify(shown)}`,
    );
  }

  // With outlineDepth 'front' the hidden side is outlined too, over the front copy: just left of
  // pixel 202.5.
  half.scene.setCamera({ direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 120 });
  half.scene.styleInstances('m', 'box', [
    row('#2040e0'),
    row('#e02020', { outline: '#10c020', outlineDepth: 'front' }),
  ]);
  half.scene.draw();
  {
    const g = half.scene.renderer.getContext();
    const out = [198, 199, 200, 201, 202].map((x) => {
      const p = new Uint8Array(4);
      g.readPixels(x, g.drawingBufferHeight - 1 - 150, 1, 1, g.RGBA, g.UNSIGNED_BYTE, p);
      return [...p.slice(0, 3)];
    });
    check(
      out.some(green),
      `a front outline shows where the copy is hidden: ${JSON.stringify(out)}`,
    );
  }

  const png = await capture(lined.scene, { width: W, height: H });
  const bitmap = await createImageBitmap(png);
  const context = new OffscreenCanvas(W, H).getContext('2d');
  context.drawImage(bitmap, 0, 0);
  const shot = [183, 184, 185, 186].map((x) => [...context.getImageData(x, 150, 1, 1).data]);
  check(shot.some(green), `the capture has the outline: ${JSON.stringify(shot)}`);
  lined.scene.styleInstances('m', 'box', [row('#2040e0'), row('#e02020')]);
  lined.scene.draw();
  const gl = lined.scene.renderer.getContext();
  const after = new Uint8Array(4);
  gl.readPixels(185, gl.drawingBufferHeight - 1 - 150, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, after);
  check(
    !green([after[0], after[1], after[2]]),
    `the outline goes when it is taken off: ${[...after]}`,
  );

  // Thickness: the face towards the camera is the box's 20 mm across, so a range from 20 mm draws
  // it in the first colour and one to 20 mm in the last.
  const thick = (range) => {
    const view = drawn([
      row('#808080', {
        computedMaterial: 'thickness',
        thickness: range,
        thicknessColors: ['#ff0000', '#0000ff'],
      }),
      row('#808080'),
    ]);
    view.scene.setInstances('m', 'box', [at(0)]);
    const color = sample(view.scene);
    view.scene.dispose();
    return color;
  };
  const thin = thick({ min: 20, max: 40 });
  check(red(thin), `20 mm at the bottom of the range is the first colour: ${thin}`);
  const full = thick({ min: 0, max: 20 });
  check(blue(full), `20 mm at the top of the range is the last colour: ${full}`);
  // A ray stops at the first box's back face, even with another box behind it.
  const sumStyle = row('#808080', {
    computedMaterial: 'thickness',
    thickness: { min: 0, max: 60 },
    thicknessColors: ['#ff0000', '#0000ff'],
  });
  const summed = drawn([sumStyle, sumStyle]);
  for (const projection of ['orthographic', 'perspective']) {
    summed.scene.setCamera({
      direction: [0, 1, 0],
      up: [0, 0, 1],
      target: [0, 0, 0],
      height: 120,
      distance: 130,
      projection,
    });
    summed.scene.setInstances('m', 'box', [at(0)]);
    summed.scene.styleInstances('m', 'box', [sumStyle]);
    const one = sample(summed.scene);
    summed.scene.setInstances('m', 'box', [at(0), at(40)]);
    summed.scene.styleInstances('m', 'box', [sumStyle, sumStyle]);
    const two = sample(summed.scene);
    check(
      two.every((v, i) => Math.abs(v - one[i]) < 8),
      `${projection} back copy changed the first volume's thickness: ${one} ${two}`,
    );
    // The back box is a separate body, not another instance of the first body.
    summed.scene.setInstances('m', 'box', [at(0)]);
    summed.scene.styleInstances('m', 'box', [sumStyle]);
    summed.scene.applyChanges({ ...changes, body: 'backBox' });
    summed.scene.setInstances('m', 'backBox', [at(40)]);
    summed.scene.styleInstances('m', 'backBox', [sumStyle]);
    const otherBody = sample(summed.scene);
    check(
      otherBody.every((v, i) => Math.abs(v - one[i]) < 8),
      `${projection} separate back box changed the front thickness: ${one} ${otherBody}`,
    );
    summed.scene.styleInstances('m', 'backBox', [row('#ff0000')]);
    const opaque = sample(summed.scene);
    check(
      opaque.every((v, i) => Math.abs(v - one[i]) < 8),
      `${projection} red box shows through opaque thickness: ${one} ${opaque}`,
    );
    const translucentStyle = { ...sumStyle, face: { ...sumStyle.face, opacity: 0.2 } };
    summed.scene.styleInstances('m', 'box', [translucentStyle]);
    const stillOpaque = sample(summed.scene);
    check(
      stillOpaque.every((v, i) => Math.abs(v - one[i]) < 8),
      `${projection} face opacity made thickness see-through: ${one} ${stillOpaque}`,
    );
    summed.scene.styleInstances('m', 'box', [sumStyle]);
    summed.scene.removeBody('m', 'backBox');

    // The inner solid's nearer back face must not shorten the outer solid's first volume.
    const outerStyle = row('#808080', {
      computedMaterial: 'thickness',
      thickness: { min: 0, max: 20 },
      thicknessColors: ['#ff0000', '#0000ff'],
    });
    summed.scene.setInstances('m', 'box', [at(0)]);
    summed.scene.styleInstances('m', 'box', [outerStyle]);
    const outer = sample(summed.scene);
    summed.scene.applyChanges({ ...changes, body: 'inner' });
    const inner = at(0);
    inner[0] = inner[5] = inner[10] = 0.5;
    summed.scene.setInstances('m', 'inner', [inner]);
    const nested = sample(summed.scene);
    check(
      nested.every((v, i) => Math.abs(v - outer[i]) < 8),
      `${projection} nested solid supplied the outer exit: ${outer} ${nested}`,
    );
    summed.scene.removeBody('m', 'inner');

    // The automatic scale must cover a 60 mm deep copy, not clamp at 20 mm.
    const deep = at(0);
    deep[5] = 3;
    deep[12] = 30;
    summed.scene.setInstances('m', 'box', [at(0), deep]);
    const autoStyle = row('#808080', {
      computedMaterial: 'thickness',
      thicknessColors: ['#ff0000', '#0000ff'],
    });
    summed.scene.styleInstances('m', 'box', [autoStyle, autoStyle]);
    const shallowColor = sample(summed.scene);
    const reused = summed.scene.thicknessMaterials.get(
      summed.scene.bodies.get('m\u0000box').object,
    );
    summed.scene.draw();
    check(
      reused === summed.scene.thicknessMaterials.get(summed.scene.bodies.get('m\u0000box').object),
      'consecutive thickness draws must reuse both depth materials',
    );
    const deepColor = sample(summed.scene, 275);
    check(
      deepColor[2] > deepColor[0] + 50 &&
        deepColor[2] > deepColor[1] + 25 &&
        shallowColor[0] > shallowColor[2],
      `${projection} 60 mm must reach the automatic top colour: ${shallowColor} ${deepColor}`,
    );
    summed.scene.setInstances('m', 'box', [at(0)]);
    summed.scene.styleInstances('m', 'box', [autoStyle]);
    const newTop = sample(summed.scene);
    check(
      newTop[2] > newTop[0] + 50 && newTop[2] > newTop[1] + 25,
      `${projection} 20 mm must become the new top: ${newTop}`,
    );
    const beforeCapture = summed.scene.thicknessMaterials.get(
      summed.scene.bodies.get('m\u0000box').object,
    );
    const captured = await capture(summed.scene, { width: 320, height: 240 });
    const bitmap = await createImageBitmap(captured);
    check(bitmap.width === 320 && bitmap.height === 240, 'capture at another size');
    const image = document.createElement('canvas');
    image.width = 320;
    image.height = 240;
    const context = image.getContext('2d');
    context.drawImage(bitmap, 0, 0);
    const captureColor = context.getImageData(160, 120, 1, 1).data;
    check(
      captureColor[2] > captureColor[0] + 50 && captureColor[2] > captureColor[1] + 25,
      `${projection} 20 mm must reach top colour in resized capture: ${[...captureColor]}`,
    );
    bitmap.close();
    check(
      beforeCapture ===
        summed.scene.thicknessMaterials.get(summed.scene.bodies.get('m\u0000box').object),
      'drawInto must reuse depth materials after target resize',
    );
  }
  summed.scene.setCamera({ direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 120 });
  summed.scene.setInstances('m', 'box', [at(0)]);
  summed.scene.styleInstances('m', 'box', [sumStyle]);
  const bareEdge = [186, 187, 188, 189].map((x) => sample(summed.scene, x, 150));
  summed.scene.styleInstances('m', 'box', [
    { ...sumStyle, edge: { strokeWidth: 2, visible: true, showThrough: false } },
  ]);
  const cadEdge = [186, 187, 188, 189].map((x) => sample(summed.scene, x, 150));
  check(
    cadEdge.some((c, i) => c.some((v, channel) => v < bareEdge[i][channel] - 35)),
    `CAD edges do not draw over thickness: ${JSON.stringify(bareEdge)} ${JSON.stringify(cadEdge)}`,
  );
  summed.scene.styleInstances('m', 'box', [row('#808080')]);
  summed.scene.draw();
  check(summed.scene.thicknessMaterials.size === 0, 'switching looks releases depth materials');
  summed.scene.dispose();
  const ray = drawn([
    row('#808080', {
      computedMaterial: 'thickness',
      thickness: { min: 20, max: 21 },
      thicknessColors: ['#ff0000', '#0000ff'],
    }),
    row('#808080'),
  ]);
  ray.scene.setInstances('m', 'box', [at(0)]);
  for (const projection of ['orthographic', 'perspective']) {
    const camera = { up: [0, 0, 1], target: [0, 0, 0], height: 120, distance: 130, projection };
    ray.scene.setCamera({ ...camera, direction: [0, 1, 0] });
    const faceOn = sample(ray.scene);
    ray.scene.setCamera({ ...camera, direction: [0.18, 1, 0] });
    const oblique = sample(ray.scene);
    check(
      oblique[2] > faceOn[2] + 45 && oblique[0] < faceOn[0] - 20,
      `${projection} oblique box thickness does not exceed face-on: ${faceOn} ${oblique}`,
    );
    ray.scene.setCamera({ ...camera, direction: [1, 0, 0] });
    const acrossX = sample(ray.scene);
    check(
      acrossX[0] > oblique[0] + 30,
      `${projection} turning the camera should measure 10 mm across x: ${oblique} ${acrossX}`,
    );
  }
  // A clipped closed box has a cap at y=0: the remaining length is 10, not 20 mm.
  ray.scene.styleInstances('m', 'box', [
    row('#808080', {
      computedMaterial: 'thickness',
      thickness: { min: 0, max: 20 },
      thicknessColors: ['#ff0000', '#0000ff'],
    }),
    row('#808080'),
  ]);
  for (const projection of ['orthographic', 'perspective']) {
    ray.scene.setSections([]);
    ray.scene.setCamera({
      direction: [0, 1, 0],
      up: [0, 0, 1],
      target: [0, 0, 0],
      height: 120,
      distance: 130,
      projection,
    });
    const whole = sample(ray.scene);
    ray.scene.setSections([
      {
        plane: [0, 1, 0, 0],
        models: ['m'],
        cap: '#aaaaaa',
        keepEdges: false,
        show: false,
        outline: null,
      },
    ]);
    const cut = sample(ray.scene);
    const capMesh = ray.scene.sections.idOccluders().find((m) => m.name === 'section cap');
    const capMaterials = ray.scene.thicknessCaps.get(capMesh);
    ray.scene.draw();
    check(
      capMaterials === ray.scene.thicknessCaps.get(capMesh),
      'consecutive draws reuse section cap depth materials',
    );
    check(
      cut[0] > whole[0] + 35 && cut[2] < whole[2] - 35,
      `${projection} clipped thickness should start at the cap: ${whole} ${cut}`,
    );
    ray.scene.setSections([
      {
        plane: [0, -1, 0, 0],
        models: ['m'],
        cap: '#aaaaaa',
        keepEdges: false,
        show: false,
        outline: null,
      },
    ]);
    const exitCap = sample(ray.scene);
    check(
      exitCap[0] > whole[0] + 35 && exitCap[2] < whole[2] - 35,
      `${projection} cap must be the first exit: ${whole} ${exitCap}`,
    );
    ray.scene.setSections([]);
    check(
      ray.scene.thicknessCaps.size === 0,
      'removed section cap depth materials must be disposed',
    );
  }
  ray.scene.dispose();
  const sheet = drawn([row('#808080', { computedMaterial: 'thickness' }), row('#808080')]);
  sheet.scene.applyChanges({
    ...changes,
    faces: mesh.faces.filter(
      (f) =>
        f.id ===
        box
          .faces()
          .to_array()
          .find((f) => f.centre(box)[1] < -9)
          .debug_record_key()
          .text(),
    ),
    edges: [],
    closed: false,
  });
  sheet.scene.setInstances('m', 'box', [at(0)]);
  for (const projection of ['orthographic', 'perspective']) {
    sheet.scene.setCamera({
      direction: [0, 1, 0],
      up: [0, 0, 1],
      target: [0, 0, 0],
      height: 120,
      distance: 130,
      projection,
    });
    const noExit = sample(sheet.scene);
    check(
      noExit.every((v) => v > 60 && v < 220) && Math.abs(noExit[0] - noExit[2]) < 45,
      `${projection} open sheet without back face should be grey: ${noExit}`,
    );
    sheet.scene.applyChanges({ ...changes, body: 'behind' });
    sheet.scene.setInstances('m', 'behind', [at(30)]);
    const withBox = sample(sheet.scene);
    check(
      withBox.every((v, i) => Math.abs(v - noExit[i]) < 8),
      `${projection} sheet acquired another solid's exit: ${noExit} ${withBox}`,
    );
    sheet.scene.removeBody('m', 'behind');
  }
  sheet.scene.removeBody('m', 'box');
  check(
    sheet.scene.thicknessMaterials.size === 0,
    'removing the sheet releases its depth materials',
  );
  sheet.scene.dispose();
  check(
    sheet.scene.thicknessMaterials.size === 0 && sheet.scene.thicknessCaps.size === 0,
    'scene disposal releases depth materials',
  );

  // A curved surface should not have isolated grey or saturated pixels among its neighbours.
  for (const [name, part] of [
    ['sphere', golf.Part.sphere(14)],
    ['torus', golf.Part.torus(14, 5)],
  ]) {
    const curved = drawn([row('#808080', { computedMaterial: 'thickness' })]);
    const surface = meshByFace(part, 0.12, 15);
    curved.scene.applyChanges({
      ...changes,
      body: 'box',
      faces: surface.faces,
      edges: [],
      bounds: surface.bounds,
      closed: surface.closed,
    });
    curved.scene.setInstances('m', 'box', [at(0)]);
    curved.scene.styleInstances('m', 'box', [row('#808080', { computedMaterial: 'thickness' })]);
    curved.scene.draw();
    const curvedPx = readScene(curved.scene);
    let outliers = 0;
    const examples = [];
    for (let y = 90; y < 210; y++) {
      for (let x = 140; x < 260; x++) {
        const center = curvedPx(x, y);
        const neighbours = [
          curvedPx(x - 1, y - 1),
          curvedPx(x, y - 1),
          curvedPx(x + 1, y - 1),
          curvedPx(x - 1, y),
          curvedPx(x + 1, y),
          curvedPx(x - 1, y + 1),
          curvedPx(x, y + 1),
          curvedPx(x + 1, y + 1),
        ];
        // Antialiased boundary pixels naturally mix with the white background.
        if (neighbours.some((c) => c.every((v) => v > 245))) continue;
        const median = [0, 1, 2].map(
          (channel) => neighbours.map((c) => c[channel]).sort((a, b) => a - b)[4],
        );
        if (center.some((v, channel) => Math.abs(v - median[channel]) > 80)) {
          outliers++;
          if (examples.length < 8) examples.push({ x, y, center, median });
        }
      }
    }
    check(
      outliers === 0,
      `${name} thickness has ${outliers} isolated outlier pixels: ${JSON.stringify(examples)}`,
    );
    curved.scene.dispose();
  }

  // The plate's bore wall and its broad front face must not collapse to the same colour.
  const plate = golf.Part.cuboid(60, 10, 60);
  plate.cut(golf.Part.cylinder(10, 30, golf.Location.rotation(90, 0, 0)));
  const plateMesh = meshByFace(plate, 0.12, 15);
  const holeView = drawn([row('#808080', { computedMaterial: 'thickness' })]);
  holeView.scene.applyChanges({
    ...changes,
    faces: plateMesh.faces,
    edges: [],
    bounds: plateMesh.bounds,
    closed: plateMesh.closed,
  });
  holeView.scene.setInstances('m', 'box', [at(0)]);
  holeView.scene.styleInstances('m', 'box', [row('#808080', { computedMaterial: 'thickness' })]);
  holeView.scene.setCamera({
    direction: [0.5, 1, 0],
    up: [0, 0, 1],
    target: [0, 0, 0],
    height: 120,
  });
  holeView.scene.draw();
  const holePx = readScene(holeView.scene);
  const plateColor = holePx(240, 150);
  const wallColors = [];
  for (let y = 130; y <= 170; y += 2) {
    for (let x = 180; x <= 220; x += 2) wallColors.push(holePx(x, y));
  }
  check(
    wallColors.some(
      (c) => c.every((v) => v < 245) && c.some((v, i) => Math.abs(v - plateColor[i]) > 45),
    ),
    `plate and bore wall have no thickness contrast: ${plateColor}, ${JSON.stringify(wallColors.slice(0, 12))}`,
  );
  holeView.scene.dispose();

  // A through bore has no near volume along its centre; the box behind it is the first volume.
  const borePart = golf.Part.cuboid(30, 20, 30);
  borePart.cut(golf.Part.cylinder(4, 30, golf.Location.rotation(90, 0, 0)));
  const boreMesh = meshByFace(borePart, 0.12, 15);
  const boreView = drawn([row('#808080', { computedMaterial: 'thickness' })]);
  boreView.scene.applyChanges({
    ...changes,
    body: 'bored',
    faces: boreMesh.faces,
    edges: [],
    bounds: boreMesh.bounds,
    closed: boreMesh.closed,
  });
  const wideBack = at(40);
  wideBack[0] = 3;
  wideBack[5] = 2;
  boreView.scene.setInstances('m', 'box', [wideBack]);
  boreView.scene.setInstances('m', 'bored', [at(0)]);
  const boreStyle = row('#808080', {
    computedMaterial: 'thickness',
    thickness: { min: 0, max: 60 },
    thicknessColors: ['#ff0000', '#0000ff'],
  });
  boreView.scene.styleInstances('m', 'box', [boreStyle]);
  boreView.scene.styleInstances('m', 'bored', [boreStyle]);
  for (const projection of ['orthographic', 'perspective']) {
    boreView.scene.setCamera({
      direction: [0, 1, 0],
      up: [0, 0, 1],
      target: [0, 0, 0],
      height: 120,
      distance: 130,
      projection,
    });
    const hole = sample(boreView.scene, 200);
    const solid = sample(boreView.scene, 225);
    check(
      hole[2] > solid[2] + 25 && hole[0] < solid[0] - 25,
      `${projection} bore centre should measure the back box, not both: ${hole} ${solid}`,
    );
  }
  boreView.scene.dispose();

  // A transition: red to blue over 400 ms is between them half way, and blue at the end.
  let clock = 0;
  const fading = drawn([row('#ff0000'), row('#ff0000')], '#ffffff', () => clock);
  const blueRow = { ...row('#0000ff'), duration: 400 };
  fading.scene.styleInstances('m', 'box', [blueRow, blueRow]);
  const pixel = () => {
    fading.scene.draw();
    const gl = fading.scene.renderer.getContext();
    const out = new Uint8Array(4);
    gl.readPixels(200, gl.drawingBufferHeight - 1 - 150, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, out);
    return [...out.slice(0, 3)];
  };
  const startColour = pixel();
  check(red(startColour), `a transition starts from the old colour: ${startColour}`);
  // The first frame starts the transition at 0; each later frame uses the time we set.
  const nextFrame = () => new Promise((resolve) => requestAnimationFrame(resolve));
  await nextFrame();
  clock = 200;
  await nextFrame();
  const middle = pixel();
  check(middle[0] > 30 && middle[2] > 30, `half way is between red and blue: ${middle}`);
  clock = 400;
  await nextFrame();
  const end = pixel();
  check(blue(end), `it ends blue: ${end}`);

  // A see-through body with one face opaque: a box with a bore along y, the bore's face opaque, seen
  // along x through a near wall from either side. The body's faces are one draw, in the order of
  // its index buffer; the opaque faces draw first, in the opaque pass, so a near wall that comes
  // before the bore in the buffer cannot hide it.
  const bored = box.fork();
  bored.cut(golf.Part.cylinder(3, 40, golf.Location.rotation(90, 0, 0)));
  const boredMesh = meshByFace(bored, 0.12, 15);
  const bore = bored
    .faces()
    .to_array()
    .find((f) => f.kind(bored) === golf.SurfaceKind.Cylinder)
    .debug_record_key()
    .text();
  for (const x of [1, -1]) {
    const canvas = document.createElement('canvas');
    canvas.style.cssText = `width:${W}px;height:${H}px;display:block`;
    document.body.append(canvas);
    const scene = new Scene(canvas, '#ffffff');
    scene.resize(W, H);
    scene.setCamera({ direction: [x, 0, 0], up: [0, 0, 1], target: [0, 0, 0], height: 120 });
    scene.applyChanges({
      ...changes,
      body: 'bored',
      faces: boredMesh.faces,
      edges: sampleEdges(bored, 0.12),
      bounds: boredMesh.bounds,
      closed: boredMesh.closed,
    });
    scene.setInstances('m', 'bored', [at(0)]);
    const ghost = row('#2040e0');
    ghost.face.opacity = 0.3;
    ghost.faces = [{ id: bore, style: { color: '#e02020', opacity: 1 } }];
    scene.styleInstances('m', 'bored', [ghost]);
    scene.draw();
    const gl = scene.renderer.getContext();
    const out = new Uint8Array(4);
    gl.readPixels(200, gl.drawingBufferHeight - 1 - 150, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, out);
    const seen = [...out.slice(0, 3)];
    // Red through the blue wall; where the wall hides the bore, the blue wall over white.
    const [r, g, b] = seen;
    check(
      r > g + 30 && r > b + 30,
      `the opaque bore shows through the near wall, looking along ${x} x: ${seen}`,
    );
    scene.dispose();
    canvas.remove();
  }

  // Sides by face: a face can draw both sides, or its back alone, while the others draw their
  // front. The camera looks along +y, so the far face (y = 10) shows its inside.
  const faceAt = (axis, sign) =>
    box
      .faces()
      .to_array()
      .find((f) => f.centre(box)[axis] * sign > 9)
      .debug_record_key()
      .text();
  const near = faceAt(1, -1);
  const far = faceAt(1, 1);
  const top = faceAt(2, 1);
  const sides = (render, faces) => {
    const r = row('#2040e0', render);
    r.faces = Object.entries(faces).map(([id, style]) => ({ id, style }));
    const behind = row('#e02020');
    behind.face.visible = false;
    return drawn([r, behind]).px(200, 150);
  };
  const white = ([r, g, b]) => r > 200 && g > 200 && b > 200;
  const inside = sides(
    {},
    { [near]: { visible: false }, [far]: { color: '#e02020', side: 'double' } },
  );
  check(red(inside), `a double-sided far face shows its inside: ${inside}`);
  const culled = sides({}, { [near]: { visible: false }, [far]: { color: '#e02020' } });
  check(white(culled), `a front-sided far face does not show its inside: ${culled}`);
  const backOnly = sides(
    { side: 'double' },
    { [near]: { side: 'back' }, [far]: { color: '#e02020' } },
  );
  check(red(backOnly), `a back-sided near face is not drawn from outside: ${backOnly}`);
  const flipped = sides(
    {},
    {
      [near]: { visible: false },
      [far]: { color: '#e02020', opacity: 0.6 },
      [top]: { side: 'double' },
    },
  );
  check(
    white(flipped),
    `a see-through front-sided face is not drawn from behind in a two-sided body: ${flipped}`,
  );

  // The surface grid look (surfaceGrid): no shading, lines along each face, lines behind faces
  // at `dim`, and the standard surfaces again when it is turned off. Lines are 4 mm (10 px)
  // apart; the back copy is moved 2 mm across, so its lines fall between the front copy's.
  // `front` is the front copy's face style, over its blue.
  const gridColumn = (dim, front = {}) => {
    const canvas = document.createElement('canvas');
    canvas.style.cssText = `width:${W}px;height:${H}px;display:block`;
    document.body.append(canvas);
    const scene = new Scene(canvas, '#ffffff');
    scene.resize(W, H);
    scene.setCamera({ direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 120 });
    scene.applyChanges(changes);
    scene.setInstances('m', 'box', [at(0), [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 2, 40, 0, 1]]);
    const frontRow = row('#2040e0');
    scene.styleInstances('m', 'box', [
      { ...frontRow, face: { ...frontRow.face, ...front } },
      row('#e02020'),
    ]);
    scene.setBackground('#2b0f14', false);
    scene.setSurfaceGrid({
      spacing: 4,
      color: '#8ef6e2',
      dim,
      width: 1,
      highlightFill: true,
      handleStyle: 'solid',
    });
    const read = () => {
      scene.draw();
      const gl = scene.renderer.getContext();
      const w = gl.drawingBufferWidth;
      const h = gl.drawingBufferHeight;
      const raw = new Uint8Array(w * h * 4);
      gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, raw);
      return (x, y) => {
        const i = ((h - 1 - y) * w + x) * 4;
        return [raw[i], raw[i + 1], raw[i + 2]];
      };
    };
    const px = read();
    // Across the front face at z = -2 mm, between its lines at x = -4 and 0 mm (pixels 190 and
    // 200) and at z = 0 and -4 mm; the back copy's line at x = -2 mm is pixel 195.
    const between = [192, 193, 194, 195, 196, 197, 198].map((x) => px(x, 155));
    const column = Array.from({ length: 60 }, (_, k) => px(196, 120 + k));
    scene.setSurfaceGrid(null);
    const after = read()(200, 150);
    canvas.remove();
    return { between, column, after };
  };
  const ink = ([r, g, b]) => g > 120 && b > 110 && g > r + 40;
  const paper = ([r, g, b]) => r < 90 && g < 60 && b < 60;
  const lit = gridColumn(0);
  check(
    lit.column.some(ink) && lit.column.some(paper),
    `the grid look draws lines and background on a face: ${JSON.stringify(lit.column)}`,
  );
  check(!lit.column.some(blue), `the grid look does not shade: ${JSON.stringify(lit.column)}`);
  check(blue(lit.after), `turning the grid look off draws the shaded face again: ${lit.after}`);
  const through = gridColumn(1);
  const inkCount = (list) => list.filter(ink).length;
  check(
    inkCount(through.between) > inkCount(lit.between),
    `lines behind a face show at dim 1 and not at dim 0: ${JSON.stringify([through.between, lit.between])}`,
  );
  // A face's `lineColor` draws its lines; its own colour (blue here) does not.
  const redInk = ([r, g, b]) => r > 150 && g < 90 && b < 90;
  const coloured = gridColumn(0, { lineColor: '#ff2020' });
  check(
    coloured.column.some(redInk) && !coloured.column.some(ink) && !coloured.column.some(blue),
    `the grid look draws a face's lines in its lineColor: ${JSON.stringify(coloured.column)}`,
  );
  // A see-through face hides nothing: the lines of the copy behind it show at full strength even
  // at dim 0, and its own lines show faintly.
  const faded = gridColumn(0, { opacity: 0.5 });
  check(
    inkCount(faded.between) > inkCount(lit.between) && !faded.column.some(blue),
    `a see-through face in the grid look shows the lines behind it: ${JSON.stringify([faded.between, lit.between])}`,
  );
  const gone = gridColumn(0, { opacity: 0 });
  check(
    inkCount(gone.between) > inkCount(lit.between),
    `a face at opacity 0 in the grid look draws nothing over what is behind: ${JSON.stringify(gone.between)}`,
  );

  // Check both empty canvas pixels and the paper between grid lines on an opaque front face.
  const canvas = document.createElement('canvas');
  canvas.style.cssText = `width:${W}px;height:${H}px;display:block`;
  document.body.append(canvas);
  const scene = new Scene(canvas, '#2b0f14', undefined, true);
  scene.resize(W, H);
  scene.setCamera({ direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 120 });
  scene.applyChanges(changes);
  scene.setInstances('m', 'box', [at(0)]);
  scene.styleInstances('m', 'box', [row('#2040e0')]);
  scene.setSurfaceGrid({
    spacing: 4,
    color: '#8ef6e2',
    dim: 0,
    width: 1,
    highlightFill: true,
    handleStyle: 'solid',
  });
  const face = [192, 155];
  const corner = [10, 10];
  const pngPixel = async (blob, [x, y]) => {
    const bitmap = await createImageBitmap(blob);
    const layer = document.createElement('canvas');
    layer.width = W;
    layer.height = H;
    const ctx = layer.getContext('2d');
    ctx.drawImage(bitmap, 0, 0);
    const pixel = [...ctx.getImageData(x, y, 1, 1).data];
    bitmap.close();
    return pixel;
  };
  const picture = async (options, point) => pngPixel(await capture(scene, options), point);
  const opaque = await picture({}, face);
  check(paper(opaque), `the grid face uses the viewer paper: ${opaque}`);
  const liveRgba = (view, point) => {
    view.draw();
    const gl = view.renderer.getContext();
    const pixel = new Uint8Array(4);
    gl.readPixels(point[0], H - 1 - point[1], 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
    return [...pixel];
  };
  scene.setBackground('#345678', false);
  const changed = liveRgba(scene, face);
  check(
    changed[2] > opaque[2] + 40,
    `changing viewer paper updates the live grid face: ${changed}`,
  );
  const capturedColor = await picture({ background: '#a02040' }, face);
  const restoredColor = liveRgba(scene, face);
  check(
    capturedColor[0] > changed[0] + 40 && Math.abs(restoredColor[2] - changed[2]) < 8,
    `capture colour updates the picture, not the live grid face: ${[capturedColor, restoredColor]}`,
  );
  const capturedCorner = await picture({ background: '#a02040' }, corner);
  check(
    capturedCorner[0] > changed[0] + 40,
    `capture colour updates empty space: ${capturedCorner}`,
  );
  const alphaBlob = await capture(scene, { alpha: true, background: '#ff0000' });
  const alphaFace = await pngPixel(alphaBlob, face);
  const restoredAlpha = liveRgba(scene, face);
  check(
    alphaFace[3] < 40 && Math.abs(restoredAlpha[2] - changed[2]) < 8,
    `alpha capture clears face gaps but restores live paper: ${[alphaFace, restoredAlpha]}`,
  );
  const alphaBitmap = await createImageBitmap(alphaBlob);
  const lineCanvas = new OffscreenCanvas(W, H);
  const lineContext = lineCanvas.getContext('2d');
  lineContext.drawImage(alphaBitmap, 0, 0);
  const line = lineContext.getImageData(185, 140, 30, 30).data;
  alphaBitmap.close();
  const softLines = [];
  for (let i = 0; i < line.length; i += 4) {
    if (line[i + 3] > 45 && line[i + 3] < 210) softLines.push([...line.slice(i, i + 4)]);
  }
  check(
    softLines.some(([r, g, b]) => r > 100 && g > 195 && b > 175),
    `a partly covered line keeps its straight colour: ${JSON.stringify(softLines.slice(0, 12))}`,
  );
  const alphaCorner = await picture({ alpha: true }, corner);
  check(alphaCorner[3] === 0, `alpha capture clears empty space: ${alphaCorner}`);
  scene.setBackground('#345678', true);
  const clearFace = liveRgba(scene, face);
  check(clearFace[3] < 40, `changing viewer paper clears the live face gap: ${clearFace}`);
  const colorOverClear = await picture({ background: '#789abc' }, face);
  const restoredClearFace = liveRgba(scene, face);
  const restoredClearCorner = liveRgba(scene, corner);
  check(
    restoredClearFace[3] < 40 && restoredClearCorner[3] === 0 && colorOverClear[3] === 255,
    `transparent viewer and coloured capture use their own paper: ${[restoredClearFace, restoredClearCorner, colorOverClear]}`,
  );
  const drawInto = scene.drawInto;
  scene.drawInto = () => {
    throw new Error('test draw failure');
  };
  let failed = false;
  try {
    await capture(scene, { background: '#a02040' });
  } catch (error) {
    failed = String(error).includes('test draw failure');
  } finally {
    scene.drawInto = drawInto;
  }
  check(failed, 'the capture reports a draw error');
  check(liveRgba(scene, face)[3] < 40, 'a failed capture restores the live grid paper');
  scene.setSurfaceGrid(null);
  scene.setBackground('#345678', false);
  scene.draw();
  check(blue(readScene(scene)(...face)), 'turning off the grid restores shaded faces');
  const selectedRow = row('#2040e0');
  const unselectedFace = readScene(scene)(...face);
  scene.styleInstances('m', 'box', [
    { ...selectedRow, faces: mesh.faces.map(({ id }) => ({ id, style: { color: '#12cc35' } })) },
  ]);
  scene.draw();
  const selectedFace = readScene(scene)(...face);
  check(
    green(selectedFace) && selectedFace[1] > unselectedFace[1] + 40,
    `a styled face draws green rather than the previous blue: ${unselectedFace} -> ${selectedFace}`,
  );
  scene.renderer.dispose();
  canvas.remove();

  // Alpha captures also work on a canvas created without alpha, in the standard shaded look.
  const shaded = drawn([row('#2040e0'), row('#e02020')]);
  shaded.scene.setInstances('m', 'box', [at(0)]);
  const shadedOpaque = await pngPixel(await capture(shaded.scene), [200, 150]);
  const shadedAlpha = await capture(shaded.scene, { alpha: true });
  const shadedSolid = await pngPixel(shadedAlpha, [200, 150]);
  const shadedCorner = await pngPixel(shadedAlpha, corner);
  check(
    shadedSolid[3] === 255 &&
      shadedSolid.slice(0, 3).every((v, i) => Math.abs(v - shadedOpaque[i]) < 3) &&
      shadedCorner[3] === 0,
    `opaque shaded pixels keep their colour; empty space is clear: ${[shadedOpaque, shadedSolid, shadedCorner]}`,
  );
  check(white(liveRgba(shaded.scene, corner)), 'alpha capture restores the opaque live viewer');
  const translucent = row('#2040e0');
  translucent.face.opacity = 0.5;
  shaded.scene.styleInstances('m', 'box', [translucent]);
  const shadedHalf = await pngPixel(await capture(shaded.scene, { alpha: true }), [200, 150]);
  check(
    shadedHalf[3] > 50 &&
      shadedHalf[3] < 230 &&
      shadedHalf[2] > 200 &&
      shadedHalf[2] > shadedHalf[0] + 100,
    `a translucent shaded face keeps its straight colour: ${shadedOpaque} -> ${shadedHalf}`,
  );
  shaded.scene.dispose();

  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
