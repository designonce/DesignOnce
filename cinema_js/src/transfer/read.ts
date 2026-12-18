// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Transfer files (oss/golf/crates/golf_transfer) read into the events the kernel worker sends, so
// the scene draws a model from a file without the kernel.

import { parseColor } from '../core/color.ts';
import { CSS_COLORS } from '../core/css-colors.ts';
import { invalid } from '../core/errors.ts';
import type { OccurrenceRef } from '../core/occurrence.ts';
import type { ViewName } from '../core/views.ts';
import type { BodyChanges, EdgeLine, FaceMesh, SurfaceFrame, ThreadShade } from '../kernel/mesh.ts';
import { meshOpenings } from '../kernel/openings.ts';
import type { TreeNodeData } from '../kernel/tree.ts';
import { decode } from './msgpack.ts';
import {
  type OwnedModel,
  type Ownership,
  project,
  readAssembly,
  readLayout,
  readOwnership,
  readScriptUses,
} from './ownership.ts';

const MAGIC = 'GOLFTRNS';
/** The one version this reader takes. */
export const TRANSFER_VERSION = 23;

export type Id = { index: number; version: number };
/** An index into this body's table in the file, or the id of a record the model already has. */
export type Reference = number | { id: Id };
export type Transform = { translation: number[]; rotation: number[] };
export type Colour = { rgb: number[]; alpha?: number | null };

/** A face's points and triangles; a flat face has one normal for all its points. */
export type TransferFaceMesh = {
  positions: Float32Array;
  normals: Float32Array;
  triangles: Uint32Array;
};
export type TransferVertex = { id: Id; point: number[] };
export type TransferEdge = {
  id: Id;
  ends: [Reference, Reference];
  line?: { points: Float32Array } | null;
};
export type TransferFace = {
  meshWarning?: string;
  id: Id;
  edges?: Reference[];
  colour?: Colour | null;
  mesh?: TransferFaceMesh | null;
  /** The face's surface in the body's frame, where it is one the surface grid look follows. */
  surface?: SurfaceFrame;
};
/** A face's marks: curves on it that bound nothing, each with its line where the file has one. */
export type TransferFaceMarks = {
  face: Reference;
  marks: { id: Id; range: [number, number]; tolerance: number; line: Float32Array | null }[];
};
/**
 * A thread a part records on a cylinder and does not model, with what a viewer needs to draw the
 * drawing convention: its frame (z along the axis the way the thread runs), the band where it is
 * now along that axis, and its diameters.
 */
export type TransferThread = {
  id: Id;
  faces: Reference[];
  designation: string;
  side: 'external' | 'internal';
  hand: 'right' | 'left';
  starts: number;
  pitch: number;
  frame: Transform;
  radius: number;
  phase: number;
  extent: [number, number];
  major: number;
  minor: number;
};
export type TransferBody = {
  placement?: Transform;
  closed?: boolean;
  name?: string | null;
  vertices?: TransferVertex[];
  edges?: TransferEdge[];
  faces?: TransferFace[];
  colour?: Colour | null;
  marks?: TransferFaceMarks[];
  threads?: TransferThread[];
};
/** A part as the file stores it, with its bodies, sheets and wireframes. */
export type TransferPart = TransferBody & { ownership: Ownership; notes?: { id: Id }[] };
export type TransferNode = {
  occurrenceId?: string;
  ownerKey?: string;
  leaf?: string;
  name: string;
  placement: Transform;
  part?: number | null;
  children?: TransferNode[];
  colour?: Colour | null;
};
export type DisplayRecord = {
  parts: Array<{
    name: string;
    faint: boolean;
    hidden: boolean;
    highlight: string[];
    /** Drawn solid though some of its faces are highlighted. */
    opaque?: boolean;
  }>;
  view: ViewName | [number, number, number] | null;
  section: Array<[number, number, number, number]>;
  section_ghost: boolean;
  show_hidden_edges: boolean;
  frame: string[];
  frame_box: [number, number, number, number, number, number] | null;
};

export type FaceIdentity = Readonly<{
  path: string;
  occurrenceRef?: OccurrenceRef;
  face: string;
  leaf: string;
  part: string;
  body: string;
}>;

export type TransferModel = {
  source: OwnedModel;
  display?: DisplayRecord | null;
  bodies: TransferBody[];
  parts: Array<{ name: string; body: number; colour?: Colour | null }>;
  root: TransferNode;
  warnings?: string[];
};
/** A change to the assembly's leaves and nodes, with the parts it adds. */
export type OccurrenceChange = {
  sourceRoot: string;
  sourceParts: unknown;
  targetParts: unknown;
  added: TransferPart[];
  leaves: unknown;
  nodes: unknown;
  steps: unknown;
  authoring?: unknown;
};
export type TransferChange = {
  occurrences: OccurrenceChange | null;
  bodies: Array<{
    removed: { vertices?: Id[]; edges?: Id[]; faces?: Id[]; threads?: Id[]; notes?: Id[] };
    added: TransferPart;
    faceColours: Array<[Id, Colour | null]>;
    rename: [string | null, string | null] | null;
    /** The source and target part versions, the origin, and the successor steps. */
    versions: unknown[];
    identity?: DefinitionIds;
  }>;
  record?: { made: string[]; changed: string[]; removed: string[] } | null;
};
export type TransferPartRef = { sha256: string; size: number };
export type TransferPartSlots = [number[], number[], number[]];
export type TransferIndex = {
  identities?: DefinitionIds[];
  parts: TransferPartRef[];
  warnings: string[];
  display: DisplayRecord | null;
  tree: OwnedModel['tree'];
  scriptUses?: OwnedModel['scriptUses'];
  layout?: OwnedModel['layout'];
};
export type TransferFile =
  | { kind: 'model'; model: TransferModel }
  | { kind: 'index'; index: TransferIndex }
  | { kind: 'part'; part: TransferPart; slots: TransferPartSlots | null }
  | { kind: 'change'; change: TransferChange };

/** Whether the bytes start as a transfer file does. */
export function isTransfer(bytes: Uint8Array): boolean {
  return bytes.length >= 10 && String.fromCharCode(...bytes.subarray(0, 8)) === MAGIC;
}

