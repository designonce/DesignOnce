// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { ViewerError } from '../../src/core/errors.ts';
import { checkOptions, defaultOptions } from '../../src/core/options.ts';
import { StyleTable } from '../../src/core/style.ts';
import { resolveSurfaceGrid } from '../../src/core/surface-grid.ts';

const invalid = (name: string) => (e: unknown) =>
  e instanceof ViewerError && e.code === 'InvalidValue' && e.message.includes(name);

test('the surface grid option is off by default and checks its keys', () => {
  assert.equal(defaultOptions.surfaceGrid, null);
  const on = checkOptions({ surfaceGrid: { spacing: 3, dim: 1 } }, defaultOptions, false);
  assert.deepEqual(on.surfaceGrid, { spacing: 3, dim: 1 });
  assert.equal(checkOptions({ surfaceGrid: null }, on, false).surfaceGrid, null);
  const unfilled = checkOptions({ surfaceGrid: { highlightFill: false } }, defaultOptions, false);
  assert.deepEqual(unfilled.surfaceGrid, { highlightFill: false });
  assert.equal(resolveSurfaceGrid({}, '#abcdef').handleStyle, 'solid');
  for (const handleStyle of ['solid', 'outline'] as const) {
    assert.equal(
      checkOptions({ surfaceGrid: { handleStyle } }, defaultOptions, false).surfaceGrid
        ?.handleStyle,
      handleStyle,
    );
  }
  for (const bad of [
    true,
    { spacing: 0 },
    { width: -1 },
    { dim: 2 },
    { color: 3 },
    { background: '#123456' },
    { background: 'transparent' },
    { highlightFill: 1 },
    { handleStyle: 'wire' },
    { handleStyle: null },
    { spacing: 2, extra: 1 },
  ]) {
    assert.throws(
      () => checkOptions({ surfaceGrid: bad }, defaultOptions, false),
      invalid('surfaceGrid'),
    );
  }
  for (const creating of [true, false]) {
    assert.throws(
      () => checkOptions({ surfaceGrid: { background: '#123456' } }, defaultOptions, creating),
      (error: unknown) =>
        invalid('surfaceGrid.background')(error) &&
        (error as Error).message.includes('is not an option'),
    );
    assert.throws(
      () => checkOptions({ surfaceGrid: { background: 'transparent' } }, defaultOptions, creating),
      invalid('surfaceGrid.background'),
    );
    assert.equal(
      checkOptions({ background: '#123456' }, defaultOptions, creating).background,
      '#123456',
    );
  }
});

test('viewer chrome options default on and accept only booleans at creation and in set', () => {
  for (const name of ['sectionPanel', 'groupDots', 'cursor'] as const) {
    assert.equal(defaultOptions[name], true);
    for (const creating of [true, false]) {
      assert.equal(checkOptions({ [name]: false }, defaultOptions, creating)[name], false);
      for (const bad of ['none', 0, null])
        assert.throws(() => checkOptions({ [name]: bad }, defaultOptions, creating), invalid(name));
    }
  }
});

