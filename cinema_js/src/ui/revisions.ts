// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import {
  ADDED_COLOR,
  REMOVED_COLOR,
  type RevisionOptions,
  type RevisionRegion,
  type RevisionRegions,
  type RevisionState,
} from '../api/revisions.ts';
import { installUiStyles, REVISION_THUMB } from './theme.ts';

/** How near a stop, as a part of a pair, a released drag snaps onto it. */
export const SNAP = 0.08;
/** The space kept between two stop labels, in CSS pixels. */
const LABEL_GAP = 8;

/**
 * The slider is owned by the viewer; input updates frames and completion commits state. Each stop
 * has a node on the track and a label above it; badges under the track turn the surfaces of each
 * kind of region on and off. A toggle at the other end of the badges turns the whole comparison
 * off; then the labels and track are hidden and the panel keeps only its row of badges.
 */
export class RevisionControl {
  private readonly root: HTMLElement;
  private readonly range: HTMLInputElement;
  private readonly labels: HTMLElement[] = [];
  private readonly labelRow: HTMLElement;
  private readonly nodes: HTMLElement[] = [];
  private readonly badges = new Map<RevisionRegion, HTMLButtonElement>();
  private readonly toggle: HTMLButtonElement;
  private readonly options: RevisionOptions;
  private readonly move: (position: number, commit: boolean) => void;
  private readonly resize: ResizeObserver | null = null;

  constructor(
    host: HTMLElement,
    options: RevisionOptions,
    move: (position: number, commit: boolean) => void,
    regions: Readonly<RevisionRegions> = { added: true, removed: true, common: true },
    showRegion: (region: RevisionRegion, on: boolean) => void = () => {},
    shown = true,
    show: (on: boolean) => void = () => {},
  ) {
    this.options = options;
    this.move = move;
    installUiStyles(host);
    const doc = host.ownerDocument;
    const last = options.stops.length - 1;
    this.root = doc.createElement('section');
    this.root.className = 'golf-revisions';
    this.root.setAttribute('aria-label', 'Revisions');
    this.range = doc.createElement('input');
    this.range.type = 'range';
    this.range.setAttribute('aria-label', 'Revision position');
    this.range.min = '0';
    this.range.max = String(last);
    this.range.step = 'any';
    this.range.addEventListener('input', () => this.move(Number(this.range.value), false));
    this.range.addEventListener('change', () => this.release());
    this.range.addEventListener('keydown', (event) => {
      let next: number;
      const at = Number(this.range.value);
      // Arrow steps stay on multiples of 0.05, so they land exactly on each stop.
      const step = (by: number) => Math.round((at + by) * 20) / 20;
      switch (event.key) {
        case 'ArrowRight':
        case 'ArrowUp':
          next = step(0.05);
          break;
        case 'ArrowLeft':
        case 'ArrowDown':
          next = step(-0.05);
          break;
        case 'PageUp':
          next = Math.min(last, Math.floor(at) + 1);
          break;
        case 'PageDown':
          next = Math.max(0, Math.ceil(at) - 1);
          break;
        case 'Home':
          next = 0;
          break;
        case 'End':
          next = last;
          break;
        default:
          return;
      }
      event.preventDefault();
      this.move(Math.max(0, Math.min(last, next)), true);
    });

    // Labels and nodes are for the pointer; the range is the one keyboard stop for the position.
    this.labelRow = doc.createElement('div');
    this.labelRow.className = 'golf-revisions-labels';
    const track = doc.createElement('div');
    track.className = 'golf-revisions-track';
    track.append(this.range);
    for (const [index, stop] of options.stops.entries()) {
      const label = doc.createElement('span');
      label.className = 'golf-revisions-label';
      label.textContent = stop.label;
      label.addEventListener('click', () => this.move(index, true));
      if (index === 0) label.style.left = '0';
      else if (index === last) label.style.right = '0';
      else {
        label.style.left = stopX(index, last);
        label.style.transform = 'translateX(-50%)';
      }
      this.labels.push(label);
      // A node only marks its stop: a click on it reaches the range under it, which moves there
      // and snaps onto the stop on release, and a drag can start from the thumb over it.
      const node = doc.createElement('span');
      node.className = 'golf-revisions-node';
      node.style.left = stopX(index, last);
      this.nodes.push(node);
    }
    this.labelRow.append(...this.labels);
    track.append(...this.nodes);

    const legend = doc.createElement('div');
    legend.className = 'golf-revisions-legend';
    for (const [name, region, color] of [
      ['Added', 'added', ADDED_COLOR],
      ['Removed', 'removed', REMOVED_COLOR],
      ['Shared', 'common', 'var(--golf-text)'],
    ] as const) {
      const badge = doc.createElement('button');
      badge.type = 'button';
      badge.className = 'golf-revisions-badge';
      badge.title = `Show ${name.toLowerCase()} surfaces between revisions`;
      badge.setAttribute('aria-pressed', String(regions[region]));
      const swatch = doc.createElement('span');
      swatch.className = 'golf-revisions-swatch';
      swatch.style.background = color;
      const text = doc.createElement('span');
      text.textContent = name;
      badge.append(swatch, text);
      badge.addEventListener('click', () => {
        const on = badge.getAttribute('aria-pressed') !== 'true';
        badge.setAttribute('aria-pressed', String(on));
        showRegion(region, on);
      });
      this.badges.set(region, badge);
      legend.append(badge);
    }
    this.toggle = doc.createElement('button');
    this.toggle.type = 'button';
    this.toggle.className = 'golf-revisions-badge golf-revisions-toggle';
    this.toggle.title = 'Show the comparison between revisions';
    this.toggle.textContent = 'Compare';
    this.toggle.addEventListener('click', () => {
      const on = this.toggle.getAttribute('aria-pressed') !== 'true';
      this.setShown(on);
      show(on);
    });
    legend.append(this.toggle);
    this.setShown(shown);
    this.root.append(this.labelRow, track, legend);
    host.append(this.root);
    if (typeof ResizeObserver === 'function') {
      this.resize = new ResizeObserver(() => this.layoutLabels());
      this.resize.observe(this.labelRow);
    }
    this.layoutLabels();
  }

