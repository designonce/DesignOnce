// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0
import { env } from "cloudflare:workers";

export const NO_STORE_HEADERS: Record<string, string> = {
  "Cache-Control": "private, no-store",
};

const HEX_64 = /^[a-f0-9]{64}$/;

export async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  const digest = await crypto.subtle.digest("SHA-256", copy.buffer);
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, "0")).join("");
}

function timingSafeEqualHex(a: string, b: string): boolean {
  if (a.length !== 64 || b.length !== 64) return false;
  let diff = 0;
  for (let i = 0; i < 64; i += 1) {
    diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  }
  return diff === 0;
}

export function jsonResponse(
  body: unknown,
  status = 200,
  extraHeaders: Record<string, string> = {},
): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      ...NO_STORE_HEADERS,
      ...extraHeaders,
    },
  });
}

async function rejectWrite(request: Request, error: string, status: number): Promise<Response> {
  await request.body?.cancel().catch(() => {});
  return jsonResponse({ error }, status);
}

export async function verifyWriteKey(request: Request): Promise<Response | null> {
  const expected = env.GOLF_WRITE_KEY_SHA256?.trim().toLowerCase();
  if (!expected || !HEX_64.test(expected)) {
    return rejectWrite(request, "GOLF_WRITE_KEY_SHA256 is not configured on this Site", 503);
  }
  const provided = request.headers.get("X-Golf-Write-Key");
  if (!provided) {
    return rejectWrite(request, "missing X-Golf-Write-Key header", 401);
  }
  const actual = await sha256Hex(new TextEncoder().encode(provided));
  if (!timingSafeEqualHex(actual, expected)) {
    return rejectWrite(request, "invalid write key", 403);
  }
  return null;
}

export async function readBoundedBytes(
  request: Request,
  maxBytes: number,
): Promise<Uint8Array | Response> {
  const declared = request.headers.get("Content-Length");
  if (declared !== null) {
    const parsed = Number(declared);
    if (Number.isFinite(parsed) && parsed > maxBytes) {
      return jsonResponse({ error: "payload too large", max_bytes: maxBytes }, 413);
    }
  }
  if (!request.body) {
    return new Uint8Array(0);
  }
  const reader = request.body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    if (!value) continue;
    total += value.byteLength;
    if (total > maxBytes) {
      await reader.cancel();
      return jsonResponse({ error: "payload too large", max_bytes: maxBytes }, 413);
    }
    chunks.push(value);
  }
  const out = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return out;
}
