// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A MessagePack decoder for transfer files: maps become plain objects, binary data a Uint8Array.
// Integers past 2^53 and extension types are refused, as transfer files never hold them.

export class DecodeError extends Error {}

/** The value `bytes` holds; throws a `DecodeError` when they are not one whole value. */
export function decode(bytes: Uint8Array): unknown {
  const reader = new Reader(bytes);
  const value = reader.value();
  if (reader.at !== bytes.length) {
    throw new DecodeError(`${bytes.length - reader.at} bytes after the value`);
  }
  return value;
}

/** The value at the start of `bytes`, and where it ends. */
export function decodeFirst(bytes: Uint8Array): { value: unknown; end: number } {
  const reader = new Reader(bytes);
  return { value: reader.value(), end: reader.at };
}

class Reader {
  at = 0;
  private readonly bytes: Uint8Array;
  private readonly view: DataView;
  private readonly text = new TextDecoder();

  constructor(bytes: Uint8Array) {
    this.bytes = bytes;
    this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  }

  private take(count: number): number {
    const start = this.at;
    if (start + count > this.bytes.length) {
      throw new DecodeError('the data ends inside a value');
    }
    this.at += count;
    return start;
  }

  private uint(size: 1 | 2 | 4 | 8): number {
    const at = this.take(size);
    switch (size) {
      case 1:
        return this.view.getUint8(at);
      case 2:
        return this.view.getUint16(at);
      case 4:
        return this.view.getUint32(at);
      default:
        return safe(this.view.getBigUint64(at));
    }
  }

  private int(size: 1 | 2 | 4 | 8): number {
    const at = this.take(size);
    switch (size) {
      case 1:
        return this.view.getInt8(at);
      case 2:
        return this.view.getInt16(at);
      case 4:
        return this.view.getInt32(at);
      default:
        return safe(this.view.getBigInt64(at));
    }
  }

  private string(length: number): string {
    const at = this.take(length);
    return this.text.decode(this.bytes.subarray(at, at + length));
  }

  private array(length: number): unknown[] {
    return Array.from({ length }, () => this.value());
  }

  private map(length: number): Record<string, unknown> {
    const out: Record<string, unknown> = {};
    for (let i = 0; i < length; i += 1) {
      const key = this.value();
      if (typeof key !== 'string' && typeof key !== 'number') {
        throw new DecodeError('a map key is not a string or a number');
      }
      out[String(key)] = this.value();
    }
    return out;
  }

  value(): unknown {
    const type = this.view.getUint8(this.take(1));
    if (type <= 0x7f) return type;
    if (type >= 0xe0) return type - 0x100;
    if ((type & 0xf0) === 0x80) return this.map(type & 0x0f);
    if ((type & 0xf0) === 0x90) return this.array(type & 0x0f);
    if ((type & 0xe0) === 0xa0) return this.string(type & 0x1f);
    switch (type) {
      case 0xc0:
        return null;
      case 0xc2:
        return false;
      case 0xc3:
        return true;
      case 0xc4:
      case 0xc5:
      case 0xc6: {
        const length = this.uint(type === 0xc4 ? 1 : type === 0xc5 ? 2 : 4);
        const at = this.take(length);
        return this.bytes.slice(at, at + length);
      }
      case 0xca:
        return this.view.getFloat32(this.take(4));
      case 0xcb:
        return this.view.getFloat64(this.take(8));
      case 0xcc:
        return this.uint(1);
      case 0xcd:
        return this.uint(2);
      case 0xce:
        return this.uint(4);
      case 0xcf:
        return this.uint(8);
      case 0xd0:
        return this.int(1);
      case 0xd1:
        return this.int(2);
      case 0xd2:
        return this.int(4);
      case 0xd3:
        return this.int(8);
      case 0xd9:
        return this.string(this.uint(1));
      case 0xda:
        return this.string(this.uint(2));
      case 0xdb:
        return this.string(this.uint(4));
      case 0xdc:
        return this.array(this.uint(2));
      case 0xdd:
        return this.array(this.uint(4));
      case 0xde:
        return this.map(this.uint(2));
      case 0xdf:
        return this.map(this.uint(4));
      default:
        throw new DecodeError(`unsupported MessagePack type 0x${type.toString(16)}`);
    }
  }
}

function safe(value: bigint): number {
  if (value > BigInt(Number.MAX_SAFE_INTEGER) || value < BigInt(Number.MIN_SAFE_INTEGER)) {
    throw new DecodeError('an integer past 2^53');
  }
  return Number(value);
}
