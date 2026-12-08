// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The transparency lab: most of a model see-through, a few faces opaque and coloured, with the
// render options (side, blend mode, depth mode) to switch. A strip of eight fixed views shows
// whether what is drawn depends on the direction it is seen from. A model can be uploaded (STEP,
// STL, OBJ or a golf transfer file); a transfer file's own display, as an agent left it, can be
// drawn in place of the lab's styles, or an agent's render request (the render tool's arguments),
// through the same `applyRender` the live page uses.
import { applyModelDisplay, applyRender, createViewer, golf } from './cinema.js';

const $ = (id) => document.getElementById(id);
const status = $('status');
const STRIP_VIEWS = [
  'front',
  'back',
  'left',
  'right',
  'top',
  'bottom',
  'front-top-right',
  'back-bottom-left',
];
const DEFAULTS = {
  scene: 'bore',
  file: '',
  fileDisplay: false,
  request: '',
  opacity: 0.25,
  ghostColor: '#a3b9c8',
  hiColor: '#e0301e',
  hiOpacity: 1,
  hiSide: '',
  side: 'front',
  blendMode: 'normal',
  depthMode: 'normal',
  edges: true,
};

const hash = new URLSearchParams(location.hash.slice(1));
const settings = { ...DEFAULTS };
for (const key of Object.keys(DEFAULTS)) {
  if (!hash.has(key)) continue;
  const v = hash.get(key);
  settings[key] =
    typeof DEFAULTS[key] === 'number'
      ? Number(v)
      : typeof DEFAULTS[key] === 'boolean'
        ? v === '1'
        : v;
}
/** Highlighted faces: instance path → set of face ids. `null` means the scene's own choice. */
let highlighted = hash.has('hi') ? parseHighlights(hash.get('hi')) : null;
/** Instance paths hidden with the parts list. */
let hidden = new Set((hash.get('hide') ?? '').split(',').filter(Boolean));
/** The sides set on single highlighted faces, by `path#id`; others take the Side setting above. */
const faceSides = new Map(
  (hash.get('sides') ?? '')
    .split(';')
    .filter(Boolean)
    .map((entry) => {
      const at = entry.lastIndexOf('=');
      return [entry.slice(0, at), entry.slice(at + 1)];
    }),
);

const viewer = createViewer($('viewer'), { kernel: 'page' });
window.viewer = viewer;
await golf.ready;
const { Part, Location, SurfaceKind } = golf;
const KINDS = Object.keys(SurfaceKind).filter((k) => Number.isNaN(Number(k)));

/** The built-in scenes: parts by name, and the faces each highlights by default. */
const SCENES = {
  bore() {
    const block = Part.cuboid(60, 40, 30);
    const bore = Part.cylinder(8, 80, Location.rotation(90, 0, 0));
    block.cut(bore);
    return { parts: { housing: block }, pick: kindPicker('Cylinder') };
  },
  cavity() {
    const block = Part.cuboid(60, 40, 30);
    const cavity = Part.cylinder(7, 24, Location.rotation(0, 90, 0));
    block.cut(cavity);
    return { parts: { housing: block }, pick: kindPicker('Cylinder') };
  },
  shaft() {
    const block = Part.cuboid(60, 40, 30);
    const bore = Part.cylinder(9, 80, Location.rotation(90, 0, 0));
    const shaft = Part.cylinder(6, 30, Location.rotation(90, 0, 0));
    block.cut(bore);
    return {
      parts: { housing: block, shaft },
      pick: (name, part) => (name === 'shaft' ? faceList(part).map((f) => f.id()) : []),
    };
  },
  blind() {
    const block = Part.cuboid(60, 40, 30);
    const holes = new golf.PartList();
    for (const x of [-18, 0, 18]) holes.push(Part.cylinder(5, 20, Location.translation(x, 0, 6)));
    block.cut_all(holes);
    return { parts: { housing: block }, pick: kindPicker('Cylinder') };
  },
};

function faceList(part) {
  return part.faces().to_array();
}
function kindPicker(kind) {
  return (_name, part) =>
    faceList(part)
      .filter((f) => f.kind(part) === SurfaceKind[kind])
      .map((f) => f.id());
}

function parseHighlights(text) {
  const out = new Map();
  for (const entry of (text ?? '').split(';').filter(Boolean)) {
    const at = entry.lastIndexOf(':');
    out.set(
      entry.slice(0, at),
      new Set(
        entry
          .slice(at + 1)
          .split(',')
          .filter(Boolean),
      ),
    );
  }
  return out;
}
function formatHighlights() {
  return [...highlighted]
    .filter(([, ids]) => ids.size > 0)
    .map(([path, ids]) => `${path}:${[...ids].join(',')}`)
    .join(';');
}

