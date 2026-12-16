// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { CubeActions } from '../api/port.ts';
import type { SectionUi } from '../api/section-ui.ts';
import type { Camera } from '../core/camera.ts';
import type { Shape } from '../core/shapes.ts';
import type { InspectReport } from '../kernel/inspect.ts';
import { CUBE_HOME_ICON, cubeRollArrow } from './cube-icons.ts';
import {
  AXIS_COLOURS,
  formatMeasurement,
  type MeasuredEntity,
  type MeasurementRow,
  measurementRows,
  measurementShapes,
  preferredRow,
} from './measurement-data.ts';
import { SectionPanel } from './section-panel.ts';
import { applyUiTheme, installUiStyles, uiToken } from './theme.ts';

type Inspector = (entities: MeasuredEntity[], options: { maximum?: boolean }) => Promise<unknown>;
type Theme = 'light' | 'dark';

/** The view cube's square at the top right, in pixels. */
const CUBE_SIZE = 208;
/** The buttons and measurement panel sit over the canvas; the drawing layer draws only the cube body. */
export class OverlayControls {
  readonly element = document.createElement('div');
  readonly measure = document.createElement('button');
  readonly reference = document.createElement('button');
  readonly section = document.createElement('button');
  readonly sectionPanel: SectionPanel;
  private sectionUi?: SectionUi;
  readonly referenceRing = document.createElement('div');
  private readonly referenceChoices = new Map<
    string,
    { button: HTMLButtonElement; path: SVGPathElement }
  >();
  onReferenceChoice: (kind: 'point' | 'axis' | 'plane') => void = () => {};
  private readonly panel = document.createElement('section');
  private readonly content = document.createElement('div');
  private readonly status = document.createElement('div');
  private readonly themeButton = document.createElement('button');
  private readonly abort = new AbortController();
  private selected: readonly MeasuredEntity[] = [];
  private actions?: CubeActions;
  private inspector?: Inspector;
  private active = false;
  onActiveChange?: (active: boolean) => void;
  onMeasureRequest?: (on: boolean) => void;
  onClearSelection?: () => void;
  get measuring(): boolean {
    return this.active;
  }
  setActive(on: boolean): void {
    this.enable(on);
  }
  private allowed = true;
  private visible = false;
  private version = 0;
  private theme: Theme = 'light';
  private readonly holder: HTMLElement;
  private readonly draw: (shapes: Shape[] | null) => void;
  private readonly requestTheme: (theme: Theme) => void;

