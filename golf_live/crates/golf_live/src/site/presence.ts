// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0
import { env } from "cloudflare:workers";
import { jsonResponse, verifyWriteKey } from "../_golf/auth";

// When a page last polled api/events, and the Worker's clock now, both in milliseconds. golf live
// compares the two, so the clocks of the two machines do not need to agree.
export async function GET(request: Request): Promise<Response> {
  const denied = await verifyWriteKey(request);
  if (denied) return denied;
  if (!env.DB) return jsonResponse({ error: "D1 binding DB is not configured" }, 503);
  const row = await env.DB.prepare("SELECT at FROM golf_presence WHERE id = 1").first<{ at: number }>();
  return jsonResponse({ page_seen_at: row?.at ?? null, at: Date.now() });
}
