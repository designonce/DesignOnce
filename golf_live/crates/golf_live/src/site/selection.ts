// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0
import { env } from "cloudflare:workers";
import { jsonResponse, readBoundedBytes, verifyWriteKey } from "../_golf/auth";

const MAX_SELECTION_BYTES = 1_048_576;
const MAX_SELECTION_ENTRIES = 4096;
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
function valid(value: unknown): boolean {
  if (!object(value) || value.format !== 4 || !text(value.generation) ||
      !(value.version === null || uint(value.version)) || !uint(value.at) ||
      !uint(value.omitted) || !uint(value.unsupported) || !Array.isArray(value.groups) ||
      value.groups.length > 3 || !object(value.tree) ||
      Object.keys(value.tree).sort().join(',') !== 'hidden,selected' ||
      !(value.tree.selected === null || target(value.tree.selected)) ||
      !Array.isArray(value.tree.hidden) || !value.tree.hidden.every(target) ||
      !(value.revisions === null || revision(value.revisions))) return false;
  const count = Number(value.tree.selected !== null) + Number(value.revisions !== null) + value.tree.hidden.length +
    value.groups.reduce((sum: number, group: unknown) => sum + (object(group) &&
      Array.isArray(group.faces) && Array.isArray(group.references) ?
      group.faces.reduce((total: number, face: unknown) => total + (object(face) && Array.isArray(face.ids) ? face.ids.length : 0), 0) + group.references.length : 0), 0);
  if (count > MAX_SELECTION_ENTRIES) return false;
  const colours = new Set();
  return value.groups.every((group: unknown) => {
    if (!object(group) || !['orange', 'green', 'blue'].includes(group.colour as string) ||
        !Array.isArray(group.faces) || !Array.isArray(group.references) || colours.has(group.colour)) return false;
    colours.add(group.colour);
    return group.faces.every((face: unknown) => object(face) &&
      Object.keys(face).every(key => ['artifact', 'fingerprint', 'occurrence', 'part', 'ids'].includes(key)) &&
      text(face.part) && (('artifact' in face) === ('fingerprint' in face)) &&
      (('artifact' in face) === ('occurrence' in face)) &&
      (!('artifact' in face) || text(face.artifact) && text(face.fingerprint) && text(face.occurrence)) &&
      Array.isArray(face.ids) && face.ids.length > 0 && face.ids.every((pick: unknown) =>
        object(pick) && Object.keys(pick).every(key => ['id', 'instance'].includes(key)) &&
        text(pick.id) && (!('instance' in pick) || text(pick.instance)))) &&
      group.references.every(reference);
  });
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
    return jsonResponse({ error: 'golf selection requires format 4; reload the page to replace an older selection' }, 409);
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
  if (object(value) && value.format !== 4) {
    return jsonResponse({ error: 'golf selection requires format 4; reload the page to replace an older selection' }, 400);
  }
  if (value !== null && !valid(value)) {
    return jsonResponse({ error: "selection requires a valid format 4 record or null" }, 400);
  }
  const at = Date.now();
  await env.DB.prepare(
    "INSERT INTO golf_selection (id, value, at) VALUES (1, ?1, ?2) ON CONFLICT(id) DO UPDATE SET value = excluded.value, at = excluded.at",
  ).bind(JSON.stringify(value), at).run();
  return jsonResponse({ ok: true });
}
