// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

const check = (ok, message) => {
  if (!ok) throw new Error(message);
};
const result = async (page) => {
  await page.waitForFunction(() => window.__result !== undefined);
  const result = await page.evaluate(() => window.__result);
  check(result.ok, JSON.stringify(result));
};

export async function run(page) {
  await result(page);
  const provenance = await page.evaluate(async () => {
    const provenance = await (await fetch('/dist/wheel-provenance.json')).json();
    for (const [name, expected] of Object.entries({
      ...provenance.assets,
      ...provenance.scripts,
    })) {
      const data = await (await fetch(`/dist/${name}`)).arrayBuffer();
      const actual = [...new Uint8Array(await crypto.subtle.digest('SHA-256', data))]
        .map((value) => value.toString(16).padStart(2, '0'))
        .join('');
      if (actual !== expected) throw new Error(`Installed artifact hash differs: ${name}`);
    }
    for (const workflow of ['review', 'spin']) {
      const folder = `/dist/installed/${workflow}/`;
      const [data, publish, bundle] = await Promise.all(
        [`${workflow}.json`, 'publish.json', 'bundle.json'].map(async (name) =>
          (await fetch(`${folder}${name}`)).json(),
        ),
      );
      const selected = bundle.model;
      if (
        !selected ||
        selected.fingerprint !== data.fingerprint ||
        data.model !== selected.path ||
        !data.model.startsWith('models/') ||
        publish.entry !== 'artifact.html' ||
        !publish.files.includes(data.model) ||
        publish.files.includes(publish.entry)
      )
        throw new Error(`${workflow}: installed page did not publish its selected nested model`);
      if (!(await fetch(`${folder}${data.model}`)).ok)
        throw new Error(`${workflow}: installed model is not served at its declared path`);
      for (const [name, expected] of Object.entries(provenance.assets)) {
        if (!publish.files.includes(name))
          throw new Error(`${workflow}: installed runtime not published: ${name}`);
        const bytes = await (await fetch(`${folder}${name}`)).arrayBuffer();
        const actual = [...new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))]
          .map((value) => value.toString(16).padStart(2, '0'))
          .join('');
        if (actual !== expected) throw new Error(`${workflow}: installed runtime differs: ${name}`);
      }
    }
    if (!provenance.installed.package.startsWith(provenance.installed.prefix))
      throw new Error('Runtime origin is outside the installed environment');
    return provenance;
  });
  const origin = new URL(page.url()).origin;
  const browser = page.context().browser();
  const fallback = await browser.newContext();
  try {
    const refused = [];
    await fallback.route('**/*.wasm', (route) => {
      refused.push(route.request().url());
      return route.abort();
    });
    const requests = [];
    fallback.on('request', (request) => requests.push(request.url()));
    const fresh = await fallback.newPage();
    await fresh.goto(`${origin}/`);
    await result(fresh);
    check(refused.length > 0, 'Fallback must attempt a WASM fetch in a fresh context');
    check(
      requests.some((url) => url.endsWith('/golf_js_wasm.js')),
      'Fallback must load the installed base64 module',
    );
  } finally {
    await fallback.close();
  }
  const lazy = await browser.newContext();
  try {
    const requests = [];
    lazy.on('request', (request) => requests.push(request.url()));
    const fresh = await lazy.newPage();
    await fresh.goto(`${origin}/installed-lazy.html`);
    await fresh.waitForFunction(() => window.lazy !== undefined);
    check(
      !requests.some((url) => url.endsWith('.wasm')),
      'Lazy transfer load must not fetch the kernel',
    );
    await fresh.evaluate(async () => {
      await window.lazy.viewer.inspect(window.lazy.model.find('pin'));
      window.lazy.viewer.dispose();
    });
    check(
      requests.some((url) => url.endsWith('.wasm')),
      'Inspection must load the installed kernel',
    );
  } finally {
    await lazy.close();
  }
  await page.evaluate((provenance) => {
    window.__result = {
      ok: true,
      installedVersion: provenance.version,
      wheelHashes: provenance.wheels,
    };
  }, provenance);
}
