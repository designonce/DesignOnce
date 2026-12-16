// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { GROUP_COLOURS, type GroupColour, groupHex } from '../api/groups.ts';

/** Chooses the group for new selections and references. */
export class GroupDots {
  readonly element = document.createElement('div');
  private readonly group: () => GroupColour;
  private readonly choose: (colour: GroupColour) => void;
  private readonly hasContent: () => boolean;
  constructor(
    parent: HTMLElement,
    group: () => GroupColour,
    choose: (colour: GroupColour) => void,
    hasContent: () => boolean,
  ) {
    this.group = group;
    this.choose = choose;
    this.hasContent = hasContent;
    this.element.className = 'golf-group-dots';
    this.element.style.cssText =
      'position:absolute;bottom:12px;left:50%;transform:translateX(-50%);display:flex;gap:8px;align-items:center;pointer-events:auto;z-index:4';
    for (const colour of GROUP_COLOURS) {
      const button = document.createElement('button');
      button.type = 'button';
      button.dataset.colour = colour;
      button.setAttribute('aria-label', `${colour[0].toUpperCase()}${colour.slice(1)} group`);
      button.style.cssText = `box-sizing:border-box;min-width:0;min-height:0;flex:none;width:22px;height:22px;border-radius:50%;background:${groupHex(colour)};cursor:pointer;border:3px solid transparent;padding:0`;
      button.addEventListener('click', () => {
        this.choose(colour);
        this.update();
      });
      this.element.append(button);
    }
    parent.append(this.element);
    this.update();
  }
  setVisible(on: boolean): void {
    this.element.style.display = on ? 'flex' : 'none';
  }
  update(): void {
    for (const child of this.element.children) {
      const button = child as HTMLButtonElement;
      if (!button.dataset.colour) continue;
      button.style.display = this.hasContent() ? '' : 'none';
      const active = button.dataset.colour === this.group();
      button.setAttribute('aria-pressed', String(active));
      (button as HTMLElement).style.boxShadow = active ? '0 0 0 2px var(--golf-text)' : '';
    }
  }
  dispose(): void {
    this.element.remove();
  }
}
