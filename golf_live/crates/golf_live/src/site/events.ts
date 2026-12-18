// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0
import { env } from "cloudflare:workers";
import { jsonResponse, readBoundedBytes, sha256Hex, verifyWriteKey } from "../_golf/auth";

const MAX_EVENT_BYTES = 64 * 1024;
const MAX_LIMIT = 100;
/** The least time between two writes of when a page last polled. */
const PRESENCE_WRITE_INTERVAL_MS = 1000;

interface EventRow {
  cursor: number;
  event_id: string;
  schema: number;
  at: number;
  type: string;
  payload_json: string;
  payload_sha256?: string;
}

export async function GET(request: Request): Promise<Response> {
  if (!env.DB) {
    return jsonResponse({ error: "D1 binding DB is not configured" }, 503);
  }
  const url = new URL(request.url);
  // A golf page marks its polls with `page=1`; golf live and other readers do not. One row keeps
  // the time of the latest marked poll, which api/presence returns. A poll changes it only when
  // the stored time is more than a second old, so open pages write at most once a second. A
  // failed write does not stop the page reading its events.
  if (url.searchParams.get("page") === "1") {
    try {
      await env.DB.prepare(
        "INSERT INTO golf_presence (id, at) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET at = excluded.at WHERE golf_presence.at < excluded.at - ?2",
      )
        .bind(Date.now(), PRESENCE_WRITE_INTERVAL_MS)
        .run();
    } catch (error) {
      console.error("golf: could not record that a page is open", error);
    }
  }
  const afterRaw = Number(url.searchParams.get("after") ?? "0");
  const after = Number.isSafeInteger(afterRaw) && afterRaw >= 0 ? afterRaw : 0;
  const limitRaw = Number(url.searchParams.get("limit") ?? "50");
  const limit =
    Number.isSafeInteger(limitRaw) && limitRaw > 0 ? Math.min(limitRaw, MAX_LIMIT) : 50;

  const latest = url.searchParams.get("from") === "latest_snapshot" && after === 0;
  const checkpoint = latest
    ? await env.DB.prepare("SELECT cursor FROM golf_events WHERE type = 'state_changed' ORDER BY cursor DESC LIMIT 1").first<{ cursor: number }>()
    : null;
  const { results } = await env.DB.prepare(
    "SELECT cursor, event_id, schema, at, type, payload_json FROM golf_events WHERE cursor > ?1 ORDER BY cursor ASC LIMIT ?2",
  )
    .bind(checkpoint ? checkpoint.cursor - 1 : after, limit + 1)
    .all<EventRow>();

  const rows = results ?? [];
  const hasMore = rows.length > limit;
  const page = hasMore ? rows.slice(0, limit) : rows;
  const events = page.map((row) => {
    let data: unknown = {};
    try {
      data = JSON.parse(row.payload_json);
    } catch {
      data = {};
    }
    return {
      cursor: row.cursor,
      id: row.event_id,
      schema: row.schema,
      at: row.at,
      type: row.type,
      data,
    };
  });
  const cursor = events.length > 0 ? events[events.length - 1].cursor : after;
  const pose = url.searchParams.get("pose") === "1" ?
    await env.DB.prepare("SELECT generation, value FROM golf_pose WHERE id = 1").first<{generation:string;value:string}>() : null;
  return jsonResponse({ events, cursor, has_more: hasMore,
    ...(pose ? {pose:{generation:pose.generation,data:JSON.parse(pose.value)}} : {}) });

}

export async function POST(request: Request): Promise<Response> {
  const denied = await verifyWriteKey(request);
  if (denied) return denied;
  if (!env.DB) {
    return jsonResponse({ error: "D1 binding DB is not configured" }, 503);
  }
  const body = await readBoundedBytes(request, MAX_EVENT_BYTES);
  if (body instanceof Response) return body;

  let parsed: Record<string, unknown>;
  try {
    parsed = JSON.parse(new TextDecoder().decode(body)) as Record<string, unknown>;
  } catch {
    return jsonResponse({ error: "event body must be valid JSON" }, 400);
  }
  if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
    return jsonResponse({ error: "event body must be a JSON object" }, 400);
  }
  const eventId = typeof parsed.id === "string" ? parsed.id.trim() : "";
  const schema = typeof parsed.schema === "number" ? parsed.schema : 1;
  const at = typeof parsed.at === "number" && Number.isFinite(parsed.at) ? Math.trunc(parsed.at) : Math.trunc(Date.now() / 1000);
  const type = typeof parsed.type === "string" ? parsed.type.trim() : "";
  if (!eventId || eventId.length > 128) {
    return jsonResponse({ error: "event id must be a non-empty string up to 128 chars" }, 400);
  }
  if (schema !== 1) {
    return jsonResponse({ error: "unsupported event schema" }, 400);
  }
  if (!type || type.length > 64) {
    return jsonResponse({ error: "event type must be a non-empty string up to 64 chars" }, 400);
  }

  const payloadJson = JSON.stringify(parsed.data ?? {});
  if (type === "exploration_pose") {
    const counter = (parsed.data as {counter?:number})?.counter;
    if (!counter || !Number.isSafeInteger(counter) || counter < 1) return jsonResponse({error:"invalid pose counter"},400);
    await env.DB.prepare("INSERT INTO golf_pose (id,generation,counter,value) VALUES (1,?1,?2,?3) ON CONFLICT(id) DO UPDATE SET generation=excluded.generation,counter=excluded.counter,value=excluded.value WHERE golf_pose.generation != excluded.generation OR golf_pose.counter < excluded.counter")
      .bind(eventId,counter,payloadJson).run();
    return jsonResponse({ok:true,id:eventId});
  }
  const payloadSha256 = await sha256Hex(new TextEncoder().encode(payloadJson));

  await env.DB.prepare(
    "INSERT OR IGNORE INTO golf_events (event_id, schema, at, type, payload_json, payload_sha256) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
  )
    .bind(eventId, schema, at, type, payloadJson, payloadSha256)
    .run();

  const existing = await env.DB.prepare(
    "SELECT cursor, type, payload_sha256 FROM golf_events WHERE event_id = ?1",
  )
    .bind(eventId)
    .first<{ cursor: number; type: string; payload_sha256: string }>();

  if (!existing) {
    return jsonResponse({ error: "failed to store event" }, 500);
  }
  if (existing.type !== type || existing.payload_sha256 !== payloadSha256) {
    return jsonResponse({ error: "conflicting reuse of event id" }, 409);
  }
  return jsonResponse({ ok: true, id: eventId, cursor: existing.cursor });
}
