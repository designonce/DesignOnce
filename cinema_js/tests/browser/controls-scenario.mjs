// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Playwright sends trusted keys: dispatchEvent does not perform native button activation.
export async function run(page) {
  await page.waitForFunction(
    () => window.__controlsReady !== undefined || window.__result !== undefined,
  );
  const early = await page.evaluate(() => window.__result);
  if (early && !early.ok) throw new Error(early.error);
  try {
    await page.evaluate(() => {
      window.__widgetKeys = [];
      document.addEventListener('keydown', (event) => {
        if (event.target.closest?.('.golf-view-cube'))
          window.__widgetKeys.push({ key: event.key, prevented: event.defaultPrevented });
      });
    });
    const button = (label) => page.getByRole('button', { name: label, exact: true });
    const state = () =>
      page.evaluate(() => ({
        measure: window.__controlsReady.measureTool.on,
        reference: window.__controlsReady.referenceTool.on,
      }));
    await button('Measure surfaces').focus();
    await page.keyboard.press('Enter');
    if (!(await state()).measure) throw new Error('Enter did not activate measurement');
    await page.keyboard.press('Space');
    if ((await state()).measure) throw new Error('Space did not deactivate measurement');
    await button('References').focus();
    await page.keyboard.press('Space');
    if (!(await state()).reference) throw new Error('Space did not activate references');
    await page.keyboard.press('Enter');
    if ((await state()).reference) throw new Error('Enter did not deactivate references');
    await button('Measure surfaces').focus();
    const focus = await page.evaluate(() => {
      const root = document.querySelector(
        '#viewer .golf-view-cube:has(button[data-control="hidden-edges"])',
      );
      const button = root.querySelector('button[aria-label="Measure surfaces"]');
      const path = root.querySelector('path[data-tool="measurement"]');
      return {
        visible: button.matches(':focus-visible'),
        segment: path.hasAttribute('data-focus'),
        fill: getComputedStyle(path).fill,
        normal: getComputedStyle(root.querySelector('path[data-tool="section"]')).fill,
      };
    });
    if (!focus.visible || !focus.segment || focus.fill === focus.normal)
      throw new Error(`keyboard focus must light the segment: ${JSON.stringify(focus)}`);
    const bareIcon = async (icon, label) => {
      const style = await icon.evaluate((element) => {
        const computed = getComputedStyle(element);
        return {
          outline: computed.outlineStyle,
          border: computed.borderTopWidth,
          shadow: computed.boxShadow,
          background: computed.backgroundColor,
        };
      });
      if (
        style.outline !== 'none' ||
        style.border !== '0px' ||
        style.shadow !== 'none' ||
        style.background !== 'rgba(0, 0, 0, 0)'
      )
        throw new Error(`${label}: icon button has a square: ${JSON.stringify(style)}`);
    };
    await bareIcon(button('Measure surfaces'), 'keyboard-focused ruler');
    // Both hit targets of a wheel choice must show the same icon and segment style.
    const wheel = async (container, name, key, angle, radius, sweep) => {
      const icon = page.locator(`${container} button[aria-label="${name}"]`);
      const path = page.locator(`${container} path[${key}]`);
      const style = () =>
        page.evaluate(
          ([container, name, key]) => {
            const root = document.querySelector(container);
            const button = [...root.querySelectorAll('button')].find(
              (item) => item.getAttribute('aria-label') === name,
            );
            const segment = root.querySelector(`path[${key}]`);
            return {
              color: getComputedStyle(button).color,
              background: getComputedStyle(button).backgroundColor,
              fill: getComputedStyle(segment).fill,
              primary: (() => {
                const sample = document.createElement('span');
                sample.style.color = 'var(--golf-primary)';
                root.append(sample);
                const color = getComputedStyle(sample).color;
                sample.remove();
                return color;
              })(),
            };
          },
          [container, name, key],
        );
      await page.mouse.move(0, 0);
      const normal = await style();
      const box = await icon.boundingBox();
      await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
      const overIcon = await style();
      const point = await path.evaluate(
        (element, { angle, radius, sweep }) => {
          const svg = element.ownerSVGElement;
          const radians = ((angle + sweep * 0.36) * Math.PI) / 180;
          const local = svg.createSVGPoint();
          local.x = 104 + radius * Math.cos(radians);
          local.y = 104 + radius * Math.sin(radians);
          const screen = local.matrixTransform(svg.getScreenCTM());
          return { x: screen.x, y: screen.y };
        },
        { angle, radius, sweep },
      );
      await page.mouse.move(point.x, point.y);
      const overSegment = await style();
      if (JSON.stringify(overIcon) !== JSON.stringify(overSegment))
        throw new Error(
          `${name}: icon and segment hover differ: ${JSON.stringify({ overIcon, overSegment })}`,
        );
      if (
        overSegment.color !== overSegment.primary ||
        overSegment.background !== 'rgba(0, 0, 0, 0)' ||
        overSegment.background !== normal.background
      )
        throw new Error(
          `${name}: hover should turn the icon blue without a square: ${JSON.stringify(overSegment)}`,
        );
      if (
        overSegment.fill === normal.fill &&
        !((await icon.getAttribute('aria-pressed')) === 'true')
      )
        throw new Error(`${name}: segment did not lighten on hover`);
      await page.mouse.move(0, 0);
      const left = await style();
      if (JSON.stringify(left) !== JSON.stringify(normal))
        throw new Error(`${name}: hover did not clear: ${JSON.stringify({ normal, left })}`);
    };
    await page.evaluate(() => document.activeElement.blur());
    for (const [index, name, key] of [
      [0, 'Dark mode', 'data-tool="theme"'],
      [1, 'Visible edges', 'data-tool="hidden-edges"'],
      [2, 'Measure surfaces', 'data-tool="measurement"'],
      [3, 'References', 'data-tool="references"'],
      [4, 'Section', 'data-tool="section"'],
    ])
      await wheel(
        '#viewer .golf-view-cube:has(button[data-control="hidden-edges"])',
        name,
        key,
        166 - index * 28,
        84,
        28,
      );
    await button('References').click();
    for (const [index, name] of ['Point', 'Axis', 'Plane'].entries())
      await wheel(
        '#viewer .golf-reference-ring',
        name,
        `data-reference="${name.toLowerCase()}"`,
        110 - index * ((28 * 98) / 130),
        116,
        (28 * 98) / 130,
      );
    await button('References').click();
    // Clicking leaves the button focused in the browser. Only the icon and its arc should change.
    const clicked = async (icon, label) => {
      await icon.click();
      await page.mouse.move(0, 0);
      await bareIcon(icon, label);
    };
    for (const theme of ['light', 'dark']) {
      await page.evaluate((value) => window.__controlsReady.set({ theme: value }), theme);
      const root = '#viewer .golf-view-cube:has(button[data-control="hidden-edges"])';
      await clicked(page.locator(`${root} button[data-control="theme"]`), `${theme} theme`);
      // Restore the theme so the following checks cover the requested colours.
      await page.evaluate((value) => window.__controlsReady.set({ theme: value }), theme);
      await clicked(button('Measure surfaces'), `${theme} ruler`);
      await clicked(button('Measure surfaces'), `${theme} ruler off`);
      await clicked(button('Section'), `${theme} section`);
      await clicked(button('Section'), `${theme} section off`);
      await clicked(button('References'), `${theme} references`);
      for (const name of ['Point', 'Axis', 'Plane'])
        await clicked(button(name), `${theme} ${name}`);
      await clicked(button('References'), `${theme} references off`);
    }
    await page.evaluate(() => document.activeElement.blur());
    const before = await page.evaluate(() => window.__controlsReady.camera.toJSON());
    await button('Roll clockwise 45°').focus();
    await page.keyboard.press('Enter');
    await page.waitForTimeout(650);
    const after = await page.evaluate(() => window.__controlsReady.camera.toJSON());
    if (JSON.stringify(before) === JSON.stringify(after))
      throw new Error('Enter did not roll view');
    const keys = await page.evaluate(() => window.__widgetKeys);
    if (keys.length !== 5 || keys.some(({ prevented }) => prevented))
      throw new Error(
        `focused buttons must keep native Enter/Space handling: ${JSON.stringify(keys)}`,
      );
  } finally {
    await page.evaluate(() => window.__controlsRelease());
  }
}