// Each record in the file is an array of its fields in the order golf_transfer's schema declares
// them; a mesh's points, normals and triangles and an edge line's points are little-endian bytes.
type Row = unknown[];
/** A record of at most `fields` fields, of which the first `required` must be present. */
export const row = (value: unknown, what: string, fields?: number, required = 0): Row => {
  if (!Array.isArray(value)) throw invalid('transfer', `${what} is not a record`);
  if (fields !== undefined && value.length > fields)
    throw invalid('transfer', `${what} has extra fields`);
  if (value.length < required) throw invalid('transfer', `${what} is missing fields`);
  return value;
};
const rows = <T>(value: unknown, read: (r: unknown) => T): T[] =>
  value === null || value === undefined ? [] : (value as unknown[]).map(read);
/** Bytes as a typed array, copied so the view starts on a four-byte boundary. */
const typed = <T>(value: unknown, make: (buffer: ArrayBuffer) => T, what: string): T => {
  if (!(value instanceof Uint8Array) || value.length % 12 !== 0)
    throw invalid('transfer', `${what} is not a byte string of whole points`);
  return make(value.slice().buffer);
};
/** Triangles' corners: a width byte, 2 or 4, then little-endian indices of that width. */
const indices = (value: unknown): Uint32Array => {
  const width = value instanceof Uint8Array ? value[0] : 0;
  if (
    !(value instanceof Uint8Array) ||
    (width !== 2 && width !== 4) ||
    (value.length - 1) % (3 * width) !== 0
  )
    throw invalid('transfer', "a mesh's triangles are not a width byte and whole triangles");
  const data = value.slice(1).buffer;
  return width === 2 ? Uint32Array.from(new Uint16Array(data)) : new Uint32Array(data);
};
/** A part version: its build, part and version as 48, 16 and 16 hex digits, joined by dots. */
export type PartRevision = string;
const REVISION_DIGITS = [48, 16, 16];
const FILE_LOCAL_BUILD = '0'.repeat(48);
const FILE_LOCAL_VERSION = '0000000000000001';
const DIGEST_PATTERN = /^[0-9a-f]{64}$/;

/** The file-local part revision for a one-based row number, matching `PartRevision::file_local`. */
export function fileLocalPartRevision(rowIndex: number): PartRevision {
  if (!Number.isSafeInteger(rowIndex) || rowIndex < 1) {
    throw invalid('transfer', 'file-local part row must be a positive integer');
  }
  return `${FILE_LOCAL_BUILD}.${rowIndex.toString(16).padStart(16, '0')}.${FILE_LOCAL_VERSION}`;
}

function parseFileLocalRow(revision: PartRevision): number | null {
  const [build, part, version] = revision.split('.');
  if (build !== FILE_LOCAL_BUILD || version !== FILE_LOCAL_VERSION) return null;
  const value = Number.parseInt(part, 16);
  if (!Number.isSafeInteger(value) || value < 1) return null;
  return value;
}

function readPartSlots(value: unknown): TransferPartSlots {
  const tables = row(value, 'part slot rows', 3, 3);
  return tables.map((table) =>
    row(table, 'part slot table').map((entry) => {
      if (
        typeof entry !== 'number' ||
        !Number.isInteger(entry) ||
        entry < 0 ||
        entry > 0xffffffff
      ) {
        throw invalid('transfer', 'invalid part slot generation');
      }
      return entry;
    }),
  ) as TransferPartSlots;
}

function readModelScriptSlots(
  value: unknown,
  partCount: number,
  hasScriptUses: boolean,
): TransferPartSlots[] | undefined {
  if (value === null || value === undefined) return undefined;
  const slots = row(value, 'script slots').map(readPartSlots);
  if (!hasScriptUses || slots.length !== partCount) {
    throw invalid('transfer', 'script slots require script uses and one row per part');
  }
  return slots;
}
export function asOccurrenceId(value: unknown): string {
  if (
    typeof value !== 'string' ||
    !/^[0-9a-f]{64}$/.test(value) ||
    /^0{32}/.test(value) ||
    /0{16}$/.test(value)
  ) {
    throw invalid('transfer', 'invalid occurrence identity');
  }
  return value;
}

export const asPartRevision = (value: unknown): PartRevision => {
  const fields = row(value, 'a part revision', 3, 3);
  if (
    !fields.every(
      (field, i) =>
        typeof field === 'string' &&
        field.length === REVISION_DIGITS[i] &&
        /^[0-9a-f]+$/.test(field),
    )
  )
    throw invalid('transfer', 'a part revision is not three lowercase hex fields');
  return fields.join('.');
};
export const asId = (value: unknown): Id => {
  const [index, version] = row(value, 'an id', 2) as number[];
  return { index, version };
};
const asReference = (value: unknown): Reference =>
  typeof value === 'number' ? value : { id: asId(value) };
export const asTransform = (value: unknown): Transform => {
  const [t, q] = row(value, 'a placement', 2);
  const translation = row(t, 'translation', 3) as number[];
  const rotation = row(q, 'rotation', 4) as number[];
  if (![...translation, ...rotation].every(Number.isFinite))
    throw invalid('transfer', 'non-finite placement');
  // Same squared-norm tolerance as the kernel's quaternion reader.
  const importTolerance = 2e-4;
  const squared = rotation.reduce((sum, v) => sum + v * v, 0);
  const error = Math.abs(squared - 1);
  if (error > importTolerance) throw invalid('transfer', 'non-unit rotation');
  return {
    translation,
    rotation: error <= 4 * Number.EPSILON ? rotation : rotation.map((v) => v / Math.sqrt(squared)),
  };
};
export const asColour = (value: unknown): Colour | null => {
  if (value === null || value === undefined) return null;
  const [rgb, alpha] = row(value, 'a colour', 2) as [number[], number | null];
  return { rgb, alpha };
};
const asMesh = (value: unknown): TransferFaceMesh | null => {
  if (value === null || value === undefined) return null;
  const [positions, normals, triangles] = row(value, 'a face mesh', 3);
  return {
    positions: typed(positions, (b) => new Float32Array(b), "a mesh's points"),
    normals: typed(normals, (b) => new Float32Array(b), "a mesh's normals"),
    triangles: indices(triangles),
  };
};
const asThread = (value: unknown): TransferThread => {
  // The spec, the band as placed, which ends follow the cylinder and how each end was asked to end
  // are for the kernel.
  const [
    id,
    faces,
    ,
    designation,
    side,
    hand,
    starts,
    pitch,
    frame,
    radius,
    ,
    ,
    ,
    phase,
    extent,
    major,
    minor,
  ] = row(value, 'a thread', 17, 17);
  if (side !== 'external' && side !== 'internal')
    throw invalid('transfer', "a thread's side is neither external nor internal");
  if (hand !== 'right' && hand !== 'left')
    throw invalid('transfer', "a thread's hand is neither right nor left");
  const numbers = [starts, pitch, radius, phase, major, minor];
  const band = row(extent, "a thread's extent", 2, 2) as [number, number];
  if (![...numbers, ...band].every((v) => typeof v === 'number' && Number.isFinite(v)))
    throw invalid('transfer', "a thread's numbers are not finite");
  return {
    id: asId(id),
    faces: row(faces, "a thread's faces").map(asReference),
    designation: String(designation),
    side,
    hand,
    starts: starts as number,
    pitch: pitch as number,
    frame: asTransform(frame),
    radius: radius as number,
    phase: phase as number,
    extent: band,
    major: major as number,
    minor: minor as number,
  };
};
/**
 * A part: its curves, surfaces, vertices, edges, faces, colour, name, ownership, marks and threads.
 * Its face notes and the program its file came from follow; a viewer does not use them.
 */
