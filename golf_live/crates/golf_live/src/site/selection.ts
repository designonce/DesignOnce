// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0
import { env } from "cloudflare:workers";
import { jsonResponse, readBoundedBytes, verifyWriteKey } from "../_golf/auth";

const MAX_SELECTION_BYTES = 1_048_576;
const MAX_SELECTION_ENTRIES = 4096;
const MAX_SELECTION_SECTIONS = 8;
const MAX_SECTION_NAME_BYTES = 64;
// Rounding allowance for the squared length of a serialized unit normal.
const SELECTION_NORMAL_ROUNDING = 1e-12;
const encoder = new TextEncoder();
const object = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value);
const text = (value: unknown) => typeof value === 'string' && value.length > 0;
const uint = (value: unknown) => Number.isSafeInteger(value) && Number(value) >= 0;
function target(value: unknown): boolean {
  if (!object(value) || Object.keys(value).some(key =>
    !['artifact', 'report', 'overlay', 'fingerprint', 'model', 'occurrence', 'part', 'instance'].includes(key))) return false;
  const artifact = text(value.artifact);
  const overlay = text(value.report) && text(value.overlay);
  return text(value.fingerprint) && text(value.model) && artifact !== overlay &&
    (artifact ? !('report' in value) && !('overlay' in value) : !('artifact' in value)) &&
    ['occurrence', 'part', 'instance'].every(key => !(key in value) || text(value[key]));
}
function reference(value: unknown): boolean {
  if (!object(value) || !text(value.name) ||
      ('on' in value && (!object(value.on) || !['part', 'id', 'instance'].every(key => text(value.on[key]))))) return false;
  const vector = (key: string) => Array.isArray(value[key]) && (value[key] as unknown[]).length === 3 &&
    (value[key] as unknown[]).every(item => typeof item === 'number' && Number.isFinite(item));
  switch (value.kind) {
    case 'point': return vector('at');
    case 'line': return text(value.from) && text(value.to);
    case 'axis': return vector('anchor') && vector('direction');
    case 'plane': return vector('origin') && vector('normal');
    default: return false;
  }
}
function revision(value: unknown): boolean {
  return object(value) && Object.keys(value).every(key =>
    ['report', 'from', 'to', 'fraction', 'faceSharing'].includes(key)) &&
    text(value.report) && text(value.from) && text(value.to) &&
    typeof value.fraction === 'number' && Number.isFinite(value.fraction) &&
    value.fraction >= 0 && value.fraction <= 1 &&
    (value.from === value.to ? value.fraction === 0 : value.fraction > 0 && value.fraction < 1) &&
    (!('faceSharing' in value) || value.faceSharing === 'unsupported');
}
function sections(value: unknown): boolean {
  if (!Array.isArray(value) || value.length > MAX_SELECTION_SECTIONS) return false;
  const names = new Set<string>();
  return value.every(section => {
    if (!object(section) || Object.keys(section).sort().join(',') !== 'by,name,on,plane' ||
        typeof section.name !== 'string' || !section.name || section.name.startsWith('__') ||
        encoder.encode(section.name).length > MAX_SECTION_NAME_BYTES || names.has(section.name) ||
        typeof section.on !== 'boolean' ||
        (section.name === 'user' ? section.by !== 'user' : section.by !== 'agent' || !section.on) ||
        !Array.isArray(section.plane) || section.plane.length !== 4 ||
        !section.plane.every(n => typeof n === 'number' && Number.isFinite(n))) return false;
    names.add(section.name);
    const [x, y, z] = section.plane;
    return Math.abs(x * x + y * y + z * z - 1) <= SELECTION_NORMAL_ROUNDING;
  });
}
function valid(value: unknown): boolean {
  if (!object(value) || Object.keys(value).sort().join(',') !==
      'at,format,generation,groups,omitted,revisions,sections,tree,unsupported,version' ||
      value.format !== 6 || !text(value.generation) || !sections(value.sections) ||
      !(value.version === null || uint(value.version)) || !uint(value.at) ||
      !uint(value.omitted) || !uint(value.unsupported) || !Array.isArray(value.groups) ||
      value.groups.length > 3 || !object(value.tree) ||
      Object.keys(value.tree).sort().join(',') !== 'hidden,selected' ||
      !(value.tree.selected === null || target(value.tree.selected)) ||
      !Array.isArray(value.tree.hidden) || !value.tree.hidden.every(target) ||
      !(value.revisions === null || revision(value.revisions))) return false;
  const count = Number(value.tree.selected !== null) + Number(value.revisions !== null) + value.tree.hidden.length +
    (value.sections as unknown[]).length +
    value.groups.reduce((sum: number, group: unknown) => sum + (object(group) &&
      Array.isArray(group.entities) && Array.isArray(group.references) ?
      group.entities.reduce((total: number, face: unknown) => total + (object(face) && Array.isArray(face.ids) ? face.ids.length : 0), 0) + group.references.length : 0), 0);
  if (count > MAX_SELECTION_ENTRIES) return false;
  const colours = new Set();
  return value.groups.every((group: unknown) => {
    if (!object(group) || !['orange', 'green', 'blue'].includes(group.colour as string) ||
        !Array.isArray(group.entities) || !Array.isArray(group.references) || colours.has(group.colour)) return false;
    colours.add(group.colour);
    return group.entities.every((face: unknown) => object(face) &&
      Object.keys(face).every(key => ['artifact', 'fingerprint', 'occurrence', 'part', 'ids'].includes(key)) &&
      text(face.part) && (('artifact' in face) === ('fingerprint' in face)) &&
      (('artifact' in face) === ('occurrence' in face)) &&
      (!('artifact' in face) || text(face.artifact) && text(face.fingerprint) && text(face.occurrence)) &&
      Array.isArray(face.ids) && face.ids.length > 0 && face.ids.every((pick: unknown) =>
        object(pick) && Object.keys(pick).every(key => ['id', 'instance','selection','scope'].includes(key)) &&
        validEntity(face,pick) &&
        text(pick.id) && (!('instance' in pick) || text(pick.instance)))) &&
      group.references.every(reference);
  });
}

