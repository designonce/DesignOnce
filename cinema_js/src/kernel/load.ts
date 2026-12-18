// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Loading STEP and STL files into a model (DESIGN.md §7.2).

import { invalid } from '../core/errors.ts';
import { instanceName, instances, isTransfer, readTransfer } from '../transfer/read.ts';
import type { GolfPart } from './golf-types.ts';
import type { KernelHost } from './host.ts';

const STEP_MAGIC = 'ISO-10303-21';

/** The kind of a model file: STEP by its first bytes, STL by its name. */
export function fileKind(name: string, bytes: Uint8Array): 'step' | 'stl' | 'transfer' {
  if (isTransfer(bytes)) {
    return 'transfer';
  }
  const head = new TextDecoder().decode(bytes.subarray(0, 64)).trimStart();
  if (head.startsWith(STEP_MAGIC)) {
    // golf reads what it can of a cut-off file, so a file without its last line is refused here.
    const tail = new TextDecoder().decode(bytes.subarray(Math.max(0, bytes.length - 256)));
    if (!tail.includes(`END-${STEP_MAGIC}`)) {
      throw invalid('source', `${name} is cut off: it has no END-${STEP_MAGIC} line`);
    }
    return 'step';
  }
  if (name.toLowerCase().endsWith('.stl') && bytes.length > 0) {
    return 'stl';
  }
  throw invalid('source', `${name} is not a STEP, STL or transfer file`);
}

/** The payload of a `load` request. */
export type LoadPayload = {
  model: string;
  name: string;
  bytes: Uint8Array;
  /** Part files by 64-hex SHA-256 when `bytes` is a split model index. */
  parts?: ReadonlyMap<string, Uint8Array> | Readonly<Record<string, Uint8Array>>;
  /** Transfer change files to apply to a transfer file first, in order. */
  changes?: Uint8Array[];
};

/** The visible part names and import warnings. */
export type LoadResult = { parts: string[]; warnings: string[] };

/** Adds the `load` request to a kernel host. */
export function registerLoad(host: KernelHost): void {
  host.register('importView', (p) => {
    const { bytes, name } = p as LoadPayload;
    const kind = fileKind(name, bytes);
    const stl = kind === 'stl' ? name.replace(/\.[^.]*$/, '') : undefined;
    const golf = host.golf as typeof host.golf & {
      __hostImportView(
        bytes: Uint8Array,
        stl: string | undefined,
        chord: number,
        angle: number,
      ): Uint8Array;
    };
    return golf.__hostImportView(bytes, stl, 0.12, 15);
  });
  host.register('load', (p) => load(host, p as LoadPayload));
}

function load(
  host: KernelHost,
  { model, name, bytes: given, parts: partFiles, changes = [] }: LoadPayload,
): LoadResult {
  const joined = partFiles !== undefined ? host.golf.join_transfer(given, partFiles) : given;
  const bytes = changes.reduce(
    (file, change) => host.golf.apply_transfer_change(file, change),
    joined,
  );
  const base = name.replace(/^.*\//, '').replace(/\.[^.]*$/, '');
  let parts: Array<[string | undefined, GolfPart]>;
  let warnings: string[] = [];
  let ids: Array<Array<{ file: string; kernel: string }>> = [];
  let placements: ReturnType<typeof instances> = [];
  const kind = fileKind(name, bytes);
  if (kind === 'transfer') {
    const file = readTransfer(bytes);
    if (file.kind !== 'model') throw invalid('source', 'expected a complete transfer model');
    placements = instances(file.model);
    const imported = host.golf.import_transfer(bytes);
    try {
      parts = imported.fork_parts().map((part: GolfPart) => [part.name(), part]);
      try {
        if (parts.length !== placements.length)
          throw invalid('source', 'transfer placement count differs from the imported part count');
        ids = parts.map((_, i) => {
          const rows = imported.entity_rows(i);
          try {
            return rows.map(({ file_id, entity }) => {
              const key = entity.debug_record_key();
              try {
                return { file: file_id, kernel: key.text() };
              } finally {
                key.free();
              }
            });
          } finally {
            for (const { entity } of rows) entity.free();
          }
        });
        warnings = imported.warnings();
      } catch (error) {
        for (const [, part] of parts) part.free();
        throw error;
      }
    } finally {
      imported.free();
    }
  } else if (kind === 'step') {
    const imported = host.golf.import_step(bytes);
    parts = imported.fork_parts().map((part: GolfPart) => [part.name(), part]);
    warnings = imported.warnings();
  } else {
    parts = [[base, host.golf.import_stl(bytes)]];
  }
  if (parts.length === 0 && (kind !== 'transfer' || changes.length === 0)) {
    throw invalid('source', `${name} holds no part`);
  }
  // Every part is read before any is shown, so a bad file leaves the model as it was.
  const names: string[] = [];
  for (const [own] of parts) {
    const unique = instanceName(own, names, kind === 'transfer' ? 'part' : base);
    names.push(unique);
  }
  if (kind === 'transfer') host.prepareTransfer(model, names, changes.length > 0);
  for (const [index, [, part]] of parts.entries()) {
    const unique = names[index];
    const fileIds = ids[index];
    if (fileIds) {
      const placement = placements[index];
      host.setFileIds(
        model,
        unique,
        fileIds,
        placement.occurrenceRef,
        placement.partToWorld ?? placement.location,
      );
    }
    host.showPart(model, unique, part, {}, kind !== 'transfer');
  }
  return { parts: names, warnings };
}
