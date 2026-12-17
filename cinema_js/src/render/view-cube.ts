// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0
import * as THREE from 'three';
import type { EdgeDisplay } from '../api/port.ts';
import {
  CUBE_HOME_ICON,
  cubeRollArrow,
  EDGE_ICONS,
  nextEdgeDisplay,
  THEME_ICONS,
} from '../ui/cube-icons.ts';
import { uiToken } from '../ui/theme.ts';
import { bindWheelHover } from '../ui/wheel-hover.ts';

export type ViewerTheme = 'light' | 'dark';

/** What the view cube needs from the viewer it is drawn in. */
export interface CubeHost extends EventTarget {
  readonly element: HTMLElement;
  readonly overlay: HTMLElement;
  readonly theme: ViewerTheme;
  setTheme(theme: ViewerTheme): void;
  readonly camera: THREE.Camera;
  readonly target: THREE.Vector3;
  flyTo(position: THREE.Vector3, target: THREE.Vector3, duration: number, up: THREE.Vector3): void;
  roll(angle: number): void;
  readonly edgeDisplay: EdgeDisplay;
  setEdgeDisplay(mode: EdgeDisplay): void;
  readonly renderer: THREE.WebGLRenderer;
  readonly canvas: HTMLCanvasElement;
  readonly disposed: boolean;
  invalidate(): void;
  /** The home button's steps, when the viewer has them; otherwise it turns to `Isometric`. */
  home?(): void;
  /** What the home button's next click does, for its tooltip. */
  homeLabel?(): string;
}

type FaceView = 'Top' | 'Bottom' | 'Front' | 'Back' | 'Left' | 'Right';
type EdgeView =
  | `${'Left' | 'Right'}${'Front' | 'Back' | 'Top' | 'Bottom'}`
  | `${'Front' | 'Back'}${'Top' | 'Bottom'}`;
type CornerView = `${'Left' | 'Right'}${'Front' | 'Back'}${'Top' | 'Bottom'}`;
export type CubeView = FaceView | EdgeView | CornerView | 'Isometric';
type Region = {
  view: CubeView;
  direction: THREE.Vector3;
  mesh: THREE.Mesh<THREE.BufferGeometry, THREE.MeshBasicMaterial>;
  hit: THREE.Mesh;
  button: SVGGElement;
  polygon: SVGPolygonElement;
  outline: THREE.Vector3[];
  kind: 'face' | 'edge' | 'corner';
};

const SIZE = 128;
const EDGE_PIXELS = 58;
const HALF_VIEW = SIZE / EDGE_PIXELS;
const PLATE_HALF = 0.8;
const PLATE_RADIUS = 0.38;
const CORNER_START = PLATE_HALF - PLATE_RADIUS;
const faces: {
  name: FaceView;
  normal: [number, number, number];
  right: [number, number, number];
  up: [number, number, number];
}[] = [
  { name: 'Right', normal: [1, 0, 0], right: [0, 1, 0], up: [0, 0, 1] },
  { name: 'Left', normal: [-1, 0, 0], right: [0, -1, 0], up: [0, 0, 1] },
  { name: 'Back', normal: [0, 1, 0], right: [-1, 0, 0], up: [0, 0, 1] },
  { name: 'Front', normal: [0, -1, 0], right: [1, 0, 0], up: [0, 0, 1] },
  { name: 'Top', normal: [0, 0, 1], right: [1, 0, 0], up: [0, 1, 0] },
  { name: 'Bottom', normal: [0, 0, -1], right: [1, 0, 0], up: [0, -1, 0] },
];

function roundedPlate(half: number, radius: number): THREE.Shape {
  const shape = new THREE.Shape();
  const a = half - radius;
  shape.moveTo(-a, -half);
  shape.lineTo(a, -half);
  shape.absarc(a, -a, radius, -Math.PI / 2, 0, false);
  shape.lineTo(half, a);
  shape.absarc(a, a, radius, 0, Math.PI / 2, false);
  shape.lineTo(-a, half);
  shape.absarc(-a, a, radius, Math.PI / 2, Math.PI, false);
  shape.lineTo(-half, -a);
  shape.absarc(-a, -a, radius, Math.PI, Math.PI * 1.5, false);
  return shape;
}

