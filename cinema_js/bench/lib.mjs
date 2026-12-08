// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// What run.mjs and compare.mjs share: the metrics, their statistics, and the tables they print.

/** The metrics compared, with their unit and whether a larger value is worse. */
export const METRICS = [
  ['load.total', 'ms', 'load: fetched to drawn'],
  ['load.model', 'ms', 'load: model'],
  ['load.firstFrameCpu', 'ms', 'load: first frame, CPU'],
  ['load.firstFrameGpu', 'ms', 'load: first frame, GPU wait'],
  ['applyMs', 'ms', 'feature on, to drawn'],
  ['stepMs', 'ms', 'each step (a move), to drawn'],
  ['frames.msPerFrame', 'ms', 'frame time (GPU synced)'],
  ['frames.renderCpuMean', 'ms', 'frame: render CPU'],
  ['frames.gpuMean', 'ms', 'frame: GPU (timer query)'],
  ['draw.calls', '', 'draw calls'],
  ['draw.triangles', '', 'triangles'],
  ['draw.programs', '', 'shader programs'],
  ['draw.textures', '', 'textures'],
  ['restyles.palette16', 'ms', 'restyle: 16 colours'],
  ['restyles.eachInstance', 'ms', 'restyle: colour each instance'],
  ['restyles.faces1000', 'ms', 'restyle: 1,000 faces'],
  ['restyles.clear', 'ms', 'restyle: clear'],
  ['memory.uaBytes', 'MB', 'page memory'],
  ['memory.jsHeap', 'MB', 'JS heap'],
  ['vramDelta', 'MB', 'GPU memory added'],
  ['domNodes', '', 'DOM elements'],
];

export function get(object, path) {
  return path.split('.').reduce((o, k) => (o == null ? undefined : o[k]), object);
}

/** The median and the interquartile range of the numbers in `xs`. */
export function stats(xs) {
  const s = xs.filter((x) => typeof x === 'number' && Number.isFinite(x)).sort((a, b) => a - b);
  if (!s.length) return null;
  const at = (q) => s[Math.min(s.length - 1, Math.floor(q * s.length))];
  return { median: at(0.5), iqr: at(0.75) - at(0.25), n: s.length };
}

/** For each `scene feature` configuration, each metric's statistics over its runs. */
export function summarise(file) {
  const groups = new Map();
  for (const run of file.runs) {
    if (!run.ok) continue;
    const key = `${run.scene} ${run.feature}`;
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(run);
  }
  const out = new Map();
  for (const [key, runs] of groups) {
    const metrics = {};
    for (const [path, unit] of METRICS) {
      const values = runs.map((r) => get(r, path)).map((v) => (unit === 'MB' && v != null ? v / 1e6 : v));
      metrics[path] = stats(values);
    }
    out.set(key, { scene: runs[0].scene, feature: runs[0].feature, kind: runs[0].kind, metrics });
  }
  return out;
}

const fmt = (v, unit) => {
  if (v == null) return '';
  if (unit === 'ms' || unit === 'MB') return v >= 100 ? v.toFixed(0) : v.toFixed(2);
  return String(Math.round(v));
};

/**
 * Whether the change from `a` to `b` is more than the noise: more than `percent`, and more than
 * three times the larger interquartile range. Counts (no unit) change only by real changes. A time
 * or a size needs 3 runs on each side, or its spread says nothing.
 */
export function significant(a, b, unit, percent = 5) {
  if (!a || !b) return false;
  const delta = b.median - a.median;
  const relative = a.median === 0 ? (delta === 0 ? 0 : Infinity) : Math.abs(delta / a.median) * 100;
  if (!unit) return delta !== 0;
  if (a.n < 3 || b.n < 3) return false;
  return relative > percent && Math.abs(delta) > 3 * Math.max(a.iqr, b.iqr);
}

function row(label, unit, a, b) {
  const delta = a && b ? b.median - a.median : null;
  const percent = a && b && a.median ? (delta / a.median) * 100 : null;
  const flag = significant(a, b, unit) ? (delta > 0 ? ' ▲' : ' ▼') : '';
  return `| ${label} | ${fmt(a?.median, unit)} | ${fmt(b?.median, unit)} | ${
    delta == null ? '' : `${delta >= 0 ? '+' : ''}${fmt(delta, unit)}`
  } | ${percent == null ? '' : `${percent >= 0 ? '+' : ''}${percent.toFixed(1)}%`}${flag} | ${fmt(
    Math.max(a?.iqr ?? 0, b?.iqr ?? 0),
    unit,
  )} |`;
}

/** Markdown: for each scene, each feature's cost over `base`. */
export function costTables(summary) {
  const lines = [];
  const scenes = [...new Set([...summary.values()].map((s) => s.scene))];
  for (const scene of scenes) {
    const base = summary.get(`${scene} base`);
    if (!base) continue;
    for (const entry of [...summary.values()].filter((s) => s.scene === scene && s.feature !== 'base')) {
      lines.push(`\n### ${scene}: ${entry.feature} (${entry.kind}) against base\n`);
      lines.push('| Metric | base | with feature | change | % | noise (IQR) |', '|---|--:|--:|--:|--:|--:|');
      for (const [path, unit, label] of METRICS) {
        if (!base.metrics[path] && !entry.metrics[path]) continue;
        lines.push(row(`${label}${unit ? ` (${unit})` : ''}`, unit, base.metrics[path], entry.metrics[path]));
      }
    }
  }
  return lines.join('\n');
}

/** Markdown: each configuration in `a` against the same one in `b`. */
export function compareTables(a, b) {
  const lines = [];
  for (const [key, before] of a) {
    const after = b.get(key);
    if (!after) continue;
    lines.push(`\n### ${before.scene}: ${before.feature}\n`);
    lines.push('| Metric | before | after | change | % | noise (IQR) |', '|---|--:|--:|--:|--:|--:|');
    for (const [path, unit, label] of METRICS) {
      if (!before.metrics[path] && !after.metrics[path]) continue;
      lines.push(row(`${label}${unit ? ` (${unit})` : ''}`, unit, before.metrics[path], after.metrics[path]));
    }
  }
  return lines.join('\n');
}
