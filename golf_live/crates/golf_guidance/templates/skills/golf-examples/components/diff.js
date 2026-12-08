// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The same component accepts a static bundle model or the model held by a feed-backed presenter.
export const DIFF_COLOURS = { added: '#2eb842', removed: '#db2924', common: '#9eadbf' };

const instancesOf = (model) => {
  const walk = (item) => typeof item.faces === 'function' ? [item]
    : (item.children ?? []).flatMap(walk);
  return (model?.children ?? []).flatMap(walk);
};
const region = (part, role, prefix) =>
  new RegExp(`(?:^|/)${role}\\[\\d+\\]$`).test(part.name) &&
  (!prefix || part.name.startsWith(`${prefix}/`));

export function hasDiff(model, prefix) {
  return instancesOf(model).some((part) =>
    region(part, 'added', prefix) || region(part, 'removed', prefix));
}

/** Changes shows only diff regions; After shows the resulting part, without removed material. */
export function createDiff({ viewer, model, presenter, controls, legend, before, after, prefix }) {
  model ??= presenter?.model;
  const instances = instancesOf(model);
  const groups = Object.fromEntries(['added', 'removed', 'common'].map((role) =>
    [role, instances.filter((part) => region(part, role, prefix))]));
  const a = before && model.find(before);
  const b = after && model.find(after);
  if (!groups.added.length && !groups.removed.length && !(a && b))
    throw new Error('Give diff regions or the names of both shown revisions');
  const original = new Map(instances.map((part) => [part, part.hidden]));
  if (legend) {
    legend.replaceChildren();
    const entries = groups.added.length || groups.removed.length
      ? [['Added', DIFF_COLOURS.added], ['Removed', DIFF_COLOURS.removed],
        ['Common (faint)', DIFF_COLOURS.common]]
      : [['Rev A (faint)', null], ['Rev B (file colour)', null]];
    for (const [label, color] of entries) {
      const item = document.createElement('span');
      if (color) {
        const swatch = document.createElement('i');
        swatch.className = 'component-swatch';
        swatch.style.backgroundColor = color;
        if (label.startsWith('Common')) swatch.style.opacity = '0.2';
        item.append(swatch);
      }
      item.append(document.createTextNode(label));
      legend.append(item);
    }
  }
  let mode = 'changes';
  function show(next) {
    if (!['before', 'after', 'changes'].includes(next)) throw new Error(`Unknown mode: ${next}`);
    mode = next;
    for (const part of instances) {
      part.hidden = true;
      part.style(null);
    }
    const visible = next === 'before' ? (a ? [a] : [...groups.common, ...groups.removed])
      : next === 'after' ? (b ? [b] : [...groups.common, ...groups.added])
        : groups.added.length || groups.removed.length
          ? [...groups.common, ...groups.added, ...groups.removed] : [a, b];
    for (const part of visible) {
      part.hidden = false;
      // Preserve the file's green and red. Only unchanged material is faint.
      part.style({ opacity: next === 'changes' && (groups.common.includes(part) ||
        (!groups.added.length && !groups.removed.length && part === a)) ? 0.2 : 1 });
    }
    for (const button of controls?.querySelectorAll('[data-mode]') ?? [])
      button.setAttribute('aria-pressed', String(button.dataset.mode === mode));
    if (visible.length) viewer.camera.fit({ bounds() {
      const boxes = visible.map((part) => part.bounds()).filter(Boolean);
      if (!boxes.length) return null;
      return {
        min: [0, 1, 2].map((axis) => Math.min(...boxes.map((box) => box.min[axis]))),
        max: [0, 1, 2].map((axis) => Math.max(...boxes.map((box) => box.max[axis]))),
      };
    } });
  }
  const click = (event) => {
    const button = event.target.closest('button[data-mode]');
    if (button && controls.contains(button)) show(button.dataset.mode);
  };
  controls?.addEventListener('click', click);
  show(mode);
  return {
    show, get mode() { return mode; }, groups,
    dispose() {
      controls?.removeEventListener('click', click);
      for (const [part, hidden] of original) { part.hidden = hidden; part.style(null); }
    },
  };
}