/** Mesh view cube rendered into the viewer's canvas, sharing its frame scheduler and WebGL context. */
export class ViewCube {
  readonly element = document.createElement('div');
  private drawing = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  private scene = new THREE.Scene();
  private camera = new THREE.OrthographicCamera(
    -HALF_VIEW,
    HALF_VIEW,
    HALF_VIEW,
    -HALF_VIEW,
    0.1,
    20,
  );
  private regions: Region[] = [];
  private textures: THREE.Texture[] = [];
  private axes: { direction: THREE.Vector3; line: THREE.Line; label: THREE.Sprite }[] = [];
  private themeButton = document.createElement('button');
  private edgesButton = document.createElement('button');
  private measurementButton?: HTMLButtonElement;
  private referenceButton?: HTMLButtonElement;
  private sectionButton?: HTMLButtonElement;
  private sectionTool = document.createElementNS('http://www.w3.org/2000/svg', 'path');
  private toolbar = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  private hiddenEdgesTool = document.createElementNS('http://www.w3.org/2000/svg', 'path');
  private measurementTool = document.createElementNS('http://www.w3.org/2000/svg', 'path');
  private referenceTool = document.createElementNS('http://www.w3.org/2000/svg', 'path');
  private ray = new THREE.Raycaster();
  private hovered?: Region;
  private focused?: Region;
  private pointer?: THREE.Vector2;
  private pressed?: { id: number; point: THREE.Vector2; region: Region };
  private abort = new AbortController();
  private renderListener = () => this.render();
  private disposeListener = () => this.dispose();
  private backings: THREE.Mesh<THREE.BufferGeometry, THREE.MeshBasicMaterial>[] = [];
  private plateColour = '';
  private hoverColour = '';
  private labelColour = '';
  private hoverLabelColour = '';
  private faceLabels = new Map<
    CubeView,
    THREE.Mesh<THREE.BufferGeometry, THREE.MeshBasicMaterial>
  >();

  readonly viewer: CubeHost;

