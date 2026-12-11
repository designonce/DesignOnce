// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The features the benchmark turns on, one at a time, over the base viewer. Each has:
// - `kind`: how it draws: `three` (Three.js classes only), `ts-dom` (TypeScript or DOM work), or
//   `glsl` (Cinema JS's own shader code);
// - `options`: viewer options it sets when the viewer is made, if any;
// - `apply(viewer, model)`: what it does once the model is shown, if anything.
// A new feature adds an entry here when it lands, so its cost is measured from the start.

/** The instances of a model, in tree order. */
function instances(model) {
  const out = [];
  const walk = (node) => {
    for (const child of node.children) {
      if (child.faceIds) out.push(child);
      else walk(child);
    }
  };
  walk(model);
  return out;
}

/** The box round every instance, as `[min, max]`. */
function bounds(model) {
  const min = [Infinity, Infinity, Infinity];
  const max = [-Infinity, -Infinity, -Infinity];
  for (const instance of instances(model)) {
    const b = instance.bounds();
    for (let k = 0; k < 3; k += 1) {
      min[k] = Math.min(min[k], b.min[k]);
      max[k] = Math.max(max[k], b.max[k]);
    }
  }
  return [min, max];
}

/** Every `step`th entry, at most `count`. */
function spread(list, count) {
  const step = Math.max(1, Math.floor(list.length / count));
  return list.filter((_, i) => i % step === 0).slice(0, count);
}

/** The section `sectionDrag` moves. */
let dragged;

