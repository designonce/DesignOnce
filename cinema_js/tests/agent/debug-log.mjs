// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Records what the page's viewers cost, for finding leaks and needless drawing on a real GPU. Every
// two seconds it posts one line to the test server's `/debug`, which step.mjs appends to
// `debug-<page>.jsonl` in its `--out` folder: frames drawn since the last line, three.js's
// geometries, textures and shader programs, the JS heap, long tasks, lost WebGL contexts and
// errors. `?debug=0` turns it off. `zoomReadout` shows each viewer's zoom under it. Each drag on a
// viewer, by finger or mouse, also posts a `drag` line: how far the pointer went in page and screen
// pixels, how many events and merged samples came, how far the view turned, and how far the model
// point first under the pointer ended from it on the screen.

/** Shows a viewer's zoom under its element: the view's height, mm per device pixel, the zoom
 * against the height when the model was fitted, and the heights the controls zoom within. */
export function zoomReadout(viewer, element) {
  const line = document.createElement('div');
  line.className = 'zoom-readout';
  line.style.cssText = 'font: 12px/1.4 ui-monospace, monospace; color: #555; padding: 2px 0';
  element.after(line);
  let fitted;
  let scheduled = false;
  const mm = (v) =>
    v >= 1
      ? `${v.toPrecision(4)} mm`
      : v >= 1e-3
        ? `${(v * 1e3).toPrecision(4)} µm`
        : `${(v * 1e6).toPrecision(4)} nm`;
  const show = () => {
    const height = viewer.camera.height;
    fitted ??= height;
    const pixels = (viewer.three.renderer.domElement.clientHeight || 1) * (devicePixelRatio || 1);
    const limits = viewer.heightLimits;
    const range = limits ? `limits ${mm(limits.min)} to ${mm(limits.max)}` : 'no limits';
    line.textContent = `height ${mm(height)} · ${mm(height / pixels)}/px · zoom ×${(fitted / height).toPrecision(3)} · ${range}`;
  };
  // One update a frame, however many camera changes it has.
  viewer.on('camerachange', () => {
    if (!scheduled) {
      scheduled = true;
      requestAnimationFrame(() => {
        scheduled = false;
        show();
      });
    }
  });
  show();
  return {
    reset: () => {
      fitted = undefined;
      show();
    },
  };
}

const page = location.pathname.split('/').pop().replace('.html', '');
const session = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
const viewers = [];
const longTasks = { count: 0, ms: 0, worst: 0 };
const events = [];

const send = (line) =>
  fetch('./debug', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ page, session, t: Math.round(performance.now()), ...line }),
    keepalive: true,
  }).catch(() => {});

/** Starts recording; `register` adds each viewer as the page makes it. */
export function startDebugLog() {
  if (new URL(location.href).searchParams.get('debug') === '0') {
    return { register: () => {} };
  }
  try {
    new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) {
        longTasks.count += 1;
        longTasks.ms += entry.duration;
        longTasks.worst = Math.max(longTasks.worst, entry.duration);
      }
    }).observe({ type: 'longtask', buffered: true });
  } catch {
    // No long task timing in this browser.
  }
  addEventListener('error', (e) => events.push({ error: String(e.message ?? e) }));
  addEventListener('unhandledrejection', (e) => events.push({ rejection: String(e.reason) }));
  document.addEventListener('visibilitychange', () => events.push({ hidden: document.hidden }));
  send({ start: true, userAgent: navigator.userAgent, cores: navigator.hardwareConcurrency });
  setInterval(() => {
    const memory = performance.memory;
    send({
      hidden: document.hidden,
      heapMB: memory && Math.round(memory.usedJSHeapSize / 1e6),
      heapTotalMB: memory && Math.round(memory.totalJSHeapSize / 1e6),
      longTasks: { ...longTasks, ms: Math.round(longTasks.ms), worst: Math.round(longTasks.worst) },
      events: events.splice(0),
      viewers: viewers.map(sample),
    });
    longTasks.count = 0;
    longTasks.ms = 0;
    longTasks.worst = 0;
  }, 2000);
  return {
    /** Adds a viewer: `three` gives its renderer, `name` labels its lines. */
    register(name, three, viewer) {
      const { renderer } = three();
      const gl = renderer.getContext();
      const info = gl.getExtension('WEBGL_debug_renderer_info');
      const entry = { name, renderer, viewer, lastFrame: renderer.info.render.frame, lost: 0 };
      renderer.domElement.addEventListener('webglcontextlost', () => {
        entry.lost += 1;
        events.push({ contextLost: name });
      });
      viewers.push(entry);
      if (viewer) {
        traceDrags(name, viewer, renderer.domElement);
      }
      send({
        viewer: name,
        gpu: info ? gl.getParameter(info.UNMASKED_RENDERER_WEBGL) : gl.getParameter(gl.RENDERER),
        contexts: document.querySelectorAll('canvas').length,
      });
    },
  };
}

