// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// One body's GPU buffers (DESIGN.md §7.4): every face has its own range of vertices and indices, so
// a change writes only the faces it names. Freed index ranges hold `0, 0, 0` triangles, which draw
// nothing. When a quarter of the room is freed space, or the room runs out, the buffers are rebuilt.

import { BufferAttribute, BufferGeometry } from 'three';
import type { BodyChanges, FaceMesh } from '../kernel/mesh.ts';
import { RangeAllocator } from './range-allocator.ts';

type Slot = { face: FaceMesh; vStart: number; iStart: number };

/** What `apply` wrote: [start, count] of vertices, then of indices, per face; or a rebuild. */
export type ApplyResult = { uploaded: Array<[start: number, count: number]>; rebuilt: boolean };

const GROWTH = 1.5;
const MIN_ROOM = 64;
const WASTE_LIMIT = 0.25;

export class BodyBuffers {
  readonly geometry = new BufferGeometry();
  private slots = new Map<string, Slot>();
  private vertices = new RangeAllocator(0);
  private indices = new RangeAllocator(0);
  /** Each face's index in the style texture: given once, kept for the body's life. */
  private readonly faceIndices = new Map<string, number>();

  constructor() {
    // Three groups over every triangle: a mesh with two materials draws the faces drawn opaque, then
    // the see-through faces (scene.ts `updateTransparency`); the surface grid look has three passes.
    // Three.js skips a group with no material, and a mesh with one material ignores them. Three.js
    // stops a group at the end of the index, so `Infinity` holds when the buffers grow.
    this.geometry.addGroup(0, Infinity, 0);
    this.geometry.addGroup(0, Infinity, 1);
    this.geometry.addGroup(0, Infinity, 2);
  }

  /** The style texture's index of a face; a new face gets the next one. */
  faceIndexOf(id: string): number {
    let index = this.faceIndices.get(id);
    if (index === undefined) {
      index = this.faceIndices.size;
      this.faceIndices.set(id, index);
    }
    return index;
  }

  /** How many face indices have been given. */
  get faceCount(): number {
    return this.faceIndices.size;
  }

  /** The face id of each triangle, by the triangle's place in the index buffer. */
  faceAt(triangle: number): string | undefined {
    const index = triangle * 3;
    for (const [id, slot] of this.slots) {
      if (index >= slot.iStart && index < slot.iStart + slot.face.triangles.length) {
        return id;
      }
    }
    return undefined;
  }

  /** Each face held, with its index in the style texture. */
  *faceMeshes(): Iterable<[index: number, face: FaceMesh]> {
    for (const [id, slot] of this.slots) yield [this.faceIndexOf(id), slot.face];
  }

  /** The faces held, by id. */
  faces(): Map<string, { vStart: number; vCount: number; iStart: number; iCount: number }> {
    const out = new Map();
    for (const [id, s] of this.slots) {
      out.set(id, {
        vStart: s.vStart,
        vCount: s.face.positions.length / 3,
        iStart: s.iStart,
        iCount: s.face.triangles.length,
      });
    }
    return out;
  }

  /** The current mesh of one face, without freed index ranges. */
  faceMesh(id: string): FaceMesh | undefined {
    return this.slots.get(id)?.face;
  }