export const features = {
  base: { kind: 'three', about: 'the viewer with every optional feature off' },

  faceContours: {
    kind: 'glsl',
    about: 'contours on every face through inherited model style',
    apply: (_, model) => model.style({ borderCurves: true }),
  },

  preloadKernel: {
    kind: 'ts-dom',
    about: 'default background kernel reading, measured separately from the kernel-free base',
    options: { preloadKernel: true },
  },

  hiddenOverrides: {
    kind: 'ts-dom',
    about: 'hide half the instances through their tree visibility overrides',
    apply: (_, model) => {
      instances(model).forEach((instance, index) => { instance.hidden = index % 2 === 0; });
    },
  },

  viewCube: {
    kind: 'three',
    about: 'the view cube and its tool arc',
    options: { viewCube: true },
  },

  hiddenEdges: {
    kind: 'glsl',
    about: 'edges behind surfaces, drawn faint (a second edge-shader pass)',
    apply: (viewer) => viewer.setHiddenEdges(true),
  },

  section: {
    kind: 'three',
    about: 'setSection: one plane through the middle for every model, no cap (clipping planes)',
    apply: (viewer, model) => {
      const [min, max] = bounds(model);
      viewer.setSection([1, 0, 0, (min[0] + max[0]) / 2]);
    },
  },

  sectionCap: {
    kind: 'three',
    about: 'addSection: one plane through the middle, capped, no outline (stencil passes)',
    apply: (viewer, model) => {
      const [min, max] = bounds(model);
      viewer.addSection({ plane: [1, 0, 0, (min[0] + max[0]) / 2], outline: null });
    },
  },

  sectionOutline: {
    kind: 'ts-dom',
    about: 'addSection with its default outline: the cut lines found on the CPU, drawn by the edge shader',
    apply: (viewer, model) => {
      const [min, max] = bounds(model);
      viewer.addSection({ plane: [1, 0, 0, (min[0] + max[0]) / 2] });
    },
  },

  sectionDrag: {
    kind: 'ts-dom',
    about: 'a capped, outlined section moved 20 times across the model (stepMs: each move until drawn)',
    apply: (viewer, model) => {
      const [min, max] = bounds(model);
      dragged = { section: viewer.addSection({ plane: [1, 0, 0, (min[0] + max[0]) / 2] }), min, max };
    },
    steps: 20,
    step: (_, __, i) => {
      const { section, min, max } = dragged;
      section.plane = [1, 0, 0, min[0] + ((max[0] - min[0]) * (i + 1)) / 21];
    },
  },

  sectionDragCap: {
    kind: 'three',
    about: 'as sectionDrag, with no outline: the moves cost of the cap alone',
    apply: (viewer, model) => {
      const [min, max] = bounds(model);
      dragged = {
        section: viewer.addSection({ plane: [1, 0, 0, (min[0] + max[0]) / 2], outline: null }),
        min,
        max,
      };
    },
    steps: 20,
    step: (...args) => features.sectionDrag.step(...args),
  },

  sections3: {
    kind: 'three',
    about: 'addSection: three planes, one on each axis, each capped',
    apply: (viewer, model) => {
      const [min, max] = bounds(model);
      for (let k = 0; k < 3; k += 1) {
        const plane = [0, 0, 0, 0];
        plane[k] = -1;
        plane[3] = -(min[k] + (max[k] - min[k]) * 0.6);
        viewer.addSection({ plane });
      }
    },
  },

  sectionPlane: {
    kind: 'three',
    about: 'addSection: one plane through the middle, drawn, no cap',
    apply: (viewer, model) => {
      const [min, max] = bounds(model);
      viewer.addSection({ plane: [1, 0, 0, (min[0] + max[0]) / 2], color: null, show: true });
    },
  },

  faint: {
    kind: 'three',
    about: 'half the instances at opacity 0.3',
    apply: (_, model) => {
      instances(model).forEach((instance, i) => {
        if (i % 2 === 0) instance.style({ opacity: 0.3 });
      });
    },
  },

  faceColours: {
    kind: 'glsl',
    about: '1,000 faces in their own colour (style texture)',
    apply: (_, model) => {
      const list = instances(model);
      const faces = list.flatMap((instance) => instance.faceIds.map((id) => [instance, id]));
      for (const [instance, id] of spread(faces, 1000)) instance.faces(id).style({ color: '#d0402a' });
    },
  },

  edgeHighlight: {
    kind: 'glsl',
    about: '1,000 edges in their own colour and width (edge-shader subset meshes)',
    apply: (_, model) => {
      const list = instances(model);
      const edges = list.flatMap((instance) => instance.edgeIds.map((id) => [instance, id]));
      for (const [instance, id] of spread(edges, 1000)) {
        instance.edges(id).style({ color: '#ff7300', strokeWidth: 2 });
      }
    },
  },

  overlay: {
    kind: 'three',
    about: '200 overlay lines and 200 points (Line2, Points)',
    apply: (viewer, model) => {
      const [min, max] = bounds(model);
      const at = (t) => min.map((v, k) => v + (max[k] - v) * t);
      const shapes = [];
      for (let i = 0; i < 200; i += 1) {
        const t = i / 200;
        shapes.push({ type: 'line', points: [at(t), at(1 - t)], style: { color: '#2255ee', width: 2 } });
        shapes.push({ type: 'point', position: at(t), diameter: 4, style: { color: '#ee2255' } });
      }
      viewer.setOverlay('bench', shapes);
    },
  },

  notes: {
    kind: 'ts-dom',
    about: '20 notes placed over the model (annotate)',
    apply: (viewer, model) => {
      for (const instance of spread(instances(model), 20)) {
        viewer.annotate({ point: instance.centre(), title: instance.name, content: 'A note' });
      }
    },
  },

  blendAdd: {
    kind: 'three',
    about: 'half the instances drawn with blendMode add (a material of their own)',
    apply: (_, model) => instances(model).forEach((i, n) => n % 2 === 0 && i.style({ blendMode: 'add' })),
  },

  xray: {
    kind: 'three',
    about: 'half the instances drawn with depthMode xray, through everything',
    apply: (_, model) => instances(model).forEach((i, n) => n % 2 === 0 && i.style({ depthMode: 'xray' })),
  },

  depthOverlay: {
    kind: 'three',
    about: 'half the instances drawn with depthMode overlay (the depth cleared before them)',
    apply: (_, model) => instances(model).forEach((i, n) => n % 2 === 0 && i.style({ depthMode: 'overlay' })),
  },

  sceneNormal: {
    kind: 'three',
    about: 'every instance drawn with computedMaterial scene-normal (MeshNormalMaterial)',
    apply: (_, model) => instances(model).forEach((i) => i.style({ computedMaterial: 'scene-normal' })),
  },

  doubleSided: {
    kind: 'three',
    about: 'every instance drawn with side double',
    apply: (_, model) => instances(model).forEach((i) => i.style({ side: 'double' })),
  },

  outlineSome: {
    kind: 'glsl',
    about: 'a tenth of the instances outlined (the scene drawn again as a mask, then an edge pass)',
    apply: (_, model) => instances(model).forEach((i, n) => n % 10 === 0 && i.style({ outline: '#ff7300' })),
  },

  outlineAll: {
    kind: 'glsl',
    about: 'every instance outlined in one colour (the same mask and edge pass)',
    apply: (_, model) => instances(model).forEach((i) => i.style({ outline: '#1a1a1f' })),
  },

  outlineFront: {
    kind: 'glsl',
    about: "a tenth of the instances outlined with outlineDepth 'front' (the outlined meshes drawn into the mask again)",
    apply: (_, model) =>
      instances(model).forEach(
        (i, n) => n % 10 === 0 && i.style({ outline: '#ff7300', outlineDepth: 'front' }),
      ),
  },

  thickness: {
    kind: 'three',
    about: 'every instance coloured by wall thickness (a ray into the body from each vertex, through a BVH)',
    apply: (_, model) =>
      instances(model).forEach((i) => i.style({ computedMaterial: 'thickness' })),
  },

  boxDrag: {
    kind: 'ts-dom',
    about:
      'a selection box dragged from a corner across the view in 20 moves, with its face preview (stepMs: each move until drawn). ' +
      'Under --gpu swiftshader the visible-face pass reads no ids, so no preview is drawn: use hardware or gl',
    apply: (viewer) => {
      const canvas = viewer.three.renderer.domElement;
      const rect = canvas.getBoundingClientRect();
      const at = (t) => ({
        clientX: rect.left + rect.width * (0.1 + 0.8 * t),
        clientY: rect.top + rect.height * (0.1 + 0.8 * t),
      });
      const send = (type, t, button, buttons) =>
        canvas.dispatchEvent(
          new PointerEvent(type, {
            ...at(t),
            pointerId: 1,
            pointerType: 'mouse',
            button,
            buttons,
            bubbles: true,
          }),
        );
      send('pointerdown', 0, 0, 1);
      dragged = { send };
    },
    steps: 20,
    step: (_, __, i) => dragged.send('pointermove', (i + 1) / 20, -1, 1),
  },

  explode: {
    kind: 'three',
    about: 'every instance moved from its place (instance offsets)',
    apply: (_, model) => {
      instances(model).forEach((instance, i) => instance.style({ position: [0, 0, (i % 7) * 2] }));
    },
  },
};

export { instances };
