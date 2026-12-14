// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The types of golf_js, the wasm-bindgen output. Kernel code never imports golf itself: the host
// is given the module, so Node tests give the Node build and the worker gives the web build.

/** The golf_js module. */
export type GolfModule = typeof import('../../golf_js/golf_js.js');

export type GolfPart = import('../../golf_js/golf_js.js').Part;
export type GolfLocation = import('../../golf_js/golf_js.js').Location;
export type GolfFace = import('../../golf_js/golf_js.js').Face;
export type GolfEdge = import('../../golf_js/golf_js.js').Edge;
export type GolfMesh = import('../../golf_js/golf_js.js').Mesh;
export type GolfBody = import('../../golf_js/golf_js.js').Body;
export type GolfSheet = import('../../golf_js/golf_js.js').Sheet;
export type GolfWireframe = import('../../golf_js/golf_js.js').Wireframe;
/** A body, a sheet or a wireframe of a part. */
export type GolfOwner = GolfBody | GolfSheet | GolfWireframe;

/** The host-only binding borrows the script's part and keeps its current version. */
export function snapshot(part: GolfPart): GolfPart {
  return (part as GolfPart & { __hostSnapshot(): GolfPart }).__hostSnapshot();
}

/** The ids of one owner's faces, edges and vertices. */
export type BodyScope = {
  faces: string[];
  edges: string[];
  vertices: string[];
};

export type LocalBody = {
  key: string;
  revision: string;
  /** A snapshot of the display part: the source part with every owner at an identity placement. */
  part: GolfPart;
  location: GolfLocation;
  scope: BodyScope;
  /** The owner's handle on `part`. The row owns it. */
  owner: GolfOwner;
  isolated?: GolfPart;
};

type HostPart = GolfPart & {
  __hostBodies(retained: Map<string, LocalBody>): LocalBody[];
};

type HostOwner = GolfOwner & {
  __hostIsolate(part: GolfPart): GolfPart;
  __hostCopy(): GolfOwner;
};

/** Whether the owner has faces to mesh: a body or a sheet, not a wireframe. */
export function hasMesh(owner: GolfOwner): owner is GolfBody | GolfSheet {
  return 'mesh' in owner;
}

export function localBodies(part: GolfPart, previous?: LocalBody[]): LocalBody[] {
  const retained = new Map(previous?.map((row) => [row.revision, row]));
  const rows = (part as HostPart).__hostBodies(retained);
  for (const row of rows) {
    const old = retained.get(row.revision);
    if (old) {
      row.part = snapshot(old.part);
      row.owner = (old.owner as HostOwner).__hostCopy();
      row.scope = old.scope;
      if (old.isolated) row.isolated = snapshot(old.isolated);
    }
  }
  return rows;
}

/** A part of the row's owner alone, made once per row. */
export function isolate(row: LocalBody): GolfPart {
  row.isolated ??= (row.owner as HostOwner).__hostIsolate(row.part);
  return row.isolated;
}

/** The mesh of `owner` alone where it is given, and of the part's product otherwise. */
export function meshOf(
  part: GolfPart,
  chord: number,
  angle: number,
  owner?: GolfBody | GolfSheet,
): GolfMesh {
  return owner ? owner.mesh(part, chord, angle) : part.mesh(chord, angle);
}

export function facesOf(part: GolfPart, scope?: BodyScope) {
  return scope ? scope.faces.map((id) => part.face(id)) : part.faces().to_array();
}

export function edgesOf(part: GolfPart, scope?: BodyScope) {
  return scope ? scope.edges.map((id) => part.edge(id)) : part.edges().to_array();
}

export function verticesOf(part: GolfPart, scope?: BodyScope) {
  return scope ? scope.vertices.map((id) => part.vertex(id)) : part.vertices().to_array();
}

export function releaseBodies(rows: LocalBody[] | undefined): void {
  for (const row of rows ?? []) {
    row.isolated?.free();
    row.owner.free();
    row.part.free();
    row.location.free();
  }
}
