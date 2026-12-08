// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { invalid } from '../core/errors.ts';

const BLOCK_SIZE = 1024;
const MAX_COEFFICIENT = 2 ** 52 - 1;

/** Decodes version 2 numeric blocks without rounding their decimal values. */
export function decodeSystemColumn(source: unknown, where: string): Float64Array {
  const fail = (): never => {
    throw invalid('system', `${where} has an invalid numeric block`);
  };
  if (
    typeof source !== 'object' ||
    source === null ||
    !('blocks' in source) ||
    !Array.isArray(source.blocks)
  )
    return fail();
  const blocks = source.blocks as unknown[];
  const lengths = blocks.map((block) => {
    if (Array.isArray(block)) {
      if (
        !block.length ||
        block.length > BLOCK_SIZE ||
        !block.every((n) => typeof n === 'number' && Number.isFinite(n))
      )
        return fail();
      return block.length;
    }
    if (typeof block !== 'object' || block === null) return fail();
    if ('count' in block && 'value' in block) {
      if (
        !Number.isInteger(block.count) ||
        (block.count as number) < 1 ||
        (block.count as number) > BLOCK_SIZE ||
        typeof block.value !== 'number' ||
        !Number.isFinite(block.value)
      )
        return fail();
      return block.count as number;
    }
    if (!('exponent' in block) || !('first' in block) || !('deltas' in block)) return fail();
    if (
      !Number.isInteger(block.exponent) ||
      (block.exponent as number) < -324 ||
      (block.exponent as number) > 308 ||
      !Number.isSafeInteger(block.first) ||
      Math.abs(block.first as number) > MAX_COEFFICIENT ||
      !Array.isArray(block.deltas) ||
      block.deltas.length >= BLOCK_SIZE
    )
      return fail();
    return block.deltas.length + 1;
  });
  const values = new Float64Array(lengths.reduce((sum, n) => sum + n, 0));
  let offset = 0;
  for (let b = 0; b < blocks.length; b++) {
    const block = blocks[b];
    if (Array.isArray(block)) {
      values.set(block, offset);
      offset += block.length;
    } else if (
      typeof block === 'object' &&
      block !== null &&
      'count' in block &&
      'value' in block
    ) {
      values.fill(block.value as number, offset, offset + lengths[b]);
      offset += lengths[b];
    } else {
      const { first, exponent, deltas } = block as {
        first: number;
        exponent: number;
        deltas: number[];
      };
      let integer = first;
      for (let i = 0; i <= deltas.length; i++) {
        if (i) {
          const delta = deltas[i - 1];
          if (!Number.isSafeInteger(delta) || Math.abs(delta) > 2 * MAX_COEFFICIENT) return fail();
          integer += delta;
        }
        if (!Number.isSafeInteger(integer) || Math.abs(integer) > MAX_COEFFICIENT) return fail();
        // Multiplication by 10 ** exponent can round differently from a JSON decimal.
        const value = Number(`${integer}e${exponent}`);
        if (!Number.isFinite(value)) return fail();
        values[offset++] = value;
      }
    }
  }
  return values;
}
