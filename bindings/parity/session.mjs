// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Drives golf_js's Session with the fixture of session.py, printing what it gives, one JSON line
// each, for check.sh to compare with what session.py prints through golf_py. golf_js draws no
// images: it checks the run without a preview and refuses a render request.

import { createRequire } from "node:module";
import { resolve } from "node:path";

const g = createRequire(import.meta.url)(resolve(process.argv[2], "golf_js.js"));

function list(List, items) {
  const out = new List();
  for (const item of items) out.push(item);
  return out;
}

function plate() {
  let part = g.Part.cuboid(40, 30, 5);
  const corners = [];
  for (const x of [-12, 12]) for (const y of [-8, 8]) corners.push(g.Location.translation(x, y, 2.5));
  part.hole(list(g.LocationList, corners), 2);
  const sorted = part.edges().parallel_to(part, g.Axis.Z).sort_along(part, g.Axis.X).to_array().slice(0, 4);
  part.fillet(list(g.EdgeList, sorted), 3);
  return part;
}

function post() {
  return g.Part.cylinder(4, 20, g.Location.translation(0, 0, 12.5));
}

// The reply's JSON, without what depends on the renderer's or the mesher's floating point.
function kept(reply) {
  const value = JSON.parse(reply.json());
  for (const f of value.ok?.files ?? []) delete f.check?.triangles;
  return value;
}

const phases = [];
const session = new g.Session();
const run = session.start_run();
run.show(plate(), "plate", [0.8, 0.3, 0.2], "stand", undefined);
run.show(post(), "post", undefined, "stand", 1);
if ("Renderer" in g || "render" in run) throw new Error("golf_js offers a renderer");
const checked = session.check_run(run, (phase) => phases.push(phase));
const value = kept(checked);
console.log(JSON.stringify({ check: value.ok.status, parts: value.ok.parts }));
console.log(JSON.stringify({ outputs: checked.outputs().map((o) => [o.name(), o.kind()]), phases }));
session.commit(run);
console.log(JSON.stringify({ names: session.names(), run: run.names() }));
const requests = [
  { method: "inspect", params: { part: "plate" } },
  { method: "inspect", params: { part: "post", summary: true } },
  { method: "validate", params: { part: "plate", chord: 0.05 } },
  { method: "contacts", params: { within: 1 } },
  { method: "export", params: { format: "step", folder: "." } },
  { method: "export", params: { format: "stl", folder: "." } },
  { method: "export", params: { format: "glb", folder: "." } },
  { method: "inspect", params: { part: "lid" } },
];
for (const request of requests) {
  const reply = session.handle(JSON.stringify(request), undefined);
  for (const output of reply.outputs()) {
    if (!(output.bytes() instanceof Uint8Array) || output.bytes().length === 0)
      throw new Error(`${output.name()} has no bytes`);
  }
  console.log(
    JSON.stringify({ request: request.method, reply: kept(reply), outputs: reply.outputs().map((o) => o.name()) }),
  );
}
const render = { method: "render", params: { views: ["front", "iso"], folder: "." } };
const refused = session.handle(JSON.stringify(render), undefined);
if (JSON.parse(refused.json()).error?.kind !== "bad_request" || refused.outputs().length !== 0) {
  throw new Error(`a render request gave ${refused.json()}`);
}
const restored = new g.Session();
const again = restored.start_run();
again.show(plate(), "plate", [0.8, 0.3, 0.2], "stand", undefined);
again.show(post(), "post", undefined, "stand", 1);
console.log(
  JSON.stringify({ restore: JSON.parse(restored.restore(again, undefined).json()) }),
);
