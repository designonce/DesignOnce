// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Threads a part records and does not model, shaded on their faces as CAD programs show them
// (DESIGN.md §7.4): the faces are lit as if they had the thread's ridges, with the flanks of an ISO
// profile along a helix of the thread's pitch, hand and starts. The fragment shader works out where
// each point is on the profile and tilts the normal on the flanks, so the scene's lights do the
// rest. One texture per body: a column per face index, and four rows of the face's thread, or a
// pitch of 0 for none.

import { DataTexture, FloatType, RGBAFormat } from 'three';
import type { ThreadShade } from '../kernel/mesh.ts';

/**
 * The rows of a face's thread: origin and pitch; axis and signed starts; x and the phase of a
 * ridge's middle; extent and the crest's and root's half widths, in pitches.
 */
const ROWS = 4;

/** The angle between an ISO thread's flank and the plane square to its axis. */
const FLANK = Math.PI / 6;

export class ThreadTexture {
  texture: DataTexture = make(1);

  /**
   * Writes `threads` in place of those before, each on its faces' columns; `faceIndexOf` gives a
   * face's column.
   */
  set(threads: readonly ThreadShade[], faceIndexOf: (id: string) => number): void {
    const columns = threads.flatMap((thread) =>
      thread.faces.map((face) => [faceIndexOf(face), thread] as const),
    );
    const width = Math.max(1, ...columns.map(([column]) => column + 1));
    const texture = make(width);
    const data = texture.image.data as Float32Array;
    for (const [column, t] of columns) {
      // A left-hand thread's ridge goes back along the axis as it turns.
      const starts = t.leftHand ? -t.starts : t.starts;
      // In a hole, x crosses a groove: the ridge, the thread's material, is half a pitch on.
      const phase = t.external ? t.phase : t.phase + t.pitch / 2;
      // The basic profile's flats are an eighth of a pitch wide at the major diameter and a
      // quarter at the minor. A shaft's crest is at the major diameter, a hole's at the minor.
      const [crest, root] = t.external ? [1 / 16, 1 / 8] : [1 / 8, 1 / 16];
      const rows = [
        [...t.origin, t.pitch],
        [...t.axis, starts],
        [...t.x, phase],
        [t.extent[0], t.extent[1], crest, root],
      ];
      rows.forEach((row, r) => {
        data.set(row, (r * width + column) * 4);
      });
    }
    this.texture.dispose();
    this.texture = texture;
  }

  dispose(): void {
    this.texture.dispose();
  }
}

function make(width: number): DataTexture {
  const texture = new DataTexture(
    new Float32Array(width * ROWS * 4),
    width,
    ROWS,
    RGBAFormat,
    FloatType,
  );
  texture.needsUpdate = true;
  return texture;
}

/** Vertex shader declarations (after `STYLE_VERTEX_PARS`, which declares `faceIndex`). */
export const THREAD_VERTEX_PARS = `uniform sampler2D threadMap;
flat out vec4 vThread[${ROWS}];
flat out mat3 vThreadToView;
out vec3 vThreadPoint;`;

/**
 * Vertex shader code that reads the face's thread, and passes on the point in the body's frame and
 * what turns the body's directions into the view's.
 */
export const THREAD_VERTEX = `// The texture is only as wide as the last face with a thread: past it, a face has none.
int threadColumn = int(faceIndex + 0.5);
bool threadAny = threadColumn < textureSize(threadMap, 0).x;
for (int row = 0; row < ${ROWS}; row++)
  vThread[row] = threadAny ? texelFetch(threadMap, ivec2(threadColumn, row), 0) : vec4(0.0);
vThreadPoint = position;
vThreadToView = mat3(modelViewMatrix);
#ifdef USE_INSTANCING
vThreadToView = vThreadToView * mat3(instanceMatrix);
#endif`;

/** Fragment shader declarations for `THREAD_FRAGMENT`. */
export const THREAD_FRAGMENT_PARS = `flat in vec4 vThread[${ROWS}];
flat in mat3 vThreadToView;
in vec3 vThreadPoint;`;

/**
 * Fragment shader code, after the normal is worked out, that tilts `normal` on a thread's flanks:
 * by the flank angle, towards the way along the face that the flank faces, which is along the axis
 * and back round it by the helix. The crest and root are flat. The tilt fades as one pitch nears a
 * few pixels, where the flanks would alias.
 */
export const THREAD_FRAGMENT = `{
  // Worked out for every point, as derivatives are not defined in branches.
  vec3 threadFrom = vThreadPoint - vThread[0].xyz;
  float threadAlong = dot(threadFrom, vThread[1].xyz);
  float threadPitches = (threadAlong - vThread[2].w) / max(vThread[0].w, 1e-6);
  float threadPixels = 1.0 / max(fwidth(threadPitches), 1e-6);
  float threadFade = clamp((threadPixels - 2.0) / 4.0, 0.0, 1.0);
  if (vThread[0].w > 0.0 && threadAlong >= vThread[3].x && threadAlong <= vThread[3].y) {
    // How far round the axis from x, in turns, times the signed starts: a ridge of a right-hand
    // thread is that many pitches further along.
    vec3 threadY = cross(vThread[1].xyz, vThread[2].xyz);
    float threadTurned = atan(dot(threadFrom, threadY), dot(threadFrom, vThread[2].xyz))
      / ${(2 * Math.PI).toFixed(9)} * vThread[1].w;
    float threadRidges = threadPitches - threadTurned;
    float threadOffset = threadRidges - floor(threadRidges + 0.5);
    float threadSlope = abs(threadOffset) > vThread[3].z && abs(threadOffset) < 0.5 - vThread[3].w
      ? sign(threadOffset)
      : 0.0;
    if (threadSlope != 0.0 && threadFade > 0.0) {
      vec3 threadRadial = threadFrom - threadAlong * vThread[1].xyz;
      vec3 threadRound = normalize(cross(vThread[1].xyz, threadRadial));
      vec3 threadUp = vThread[1].xyz / vThread[0].w
        - vThread[1].w / (${(2 * Math.PI).toFixed(9)} * max(length(threadRadial), 1e-6)) * threadRound;
      vec3 threadUpView = vThreadToView * threadUp;
      threadUpView = normalize(threadUpView - dot(threadUpView, normal) * normal);
      float threadAngle = ${FLANK.toFixed(9)} * threadFade;
      normal = normalize(cos(threadAngle) * normal + sin(threadAngle) * threadSlope * threadUpView);
    }
  }
}`;