  constructor(
    holder: HTMLElement,
    _canvas: HTMLCanvasElement,
    draw: (shapes: Shape[] | null) => void,
    requestTheme: (theme: Theme) => void,
  ) {
    this.holder = holder;
    this.draw = draw;
    this.requestTheme = requestTheme;
    holder.classList.add('golf-viewer-ui');
    installUiStyles(holder);
    applyUiTheme(holder, this.theme, false);
    this.sectionPanel = new SectionPanel(holder);
    this.sectionPanel.onOpen = () => {
      this.onMeasureRequest?.(false);
      if (!this.sectionPanel.element.dataset.dragged)
        this.placeBelowCube(this.sectionPanel.element);
    };
    this.dragByHeader(this.sectionPanel.header, this.sectionPanel.element);
    this.element.className = 'golf-view-cube';
    this.element.style.cssText = `position:absolute;right:8px;top:8px;width:${CUBE_SIZE}px;height:${CUBE_SIZE}px;pointer-events:none;touch-action:none`;
    const home = document.createElement('button');
    home.type = 'button';
    home.className = 'golf-ui-button golf-cube-action golf-cube-home';
    home.innerHTML = CUBE_HOME_ICON;
    const homeLabel = () => {
      const text =
        this.actions?.homeStep() === 'orientation'
          ? 'Reset Orientation'
          : this.actions?.homeStep() === 'position'
            ? 'Reset Position'
            : 'Reset Zoom';
      home.title = text;
      home.setAttribute('aria-label', text);
    };
    home.addEventListener(
      'click',
      () => {
        this.actions?.home();
        homeLabel();
      },
      { signal: this.abort.signal },
    );
    for (const type of ['pointerenter', 'focus'])
      home.addEventListener(type, homeLabel, { signal: this.abort.signal });
    homeLabel();
    const roll = (clockwise: boolean) => {
      const button = document.createElement('button');
      button.type = 'button';
      button.className = `golf-ui-button golf-cube-action golf-cube-roll golf-cube-roll-${clockwise ? 'right' : 'left'}`;
      button.setAttribute('aria-label', `Roll ${clockwise ? 'clockwise' : 'counterclockwise'} 45°`);
      button.innerHTML = cubeRollArrow(clockwise);
      button.addEventListener(
        'click',
        () => {
          this.actions?.roll(clockwise ? 45 : -45);
        },
        { signal: this.abort.signal },
      );
      return button;
    };
    this.themeButton.type = 'button';
    this.themeButton.className = 'golf-ui-button golf-cube-tool';
    this.themeButton.dataset.control = 'theme';
    this.themeButton.addEventListener(
      'click',
      () => this.requestTheme(this.theme === 'dark' ? 'light' : 'dark'),
      { signal: this.abort.signal },
    );
    this.measure.type = 'button';
    this.measure.className = 'golf-ruler golf-ui-button golf-cube-tool';
    this.measure.setAttribute('aria-label', 'Measure surfaces');
    this.measure.title = 'Inspect selected surfaces';
    this.measure.innerHTML =
      '<svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><path d="M3 15 15 3l6 6L9 21Z M7 11l3 3 M10 8l2 2 M13 5l3 3 M4 14l2 2"/></svg>';
    this.measure.addEventListener('click', () => this.onMeasureRequest?.(!this.active), {
      signal: this.abort.signal,
    });
    this.reference.type = 'button';
    this.reference.className = 'golf-ui-button golf-cube-tool';
    this.reference.setAttribute('aria-label', 'References');
    this.reference.title = 'References';
    this.reference.innerHTML =
      '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><path d="M2 15 13 10l9 4-11 5Z M12 3v14"/><circle cx="12" cy="10.5" r="2" fill="currentColor" stroke="none"/></svg>';
    this.section.type = 'button';
    this.section.className = 'golf-ui-button golf-cube-tool';
    this.section.setAttribute('aria-label', 'Section');
    this.section.setAttribute('aria-pressed', 'false');
    this.section.title = 'Section';
    this.section.innerHTML =
      '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><path d="m3 8 9-5 9 5v9l-9 5-9-5Z M3 12l9 5 9-5 M12 17v5 M7 10v4 M12 8v7 M17 10v4"/></svg>';
    this.section.addEventListener(
      'click',
      () => {
        if (!this.sectionUi?.toggle()) {
          this.status.style.display = '';
          this.say('Show a model before adding a section.');
        } else this.say('');
      },
      { signal: this.abort.signal },
    );
    const toolbar = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    toolbar.classList.add('golf-cube-toolbar');
    toolbar.setAttribute('viewBox', '0 0 208 208');
    const polar = (r: number, angle: number) => [
      104 + r * Math.cos((angle * Math.PI) / 180),
      104 + r * Math.sin((angle * Math.PI) / 180),
    ];
    for (const [i, tool] of [
      'theme',
      'hidden-edges',
      'measurement',
      'references',
      'section',
    ].entries()) {
      const a = polar(98, 152 - i * 28),
        b = polar(98, 180 - i * 28),
        c = polar(70, 180 - i * 28),
        d = polar(70, 152 - i * 28);
      const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
      path.dataset.tool = tool;
      path.setAttribute('d', `M${a} A98 98 0 0 1 ${b} L${c} A70 70 0 0 0 ${d} Z`);
      if (tool === 'hidden-edges') path.style.display = 'none';
      else
        path.addEventListener(
          'click',
          () =>
            (tool === 'theme'
              ? this.themeButton
              : tool === 'measurement'
                ? this.measure
                : tool === 'references'
                  ? this.reference
                  : this.section
            ).click(),
          { signal: this.abort.signal },
        );
      toolbar.append(path);
    }
    const place = (button: HTMLButtonElement, index: number) => {
      const angle = ((166 - index * 28) * Math.PI) / 180;
      button.style.left = `${104 + 84 * Math.cos(angle) - 13}px`;
      button.style.top = `${104 + 84 * Math.sin(angle) - 13}px`;
    };
    place(this.themeButton, 0);
    place(this.measure, 2);
    place(this.reference, 3);
    place(this.section, 4);
    this.element.append(
      toolbar,
      home,
      roll(false),
      roll(true),
      this.themeButton,
      this.measure,
      this.reference,
      this.section,
    );
    holder.append(this.element);
    this.referenceRing.className = 'golf-reference-ring';
    this.referenceRing.hidden = true;
    const outer = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    outer.classList.add('golf-cube-toolbar');
    outer.setAttribute('viewBox', '0 0 208 208');
    outer.setAttribute('aria-hidden', 'true');
    this.referenceRing.append(outer);
    for (const [index, kind] of (['point', 'axis', 'plane'] as const).entries()) {
      const lo = 96 - index * 28,
        hi = lo + 28;
      const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
      path.dataset.reference = kind;
      path.setAttribute(
        'd',
        `M${polar(130, lo)} A130 130 0 0 1 ${polar(130, hi)} L${polar(102, hi)} A102 102 0 0 0 ${polar(102, lo)} Z`,
      );
      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'golf-ui-button golf-reference-choice';
      button.textContent = kind[0].toUpperCase() + kind.slice(1);
      button.setAttribute('aria-label', button.textContent);
      const [x, y] = polar(116, (lo + hi) / 2);
      button.style.left = `${x - 18}px`;
      button.style.top = `${y - 13}px`;
      button.addEventListener('click', () => this.onReferenceChoice(kind), {
        signal: this.abort.signal,
      });
      path.addEventListener('click', () => button.click(), { signal: this.abort.signal });
      outer.append(path);
      this.referenceRing.append(button);
      this.referenceChoices.set(kind, { button, path });
    }
    holder.append(this.referenceRing);
    this.panel.className = 'golf-inspection';
    this.panel.setAttribute('role', 'dialog');
    this.panel.setAttribute('aria-label', 'Surface inspection');
    const header = document.createElement('div');
    header.className = 'golf-inspection-header';
    const title = document.createElement('strong');
    title.className = 'golf-inspection-title';
    title.textContent = 'Surface inspection';
    const reset = document.createElement('button');
    reset.className = 'golf-ui-button';
    reset.textContent = 'Reset';
    reset.addEventListener('click', () => this.onClearSelection?.(), { signal: this.abort.signal });
    const close = document.createElement('button');
    close.className = 'golf-ui-button golf-inspection-icon';
    close.textContent = '×';
    close.setAttribute('aria-label', 'Close surface inspection');
    close.addEventListener('click', () => this.onMeasureRequest?.(false), {
      signal: this.abort.signal,
    });
    header.append(title, reset, close);
    this.content.className = 'golf-inspection-content';
    this.panel.append(header, this.content);
    this.panel.style.display = 'none';
    this.dragByHeader(header);
    this.status.className = 'golf-measurement-status';
    this.status.setAttribute('role', 'status');
    this.status.style.display = 'none';
    holder.append(this.panel, this.status);
    for (const type of ['pointerdown', 'pointerup', 'click', 'dblclick', 'wheel']) {
      this.element.addEventListener(type, (event) => event.stopPropagation(), {
        signal: this.abort.signal,
      });
      this.referenceRing.addEventListener(type, (event) => event.stopPropagation(), {
        signal: this.abort.signal,
      });
      this.panel.addEventListener(type, (event) => event.stopPropagation(), {
        signal: this.abort.signal,
      });
    }
    // Canvas Escape uses the router; focused panel controls use the same cancellation method.
    this.panel.addEventListener(
      'keydown',
      (event) => {
        if (
          event.key !== 'Escape' ||
          (typeof HTMLElement !== 'undefined' &&
            event.target instanceof HTMLElement &&
            (event.target.isContentEditable || event.target.closest('input, textarea, select')))
        )
          return;
        if (this.cancelMeasure()) {
          event.preventDefault();
          event.stopPropagation();
        }
      },
      { signal: this.abort.signal },
    );
    holder.addEventListener(
      'keydown',
      (event) => {
        const target = event.target as HTMLElement;
        if (
          event.key !== 'Escape' ||
          target === _canvas ||
          target.isContentEditable ||
          target.closest('input,textarea,select')
        )
          return;
        if (this.sectionPanel.close()) {
          event.preventDefault();
          event.stopPropagation();
        }
      },
      { signal: this.abort.signal },
    );
    this.show(false);
    this.setMeasure(true);
    this.setTheme('light');
  }