  constructor(viewer: CubeHost) {
    this.viewer = viewer;
    this.element.className = 'golf-view-cube';
    this.element.style.cssText = `position:absolute;right:8px;top:8px;width:208px;height:208px;pointer-events:none;touch-action:none`;
    this.drawing.setAttribute('viewBox', `0 0 ${SIZE} ${SIZE}`);
    this.drawing.setAttribute('aria-label', 'View cube');
    this.drawing.style.cssText = `position:absolute;left:40px;top:40px;display:block;width:${SIZE}px;height:${SIZE}px;overflow:hidden;pointer-events:auto`;
    const plate = roundedPlate(PLATE_HALF, PLATE_RADIUS);
    const plateGeometry = new THREE.ShapeGeometry(plate, 8);
    const backingGeometry = new THREE.ShapeGeometry(roundedPlate(0.95, 0.27), 8);
    for (const face of faces) {
      const normal = new THREE.Vector3(...face.normal),
        right = new THREE.Vector3(...face.right),
        up = new THREE.Vector3(...face.up);
      const rotation = new THREE.Quaternion().setFromRotationMatrix(
        new THREE.Matrix4().makeBasis(right, up, normal),
      );
      const mesh = this.mesh(plateGeometry, '#ffffff');
      mesh.position.copy(normal).multiplyScalar(1.01);
      mesh.quaternion.copy(rotation);
      this.region(
        face.name,
        normal,
        mesh,
        mesh,
        plate.getPoints(8).map((p) => new THREE.Vector3(p.x, p.y, 0)),
        'face',
      );
      const back = this.mesh(backingGeometry, '#c6d6e2', 0.5452);
      this.backings.push(back);
      back.position.copy(normal);
      back.quaternion.setFromRotationMatrix(
        new THREE.Matrix4().makeBasis(right.clone().negate(), up, normal.clone().negate()),
      );
      const label = this.mesh(new THREE.PlaneGeometry(1.6, 0.64), '#ffffff');
      label.material.map = this.textTexture(face.name, '#ffffff', 256, 88);
      this.faceLabels.set(face.name, label);
      label.material.transparent = true;
      label.material.depthWrite = false;
      label.position.copy(normal).multiplyScalar(1.015);
      label.quaternion.copy(rotation);
    }
    for (const x of [-1, 0, 1])
      for (const y of [-1, 0, 1])
        for (const z of [-1, 0, 1]) {
          const nonzero = [x, y, z].filter(Boolean).length;
          if (nonzero < 2) continue;
          const name =
            `${x < 0 ? 'Left' : x > 0 ? 'Right' : ''}${y < 0 ? 'Front' : y > 0 ? 'Back' : ''}${z < 0 ? 'Bottom' : z > 0 ? 'Top' : ''}` as CubeView;
          const normal = new THREE.Vector3(x, y, z).normalize();
          if (nonzero === 2) {
            const halfWidth = (1.01 - PLATE_HALF) / Math.SQRT2;
            const mesh = this.mesh(
              new THREE.PlaneGeometry(2 * halfWidth, 2 * CORNER_START),
              '#ffffff',
              0,
            );
            const long = new THREE.Vector3(1 - Math.abs(x), 1 - Math.abs(y), 1 - Math.abs(z));
            const short = new THREE.Vector3().crossVectors(long, normal);
            mesh.quaternion.setFromRotationMatrix(
              new THREE.Matrix4().makeBasis(short, long, normal),
            );
            mesh.position.copy(normal).multiplyScalar((1.01 + PLATE_HALF) / Math.SQRT2 + 0.01);
            const outline = [
              [-halfWidth, -CORNER_START],
              [halfWidth, -CORNER_START],
              [halfWidth, CORNER_START],
              [-halfWidth, CORNER_START],
            ].map(([u, v]) => new THREE.Vector3(u, v, 0));
            this.region(name, normal, mesh, mesh, outline, 'edge');
          } else {
            const scribe = new THREE.Vector3(
              CORNER_START + PLATE_RADIUS / Math.SQRT2,
              CORNER_START + PLATE_RADIUS / Math.SQRT2,
              1.01,
            );
            const diagonal = new THREE.Vector3(1, 1, 1).normalize();
            const distance = scribe.dot(diagonal),
              radius = scribe.clone().addScaledVector(diagonal, -distance).length();
            const mesh = this.mesh(new THREE.CircleGeometry(radius * 0.8, 32), '#ffffff');
            mesh.position.copy(normal).multiplyScalar(distance);
            mesh.quaternion.setFromUnitVectors(new THREE.Vector3(0, 0, 1), normal);
            const hit = this.mesh(new THREE.CircleGeometry(radius * 1.5, 32), '#ffffff', 0);
            hit.position.copy(mesh.position);
            hit.quaternion.copy(mesh.quaternion);
            const outline = Array.from(
              { length: 32 },
              (_, i) =>
                new THREE.Vector3(
                  Math.cos((i * Math.PI) / 16) * radius * 1.5,
                  Math.sin((i * Math.PI) / 16) * radius * 1.5,
                  0,
                ),
            );
            this.region(name, normal, mesh, hit, outline, 'corner');
          }
        }
    const origin = new THREE.Vector3(-1, -1, -1);
    for (const [name, color, direction] of [
      ['X', '#d62e2e', [1, 0, 0]],
      ['Y', '#2fa82f', [0, 1, 0]],
      ['Z', '#2121d6', [0, 0, 1]],
    ] as const) {
      const axis = new THREE.Vector3(...direction);
      const line = new THREE.Line(
        new THREE.BufferGeometry().setFromPoints([origin, origin.clone().addScaledVector(axis, 2)]),
        new THREE.LineBasicMaterial({
          color,
          transparent: true,
          opacity: 0.65,
          depthTest: false,
          depthWrite: false,
          toneMapped: false,
        }),
      );
      line.renderOrder = 2;
      this.scene.add(line);
      const label = new THREE.Sprite(
        new THREE.SpriteMaterial({
          map: this.textTexture(name, '#ffffff', 64, 64),
          transparent: true,
          depthTest: false,
          depthWrite: false,
          toneMapped: false,
        }),
      );
      label.position.copy(origin).addScaledVector(axis, 2.28);
      label.scale.setScalar(0.48);
      label.renderOrder = 2;
      this.scene.add(label);
      this.axes.push({ direction: axis, line, label });
    }
    const home = document.createElement('button');
    home.type = 'button';
    home.className = 'golf-ui-button golf-cube-action golf-cube-home';
    home.innerHTML = CUBE_HOME_ICON;
    home.setAttribute('aria-label', 'Isometric view');
    home.title = 'Isometric view';
    // The tooltip names what the next click does.
    const label = () => {
      const text = this.viewer.homeLabel?.() ?? 'Isometric view';
      home.title = text;
      home.setAttribute('aria-label', text);
    };
    home.addEventListener(
      'click',
      () => {
        if (this.viewer.home) {
          this.viewer.home();
        } else {
          this.setView('Isometric');
        }
        label();
      },
      { signal: this.abort.signal },
    );
    for (const type of ['pointerenter', 'focus']) {
      home.addEventListener(type, label, { signal: this.abort.signal });
    }
    const roll = (clockwise: boolean) => {
      const button = document.createElement('button');
      button.type = 'button';
      button.className = `golf-ui-button golf-cube-action golf-cube-roll golf-cube-roll-${clockwise ? 'right' : 'left'}`;
      button.title = `Roll ${clockwise ? 'clockwise' : 'counterclockwise'} 45°`;
      button.setAttribute('aria-label', button.title);
      button.innerHTML = cubeRollArrow(clockwise);
      button.addEventListener('click', () => viewer.roll(((clockwise ? 1 : -1) * Math.PI) / 4), {
        signal: this.abort.signal,
      });
      return button;
    };
    this.themeButton.type = 'button';
    this.themeButton.className = 'golf-ui-button golf-cube-tool';
    this.themeButton.dataset.control = 'theme';
    this.themeButton.addEventListener(
      'click',
      () => {
        viewer.setTheme(viewer.theme === 'dark' ? 'light' : 'dark');
      },
      { signal: this.abort.signal },
    );
    this.edgesButton.type = 'button';
    this.edgesButton.className = 'golf-ui-button golf-cube-tool';
    this.edgesButton.dataset.control = 'hidden-edges';
    this.edgesButton.setAttribute('aria-label', 'Visible edges');
    this.edgesButton.title = 'Visible edges';
    this.edgesButton.innerHTML = EDGE_ICONS.visible;
    this.edgesButton.addEventListener(
      'click',
      () => viewer.setEdgeDisplay(nextEdgeDisplay(viewer.edgeDisplay)),
      { signal: this.abort.signal },
    );
    this.toolbar.classList.add('golf-cube-toolbar');
    this.toolbar.setAttribute('viewBox', '0 0 208 208');
    this.toolbar.setAttribute('aria-hidden', 'true');
    const polar = (radius: number, angle: number) => [
      104 + radius * Math.cos((angle * Math.PI) / 180),
      104 + radius * Math.sin((angle * Math.PI) / 180),
    ];
    ['theme', 'hidden-edges', 'measurement', 'references', 'section'].forEach((tool, i) => {
      const high = 180 - i * 28,
        low = high - 28,
        a = polar(98, low),
        b = polar(98, high),
        c = polar(70, high),
        d = polar(70, low);
      const path =
        tool === 'hidden-edges'
          ? this.hiddenEdgesTool
          : tool === 'measurement'
            ? this.measurementTool
            : tool === 'references'
              ? this.referenceTool
              : tool === 'section'
                ? this.sectionTool
                : document.createElementNS('http://www.w3.org/2000/svg', 'path');
      path.dataset.tool = tool;
      path.setAttribute('d', `M${a} A98 98 0 0 1 ${b} L${c} A70 70 0 0 0 ${d} Z`);
      if (i < 2)
        bindWheelHover(i === 0 ? this.themeButton : this.edgesButton, path, this.abort.signal);
      path.addEventListener(
        'click',
        () =>
          [
            this.themeButton,
            this.edgesButton,
            this.measurementButton,
            this.referenceButton,
            this.sectionButton,
          ][i]?.click(),
        { signal: this.abort.signal },
      );
      this.toolbar.append(path);
    });
    this.placeTool(this.themeButton, 0);
    this.placeTool(this.edgesButton, 1);
    this.measurementTool.style.display = 'none';
    this.referenceTool.style.display = 'none';
    this.element.append(
      this.drawing,
      this.toolbar,
      home,
      roll(false),
      roll(true),
      this.themeButton,
      this.edgesButton,
    );
    viewer.overlay.append(this.element);
    this.setTheme(viewer.theme);
    void viewer.element.ownerDocument.fonts.ready.then(() => {
      if (this.abort.signal.aborted) return;
      for (const [name, label] of this.faceLabels) {
        const texture = label.material.map as THREE.CanvasTexture,
          canvas = texture.image as HTMLCanvasElement,
          context = canvas.getContext('2d');
        if (!context) throw new Error('View cube labels require a 2D canvas context');
        context.clearRect(0, 0, canvas.width, canvas.height);
        context.fillStyle = '#fff';
        context.font = `500 ${Math.floor(canvas.height * 0.7)}px ${uiToken(viewer.element, 'font-display')}`;
        context.textAlign = 'center';
        context.textBaseline = 'middle';
        context.fillText(name, canvas.width / 2, canvas.height / 2, canvas.width * 0.95);
        texture.needsUpdate = true;
      }
      viewer.invalidate();
    });
    this.drawing.addEventListener(
      'pointermove',
      (event) => {
        this.pointer = new THREE.Vector2(event.clientX, event.clientY);
        this.highlight(this.pick(event.clientX, event.clientY));
        if (this.pressed && this.pressed.point.distanceTo(this.pointer) > 5)
          this.pressed = undefined;
      },
      { signal: this.abort.signal },
    );
    this.drawing.addEventListener(
      'pointerleave',
      () => {
        this.pointer = undefined;
        this.highlight(undefined);
      },
      { signal: this.abort.signal },
    );
    this.drawing.addEventListener(
      'pointerdown',
      (event) => {
        if (event.button !== 0) return;
        const region = this.pick(event.clientX, event.clientY);
        if (region) {
          event.preventDefault();
          this.pressed = {
            id: event.pointerId,
            point: new THREE.Vector2(event.clientX, event.clientY),
            region,
          };
          this.drawing.setPointerCapture(event.pointerId);
        }
      },
      { signal: this.abort.signal },
    );
    this.drawing.addEventListener(
      'pointerup',
      (event) => {
        const pressed = this.pressed;
        this.pressed = undefined;
        if (this.drawing.hasPointerCapture(event.pointerId))
          this.drawing.releasePointerCapture(event.pointerId);
        if (
          pressed?.id === event.pointerId &&
          pressed.point.distanceTo(new THREE.Vector2(event.clientX, event.clientY)) <= 5 &&
          pressed.region === this.pick(event.clientX, event.clientY)
        )
          this.setView(pressed.region.view);
      },
      { signal: this.abort.signal },
    );
    for (const type of ['pointercancel', 'lostpointercapture'])
      this.drawing.addEventListener(
        type,
        () => {
          this.pressed = undefined;
        },
        { signal: this.abort.signal },
      );
    // The widget owns its inputs; embedding pages must not interpret them as model picks.
    for (const type of ['pointerdown', 'pointerup', 'click', 'dblclick', 'wheel'])
      this.element.addEventListener(type, (event) => event.stopPropagation(), {
        signal: this.abort.signal,
      });
    viewer.addEventListener('render', this.renderListener);
    viewer.addEventListener('dispose', this.disposeListener);
    viewer.invalidate();
  }

