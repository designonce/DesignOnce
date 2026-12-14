# Page appearance

Use `.golf/pages/style.css` when composing a review page. Keep the renderer large and the model
visible; add findings and controls around it rather than replacing it with a dashboard. These styles
are optional for a custom entry; the session stage works without them.

| Token                         | Use                                                                                       |
| ----------------------------- | ----------------------------------------------------------------------------------------- |
| `--paper`, `--ink`, `--text`  | Page ground, text, structural borders                                                     |
| `--primary`                   | Links, current/pressed controls and focus; not status                                     |
| `--signal`                    | Removed geometry and accents; **not text on paper in light mode** (insufficient contrast) |
| `--annotation`                | Dimensions and labels on the model; keep separate from removed-geometry colour            |
| `--pass`, `--watch`, `--flag` | Coloured status text on paper; use `*-fill` backgrounds with `--on-fill` text             |

- Keep controls visibly bordered (`--border-control`), not only by a decorative hairline. Always
  pair status colour with a word such as Pass, Verify or Risk.
- Use square frames, hard unblurred shadows, no gradients except the drafting grid, and no italic
  text. `.golf/pages/style.css` uses the system sans-serif font for prose and the system monospace
  font for measurements, identifiers and part names; do not load web fonts from other hosts. Do not
  shrink uppercase mono labels below `--text-micro`.
- Check contrast in both light and dark modes. Honour `prefers-reduced-motion`; camera motion should
  convey a change of view, not decorate it.
- For the offline review/spin layout, `.golf/pages/shared/layout.css` supplies the stage and panel
  styles; do not assume its CSS is included in a new feed-backed entry.
