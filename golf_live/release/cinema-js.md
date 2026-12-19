<!-- Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 -->

[![Golf by DesignOnce · A mounting plate in wireframe](https://raw.githubusercontent.com/designonce/DesignOnce/main/docs/brand/cinema-js-v1.png)](https://www.designonce.ai/golf/)

# Cinema JS · A 3D viewer for Golf

Put an interactive CAD model in a web page with `@design-once/cinema-js`. Open STEP, STL or Golf
files, pick a face, measure an edge or cut a section through an assembly.

[Golf website](https://www.designonce.ai/golf/) ·
[Viewer API](https://github.com/designonce/DesignOnce/tree/main/cinema_js) ·
[DesignOnce](https://www.designonce.ai/)

## Open a STEP file

Save the
[sample plate](https://raw.githubusercontent.com/designonce/DesignOnce/main/golf/comparisons/reference/plate_with_holes.step)
as `part.step`, or download it with curl.

```sh
repo=https://raw.githubusercontent.com/designonce/DesignOnce/main
curl -fL "$repo/golf/comparisons/reference/plate_with_holes.step" -o part.step
```

Save this as `index.html` in the same directory.

```html
<meta charset="utf-8">
<div id="viewer" style="height: 70vh"></div>
<script type="module">
  import { createViewer } from
    'https://cdn.jsdelivr.net/npm/@design-once/cinema-js@{{version}}/cinema.js';

  const host = document.querySelector('#viewer');
  const viewer = createViewer(host, { kernel: 'page' });
  await viewer.load('./part.step');
</script>
```

In that directory, start a local server with Python 3.

```sh
python3 -m http.server 8000 --bind 127.0.0.1
```

Open <http://127.0.0.1:8000/>. The viewer shows a plate with six holes. Left-click a face to select
it. Drag with the right mouse button to rotate the plate. Scroll to zoom.

![Cinema JS showing the sample plate with six holes and the view cube](https://raw.githubusercontent.com/designonce/DesignOnce/main/docs/brand/cinema-viewer-v1.png)

The CDN example runs the kernel on the page to avoid cross-origin worker restrictions. An exact
version in the Cinema URL loads the same version of
[Golf JS](https://www.npmjs.com/package/@design-once/golf-js). Tags such as `@latest` and version
ranges require an explicit kernel URL.

## Host the viewer yourself

```sh
npm install --save-exact @design-once/cinema-js@{{version}}
npm install --save-exact @design-once/golf-js@{{version}}
```

TypeScript types are not shipped yet.

- **Worker** · Cinema runs the kernel in a worker by default. Keep `worker.js` beside `cinema.js`.
- **One directory** · Serve `cinema.js`, `worker.js`, `golf_js.js`, `golf_js_bg.wasm` and
  `golf_js_wasm.js` together. The last file provides a fallback for blocked binary downloads.
- **Separate directories** · Set the location of the three kernel files as shown below.

```js
const viewer = createViewer(document.querySelector('#viewer'), {
  assets: { kernelBaseUrl: new URL('./kernel/', document.baseURI).href }
});
```

Cinema resolves `kernelBaseUrl` relative to `cinema.js`. The example uses the page URL as the base
instead.

Golf is open source under the MIT or Apache-2.0 license. Its APIs change often.
[Report a problem](https://github.com/designonce/DesignOnce/issues).
