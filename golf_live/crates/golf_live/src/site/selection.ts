// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0
import { env } from "cloudflare:workers";
import { jsonResponse, readBoundedBytes, verifyWriteKey } from "../_golf/auth";

const MAX_SELECTION_BYTES = 1_048_576;

export async function GET(request: Request): Promise<Response> {
  const denied = await verifyWriteKey(request);
  if (denied) return denied;
  if (!env.DB) return jsonResponse({ error: "D1 binding DB is not configured" }, 503);
  const row = await env.DB.prepare("SELECT value, at FROM golf_selection WHERE id = 1")
    .first<{ value: string; at: number }>();
  return jsonResponse({ golf_selection: row ? JSON.parse(row.value) : null, at: row?.at ?? 0 });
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
  if (value !== null && typeof value === 'object' && !Array.isArray(value) &&
      (value as { format?: unknown }).format === 1) {
    return jsonResponse({ error: 'golf selection format 1 is no longer read; reload the page' }, 400);
  }
  if (value !== null && (typeof value !== "object" || Array.isArray(value) ||
      (value as { format?: unknown }).format !== 2 ||
      typeof (value as { generation?: unknown }).generation !== "string" ||
      !Number.isSafeInteger((value as { at?: unknown }).at))) {
    return jsonResponse({ error: "selection requires format 2" }, 400);
  }
  const at = Date.now();
  await env.DB.prepare(
    "INSERT INTO golf_selection (id, value, at) VALUES (1, ?1, ?2) ON CONFLICT(id) DO UPDATE SET value = excluded.value, at = excluded.at",
  ).bind(JSON.stringify(value), at).run();
  return jsonResponse({ ok: true });
}