export const asBody = (value: unknown): TransferPart => {
  const [, surfaces, vertices, edges, faces, colour, name, ownership, marks, threads, notes] = row(
    value,
    'a part',
    12,
    12,
  );
  const surfaceList = Array.isArray(surfaces) ? surfaces : [];
  return {
    name: name as string | null,
    threads: row(threads, "a part's threads").map(asThread),
    marks: row(marks, "a part's marks").map((m) => {
      const [face, faceMarks] = row(m, "a face's marks", 2, 2);
      return {
        face: asReference(face),
        marks: row(faceMarks, "a face's mark list").map((mark) => {
          const [id, , range, tolerance, line] = row(mark, 'a mark', 5);
          return {
            id: asId(id),
            range: row(range, "a mark's range", 2) as [number, number],
            tolerance: tolerance as number,
            line:
              line == null
                ? null
                : typed(row(line, 'a mark line')[0], (b) => new Float32Array(b), 'a mark line'),
          };
        }),
      };
    }),
    notes: rows(notes, (note) => ({ id: asId(row(note, 'face note')[0]) })),
    ownership: readOwnership(ownership),
    vertices: rows(vertices, (v) => {
      const [id, point] = row(v, 'a vertex');
      return { id: asId(id), point: point as number[] };
    }),
    edges: rows(edges, (e) => {
      const [id, , , , ends, , , line] = row(e, 'an edge');
      const [a, b] = row(ends, "an edge's ends");
      return {
        id: asId(id),
        ends: [asReference(a), asReference(b)],
        line:
          line === null || line === undefined
            ? null
            : {
                points: typed(
                  row(line, 'an edge line')[0],
                  (b) => new Float32Array(b),
                  'an edge line',
                ),
              },
      };
    }),
    faces: rows(faces, (f) => {
      const [id, surface, placement, , loops, , , faceColour, mesh, warning] = row(f, 'a face');
      const frame =
        typeof surface === 'number'
          ? surfaceFrame(surfaceList[surface], asTransform(placement))
          : undefined;
      const edges = rows(loops, (loop) =>
        rows(loop, (coedge) => asReference(row(coedge, 'coedge')[0])),
      ).flat();
      return {
        id: asId(id),
        edges,
        colour: asColour(faceColour),
        mesh: asMesh(mesh),
        ...(frame ? { surface: frame } : {}),
        ...(warning ? { meshWarning: String(warning) } : {}),
      };
    }),
    colour: asColour(colour),
  };
};
const asDisplay = (value: unknown): DisplayRecord | null => {
  if (value == null) return null;
  const [parts, view, section, section_ghost, show_hidden_edges, frame, frame_box] = row(
    value,
    'display',
    7,
  );
  return {
    parts: rows(parts, (p) => {
      const [name, faint, hidden, highlight, opaque] = row(p, 'part display', 5);
      return {
        name: name as string,
        faint: (faint ?? false) as boolean,
        hidden: (hidden ?? false) as boolean,
        highlight: rows(highlight, (id) => id as string),
        opaque: (opaque ?? false) as boolean,
      };
    }),
    view: (view ?? null) as DisplayRecord['view'],
    section: rows(section, (p) => p as [number, number, number, number]),
    section_ghost: (section_ghost ?? false) as boolean,
    show_hidden_edges: (show_hidden_edges ?? false) as boolean,
    frame: rows(frame, (p) => p as string),
    frame_box: (frame_box ?? null) as DisplayRecord['frame_box'],
  };
};
/** A model: its parts, warnings, display, assembly, the script's part uses and slot generations. */
export type DefinitionIds = { revision: string; numbers: string[][] };

function readIdentities(value: unknown, count: number): DefinitionIds[] | undefined {
  if (value == null) return undefined;
  const seen = new Set<string>();
  return row(value, 'definition identities', count, count).map((entry) => {
    const [source, tables] = row(entry, 'definition identity', 2, 2);
    const revision = asPartRevision(source);
    if (/^0+\./.test(revision) || seen.has(revision))
      throw invalid('transfer', 'invalid or duplicate definition revision');
    seen.add(revision);
    const numbers = row(tables, 'tracking tables', 7, 7).map((table) => {
      const values = row(table, 'tracking numbers');
      if (
        new Set(values).size !== values.length ||
        !values.every((v) => typeof v === 'string' && /^[0-9a-f]{16}$/.test(v))
      )
        throw invalid('transfer', 'invalid or duplicate tracking number');
      return values as string[];
    });
    return { revision, numbers };
  });
}

export type DefinitionLookup = {
  revision: string;
  records: Map<string, string>;
  stable: Map<string, string>;
};

