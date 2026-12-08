// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Compares two benchmark results: `buck2 run oss//cinema_js/bench:compare -- BEFORE AFTER`.
// Each of BEFORE and AFTER is a results file, or a commit id: the latest results of that commit.
// Only results from the same machine compare; `--any-machine` compares others anyway.
// `--out DIR` is the results folder (default ~/.cache/golf-scratch/cinema-bench/results).

import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { compareTables, summarise } from './lib.mjs';

const argv = process.argv.slice(2);
const anyMachine = argv.includes('--any-machine');
const outIndex = argv.indexOf('--out');
const root = resolve(outIndex >= 0 ? argv[outIndex + 1] : join(homedir(), '.cache', 'golf-scratch', 'cinema-bench', 'results'));
const named = argv.filter((a, i) => !a.startsWith('--') && (outIndex < 0 || i !== outIndex + 1));
if (named.length !== 2) {
  console.error('usage: compare BEFORE AFTER [--any-machine] [--out DIR]; each a results file or a commit id');
  process.exit(2);
}

/** The results file for `name`: the file itself, or the latest file whose commit starts with it. */
function find(name) {
  if (existsSync(name)) return resolve(name);
  const found = [];
  for (const machine of existsSync(root) ? readdirSync(root) : []) {
    for (const file of readdirSync(join(root, machine))) {
      const commit = file.replace(/\.json$/, '').split('-').at(-1);
      if (file.endsWith('.json') && commit.startsWith(name)) found.push(join(root, machine, file));
    }
  }
  if (!found.length) throw new Error(`no results for ${name} in ${root}`);
  return found.sort().at(-1);
}

const [beforeFile, afterFile] = named.map(find);
const before = JSON.parse(readFileSync(beforeFile, 'utf8'));
const after = JSON.parse(readFileSync(afterFile, 'utf8'));
const describe = (e) => `${e.commit} on ${e.machine} (${e.cpu}, ${e.glRenderer}), ${e.date}`;
if (before.environment.machine !== after.environment.machine && !anyMachine) {
  console.error(`the results are from different machines:\n  ${describe(before.environment)}\n  ${describe(after.environment)}\nrun both on one machine, or pass --any-machine`);
  process.exit(1);
}
const bundle = (e) => `${(e.bundle.cinemaJs / 1e6).toFixed(3)} MB (${(e.bundle.cinemaJsGzip / 1e6).toFixed(3)} MB gzipped)`;
console.log(
  [
    '# Cinema JS benchmark comparison',
    '',
    `- before: ${describe(before.environment)}`,
    `- after: ${describe(after.environment)}`,
    `- cinema.js: ${bundle(before.environment)} to ${bundle(after.environment)}`,
    '',
    '▲ or ▼: a change more than 5% and more than three times the noise; for counts, any change.',
    compareTables(summarise(before), summarise(after)),
    '',
  ].join('\n'),
);
