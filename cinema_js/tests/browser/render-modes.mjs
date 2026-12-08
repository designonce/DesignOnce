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
  const gl = scene.renderer.getContext();
  const w = gl.drawingBufferWidth;
  const h = gl.drawingBufferHeight;
  const raw = new Uint8Array(w * h * 4);
  gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, raw);
  const px = (x, y) => {
    const i = ((h - 1 - y) * w + x) * 4;
    return [raw[i], raw[i + 1], raw[i + 2]];
  };
  return { scene, px };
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
  check(
    normals[2] > 200 && Math.abs(normals[0] - 128) < 40 && Math.abs(normals[1] - 128) < 40,
    `a face towards the camera is (0.5, 0.5, 1) in scene-normal colours: ${normals}`,
  );

  const depth = draw([row('#2040e0', { computedMaterial: 'depth-map' }), row('#e02020')]);
  check(
    Math.abs(depth[0] - depth[1]) < 3 && Math.abs(depth[1] - depth[2]) < 3,
    `a depth map is grey: ${depth}`,
  );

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
    const shown = [218, 220, 222, 224, 226, 228, 230, 232, 234].map((x) => read(x, 150));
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
  const thick = (range) =>
    draw([
      row('#808080', {
        computedMaterial: 'thickness',
        thickness: range,
        thicknessColors: ['#ff0000', '#0000ff'],
      }),
      row('#808080'),
    ]);
  const thin = thick({ min: 20, max: 40 });
  check(red(thin), `20 mm at the bottom of the range is the first colour: ${thin}`);
  const full = thick({ min: 0, max: 20 });
  check(blue(full), `20 mm at the top of the range is the last colour: ${full}`);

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
    .id();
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
      .id();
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

  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
