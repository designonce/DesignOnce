// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The messages between the viewer and the kernel (DESIGN.md §7.5). In page mode they are function
// calls on one thread; in worker mode they cross to the worker. The fields are the same.

import { ViewerError, type ViewerErrorCode } from '../core/errors.ts';

export const PROTOCOL_VERSION = 1;

/** What a request asks the kernel to do. */
export type RequestKind =
  | 'init'
  | 'importView'
  | 'load'
  | 'show'
  | 'remove'
  | 'run'
  | 'call'
  | 'inspect'
  | 'inspectFaces'
  | 'info'
  | 'toStep'
  | 'combine'
  | 'drop';

export type Request = { v: 1; id: number; kind: RequestKind; payload: unknown };

export type Reply = { v: 1; id: number; kind: 'result' | 'error' | 'progress'; payload: unknown };

/** A message the kernel sends after a request's result, without a request id. */
export type KernelEvent = { v: 1; kind: 'changes' | 'tree'; payload: unknown };

/** How messages travel: a worker, or direct calls on the page. */
export interface Transport {
  post(message: unknown, transfer?: Transferable[]): void;
  onMessage(handler: (message: unknown) => void): void;
  onFailure(handler: (reason: string) => void): void;
  close(): void;
}

/** An error as plain data, which `postMessage` can copy. */
export type ErrorRecord = {
  name: string;
  message: string;
  stack?: string;
  kind?: string;
  operation?: string;
  entities?: (string | null)[];
  debug_record_keys?: string[];
  operand_indices?: (number | null)[];
  code?: ViewerErrorCode;
};

/** The error as a record. */
export function errorRecord(error: unknown): ErrorRecord {
  if (error instanceof ViewerError) {
    return { name: error.name, message: error.message, stack: error.stack, code: error.code };
  }
  if (typeof error === 'object' && error !== null) {
    const e = error as Record<string, unknown>;
    const record: ErrorRecord = {
      name: String(e.name ?? 'Error'),
      message: String(e.message ?? e),
      stack: typeof e.stack === 'string' ? e.stack : undefined,
    };
    if (record.name === 'GolfError') {
      record.kind = String(e.kind);
      record.operation = String(e.operation);
      record.entities = Array.isArray(e.entities)
        ? e.entities.map((v) => (v == null ? null : String(v)))
        : [];
      record.debug_record_keys = Array.isArray(e.debug_record_keys)
        ? e.debug_record_keys.map((key) =>
            typeof key?.text === 'function' ? key.text() : String(key),
          )
        : [];
      record.operand_indices = Array.isArray(e.operand_indices)
        ? e.operand_indices.map((v) => v ?? null)
        : [];
    }
    return record;
  }
  return { name: 'Error', message: String(error) };
}

/** The error a record came from: a `GolfError`, a `ViewerError`, or a plain `Error`. */
export function rebuildError(record: ErrorRecord): Error {
  if (record.code) {
    const error = new ViewerError(record.code, record.message);
    error.stack = record.stack ?? error.stack;
    return error;
  }
  const error = new Error(record.message) as Error & Record<string, unknown>;
  error.name = record.name;
  if (record.stack) {
    error.stack = record.stack;
  }
  if (record.name === 'GolfError') {
    error.kind = record.kind;
    error.operation = record.operation;
    error.entities = record.entities;
    error.debug_record_keys = record.debug_record_keys;
    error.operand_indices = record.operand_indices;
  }
  return error;
}

/** Every `ArrayBuffer` under the typed arrays in a value, to send as transferable. */
export function transfersOf(value: unknown): ArrayBuffer[] {
  const found = new Set<ArrayBuffer>();
  const walk = (v: unknown) => {
    if (ArrayBuffer.isView(v)) {
      if (v.buffer instanceof ArrayBuffer) {
        found.add(v.buffer);
      }
    } else if (Array.isArray(v)) {
      v.forEach(walk);
    } else if (typeof v === 'object' && v !== null) {
      Object.values(v).forEach(walk);
    }
  };
  walk(value);
  return [...found];
}