export function bindIdentities(
  parts: TransferPart[],
  rows?: DefinitionIds[],
  sorted = false,
): DefinitionLookup[] | undefined {
  return rows?.map(({ revision, numbers }, index) => {
    const part = parts[index];
    const records = new Map<string, string>();
    const stable = new Map<string, string>();
    const history = revision.slice(0, revision.lastIndexOf('.'));
    const tables = [
      part.ownership.bodies.filter((b) => b.kind === 'body'),
      part.vertices,
      part.edges,
      part.faces,
      part.marks?.flatMap((group) => group.marks),
      part.threads,
      part.notes,
    ];
    const kinds = ['Body', 'Vertex', 'Edge', 'Face', 'Mark', 'Thread', 'FaceNote'];
    tables.forEach((table, i) => {
      if ((table?.length ?? 0) !== numbers[i].length)
        throw invalid('transfer', 'tracking table length differs from record count');
      const recordsInOrder = sorted
        ? table?.slice().sort((a, b) => a.id.index - b.id.index || a.id.version - b.id.version)
        : table;
      recordsInOrder?.forEach(({ id }, n) => {
        const record = idText(kinds[i] as Parameters<typeof idText>[0], id);
        if (records.has(record)) throw invalid('transfer', 'duplicate tracked record');
        const name = `${kinds[i]}#${BigInt(`0x${numbers[i][n]}`)}@${history}`;
        records.set(record, name);
        stable.set(name, record);
      });
    });
    return { revision, records, stable };
  });
}

const asModel = (value: unknown): TransferModel => {
  const [parts, warnings, display, assembly, scriptUses, scriptSlots, layout, identity] = row(
    value,
    'a model',
    8,
    4,
  );
  const definitions = rows(parts, asBody);
  const uses = readScriptUses(scriptUses);
  const slots = readModelScriptSlots(scriptSlots, definitions.length, uses !== undefined);
  return project(
    {
      parts: definitions,
      identities: bindIdentities(definitions, readIdentities(identity, definitions.length)),
      layout: readLayout(layout, definitions.length),
      tree: readAssembly(assembly),
      scriptUses: uses,
      ...(slots !== undefined ? { scriptSlots: slots } : {}),
    },
    asDisplay(display),
    rows(warnings, (w) => String(w)),
  );
};

/** A split model index: its part references, warnings, display, assembly, script uses and layout. */
const asIndex = (value: unknown): TransferIndex => {
  const [parts, warnings, display, assembly, scriptUses, layout, identity] = row(
    value,
    'a model index',
    7,
    4,
  );
  const sizes = new Map<string, number>();
  const partRefs = row(parts, 'index parts').map((entry): TransferPartRef => {
    const [sha256, size] = row(entry, 'a part reference', 2, 2);
    if (typeof sha256 !== 'string' || !DIGEST_PATTERN.test(sha256)) {
      throw invalid('transfer', 'part reference SHA-256 is not 64 lowercase hex digits');
    }
    if (typeof size !== 'number' || !Number.isSafeInteger(size) || size < 0) {
      throw invalid('transfer', 'part reference size is not a non-negative integer');
    }
    const existing = sizes.get(sha256);
    if (existing !== undefined && existing !== size) {
      throw invalid('transfer', `part ${sha256} size differs across index rows`);
    }
    sizes.set(sha256, size);
    return { sha256, size };
  });
  const tree = readAssembly(assembly);
  const uses = readScriptUses(scriptUses);
  const parsedLayout = readLayout(layout, partRefs.length);
  const validRow = (part: PartRevision) => {
    const n = parseFileLocalRow(part);
    return n !== null && n <= partRefs.length;
  };
  if (!tree.leaves.every((leaf) => validRow(leaf.part))) {
    throw invalid('transfer', 'index leaf references a missing part row');
  }
  if (uses && !uses.every((use) => validRow(use.part))) {
    throw invalid('transfer', 'index script use references a missing part row');
  }
  if (parsedLayout) {
    if (tree.retired.size > 0) {
      throw invalid('transfer', 'native leaf history in an authored index');
    }
    if (uses === undefined) {
      throw invalid('transfer', 'index layout requires script uses');
    }
  }
  return {
    parts: partRefs,
    identities: readIdentities(identity, partRefs.length),
    warnings: rows(warnings, (w) => String(w)),
    display: asDisplay(display),
    tree,
    scriptUses: uses,
    layout: parsedLayout,
  };
};

/** One part file of a split model, with `ownership.part` set to file-local row 1 and its slot row. */
const asPartFile = (file: Row): { part: TransferPart; slots: TransferPartSlots | null } => {
  const [, rawPart, rawSlots] = row(file, 'a part file', 3, 2);
  const part = asBody(rawPart);
  if (part.ownership.part !== fileLocalPartRevision(1)) {
    throw invalid('transfer', 'part file ownership must be file-local row 1');
  }
  const slots = rawSlots === null || rawSlots === undefined ? null : readPartSlots(rawSlots);
  return { part, slots };
};

async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const input =
    bytes.buffer instanceof ArrayBuffer
      ? new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength)
      : new Uint8Array(bytes);
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', input));
  return Array.from(digest, (byte) => byte.toString(16).padStart(2, '0')).join('');
}

/**
 * Joins a split model `Index` and its encoded `File::Part` files (by 64-hex SHA-256 digest) into a
 * `TransferModel`, matching Rust's `golf_transfer::join`.
 */