  setReferenceChoices(on: boolean, kind: 'point' | 'axis' | 'plane'): void {
    this.referenceRing.hidden = !on;
    this.holder.classList.toggle('golf-reference-placing', on);
    for (const [name, { button, path }] of this.referenceChoices) {
      button.setAttribute('aria-pressed', String(name === kind));
      path.dataset.active = String(name === kind);
    }
    this.layoutReferenceRing();
  }
  layoutReferenceRing(): void {
    const scale = this.holder.clientWidth < 500 ? 0.72 : 1;
    this.referenceRing.style.transform = scale === 1 ? '' : 'scale(.72)';
    this.holder.style.setProperty('--golf-reference-bottom', `${16 + 234 * scale}px`);
  }

  setSectionUi(host: SectionUi): void {
    this.sectionUi = host;
    this.sectionPanel.connect(host);
    this.refreshSectionUi();
  }
  private sectionPanelEnabled = true;
  setSectionPanel(on: boolean): void {
    this.sectionPanelEnabled = on;
    if (!on) this.sectionPanel.close();
  }
  refreshSectionUi(open = false): void {
    this.section.setAttribute('aria-pressed', String(this.sectionUi?.state().userOn ?? false));
    this.sectionPanel.refresh(open && this.sectionPanelEnabled);
  }