  /** The cube's colours for a dark or light viewer; `viewer.setTheme` calls it. */
  setTheme(theme: ViewerTheme): void {
    if (theme !== this.viewer.theme) {
      this.viewer.setTheme(theme);
      return;
    }
    this.plateColour = uiToken(
      this.viewer.element,
      theme === 'light' ? 'surface' : 'surface-raised',
    );
    this.hoverColour = uiToken(this.viewer.element, 'primary');
    this.labelColour = uiToken(this.viewer.element, 'text');
    this.hoverLabelColour = uiToken(this.viewer.element, 'on-primary');
    this.axes.forEach((axis, i) => {
      const color = (
        theme === 'dark' ? ['#ff7373', '#72d88a', '#accbff'] : ['#b82727', '#197b36', '#3434c6']
      )[i];
      (axis.line.material as THREE.LineBasicMaterial).color.set(color);
      (axis.label.material as THREE.SpriteMaterial).color.set(color);
    });
    this.refreshTools();
    for (const back of this.backings) {
      back.material.color.set(uiToken(this.viewer.element, 'border-control'));
      back.material.opacity = 0.9;
    }
    this.viewer.invalidate();
  }
  private placeTool(button: HTMLButtonElement, index: number): void {
    const angle = ((166 - index * 28) * Math.PI) / 180;
    button.style.left = `${104 + 84 * Math.cos(angle) - 13}px`;
    button.style.top = `${104 + 84 * Math.sin(angle) - 13}px`;
  }
  mountMeasurement(button: HTMLButtonElement): void {
    this.measurementButton = button;
    bindWheelHover(button, this.measurementTool, this.abort.signal);
    button.classList.add('golf-cube-tool');
    this.placeTool(button, 2);
    this.element.append(button);
    this.measurementTool.style.display = '';
  }
  mountReferences(button: HTMLButtonElement): void {
    this.referenceButton = button;
    bindWheelHover(button, this.referenceTool, this.abort.signal);
    button.classList.add('golf-cube-tool');
    this.placeTool(button, 3);
    this.element.append(button);
    this.referenceTool.style.display = '';
  }
  mountSection(button: HTMLButtonElement): void {
    this.sectionButton = button;
    bindWheelHover(button, this.sectionTool, this.abort.signal);
    button.classList.add('golf-cube-tool');
    this.placeTool(button, 4);
    this.element.append(button);
  }
  private refreshTools(): void {
    this.sectionTool.dataset.active = this.sectionButton?.getAttribute('aria-pressed') ?? 'false';
    this.sectionTool.style.display =
      this.sectionButton?.parentElement === this.element ? '' : 'none';
    const mode = this.viewer.theme;
    if (this.themeButton.dataset.mode !== mode) {
      this.themeButton.dataset.mode = mode;
      this.themeButton.setAttribute('aria-label', 'Dark mode');
      this.themeButton.setAttribute('aria-pressed', String(mode === 'dark'));
      this.themeButton.title = `Switch to ${mode === 'dark' ? 'light' : 'dark'} mode`;
      this.themeButton.innerHTML = THEME_ICONS[mode];
    }
    const edges = this.viewer.edgeDisplay;
    if (this.edgesButton.dataset.mode !== edges) {
      this.edgesButton.dataset.mode = edges;
      const label =
        edges === 'wireframe' ? 'Wireframe' : edges === 'hidden' ? 'Hidden edges' : 'Visible edges';
      this.edgesButton.setAttribute('aria-label', label);
      this.edgesButton.title = label;
      this.edgesButton.innerHTML = EDGE_ICONS[edges];
    }
    this.edgesButton.setAttribute('aria-pressed', String(edges !== 'visible'));
    this.hiddenEdgesTool.dataset.active = String(edges !== 'visible');
    this.measurementTool.dataset.active =
      this.measurementButton?.getAttribute('aria-pressed') ?? 'false';
    this.measurementTool.style.display =
      this.measurementButton?.parentElement === this.element ? '' : 'none';
    this.referenceTool.dataset.active =
      this.referenceButton?.getAttribute('aria-pressed') ?? 'false';
    this.referenceTool.style.display =
      this.referenceButton?.parentElement === this.element ? '' : 'none';
  }
  private title(view: string): string {
    return view.replace(/([a-z])([A-Z])/g, '$1 $2');
  }

