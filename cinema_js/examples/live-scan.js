// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The scans the stage plays over the view: the capture scan when the agent renders a picture,
// and the inspect scan over the faces a query looked at. Cinema JS draws both (`viewer.scan`);
// these choose what each scans.

/** Plays the capture scan over `models` (the viewer's `Model` objects; all shown by default). */
export function captureScan(viewer, models = viewer.models) {
  return viewer.scan('capture', models);
}

/**
 * Plays the inspect scan over faces of `models` (all shown by default). Each entry of `faces` is a
 * face id as the viewer names it (`'Face(12v4)'`, an instance's `faceIds`), taken in every instance
 * of `models` that has that face, or a selection (`model.instance(path).faces(ids)`). With no
 * `faces`, every face of `models` is scanned.
 */
export function inspectScan(viewer, models = viewer.models, faces = []) {
  if (faces.length === 0) return viewer.scan('inspect', models);
  const ids = new Set(faces.filter((face) => typeof face === 'string'));
  const targets = faces.filter((face) => typeof face === 'object' && face !== null);
  if (ids.size > 0) {
    for (const model of models) {
      for (const instance of instancesOf(model)) {
        const own = instance.faceIds.filter((id) => ids.has(id));
        if (own.length > 0) targets.push(instance.faces(own));
      }
    }
  }
  // Nothing matched: scan nothing rather than everything.
  if (targets.length === 0) return Promise.resolve();
  return viewer.scan('inspect', targets);
}

/** Every instance under a model. */
function instancesOf(model) {
  const found = [];
  const visit = (node) => {
    if ('faceIds' in node) found.push(node);
    else for (const child of node.children) visit(child);
  };
  for (const child of model.children) visit(child);
  return found;
}