function validEntity(face: Record<string,unknown>,pick: Record<string,unknown>):boolean {
  if (!text(pick.id)) return false;
  if (pick.selection === undefined) return pick.scope === 'local' || (pick.scope === undefined && !String(pick.id).includes('#'));
  const s = pick.selection;
  const ref = (r:unknown) => r == null || (object(r) && text(r.root) && Array.isArray(r.path) && r.path.every(text));
  return pick.scope === undefined && object(s) && s.schema === 'golf.selection.v1' && text(face.artifact) &&
    s.model === face.artifact && s.fingerprint === face.fingerprint && s.id === pick.id &&
    text(s.definition) && ref(s.occurrence) && ref(s.assembly_occurrence) &&
    Object.keys(s).every(key => ['schema','model','fingerprint','definition','id','occurrence','assembly_occurrence'].includes(key));
}

export async function GET(request: Request): Promise<Response> {
  const denied = await verifyWriteKey(request);
  if (denied) return denied;
  if (!env.DB) return jsonResponse({ error: "D1 binding DB is not configured" }, 503);
  const row = await env.DB.prepare("SELECT value, at FROM golf_selection WHERE id = 1")
    .first<{ value: string; at: number }>();
  const value: unknown = row ? JSON.parse(row.value) : null;
  if (value !== null && !valid(value)) {
    await env.DB.prepare('DELETE FROM golf_selection WHERE id = 1').bind().run();
    return jsonResponse({ error: object(value) && value.format === 6
      ? 'selection requires a valid format 6 record or null'
      : 'golf selection requires format 6; reload the page to replace an older selection' }, 409);
  }
  return jsonResponse({ golf_selection: value, at: row?.at ?? 0 });
}

export async function POST(request: Request): Promise<Response> {
  if (request.headers.get("Origin") !== new URL(request.url).origin ||
      request.headers.get("Sec-Fetch-Site") !== "same-origin") {
    await request.body?.cancel().catch(() => {});
    return jsonResponse({ error: "selection requires a same-origin page" }, 403);
  }
  if (!env.DB) return jsonResponse({ error: "D1 binding DB is not configured" }, 503);
  const bytes = await readBoundedBytes(request, MAX_SELECTION_BYTES);
  if (bytes instanceof Response) return jsonResponse({ error: "selection body too large" }, 400);
  let value: unknown;
  try {
    value = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(bytes));
  } catch {
    return jsonResponse({ error: "selection body must be valid JSON" }, 400);
  }
  if (value !== null && (!object(value) || value.format !== 6)) {
    return jsonResponse({ error: 'golf selection requires format 6; reload the page to replace an older selection' }, 400);
  }
  if (value !== null && !valid(value)) {
    return jsonResponse({ error: "selection requires a valid format 6 record or null" }, 400);
  }
  const at = Date.now();
  await env.DB.prepare(
    "INSERT INTO golf_selection (id, value, at) VALUES (1, ?1, ?2) ON CONFLICT(id) DO UPDATE SET value = excluded.value, at = excluded.at",
  ).bind(JSON.stringify(value), at).run();
  return jsonResponse({ ok: true });
}
