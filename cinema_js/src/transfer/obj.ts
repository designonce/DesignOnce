// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// OBJ files, read with Three.js's OBJLoader into the events the kernel worker sends, so they draw
// as transfer files do, without the kernel. Each object of the file is a part with one face; its
// edges are where the surface turns more than 30° (Three.js's EdgesGeometry). OBJ has no CAD ids
// or solids, so nothing in it is closed and sections do not cap it.

import { EdgesGeometry, type Mesh, type Object3D } from 'three';
import { OBJLoader } from 'three/examples/jsm/loaders/OBJLoader.js';
import type { BodyChanges, EdgeLine, FaceMesh } from '../kernel/mesh.ts';
import type { TreeNodeData } from '../kernel/tree.ts';

/** The angle between faces, in degrees, above which their shared line is drawn as an edge. */
const EDGE_ANGLE = 30;

/** The tree and the bodies of an OBJ file, as `modelEvents` gives them for a transfer file. */
export function objEvents(
  model: string,
  bytes: Uint8Array,
): { nodes: TreeNodeData[]; bodies: BodyChanges[] } {
  const group = new OBJLoader().parse(new TextDecoder().decode(bytes));
  const meshes: Mesh[] = [];
  group.traverse((o: Object3D) => {
    if ((o as Mesh).isMesh) meshes.push(o as Mesh);
  });
  const used = new Map<string, number>();
  const nodes: TreeNodeData[] = [];
  const bodies: BodyChanges[] = [];
  meshes.forEach((mesh, i) => {
    const base = mesh.name || `part-${i + 1}`;
    const n = (used.get(base) ?? 0) + 1;
    used.set(base, n);
    const name = n === 1 ? base : `${base}-${n}`;
    const geometry = mesh.geometry;
    if (!geometry.getAttribute('normal')) geometry.computeVertexNormals();
    const positions = new Float32Array(geometry.getAttribute('position').array);
    const normals = new Float32Array(geometry.getAttribute('normal').array);
    const count = positions.length / 3;
    const face: FaceMesh = {
      id: 'Face(1v1)',
      positions,
      normals,
      triangles: Uint32Array.from({ length: count }, (_, k) => k),
    };
    const lines = new Float32Array(
      new EdgesGeometry(geometry, EDGE_ANGLE).getAttribute('position').array,
    );
    const edges: EdgeLine[] = [];
    for (let k = 0; k + 5 < lines.length; k += 6) {
      edges.push({
        id: `Edge(${k / 6 + 1}v1)`,
        points: lines.slice(k, k + 6),
        vertices: [],
      });
    }
    geometry.computeBoundingBox();
    const box = geometry.boundingBox;
    nodes.push({ path: `/${i}`, name, kind: 'instance', parent: '', part: name });
    bodies.push({
      model,
      body: name,
      whole: true,
      faces: [face],
      removedFaces: [],
      edges,
      removedEdges: [],
      bounds: {
        min: box ? box.min.toArray() : [0, 0, 0],
        max: box ? box.max.toArray() : [0, 0, 0],
      },
      closed: false,
      warnings: [],
    });
  });
  return { nodes, bodies };
}