function sample(entry) {
  const { info } = entry.renderer;
  const frames = info.render.frame - entry.lastFrame;
  entry.lastFrame = info.render.frame;
  return {
    name: entry.name,
    frames,
    calls: info.render.calls,
    triangles: info.render.triangles,
    geometries: info.memory.geometries,
    textures: info.memory.textures,
    programs: info.programs?.length ?? 0,
    lost: entry.lost,
    height: entry.viewer?.camera.height,
    mmPerPixel:
      entry.viewer &&
      entry.viewer.camera.height /
        ((entry.renderer.domElement.clientHeight || 1) * (devicePixelRatio || 1)),
    limits: entry.viewer?.heightLimits ?? undefined,
  };
}

/** Posts one `drag` line for each drag on `canvas`, as above. */
function traceDrags(name, viewer, canvas) {
  const drags = new Map();
  const options = { capture: true, passive: true };
  const direction = () => [...viewer.camera.direction];
  canvas.addEventListener(
    'pointerdown',
    (event) => {
      const hit = viewer.pickAt(event).find((h) => h.kind === 'face');
      drags.set(event.pointerId, {
        device: event.pointerType,
        start: [event.clientX, event.clientY],
        screenStart: [event.screenX, event.screenY],
        last: [event.clientX, event.clientY],
        screenLast: [event.screenX, event.screenY],
        time: event.timeStamp,
        direction: direction(),
        point: hit?.point,
        events: 0,
        samples: 0,
        offsets: [],
        fingers: drags.size + 1,
      });
    },
    options,
  );
  canvas.addEventListener(
    'pointermove',
    (event) => {
      const drag = drags.get(event.pointerId);
      if (!drag) return;
      drag.events += 1;
      drag.samples += event.getCoalescedEvents?.().length ?? 1;
      drag.last = [event.clientX, event.clientY];
      drag.screenLast = [event.screenX, event.screenY];
      drag.fingers = Math.max(drag.fingers, drags.size);
      // Where the point first under the pointer is now, against the pointer, after this frame.
      if (drag.point) {
        requestAnimationFrame(() => {
          const at = viewer.screenPosition(drag.point);
          const rect = canvas.getBoundingClientRect();
          drag.offsets.push(
            Math.hypot(rect.left + at.x - drag.last[0], rect.top + at.y - drag.last[1]),
          );
        });
      }
    },
    options,
  );
  for (const type of ['pointerup', 'pointercancel']) {
    canvas.addEventListener(
      type,
      (event) => {
        const drag = drags.get(event.pointerId);
        drags.delete(event.pointerId);
        if (!drag || drag.events === 0) return;
        // After the view has settled, how far it turned.
        setTimeout(() => {
          const now = direction();
          const dot = now.reduce((sum, v, i) => sum + v * drag.direction[i], 0);
          const offsets = drag.offsets;
          send({
            drag: name,
            end: type,
            device: drag.device,
            fingers: drag.fingers,
            dpr: devicePixelRatio,
            canvas: [canvas.clientWidth, canvas.clientHeight],
            pageTravel: Math.round(
              Math.hypot(drag.last[0] - drag.start[0], drag.last[1] - drag.start[1]),
            ),
            screenTravel: Math.round(
              Math.hypot(
                drag.screenLast[0] - drag.screenStart[0],
                drag.screenLast[1] - drag.screenStart[1],
              ),
            ),
            ms: Math.round(event.timeStamp - drag.time),
            events: drag.events,
            samples: drag.samples,
            turnedDegrees: Number(((Math.acos(Math.min(1, dot)) * 180) / Math.PI).toFixed(2)),
            options: {
              orbitPivot: viewer.orbitPivot,
              modelClickPivot: viewer.modelClickPivot,
              motionSmoothing: viewer.motionSmoothing,
            },
            pointOffsetMean: offsets.length
              ? Number((offsets.reduce((a, b) => a + b, 0) / offsets.length).toFixed(1))
              : null,
            pointOffsetMax: offsets.length ? Number(Math.max(...offsets).toFixed(1)) : null,
          });
        }, 700);
      },
      options,
    );
  }
}
