// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

/** Build keyboard-accessible finding buttons from text and saved presentations. */
export function renderFindings({ list, findings, presenter, model, version, onSelect, message }) {
  list.replaceChildren();
  const buttons = findings.map(({ title, text, presentation }) => {
    const item = document.createElement('li');
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'component-finding';
    button.setAttribute('aria-pressed', 'false');
    const heading = document.createElement('strong');
    heading.textContent = title;
    const body = document.createElement('span');
    body.textContent = text;
    button.append(heading, body);
    button.addEventListener('click', async () => {
      try {
        onSelect?.();
        // Diff modes hide instances. Restore visibility and file colours before presenting.
        const restore = (part) => {
          part.hidden = false;
          part.style(null);
          if (part.children) part.children.forEach(restore);
        };
        model.children.forEach(restore);
        await presenter.present(presentation, version);
        for (const other of buttons) other.setAttribute('aria-pressed', String(other === button));
        if (message) message.hidden = true;
      } catch (error) {
        if (message) {
          message.textContent = `Finding did not load: ${error.message}`;
          message.hidden = false;
        }
        console.error(error);
      }
    });
    item.append(button);
    list.append(item);
    return button;
  });
  return { clear() { for (const button of buttons) button.setAttribute('aria-pressed', 'false'); } };
}