  /**
   * Fits the labels in their row: the first starts at the left end, the last ends at the right
   * end and the others are centred over their stops. Where two would overlap, each gets at least
   * half of the space between them and the text that does not fit ends with an ellipsis.
   */
  private layoutLabels(): void {
    const width = this.labelRow.getBoundingClientRect?.().width ?? 0;
    const last = this.labels.length - 1;
    if (!width) return;
    for (const label of this.labels) label.style.maxWidth = 'none';
    const natural = this.labels.map((label) => label.scrollWidth ?? 0);
    const anchor = (i: number) =>
      i === 0 ? 0 : i === last ? width : REVISION_THUMB / 2 + ((width - REVISION_THUMB) * i) / last;
    // How far each label may reach to its left and to its right of its anchor.
    const reach = this.labels.map((_, i) => ({
      left: i === 0 ? 0 : i === last ? natural[i] : natural[i] / 2,
      right: i === last ? 0 : i === 0 ? natural[i] : natural[i] / 2,
    }));
    const allowed = reach.map((r) => ({ ...r }));
    for (let i = 0; i < last; i++) {
      const space = Math.max(0, anchor(i + 1) - anchor(i) - LABEL_GAP);
      const [want, other] = [reach[i].right, reach[i + 1].left];
      if (want + other <= space) continue;
      allowed[i].right = Math.min(want, Math.max(space / 2, space - other));
      allowed[i + 1].left = Math.min(other, Math.max(space / 2, space - want));
    }
    for (const [i, label] of this.labels.entries()) {
      const fit =
        i === 0
          ? allowed[i].right
          : i === last
            ? allowed[i].left
            : 2 * Math.min(allowed[i].left, allowed[i].right);
      const cut = fit < natural[i] - 0.5;
      label.style.maxWidth = cut ? `${Math.floor(fit)}px` : 'none';
      if (cut) label.title = label.textContent ?? '';
      else label.removeAttribute?.('title');
    }
  }

  private release(): void {
    const at = Number(this.range.value);
    const nearest = Math.round(at);
    this.move(Math.abs(at - nearest) <= SNAP ? nearest : at, true);
  }

  update(state: RevisionState): void {
    const { position, fraction } = state;
    const k = Math.min(Math.floor(position), this.options.pairs.length - 1);
    const start = this.options.stops[k];
    const end = this.options.stops[k + 1];
    this.range.value = String(position);
    for (const [index, node] of this.nodes.entries()) {
      const current = String(!fraction && index === position);
      node.dataset.current = current;
      this.labels[index].dataset.current = current;
    }
    // Only assistive technology reads the position between stops; the slider shows it.
    this.range.setAttribute(
      'aria-valuetext',
      fraction
        ? `${start.label} → ${end.label} · ${Math.round(fraction * 100)}%`
        : this.options.stops[position].label,
    );
  }

  setRegions(regions: Readonly<RevisionRegions>): void {
    for (const [region, badge] of this.badges)
      badge.setAttribute('aria-pressed', String(regions[region]));
  }

  /** Shows the labels and track, or with `on` false hides them and keeps the badges. */
  setShown(on: boolean): void {
    this.toggle.setAttribute('aria-pressed', String(on));
    this.root.dataset.shown = String(on);
    if (on) this.layoutLabels();
  }

  dispose(): void {
    this.resize?.disconnect();
    this.root.remove();
  }
}

/** The centre of stop `index` of `last + 1` along the range, as the thumb's centre reaches it. */
function stopX(index: number, last: number): string {
  return `calc(${REVISION_THUMB / 2}px + (100% - ${REVISION_THUMB}px) * ${index / last})`;
}
