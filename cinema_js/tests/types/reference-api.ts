// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type {
  AnyReference,
  Model,
  Reference,
  ReferenceChangeEvent,
  ReferenceData,
  ReferenceFace,
  ReferenceOptions,
  ReferencePatch,
  Viewer,
  ViewerEventMap,
} from '../../src/index.ts';

declare const viewer: Viewer;
declare const model: Model;
const face: ReferenceFace = { path: '/0', id: 'Face(1v1)' };
const options: ReferenceOptions = {
  kind: 'axis',
  model,
  anchor: [0, 0, 0],
  direction: [0, 0, 1],
  on: face,
};
void options;
const point: Reference<'point'> = viewer.addReference({
  kind: 'point',
  model,
  at: [1, 2, 3],
  on: face,
});
const axis: Reference<'axis'> = viewer.addReference({
  kind: 'axis',
  model: 'part',
  anchor: [0, 0, 0],
  direction: [0, 0, 1],
});
const plane: Reference<'plane'> = viewer.addReference({
  kind: 'plane',
  model,
  origin: [0, 0, 0],
  normal: [0, 1, 0],
});
const line: Reference<'line'> = viewer.addReference({
  kind: 'line',
  model,
  from: point.name,
  to: point.name,
});
const patch: ReferencePatch<'point'> = { at: { x: 3, y: 2, z: 1 }, group: 'green' };
point.set(patch);
axis.set({ direction: [1, 0, 0] });
plane.set({ normal: [0, 0, 1] });
line.set({ from: point.name });
const data: ReferenceData<'point'> = point.options;
const snapshot: readonly AnyReference[] = viewer.references;
const removed: boolean = point.removed;
const owner: Model = point.model;
point.remove();
viewer.on('referencechange', (event) => {
  const change: ReferenceChangeEvent = event;
  const typed: ViewerEventMap['referencechange'] = change;
  const reference: AnyReference = event.reference;
  const action: 'add' | 'update' | 'remove' = event.change;
  void [typed, reference, action];
});
void [data, snapshot, removed, owner];
// @ts-expect-error group is not a public selection alias
viewer.group = 'blue';
// @ts-expect-error group is not a public selection alias
void viewer.group;
// @ts-expect-error references is not a mutable public collection
viewer.references.add(model, { kind: 'point', at: [0, 0, 0] });
// @ts-expect-error collection updates are no longer public
viewer.references.update(point.name, { at: [0, 0, 0] });
// @ts-expect-error collection subscriptions are no longer public
viewer.references.onChange(() => {});
// @ts-expect-error snapshots are readonly
viewer.references.push(point);
// @ts-expect-error handle kind is immutable
point.kind = 'line';
// @ts-expect-error handle name is immutable
point.name = 'changed';
// @ts-expect-error handle owner is immutable
point.model = model;
// @ts-expect-error point patches cannot include a line endpoint
point.set({ from: 'another point' });
// @ts-expect-error line patches cannot change their kind
line.set({ kind: 'point' });
// @ts-expect-error reference groups use known colours
viewer.addReference({ kind: 'point', model, group: 'purple', at: [0, 0, 0] });
