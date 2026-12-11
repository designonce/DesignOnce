// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Outlines round instances (the `outline` style, Cinema's `outline`). The scene is drawn as usual;
// then a mask of it is drawn into a target of its own, the same size: each body's surface in the
// colour of its outline, or in no colour when it has none, with the same section planes, sides,
// depth, stencil and faces as in the picture, so the mask shows what the picture shows. A section's
// stencil meshes and caps are drawn as in the picture, the caps in no colour; edge lines, overlays
// and drawn planes are left out, as they hide nothing. Last, a pass over the picture draws each
// outline's colour on the pixels within a few pixels of a pixel of its colour in the mask, outside
// it. An outline is thus round what shows of an instance, where it is cut, and where something in
// front covers it. An instance with `outlineDepth: 'front'` is drawn into the mask a second time,
// alone and with no depth test, so its outline goes round its whole cut shape, over everything.

import {
  type BufferGeometry,
  type Camera,
  Color,
  type Material,
  Mesh,
  NoBlending,
  NormalBlending,
  type Object3D,
  OrthographicCamera,
  PlaneGeometry,
  ShaderMaterial,
  type Scene as ThreeScene,
  Vector2,
  Vector4,
  type WebGLRenderer,
  WebGLRenderTarget,
} from 'three';
import {
  STYLE_FACE_TEST,
  STYLE_FRAGMENT_PARS,
  STYLE_VERTEX,
  STYLE_VERTEX_PARS,
  type StyleFaces,
  stylePassDefine,
} from './style-texture.ts';

/** The meshes to outline, by colour (`#rrggbb`). */
export type OutlineGroups = Map<string, Object3D[]>;

/**
 * The outlines to draw: the meshes by colour, and every body's surface meshes, which are drawn into
 * the mask (in no colour when they have no outline).
 */
export type OutlineDraw = {
  groups: OutlineGroups;
  surfaces: ReadonlySet<Object3D>;
  /** The outlined meshes whose whole outline is drawn, over everything (`outlineDepth: 'front'`). */
  front: ReadonlySet<Object3D>;
  /** Meshes drawn into the mask as they are, as the marker that clears the depth for overlays. */
  keep: ReadonlySet<Object3D>;
};

/** How far an outline reaches from what it goes round, in CSS pixels. */
const WIDTH = 2;

/** The section meshes drawn into the mask with their stencil: they hide what is behind them. */
const SECTION_SOLIDS = new Set(['section stencil', 'section cap']);

const MASK_VERTEX = `
#include <common>
#include <clipping_planes_pars_vertex>
#ifdef STYLE_PASS
${STYLE_VERTEX_PARS}
#endif
void main() {
  #include <begin_vertex>
#ifdef STYLE_PASS
${STYLE_VERTEX}
#endif
  #include <project_vertex>
  #include <clipping_planes_vertex>
}`;

const MASK_FRAGMENT = `
uniform vec4 maskColor;
#include <clipping_planes_pars_fragment>
#ifdef STYLE_PASS
${STYLE_FRAGMENT_PARS}
#endif
void main() {
  #include <clipping_planes_fragment>
#ifdef STYLE_PASS
${STYLE_FACE_TEST}
#endif
  gl_FragColor = maskColor;
}`;

const EDGE_VERTEX = `
varying vec2 vUv;
void main() {
  vUv = uv;
  gl_Position = vec4(position.xy, 0.0, 1.0);
}`;

/** For a pixel outside every outlined region: the colour of the nearest such region in reach. */
const EDGE_FRAGMENT = `
uniform sampler2D mask;
uniform vec2 texel;
uniform float reach;
varying vec2 vUv;
void main() {
  if (texture2D(mask, vUv).a > 0.5) discard;
  float best = reach * reach + 1.0;
  vec3 color = vec3(0.0);
  float strength = 1.0;
  for (int y = -4; y <= 4; y++) {
    for (int x = -4; x <= 4; x++) {
      float d = float(x * x + y * y);
      if (d >= best || d > reach * reach) continue;
      vec4 m = texture2D(mask, vUv + vec2(float(x), float(y)) * texel);
      if (m.a > 0.5 && d <= reach * reach * m.a * m.a) {
        best = d;
        color = m.rgb;
        strength = m.a;
      }
    }
  }
  if (best > reach * reach) discard;
  // The outer pixel softened a little, against jagged steps.
  float edge = clamp(reach + 0.5 - sqrt(best), 0.0, 1.0);
  gl_FragColor = vec4(color, edge * strength);
}`;

/** A mask material: one for each mesh, kept, so its program is made once. */
/**
 * A mask material. For a material with a style texture (`faces`), it draws the same faces: not the
 * hidden ones, nor the sides a face does not draw, nor the faces of the material's other pass.
 */
