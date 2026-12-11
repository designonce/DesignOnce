// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { checkedProposal, fieldLabel, openPage, storageKeyFor, submitOnEnter } from './page.js';

/** Shown when the page cannot wake the reviewing agent (and said once at publish). */
export const AGENT_LINE =
  "Messages here reach Claude only from the page's editors, while the Claude session that published it is watching. Otherwise, tell me in chat when you've written in a thread.";
const SELECTED = '#287da8';
/** The stage width, in CSS pixels, from which Threads starts open. */
const THREADS_OPEN_WIDTH = 1400;
const diffKey = ({ before, after }) => [
  ['rgb(158 173 191)', 'in both'],
  ['rgb(46 184 66)', `added in ${after}`],
  ['rgb(219 41 36)', `removed from ${before}`],
];
const FACE_ID = /\b(Face|Edge|Vertex)\(/;
const lc = (s) => (s ?? '').toLowerCase();
/** Said in a comment window when Claude cannot answer on this page. */
export const COMMENT_FALLBACK =
  "Saved to the record. Claude can't reply on this page right now; tell Claude in chat and it will answer here.";
// A comment reply never opens on an acknowledgement.
const ACK = /^(good|great|ok|okay|thanks|thank you|no problem|got it|understood|makes sense|perfect|nice|sure|fair enough|i see|noted|cool|excellent|interesting|agreed|alright|good question|great question)\b/i;
/** A comment reply: at most four short lines and one question, no face ids, no acknowledgement. */
const tidyReply = (text) => {
  let t = (text ?? '').split('\n').map((line) => line.trim()).filter(Boolean).slice(0, 4).join('\n');
  for (let i = 0; i < 3 && ACK.test(t); i += 1) {
    const cut = t.search(/[.!?,;:]\s+|\n/);
    if (cut < 0) return null;
    t = t.slice(cut + 1).trim();
  }
  if (!t || FACE_ID.test(t) || ACK.test(t)) return null;
  const first = t.indexOf('?');
  if (first >= 0 && t.indexOf('?', first + 1) >= 0) t = t.slice(0, first + 1);
  return t.slice(0, 600);
};
const node = (tag, className, textContent) => {
  const n = document.createElement(tag);
  if (className) n.className = className;
  if (textContent !== undefined) n.textContent = textContent;
  return n;
};

/**
 * The CAD spin: the review's items talked through one at a time, in one window over the model,
 * pinned on the faces each is about. The agent asks what the user wants from the review in the chat
 * first and writes it to the data's `brief`. Every pool item is a thread, listed in Threads from the
 * start; Back and Next go through them in pool order. A message in an item's thread goes to the
 * reviewing agent, who replies there; where the page cannot reach the agent, Claude on the page
 * (the artifact's `sample` capability) replies instead. Resolve closes an item's thread.
 */
export async function createSpin(root, data) {
  const page = await openPage(root, data, { workflow: 'spin', layout: 'stage', keepDiff: true, sections: '' });
  const { el, status, log, channel, quiet, threads, viewer } = page;
  const stage = el('stage');
  const items = new Map(data.pool.map((item) => [item.id, item]));
  for (const item of data.pool) {
    page.selection(item.part, item.faces ?? []);
    if (item.anchor) page.selection(item.part, [item.anchor]);
  }
  let sample = null;
  if (page.onArtifact) {
    try {
      sample = await globalThis.claude.use('sample');
    } catch {
      sample = null;
    }
  }
  // Whether a message here reaches the reviewing agent now: only where the host can send to Claude.
  let agentReachable = false;
  try {
    agentReachable = (await page.handles.comments?.canSendToClaude?.()) === 'available';
  } catch {
    agentReachable = false;
  }

  // ---- session ------------------------------------------------------------------------------
  // A session is one spin through the part. Its state is `sessions/<sid>` (this browser when the
  // page has no database); its turns are threads of kind `turn`.
  const db = page.handles.db;
  const localSessions = storageKeyFor(data, 'spin:sessions');
  const readLocal = () => {
    try {
      return JSON.parse(localStorage.getItem(localSessions) ?? '{}') ?? {};
    } catch {
      return {};
    }
  };
  // `open` is the item showing, so a reload opens it again; `raised` lists every item opened.
  const S = { sid: null, ended: false, startedAt: null, open: null, raised: [] };
  const saveSession = async () => {
    if (!S.sid) return;
    const doc = {
      spin: data.id,
      fingerprint: data.fingerprint,
      ended: S.ended,
      startedAt: S.startedAt,
      open: S.open,
      raised: S.raised,
      updatedAt: new Date().toISOString(),
    };
    if (db) {
      try {
        await db.doc(`sessions/${S.sid}`).set(JSON.parse(JSON.stringify(doc)));
      } catch (error) {
        status(`Not saved (${error.code ?? error.message})`, true);
      }
      return;
    }
    const all = readLocal();
    all[S.sid] = doc;
    try {
      localStorage.setItem(localSessions, JSON.stringify(all));
    } catch {
      /* kept for this visit only */
    }
  };
  // This spin's sessions: the database can hold other spins' threads, on other models.
  const spinSessions = new Set();
  const loadLastSession = async () => {
    let list = [];
    if (db) {
      try {
        list = (await db.collection('sessions').get()).docs.filter((d) => d.exists).map((d) => ({ ...d.data(), id: d.id }));
      } catch {
        list = [];
      }
    } else list = Object.entries(readLocal()).map(([id, s]) => ({ ...s, id }));
    const mine = list.filter((s) => s.spin === data.id);
    for (const s of mine) spinSessions.add(s.id);
    return mine.sort((a, b) => (a.startedAt ?? '').localeCompare(b.startedAt ?? '')).at(-1);
  };
  const newSession = async () => {
    Object.assign(S, {
      sid: `s${Date.now().toString(36)}`,
      ended: false,
      startedAt: new Date().toISOString(),
      open: null,
      raised: [],
    });
    log('spin-session', { session: S.sid });
    await saveSession();
  };

  // ---- the pool and the item threads ---------------------------------------------------------
  // The user's aim, inferred from the request before the page was made.
  const brief = data.brief ?? {};
  const READ = brief.read ?? 'Both';
  const eligible = (item) => !item.reads || READ === 'Both' || item.reads.includes(READ);
  const label = (id) => items.get(id)?.label ?? id;
  /** Pool items the agent raised as its own threads: they are talked about there. */
  const raised = () => new Set([...threads.docs.values()].filter((t) => t.kind === 'agent' && t.item).map((t) => t.item));
  /** The items the page goes through, in pool order. */
  const offered = () => data.pool.filter((item) => eligible(item) && !raised().has(item.id)).map((item) => item.id);
  /** This session's item threads, each saved with its first message or when resolved. */
  const turns = () =>
    [...threads.docs.values()]
      // Pages before this one set turns aside as `superseded`; they stay out.
      .filter((t) => t.kind === 'turn' && t.session === S.sid && !t.superseded)
      .sort((a, b) => (a.openedAt ?? '').localeCompare(b.openedAt ?? ''));
  /** The id of a pool item's thread in this session: one thread per item. */
  const turnId = (id) => `turn-${S.sid}-${id.replace(/[^A-Za-z0-9_.~:@+-]/g, '_')}`;
  const turnOf = (id) => turns().find((t) => t.item === id);
  /** Whether the reader has written in a thread; the page follows only the newest threads' messages. */
  const discussed = (t) => Boolean(t.discussedAt || threads.lastEntries.has(t.id));
  const resolved = (id) => {
    const t = turnOf(id);
    return Boolean(t && threads.isResolved(t));
  };
  /** Every face an item lights or anchors on, as `part|face`. */
  const itemFaces = (item) => {
    const v = item.visual ?? {};
    const ids = [
      ...(item.faces ?? []),
      item.anchor,
      ...(v.faces ?? []),
      ...(v.groups ?? []).flatMap((g) => g.faces ?? []),
      ...(v.measure?.faces ?? []),
    ].filter(Boolean);
    return new Set(ids.map((face) => `${v.part && v.kind === 'ghost' ? v.part : item.part}|${face}`));
  };
  const touches = (id, faces) => {
    const own = itemFaces(items.get(id));
    return (faces ?? []).some((f) => own.has(`${f.part}|${f.face}`));
  };

  // ---- the window ---------------------------------------------------------------------------
  // One window over the model: every turn, threads and the end. Pinned to the item's faces,
  // bottom centre until the reader drags it by its header; later windows open where it was left.
  // Where the stage is too narrow for it beside the menus at the bottom left, it sits above them.
  // A double-click on the header sends it back. It never covers the Rev A to Rev B slider.
  const POS_KEY = storageKeyFor(data, 'spin:window');
  let winPos = null;
  try {
    winPos = JSON.parse(localStorage.getItem(POS_KEY) ?? 'null');
  } catch {
    winPos = null;
  }
  const savePos = (pos) => {
    winPos = pos;
    try {
      if (pos) localStorage.setItem(POS_KEY, JSON.stringify(pos));
      else localStorage.removeItem(POS_KEY);
    } catch {
      /* kept for this visit only */
    }
  };
  let win = null;
  let shown = 0;
  const closeWindow = () => {
    shown += 1;
    if (!win) return;
    win.stops.forEach((stop) => stop());
    win.note.dispose();
    win = null;
  };
  const sliderBottom = () => {
    const bar = stage.querySelector('.golf-revisions');
    return bar ? Math.max(8, bar.getBoundingClientRect().bottom - stage.getBoundingClientRect().top + 8) : 8;
  };
  const place = () => {
    if (!win) return;
    const box = win.note.element;
    const W = stage.clientWidth,
      H = stage.clientHeight,
      top = sliderBottom();
    const head = box.querySelector('header')?.offsetHeight ?? 28;
    win.body.style.maxHeight = `${Math.max(140, H - top - head - 40)}px`;
    const w = box.offsetWidth,
      h = box.offsetHeight;
    const menus = stage.querySelector('.stage-buttons');
    let x = winPos ? winPos.x : (W - w) / 2;
    let y = winPos ? winPos.y : H - h - 16;
    // Beside an open menu, never under it.
    const panel = stage.querySelector('.record-panel:not([hidden])');
    if (!winPos && panel && x < panel.offsetLeft + panel.offsetWidth + 8) x = panel.offsetLeft + panel.offsetWidth + 16;
    if (!winPos && menus && x < menus.offsetLeft + menus.offsetWidth + 8) y = menus.offsetTop - h - 8;
    x = Math.min(Math.max(8, x), Math.max(8, W - w - 8));
    y = Math.min(Math.max(top, y), Math.max(top, H - h - 8));
    win.note.setPosition(x, y);
  };
  const openWindow = ({ title, body, anchor, actions }) => {
    closeWindow();
    const mine = shown;
    const after = page.part(data.parts.after);
    const point = anchor?.face ? page.part(anchor.part).centre(anchor.face) : after.centre();
    const note = viewer.annotate({ point, title, content: body, closable: false, headerActions: actions, maxWidth: 420 });
    note.element.classList.add('spin-window');
    if (!anchor?.face) note.line.remove();
    const header = note.element.querySelector('header');
    header.title = 'Drag to move. Double-click to send it back to the bottom centre.';
    const stops = [];
    const onDown = (event) => {
      if (event.target.closest('button')) return;
      // The viewer moves the window; this keeps it inside the stage and below the slider.
      const move = () => {
        const box = note.element,
          top = sliderBottom();
        const x = Math.min(Math.max(8, box.offsetLeft), Math.max(8, stage.clientWidth - box.offsetWidth - 8));
        const y = Math.min(Math.max(top, box.offsetTop), Math.max(top, stage.clientHeight - box.offsetHeight - 8));
        if (x !== box.offsetLeft || y !== box.offsetTop) note.setPosition(x, y);
      };
      const up = () => {
        removeEventListener('pointermove', move);
        removeEventListener('pointerup', up);
        savePos({ x: note.element.offsetLeft, y: note.element.offsetTop });
        log('window-moved', { x: note.element.offsetLeft, y: note.element.offsetTop });
      };
      addEventListener('pointermove', move);
      addEventListener('pointerup', up);
    };
    header.addEventListener('pointerdown', onDown);
    header.addEventListener('dblclick', (event) => {
      if (event.target.closest('button')) return;
      savePos(null);
      place();
      log('window-home', {});
    });
    const ro = new ResizeObserver(() => place());
    ro.observe(body);
    ro.observe(stage);
    stops.push(() => ro.disconnect());
    win = { note, body, stops, mine };
    place();
    return win;
  };
  const card = () => node('div', 'card spin-card');
  const headerButton = (parent, text, action) => {
    const b = node('button', 'golf-ui-button spin-head-button', text);
    b.type = 'button';
    b.addEventListener('click', (event) => {
      event.stopPropagation();
      void Promise.resolve(action()).catch((error) => status(error.message ?? String(error), true));
    });
    parent.append(b);
    return b;
  };
  const swatches = (pairs) => {
    const key = node('div', 'key');
    for (const [color, text] of pairs) {
      const row = node('span');
      const sw = node('i', 'sw');
      sw.style.background = color;
      row.append(sw, text);
      key.append(row);
    }
    return key;
  };
  /** What the model shows for an item, in words and colours: never face ids. */
  const visualKey = (item) => {
    const v = item.visual ?? {};
    if (v.kind === 'group') return swatches(v.groups.map((g) => [g.color, g.label ?? item.label ?? '']));
    if (v.kind === 'diff') return swatches(diffKey(page.labels));
    if (v.kind === 'edge') return swatches([[v.color ?? '#d9342b', v.label ?? item.label ?? '']]);
    if (v.kind === 'axis') {
      const seen = new Map();
      for (const a of v.axes ?? []) if (a.label && !seen.has(a.label)) seen.set(a.label, a.color ?? v.color ?? '#c97b2a');
      return swatches([...seen].map(([text, color]) => [color, text]));
    }
    if (item.faces?.length) return swatches([[SELECTED, item.label ?? '']]);
    return null;
  };
  const sayAgentLine = (body) => {
    const line = node('p', 'note agent-line', AGENT_LINE);
    line.hidden = agentReachable;
    body.append(line);
    // The host learns of watching sessions after load, so each showing asks again.
    void page.handles.comments?.canSendToClaude?.().then(
      (can) => {
        agentReachable = can === 'available';
        line.hidden = agentReachable;
      },
      () => {},
    );
  };
  /** The window's line about pointing: how many faces are lit, and that they go with the reply. */
  const pointNoteText = (list = page.pointing.list()) =>
    list.length
      ? `${list.length} face${list.length > 1 ? 's' : ''} lit on the model ${list.length > 1 ? 'go' : 'goes'} with your reply. Click empty space to clear.`
      : 'Click a face to point at it; right-click a face to comment on it.';
  const pointNote = () => node('p', 'note selnote', pointNoteText());
  page.pointing.onChange((list) => {
    for (const line of stage.querySelectorAll('.selnote')) line.textContent = pointNoteText(list);
  });
  /** The lit faces, taken for a reply: they are stored with it and the selection clears. */
  const takePointed = () => {
    const faces = page.pointing.list();
    if (faces.length) page.pointing.clear();
    return faces;
  };

  // ---- thread entries -------------------------------------------------------------------------
  const numbered = new Map();
  const nextEntry = (id, listed = []) => {
    const start = Math.max(numbered.get(id) ?? 0, threads.lastEntries.get(id)?.n ?? 0);
    const n = listed.reduce((most, e) => Math.max(most, e.n), start) + 1;
    numbered.set(id, n);
    return n;
  };
  /** Draws a thread's messages into `box` as they arrive; returns the stop and the latest list. */
  const watchEntries = (id, box) => {
    const state = { entries: [] };
    const draw = (entries) => {
      state.entries = entries;
      box.replaceChildren();
      for (const e of entries) {
        const row = node('div', `entry${e.by === 'claude' ? ' claude' : ''}`);
        const who = e.by === 'claude' ? 'Claude' : e.by === threads.me || e.by === 'me' ? 'You' : 'Someone';
        row.append(node('span', 'who', who), node('span', 'said', e.text));
        box.append(row);
      }
      box.hidden = !entries.length;
      place();
    };
    const stop = channel.unavailable ? () => {} : channel.entries(id, draw, () => undefined);
    return { stop, state };
  };
  const saveEntry = async (id, text, by, via = quiet, listed = [], faces = []) => {
    const n = nextEntry(id, listed);
    const entry = { n, by, at: new Date().toISOString(), text: text.slice(0, 4000), faces };
    await via.saveEntry(id, entry);
    return entry;
  };
  // Asked once: a send to Claude must follow the reader's key press closely.
  let whoAmI = null;
  const me = () => (whoAmI ??= channel.me().then((id) => id || 'me'));
  /** A message the page will not answer itself goes to the reviewing agent. */
  const wakeAgent = async (id, n, text) => {
    const result = await channel.notify(id, root.querySelector('h1'), `Thread: ${id} #${n}\n${text}`);
    return result?.status ?? '';
  };

  // ---- item threads ---------------------------------------------------------------------------
  let viewing = null; // item thread id | 'end' | `thread:<id>`
  let showingItem = null; // the item last shown
  let busy = false;
  const cameraState = () => {
    const c = viewer.camera;
    return { direction: [...c.direction], up: c.up.toArray(), target: c.target.toArray(), height: c.height };
  };
  /** Draws the item's visual; with a stored camera, puts the camera back where the thread had it. */
  const drawItem = (item, camera, target) => {
    page.resetView();
    const mine = shown;
    const drawing = page.show(item, { live: () => mine === shown, target });
    if (camera) viewer.camera.setState(camera);
    return drawing;
  };
  /** An item's thread: the saved one, or an unsaved one, saved with its first message. */
  const turnFor = (id) => {
    const saved = turnOf(id);
    if (saved) return saved;
    const item = items.get(id);
    return {
      id: turnId(id),
      kind: 'turn',
      session: S.sid,
      item: id,
      sentence: item.sentence,
      title: item.label ?? id,
      titleBy: 'page',
      anchor: { part: item.part, face: item.anchor ?? item.faces?.[0] ?? null },
      faces: (item.faces ?? []).map((face) => ({ part: item.part, face })),
    };
  };
  const ensureTurn = async (t) => {
    if (threads.docs.has(t.id)) return threads.docs.get(t.id);
    const { id, ...fields } = t;
    await threads.save(id, { ...fields, camera: cameraState() });
    return threads.docs.get(id);
  };
  /**
   * Tells the reviewing agent of `entry` in thread `t`, from the reader's click. Where the page
   * cannot reach the agent, Claude on the page replies in the thread instead; a send refused as too
   * late waits on Send to Claude in the header. Resolves what to tell the reader.
   */
  const tellAgent = async (t, entry, earlier) => {
    const result = await channel.notify(t.id, root.querySelector('h1'), `Thread: ${t.id} #${entry.n}\n${entry.text}`);
    if (result?.sent || ['claude_unavailable', 'consent_required'].includes(result?.code)) return result.status;
    const reply = await commentReply(t.id, [], [...earlier, entry], items.get(t.item));
    if (!reply) return result?.status ?? '';
    await saveEntry(t.id, reply, 'claude', quiet, [...earlier, entry], []);
    log('thread-reply', { thread: t.id, source: 'claude' });
    return '';
  };
  /** The checked proposal for an item, where the agent has made one. */
  const proposalFor = (item) =>
    (data.proposals ?? []).find(
      (p) => p.finding === item.id && checkedProposal(p),
    );

  /**
   * An item's thread in the window: its sentence, its visual's key, its messages and a box. Send
   * (or Enter) goes to the reviewing agent; Ask for a change asks the agent for a checked change;
   * Resolve closes the thread. Back and Next go through the items in pool order.
   */
  const showItem = async (t) => {
    const item = items.get(t.item);
    viewing = t.id;
    showingItem = t.item;
    S.ended = false;
    S.open = t.item;
    if (!S.raised.includes(t.item)) S.raised.push(t.item);
    void saveSession();
    log('item', { session: S.sid, item: t.item });
    const body = card();
    body.append(node('p', 'question', t.sentence));
    const key = item ? visualKey(item) : null;
    if (key) body.append(key);
    const target = node('div', 'measure-target');
    const v = item?.visual;
    const measured = v?.kind === 'measure' ? v : v?.measure;
    if (measured) body.append(node('p', 'eyebrow', fieldLabel(measured.field)), target);
    const messages = node('div', 'thread');
    body.append(messages);
    const line = node('p', 'note card-status');
    const report = (text, error = false) => {
      line.textContent = text ?? '';
      line.classList.toggle('error', error);
    };
    const box = node('textarea');
    box.setAttribute('aria-label', 'Message');
    box.placeholder = 'Write here, or tell me where to look. Enter sends.';
    const actions = node('div', 'row');
    const buttons = [];
    const action = (text, className, run) => {
      const b = node('button', className, text);
      b.type = 'button';
      b.addEventListener('click', () => void run());
      actions.append(b);
      buttons.push(b);
      return b;
    };
    // This window's own: a slow reply in one item never holds up another.
    let working = false;
    const work = async (run) => {
      if (working) return;
      working = true;
      for (const b of buttons) b.disabled = true;
      try {
        await run();
      } catch (error) {
        report(error.message ?? String(error), true);
      } finally {
        working = false;
        for (const b of buttons) b.disabled = false;
        resolve.sync();
      }
    };
    const post = async (text) => {
      const faces = takePointed();
      const saved = await ensureTurn(t);
      const entry = await saveEntry(saved.id, text, await me(), quiet, watcher.state.entries, faces);
      void threads.save(saved.id, { discussedAt: entry.at });
      box.value = '';
      log('thread-message', { session: S.sid, thread: saved.id, item: t.item, n: entry.n, text });
      report(sample || channel.delivery === 'send' ? 'Sending…' : '');
      report(await tellAgent(saved, entry, watcher.state.entries));
    };
    const send = () =>
      work(async () => {
        const said = box.value.trim();
        if (!said) {
          box.focus();
          report('Type a message, then Enter.');
          return;
        }
        await post(said);
      });
    action('Send', 'primary', send);
    submitOnEnter(box, () => void send());
    if (item?.kind === 'finding')
      action('Ask for a change', '', () =>
        work(async () => {
          const said = box.value.trim();
          log('proposal-request', { item: item.id, text: said });
          await post(said ? `Please suggest a change: ${said}` : 'Please suggest a change for this.');
          // Written after the send, which must follow the reader's click closely.
          if (db)
            await db.doc(`requests/${item.id}`).set({ kind: 'proposal', item: item.id, text: said, by: await me(), at: new Date().toISOString() });
        }),
      );
    const proposal = item && proposalFor(item);
    if (proposal)
      action('Show the proposed change', '', () =>
        work(async () => {
          page.paint(proposal.part, proposal.faces ?? [], { color: '#c37929', opacity: 1, visible: true });
          report(proposal.shown ?? `${proposal.title}: shown on the model, checked; your CAD is unchanged.`);
          log('proposal-shown', { proposal: proposal.id, run: proposal.run, checks: proposal.checks });
        }),
      );
    const resolve = node('button', '', 'Resolve');
    resolve.type = 'button';
    resolve.sync = () => {
      const saved = threads.docs.get(t.id);
      resolve.textContent = saved && threads.isResolved(saved) ? 'Reopen' : 'Resolve';
    };
    resolve.addEventListener('click', () =>
      void work(async () => {
        const saved = await ensureTurn(t);
        const done = !threads.isResolved(saved);
        await threads.save(saved.id, { resolvedAt: done ? new Date().toISOString() : null, resolvedBy: done ? await me() : null });
        log(done ? 'thread-resolved' : 'thread-reopened', { thread: saved.id, item: t.item });
        drawRecordPanels();
      }),
    );
    actions.append(resolve);
    buttons.push(resolve);
    resolve.sync();
    body.append(box, pointNote(), actions, line);
    sayAgentLine(body);
    const head = node('span', 'pin-nav');
    const order = offered();
    const at = order.indexOf(t.item);
    if (at > 0) headerButton(head, 'Back', () => back());
    headerButton(head, 'Next', () => next());
    const opened = openWindow({ title: item?.label ?? t.item, body, anchor: t.anchor, actions: head });
    const watcher = watchEntries(t.id, messages);
    opened.stops.push(watcher.stop);
    // A message after Resolve opens the thread again: the button follows the messages.
    const follow = new MutationObserver(() => resolve.sync());
    follow.observe(messages, { childList: true, subtree: true });
    opened.stops.push(() => follow.disconnect());
    threads.opened = t.id;
    drawRecordPanels();
    if (!item) return;
    // The visual draws in the background: a slow measurement never holds up the conversation.
    drawItem(item, t.camera, target).catch((error) => {
      if (opened === win) report(error.message ?? String(error), true);
    });
    box.focus({ preventScroll: true });
  };
  /**
   * An earlier thread, opened from the record: its messages and a box. A message here stays in
   * this thread and goes to the reviewing agent; it never moves the spin on.
   */
  const showThread = async (t) => {
    viewing = `thread:${t.id}`;
    // An agent thread can name a pool item, and opens with its question.
    const item = t.kind === 'agent' ? items.get(t.item) ?? null : null;
    const body = card();
    if (t.kind === 'agent' && item) {
      body.append(node('p', 'question', item.sentence));
      const key = visualKey(item);
      if (key) body.append(key);
    }
    const title = node('input', 'title-edit');
    title.value = t.title || 'Your thread';
    title.setAttribute('aria-label', 'Thread title');
    title.addEventListener('change', () =>
      void threads.save(t.id, { title: title.value.trim() || null, titleBy: threads.me || 'reader' }),
    );
    submitOnEnter(title, () => title.blur());
    body.append(title);
    const target = node('div', 'measure-target');
    const v = item?.visual;
    const measured = v?.kind === 'measure' ? v : v?.measure;
    if (measured) body.append(node('p', 'eyebrow', fieldLabel(measured.field)), target);
    const messages = node('div', 'thread');
    body.append(messages);
    sayAgentLine(body);
    const box = node('textarea');
    box.setAttribute('aria-label', 'Message');
    box.placeholder = 'Write here. Enter sends.';
    const line = node('p', 'note card-status');
    const send = async () => {
      const said = box.value.trim();
      if (!said || busy) return;
      busy = true;
      try {
        const entry = await saveEntry(t.id, said, await me(), channel, watcher.state.entries, takePointed());
        box.value = '';
        log('thread-message', { thread: t.id, n: entry.n, text: said, advanced: false });
        line.textContent = await wakeAgent(t.id, entry.n, said);
      } catch (error) {
        line.textContent = error.message ?? String(error);
      } finally {
        busy = false;
      }
    };
    submitOnEnter(box, () => void send());
    const actions = node('div', 'row');
    const sendButton = node('button', 'primary', 'Send');
    sendButton.type = 'button';
    sendButton.addEventListener('click', () => void send());
    actions.append(sendButton);
    const resolve = node('button', '', 'Resolve');
    resolve.type = 'button';
    const sync = () => {
      const now = threads.docs.get(t.id) ?? t;
      resolve.textContent = threads.isResolved(now) ? 'Reopen' : 'Resolve';
    };
    sync();
    resolve.addEventListener('click', async () => {
      const done = !threads.isResolved(threads.docs.get(t.id) ?? t);
      await threads.save(t.id, { resolvedAt: done ? new Date().toISOString() : null, resolvedBy: done ? threads.me || 'reader' : null });
      sync();
    });
    actions.append(resolve);
    body.append(box, actions, line);
    const head = node('span', 'pin-nav');
    headerButton(head, 'Back to the spin', () => resume());
    const opened = openWindow({
      title: t.title || item?.label || 'Your thread',
      body,
      anchor: t.anchor ?? (item ? { part: item.part, face: item.anchor ?? item.faces?.[0] ?? null } : null),
      actions: head,
    });
    const watcher = watchEntries(t.id, messages);
    opened.stops.push(watcher.stop);
    threads.opened = t.id;
    if (item) {
      void drawItem(item, t.camera, target).catch(() => undefined);
    } else {
      page.resetView();
      for (const f of threads.facePairs(t)) page.paint(f.part, [f.face], { color: SELECTED, opacity: 1, visible: true });
    }
    box.focus({ preventScroll: true });
  };

  /** Opens an item's thread, from Back, Next or Threads. */
  const openItem = async (id) => showItem(turnFor(id));

  // ---- the end ---------------------------------------------------------------------------------
  const coverage = () => {
    const ids = offered();
    const written = new Set(turns().filter(discussed).map((t) => t.item));
    return {
      read: READ,
      resolved: ids.filter(resolved).map(label),
      discussed: ids.filter((id) => written.has(id) && !resolved(id)).map(label),
      opened: ids.filter((id) => S.raised.includes(id) && !written.has(id) && !resolved(id)).map(label),
      notOpened: ids.filter((id) => !S.raised.includes(id) && !resolved(id)).map(label),
      checked: data.coverage?.checked ?? [],
      notChecked: data.coverage?.notChecked ?? [],
    };
  };
  const coverageBlock = (c) => {
    const box = node('div', 'coverage');
    box.append(node('p', 'eyebrow', `Coverage · ${c.read} read`));
    for (const [title, list] of [
      ['Resolved', c.resolved],
      ['Discussed, still open', c.discussed],
      ['Opened, nothing written', c.opened],
      ['Not opened', c.notOpened],
      ['Checked on the geometry', c.checked],
      ['Not checked', c.notChecked],
    ]) {
      const row = node('div', 'coverage-row');
      row.append(node('span', 'coverage-title', title), node('span', 'coverage-list', list.length ? list.join('; ') : 'none'));
      box.append(row);
    }
    return box;
  };
  /** Resolve / Reopen for the thread `getId()` names; hidden until the thread exists. */
  const resolveButton = (getId) => {
    const b = node('button', '', 'Resolve');
    b.type = 'button';
    const sync = () => {
      const t = threads.docs.get(getId());
      b.hidden = !t;
      b.textContent = t && threads.isResolved(t) ? 'Reopen' : 'Resolve';
    };
    b.addEventListener('click', async () => {
      const t = threads.docs.get(getId());
      if (!t) return;
      const done = !threads.isResolved(t);
      await threads.save(t.id, { resolvedAt: done ? new Date().toISOString() : null, resolvedBy: done ? await me() : null });
      log(done ? 'thread-resolved' : 'thread-reopened', { thread: t.id });
      sync();
      drawRecordPanels();
    });
    sync();
    return { button: b, sync };
  };
  /**
   * A general thread about the part, in the window: `existing` to open again, or none for a new
   * one. With `end`, it is what the spin shows after the last item.
   */
  const openGeneral = (existing = null, { end = false } = {}) => {
    viewing = end ? 'end' : `thread:${existing?.id}`;
    page.resetView();
    if (data.diff?.regions) page.showDiff({ fit: false });
    let id = existing?.id ?? null;
    const body = card();
    if (end) {
      body.append(node('p', 'question', 'That’s everything I wanted to raise.'));
      body.append(
        node('p', 'note', 'Start a thread about anything on the part below, or right-click a face to talk about a specific feature.'),
      );
    }
    const messages = node('div', 'thread');
    const box = node('textarea');
    box.setAttribute('aria-label', 'New thread');
    box.placeholder = existing ? 'Write here. Enter sends.' : 'What do you want to talk about? Enter sends.';
    const line = node('p', 'note card-status');
    const actions = node('div', 'row');
    const send = node('button', 'primary', 'Send');
    send.type = 'button';
    const resolve = resolveButton(() => id);
    actions.append(send, resolve.button);
    body.append(messages, box, actions, line);
    sayAgentLine(body);
    const head = node('span', 'pin-nav');
    if (end && offered().length) headerButton(head, 'Back', () => back());
    if (!end) headerButton(head, 'Back to the spin', () => resume());
    const opened = openWindow({ title: end ? 'The end' : existing?.title || 'Thread', body, anchor: null, actions: head });
    let watcher = id ? watchEntries(id, messages) : null;
    if (watcher) opened.stops.push(watcher.stop);
    const go = async () => {
      const said = box.value.trim();
      if (!said || busy) {
        box.focus();
        return;
      }
      busy = true;
      send.disabled = true;
      line.textContent = sample ? 'Thinking…' : 'Saving…';
      try {
        if (!id) {
          id = `g-${S.sid}-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 5)}`;
          await threads.save(id, {
            kind: 'reader',
            session: S.sid,
            title: said.slice(0, 60),
            titleBy: await me(),
            anchor: { part: data.parts.after, face: null },
            faces: [],
          });
          watcher = watchEntries(id, messages);
          resolve.sync();
          opened.stops.push(watcher.stop);
        }
        const mine = await saveEntry(id, said, await me(), quiet, watcher.state.entries, takePointed());
        box.value = '';
        log('thread-message', { thread: id, n: mine.n, text: said, general: true });
        const reply = await commentReply(id, [], [...watcher.state.entries, mine]);
        await saveEntry(id, reply ?? COMMENT_FALLBACK, 'claude', quiet, [...watcher.state.entries, mine], []);
        log('thread-reply', { thread: id, source: reply ? 'claude' : 'fallback' });
        line.textContent = '';
        drawRecordPanels();
      } catch (error) {
        line.textContent = error.message ?? String(error);
      } finally {
        busy = false;
        send.disabled = false;
      }
    };
    send.addEventListener('click', () => void go());
    submitOnEnter(box, () => void go());
    box.focus({ preventScroll: true });
  };
  /** After the last item: the coverage goes in the record, once, and the window offers threads. */
  const ending = async () => {
    if (!S.ended) log('coverage', { session: S.sid, ...coverage() });
    S.ended = true;
    await saveSession();
    openGeneral(null, { end: true });
  };

  // ---- Back, Next, resume ----------------------------------------------------------------------
  /**
   * Where the item showing sits among those offered: its place, or where it would be when it has
   * left them, as when the agent has raised it as a thread of its own.
   */
  const placeShowing = () => {
    const order = offered();
    const at = order.indexOf(showingItem);
    if (at >= 0) return { order, at, here: true };
    const pool = data.pool.map((item) => item.id);
    const after = order.findIndex((id) => pool.indexOf(id) > pool.indexOf(showingItem));
    return { order, at: after < 0 ? order.length : after, here: false };
  };
  /** The item before the one showing, or the last item from the end. */
  const back = async () => {
    const order = offered();
    log('back', { from: viewing });
    if (viewing === 'end') {
      S.ended = false;
      await saveSession();
      if (order.length) await openItem(order.at(-1));
      return;
    }
    const { at } = placeShowing();
    if (at > 0) await openItem(order[at - 1]);
  };
  /** The item after the one showing; after the last, the end. */
  const next = async () => {
    const { order, at, here } = placeShowing();
    log('next', { from: viewing });
    const to = here ? at + 1 : at;
    if (to < order.length) await openItem(order[to]);
    else await ending();
  };
  /** Back to the spin: the item showing when the page closed, else the first open item, else the end. */
  const resume = async () => {
    if (S.ended) return ending();
    const order = offered();
    if (S.open && order.includes(S.open)) return openItem(S.open);
    const first = order.find((id) => !resolved(id));
    return first ? openItem(first) : ending();
  };

  // ---- comments on faces ---------------------------------------------------------------------
  // Right-click a face (a long press on touch): a comment window pinned to it. A comment is a reader
  // thread, `threads/<id>` with its anchor and faces; its entries carry the face too. Claude answers
  // in the window through `sample`, from the face's geometry and the pool items that touch it.
  let comment = null;
  const closeComment = (clear = true) => {
    if (!comment) return;
    comment.stop();
    comment.note.dispose();
    comment = null;
    if (clear) page.pointing.clear();
  };
  /** Words for a face: the pool item it belongs to, or its kind. Never its id. */
  const faceName = (f) => {
    const item = data.pool.find((i) => touches(i.id, [f]));
    if (item) return item.label ?? item.id;
    const kind = page.faceInfo(f.part, f.face).kind;
    const name = page.partLabel(f.part);
    return kind ? `${lc(kind)} face, ${name}` : `a face of ${name}`;
  };
  /** Claude's reply in a comment on `faces`, in `item`'s thread, or in a general thread with neither. */
  const commentReply = async (t, faces, entries, item = null) => {
    if (!sample) return null;
    const related = data.pool
      .filter((item) => !faces.length || touches(item.id, faces))
      .slice(0, 12)
      .map((item) => ({ label: item.label, kind: item.kind, facts: item.facts ?? '', sentence: item.sentence }));
    const geometry = faces.map((f) => (({ face: _id, ...rest }) => rest)(page.faceInfo(f.part, f.face)));
    const where = item
      ? `The designer is talking through this review item, and the reviewing agent could not be reached (JSON): ${JSON.stringify({ label: item.label, kind: item.kind, sentence: item.sentence, facts: item.facts ?? '' })}
What they want from the review, inferred from their request (JSON): ${JSON.stringify(brief)}`
      : faces.length
      ? `The designer right-clicked ${faces.length > 1 ? `${faces.length} faces` : 'a face'} and commented on ${faces.length > 1 ? 'them' : 'it'}.
Face geometry (JSON, mm): ${JSON.stringify(faces.length > 1 ? geometry : geometry[0])}
Review items that touch ${faces.length > 1 ? 'these faces' : 'this face'} (JSON): ${JSON.stringify(related)}`
      : `The designer started a general thread about the part.
Review items (JSON): ${JSON.stringify(related)}`;
    const prompt = `You are a mechanical engineer reviewing a CAD part with its designer. Part: ${data.about ?? data.title}. ${where}
Thread so far (JSON): ${JSON.stringify(entries.map((e) => ({ who: e.by === 'claude' ? 'claude' : 'designer', text: e.text })))}
Reply in at most four short lines, plain text, at most one question. Never write a face id. Use only the facts given; say plainly when you don't know. Do not open with an acknowledgement ("Good point", "Thanks", "Got it" and the like).`;
    try {
      const reply = await sample(prompt, { modelTier: 'default', cache: false });
      const tidy = tidyReply(reply?.text);
      if (!tidy) log('comment-reply-refused', { thread: t, text: reply?.text ?? '' });
      return tidy;
    } catch (error) {
      if (error?.code === 'not_granted') sample = null;
      log('sample-failed', { code: error?.code ?? String(error), where: faces.length ? 'comment' : 'thread' });
      return null;
    }
  };
  /**
   * A comment window on `face` and every face lit with it: a right-click with faces lit comments on
   * them all; a thread opened again takes the faces it was about.
   */
  const openComment = (face, event = null, existing = null) => {
    const key = (f) => `${f.part}|${f.face}`;
    const about = existing?.faces?.length
      ? existing.faces
      : [face, ...page.pointing.list().filter((f) => key(f) !== key(face))];
    closeComment(false);
    page.pointing.only(...about);
    const id = existing?.id ?? `c-${S.sid}-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 5)}`;
    const body = card();
    const messages = node('div', 'thread');
    const box = node('textarea');
    box.setAttribute('aria-label', 'Comment');
    box.placeholder = about.length > 1 ? 'What about these faces? Enter sends.' : 'What about this face? Enter sends.';
    const line = node('p', 'note card-status');
    const actions = node('div', 'row');
    const send = node('button', 'primary', 'Send');
    send.type = 'button';
    const close = node('button', '', 'Close');
    close.type = 'button';
    const resolve = resolveButton(() => id);
    actions.append(send, resolve.button, close);
    body.append(messages, box, actions, line);
    const at = face.point ?? page.part(face.part).centre(face.face);
    const note = viewer.annotate({
      point: at,
      title: `Comment · ${faceName(face)}${about.length > 1 ? ` and ${about.length - 1} more` : ''}`,
      content: body,
      closable: false,
      maxWidth: 360,
      color: page.pointing.colour,
    });
    note.element.classList.add('spin-window', 'comment-window');
    const r = stage.getBoundingClientRect();
    const w = Math.min(360, stage.clientWidth - 32);
    const x = event ? event.clientX - r.left + 24 : stage.clientWidth - w - 24;
    const y = event ? event.clientY - r.top - 40 : sliderBottom();
    note.setPosition(
      Math.min(Math.max(8, x), Math.max(8, stage.clientWidth - w - 8)),
      Math.min(Math.max(sliderBottom(), y), Math.max(sliderBottom(), stage.clientHeight - 260)),
    );
    const watcher = watchEntries(id, messages);
    comment = { id, note, stop: watcher.stop, face };
    const go = async () => {
      const said = box.value.trim();
      if (!said || busy) {
        box.focus();
        return;
      }
      busy = true;
      send.disabled = true;
      line.textContent = sample ? 'Thinking…' : 'Saving…';
      try {
        const where = { part: face.part, face: face.face };
        const faces = about.map((f) => ({ part: f.part, face: f.face }));
        if (!threads.docs.has(id)) {
          await threads.save(id, { kind: 'reader', session: S.sid, title: null, titleBy: null, anchor: where, faces });
          resolve.sync();
        }
        const mine = await saveEntry(id, said, await me(), quiet, watcher.state.entries, faces);
        box.value = '';
        log('comment', { thread: id, n: mine.n, part: face.part, face: face.face, faces, text: said });
        const reply = await commentReply(id, faces, [...watcher.state.entries, mine]);
        await saveEntry(id, reply ?? COMMENT_FALLBACK, 'claude', quiet, [...watcher.state.entries, mine], []);
        log('comment-reply', { thread: id, source: reply ? 'claude' : 'fallback' });
        line.textContent = '';
        drawRecordPanels();
      } catch (error) {
        line.textContent = error.message ?? String(error);
      } finally {
        busy = false;
        send.disabled = false;
      }
    };
    send.addEventListener('click', () => void go());
    submitOnEnter(box, () => void go());
    close.addEventListener('click', () => closeComment());
    setTimeout(() => box.focus({ preventScroll: true }), 0);
    log('comment-open', { thread: id, part: face.part, face: face.face, resumed: Boolean(existing) });
  };
  const stopPointing = page.enablePointing({ onComment: (face, event) => openComment(face, event) });
  const readerThreads = (onFace) =>
    [...threads.docs.values()]
      .filter((t) => t.kind === 'reader' && t.session === S.sid && Boolean(t.anchor?.face) === onFace)
      .sort((a, b) => (a.openedAt ?? '').localeCompare(b.openedAt ?? ''));
  /** This session's comments on faces, oldest first. */
  const comments = () => readerThreads(true);
  /** This session's general threads, about the part as a whole, oldest first. */
  const generals = () => readerThreads(false);

  // ---- the Record and Threads menus, bottom left, opening upward; one open at a time ------------
  const panelButton = (text, className) => {
    const b = node('button', `stage-button ${className}`, text);
    b.type = 'button';
    b.setAttribute('aria-pressed', 'false');
    return b;
  };
  const recordButton = panelButton('Record', 'record-button');
  const threadsButton = panelButton('Threads', 'threads-button');
  const recordPanel = node('section', 'stage-panel record-panel');
  const threadsPanel = node('section', 'stage-panel record-panel threads-panel');
  recordPanel.setAttribute('aria-label', 'Record');
  threadsPanel.setAttribute('aria-label', 'Threads');
  const panels = [
    [recordButton, recordPanel, () => drawRecord()],
    [threadsButton, threadsPanel, () => drawThreads()],
  ];
  const closePanels = () => {
    for (const [button, panel] of panels) {
      panel.hidden = true;
      button.setAttribute('aria-pressed', 'false');
    }
  };
  closePanels();
  const buttons = node('div', 'stage-buttons');
  buttons.append(recordButton, threadsButton);
  stage.append(buttons, recordPanel, threadsPanel);
  for (const [button, panel, draw] of panels)
    button.addEventListener('click', () => {
      const open = panel.hidden;
      closePanels();
      panel.hidden = !open;
      button.setAttribute('aria-pressed', String(open));
      draw();
    });
  const panelHead = (panel, title) => {
    const head = node('div', 'row record-head');
    head.append(node('strong', '', title));
    const close = node('button', '', 'Close');
    close.type = 'button';
    close.addEventListener('click', closePanels);
    head.append(close);
    panel.append(head);
  };
  /** The record: the session, its coverage once the spin has ended, and the downloadable record. */
  const drawRecord = () => {
    if (recordPanel.hidden) return;
    recordPanel.replaceChildren();
    panelHead(recordPanel, 'Record');
    recordPanel.append(
      node('p', 'note', `${READ} read · ${offered().filter(resolved).length} of ${offered().length} items resolved · ${comments().length + generals().length} threads of yours`),
    );
    if (brief.said) recordPanel.append(node('p', 'note', `You asked for: “${brief.said}”`));
    if (S.ended) recordPanel.append(coverageBlock(coverage()));
    const tools = node('div', 'row');
    const dl = node('button', '', 'Download record');
    dl.type = 'button';
    dl.addEventListener('click', () => void page.downloadRecord().catch((e) => status(e.message, true)));
    tools.append(dl);
    if (S.ended) {
      const again = node('button', '', 'New spin');
      again.type = 'button';
      again.addEventListener('click', async () => {
        closePanels();
        await newSession();
        await resume();
      });
      tools.append(again);
    }
    recordPanel.append(tools);
    sayAgentLine(recordPanel);
  };
  /**
   * A thread as a card in the Threads panel: its name, what it is, its last message, and "New reply"
   * when Claude has replied since it was read. The whole card opens it, and the panel stays open.
   */
  const threadRow = (list, { title, about, t = null, open, current = false }) => {
    const li = node('li', 'thread-item');
    const b = node('button', 'thread-open');
    b.type = 'button';
    if (current || (t && (viewing === t.id || viewing === `thread:${t.id}`))) b.setAttribute('aria-current', 'true');
    b.addEventListener('click', async () => {
      await open();
      drawThreads();
    });
    const top = node('span', 'thread-top');
    top.append(node('span', 'thread-title', title));
    if (t && threads.unread(t)) top.append(node('span', 'pill verify', 'New reply'));
    b.append(top, node('span', 'thread-about', about));
    const last = t && threads.lastEntries.get(t.id);
    if (last) b.append(node('span', 'thread-last', `${last.by === 'claude' ? 'Claude' : last.by === threads.me ? 'You' : 'Someone'}: ${last.text.slice(0, 80)}`));
    li.append(b);
    list.append(li);
  };
  const unreadCount = () => [...threads.docs.values()].filter((t) => threads.unread(t)).length;
  const drawThreadsButton = () => {
    const n = unreadCount();
    threadsButton.textContent = n ? `Threads · ${n} new` : 'Threads';
  };
  let closedOpen = false;
  /**
   * Every conversation of the spin: each pool item, from the start and in any order, with the
   * agent's own threads, and what the user started (comments on faces and general threads).
   * Resolved threads go in a collapsed Closed section.
   */
  const drawThreads = () => {
    drawThreadsButton();
    if (threadsPanel.hidden) return;
    threadsPanel.replaceChildren();
    panelHead(threadsPanel, 'Threads');
    const section = (title, empty) => {
      threadsPanel.append(node('p', 'eyebrow', title));
      const list = node('ol', 'thread-list');
      threadsPanel.append(list);
      return { list, done: () => !list.children.length && list.append(node('li', 'note', empty)) };
    };
    const closed = [];
    const place = (list, row) => (row.t && threads.isResolved(row.t) ? closed.push(row) : threadRow(list, row));
    const { list: agent, done: agentDone } = section('Agent threads', 'Nothing raised yet.');
    for (const id of offered()) {
      const t = turnOf(id) ?? null;
      place(agent, {
        title: label(id),
        about: t && discussed(t) ? 'Discussed' : S.raised.includes(id) ? 'Opened' : 'Not opened yet',
        t,
        current: viewing === turnId(id),
        open: () => openItem(id),
      });
    }
    for (const t of [...threads.docs.values()].filter((x) => x.kind === 'agent'))
      place(agent, { title: t.title || 'From the reviewing agent', about: 'Opened by the reviewing agent', t, open: () => showThread(t) });
    agentDone();
    const { list: user, done: userDone } = section('User threads', 'None yet. Right-click a face to comment on it.');
    for (const t of comments()) {
      const face = t.anchor ?? t.faces?.[0];
      place(user, {
        title: face ? faceName(face) : 'A face',
        about: 'Comment on a face',
        t,
        open: () => openComment({ part: face.part, face: face.face }, null, t),
      });
    }
    for (const t of generals()) place(user, { title: t.title || 'Thread', about: 'About the part', t, open: () => openGeneral(t) });
    for (const t of [...threads.docs.values()].filter((x) => x.kind === 'reader' && x.session !== S.sid && spinSessions.has(x.session)))
      place(user, { title: t.title || 'Earlier thread', about: 'From an earlier spin', t, open: () => showThread(t) });
    userDone();
    if (!closed.length) return;
    const details = node('details', 'closed-threads');
    details.open = closedOpen;
    details.addEventListener('toggle', () => {
      closedOpen = details.open;
    });
    details.append(node('summary', 'eyebrow', `Closed (${closed.length})`));
    const list = node('ol', 'thread-list');
    for (const row of closed) threadRow(list, { ...row, about: row.t?.resolvedAt ? `Resolved · ${row.about}` : row.about });
    details.append(list);
    threadsPanel.append(details);
  };
  const drawRecordPanels = () => {
    drawRecord();
    drawThreads();
  };
  threads.onListChange = drawRecordPanels;

  // ---- start -------------------------------------------------------------------------------------
  log('opened', { workflow: 'spin' });
  el('workspace').style.visibility = 'visible';
  // On a large stage Threads starts open, so the user sees it is there.
  if (stage.clientWidth >= THREADS_OPEN_WIDTH) threadsButton.click();
  // The diff at open: the camera fits it once and then moves only when a turn moves it.
  page.resetView();
  if (data.diff?.regions) page.showDiff({ fit: true });
  let threadsArrived = false;
  void threads.ready.then(() => {
    threadsArrived = true;
  });
  await Promise.race([threads.ready, new Promise((resolve) => setTimeout(resolve, 4000))]);
  const last = await loadLastSession();
  if (last) {
    Object.assign(S, {
      sid: last.id,
      ended: Boolean(last.ended),
      startedAt: last.startedAt ?? null,
      // Pages before this one kept `{item, sentence, source}`.
      open: last.open?.item ?? last.open ?? null,
      raised: [...(last.raised ?? [])],
    });
  } else await newSession();
  await resume();
  // Threads that arrive after the wait can hold this session's turns: an unsaved first turn gives
  // way to them.
  if (!threadsArrived)
    void threads.ready.then(() => {
      if (turns().length && viewing?.startsWith('turn-') && !threads.docs.has(viewing)) void resume();
    });
  return {
    viewer,
    model: page.model,
    record: page.record,
    threads,
    state: S,
    turns,
    openItem,
    back,
    next,
    data,
    pointing: page.pointing,
    pointAt: page.pointAt,
    comments,
    get viewing() {
      return viewing;
    },
    /** The pool item whose turn is showing, saved or not. */
    get item() {
      return data.pool.find((x) => turnId(x.id) === viewing)?.id ?? null;
    },
    get windowElement() {
      return win?.note.element ?? null;
    },
    dispose() {
      stopPointing();
      closeComment(false);
      closeWindow();
      page.dispose();
    },
  };
}
