// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0
import { env } from "cloudflare:workers";
import { createHash } from "node:crypto";
import { jsonResponse, readBoundedBytes, sha256Hex, verifyWriteKey } from "../../_golf/auth";

const DIGEST_RE = /^[a-f0-9]{64}$/;
const MAX_BLOB_BYTES = 4 * 1024 * 1024;
const MAX_MANIFEST_BYTES = 64 * 1024;

interface ChunkManifest {
  chunks: string[];
  total_size: number;
}

type RouteContext = { params: Promise<{ id: string }> | { id: string } };

async function resolveId(context: RouteContext): Promise<string> {
  const params = await Promise.resolve(context.params);
  return (params?.id ?? "").toLowerCase();
}

function chunkStream(bucket: R2Bucket, chunks: string[]): ReadableStream<Uint8Array> {
  let next = 0;
  let reader: ReadableStreamDefaultReader<Uint8Array> | undefined;
  let cancelled = false;
  return new ReadableStream({
    async pull(controller) {
      while (!cancelled) {
        if (!reader) {
          if (next === chunks.length) {
            controller.close();
            return;
          }
          const chunk = await bucket.get(`blobs/${chunks[next++]}`);
          if (!chunk) throw new Error("missing manifest chunk");
          if (cancelled) {
            await chunk.body.cancel();
            return;
          }
          reader = chunk.body.getReader();
        }
        const { done, value } = await reader.read();
        if (cancelled) return;
        if (!done) {
          controller.enqueue(value);
          return;
        }
        reader.releaseLock();
        reader = undefined;
      }
    },
    async cancel(reason) {
      cancelled = true;
      await reader?.cancel(reason);
    },
  });
}

export async function GET(_request: Request, context: RouteContext): Promise<Response> {
  if (!env.BUCKET) {
    return jsonResponse({ error: "R2 binding BUCKET is not configured" }, 503);
  }
  const id = await resolveId(context);
  if (!DIGEST_RE.test(id)) {
    return jsonResponse({ error: "invalid blob digest" }, 400);
  }

  const direct = await env.BUCKET.get(`blobs/${id}`);
  if (direct) {
    return new Response(direct.body, {
      status: 200,
      headers: {
        "Content-Type": "application/octet-stream",
        "Content-Length": String(direct.size),
        "X-Content-Type-Options": "nosniff",
        "Cache-Control": "private, immutable, max-age=31536000",
      },
    });
  }

  const manifestObj = await env.BUCKET.get(`manifests/${id}`);
  if (!manifestObj) {
    return jsonResponse({ error: "blob not found" }, 404);
  }
  let manifest: ChunkManifest;
  try {
    manifest = JSON.parse(await manifestObj.text()) as ChunkManifest;
  } catch {
    return jsonResponse({ error: "corrupt blob manifest" }, 500);
  }
  if (!manifest || !Array.isArray(manifest.chunks) || !manifest.chunks.every((c) => DIGEST_RE.test(c))) {
    return jsonResponse({ error: "invalid blob manifest" }, 500);
  }

  const stream = chunkStream(env.BUCKET, manifest.chunks);

  return new Response(stream, {
    status: 200,
    headers: {
      "Content-Type": "application/octet-stream",
      "Content-Length": String(manifest.total_size),
      "X-Content-Type-Options": "nosniff",
      "Cache-Control": "private, immutable, max-age=31536000",
    },
  });
}

export async function PUT(request: Request, context: RouteContext): Promise<Response> {
  const denied = await verifyWriteKey(request);
  if (denied) return denied;
  if (!env.BUCKET) {
    return jsonResponse({ error: "R2 binding BUCKET is not configured" }, 503);
  }
  const id = await resolveId(context);
  if (!DIGEST_RE.test(id)) {
    return jsonResponse({ error: "blob id must be a 64-character lowercase SHA-256 hex digest" }, 400);
  }

  const url = new URL(request.url);
  if (url.searchParams.get("manifest") === "1") {
    const body = await readBoundedBytes(request, MAX_MANIFEST_BYTES);
    if (body instanceof Response) return body;
    let parsed: ChunkManifest;
    try {
      parsed = JSON.parse(new TextDecoder().decode(body)) as ChunkManifest;
    } catch {
      return jsonResponse({ error: "manifest must be valid JSON" }, 400);
    }
    if (
      !parsed || !Array.isArray(parsed.chunks) ||
      parsed.chunks.length === 0 ||
      parsed.chunks.length > 256 ||
      !parsed.chunks.every((c) => typeof c === "string" && DIGEST_RE.test(c))
    ) {
      return jsonResponse({ error: "manifest chunks must be 1..256 valid SHA-256 digests" }, 400);
    }
    const digest = createHash("sha256");
    let totalSize = 0;
    try {
      await chunkStream(env.BUCKET, parsed.chunks).pipeTo(new WritableStream({
        write(chunk) {
          digest.update(chunk);
          totalSize += chunk.byteLength;
        },
      }));
    } catch {
      return jsonResponse({ error: "could not read manifest chunks" }, 400);
    }
    if (digest.digest("hex") !== id) {
      return jsonResponse({ error: "blob digest mismatch" }, 400);
    }
    if (parsed.total_size !== totalSize) {
      return jsonResponse({ error: "manifest total_size does not match uploaded chunks" }, 400);
    }
    await env.BUCKET.put(
      `manifests/${id}`,
      JSON.stringify({ chunks: parsed.chunks, total_size: totalSize }),
      { httpMetadata: { contentType: "application/json" } },
    );
    return jsonResponse({ ok: true, id, size: totalSize, chunks: parsed.chunks.length });
  }

  const bytes = await readBoundedBytes(request, MAX_BLOB_BYTES);
  if (bytes instanceof Response) return bytes;
  const actual = await sha256Hex(bytes);
  if (actual !== id) {
    return jsonResponse({ error: "blob digest mismatch", expected: id, actual }, 400);
  }
  const existing = await env.BUCKET.head(`blobs/${id}`);
  if (!existing) {
    await env.BUCKET.put(`blobs/${id}`, bytes, {
      httpMetadata: { contentType: "application/octet-stream" },
    });
  }
  return jsonResponse({ ok: true, id, size: bytes.byteLength });
}
