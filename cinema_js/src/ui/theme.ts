// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0
import { look } from '../core/look.ts';
import { REPORT_THEMES } from './report-theme.ts';

const aliases: Record<string, string> = {
  'control-bg': 'surface',
  'control-fg': 'text',
  'control-border': 'border-control',
  'control-active': 'primary',
  'status-bg': 'surface',
};
export const UI_PROPERTIES = [...Object.keys(REPORT_THEMES.light), ...Object.keys(aliases)]
  .map((name) => `--golf-${name}`)
  .concat('--golf-highlight', 'color-scheme');
export function hasReportTheme(element: HTMLElement): boolean {
  const style = getComputedStyle(element);
  return !!style.getPropertyValue('--paper').trim() && !!style.getPropertyValue('--primary').trim();
}
export function applyUiTheme(
  element: HTMLElement,
  theme: 'light' | 'dark',
  inherit: boolean,
): string {
  const style = getComputedStyle(element);
  const values = Object.fromEntries(
    Object.entries(REPORT_THEMES[theme]).map(([key, fallback]) => [
      key,
      inherit ? style.getPropertyValue(`--${key}`).trim() || fallback : fallback,
    ]),
  );
  for (const [key, value] of Object.entries(values))
    element.style.setProperty(`--golf-${key}`, value);
  element.style.setProperty('--golf-highlight', look.highlight);
  for (const [key, value] of Object.entries(aliases))
    element.style.setProperty(`--golf-${key}`, `var(--golf-${value})`);
  element.style.colorScheme = inherit ? style.colorScheme : theme;
  return values.viewer;
}
export function uiToken(element: HTMLElement, name: string): string {
  return getComputedStyle(element).getPropertyValue(`--golf-${name}`).trim();
}

/** The width of the revision slider's thumb, in CSS pixels; stop positions depend on it. */
export const REVISION_THUMB = 12;

