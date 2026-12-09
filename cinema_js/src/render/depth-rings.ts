// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { GreaterDepth, LessEqualDepth, Mesh, MeshBasicMaterial, TorusGeometry } from 'three';

export const COVERED_OPACITY = 0.3;

/** Material settings for a solid front pass and a faint covered pass against model depth. */
export function depthPasses(opacity = 1) {
  return [
    { depthFunc: LessEqualDepth, depthWrite: false, transparent: opacity < 1, opacity },
    {
      depthFunc: GreaterDepth,
      depthWrite: false,
      transparent: true,
      opacity: opacity * COVERED_OPACITY,
    },
  ] as const;
}

/** Full rings drawn twice against the model depth, with the same geometry for both passes. */
export function depthRings(
  colors: readonly number[],
  strokeFraction: number,
): {
  rings: Mesh[];
  geometry: TorusGeometry;
  materials: MeshBasicMaterial[];
} {
  const geometry = new TorusGeometry(1, strokeFraction / 2, 8, 96);
  const rings: Mesh[] = [];
  const materials: MeshBasicMaterial[] = [];
  const turns: Array<[number, number]> = [
    [0, Math.PI / 2],
    [Math.PI / 2, 0],
    [0, 0],
  ];
  colors.forEach((color, i) => {
    for (const pass of depthPasses()) {
      const material = new MeshBasicMaterial({ color, ...pass });
      const ring = new Mesh(geometry, material);
      ring.rotation.set(turns[i][0], turns[i][1], 0);
      ring.userData.axis = ['X', 'Y', 'Z'][i];
      rings.push(ring);
      materials.push(material);
    }
  });
  return { rings, geometry, materials };
}
