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