/** The model shown: its name, the viewer's Model, and its instances' paths and part names. */
let model;
let instances = [];
/** The style table as loaded, before the lab styles anything: each restyle starts from it. */
let baseline;

async function loadScene() {
  const fromFile = settings.scene === 'file';
  status.textContent = fromFile ? `loading ${settings.file}…` : `building ${settings.scene}…`;
  if (model) await viewer.removeModel(model.name);
  model = undefined;
  if (fromFile) {
    model = await viewer.load(
      localFiles.get(settings.file) ?? `/uploads/${encodeURIComponent(settings.file)}`,
    );
  } else {
    const scene = SCENES[settings.scene]();
    for (const [name, part] of Object.entries(scene.parts)) {
      model = await viewer.show(part, name, { model: 'lab' });
    }
    if (!highlighted) {
      highlighted = new Map();
      for (const [name, part] of Object.entries(scene.parts)) {
        const path = viewer
          .nodes('lab')
          .find((n) => n.kind === 'instance' && n.part === name)?.path;
        highlighted.set(path, new Set(scene.pick(name, part)));
      }
    }
  }
  highlighted ??= new Map();
  baseline = viewer.styles.snapshot();
  instances = viewer
    .nodes(model.name)
    .filter((n) => n.kind === 'instance')
    .map((n) => ({ path: n.path, part: n.part ?? n.name, name: n.name }));
  $('fileDisplay').disabled = !model.display;
  $('fileDisplayNote').textContent = fromFile
    ? model.display
      ? 'This file has a saved display.'
      : 'This file has no saved display.'
    : '';
  writeParts();
  applyStyles();
  if (!hash.has('cam') && !(settings.fileDisplay && model.display)) {
    viewer.camera.setView('front-top-right', { fit: model });
  }
}

/** The render request typed in, or null; an error in it shows under the box. */
function renderRequest() {
  const note = $('requestNote');
  if (!settings.request.trim()) {
    note.textContent = '';
    return null;
  }
  try {
    const request = JSON.parse(settings.request);
    note.textContent =
      'Drawn with applyRender, as the live page draws it. The ghost settings are off while it is; clicked highlights and the render settings still apply.';
    return request;
  } catch (error) {
    note.textContent = `Not JSON: ${error.message}`;
    return null;
  }
}

/** The golf part of an instance, if golf can give it (not for OBJ files). */
async function partOf(instance) {
  try {
    return (
      viewer.part(model.name, instance.part) ?? (await viewer.toPage(model.name, instance.part))
    );
  } catch {
    return undefined;
  }
}

/** The scene a render request made, to frame its views. */
let rendered;

function applyStyles() {
  const request = renderRequest();
  const own = (settings.fileDisplay && model.display) || request;
  viewer.styles.restore(baseline);
  viewer.setHiddenEdges(false);
  viewer.restyle(model.name);
  rendered = undefined;
  if (settings.fileDisplay && model.display) applyModelDisplay(viewer, model);
  if (request) rendered = applyRender(viewer, model, request);
  for (const { path } of instances) {
    const instance = model.instance(path);
    const render = {
      side: settings.side,
      blendMode: settings.blendMode,
      depthMode: settings.depthMode,
    };
    if (hidden.has(path)) {
      instance.style({ visible: false });
      continue;
    }
    instance.style(
      own
        ? render
        : {
            ...render,
            color: settings.ghostColor,
            opacity: settings.opacity,
            strokeWidth: settings.edges ? 1 : 0,
            visible: true,
          },
    );
    const ids = [...(highlighted.get(path) ?? [])];
    if (ids.length) {
      instance.faces(ids).style({
        color: settings.hiColor,
        opacity: settings.hiOpacity,
        ...(settings.hiSide ? { side: settings.hiSide } : {}),
      });
      for (const id of ids) {
        const side = faceSides.get(`${path}#${id}`);
        if (side) instance.faces(id).style({ side });
      }
    }
  }
  writeFaces();
  writeHash();
  queueStrip();
}

function writeParts() {
  const list = $('parts');
  list.replaceChildren(
    ...instances.map(({ path, name }) => {
      const label = document.createElement('label');
      const box = document.createElement('input');
      box.type = 'checkbox';
      box.checked = !hidden.has(path);
      box.onchange = () => {
        if (box.checked) hidden.delete(path);
        else hidden.add(path);
        applyStyles();
      };
      label.append(`${name} (${path})`, box);
      return label;
    }),
  );
}

