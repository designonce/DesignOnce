// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The orthographic camera's depth range, as Cinema works it out (`fog_view/src/clip_depth.rs` and
// `live.rs`, `legacy_clip_planes`): the depth of every corner of every shown box along the view,
// from the target, with a margin of the view's height (at least 1 mm) on each side. The camera
// sits at the target, so `near` is negative where the model is in front of the target.
//
// An orbit ends with the target moved along the view to the depth of its pivot
// (`camera_motion::motion::normalize_depth`), which in orthographic does not change the picture.
// With a pivot on the model's surface the target is then off the model's centre, so a range from
// the model's bounding sphere about the target would cut the model; the corners' depths do not.

/** A box in its own space, and the column-major matrices that place it in the world. */
export type PlacedBox = {
  min: readonly [number, number, number];
  max: readonly [number, number, number];
  matrices: ReadonlyArray<ArrayLike<number>>;
};

/** Exact depths of the shown box corners, without the camera clipping margin. */
export function shownDepthRange(
  boxes: readonly PlacedBox[],
  eye: readonly [number, number, number],
  direction: readonly [number, number, number],
): { near: number; far: number } {
  const length = Math.hypot(...direction) || 1;
  const d = direction.map((v) => v / length);
  let lo = Infinity;
  let hi = -Infinity;
  for (const box of boxes) {
    for (const m of box.matrices) {
      for (let corner = 0; corner < 8; corner += 1) {
        const x = corner & 1 ? box.max[0] : box.min[0];
        const y = corner & 2 ? box.max[1] : box.min[1];
        const z = corner & 4 ? box.max[2] : box.min[2];
        const wx = m[0] * x + m[4] * y + m[8] * z + m[12];
        const wy = m[1] * x + m[5] * y + m[9] * z + m[13];
        const wz = m[2] * x + m[6] * y + m[10] * z + m[14];
        const depth = (wx - eye[0]) * d[0] + (wy - eye[1]) * d[1] + (wz - eye[2]) * d[2];
        lo = Math.min(lo, depth);
        hi = Math.max(hi, depth);
      }
    }
  }
  return Number.isFinite(lo) ? { near: lo, far: hi } : { near: 0, far: 0 };
}

/** `near` and `far` for a camera at `target` looking along `direction`, `height` mm high. */
export function depthRange(
  boxes: readonly PlacedBox[],
  target: readonly [number, number, number],
  direction: readonly [number, number, number],
  height: number,
): { near: number; far: number } {
  const { near: lo, far: hi } = shownDepthRange(boxes, target, direction);
  const margin = Math.max(height, 1);
  return { near: lo - margin, far: hi + margin };
}
