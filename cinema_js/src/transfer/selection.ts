// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { ViewerError } from '../core/errors.ts';
import { type OccurrenceRef, sameOccurrence } from '../core/occurrence.ts';
import {
  type DefinitionLookup,
  idText,
  type TransferBody,
  type TransferInstance,
  type TransferModel,
} from './read.ts';

export type SavedModel = { model: string; fingerprint: string };
export type SavedSelection = SavedModel & {
  schema: 'golf.selection.v1';
  definition: string;
  id: string;
  occurrence?: OccurrenceRef | null;
  assembly_occurrence?: OccurrenceRef | null;
};

type Placement = {
  path: string;
  ids: DefinitionLookup;
  occurrence: OccurrenceRef | null;
  assembly_occurrence: OccurrenceRef | null;
  body: TransferBody;
  owner: string;
};

// Many placements share the same body. Index it once, only on the first query.
const members = new WeakMap<TransferBody, Set<string>>();

function contains(p: Placement, record: string): boolean {
  if (record.startsWith('Body(')) return p.owner === record;
  const b = p.body;
  let keys = members.get(b);
  if (!keys) {
    keys = new Set<string>();
    for (const r of b.faces ?? []) keys.add(idText('Face', r.id));
    for (const r of b.edges ?? []) keys.add(idText('Edge', r.id));
    for (const r of b.vertices ?? []) keys.add(idText('Vertex', r.id));
    for (const g of b.marks ?? []) for (const r of g.marks) keys.add(idText('Mark', r.id));
    for (const r of b.threads ?? []) keys.add(idText('Thread', r.id));
    members.set(b, keys);
  }
  return keys.has(record);
}

function missing(): never {
  throw new ViewerError(
    'NotFound',
    'selection does not identify one placed entity in this model revision',
  );
}

function matches(input: OccurrenceRef | undefined | null, current: OccurrenceRef | null): boolean {
  return (
    input == null || (!!current && Array.isArray(input.path) && sameOccurrence(current, input))
  );
}

export class TransferSelections {
  private readonly placed = new Map<string, Placement>();

  private readonly saved?: SavedModel;
  constructor(file: TransferModel, uses: TransferInstance[], saved?: SavedModel) {
    this.saved = saved;
    const { identities, layout, parts, tree } = file.source;
    if (!identities) return;
    const leaves = new Map(tree.leaves.map((leaf) => [leaf.key, leaf]));
    const byPart = new Map(parts.map((part, i) => [part.ownership.part, i]));
    const counts = parts.map(() => 0);
    const roots = new Map(layout?.roots.map((root) => [root.occurrenceId, root]));
    if (layout)
      for (const row of [...layout.roots, ...layout.assemblies.flatMap((a) => a.children)])
        if (row.kind === 'part') counts[row.index]++;
    uses.forEach((use, i) => {
      const leaf = use.leaf && leaves.get(use.leaf);
      if (!leaf) return;
      const index = byPart.get(leaf.part);
      if (index === undefined) missing();
      const ref = use.occurrenceRef;
      const root = ref && roots.get(ref.path[0]);
      const assembly = root?.kind === 'assembly' && layout?.assemblies[root.index];
      const owner = JSON.parse(leaf.body);
      this.placed.set(`/${i}`, {
        path: `/${i}`,
        ids: identities[index],
        body: file.bodies[use.body],
        owner: typeof owner[0] === 'number' ? `Body(${owner[0]}v${owner[1]})` : '',
        occurrence: ref?.path.length === 1 && counts[index] === 1 ? null : (ref ?? null),
        assembly_occurrence:
          assembly && ref ? { root: assembly.occurrenceId, path: ref.path.slice(1) } : null,
      });
    });
  }

  get tracked() {
    return this.placed.size > 0;
  }

  stable(path: string, record: string) {
    const p = this.placed.get(path);
    return p && contains(p, record) ? p.ids.records.get(record) : undefined;
  }

  record(path: string, id: string) {
    const p = this.placed.get(path);
    if (!p) return undefined;
    const record = p.ids.stable.get(id);
    if (!record || !contains(p, record)) return missing();
    return record;
  }

  selection(path: string, record: string): SavedSelection | undefined {
    const p = this.placed.get(path);
    const id = this.stable(path, record);
    if (!p || !id || !this.saved) return undefined;
    return {
      schema: 'golf.selection.v1',
      ...this.saved,
      definition: p.ids.revision,
      id,
      occurrence: p.occurrence && { ...p.occurrence, path: [...p.occurrence.path] },
      assembly_occurrence: p.assembly_occurrence && {
        ...p.assembly_occurrence,
        path: [...p.assembly_occurrence.path],
      },
    };
  }

  resolve(value: SavedSelection) {
    if (
      !this.saved ||
      value?.schema !== 'golf.selection.v1' ||
      value.model !== this.saved.model ||
      value.fingerprint !== this.saved.fingerprint ||
      Object.keys(value).some(
        (k) =>
          ![
            'schema',
            'model',
            'fingerprint',
            'definition',
            'id',
            'occurrence',
            'assembly_occurrence',
          ].includes(k),
      )
    )
      return missing();
    const candidates = [...this.placed.values()].filter(
      (p) =>
        p.ids.revision === value.definition &&
        matches(value.occurrence, p.occurrence) &&
        matches(value.assembly_occurrence, p.assembly_occurrence),
    );
    if (new Set(candidates.map((p) => JSON.stringify(p.occurrence))).size !== 1) return missing();
    const record = candidates[0].ids.stable.get(value.id);
    if (!record) return missing();
    const owners = candidates.filter((p) => contains(p, record));
    if (owners.length !== 1) return missing();
    return { path: owners[0].path, record };
  }
}