function writeFaces() {
  const list = $('faces');
  const rows = [];
  for (const [path, ids] of highlighted) {
    const name = instances.find((i) => i.path === path)?.name ?? path;
    for (const id of ids) {
      const row = document.createElement('div');
      row.className = 'face';
      const remove = document.createElement('button');
      remove.type = 'button';
      remove.textContent = '×';
      remove.title = 'Take off this highlight';
      remove.onclick = () => {
        ids.delete(id);
        applyStyles();
      };
      const side = document.createElement('select');
      side.title = 'The sides of this face drawn';
      for (const [value, text] of [
        ['', 'side as above'],
        ['front', 'front'],
        ['back', 'back'],
        ['double', 'double'],
      ]) {
        side.append(new Option(text, value));
      }
      const key = `${path}#${id}`;
      side.value = faceSides.get(key) ?? '';
      side.onchange = () => {
        if (side.value) faceSides.set(key, side.value);
        else faceSides.delete(key);
        applyStyles();
      };
      const label = document.createElement('span');
      label.textContent = `${name} ${id}`;
      row.append(remove, label, side);
      rows.push(row);
    }
  }
  if (rows.length === 0) rows.push('none: click a face');
  list.replaceChildren(...rows);
}

function writeHash() {
  const out = new URLSearchParams();
  for (const [key, value] of Object.entries(settings)) {
    if (value !== DEFAULTS[key])
      out.set(key, typeof value === 'boolean' ? (value ? '1' : '0') : value);
  }
  out.set('hi', formatHighlights());
  if (hidden.size) out.set('hide', [...hidden].join(','));
  const sides = [...faceSides].filter(([key]) => {
    const at = key.lastIndexOf('#');
    return highlighted.get(key.slice(0, at))?.has(key.slice(at + 1));
  });
  if (sides.length) out.set('sides', sides.map(([key, side]) => `${key}=${side}`).join(';'));
  if (hash.has('cam')) out.set('cam', hash.get('cam'));
  history.replaceState(null, '', `#${out}`);
}

// The strip: the same scene from fixed views, drawn after the styles settle.
let stripTimer;
function queueStrip() {
  clearTimeout(stripTimer);
  stripTimer = setTimeout(drawStrip, 150);
}
async function drawStrip() {
  const strip = $('strip');
  const figures = [];
  for (const name of STRIP_VIEWS) {
    const camera = viewer.camera.clone().setView(name, { fit: model });
    const blob = await viewer.capture({ camera, width: 240, height: 180 });
    const figure = document.createElement('figure');
    const img = document.createElement('img');
    img.src = URL.createObjectURL(blob);
    img.alt = name;
    img.title = name;
    img.onclick = () => viewer.camera.setView(name);
    figure.append(img, name);
    figures.push(figure);
  }
  for (const img of strip.querySelectorAll('img')) URL.revokeObjectURL(img.src);
  strip.replaceChildren(...figures);
  status.textContent = summary();
}

function summary() {
  const c = viewer.camera.toJSON();
  const r = (v) => v.map((x) => Math.round(x * 10) / 10).join(', ');
  const scene = settings.scene === 'file' ? `file ${settings.file}` : `scene ${settings.scene}`;
  return `${scene}\ncamera position ${r(c.position)}\nheight ${Math.round(c.height)}`;
}

// Uploads: the file goes to the lab's server, if it takes uploads (`POST /upload`), so a link to the
// view can name it. Otherwise it is drawn from memory, and a link cannot bring it back.
const localFiles = new Map();
async function upload(file) {
  status.textContent = `uploading ${file.name}…`;
  let name = file.name;
  try {
    const response = await fetch('/upload', {
      method: 'POST',
      headers: { 'x-name': encodeURIComponent(file.name) },
      body: file,
    });
    if (!response.ok) throw new Error(`${response.status}`);
    ({ name } = await response.json());
  } catch {
    localFiles.set(name, file);
  }
  addFileOption(name);
  Object.assign(settings, { scene: 'file', file: name });
  $('scene').value = 'file';
  highlighted = new Map();
  hidden = new Set();
  hash.delete('cam');
  await loadScene();
}
function addFileOption(name) {
  const option = $('scene').querySelector('option[value="file"]');
  option.textContent = `Uploaded: ${name}`;
  option.hidden = false;
}
function showError(error) {
  console.error(error);
  status.textContent = `error: ${error.message ?? error}`;
}