export async function joinTransfer(
  index: TransferIndex,
  partBytes: ReadonlyMap<string, Uint8Array> | Readonly<Record<string, Uint8Array>>,
): Promise<TransferModel> {
  const lookup = (sha: string): Uint8Array | undefined => {
    if (partBytes instanceof Map) return partBytes.get(sha);
    const record = partBytes as Readonly<Record<string, Uint8Array>>;
    return Object.hasOwn(record, sha) ? record[sha] : undefined;
  };
  const decoded = new Map<
    string,
    { size: number; part: TransferPart; slots: TransferPartSlots | null }
  >();
  const parts: TransferPart[] = [];
  const rowSlots: Array<TransferPartSlots | null> = [];
  for (let i = 0; i < index.parts.length; i += 1) {
    const entry = index.parts[i];
    let cached = decoded.get(entry.sha256);
    if (!cached) {
      const raw = lookup(entry.sha256);
      if (!(raw instanceof Uint8Array)) {
        throw invalid('transfer', `missing part ${entry.sha256}`);
      }
      if (raw.byteLength !== entry.size) {
        throw invalid(
          'transfer',
          `part ${entry.sha256} size does not match (expected ${entry.size}, got ${raw.byteLength})`,
        );
      }
      const actual = await sha256Hex(raw);
      if (actual !== entry.sha256) {
        throw invalid('transfer', `part ${entry.sha256} SHA-256 does not match`);
      }
      const file = readTransfer(raw);
      if (file.kind !== 'part') {
        throw invalid('transfer', `part ${entry.sha256} is not a part file`);
      }
      cached = { size: raw.byteLength, part: file.part, slots: file.slots };
      decoded.set(entry.sha256, cached);
    } else if (cached.size !== entry.size) {
      throw invalid(
        'transfer',
        `part ${entry.sha256} size does not match (expected ${entry.size}, got ${cached.size})`,
      );
    }
    // Rows with the same SHA-256 share cached read-only part tables (vertices, edges, faces,
    // marks, threads); only the top-level part object and `ownership` are copied per row.
    parts.push({
      ...cached.part,
      ownership: {
        ...cached.part.ownership,
        part: fileLocalPartRevision(i + 1),
      },
    });
    rowSlots.push(cached.slots);
  }
  let scriptSlots: TransferPartSlots[] | undefined;
  if (index.parts.length === 0) {
    scriptSlots = index.scriptUses !== undefined ? [] : undefined;
  } else if (rowSlots.every((slot): slot is TransferPartSlots => slot !== null)) {
    if (index.scriptUses === undefined) {
      throw invalid('transfer', 'part slots require script uses');
    }
    scriptSlots = rowSlots.map((slot) => [[...slot[0]], [...slot[1]], [...slot[2]]]);
  } else if (rowSlots.every((slot) => slot === null)) {
    scriptSlots = undefined;
  } else {
    throw invalid('transfer', 'part files disagree on whether slot rows are present');
  }
  return project(
    {
      parts,
      identities: bindIdentities(parts, index.identities),
      layout: index.layout,
      tree: index.tree,
      scriptUses: index.scriptUses,
      ...(scriptSlots !== undefined ? { scriptSlots } : {}),
    },
    index.display,
    [...index.warnings],
  );
}
const asOccurrences = (value: unknown): OccurrenceChange | null => {
  if (value == null) return null;
  const [root, sourceParts, targetParts, added, leaves, nodes, steps, authoring] = row(
    value,
    'assembly change',
    8,
    7,
  );
  return {
    sourceRoot: asOccurrenceId(root),
    sourceParts,
    targetParts,
    added: row(added, 'added parts').map(asBody),
    authoring,
    leaves,
    nodes,
    steps,
  };
};
const asChange = (value: unknown): TransferChange => {
  const [bodies, record, occurrences] = row(value, 'a change', 3, 1);
  return {
    occurrences: asOccurrences(occurrences),
    bodies: rows(bodies, (c) => {
      const [removed, added, faceColours, rename, versions, identity] = row(
        c,
        'a part change',
        6,
        5,
      );
      const [, , vertices, edges, faces, threads, notes] = row(removed, 'the records removed', 7);
      return {
        identity: identity == null ? undefined : readIdentities([identity], 1)?.[0],
        versions: row(versions, 'part versions', 4, 4),
        removed: {
          vertices: rows(vertices, asId),
          edges: rows(edges, asId),
          faces: rows(faces, asId),
          threads: rows(threads, asId),
          notes: rows(notes, asId),
        },
        added: asBody(added),
        faceColours: rows(faceColours, (pair) => {
          const [id, colour] = row(pair, 'a face colour', 2);
          return [asId(id), asColour(colour)];
        }),
        rename:
          rename == null ? null : (row(rename, 'a rename', 2) as [string | null, string | null]),
      };
    }),
    record: asRecord(record),
  };
};
const asRecord = (value: unknown): TransferChange['record'] => {
  if (value === null || value === undefined) return null;
  const [made, changed, removed] = row(value, 'a record', 5) as string[][];
  return { made, changed, removed };
};

/** The file; throws when it is not a transfer file of this version. */
export function readTransfer(bytes: Uint8Array): TransferFile {
  if (!isTransfer(bytes)) {
    throw invalid('transfer', 'not a transfer file');
  }
  const version = bytes[8] | (bytes[9] << 8);
  if (version >= 2 && version < TRANSFER_VERSION) {
    throw invalid(
      'transfer',
      `version ${version} came from an older golf-live; rerun the script or re-export the model with the current tool`,
    );
  }
  if (version !== TRANSFER_VERSION) {
    throw invalid('transfer', `version ${version}; this viewer reads version ${TRANSFER_VERSION}`);
  }
  const file = decode(bytes.subarray(10));
  if (Array.isArray(file) && file[0] === 'model') return { kind: 'model', model: asModel(file[1]) };
  if (Array.isArray(file) && file[0] === 'index') return { kind: 'index', index: asIndex(file[1]) };
  if (Array.isArray(file) && file[0] === 'part') return { kind: 'part', ...asPartFile(file) };
  if (Array.isArray(file) && file[0] === 'change')
    return { kind: 'change', change: asChange(file[1]) };
  throw invalid('transfer', 'unknown transfer file kind');
}

/** An id as scripts and `inspect` write it, such as `Face(3v1)`. */
export function idText(
  kind: 'Vertex' | 'Edge' | 'Face' | 'Shell' | 'Mark' | 'Thread' | 'Body' | 'FaceNote',
  id: Id,
): string {
  return `${kind}(${id.index}v${id.version})`;
}

/** A placement as a column-major 4x4 matrix. */
export function placementMatrix({ translation: [x, y, z], rotation: [qx, qy, qz, qw] }: Transform) {
  return [
    1 - 2 * (qy * qy + qz * qz),
    2 * (qx * qy + qz * qw),
    2 * (qx * qz - qy * qw),
    0,
    2 * (qx * qy - qz * qw),
    1 - 2 * (qx * qx + qz * qz),
    2 * (qy * qz + qx * qw),
    0,
    2 * (qx * qz + qy * qw),
    2 * (qy * qz - qx * qw),
    1 - 2 * (qx * qx + qy * qy),
    0,
    x,
    y,
    z,
    1,
  ];
}

