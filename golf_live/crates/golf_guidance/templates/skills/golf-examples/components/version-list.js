// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// This component uses the feed's saved version records, not activity cards or a page-specific format.
const text = (value) => value == null ? '—' : String(value);
const change = ({ from, to }) => `${text(from)} → ${text(to)}`;

/** A short description of the comparison carried by a version_changed record. */
export function versionSummary(entry) {
  const details = [];
  for (const [name, values] of Object.entries(entry.parameters ?? {}))
    if (values && typeof values === 'object') details.push(`${name}: ${change(values)}`);
  for (const part of entry.parts ?? []) {
    if (part.volume) details.push(`${part.name} volume: ${change(part.volume)}`);
    if (part.size) details.push(`${part.name} size: ${change(part.size)}`);
  }
  if (entry.diff) {
    const { added, removed, common, net } = entry.diff;
    details.push(`Diff: +${text(added)}, −${text(removed)}, common ${text(common)}, net ${text(net)}`);
  }
  return details.join(' · ') || 'No comparison';
}

/** Render the feed's versions. A manual choice pauses follow until the visible button resumes it. */
export function createVersionList({ list, followButton, onSelect, onFollow }) {
  let selected;
  let following = true;
  let generation;
  const pause = (number) => {
    selected = number;
    following = false;
    followButton.hidden = false;
  };
  const follow = () => {
    following = true;
    selected = undefined;
    followButton.hidden = true;
    onFollow();
  };
  list.addEventListener('click', (event) => {
    const row = event.target.closest('button[data-version]');
    if (!row || !list.contains(row)) return;
    pause(Number(row.dataset.version));
    onSelect(selected);
  });
  followButton.addEventListener('click', follow);
  return {
    get following() { return following; },
    get selected() { return selected; },
    pause,
    follow,
    reset() { following = true; selected = undefined; generation = undefined; followButton.hidden = true; list.replaceChildren(); },
    render(feed, shown) {
      if (generation !== feed.state.generation) {
        generation = feed.state.generation;
        following = true;
        selected = undefined;
        followButton.hidden = true;
      }
      const entries = feed.state.versions ?? [];
      const rows = entries.map((entry) => {
        const row = document.createElement('button');
        row.type = 'button';
        row.dataset.version = String(entry.version);
        row.setAttribute('aria-current', String(entry.version === shown));
        const title = document.createElement('strong');
        title.textContent = `Version ${entry.version}${entry.label ? ` · ${entry.label}` : ''}`;
        const detail = document.createElement('small');
        detail.textContent = [entry.status, versionSummary(entry)].filter(Boolean).join(' · ');
        row.append(title, detail);
        return row;
      });
      list.replaceChildren(...rows);
      list.hidden = !rows.length;
      followButton.hidden = following;
    },
  };
}
