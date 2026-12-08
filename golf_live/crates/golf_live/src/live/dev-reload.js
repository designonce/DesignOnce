// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

(() => {
  const revision = document.currentScript.dataset.revision;
  const interval = 1000;
  let closed = false;
  window.addEventListener('pagehide', () => { closed = true; });
  async function check() {
    try {
      const response = await fetch('/dev-revision', { cache: 'no-store' });
      if (response.ok && (await response.text()) !== revision && !closed) {
        location.reload();
        return;
      }
    } catch {
      // Retry after a temporary server or source-file interruption.
    }
    if (!closed) window.setTimeout(check, interval);
  }
  window.setTimeout(check, interval);
})();
