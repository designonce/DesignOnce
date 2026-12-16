// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The library's inner classes, for the browser tests. Bundled as `internals.js` beside `cinema.js`.

import type { GolfModule } from '../../src/kernel/golf-types.ts';
import { kernelFile, loadGolfModule, startGolf } from '../../src/kernel/wasm-loader.ts';

export { Camera, cameraState } from '../../src/core/camera.ts';
export { Controls } from '../../src/core/controls.ts';
export { pixelRay, project, unproject } from '../../src/core/projection.ts';
export { CameraResolver } from '../../src/core/resolve-camera.ts';
export { defaultBindings } from '../../src/core/schemes.ts';
export { bodyChanges } from '../../src/kernel/changes.ts';
export { meshByFace, sampleEdges } from '../../src/kernel/mesh.ts';
export { decodeBase64, loadGolfModule } from '../../src/kernel/wasm-loader.ts';
export { BodyBuffers } from '../../src/render/body-buffers.ts';
export { DEFAULT_PART_COLOR, Scene } from '../../src/render/scene.ts';
export { threadLines, threadShades } from '../../src/transfer/read.ts';

/** golf, ready on the page. */
export async function loadGolf(): Promise<GolfModule> {
  return startGolf(kernelFile('golf_js.js'), await loadGolfModule());
}
export { Plane, Vector3 } from 'three';
export { namedView } from '../../src/core/navigation.ts';
export { Vec3 } from '../../src/core/vec3.ts';
export { capture } from '../../src/render/capture.ts';
export { SceneCubeHost } from '../../src/render/cube-host.ts';
export { PickScene, pickAt } from '../../src/render/pick.ts';
export { createRenderPort } from '../../src/render/port.ts';
export { ReferenceGizmos } from '../../src/render/reference-gizmos.ts';
export { TransformInput } from '../../src/render/transform-input.ts';
export { ViewCube } from '../../src/render/view-cube.ts';
