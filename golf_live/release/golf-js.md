<!-- Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 -->

[![Golf by DesignOnce · A washer in wireframe](https://raw.githubusercontent.com/designonce/DesignOnce/main/docs/brand/golf-js-v1.png)](https://www.designonce.ai/golf/)

# Golf JS · CAD in the browser

How much metal is in a washer? Cut one cylinder from another and measure the solid.
`@design-once/golf-js` runs the Golf CAD kernel in WebAssembly.

[Golf website](https://www.designonce.ai/golf/) ·
[JavaScript API](https://github.com/designonce/DesignOnce/tree/main/bindings/wasm/golf_js#contract)
· [DesignOnce](https://www.designonce.ai/)

## Make a washer

Save this as `washer.html`. Open it in a browser to measure a washer 2 mm thick.

```html
<meta charset="utf-8">
<output id="volume"></output>
<script type="module">
  import init, { Part } from
    'https://cdn.jsdelivr.net/npm/@design-once/golf-js@{{version}}/golf_js.js';

  await init();
  const washer = Part.cylinder(10, 2);
  washer.cut(Part.cylinder(3, 4));
  const result = document.querySelector('#volume');
  result.textContent = washer.volume().toFixed(1) + ' mm³';
</script>
```

The page shows **571.8 mm³**. Change the inner radius from 3 to 4 mm in the second cylinder. Reload
the page. The volume drops to **527.8 mm³**.

To start with an existing part, pass file bytes to `import_step` or `import_stl`. Use `export_step`
to share your design.

## Host the kernel yourself

```sh
npm install --save-exact @design-once/golf-js@{{version}}
```

For TypeScript, look for `golf_js.d.ts` in the package. If you use a bundler, copy the runtime files
into your public directory. Serve `golf_js.js`, `golf_js_bg.wasm` and `golf_js_wasm.js` from the
same directory. Import `golf_js.js` from that directory. Call `await init()` before you create a
part.

To show models in a web page, use [Cinema JS](https://www.npmjs.com/package/@design-once/cinema-js)
at the same exact version as Golf JS.

Golf is open source under the MIT or Apache-2.0 license. Its APIs change often.
[Report a problem](https://github.com/designonce/DesignOnce/issues).
