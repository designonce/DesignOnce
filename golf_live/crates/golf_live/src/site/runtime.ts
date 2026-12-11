// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0
import { env } from "cloudflare:workers";
import { jsonResponse, readBoundedBytes, verifyWriteKey } from "../_golf/auth";

export async function GET(request: Request): Promise<Response> {
  const denied = await verifyWriteKey(request);
  if (denied) return denied;
  if (!env.DB) return jsonResponse({ error: "D1 binding DB is not configured" }, 503);
  const row = await env.DB.prepare("SELECT value, at FROM golf_runtime WHERE id = 1")
    .first<{ value: string; at: number }>();
  const value = row ? JSON.parse(row.value) : null;
  return jsonResponse({ renderer_stage: value && { ...value.renderer, generation: value.generation,
    catalog_id: value.catalog_id, page: value.page, at: row?.at }, models: value?.models ?? null });
}

export async function POST(request: Request): Promise<Response> {
  if (request.headers.get("Origin") !== new URL(request.url).origin ||
      request.headers.get("Sec-Fetch-Site") !== "same-origin") {
    await request.body?.cancel().catch(() => {});
    return jsonResponse({ error: "runtime requires a same-origin page" }, 403);
  }
  if (!env.DB) return jsonResponse({ error: "D1 binding DB is not configured" }, 503);
  const bytes = await readBoundedBytes(request, 1_048_576);
  if (bytes instanceof Response) return jsonResponse({ error: "runtime body too large" }, 400);
  let value: any;
  try { value = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(bytes)); }
  catch { return jsonResponse({ error: "runtime body must be valid JSON" }, 400); }
  const renderer = value?.renderer;
  const valid = value?.action === 'project_display' &&
    typeof value.generation === 'string' && value.generation.length > 0 &&
    typeof value.page === 'string' && value.page.length > 0 && value.page.length <= 64 &&
    (value.catalog_id == null || typeof value.catalog_id === 'string') &&
    value.models && typeof value.models === 'object' && !Array.isArray(value.models) &&
    Object.values(value.models).every(v => typeof v === 'string' && /^[0-9a-f]{64}$/.test(v)) &&
    renderer && Object.keys(renderer).sort().join(',') === 'error,status' &&
    ((renderer.status === 'ready' && renderer.error === null) ||
      (renderer.status === 'failed' && typeof renderer.error === 'string' &&
       renderer.error.trim().length > 0 && new TextEncoder().encode(renderer.error).length <= 1024));
  if (!valid) return jsonResponse({ error: 'invalid renderer stage report' }, 400);
  const at = Date.now();
  await env.DB.prepare("INSERT INTO golf_runtime (id, value, at) VALUES (1, ?1, ?2) ON CONFLICT(id) DO UPDATE SET value = excluded.value, at = excluded.at")
    .bind(JSON.stringify(value), at).run();
  return jsonResponse({ ok: true });
}