function newMask(faces: StyleFaces | undefined): ShaderMaterial {
  const mask = new ShaderMaterial({
    vertexShader: MASK_VERTEX,
    fragmentShader: MASK_FRAGMENT,
    uniforms: {
      maskColor: { value: new Vector4() },
      ...(faces ? { styleMap: faces.styleMap } : {}),
    },
    defines: faces ? { STYLE_PASS: stylePassDefine(faces.pass) } : {},
    clipping: true,
    blending: NoBlending,
  });
  mask.userData.faces = faces;
  return mask;
}

function facesOf(material: Material): StyleFaces | undefined {
  return material.userData.styleFaces as StyleFaces | undefined;
}

/** Makes mask material `m` stand in for `like`: its planes, side, depth and stencil, in `color`. */
function standIn(m: ShaderMaterial, like: Material, color: Vector4): void {
  m.uniforms.maskColor.value.copy(color);
  m.visible = like.visible;
  m.clippingPlanes = like.clippingPlanes;
  m.clipIntersection = like.clipIntersection;
  m.side = like.side;
  m.depthTest = like.depthTest;
  m.depthWrite = like.depthWrite;
  m.depthFunc = like.depthFunc;
  m.colorWrite = like.colorWrite;
  m.stencilWrite = like.stencilWrite;
  m.stencilRef = like.stencilRef;
  m.stencilFunc = like.stencilFunc;
  m.stencilFuncMask = like.stencilFuncMask;
  m.stencilWriteMask = like.stencilWriteMask;
  m.stencilFail = like.stencilFail;
  m.stencilZFail = like.stencilZFail;
  m.stencilZPass = like.stencilZPass;
  m.polygonOffset = like.polygonOffset;
  m.polygonOffsetFactor = like.polygonOffsetFactor;
  m.polygonOffsetUnits = like.polygonOffsetUnits;
}

const NONE = new Vector4(0, 0, 0, 0);

export class Outlines {
  private readonly renderer: WebGLRenderer;
  private readonly three: ThreeScene;
  /** The canvas's mask, kept from frame to frame while its size stays. */
  private mask: WebGLRenderTarget | null = null;
  /** Each mesh's mask materials, one for each of its materials; freed when the mesh is not drawn. */
  private readonly masks = new Map<Mesh, ShaderMaterial[]>();
  private readonly edges = new ShaderMaterial({
    vertexShader: EDGE_VERTEX,
    fragmentShader: EDGE_FRAGMENT,
    uniforms: {
      mask: { value: null },
      texel: { value: new Vector2() },
      reach: { value: WIDTH },
    },
    depthTest: false,
    depthWrite: false,
    transparent: true,
    blending: NormalBlending,
  });
  private readonly quad = new Mesh<BufferGeometry, ShaderMaterial>(
    new PlaneGeometry(2, 2),
    this.edges,
  );
  private readonly quadCamera = new OrthographicCamera(-1, 1, 1, -1, 0, 1);

  constructor(renderer: WebGLRenderer, three: ThreeScene) {
    this.renderer = renderer;
    this.three = three;
    this.quad.frustumCulled = false;
  }

  /** Draws the scene with outlines to the canvas, `width` × `height` device pixels. */
  drawToScreen(camera: Camera, draw: OutlineDraw, width: number, height: number): void {
    if (this.mask?.width !== width || this.mask.height !== height) {
      this.mask?.dispose();
      this.mask = makeMask(width, height);
    }
    this.draw(camera, draw, null, this.mask, this.renderer.getPixelRatio());
  }

  /** Draws the scene with outlines into `target`, `width` × `height`, which can then be read. */
  drawToTarget(
    camera: Camera,
    draw: OutlineDraw,
    target: WebGLRenderTarget,
    width: number,
    height: number,
    ratio: number,
  ): void {
    const mask = makeMask(width, height);
    try {
      this.draw(camera, draw, target, mask, ratio);
    } finally {
      mask.dispose();
    }
  }

  /** Frees the canvas's mask: when no instance has an outline any more. */
  release(): void {
    this.mask?.dispose();
    this.mask = null;
    for (const list of this.masks.values()) for (const m of list) m.dispose();
    this.masks.clear();
  }

  dispose(): void {
    this.release();
    this.edges.dispose();
    this.quad.geometry.dispose();
  }