$('upload').onchange = () => {
  const file = $('upload').files[0];
  if (file) upload(file).catch(showError);
  $('upload').value = '';
};
const drop = $('viewer');
drop.addEventListener('dragover', (event) => {
  event.preventDefault();
  drop.classList.add('dropping');
});
drop.addEventListener('dragleave', () => drop.classList.remove('dropping'));
drop.addEventListener('drop', (event) => {
  event.preventDefault();
  drop.classList.remove('dropping');
  const file = event.dataTransfer.files[0];
  if (file) upload(file).catch(showError);
});

// Controls.
for (const key of Object.keys(DEFAULTS)) {
  const input = $(key);
  if (!input || input.type === 'file' || key === 'file') continue;
  if (input.type === 'checkbox') input.checked = settings[key];
  else input.value = settings[key];
  input.addEventListener('input', async () => {
    const value =
      input.type === 'checkbox'
        ? input.checked
        : input.type === 'range'
          ? Number(input.value)
          : input.value;
    settings[key] = value;
    try {
      if (key === 'scene') {
        highlighted = null;
        hidden = new Set();
        await loadScene();
      } else {
        applyStyles();
      }
    } catch (error) {
      showError(error);
    }
  });
}

$('applyRequest').onclick = () => {
  applyStyles();
  const view = renderRequest()?.views?.[0] ?? 'iso';
  if (rendered) viewer.camera.copy(rendered.camera(view));
};

for (const kind of KINDS) {
  const option = document.createElement('option');
  option.textContent = kind;
  $('kind').append(option);
}
$('addKind').onclick = async () => {
  const kind = $('kind').value;
  let found = 0;
  for (const instance of instances) {
    if (hidden.has(instance.path)) continue;
    const part = await partOf(instance);
    if (!part) continue;
    const ids = highlighted.get(instance.path) ?? new Set();
    for (const id of kindPicker(kind)(instance.name, part)) {
      ids.add(id);
      found += 1;
    }
    highlighted.set(instance.path, ids);
  }
  applyStyles();
  status.textContent = `${found} ${kind} faces highlighted\n${summary()}`;
};
$('clear').onclick = () => {
  highlighted = new Map();
  applyStyles();
};

for (const name of ['front', 'back', 'left', 'right', 'top', 'bottom', 'iso']) {
  const b = document.createElement('button');
  b.type = 'button';
  b.textContent = name;
  b.onclick = () => viewer.camera.setView(name);
  $('views').append(b);
}

let spin;
$('spin').onclick = () => {
  if (spin) {
    cancelAnimationFrame(spin);
    spin = undefined;
    return;
  }
  let last = performance.now();
  const step = (now) => {
    const c = viewer.camera.toJSON();
    const a = ((now - last) / 1000) * 0.6;
    last = now;
    const [px, py, pz] = c.position.map((v, i) => v - c.target[i]);
    const x = px * Math.cos(a) - py * Math.sin(a);
    const y = px * Math.sin(a) + py * Math.cos(a);
    viewer.camera.set({
      position: [c.target[0] + x, c.target[1] + y, c.target[2] + pz],
      target: c.target,
      up: [0, 0, 1],
    });
    spin = requestAnimationFrame(step);
  };
  spin = requestAnimationFrame(step);
};

$('copy').onclick = async () => {
  hash.set('cam', JSON.stringify(viewer.camera.toJSON()));
  writeHash();
  try {
    await navigator.clipboard.writeText(location.href);
    status.textContent = `link copied\n${summary()}`;
  } catch {
    status.textContent = `link is in the address bar\n${summary()}`;
  }
};

viewer.on('pick', (event) => {
  const hit = event.hits.find((h) => h.kind === 'face');
  if (!hit || !model || hit.model !== model.name) return;
  const ids = highlighted.get(hit.instance) ?? new Set();
  if (ids.has(hit.id)) ids.delete(hit.id);
  else ids.add(hit.id);
  highlighted.set(hit.instance, ids);
  applyStyles();
});

if (settings.scene === 'file') addFileOption(settings.file);
try {
  await loadScene();
  if (hash.has('cam')) viewer.camera.set(JSON.parse(hash.get('cam')));
} catch (error) {
  showError(error);
}
window.lab = {
  settings,
  applyStyles,
  drawStrip,
  upload,
  /** Builds the scene in `settings` again, with its own highlights. */
  async reset() {
    highlighted = null;
    hidden = new Set();
    await loadScene();
  },
  ready: true,
};