  private mesh(
    geometry: THREE.BufferGeometry,
    color: string,
    opacity = 1,
  ): THREE.Mesh<THREE.BufferGeometry, THREE.MeshBasicMaterial> {
    const mesh = new THREE.Mesh(
      geometry,
      new THREE.MeshBasicMaterial({
        color,
        opacity,
        transparent: opacity < 1,
        depthWrite: opacity === 1,
        toneMapped: false,
      }),
    );
    this.scene.add(mesh);
    return mesh;
  }

  private textTexture(
    text: string,
    color: string,
    width: number,
    height: number,
  ): THREE.CanvasTexture {
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext('2d');
    if (!context) throw new Error('View cube labels require a 2D canvas context');
    context.fillStyle = color;
    context.font = `500 ${Math.floor(height * 0.7)}px ${uiToken(this.viewer.element, 'font-display')}`;
    context.textAlign = 'center';
    context.textBaseline = 'middle';
    context.fillText(text, width / 2, height / 2, width * 0.95);
    const texture = new THREE.CanvasTexture(canvas);
    texture.colorSpace = THREE.SRGBColorSpace;
    texture.anisotropy = Math.min(4, this.viewer.renderer.capabilities.getMaxAnisotropy());
    this.textures.push(texture);
    return texture;
  }