function multiply(a: number[], b: number[], path: string): number[] {
  const out = new Array<number>(16).fill(0);
  for (let column = 0; column < 4; column += 1) {
    for (let row = 0; row < 4; row += 1) {
      for (let k = 0; k < 4; k += 1) {
        out[column * 4 + row] += a[k * 4 + row] * b[column * 4 + k];
      }
    }
  }
  if (!out.every(Number.isFinite)) throw invalid('transfer', `world placement overflow at ${path}`);
  return out;
}

/** A transfer colour's RGB components are in the range 0–1; alpha is not drawn yet. */
export function fileColor(colour: Colour | null | undefined): string {
  if (!colour) return '';
  const [r, g, b] = colour.rgb;
  return parseColor({ r, g, b }, 'model colour', CSS_COLORS);
}

/** The file colours for each occurrence, from the part, body and individual faces. */
export function instanceColours(
  model: TransferModel,
  placed: TransferInstance[],
): Map<string, { base: string; faces: Map<string, string> }> {
  return new Map(
    placed.map((instance) => {
      const body = model.bodies[instance.body];
      return [
        instance.name,
        {
          base: fileColor(instance.occurrence ?? body?.colour ?? instance.colour),
          faces: new Map(
            (body?.faces ?? [])
              .filter((face) => face.colour != null && face.mesh != null)
              .map((face) => [idText('Face', face.id), fileColor(face.colour)]),
          ),
        },
      ] as const;
    }),
  );
}

/**
 * Each mark's line, on the face its row names; `faces` are this body's, by table index. A mark the
 * file has no line for is left out.
 */
export function markLines(rows: TransferFaceMarks[], faces: TransferFace[]): EdgeLine[] {
  return rows.flatMap((row) => {
    const id = typeof row.face === 'number' ? faces[row.face]?.id : row.face.id;
    if (!id) throw invalid('transfer', 'marks refer to a missing face');
    const face = idText('Face', id);
    return row.marks.flatMap((mark) =>
      mark.line ? [{ id: idText('Mark', mark.id), points: mark.line, vertices: [], face }] : [],
    );
  });
}

/** How many straight pieces each of a thread's end circles is drawn as. */
const THREAD_CIRCLE_PIECES = 64;

/** A thread row's face ids; `faces` are this body's, by table index. */
function threadFaces(thread: TransferThread, faces: TransferFace[]): string[] {
  return thread.faces.map((face) => {
    const id = typeof face === 'number' ? faces[face]?.id : face.id;
    if (!id) throw invalid('transfer', 'a thread refers to a missing face');
    return idText('Face', id);
  });
}

/**
 * The circles that draw each thread's ends as a drawing does, in the part's frame: at the other
 * diameter (the minor on a shaft, the major in a hole) at each end of where the thread is now.
 * Each is drawn as a mark is, on the thread's first face; `faces` are this body's, by table index.
 * Its id is the thread's with `/0` or `/1`, and `record` is the thread's id, which picks and
 * highlights use.
 */
export function threadLines(rows: TransferThread[], faces: TransferFace[]): EdgeLine[] {
  return rows.flatMap((thread) => {
    const [face] = threadFaces(thread, faces);
    if (!face) throw invalid('transfer', 'a thread has no faces');
    const record = idText('Thread', thread.id);
    const radius = (thread.side === 'external' ? thread.minor : thread.major) / 2;
    return thread.extent.map((z, n) => ({
      id: `${record}/${n}`,
      record,
      points: circle(thread.frame, radius, z),
      vertices: [],
      face,
    }));
  });
}

/**
 * Each thread as its faces are shaded, in the part's frame (`ThreadShade`); `faces` are this
 * body's, by table index.
 */
export function threadShades(rows: TransferThread[], faces: TransferFace[]): ThreadShade[] {
  return rows.map((thread) => ({
    id: idText('Thread', thread.id),
    faces: threadFaces(thread, faces),
    origin: [...thread.frame.translation],
    axis: turn(thread.frame, [0, 0, 1]),
    x: turn(thread.frame, [1, 0, 0]),
    pitch: thread.pitch,
    starts: thread.starts,
    leftHand: thread.hand === 'left',
    phase: thread.phase,
    extent: thread.extent,
    external: thread.side === 'external',
  }));
}

/** `[x, y, z]` turned by `frame`'s rotation, a unit quaternion: p + 2w(q × p) + 2 q × (q × p). */
function turn(frame: Transform, [x, y, z]: number[]): number[] {
  const [qx, qy, qz, qw] = frame.rotation;
  const cx = qy * z - qz * y;
  const cy = qz * x - qx * z;
  const cz = qx * y - qy * x;
  return [
    x + 2 * (qw * cx + qy * cz - qz * cy),
    y + 2 * (qw * cy + qz * cx - qx * cz),
    z + 2 * (qw * cz + qx * cy - qy * cx),
  ];
}

/** A circle of `radius` about the z axis of `frame`, at `z` along it, as a closed polyline. */
function circle(frame: Transform, radius: number, z: number): Float32Array {
  const [tx, ty, tz] = frame.translation;
  const points = new Float32Array((THREAD_CIRCLE_PIECES + 1) * 3);
  for (let i = 0; i <= THREAD_CIRCLE_PIECES; i++) {
    const angle = (2 * Math.PI * (i % THREAD_CIRCLE_PIECES)) / THREAD_CIRCLE_PIECES;
    const [x, y, w] = turn(frame, [radius * Math.cos(angle), radius * Math.sin(angle), z]);
    points.set([tx + x, ty + y, tz + w], i * 3);
  }
  return points;
}

/** A placed use of a part, named as the kernel names it when it loads the file. */
export type TransferInstance = {
  occurrenceRef?: OccurrenceRef;
  ownerKey?: string;
  leaf?: string;
  part: number;
  occurrence?: Colour | null;
  name: string;
  body: number;
  location: number[];
  partToWorld?: number[];
  bodyToPart?: number[];
  colour?: Colour | null;
  group?: string;
  groups: string[];
  groupRefs: string[];
};