  /** Writes a change into the buffers. */
  apply(changes: BodyChanges): ApplyResult {
    if (changes.whole || !this.geometry.index) {
      this.slots = new Map(changes.faces.map((face) => [face.id, { face, vStart: 0, iStart: 0 }]));
      this.rebuild();
      return { uploaded: [], rebuilt: true };
    }
    const position = this.geometry.getAttribute('position') as BufferAttribute;
    const normal = this.geometry.getAttribute('normal') as BufferAttribute;
    const faceIndex = this.geometry.getAttribute('faceIndex') as BufferAttribute;
    const index = this.geometry.index;
    const uploaded: ApplyResult['uploaded'] = [];

    for (const id of changes.removedFaces) {
      const slot = this.slots.get(id);
      if (slot) {
        this.release(slot, index);
        this.slots.delete(id);
      }
    }
    for (const face of changes.faces) {
      const vCount = face.positions.length / 3;
      const iCount = face.triangles.length;
      const old = this.slots.get(face.id);
      let vStart: number;
      let iStart: number;
      if (old) {
        const oldV = old.face.positions.length / 3;
        const oldI = old.face.triangles.length;
        vStart = this.vertices.resize(old.vStart, oldV, vCount);
        iStart = this.indices.resize(old.iStart, oldI, iCount);
        if (iStart >= 0 && iStart !== old.iStart) {
          zero(index, old.iStart, oldI);
        } else if (iStart === old.iStart && iCount < oldI) {
          zero(index, iStart + iCount, oldI - iCount);
        }
      } else {
        vStart = this.vertices.allocate(vCount);
        iStart = this.indices.allocate(iCount);
      }
      this.slots.set(face.id, { face, vStart, iStart });
      if (vStart < 0 || iStart < 0) {
        this.rebuild();
        return { uploaded: [], rebuilt: true };
      }
      write(position, face.positions, vStart * 3);
      write(normal, face.normals, vStart * 3);
      write(faceIndex, new Float32Array(vCount).fill(this.faceIndexOf(face.id)), vStart);
      const shifted = new Uint32Array(iCount);
      for (let i = 0; i < iCount; i += 1) {
        shifted[i] = face.triangles[i] + vStart;
      }
      write(index, shifted, iStart);
      uploaded.push([vStart, vCount], [iStart, iCount]);
    }
    const waste = Math.max(
      this.vertices.wasted / this.vertices.capacity,
      this.indices.wasted / this.indices.capacity,
    );
    if (waste > WASTE_LIMIT) {
      this.rebuild();
      return { uploaded: [], rebuilt: true };
    }
    this.geometry.computeBoundingSphere();
    this.geometry.computeBoundingBox();
    return { uploaded, rebuilt: false };
  }

  /** Frees a face's ranges; its triangles become `0, 0, 0`. */
  private release(slot: Slot, index: BufferAttribute): void {
    this.vertices.free(slot.vStart, slot.face.positions.length / 3);
    this.indices.free(slot.iStart, slot.face.triangles.length);
    zero(index, slot.iStart, slot.face.triangles.length);
  }

  /** New buffers with room to grow, every face laid out in turn. */
  private rebuild(): void {
    let vTotal = 0;
    let iTotal = 0;
    for (const slot of this.slots.values()) {
      vTotal += slot.face.positions.length / 3;
      iTotal += slot.face.triangles.length;
    }
    this.vertices = new RangeAllocator(Math.max(MIN_ROOM, Math.ceil(vTotal * GROWTH)));
    this.indices = new RangeAllocator(Math.max(MIN_ROOM, Math.ceil(iTotal * GROWTH)));
    const positions = new Float32Array(this.vertices.capacity * 3);
    const normals = new Float32Array(this.vertices.capacity * 3);
    const faceIndex = new Float32Array(this.vertices.capacity);
    const triangles = new Uint32Array(this.indices.capacity);
    for (const slot of this.slots.values()) {
      const { face } = slot;
      slot.vStart = this.vertices.allocate(face.positions.length / 3);
      slot.iStart = this.indices.allocate(face.triangles.length);
      positions.set(face.positions, slot.vStart * 3);
      normals.set(face.normals, slot.vStart * 3);
      faceIndex.fill(
        this.faceIndexOf(face.id),
        slot.vStart,
        slot.vStart + face.positions.length / 3,
      );
      for (let i = 0; i < face.triangles.length; i += 1) {
        triangles[slot.iStart + i] = face.triangles[i] + slot.vStart;
      }
    }
    this.geometry.dispose();
    this.geometry.setAttribute('position', new BufferAttribute(positions, 3));
    this.geometry.setAttribute('normal', new BufferAttribute(normals, 3));
    this.geometry.setAttribute('faceIndex', new BufferAttribute(faceIndex, 1));
    this.geometry.setIndex(new BufferAttribute(triangles, 1));
    this.geometry.computeBoundingSphere();
    this.geometry.computeBoundingBox();
  }
}

function write(attribute: BufferAttribute, values: ArrayLike<number>, start: number): void {
  (attribute.array as Float32Array | Uint32Array).set(values, start);
  attribute.addUpdateRange(start, values.length);
  attribute.needsUpdate = true;
}

function zero(attribute: BufferAttribute, start: number, count: number): void {
  if (count > 0) {
    write(attribute, new Uint32Array(count), start);
  }
}