  private region(
    view: CubeView,
    direction: THREE.Vector3,
    mesh: Region['mesh'],
    hit: THREE.Mesh,
    outline: THREE.Vector3[],
    kind: Region['kind'],
  ): void {
    const button = document.createElementNS('http://www.w3.org/2000/svg', 'g');
    button.setAttribute('role', 'button');
    button.setAttribute('tabindex', '0');
    button.setAttribute('aria-label', `${this.title(view)} view`);
    button.dataset.view = view;
    button.dataset.kind = kind;
    button.style.outline = 'none';
    const polygon = document.createElementNS('http://www.w3.org/2000/svg', 'polygon');
    polygon.setAttribute('fill', 'transparent');
    button.append(polygon);
    const title = document.createElementNS('http://www.w3.org/2000/svg', 'title');
    title.textContent = `${this.title(view)} view`;
    button.append(title);
    const region = { view, direction, mesh, hit, button, polygon, outline, kind };
    this.regions.push(region);
    this.drawing.append(button);
    button.addEventListener(
      'keydown',
      (event) => {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          this.setView(view);
        }
      },
      { signal: this.abort.signal },
    );
    button.addEventListener(
      'focus',
      () => {
        this.focused = region;
        this.viewer.invalidate();
      },
      { signal: this.abort.signal },
    );
    button.addEventListener(
      'blur',
      () => {
        this.focused = undefined;
        this.viewer.invalidate();
      },
      { signal: this.abort.signal },
    );
  }

  setView(view: CubeView, duration = 500): void {
    if (this.viewer.disposed || this.abort.signal.aborted) return;
    const direction =
      view === 'Isometric'
        ? new THREE.Vector3(1, -1, 1).normalize()
        : this.regions.find((region) => region.view === view)?.direction;
    if (!direction) throw new Error(`Missing view cube region: ${view}`);
    const distance = Math.max(this.viewer.camera.position.distanceTo(this.viewer.target), 0.01);
    const up =
      view === 'Top'
        ? new THREE.Vector3(0, 1, 0)
        : view === 'Bottom'
          ? new THREE.Vector3(0, -1, 0)
          : new THREE.Vector3(0, 0, 1);
    this.viewer.flyTo(
      this.viewer.target.clone().addScaledVector(direction, distance),
      this.viewer.target,
      duration,
      up,
    );
  }

  private pick(clientX: number, clientY: number): Region | undefined {
    const rect = this.drawing.getBoundingClientRect();
    this.ray.setFromCamera(
      new THREE.Vector2(
        ((clientX - rect.left) / rect.width) * 2 - 1,
        1 - ((clientY - rect.top) / rect.height) * 2,
      ),
      this.camera,
    );
    const hit = this.ray.intersectObjects(
      this.regions.map((region) => region.hit),
      false,
    )[0];
    return hit ? this.regions.find((region) => region.hit === hit.object) : undefined;
  }

  private highlight(region?: Region): void {
    if (this.hovered === region) return;
    this.hovered = region;
    this.drawing.style.cursor = region ? 'pointer' : '';
    this.viewer.invalidate();
  }

  get bounds(): DOMRect {
    this.layout();
    return this.element.getBoundingClientRect();
  }
  private layout(): void {
    this.element.style.transformOrigin = 'top right';
    this.element.style.transform = this.viewer.element.clientWidth < 500 ? 'scale(.72)' : '';
  }
  private render(): void {
    this.layout();
    if (this.abort.signal.aborted) return;
    this.refreshTools();
    this.camera.quaternion.copy(this.viewer.camera.getWorldQuaternion(new THREE.Quaternion()));
    this.camera.position.set(0, 0, 6).applyQuaternion(this.camera.quaternion);
    this.camera.updateMatrixWorld();
    this.scene.updateMatrixWorld(true);
    if (this.pointer) this.highlight(this.pick(this.pointer.x, this.pointer.y));
    const inverse = this.camera.quaternion.clone().invert();
    for (const region of this.regions) {
      const active = region === (this.hovered ?? this.focused);
      region.mesh.material.color.set(active ? this.hoverColour : this.plateColour);
      this.faceLabels
        .get(region.view)
        ?.material.color.set(active ? this.hoverLabelColour : this.labelColour);
      region.mesh.material.opacity = region.kind === 'edge' ? (active ? 0.85 : 0) : 1;
      const normal = region.direction.clone().applyQuaternion(inverse);
      region.button.style.display = normal.z > 1e-4 ? '' : 'none';
      region.button.setAttribute('aria-hidden', String(normal.z <= 1e-4));
      const points = region.outline.map((p) =>
        p.clone().applyMatrix4(region.hit.matrixWorld).project(this.camera),
      );
      region.polygon.setAttribute(
        'points',
        points.map((p) => `${((p.x + 1) * SIZE) / 2},${((1 - p.y) * SIZE) / 2}`).join(' '),
      );
    }
    for (const axis of this.axes) {
      const facing = Math.abs(axis.direction.clone().applyQuaternion(inverse).z);
      const alpha = THREE.MathUtils.clamp((1 - facing) / 0.005, 0, 1);
      (axis.line.material as THREE.LineBasicMaterial).opacity =
        alpha * (this.viewer.theme === 'dark' ? 0.95 : 0.8);
      (axis.label.material as THREE.SpriteMaterial).opacity = alpha;
    }
    const renderer = this.viewer.renderer,
      canvas = this.viewer.canvas.getBoundingClientRect(),
      rect = this.drawing.getBoundingClientRect();
    const size = renderer.getSize(new THREE.Vector2());
    const x = ((rect.left - canvas.left) * size.x) / canvas.width,
      y = ((canvas.bottom - rect.bottom) * size.y) / canvas.height;
    const width = (rect.width * size.x) / canvas.width,
      height = (rect.height * size.y) / canvas.height;
    const viewport = renderer.getViewport(new THREE.Vector4()),
      scissor = renderer.getScissor(new THREE.Vector4());
    const scissorTest = renderer.getScissorTest(),
      autoClear = renderer.autoClear,
      autoReset = renderer.info.autoReset;
    try {
      renderer.autoClear = false;
      renderer.info.autoReset = false;
      renderer.setViewport(x, y, width, height);
      renderer.setScissor(x, y, width, height);
      renderer.setScissorTest(true);
      renderer.clearDepth();
      renderer.render(this.scene, this.camera);
    } finally {
      renderer.setViewport(viewport);
      renderer.setScissor(scissor);
      renderer.setScissorTest(scissorTest);
      renderer.autoClear = autoClear;
      renderer.info.autoReset = autoReset;
    }
  }

  dispose(): void {
    if (this.abort.signal.aborted) return;
    this.abort.abort();
    if (this.measurementButton?.parentElement === this.element && !this.viewer.disposed) {
      this.measurementButton.classList.remove('golf-cube-tool');
      this.measurementButton.style.removeProperty('left');
      this.measurementButton.style.removeProperty('top');
      this.viewer.overlay.append(this.measurementButton);
    }
    if (this.referenceButton?.parentElement === this.element && !this.viewer.disposed) {
      this.referenceButton.classList.remove('golf-cube-tool');
      this.referenceButton.style.removeProperty('left');
      this.referenceButton.style.removeProperty('top');
      this.viewer.overlay.append(this.referenceButton);
    }
    this.element.remove();
    this.viewer.removeEventListener('render', this.renderListener);
    this.viewer.removeEventListener('dispose', this.disposeListener);
    const geometries = new Set<THREE.BufferGeometry>(),
      materials = new Set<THREE.Material>();
    this.scene.traverse((object) => {
      if (
        object instanceof THREE.Mesh ||
        object instanceof THREE.Line ||
        object instanceof THREE.Sprite
      ) {
        if (!(object instanceof THREE.Sprite)) geometries.add(object.geometry);
        for (const material of Array.isArray(object.material) ? object.material : [object.material])
          materials.add(material);
      }
    });
    for (const geometry of geometries) {
      geometry.dispose();
    }
    for (const material of materials) {
      material.dispose();
    }
    for (const texture of this.textures) {
      texture.dispose();
    }
    this.scene.clear();
    this.viewer.invalidate();
  }
}