/** One placed use of a part row in a split transfer index. */
export type TransferPartUse = {
  /** Part-to-world 4x4 matrix in column order (excluding per-body placement). */
  matrix: number[];
  /** Node paths (`/${i}`) of the body instances that belong to this placement, in leaf order. */
  paths: string[];
};

/**
 * The placements of each part row in `file`, in `assembly.leaves` order, grouped by occurrence.
 * Built from `joinTransfer`'s `file_local(row + 1)` part revisions and each placement's
 * `partToWorld` matrix (excluding `bodyToPart`).
 */
export function indexPartUses(
  file: TransferModel,
  placed: readonly TransferInstance[],
  rowCount: number,
): TransferPartUse[][] {
  const rows: TransferPartUse[][] = Array.from({ length: rowCount }, () => []);
  const byLeaf = new Map<string, { path: string; instance: TransferInstance }>();
  placed.forEach((instance, i) => {
    if (instance.leaf !== undefined) byLeaf.set(instance.leaf, { path: `/${i}`, instance });
  });
  const groups = new Map<string, TransferPartUse>();
  for (const leaf of file.source.tree.leaves) {
    const rowNumber = parseFileLocalRow(leaf.part);
    if (rowNumber === null || rowNumber > rowCount) continue;
    const found = byLeaf.get(leaf.key);
    if (!found) continue;
    const rowIndex = rowNumber - 1;
    const ref = found.instance.occurrenceRef;
    const groupKey = ref
      ? `${rowIndex}\u0000${JSON.stringify([ref.root, ref.path])}`
      : `${rowIndex}\u0000leaf\u0000${leaf.key}`;
    let entry = groups.get(groupKey);
    if (!entry) {
      entry = {
        matrix: [...(found.instance.partToWorld ?? found.instance.location)],
        paths: [],
      };
      groups.set(groupKey, entry);
      rows[rowIndex].push(entry);
    }
    entry.paths.push(found.path);
  }
  return rows;
}

/** A free part name, using its one-based position when unnamed. */
export function instanceName(
  own: string | undefined,
  names: readonly string[],
  base = 'part',
): string {
  const wanted = own || `${base}-${names.length + 1}`;
  let unique = wanted;
  for (let n = 2; names.includes(unique); n += 1) {
    unique = `${wanted}_${n}`;
  }
  return unique;
}

/**
 * Every instance of the tree, depth first, placed in the model's frame, each named by its part with
 * `_2`, `_3` and on added to repeated names, as the kernel's `load` names them.
 */
export function instances(model: TransferModel): TransferInstance[] {
  const out: TransferInstance[] = [];
  const names: string[] = [];
  const walk = (
    node: TransferNode,
    frame: number[],
    groups: string[],
    groupRefs: string[],
    path: string,
    occurrencePath: readonly string[],
    inherited?: Colour | null,
  ) => {
    const ancestor = node.colour ?? inherited;
    const location = multiply(frame, placementMatrix(node.placement), path);
    const part = node.part === null || node.part === undefined ? undefined : model.parts[node.part];
    const hops =
      node !== model.root && node.occurrenceId !== undefined
        ? [...occurrencePath, node.occurrenceId]
        : occurrencePath;
    if (part) {
      const bodyPlacement = model.bodies[part.body]?.placement;
      const bodyToPart = bodyPlacement && placementMatrix(bodyPlacement);
      const unique = instanceName(part.name, names);
      names.push(unique);
      out.push({
        leaf: node.leaf,
        ownerKey: node.ownerKey,
        occurrenceRef:
          model.root.occurrenceId === undefined
            ? undefined
            : Object.freeze({ root: model.root.occurrenceId, path: Object.freeze(hops) }),
        name: unique,
        part: node.part as number,
        occurrence: part.colour,
        body: part.body,
        location: bodyToPart ? multiply(location, bodyToPart, path) : location,
        partToWorld: bodyToPart && location,
        bodyToPart,
        colour: ancestor,
        group: groups[0],
        groups,
        groupRefs,
      });
    }
    // A node without a part below the root is a group.
    const inner = !part && node !== model.root ? [...groups, node.name] : groups;
    const refs = !part && node !== model.root ? [...groupRefs, path] : groupRefs;
    (node.children ?? []).forEach((child, index) => {
      walk(child, location, inner, refs, `${path}/${index}`, hops, ancestor);
    });
  };
  walk(
    model.root,
    placementMatrix({ translation: [0, 0, 0], rotation: [0, 0, 0, 1] }),
    [],
    [],
    '',
    [],
  );
  return out;
}

/** Identifies one drawn owner of a part occurrence across an assembly change. */
export function transferOwnerKey(
  instance: Pick<TransferInstance, 'occurrenceRef' | 'ownerKey' | 'leaf'>,
): string | undefined {
  const reference = instance.occurrenceRef;
  if (!reference) return instance.leaf;
  if (instance.ownerKey === undefined) return undefined;
  // Native trees can explicitly repeat one owner within a placement. Native leaf keys
  // distinguish those rows and survive a one-to-one owner update.
  const key = instance.leaf && /^\[\d+,\d+\]$/.test(instance.leaf) ? instance.leaf : undefined;
  return JSON.stringify([reference.root, reference.path, instance.ownerKey, key]);
}

function faceMesh(face: TransferFace, edges: TransferEdge[]): FaceMesh | undefined {
  if (!face.mesh?.triangles.length) {
    return undefined;
  }
  const edgeId = (reference: Reference) => {
    const id = typeof reference === 'number' ? edges[reference]?.id : reference.id;
    if (!id) throw invalid('transfer', `face edge ${JSON.stringify(reference)} names no edge`);
    return idText('Edge', id);
  };
  const { positions, normals, triangles } = face.mesh;
  // A flat face's one normal is every point's.
  const each =
    normals.length === 3 && positions.length > 3
      ? Float32Array.from({ length: positions.length }, (_, i) => normals[i % 3])
      : normals;
  return {
    id: idText('Face', face.id),
    edges: (face.edges ?? []).map(edgeId),
    positions,
    normals: each,
    triangles,
    ...(face.surface ? { surface: face.surface } : {}),
  };
}

/**
 * A face's surface as the surface grid look follows it: a row of the part's surface table
 * (`[id, [kind, ...sizes]]`), placed. A plane is the placed xy plane; a turned surface turns about
 * the placed z axis. Other surfaces, and a row the file does not hold, give none.
 */