  private draw(
    camera: Camera,
    draw: OutlineDraw,
    to: WebGLRenderTarget | null,
    mask: WebGLRenderTarget,
    ratio: number,
  ): void {
    const renderer = this.renderer;
    const three = this.three;
    renderer.setRenderTarget(to);
    renderer.clear();
    renderer.render(three, camera);
    this.drawMask(camera, draw, mask);
    this.edges.uniforms.mask.value = mask.texture;
    this.edges.uniforms.texel.value.set(1 / mask.width, 1 / mask.height);
    this.edges.uniforms.reach.value = Math.min(4, WIDTH * ratio);
    const autoClear = renderer.autoClear;
    renderer.autoClear = false;
    renderer.setRenderTarget(to);
    renderer.render(this.quad, this.quadCamera);
    renderer.autoClear = autoClear;
  }

  /** Draws the mask: the scene with each mesh in its outline's colour, or none, as said above. */
  private drawMask(camera: Camera, draw: OutlineDraw, mask: WebGLRenderTarget): void {
    const renderer = this.renderer;
    const three = this.three;
    const colorOf = new Map<Object3D, Vector4>();
    for (const [key, objects] of draw.groups) {
      const tree = key.startsWith('tree:');
      const c = new Color(tree ? key.slice(5) : key);
      for (const o of objects) colorOf.set(o, new Vector4(c.r, c.g, c.b, tree ? 0.7 : 1));
    }
    const swapped: Array<{ mesh: Mesh; material: Material | Material[] }> = [];
    const hidden: Object3D[] = [];
    const swap = (mesh: Mesh, color: Vector4) => {
      const own = Array.isArray(mesh.material) ? mesh.material : [mesh.material];
      let masks = this.masks.get(mesh);
      if (
        !masks ||
        masks.length !== own.length ||
        masks.some((m, i) => m.userData.faces !== facesOf(own[i]))
      ) {
        for (const m of masks ?? []) m.dispose();
        masks = own.map((m) => newMask(facesOf(m)));
        this.masks.set(mesh, masks);
      }
      own.forEach((m, i) => {
        standIn(masks[i], m, color);
      });
      swapped.push({ mesh, material: mesh.material });
      mesh.material = Array.isArray(mesh.material) ? masks : masks[0];
    };
    three.traverseVisible((object) => {
      const o = object as Object3D & {
        isMesh?: boolean;
        isLine?: boolean;
        isPoints?: boolean;
        isSprite?: boolean;
      };
      if (!(o.isMesh || o.isLine || o.isPoints || o.isSprite)) return;
      if (draw.keep.has(o)) return;
      if (draw.surfaces.has(o)) swap(o as Mesh, colorOf.get(o) ?? NONE);
      else if (o.isMesh && SECTION_SOLIDS.has(o.name)) swap(o as Mesh, NONE);
      else hidden.push(o);
    });
    for (const o of hidden) o.visible = false;
    const background = three.background;
    const clear = renderer.getClearColor(new Color());
    const alpha = renderer.getClearAlpha();
    try {
      three.background = null;
      renderer.setClearColor(0x000000, 0);
      renderer.setRenderTarget(mask);
      renderer.clear();
      renderer.render(three, camera);
      if (draw.front.size > 0) this.drawFront(camera, draw.front, swapped);
    } finally {
      three.background = background;
      renderer.setClearColor(clear, alpha);
      for (const o of hidden) o.visible = true;
      for (const { mesh, material } of swapped) mesh.material = material;
      // A mesh not drawn this time, as a section's stencil mesh made again, gives up its materials.
      const drawn = new Set(swapped.map((s) => s.mesh));
      for (const [mesh, list] of this.masks) {
        if (drawn.has(mesh)) continue;
        for (const m of list) m.dispose();
        this.masks.delete(mesh);
      }
    }
  }

  /**
   * Draws the meshes with a front outline into the mask again, alone and with no depth test, so
   * their whole shape is in it, over what covers them: their outline is then drawn whole.
   */
  private drawFront(
    camera: Camera,
    front: ReadonlySet<Object3D>,
    swapped: ReadonlyArray<{ mesh: Mesh }>,
  ): void {
    const renderer = this.renderer;
    const others = swapped.filter(({ mesh }) => !front.has(mesh) && mesh.visible);
    const masks = [...front].flatMap((o) => this.masks.get(o as Mesh) ?? []);
    for (const { mesh } of others) mesh.visible = false;
    for (const m of masks) m.depthTest = false;
    const autoClear = renderer.autoClear;
    try {
      renderer.autoClear = false;
      renderer.render(this.three, camera);
    } finally {
      renderer.autoClear = autoClear;
      for (const { mesh } of others) mesh.visible = true;
    }
  }
}

function makeMask(width: number, height: number): WebGLRenderTarget {
  return new WebGLRenderTarget(width, height, { depthBuffer: true, stencilBuffer: true });
}
