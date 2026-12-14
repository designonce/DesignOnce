// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Material, Plane } from 'three';

/** Ordinary planes all keep a point; union planes keep it when any of them does. */
export type SectionClip = { ordinary: Plane[]; union: Plane[]; inverse?: boolean };
const clips = new WeakMap<Material, SectionClip>();
const installed = new WeakSet<Material>();

/** Uses Three's camera-space planes, but combines the two groups separately. */
export function sectionClip(material: Material, clip: SectionClip): void {
  const before = clips.get(material);
  clips.set(material, clip);
  material.clippingPlanes = [...clip.ordinary, ...clip.union];
  material.clipIntersection = false;
  if (!installed.has(material)) {
    installed.add(material);
    const compile = material.onBeforeCompile;
    const key = material.customProgramCacheKey.bind(material);
    // Capture the original key before installing the wrapper: some materials derive it from
    // onBeforeCompile, which would otherwise lose the original shader's identity.
    const baseKey = key();
    material.customProgramCacheKey = () => {
      const c = clips.get(material) ?? clip;
      return `${baseKey}|sections:${c.ordinary.length}:${c.union.length}:${!!c.inverse}`;
    };
    material.onBeforeCompile = (shader, renderer) => {
      compile.call(material, shader, renderer);
      const c = clips.get(material) ?? clip;
      if (c.ordinary.length + c.union.length === 0) return;
      const outside = (i: number) =>
        `(dot(vClipPosition, clippingPlanes[${i}].xyz) > clippingPlanes[${i}].w)`;
      const ordinary = c.ordinary.map((_, i) => outside(i)).join(' || ') || 'false';
      const union = c.union.map((_, i) => outside(c.ordinary.length + i)).join(' && ') || 'false';
      const rejected = `((${ordinary}) || (${union}))`;
      shader.fragmentShader = shader.fragmentShader.replace(
        '#include <clipping_planes_fragment>',
        `#if NUM_CLIPPING_PLANES > 0\nif (${c.inverse ? `!${rejected}` : rejected}) discard;\n#endif`,
      );
    };
  }
  if (
    !before ||
    before.ordinary.length !== clip.ordinary.length ||
    before.union.length !== clip.union.length ||
    !!before.inverse !== !!clip.inverse
  )
    material.needsUpdate = true;
}

/** Depth, identity and outline passes must use the same test as the visible surface. */
export function copySectionClip(material: Material, source: Material): void {
  const clip = clips.get(source);
  if (clip) sectionClip(material, clip);
  else {
    material.clippingPlanes = source.clippingPlanes;
    material.clipIntersection = source.clipIntersection;
    if (installed.has(material))
      sectionClip(material, {
        ordinary: source.clipIntersection ? [] : (source.clippingPlanes ?? []),
        union: source.clipIntersection ? (source.clippingPlanes ?? []) : [],
      });
  }
}