  show(on: boolean, _camera?: Camera, actions?: CubeActions): void {
    this.visible = on;
    if (actions) this.actions = actions;
    this.element.style.display = on ? '' : 'none';
    if (!on) this.enable(false);
  }
  setMeasure(on: boolean): void {
    this.allowed = on;
    this.measure.style.display = on ? '' : 'none';
    const tool = this.element.querySelector<SVGPathElement>('[data-tool=measurement]');
    if (tool) tool.style.display = on ? '' : 'none';
    if (!on) this.enable(false);
  }
  setInspector(inspector: Inspector): void {
    this.inspector = inspector;
  }
  setTheme(theme: Theme): void {
    this.theme = theme;
    applyUiTheme(this.holder, theme, false);
    this.themeButton.setAttribute('aria-label', 'Dark mode');
    this.themeButton.setAttribute('aria-pressed', String(theme === 'dark'));
    this.themeButton.title = `Switch to ${theme === 'dark' ? 'light' : 'dark'} mode`;
    const paths =
      theme === 'light'
        ? '<circle cx="12" cy="12" r="4"/><path d="M12 1v3M12 20v3M1 12h3M20 12h3M4 4l2 2M18 18l2 2M4 20l2-2M18 6l2-2"/>'
        : '<path d="M20 15.5A8.5 8.5 0 0 1 8.5 4 8.5 8.5 0 1 0 20 15.5Z"/>';
    this.themeButton.innerHTML = `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true">${paths}</svg>`;
  }
  private enable(on: boolean): void {
    const active = on && this.allowed && this.visible;
    if (this.active === active) return;
    this.active = active;
    if (active) this.sectionPanel.close();
    this.holder.classList.toggle('golf-measuring', active);
    this.clear();
    if (active) this.refresh();
    this.measure.setAttribute('aria-pressed', String(this.active));
    this.panel.style.display = this.active ? 'flex' : 'none';
    this.status.style.display = this.active ? '' : 'none';
    this.onActiveChange?.(this.active);
    if (this.active && !this.panel.dataset.dragged) this.placeBelowCube();
  }
  /**
   * Just below the view cube that holds the ruler, where the user is looking when they press it;
   * the cube can be this overlay's or the renderer's, and scaled down in a small viewer.
   */
  private placeBelowCube(panel = this.panel): void {
    const cube = (this.measure.closest('.golf-view-cube') as HTMLElement | null) ?? this.element;
    const box = cube.getBoundingClientRect();
    const holder = this.holder.getBoundingClientRect();
    const top = Math.max(
      box.height ? box.bottom - holder.top + 8 : CUBE_SIZE + 16,
      this.reference.getAttribute('aria-pressed') === 'true'
        ? 16 + 234 * (this.holder.clientWidth < 500 ? 0.72 : 1)
        : 0,
    );
    const right = box.width ? holder.right - box.right : 8;
    Object.assign(panel.style, {
      left: 'auto',
      right: `${right}px`,
      top: `${top}px`,
      maxHeight: `max(80px, calc(100% - ${top + 8}px))`,
    });
  }
  setSelection(entities: readonly MeasuredEntity[], force = false): void {
    const same =
      entities.length === this.selected.length &&
      entities.every(
        (item, index) =>
          item.model === this.selected[index].model &&
          item.path === this.selected[index].path &&
          item.entityId === this.selected[index].entityId,
      );
    this.selected = entities;
    if (this.active && (force || !same)) this.refresh();
  }
  private refresh(): void {
    this.clear();
    if (this.selected.length) void this.inspect();
  }
  cancelMeasure(): boolean {
    if (!this.active) return false;
    this.enable(false);
    return true;
  }
  private clear(): void {
    this.version++;
    this.draw(null);
    this.content.replaceChildren();
    this.say('');
  }
  private async inspect(): Promise<void> {
    const picks = this.selected.filter(
      ({ entityId }) => !entityId || /^(Face|Edge|Vertex)\(/.test(entityId),
    );
    const omitted = this.selected.filter((item) => !picks.includes(item));
    const omission = omitted.length
      ? `Not inspected: ${omitted.map(({ entityId }) => entityId ?? 'unknown').join(', ')}.`
      : '';
    this.draw([]);
    const version = ++this.version;
    if (!picks.length) {
      this.say(omission);
      return;
    }
    this.say('Inspecting selected surfaces…');
    try {
      if (!this.inspector) throw new Error('This viewer has no kernel to measure with.');
      const report = (await this.inspector(
        picks.map(({ model, path, entityId }) => ({ model, path, entityId })),
        {},
      )) as InspectReport;
      if (version !== this.version || !this.active) return;
      this.content.replaceChildren();
      const color = uiToken(this.holder, 'annotation') || '#d35436';
      const rows = measurementRows(report, picks.length);
      const preferred = preferredRow(rows);
      const buttons: HTMLButtonElement[] = [];
      let preferredButton: HTMLButtonElement | undefined;
      const choose = (row: MeasurementRow, button: HTMLButtonElement) => {
        for (const b of buttons) b.setAttribute('aria-pressed', String(b === button));
        this.draw(measurementShapes(row.measurement, report, color).shapes);
      };
      let section = '';
      for (const row of rows) {
        if (row.section !== section) {
          section = row.section;
          const heading = document.createElement('h3');
          heading.className = 'golf-inspection-section';
          heading.textContent = section;
          this.content.append(heading);
        }
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'golf-inspection-row';
        button.dataset.field = row.measurement.field;
        button.disabled = row.measurement.value === undefined;
        const name = document.createElement('span');
        name.textContent = row.title;
        const value = document.createElement('strong');
        value.className = 'golf-inspection-value';
        value.textContent = formatMeasurement(row.measurement);
        button.append(name, value);
        button.title = `${row.title}: ${value.textContent} (${row.measurement.status})`;
        button.addEventListener('click', () => choose(row, button), { signal: this.abort.signal });
        buttons.push(button);
        if (row.components.length === 3) {
          const entry = document.createElement('div');
          entry.className = 'golf-inspection-entry';
          const parts = document.createElement('span');
          parts.className = 'golf-inspection-components';
          parts.setAttribute('aria-label', `${row.title} along X, Y and Z`);
          parts.append('[');
          row.components.forEach((c, i) => {
            if (i) parts.append(', ');
            const axis = document.createElement('span');
            axis.style.color = AXIS_COLOURS[i];
            axis.textContent = c.value === undefined ? '–' : c.value.toFixed(2);
            parts.append(axis);
          });
          parts.append(']');
          entry.append(button, parts);
          this.content.append(entry);
        } else this.content.append(button);
        if (row === preferred) preferredButton = button;
      }
      // Once every row is listed, so each gets its pressed state.
      if (preferred && preferredButton) choose(preferred, preferredButton);
      for (const diagnostic of report.diagnostics) {
        const note = document.createElement('div');
        note.className = 'golf-inspection-note';
        note.textContent = diagnostic.message;
        this.content.append(note);
      }
      // Keep unsupported selections visible without losing the measurable results.
      this.say(omission);
    } catch (error) {
      if (version === this.version) this.say(`Could not inspect: ${(error as Error).message}`);
    }
  }
  /** Shows `text` in the status box, or hides the box for none. */
  private say(text: string): void {
    this.status.textContent = text;
    this.status.hidden = !text;
  }
  /** Moves the panel with its header, inside the viewer; it stays where it is left. */
  private dragByHeader(header: HTMLElement, panel = this.panel): void {
    let drag: { id: number; x: number; y: number; left: number; top: number } | undefined;
    const signal = this.abort.signal;
    header.addEventListener(
      'pointerdown',
      (event) => {
        if (event.button !== 0 || (event.target as Element).closest('button')) return;
        drag = {
          id: event.pointerId,
          x: event.clientX,
          y: event.clientY,
          left: panel.offsetLeft,
          top: panel.offsetTop,
        };
        try {
          header.setPointerCapture(event.pointerId);
        } catch {
          // A pointer the browser no longer tracks; the header's own events still move the panel.
        }
      },
      { signal },
    );
    header.addEventListener(
      'pointermove',
      (event) => {
        if (drag?.id !== event.pointerId) return;
        const clamp = (v: number, most: number) => Math.min(Math.max(0, v), Math.max(0, most));
        panel.style.left = `${clamp(drag.left + event.clientX - drag.x, this.holder.clientWidth - panel.offsetWidth)}px`;
        panel.style.top = `${clamp(drag.top + event.clientY - drag.y, this.holder.clientHeight - 40)}px`;
        panel.style.right = 'auto';
        panel.dataset.dragged = 'true';
      },
      { signal },
    );
    for (const type of ['pointerup', 'pointercancel', 'lostpointercapture'])
      header.addEventListener(type, () => (drag = undefined), { signal });
  }
  dispose(): void {
    this.enable(false);
    this.abort.abort();
    this.element.remove();
    this.sectionPanel.dispose();
    this.referenceRing.remove();
    this.panel.remove();
    this.status.remove();
  }
}
