// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Writes the split indexes, part files, streamed parts and change indexes of the follow scenario
// as one JSON file, with golf_js for Node: make-follow-transfers.cjs GOLF_JS OUT
//
// - `models.before`: split index for `stand`, a block with a pin through it.
// - `models.after`: split index for `stand` with the second hole in `block`, `pin`, and `bracket`.
// - `models.multi`: split index for `stand` with `block` placed twice (row 0 at x=0 and x=80) and `pin`.
// - `models.rack`: split index of many parts with many edges (shelves with rows of holes on four posts).
// - `streamed`: whole-model `part_shown` transfers (`block`, `oldBlock`, `bracket`, `bolt`).
// - `changes.block`: split change index for `block` gaining its second hole (`before`, `kept[0]`, `removed[0]`).
// - `blockHidden`: face ids the page hides on `removed[0]` so shared faces are not drawn twice.
const { createHash } = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const [golfJs, out] = process.argv.slice(2);
const golf = require(path.resolve(golfJs, 'golf_js.js'));

function decodeMsgpack(bytes) {
  let at = 0;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const text = new TextDecoder();
  const take = (n) => {
    const start = at;
    at += n;
    return start;
  };
  const uint = (n) =>
    n === 1
      ? view.getUint8(take(1))
      : n === 2
        ? view.getUint16(take(2))
        : n === 4
          ? view.getUint32(take(4))
          : Number(view.getBigUint64(take(8)));
  const int = (n) =>
    n === 1
      ? view.getInt8(take(1))
      : n === 2
        ? view.getInt16(take(2))
        : n === 4
          ? view.getInt32(take(4))
          : Number(view.getBigInt64(take(8)));
  const str = (n) => {
    const s = take(n);
    return text.decode(bytes.subarray(s, s + n));
  };
  const arr = (n) => Array.from({ length: n }, () => val());
  const map = (n) => {
    const o = {};
    for (let i = 0; i < n; i++) o[String(val())] = val();
    return o;
  };
  function val() {
    const t = view.getUint8(take(1));
    if (t <= 0x7f) return t;
    if (t >= 0xe0) return t - 0x100;
    if ((t & 0xf0) === 0x80) return map(t & 0x0f);
    if ((t & 0xf0) === 0x90) return arr(t & 0x0f);
    if ((t & 0xe0) === 0xa0) return str(t & 0x1f);
    switch (t) {
      case 0xc0:
        return null;
      case 0xc2:
        return false;
      case 0xc3:
        return true;
      case 0xc4:
      case 0xc5:
      case 0xc6: {
        const len = uint(t === 0xc4 ? 1 : t === 0xc5 ? 2 : 4);
        const s = take(len);
        return bytes.slice(s, s + len);
      }
      case 0xca:
        return view.getFloat32(take(4));
      case 0xcb:
        return view.getFloat64(take(8));
      case 0xcc:
        return uint(1);
      case 0xcd:
        return uint(2);
      case 0xce:
        return uint(4);
      case 0xcf:
        return uint(8);
      case 0xd0:
        return int(1);
      case 0xd1:
        return int(2);
      case 0xd2:
        return int(4);
      case 0xd3:
        return int(8);
      case 0xd9:
      case 0xda:
      case 0xdb:
        return str(uint(t === 0xd9 ? 1 : t === 0xda ? 2 : 4));
      case 0xdc:
      case 0xdd:
        return arr(uint(t === 0xdc ? 2 : 4));
      case 0xde:
      case 0xdf:
        return map(uint(t === 0xde ? 2 : 4));
      default:
        throw new Error(`unsupported msgpack tag 0x${t.toString(16)}`);
    }
  }
  return val();
}

