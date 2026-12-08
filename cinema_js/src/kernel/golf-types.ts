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

/** The host-only binding borrows the script's part and keeps its current version. */
export function snapshot(part: GolfPart): GolfPart {
  return (part as GolfPart & { __hostSnapshot(): GolfPart }).__hostSnapshot();
}

export type BodyScope = {
  /** A solid body, a sheet or a wireframe; the index and version are its key in that table. */
  kind?: 'body' | 'sheet' | 'wireframe';
  index: number;
  version: number;
  faces: string[];
  edges: string[];
  vertices: string[];
};

export type LocalBody = {
  key: string;
  revision: string;
  part: GolfPart;
  location: GolfLocation;
  scope: BodyScope;
  isolated?: GolfPart;
};

type HostPart = GolfPart & {
  __hostBodies(retained: Map<string, LocalBody>): LocalBody[];
  __hostIsolate(index: number, version: number, kind?: string): GolfPart;
  __hostBodyMesh(
    index: number,
    version: number,
    chord: number,
    angle: number,
    kind?: string,
  ): GolfMesh;
};

export function localBodies(part: GolfPart, previous?: LocalBody[]): LocalBody[] {
  const retained = new Map(previous?.map((row) => [row.revision, row]));
  const rows = (part as HostPart).__hostBodies(retained);
  for (const row of rows) {
    const old = retained.get(row.revision);
    if (old) {
      row.part = snapshot(old.part);
      row.scope = old.scope;
      if (old.isolated) row.isolated = snapshot(old.isolated);
    }
  }
  return rows;
}

export function isolate(row: LocalBody): GolfPart {
  row.isolated ??= (row.part as HostPart).__hostIsolate(
    row.scope.index,
    row.scope.version,
    row.scope.kind,
  );
  return row.isolated;
}

export function meshOf(part: GolfPart, chord: number, angle: number, scope?: BodyScope): GolfMesh {
  return scope
    ? (part as HostPart).__hostBodyMesh(scope.index, scope.version, chord, angle, scope.kind)
    : part.mesh(chord, angle);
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
    row.part.free();
    row.location.free();
  }
}
