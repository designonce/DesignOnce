// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

/** Give an icon and its separate SVG segment the same hover and keyboard focus style. */
export function bindWheelHover(
  button: HTMLButtonElement,
  path: SVGPathElement,
  signal: AbortSignal,
): void {
  const hover = (on: boolean) => {
    button.toggleAttribute('data-hover', on);
    path.toggleAttribute('data-hover', on);
  };
  for (const element of [button, path]) {
    element.addEventListener('pointerenter', () => hover(true), { signal });
    element.addEventListener('pointerleave', () => hover(false), { signal });
  }
  button.addEventListener(
    'focus',
    () => path.toggleAttribute('data-focus', button.matches(':focus-visible')),
    { signal },
  );
  button.addEventListener('blur', () => path.removeAttribute('data-focus'), { signal });
}