function encodeMsgpack(value, outBytes = []) {
  const word = (n) => [(n >>> 24) & 255, (n >>> 16) & 255, (n >>> 8) & 255, n & 255];
  if (value === null || value === undefined) outBytes.push(0xc0);
  else if (typeof value === 'boolean') outBytes.push(value ? 0xc3 : 0xc2);
  else if (typeof value === 'number' && Number.isInteger(value) && value >= 0 && value < 128)
    outBytes.push(value);
  else if (typeof value === 'number' && Number.isInteger(value) && value >= 0 && value < 2 ** 32)
    outBytes.push(0xce, ...word(value));
  else if (
    typeof value === 'number' &&
    Number.isInteger(value) &&
    value >= -2147483648 &&
    value < 0
  )
    outBytes.push(0xd2, ...word(value));
  else if (typeof value === 'number') {
    const b = new Uint8Array(8);
    new DataView(b.buffer).setFloat64(0, value);
    outBytes.push(0xcb, ...b);
  } else if (value instanceof Uint8Array) {
    outBytes.push(0xc6, ...word(value.length));
    for (let i = 0; i < value.length; i++) outBytes.push(value[i]);
  } else if (typeof value === 'string') {
    const text = new TextEncoder().encode(value);
    outBytes.push(0xdb, ...word(text.length), ...text);
  } else if (Array.isArray(value)) {
    outBytes.push(0xdd, ...word(value.length));
    for (const item of value) encodeMsgpack(item, outBytes);
  } else if (typeof value === 'object') {
    const entries = Object.entries(value);
    outBytes.push(0xdf, ...word(entries.length));
    for (const [k, v] of entries) {
      encodeMsgpack(k, outBytes);
      encodeMsgpack(v, outBytes);
    }
  } else {
    throw new Error(`unsupported msgpack value ${typeof value}`);
  }
  return outBytes;
}

function writeTransfer(value, version = 23) {
  const magic = Buffer.from('GOLFTRNS');
  const body = Buffer.from(encodeMsgpack(value));
  const buf = Buffer.alloc(10 + body.length);
  magic.copy(buf, 0);
  buf.writeUInt16LE(version, 8);
  body.copy(buf, 10);
  return buf;
}

const sha256 = (buf) => createHash('sha256').update(buf).digest('hex');
const fileLocal = (row1) => [
  '0'.repeat(48),
  row1.toString(16).padStart(16, '0'),
  '0000000000000001',
];

const allFiles = {};
const storeFile = (buf) => {
  const digest = sha256(buf);
  allFiles[digest] = buf.toString('base64');
  return [digest, buf.length];
};

function splitModelBytes(wholeBytes, patch) {
  const [kind, model] = decodeMsgpack(new Uint8Array(wholeBytes.subarray(10)));
  if (kind !== 'model') throw new Error(`expected model, got ${kind}`);
  if (patch) patch(model);
  const [parts, warnings, display, assembly, scriptUses, scriptSlots, layout] = model;
  // The identity rows golf live's saved indexes carry: each part's revision, and a tracking
  // number for each body, vertex, edge, face, mark, thread and face note, in record order.
  const identities = parts.map((part) => {
    const ownership = part[7];
    const counts = [
      ownership[1].length,
      part[2].length,
      part[3].length,
      part[4].length,
      (part[8] ?? []).reduce((sum, face) => sum + face[1].length, 0),
      (part[9] ?? []).length,
      (part[10] ?? []).length,
    ];
    const numbers = counts.map((count) =>
      Array.from({ length: count }, (_, n) => (n + 1).toString(16).padStart(16, '0')),
    );
    return [ownership[0], numbers];
  });
  const revMap = new Map();
  parts.forEach((part, idx) => {
    revMap.set(JSON.stringify(part[7][0]), fileLocal(idx + 1));
  });
  const remap = (rev) => {
    const mapped = revMap.get(JSON.stringify(rev));
    if (!mapped) throw new Error(`missing revision ${JSON.stringify(rev)}`);
    return mapped;
  };
  for (const leaf of assembly[2]) leaf[1] = remap(leaf[1]);
  if (Array.isArray(scriptUses)) {
    for (const use of scriptUses) use[2] = remap(use[2]);
  }
  const partRefs = [];
  const fileEntries = [];
  const seen = new Set();
  parts.forEach((part, idx) => {
    const copy = part.slice();
    const own = copy[7].slice();
    own[0] = fileLocal(1);
    copy[7] = own;
    const slots = Array.isArray(scriptSlots) ? scriptSlots[idx] : null;
    const [digest, size] = storeFile(writeTransfer(['part', copy, slots]));
    partRefs.push([digest, size]);
    if (!seen.has(digest)) {
      seen.add(digest);
      fileEntries.push([digest, size]);
    }
  });
  const indexBuf = writeTransfer([
    'index',
    [partRefs, warnings, display, assembly, scriptUses ?? null, layout ?? null, identities],
  ]);
  const [indexSha, indexSize] = storeFile(indexBuf);
  fileEntries.unshift([indexSha, indexSize]);
  return { index: indexSha, rows: partRefs.map((r) => r[0]), files: fileEntries };
}