const styles = /* css */ `
.golf-viewer-ui.golf-no-cursor, .golf-viewer-ui.golf-no-cursor * {cursor:none !important}
.golf-viewer-ui .golf-ui-button {
  box-sizing:border-box;display:inline-flex;align-items:center;justify-content:center;gap:6px;
  min-height:34px;padding:6px 10px;border:1.5px solid var(--golf-control-border);border-radius:0;
  background:var(--golf-control-bg);color:var(--golf-control-fg);box-shadow:var(--golf-shadow-sm);
  font:500 12px/1.2 var(--golf-font-display);font-style:normal;text-transform:none;letter-spacing:0;
  cursor:pointer;touch-action:manipulation;
}
.golf-viewer-ui .golf-ui-button:hover {background:var(--golf-surface-hover);border-color:var(--golf-ink)}
.golf-viewer-ui .golf-ui-button[aria-pressed="true"] {background:var(--golf-control-active);border-color:var(--golf-primary);color:var(--golf-on-primary)}
.golf-viewer-ui .golf-ui-button:focus-visible,.golf-viewer-ui .golf-inspection-row:focus-visible {
  outline:2px solid var(--golf-primary);outline-offset:2px;
}
.golf-viewer-ui .golf-ui-button:disabled {cursor:default;opacity:.6;box-shadow:none}
.golf-viewer-ui .golf-ui-button svg {display:block;flex:none;width:20px;height:20px;pointer-events:none}
.golf-viewer-ui .golf-ruler {position:absolute;right:12px;top:12px;width:26px;height:26px;padding:3px;pointer-events:auto}
.golf-viewer-ui .golf-cube-action,.golf-viewer-ui .golf-cube-tool {
  position:absolute;width:26px;height:26px;min-height:26px;min-width:0;padding:3px;border:0;background:transparent;
  box-shadow:none;color:var(--golf-text);pointer-events:auto;
}
.golf-viewer-ui .golf-cube-action:hover {background:var(--golf-surface-hover)}
.golf-viewer-ui .golf-cube-home {left:147px;top:23px;width:38px;height:38px;padding:2px}
.golf-viewer-ui .golf-cube-home svg {width:34px;height:34px;transform:scale(.8);transform-origin:center}
.golf-viewer-ui .golf-cube-roll-left {left:86px;top:0;width:62px;height:35px}
.golf-viewer-ui .golf-cube-roll-right {left:173px;top:60px;width:35px;height:62px}
.golf-viewer-ui .golf-cube-roll {padding:0;pointer-events:none}
.golf-viewer-ui .golf-cube-roll svg {width:100%;height:100%;overflow:visible;pointer-events:none}
.golf-viewer-ui .golf-cube-roll .golf-roll-hit {pointer-events:all}
.golf-viewer-ui .golf-cube-roll .golf-roll-shape {pointer-events:none;transform:scale(.8);transform-box:fill-box;transform-origin:center}
.golf-viewer-ui .golf-cube-roll:hover {background:transparent;color:var(--golf-primary)}
.golf-viewer-ui .golf-cube-roll:focus-visible {outline:0;color:var(--golf-primary)}
.golf-viewer-ui .golf-cube-roll:focus-visible .golf-roll-shape {stroke:var(--golf-primary);stroke-width:2}
.golf-viewer-ui .golf-cube-toolbar {position:absolute;inset:0;width:208px;height:208px;overflow:visible;pointer-events:none}
.golf-viewer-ui .golf-cube-toolbar path {fill:var(--golf-surface);stroke:var(--golf-border-panel);stroke-width:1;pointer-events:auto;cursor:pointer}
.golf-viewer-ui .golf-cube-toolbar path:is(:hover,[data-hover],[data-focus]) {fill:var(--golf-surface-hover)}
.golf-viewer-ui .golf-cube-toolbar path[data-active="true"] {fill:var(--golf-selection);stroke:var(--golf-primary)}
.golf-viewer-ui .golf-cube-tool:is(:hover,[data-hover],:focus-visible) {background:transparent;color:var(--golf-primary)}
.golf-viewer-ui .golf-cube-tool[aria-pressed="true"] {background:transparent;color:var(--golf-primary)}
.golf-viewer-ui .golf-controls-hint {max-width:calc(100% - 24px)}
.golf-viewer-ui.golf-measuring .golf-controls-hint,
.golf-viewer-ui.golf-measuring .golf-measurement-status {max-width:calc(50% - 24px)}
.golf-viewer-ui .golf-measurement-status {
  position:absolute;left:12px;bottom:calc(20px + var(--golf-hint-height, 0px));max-width:calc(100% - 24px);box-sizing:border-box;
  padding:8px 10px;border:1px solid var(--golf-ink);border-left:3px solid var(--golf-primary);
  background:var(--golf-status-bg);color:var(--golf-text-muted);box-shadow:var(--golf-shadow-sm);
  font:11px/1.5 var(--golf-font-mono);font-style:normal;
  pointer-events:auto;user-select:text;
}
.golf-viewer-ui .golf-revisions {
  position:absolute;left:50%;bottom:52px;transform:translateX(-50%);z-index:3;
  width:min(430px,calc(100% - 24px));box-sizing:border-box;padding:8px 10px;
  border:1px solid var(--golf-ink);border-left:3px solid var(--golf-primary);
  background:var(--golf-surface);color:var(--golf-text);box-shadow:var(--golf-shadow-sm);
  font:500 11px/1.5 var(--golf-font-display);pointer-events:auto;
}
.golf-viewer-ui .golf-revisions-labels {position:relative;height:17px;margin-bottom:1px}
.golf-viewer-ui .golf-revisions-label {
  position:absolute;top:0;box-sizing:border-box;padding:0;border:0;background:transparent;
  color:var(--golf-text);font:600 11px/17px var(--golf-font-display);white-space:nowrap;
  overflow:hidden;text-overflow:ellipsis;cursor:pointer;
}
.golf-viewer-ui .golf-revisions-label[data-current="true"] {color:var(--golf-primary)}
.golf-viewer-ui .golf-revisions-track {position:relative;margin:0 0 6px}
.golf-viewer-ui .golf-revisions input {
  -webkit-appearance:none;appearance:none;display:block;width:100%;height:20px;margin:0;padding:0;
  background:transparent;cursor:pointer;
}
.golf-viewer-ui .golf-revisions input:focus-visible {outline:2px solid var(--golf-primary);outline-offset:2px}
.golf-viewer-ui .golf-revisions input::-webkit-slider-runnable-track {height:2px;background:var(--golf-ink)}
.golf-viewer-ui .golf-revisions input::-moz-range-track {height:2px;background:var(--golf-ink)}
.golf-viewer-ui .golf-revisions input::-webkit-slider-thumb {
  -webkit-appearance:none;appearance:none;box-sizing:border-box;width:${REVISION_THUMB}px;height:20px;
  margin-top:-9px;border:2px solid var(--golf-primary);border-radius:0;background:var(--golf-surface);
}
.golf-viewer-ui .golf-revisions input::-moz-range-thumb {
  box-sizing:border-box;width:${REVISION_THUMB}px;height:20px;border:2px solid var(--golf-primary);
  border-radius:0;background:var(--golf-surface);
}
.golf-viewer-ui .golf-revisions-node {
  position:absolute;top:50%;width:8px;height:8px;box-sizing:border-box;border:1.5px solid var(--golf-ink);
  border-radius:50%;background:var(--golf-surface);transform:translate(-50%,-50%);pointer-events:none;
}
.golf-viewer-ui .golf-revisions-node[data-current="true"] {background:var(--golf-primary);border-color:var(--golf-primary)}
.golf-viewer-ui .golf-revisions-legend {display:flex;gap:6px;flex-wrap:wrap}
.golf-viewer-ui .golf-revisions-badge {
  display:inline-flex;align-items:center;gap:5px;box-sizing:border-box;padding:1px 6px;
  border:1px solid var(--golf-ink);border-radius:0;background:var(--golf-surface);color:var(--golf-text);
  font:10px/1.5 var(--golf-font-mono);cursor:pointer;
}
.golf-viewer-ui .golf-revisions-badge:hover {background:var(--golf-surface-hover)}
.golf-viewer-ui .golf-revisions-badge:focus-visible {outline:2px solid var(--golf-primary);outline-offset:1px}
.golf-viewer-ui .golf-revisions-badge[aria-pressed="false"] {border-color:var(--golf-border-control);color:var(--golf-text-muted);text-decoration:line-through}
.golf-viewer-ui .golf-revisions-toggle {margin-left:auto}
.golf-viewer-ui .golf-revisions[data-shown="false"] :is(.golf-revisions-labels,.golf-revisions-track) {display:none}
.golf-viewer-ui .golf-revisions-swatch {width:8px;height:8px;box-sizing:border-box;border:1px solid var(--golf-ink)}
.golf-viewer-ui .golf-revisions-badge[aria-pressed="false"] .golf-revisions-swatch {background:transparent !important}
.golf-viewer-ui .golf-reference-badges {
  position:absolute;top:212px;right:8px;display:flex;flex-direction:column;align-items:flex-end;
  gap:4px;max-height:calc(100% - 220px);overflow:auto;pointer-events:auto;z-index:3;
}
.golf-viewer-ui .golf-reference-badges[hidden] {display:none}
.golf-viewer-ui.golf-reference-placing .golf-reference-badges {top:var(--golf-reference-bottom, 250px);max-height:calc(100% - var(--golf-reference-bottom, 250px) - 12px)}
.golf-viewer-ui .golf-reference-ring {position:absolute;top:8px;right:8px;width:208px;height:208px;overflow:visible;pointer-events:none;transform-origin:top right;z-index:3}
.golf-viewer-ui .golf-reference-ring[hidden] {display:none}
.golf-viewer-ui .golf-reference-choice {position:absolute;width:26px;height:26px;min-height:26px;min-width:0;padding:3px;border:0;box-shadow:none;background:transparent;pointer-events:auto}
.golf-viewer-ui .golf-reference-choice svg {width:20px;height:20px;display:block;margin:auto}
.golf-viewer-ui .golf-reference-choice:is(:hover,[data-hover],:focus-visible) {background:transparent;color:var(--golf-primary)}
.golf-viewer-ui .golf-reference-choice[aria-pressed="true"] {background:transparent;color:var(--golf-primary)}
.golf-viewer-ui :is(.golf-cube-tool,.golf-reference-choice):focus-visible {outline:0}
.golf-viewer-ui .golf-reference-badge {
  display:flex;align-items:center;gap:8px;min-height:24px;box-sizing:border-box;
  padding:0 0 0 7px;border:1px solid var(--golf-ink);border-left:3px solid var(--golf-reference-colour);
  background:var(--golf-surface);color:var(--golf-text);box-shadow:var(--golf-shadow-sm);
  font:500 10px/1.5 var(--golf-font-display);pointer-events:auto;transition:transform 150ms ease;
}
.golf-viewer-ui .golf-reference-badge .golf-ui-button {
  align-self:stretch;min-width:22px;min-height:22px;padding:0 5px;border:0;
  border-left:1px solid var(--golf-border-panel);background:transparent;box-shadow:none;font-size:10px;
}
.golf-viewer-ui .golf-inspection {
  position:absolute;z-index:3;width:330px;max-width:calc(50% - 10px);max-height:max(140px,calc(100% - 240px));
  overflow:hidden;flex-direction:column;box-sizing:border-box;border:1.5px solid var(--golf-ink);border-radius:0;
  background:color-mix(in srgb,var(--golf-surface) 96%,transparent);color:var(--golf-text);
  box-shadow:var(--golf-shadow);font:10px/1.5 var(--golf-font-display);font-style:normal;pointer-events:auto;
}
.golf-viewer-ui .golf-inspection-header {
  flex-shrink:0;display:flex;align-items:center;gap:0;padding:0;border-bottom:1px solid var(--golf-ink);
  background:var(--golf-surface-raised);cursor:move;touch-action:none;
}
.golf-viewer-ui .golf-inspection-title {flex:1;min-width:0;padding:0 7px;font:600 10px/1.2 var(--golf-font-display);letter-spacing:-.02em}
.golf-viewer-ui .golf-inspection-header .golf-ui-button {font-size:10px;box-shadow:none;min-width:22px;min-height:22px;padding:0 5px;border:0;border-left:1px solid var(--golf-border-panel);background:transparent;align-self:stretch}
.golf-viewer-ui .golf-inspection-icon {width:22px;padding:0}
.golf-viewer-ui .golf-inspection-content {padding:0 6px 4px;overflow:auto;min-height:0;scrollbar-color:var(--golf-border-control) var(--golf-surface);scrollbar-width:thin}
.golf-viewer-ui .golf-inspection-section {font:600 8.5px/1.3 var(--golf-font-mono);text-transform:uppercase;letter-spacing:.03em;margin:5px 0 0;padding:2px 3px;border-bottom:1px solid var(--golf-border-panel);color:var(--golf-text-muted);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.golf-viewer-ui .golf-inspection-row {
  display:grid;grid-template-columns:minmax(0,1fr) auto;align-items:center;gap:6px;width:100%;min-height:22px;
  box-sizing:border-box;margin:0;padding:2px 4px;border:0;border-bottom:1px solid var(--golf-border-row);border-left:3px solid transparent;
  border-radius:0;background:transparent;color:var(--golf-text);text-align:left;cursor:pointer;
  font:10px/1.3 var(--golf-font-display);text-transform:none;letter-spacing:0;box-shadow:none;
}
.golf-viewer-ui .golf-inspection-row > span {white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.golf-viewer-ui .golf-inspection-row:hover,.golf-viewer-ui .golf-inspection-row[data-preview="true"] {background:var(--golf-surface-hover)}
.golf-viewer-ui .golf-inspection-row[aria-pressed="true"] {background:var(--golf-selection);border-left-color:var(--golf-primary);color:var(--golf-primary)}
.golf-viewer-ui .golf-inspection-row:disabled {cursor:default;color:var(--golf-text-muted)}
.golf-viewer-ui .golf-inspection-entry {display:flex;align-items:stretch;border-bottom:1px solid var(--golf-border-row)}
.golf-viewer-ui .golf-inspection-entry .golf-inspection-row {flex:1;min-width:0;border-bottom:0;gap:4px;padding-right:3px}
.golf-viewer-ui .golf-inspection-components {
  flex:none;display:flex;align-items:center;min-height:22px;border:0;border-radius:0;padding:2px 4px;background:transparent;color:var(--golf-text-muted);
  font:500 10px/1.4 var(--golf-font-mono);font-variant-numeric:tabular-nums;box-shadow:none;white-space:pre;
}
.golf-viewer-ui .golf-inspection-value {white-space:nowrap;font:500 10px/1.4 var(--golf-font-mono);font-variant-numeric:tabular-nums}
.golf-viewer-ui .golf-inspection-note {font:10px/1.5 var(--golf-font-mono);color:var(--golf-text-muted);padding:8px 0;border-top:1px solid var(--golf-border-row)}
.golf-viewer-ui .golf-dimension-label {font:500 12px var(--golf-font-mono);fill:var(--golf-annotation);stroke:var(--golf-surface);stroke-width:3;paint-order:stroke}
.golf-viewer-ui .golf-assembly-tree {
  position:absolute;z-index:3;top:12px;left:12px;box-sizing:border-box;width:260px;max-width:calc(100% - 24px);
  max-height:40%;display:flex;flex-direction:column;border:1px solid var(--golf-ink);
  border-left:3px solid var(--golf-primary);border-radius:0;background:var(--golf-surface);
  box-shadow:var(--golf-shadow-sm);color:var(--golf-text);font:10px/1.5 var(--golf-font-display);pointer-events:auto;
}
.golf-viewer-ui .golf-assembly-tree[hidden],.golf-viewer-ui .golf-assembly-list[hidden] {display:none}
.golf-viewer-ui .golf-assembly-header {
  flex:none;width:100%;min-height:26px;padding:3px 7px;border:0;border-bottom:1px solid var(--golf-border-panel);
  background:var(--golf-surface-raised);color:var(--golf-text);text-align:left;cursor:pointer;
  font:600 11px/1.2 var(--golf-font-display);
}
.golf-viewer-ui .golf-assembly-header:after {content:'▾';float:right}
.golf-viewer-ui .golf-assembly-header[aria-expanded=false]:after {content:'▸'}
.golf-viewer-ui .golf-assembly-list {min-height:0;overflow:auto;scrollbar-width:thin;scrollbar-color:var(--golf-border-control) var(--golf-surface)}
.golf-viewer-ui .golf-assembly-row {
  box-sizing:border-box;display:flex;align-items:center;min-height:23px;border-bottom:1px solid var(--golf-border-row);
  border-left:3px solid transparent;white-space:nowrap;cursor:pointer;user-select:none;
}
.golf-viewer-ui .golf-assembly-row:hover {background:var(--golf-surface-hover)}
.golf-viewer-ui .golf-assembly-row[aria-selected=true] {background:var(--golf-selection);border-left-color:var(--golf-highlight)}
.golf-viewer-ui .golf-assembly-row[data-tree-hover=true] {box-shadow:inset 0 0 0 1px var(--golf-highlight)}
.golf-viewer-ui .golf-assembly-row[aria-disabled=true] .golf-assembly-name {opacity:.5}
.golf-viewer-ui .golf-assembly-name {min-width:0;flex:1;overflow:hidden;text-overflow:ellipsis}
.golf-viewer-ui .golf-assembly-count {color:var(--golf-text-muted);font:10px var(--golf-font-mono);padding:0 4px}
.golf-viewer-ui .golf-assembly-marks {flex:none;display:inline-flex;gap:2px;padding-left:4px}
.golf-viewer-ui .golf-assembly-mark {padding:0 3px;border-radius:2px;color:var(--golf-text-muted);background:var(--golf-surface-raised);font:9px/1.5 var(--golf-font-mono);text-transform:lowercase}
.golf-viewer-ui .golf-assembly-chevron,.golf-viewer-ui .golf-assembly-eye,.golf-viewer-ui .golf-assembly-isolate {
  flex:none;min-width:20px;min-height:22px;border:0;background:transparent;color:var(--golf-text-muted);cursor:pointer;
  font:12px var(--golf-font-display);
}
.golf-viewer-ui :is(.golf-assembly-eye,.golf-assembly-isolate)[aria-pressed=true] {color:var(--golf-primary)}
.golf-viewer-ui .golf-assembly-row:focus-visible,.golf-viewer-ui .golf-assembly-tree button:focus-visible {outline:2px solid var(--golf-primary);outline-offset:-2px}
@container (max-width:400px) {.golf-viewer-ui .golf-assembly-tree {width:min(220px,55%);max-height:35%}}
.golf-viewer-ui div.golf-dimension-label {font:500 12px var(--golf-font-mono);padding:2px 4px;background:var(--golf-surface);border:1px solid var(--golf-border-panel);color:var(--golf-annotation)}
.golf-viewer-ui .golf-pivot {border-color:var(--golf-annotation);background:var(--golf-selection);box-shadow:0 0 0 1px var(--golf-ink)}
.golf-viewer-ui .golf-annotation-window {position:absolute;pointer-events:auto;box-sizing:border-box;width:220px;max-width:100%;max-height:100%;display:flex;flex-direction:column;color:var(--golf-text);background:color-mix(in srgb,var(--golf-surface) 94%,transparent);border:1px solid var(--golf-ink);border-left:3px solid var(--golf-annotation);box-shadow:var(--golf-shadow-sm);font:12px/1.5 var(--golf-font-display)}
.golf-viewer-ui .golf-annotation-window[hidden] {display:none}
.golf-viewer-ui .golf-annotation-window-header {display:flex;align-items:center;gap:8px;padding:4px 8px;border-bottom:1px solid var(--golf-border-row);cursor:move;touch-action:none;user-select:none}
.golf-viewer-ui .golf-annotation-window-header strong {flex:1;min-width:0;font-size:11px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.golf-viewer-ui .golf-annotation-actions {display:flex;align-items:center;flex:none;gap:2px}
.golf-viewer-ui .golf-annotation-action {appearance:none;box-sizing:border-box;display:inline-flex;align-items:center;justify-content:center;flex:0 0 24px;width:24px;height:24px;min-width:24px;min-height:24px;max-height:24px;margin:0;padding:3px;border:0;border-radius:0;background:transparent;color:inherit;box-shadow:none;line-height:1;text-transform:none;letter-spacing:0;cursor:pointer;touch-action:manipulation}
.golf-viewer-ui .golf-annotation-action svg {display:block;width:18px;height:18px;flex:none;pointer-events:none}
.golf-viewer-ui .golf-annotation-action:hover {background:var(--golf-surface-hover)}
.golf-viewer-ui .golf-annotation-action:focus-visible {outline:2px solid var(--golf-primary);outline-offset:-2px}
.golf-viewer-ui .golf-annotation-action:disabled {opacity:.35;cursor:default}
.golf-viewer-ui .golf-annotation-counter {white-space:nowrap;font:10px var(--golf-font-mono);padding:0 4px}

.golf-viewer-ui .golf-annotation-window-content {overflow:auto;padding:8px;min-height:0}
.golf-viewer-ui .golf-annotation-window-content[hidden] {display:none}
.golf-viewer-ui .golf-annotation-window-header:focus-visible {outline:2px solid var(--golf-primary);outline-offset:-2px}
:where(.golf-viewer-ui .golf-annotation) {
  padding:3px 8px;border:1px solid var(--golf-ink);border-left:3px solid var(--golf-annotation);border-radius:0;
  color:var(--golf-text);background:var(--golf-surface);white-space:nowrap;font:12px/1.5 var(--golf-font-mono);box-shadow:var(--golf-shadow-sm);
}
`;
export function installUiStyles(element: HTMLElement): void {
  const document = element.ownerDocument,
    root = element.getRootNode() as Document | ShadowRoot;
  const host = 'host' in root ? root : document.head;
  if (host.querySelector('style[data-golf-ui]')) return;
  const style = document.createElement('style');
  style.dataset.golfUi = '';
  style.textContent = styles;
  host.prepend(style);
}