test('options are checked by name and type', () => {
  assert.equal(checkOptions({ ruler: true }, defaultOptions, false).ruler, true);
  assert.throws(() => checkOptions({ rulr: true }, defaultOptions, false), invalid('rulr'));
  assert.throws(() => checkOptions({ ruler: 'yes' }, defaultOptions, false), invalid('ruler'));
  assert.equal(defaultOptions.assemblyTree, true);
  assert.equal(checkOptions({ assemblyTree: false }, defaultOptions, false).assemblyTree, false);
  assert.throws(
    () => checkOptions({ partsList: true }, defaultOptions, true),
    invalid('partsList'),
  );
  assert.equal(defaultOptions.grid, false);
  assert.equal(checkOptions({ grid: true }, defaultOptions, false).grid, true);
  assert.throws(() => checkOptions({ grid: 'on' }, defaultOptions, false), invalid('grid'));
  for (const removed of ['backend', 'inputOwner']) {
    assert.throws(() => checkOptions({ [removed]: 'x' }, defaultOptions, true), invalid(removed));
  }
  assert.throws(() => checkOptions({ kernel: 'page' }, defaultOptions, false), invalid('kernel'));
  assert.equal(checkOptions({ kernel: 'page' }, defaultOptions, true).kernel, 'page');
  assert.deepEqual(
    checkOptions({ assets: { kernelBaseUrl: 'https://example.test/golf/' } }, defaultOptions, true)
      .assets,
    { kernelBaseUrl: 'https://example.test/golf/' },
  );
  assert.equal(checkOptions({ assets: undefined }, defaultOptions, true).assets, undefined);
  assert.throws(() => checkOptions({ assets: {} }, defaultOptions, true), invalid('assets'));
  assert.throws(
    () => checkOptions({ assets: { kernelBaseUrl: 'x', extra: true } }, defaultOptions, true),
    invalid('assets'),
  );
  assert.throws(
    () => checkOptions({ assets: { kernelBaseUrl: 42 } }, defaultOptions, true),
    invalid('assets'),
  );
  assert.throws(
    () => checkOptions({ assets: { kernelBaseUrl: '' } }, defaultOptions, true),
    invalid('assets'),
  );
  assert.throws(
    () => checkOptions({ assets: { kernelBaseUrl: 'x' } }, defaultOptions, false),
    invalid('assets'),
  );
});

test('a face style beats its instance, and an instance its node', () => {
  const table = new StyleTable();
  table.set({ model: 'm', path: '' }, { color: '#000001', opacity: 0.5 });
  table.set({ model: 'm', path: '/0' }, { color: '#000002' });
  table.set({ model: 'm', path: '/0/1' }, { color: '#000003' });
  table.set({ model: 'm', path: '/0/1', entity: 'Face(3v1)' }, { color: '#000004' });
  assert.equal(table.resolve({ model: 'm', path: '/0/1', entity: 'Face(3v1)' }).color, '#000004');
  assert.equal(table.resolve({ model: 'm', path: '/0/1', entity: 'Face(4v1)' }).color, '#000003');
  assert.equal(table.resolve({ model: 'm', path: '/0/2' }).color, '#000002');
  assert.equal(table.resolve({ model: 'm', path: '/0/2' }).opacity, 0.5);
});

test('a hidden node hides everything under it, over a face that is styled visible', () => {
  const table = new StyleTable();
  table.set({ model: 'm', path: '/0/1', entity: 'Face(3v1)' }, { visible: true });
  table.setHidden('m', '/0', true);
  assert.equal(table.resolve({ model: 'm', path: '/0/1', entity: 'Face(3v1)' }).visible, false);
  assert.equal(table.resolve({ model: 'm', path: '/1' }).visible, true);
  assert.equal(table.isHidden('m', '/0'), true);
  assert.equal(table.isHidden('m', '/0/1'), false);
  table.setHidden('m', '/0', false);
  assert.equal(table.resolve({ model: 'm', path: '/0/1', entity: 'Face(3v1)' }).visible, true);
});

test('a shown node is drawn over a style that hides it, but not over hidden', () => {
  const table = new StyleTable();
  table.set({ model: 'm', path: '/0' }, { visible: false });
  table.setShown('m', '/0', true);
  assert.equal(table.resolve({ model: 'm', path: '/0' }).visible, true);
  table.setHidden('m', '/0', true);
  assert.equal(table.resolve({ model: 'm', path: '/0' }).visible, false);
  table.setHidden('m', '/0', false);
  table.setShown('m', '/0', false);
  assert.equal(table.resolve({ model: 'm', path: '/0' }).visible, false);
});

test('styles merge, the later value wins, and null removes them', () => {
  const table = new StyleTable();
  const target = { model: 'm', path: '/0' };
  table.set(target, { color: '#111111', opacity: 0.3 });
  table.set(target, { opacity: 0.6 });
  assert.equal(table.resolve(target).color, '#111111');
  assert.equal(table.resolve(target).opacity, 0.6);
  table.set(target, null);
  const reset = table.resolve(target);
  assert.equal(reset.opacity, 1);
  assert.equal(reset.visible, true);
  assert.equal(reset.surface, 'shaded');
  assert.equal(reset.strokeWidth, 1);
});