const pin = () => {
  const part = golf.Part.cylinder(8, 50);
  part.set_name('pin');
  part.move_by(golf.Location.translation(0, 0, 10));
  return part;
};
const block = (holes) => {
  const part = golf.Part.cuboid(60, 40, 20);
  part.set_name('block');
  part.cut(pin());
  if (holes > 1) {
    const hole = golf.Part.cylinder(5, 50);
    hole.move_by(golf.Location.translation(20, 0, 10));
    part.cut(hole);
  }
  return part;
};
const bracket = () => {
  const part = golf.Part.cuboid(20, 20, 20);
  part.set_name('bracket');
  part.move_by(golf.Location.translation(60, 0, 0));
  return part;
};
const bolt = () => {
  const part = golf.Part.cuboid(10, 10, 10);
  part.set_name('bolt');
  return part;
};
const wholeGroup = (name, ...parts) => {
  let group = new golf.Group(name);
  for (const part of parts) group = group.with_part(part);
  return Buffer.from(golf.export_transfer(group, 0.1, 15));
};
const named = (part, name) => {
  const copy = part.fork();
  copy.set_name(name);
  return copy;
};
// The material the second hole took out: the cylinder where it crosses the old block.
const removed = (() => {
  const hole = golf.Part.cylinder(5, 50);
  hole.move_by(golf.Location.translation(20, 0, 10));
  hole.intersect(block(1));
  hole.set_name('removed[0]');
  return hole;
})();
// Its round side lies on the wall of the hole the kept block has: golf live does not draw it.
const side = removed
  .faces()
  .to_array()
  .reduce((best, face) => (face.area(removed) > best.area(removed) ? face : best));
// A shelf at `height` with two rows of `holes` holes.
const shelf = (name, height, holes = 12) => {
  const part = golf.Part.cuboid(120, 40, 3);
  for (let row = 0; row < 2; row++)
    for (let i = 0; i < holes; i++) {
      const hole = golf.Part.cylinder(1.5, 10);
      hole.move_by(golf.Location.translation(-55 + (110 * i) / (holes - 1), row ? 10 : -10, 0));
      part.cut(hole);
    }
  part.move_by(golf.Location.translation(0, 0, height));
  part.set_name(name);
  return part;
};
const post = (name, x, y) => {
  const part = golf.Part.cylinder(3, 130);
  part.move_by(golf.Location.translation(x, y, 60));
  part.set_name(name);
  return part;
};
const rack = () => [
  ...[0, 1, 2, 3, 4].map((i) => shelf(`shelf${i}`, i * 30)),
  post('post0', -62, -22),
  post('post1', 62, -22),
  post('post2', -62, 22),
  post('post3', 62, 22),
];

const beforeModel = splitModelBytes(wholeGroup('stand', block(1), pin()));
const afterModel = splitModelBytes(wholeGroup('stand', block(2), pin(), bracket()));
const multiModel = (() => {
  const b = block(2);
  const group = new golf.Group('stand')
    .with_part(b, 'block_a')
    .with_part(b, 'block_b')
    .with_part(pin(), 'pin');
  return splitModelBytes(Buffer.from(golf.export_transfer(group, 0.1, 15)), (model) => {
    // Move second placement of block (block_b) to x=80 so one part row has two distinct placements.
    model[3][2][1][4] = [
      [80, 0, 0],
      [0, 0, 0, 1],
    ];
    if (Array.isArray(model[4])) {
      model[4][1][6] = [
        [80, 0, 0],
        [0, 0, 0, 1],
      ];
    }
  });
})();
const rackModel = splitModelBytes(wholeGroup('stand', ...rack()));

const blockChange = splitModelBytes(
  wholeGroup('change', named(block(1), 'before'), named(block(2), 'kept[0]'), removed),
);

const streamed = {
  block: storeFile(wholeGroup('stand', block(2)))[0],
  oldBlock: storeFile(wholeGroup('stand', block(1)))[0],
  bracket: storeFile(wholeGroup('stand', bracket()))[0],
  bolt: storeFile(wholeGroup('stand', bolt()))[0],
};

fs.writeFileSync(
  out,
  JSON.stringify({
    files: allFiles,
    models: {
      before: beforeModel,
      after: afterModel,
      multi: multiModel,
      rack: rackModel,
    },
    streamed,
    changes: {
      block: blockChange,
    },
    blockHidden: { 'removed[0]': [side.debug_record_key().text()] },
  }),
);