function surfaceFrame(entry: unknown, placement: Transform): SurfaceFrame | undefined {
  if (!Array.isArray(entry) || !Array.isArray(entry[1])) return undefined;
  const [kind, a, b] = entry[1] as [unknown, number, number];
  const m = placementMatrix(placement);
  const frame = { origin: m.slice(12, 15), x: m.slice(0, 3), z: m.slice(8, 11) };
  const size = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : undefined);
  switch (kind) {
    case 'plane':
      return { kind: 'plane', ...frame };
    case 'cylinder':
      return size(a) === undefined ? undefined : { kind: 'cylinder', ...frame, radius: a };
    case 'cone':
      return size(a) === undefined || size(b) === undefined
        ? undefined
        : { kind: 'cone', ...frame, radius: a, halfAngle: b };
    case 'sphere':
      return size(a) === undefined ? undefined : { kind: 'sphere', ...frame, radius: a };
    case 'torus':
      return size(a) === undefined || size(b) === undefined
        ? undefined
        : { kind: 'torus', ...frame, radius: a, minorRadius: b };
    case 'revolution':
      return { kind: 'revolved', ...frame };
    default:
      return undefined;
  }
}

/** Each edge's line, with its vertices' ids; `vertices` are this body's, by table index. */
function edgeLines(edges: TransferEdge[], vertices: TransferVertex[]): EdgeLine[] {
  const vertex = (r: Reference) => {
    const id = typeof r === 'number' ? vertices[r]?.id : r.id;
    if (!id) {
      throw invalid('transfer', `edge end ${JSON.stringify(r)} names no vertex`);
    }
    return idText('Vertex', id);
  };
  return edges
    .filter((e) => e.line)
    .map((e) => ({
      id: idText('Edge', e.id),
      points: e.line?.points ?? new Float32Array(),
      vertices: e.ends.map(vertex),
    }));
}

function bounds(faces: FaceMesh[], other: Float32Array[] = []): { min: number[]; max: number[] } {
  const min = [Infinity, Infinity, Infinity];
  const max = [-Infinity, -Infinity, -Infinity];
  for (const positions of [...faces.map((face) => face.positions), ...other]) {
    for (let i = 0; i < positions.length; i += 3) {
      for (let k = 0; k < 3; k += 1) {
        min[k] = Math.min(min[k], positions[i + k]);
        max[k] = Math.max(max[k], positions[i + k]);
      }
    }
  }
  return min[0] <= max[0] ? { min, max } : { min: [0, 0, 0], max: [0, 0, 0] };
}

/** Resolve a face against its occurrence, part definition and owning body. */
export function faceIdentity(file: TransferModel, path: string, face: string): FaceIdentity | null {
  const index = /^\/(0|[1-9]\d*)$/.exec(path);
  const use = index && instances(file)[Number(index[1])];
  if (!use?.leaf) return null;
  const leaf = file.source.tree.leaves.find((row) => row.key === use.leaf);
  const indexOfPart = file.source.parts.findIndex((row) => row.ownership.part === leaf?.part);
  const part = file.source.parts[indexOfPart];
  const ids = file.source.identities?.[indexOfPart];
  const record = ids?.stable.get(face) ?? face;
  if (
    !part ||
    !leaf ||
    !file.bodies[use.body]?.faces?.some((row) => idText('Face', row.id) === record)
  )
    return null;
  return {
    path,
    face,
    leaf: use.leaf,
    occurrenceRef: use.occurrenceRef,
    part: ids?.revision ?? part.ownership.part,
    body: leaf.body,
  };
}

/** The scene's events for a model file: its tree, and each instance's whole body. */
export function modelEvents(
  model: string,
  file: TransferModel,
): { nodes: TreeNodeData[]; bodies: BodyChanges[]; instances: TransferInstance[] } {
  const placed = instances(file);
  const shared = new Map<number, string>();
  // Uses of one body share its drawing.
  const geometry = placed.filter((use) => {
    if (shared.has(use.body)) return false;
    shared.set(use.body, use.name);
    return true;
  });
  const nodes = placed.map(
    (instance, i): TreeNodeData => ({
      path: `/${i}`,
      name: instance.name,
      kind: 'instance',
      parent: '',
      part: shared.get(instance.body) ?? instance.name,
      location: instance.location,
      partToWorld: instance.partToWorld,
      bodyToPart: instance.bodyToPart,
      group: instance.group,
      groups: instance.groups,
      groupRefs: instance.groupRefs,
      leaf: instance.leaf,
      occurrenceRef: instance.occurrenceRef,
      ownerKey: instance.ownerKey,
      body: instance.body,
    }),
  );
  const bodies = geometry.map((instance) => {
    const body = file.bodies[instance.body];
    if (!body) {
      throw invalid(
        'transfer',
        `${instance.name} names body ${instance.body} of ${file.bodies.length}`,
      );
    }
    const faces = (body.faces ?? [])
      .map((face) => faceMesh(face, body.edges ?? []))
      .filter((f) => f !== undefined);
    const unmeshed = (body.faces ?? []).length - faces.length;
    const edges = [
      ...edgeLines(body.edges ?? [], body.vertices ?? []),
      ...markLines(body.marks ?? [], body.faces ?? []),
      ...threadLines(body.threads ?? [], body.faces ?? []),
    ];
    // A point wireframe has its one vertex and no other topology.
    const points =
      !body.edges?.length && !body.faces?.length
        ? (body.vertices ?? []).map((v) => ({
            id: idText('Vertex', v.id),
            position: new Float32Array(v.point),
          }))
        : [];
    return {
      model,
      body: instance.name,
      whole: true,
      faces,
      removedFaces: [],
      edges,
      points,
      threads: threadShades(body.threads ?? [], body.faces ?? []),
      removedEdges: [],
      bounds: bounds(faces, [...edges.map((e) => e.points), ...points.map((p) => p.position)]),
      closed: body.closed === true,
      openings: body.closed ? meshOpenings(faces) : new Float32Array(),
      warnings: unmeshed > 0 ? [`${unmeshed} faces of ${instance.name} have no mesh`] : [],
    } satisfies BodyChanges;
  });
  return { nodes, bodies, instances: placed };
}
