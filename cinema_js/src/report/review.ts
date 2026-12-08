// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Question sets and threads for a report published as a claude.ai Artifact. The page passes the
// namespaces `claude.use("db")`, `claude.use("comments")` and `claude.use("user")` give, or null
// where the view has none; the parts of them used are described here, so a test can pass its own.
import type { Instance, Node } from '../api/model.ts';
import type { Viewer } from '../api/viewer.ts';
import { look } from '../core/look.ts';
import { copyText } from '../render/references.ts';
import { applyUiTheme, hasReportTheme, installUiStyles } from '../ui/theme.ts';

/** What the review widgets need of a viewer: where it is, and its theme. */
export interface ReviewViewer {
  readonly element: HTMLElement;
  readonly theme: 'light' | 'dark';
  onTheme(listener: () => void): () => void;
}

/** A part a question can light faces on. */
export interface ReviewModel {
  readonly name: string;
  /** The ids it does not have. */
  missingFaces(ids: readonly string[]): string[];
  /** Fades it to `opacity` and lights `ids`. */
  present(opacity: number, ids: readonly string[]): void;
  /** Frames `ids` in the view. */
  frame(ids: readonly string[]): void;
}

/** The review widgets' view of a Cinema JS viewer: each shown part, by name, as a `ReviewModel`. */
export function cinemaReview(
  viewer: Viewer,
  element: HTMLElement,
): {
  viewer: ReviewViewer;
  model(part: string): ReviewModel | undefined;
  models(): ReviewModel[];
} {
  const lit = new Map<Instance, { style(o: Record<string, unknown> | null): unknown }>();
  const of = (instance: Instance): ReviewModel => ({
    name: instance.name,
    missingFaces: (ids) => ids.filter((id) => !instance.faceIds.includes(id)),
    present(opacity, ids) {
      lit.get(instance)?.style(null);
      lit.delete(instance);
      instance.style({ opacity });
      if (ids.length) {
        const faces = instance.faces([...ids]);
        faces.style({ color: '#3b6fd8', opacity: 1, side: 'double' });
        lit.set(instance, faces);
      }
    },
    frame(ids) {
      const centre = ids.map((id) => instance.centre(id)).filter((c) => c !== undefined);
      if (centre.length) viewer.camera.fit(instance);
    },
  });
  const descendants = (nodes: Array<Node | Instance>): Instance[] =>
    nodes.flatMap((node) =>
      typeof (node as Instance).faces === 'function'
        ? [node as Instance]
        : descendants(node.children),
    );
  const instances = () => viewer.models.flatMap((m) => descendants(m.children));
  return {
    viewer: {
      element,
      get theme() {
        return viewer.themeName();
      },
      onTheme: () => () => {},
    },
    model: (part) => {
      const instance = instances().find((i) => i.name === part);
      return instance && of(instance);
    },
    models: () => instances().map(of),
  };
}

export interface ReviewSnapshot<T> {
  docs: Array<{ id: string; exists: boolean; data(): T }>;
}
export interface ReviewDocument<T> {
  exists: boolean;
  data(): T;
}
export interface ReviewQuery<T> {
  orderBy(field: string): ReviewQuery<T>;
  onSnapshot(
    next: (snapshot: ReviewSnapshot<T>) => void,
    error?: (error: { code?: string }) => void,
  ): () => void;
}
export interface ReviewDb {
  collection<T = Record<string, unknown>>(path: string): ReviewQuery<T>;
  doc<T = Record<string, unknown>>(
    path: string,
  ): { get(): Promise<ReviewDocument<T>>; set(data: T): Promise<unknown> };
}
export interface ReviewComments {
  canSendToClaude(): Promise<string>;
  anchorFor(element: Element): Promise<unknown>;
  sendToClaude(
    target: { anchor: unknown; text: string } | { threadId: string; text: string },
  ): Promise<{ threadId: string }>;
  openComposer(target: { element: Element }): Promise<unknown>;
}
export interface ReviewUser {
  id(): Promise<string>;
  profiles(ids: string[]): Promise<Record<string, { name?: string }>>;
}
/** What the page's view of the artifact can do; each is null where it cannot. */
export interface ReviewHandles {
  db: ReviewDb | null;
  comments: ReviewComments | null;
  user: ReviewUser | null;
}

/** The handles of the artifact the page runs in, from `claude.use`, each null where it has none. */
export async function reviewHandles(): Promise<ReviewHandles> {
  const claude = (globalThis as { claude?: { use(name: string): Promise<unknown> } }).claude;
  const use = async <T>(name: string) => {
    try {
      return ((await claude?.use(name)) ?? null) as T | null;
    } catch {
      return null;
    }
  };
  const [db, comments, user] = await Promise.all([
    use<ReviewDb>('db'),
    use<ReviewComments>('comments'),
    use<ReviewUser>('user'),
  ]);
  return { db, comments, user };
}

/** One message of a thread, at `threads/<item id>/entries/<n>`. */
export interface ThreadEntry {
  n: number;
  by: string;
  at: string;
  text: string;
  faces?: string[];
}
/**
 * A question, at `questions/<id>`, as the agent writes it. `kind` is a short label shown above it
 * (`scope`, `process`, `intent`). `type` is how it is answered: `yesno` (the default), or `text` for
 * a question answered in a sentence, with a box in place of Yes and No.
 */
export interface Question {
  id: string;
  set: string;
  order: number;
  kind?: string;
  type?: 'yesno' | 'text';
  text: string;
  part: string;
  faces?: string[];
  face?: string;
}
/**
 * An answer, at `answers/<question id>`, as the page writes it: Yes or No as the viewer chose,
 * `text` with what they wrote for a question of type `text`, or `other` where they wrote in the
 * question's thread before answering, meaning the answer is there.
 */
export interface Answer {
  answer: 'yes' | 'no' | 'text' | 'other';
  text?: string;
  answeredAt: string;
  by: string;
  set: string;
}
/** What an answer says: its kind, and its text for a `text` answer. */
type Choice = Pick<Answer, 'answer' | 'text'>;

/** The text that says what happened to a send, for each way `sendToClaude` can fail. */
const SEND_FAILURES: Record<string, string> = {
  consent_required: 'Saved, not sent: allow this page to comment as you, then send again.',
  forbidden: 'Saved. Sending from this page is off for you; mention it in the chat.',
  claude_unavailable: 'Saved, not sent to Claude. You can leave a plain comment instead.',
  rate_limited: 'Saved, not sent: too many messages. Send again in a little while.',
};
/** The text for each answer of `canSendToClaude` but `available`. */
const SEND_NOT_OFFERED: Record<string, string> = {
  writers_only: 'Saved. Only editors can send to Claude; leave a comment instead.',
  no_session: 'Saved. No Claude session is watching this page; tell Claude in the chat.',
  off: 'Saved.',
};

/**
 * Sends `text` to Claude as a comment, into `threadId` where it is given and the thread still
 * exists, and otherwise as a new thread at `anchor`. Resolves the thread written to, or none, what
 * to tell the viewer and, when it was not sent, why: `canSendToClaude`'s answer or the send's error
 * code. `claude_unavailable` includes a send that came too long after the viewer's own gesture.
 */
export async function sendToClaude(
  comments: ReviewComments | null,
  anchor: Element,
  text: string,
  threadId?: string,
): Promise<{ threadId?: string; status: string; sent: boolean; code?: string }> {
  if (!comments)
    return { status: 'Saved. Comments are off for this view.', sent: false, code: 'off' };
  let can = 'off';
  try {
    can = await comments.canSendToClaude();
  } catch {
    /* treated as off */
  }
  if (can !== 'available')
    return { status: SEND_NOT_OFFERED[can] ?? SEND_NOT_OFFERED.off, sent: false, code: can };
  const fresh = async () =>
    comments.sendToClaude({ anchor: await comments.anchorFor(anchor), text });
  try {
    const sent = threadId
      ? await comments.sendToClaude({ threadId, text }).catch((error) => {
          if (error?.code === 'not_found') return fresh();
          throw error;
        })
      : await fresh();
    return { threadId: sent.threadId, status: 'Sent. The reply appears here.', sent: true };
  } catch (error) {
    const code = (error as { code?: string })?.code ?? '';
    return {
      status: SEND_FAILURES[code] ?? `Saved, not sent (${code || 'error'}). Try once more.`,
      sent: false,
      code,
    };
  }
}

/**
 * How the widgets reach the agent: where questions, answers and thread entries are kept, and how
 * the agent is told of a message. `artifactChannel` keeps them in a claude.ai artifact's database
 * and tells Claude with a comment; `localChannel` keeps them in the page and copies each message
 * for the reader to paste into a chat with any agent.
 */
export interface ReviewChannel {
  /** `copy` where the agent hears of a message only when the reader pastes it. */
  readonly delivery: 'send' | 'copy';
  /** Why nothing can be saved, where nothing can; undefined where it can. */
  readonly unavailable?: string;
  me(): Promise<string>;
  /** The names to show for user ids, where the channel knows them. */
  names(ids: string[]): Promise<Record<string, string>>;
  questions(next: (questions: Question[]) => void, error: (code: string) => void): () => void;
  answers(next: (answers: Map<string, Answer>) => void, error: (code: string) => void): () => void;
  /** Rejects with `{code}` where it cannot be saved. */
  saveAnswer(questionId: string, answer: Answer): Promise<void>;
  entries(
    itemId: string,
    next: (entries: ThreadEntry[]) => void,
    error: (code: string) => void,
  ): () => void;
  /** Rejects with `{code}` where it cannot be saved. */
  saveEntry(itemId: string, entry: ThreadEntry): Promise<void>;
  /** Tells the agent `text`, on the conversation kept under `key`; what to tell the reader. */
  notify(
    key: string,
    anchor: Element,
    text: string,
  ): Promise<{ status: string; sent: boolean; code?: string }>;
}

/** The channel of a claude.ai artifact, from `reviewHandles()`. */
export function artifactChannel(handles: ReviewHandles): ReviewChannel {
  const { db, comments, user } = handles;
  const code = (error: { code?: string }) => error.code ?? 'error';
  return {
    delivery: 'send',
    unavailable: db ? undefined : 'Sign in to the artifact to answer and keep threads.',
    me: async () => (await user?.id()) ?? '',
    names: async (ids) => {
      if (!user || !ids.length) return {};
      try {
        return Object.fromEntries(
          Object.entries(await user.profiles(ids)).map(([id, p]) => [id, p.name ?? '']),
        );
      } catch {
        return {};
      }
    },
    questions: (next, error) =>
      db
        ? db
            .collection<Omit<Question, 'id'>>('questions')
            .orderBy('order')
            .onSnapshot(
              (s) => next(s.docs.filter((d) => d.exists).map((d) => ({ ...d.data(), id: d.id }))),
              (e) => error(code(e)),
            )
        : () => undefined,
    answers: (next, error) =>
      db
        ? db.collection<Answer>('answers').onSnapshot(
            (s) => next(new Map(s.docs.filter((d) => d.exists).map((d) => [d.id, d.data()]))),
            (e) => error(code(e)),
          )
        : () => undefined,
    saveAnswer: async (id, answer) => {
      if (!db) throw { code: 'unavailable' };
      await db.doc<Answer>(`answers/${id}`).set(answer);
    },
    entries: (item, next, error) =>
      db
        ? db
            .collection<ThreadEntry>(`threads/${item}/entries`)
            .orderBy('n')
            .onSnapshot(
              (s) => next(s.docs.filter((d) => d.exists).map((d) => d.data())),
              (e) => error(code(e)),
            )
        : () => undefined,
    saveEntry: async (item, entry) => {
      if (!db) throw { code: 'unavailable' };
      await db
        .doc<ThreadEntry>(`threads/${item}/entries/${String(entry.n).padStart(3, '0')}`)
        .set(entry);
    },
    // Each conversation has one comment thread, kept at `threads/<key>`.
    notify: async (key, anchor, text) => {
      const head = db?.doc<{ commentThread?: string }>(`threads/${key}`);
      const known = await head
        ?.get()
        .then((d) => (d.exists ? d.data().commentThread : undefined))
        .catch(() => undefined);
      const result = await sendToClaude(comments, anchor, text.slice(0, 4000), known);
      if (result.threadId && result.threadId !== known)
        await head?.set({ commentThread: result.threadId }).catch(() => undefined);
      return result;
    },
  };
}

/**
 * A channel kept in the page, for a host with no database or comments: questions as the page gives
 * them, answers and messages kept for this reader in the browser where it can, and each message
 * copied for the reader to paste into the chat. `key` names what they are kept under, the page's
 * path where it is left out; give each version of the model its own, as its face ids are its own.
 */
export function localChannel(
  options: { questions?: readonly Question[]; key?: string } = {},
): ReviewChannel {
  const store = `golf-review:${options.key ?? location.pathname}`;
  const read = (): {
    answers?: Record<string, Answer>;
    threads?: Record<string, ThreadEntry[]>;
  } => {
    try {
      return JSON.parse(localStorage.getItem(store) ?? '{}');
    } catch {
      return {};
    }
  };
  const kept = read();
  const answers = new Map(Object.entries(kept.answers ?? {})),
    threads = new Map(Object.entries(kept.threads ?? {}));
  const write = () => {
    try {
      localStorage.setItem(
        store,
        JSON.stringify({
          answers: Object.fromEntries(answers),
          threads: Object.fromEntries(threads),
        }),
      );
    } catch {
      /* kept for this visit only */
    }
  };
  const answerSubs = new Set<(a: Map<string, Answer>) => void>(),
    entrySubs = new Map<string, Set<(e: ThreadEntry[]) => void>>();
  const later = (f: () => void) => queueMicrotask(f);
  return {
    delivery: 'copy',
    me: async () => 'me',
    names: async () => ({}),
    questions: (next) => {
      later(() => next([...(options.questions ?? [])].sort((a, b) => a.order - b.order)));
      return () => undefined;
    },
    answers: (next) => {
      answerSubs.add(next);
      later(() => next(new Map(answers)));
      return () => answerSubs.delete(next);
    },
    saveAnswer: async (id, answer) => {
      answers.set(id, answer);
      write();
      for (const f of answerSubs) f(new Map(answers));
    },
    entries: (item, next) => {
      const subs = entrySubs.get(item) ?? new Set();
      entrySubs.set(item, subs);
      subs.add(next);
      later(() => next([...(threads.get(item) ?? [])]));
      return () => subs.delete(next);
    },
    saveEntry: async (item, entry) => {
      threads.set(item, [...(threads.get(item) ?? []), entry]);
      write();
      for (const f of entrySubs.get(item) ?? []) f([...(threads.get(item) ?? [])]);
    },
    notify: async (_key, _anchor, text) =>
      (await copyText(text))
        ? { status: 'Copied. Paste it into the chat with the agent.', sent: false }
        : { status: `Copy this into the chat: ${text}`, sent: false },
  };
}

function isChannel(value: ReviewHandles | ReviewChannel): value is ReviewChannel {
  return 'delivery' in value;
}
function channelOf(value: ReviewHandles | ReviewChannel): ReviewChannel {
  return isChannel(value) ? value : artifactChannel(value);
}

// On the golf-examples sheet (its style guide): square, flat, ink rules and one hard shadow; Space
// Grotesk for words and IBM Plex Mono for ids, counts and uppercase microlabels; status in words.
const styles = /* css */ `
.golf-review {display:grid;gap:var(--golf-space-md, .75rem);font:var(--golf-text-sm, .8125rem)/1.5 var(--golf-font-display);color:var(--golf-text);font-synthesis:none}
.golf-review em,.golf-review i {font-style:normal;font-weight:600}
.golf-review-kind {font:500 var(--golf-text-micro, .594rem)/1.2 var(--golf-font-mono);letter-spacing:var(--golf-tracking-micro, .12em);text-transform:uppercase;color:var(--golf-text-muted)}
.golf-review-kind::before {content:"";display:inline-block;width:.6em;height:.6em;margin-right:.5em;background:var(--golf-signal);vertical-align:.05em}
.golf-review-text {font:600 var(--golf-text-base, .9375rem)/1.35 var(--golf-font-display);letter-spacing:var(--golf-tracking-tight, -.02em)}
.golf-review-row {display:flex;gap:var(--golf-space-sm, .5rem);align-items:center;flex-wrap:wrap}
.golf-thread-composer {display:flex;align-items:center;gap:var(--golf-space-xs, .375rem);padding:var(--golf-space-xs, .375rem);border:var(--golf-border-width, 1.5px) solid var(--golf-border-control);background:var(--golf-surface)}
.golf-thread-composer:focus-within {outline:2px solid var(--golf-primary);outline-offset:2px}
.golf-thread-composer textarea {flex:1;min-width:0;min-height:2rem;max-height:9em;box-sizing:border-box;padding:.375rem .25rem;border:0;outline:0;resize:none;overflow-y:auto;background:transparent;color:var(--golf-text);font:var(--golf-text-sm, .8125rem)/1.25rem var(--golf-font-display)}
.golf-thread-composer textarea::placeholder {color:var(--golf-text-muted)}
.golf-review-answer {width:100%;box-sizing:border-box;padding:.35rem .4rem;border:var(--golf-border-width, 1.5px) solid var(--golf-border-control);background:var(--golf-surface);color:var(--golf-text);font:var(--golf-text-sm, .8125rem)/1.5 var(--golf-font-display);resize:vertical}
.golf-review-answer:focus {outline:2px solid var(--golf-primary);outline-offset:2px}
.golf-thread-send {flex:none;display:grid;place-items:center;width:2rem;height:2rem;padding:0;border:var(--golf-border-width, 1.5px) solid var(--golf-primary);border-radius:0;background:var(--golf-primary);color:var(--golf-on-primary);box-shadow:var(--golf-shadow-sm);cursor:pointer}
.golf-thread-send:hover {background:var(--golf-primary-hover, var(--golf-primary))}
.golf-thread-send:disabled {opacity:.45;cursor:default;box-shadow:none}
.golf-thread-send svg {width:16px;height:16px;pointer-events:none}
.golf-thread-hint {font:500 var(--golf-text-micro, .594rem)/1.3 var(--golf-font-mono);letter-spacing:var(--golf-tracking-micro, .12em);text-transform:uppercase;color:var(--golf-text-muted)}
.golf-review .golf-ui-button {font:600 var(--golf-text-sm, .8125rem)/1.2 var(--golf-font-display);box-shadow:none}
.golf-review .golf-review-primary {background:var(--golf-primary);border-color:var(--golf-primary);color:var(--golf-on-primary);box-shadow:var(--golf-shadow-sm)}
.golf-review .golf-review-primary:hover {background:var(--golf-primary-hover, var(--golf-primary))}
.golf-review .golf-ui-button[aria-pressed="true"] {background:var(--golf-selection);border-color:var(--golf-primary);color:var(--golf-primary)}
.golf-review-count {font:var(--golf-text-xs, .75rem) var(--golf-font-mono);font-variant-numeric:tabular-nums;color:var(--golf-text-muted);margin-left:auto}
.golf-review-status {font:var(--golf-text-xs, .75rem)/1.4 var(--golf-font-mono);color:var(--golf-text-muted)}
.golf-review-error {color:var(--golf-flag)}
.golf-review-error::before {content:"Error · "}
.golf-question-header {display:flex;align-items:center;justify-content:space-between;gap:var(--golf-space-sm, .5rem)}
.golf-question-title {margin:0;font:600 var(--golf-text-lg, 1.0625rem)/1.2 var(--golf-font-display);letter-spacing:var(--golf-tracking-tight, -.02em)}
.golf-question-nav {display:inline-flex;align-items:stretch;border:var(--golf-border-width, 1.5px) solid var(--golf-border-control)}
.golf-question-nav .golf-ui-button {border:0;min-height:1.75rem;padding:0 .55rem;font-size:var(--golf-text-xs, .75rem)}
.golf-question-nav .golf-review-count {display:grid;place-items:center;margin:0;padding:0 .55rem;border-inline:var(--golf-border-hair, 1px) solid var(--golf-border-control);min-width:3.2em;text-align:center}
.golf-question-progress {display:grid;gap:var(--golf-space-xs, .375rem);padding-top:var(--golf-space-sm, .5rem);border-top:var(--golf-border-hair, 1px) solid var(--golf-border-row)}
.golf-review .golf-question-finish {width:100%;justify-content:center;min-height:2.25rem}
.golf-question {display:grid;gap:var(--golf-space-md, .75rem);padding-top:var(--golf-space-sm, .5rem);border-top:var(--golf-border-divider, 2px) solid var(--golf-ink)}
.golf-thread {display:grid;gap:var(--golf-space-sm, .5rem);border-top:var(--golf-border-hair, 1px) solid var(--golf-border-row);padding-top:var(--golf-space-sm, .5rem)}
.golf-thread-list {display:grid;gap:var(--golf-space-sm, .5rem)}
.golf-thread-entry {display:grid;gap:2px;max-width:88%;padding:.35rem .5rem;border:var(--golf-border-hair, 1px) solid var(--golf-border-panel);background:var(--golf-surface-raised)}
.golf-thread-entry[data-mine="true"] {justify-self:end}
.golf-thread-entry[data-claude="true"] {justify-self:start;background:var(--golf-surface);border-color:var(--golf-border-panel);border-left:var(--golf-border-selected, 3px) solid var(--golf-primary)}
.golf-thread-who {font:500 var(--golf-text-micro, .594rem)/1.3 var(--golf-font-mono);letter-spacing:var(--golf-tracking-micro, .12em);text-transform:uppercase;color:var(--golf-text-muted)}
.golf-thread-text {white-space:pre-wrap;overflow-wrap:anywhere}
`;
function styled(element: HTMLElement, className: string): void {
  element.className = `golf-viewer-ui golf-review ${className}`;
  // Once per document, however many cards and threads are made.
  if (document.getElementById('golf-review-styles')) return;
  const style = document.createElement('style');
  style.id = 'golf-review-styles';
  style.textContent = styles;
  document.head.append(style);
}
/** Gives `element` the viewer's theme, as the viewer's own controls have it, wherever it is put. */
function themed(element: HTMLElement, viewer: ReviewViewer): () => void {
  const apply = () => applyUiTheme(element, viewer.theme, hasReportTheme(viewer.element));
  apply();
  return viewer.onTheme(apply);
}
function button(text: string, onClick: () => void, primary = false): HTMLButtonElement {
  const b = document.createElement('button');
  b.type = 'button';
  b.className = primary ? 'golf-ui-button golf-review-primary' : 'golf-ui-button';
  b.textContent = text;
  b.addEventListener('click', onClick);
  return b;
}
function line(className: string, text = ''): HTMLDivElement {
  const d = document.createElement('div');
  d.className = className;
  d.textContent = text;
  return d;
}

/** Unsent messages, in the browser, by page and item; storage that is not there is skipped. */
const draft = {
  key: (item: string) => `golf-review:${globalThis.location?.pathname ?? ''}:${item}`,
  get(item: string): string {
    try {
      return localStorage.getItem(this.key(item)) ?? '';
    } catch {
      return '';
    }
  },
  set(item: string, text: string): void {
    try {
      if (text) localStorage.setItem(this.key(item), text);
      else localStorage.removeItem(this.key(item));
    } catch {}
  },
};

/** What a `Thread` is about, and where it shows. */
export type ThreadOptions = {
  anchor: Element;
  /** A line the agent's notice gives before the message, such as what the thread is about. */
  context?: string;
  faces?: readonly string[];
  placeholder?: string;
  /** The model `faces` are on, so the message names them as references (`plate v3 Face(1v1)`). */
  model?: ReviewModel;
  /** The viewer whose theme the thread takes; leave it out inside an element that has one. */
  viewer?: ReviewViewer;
};

/**
 * A conversation under one item of the page, kept at `threads/<item id>/entries`, with the comment
 * thread that notifies Claude kept at `threads/<item id>`. Each message is saved before it is sent,
 * so it is kept whether or not the send goes through; Claude replies by writing the next entry with
 * `by: "claude"`, which appears through the subscription.
 */
export class Thread extends EventTarget {
  readonly element = document.createElement('div');
  entries: ThreadEntry[] = [];
  private stop?: () => void;
  private list = document.createElement('div');
  private box = document.createElement('textarea');
  private sendButton = document.createElement('button');
  private me = '';
  private status = line('golf-review-status');
  private names: Record<string, string> = {};
  private unthemed?: () => void;
  /** Whether a message is being saved, so a second Enter or click does not save it twice. */
  private sending = false;
  private channel: ReviewChannel;

  readonly itemId: string;
  private options: ThreadOptions;

  constructor(handles: ReviewHandles | ReviewChannel, itemId: string, options: ThreadOptions) {
    super();
    this.itemId = itemId;
    this.options = options;
    if (!/^[^/]+$/.test(itemId)) throw new Error(`An item id is one path segment: ${itemId}`);
    this.channel = channelOf(handles);
    const channel = this.channel;
    const copying = channel.delivery === 'copy';
    styled(this.element, 'golf-thread');
    if (options.viewer) {
      installUiStyles(options.viewer.element);
      this.unthemed = themed(this.element, options.viewer);
    }
    this.list.className = 'golf-thread-list';
    // A chat box: Enter sends, Shift+Enter starts a new line, and the box grows with its text.
    this.box.placeholder =
      options.placeholder ??
      (copying ? 'Write about this, for the chat' : 'Message Claude about this');
    this.box.maxLength = 4000;
    this.box.rows = 1;
    this.box.setAttribute('aria-label', 'Message');
    this.box.addEventListener('keydown', (event) => {
      if (event.key === 'Enter' && !event.shiftKey && !event.isComposing && event.keyCode !== 229) {
        event.preventDefault();
        void this.send();
      }
    });
    this.box.addEventListener('input', () => {
      this.fit();
      this.syncButton();
      draft.set(itemId, this.box.value);
    });
    // A message typed and not sent comes back after the page is closed and opened again.
    this.box.value = draft.get(itemId);
    const verb = copying ? 'Copy for the chat' : 'Send to Claude';
    this.sendButton.type = 'button';
    this.sendButton.className = 'golf-thread-send';
    this.sendButton.setAttribute('aria-label', verb);
    this.sendButton.title = `${verb} (Enter)`;
    this.sendButton.innerHTML =
      '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="square" aria-hidden="true"><path d="M3 8h9M8 3.5 12.5 8 8 12.5"/></svg>';
    this.sendButton.addEventListener('click', () => void this.send());
    this.syncButton();
    const composer = document.createElement('div');
    composer.className = 'golf-thread-composer';
    composer.append(this.box, this.sendButton);
    this.element.append(
      this.list,
      composer,
      line(
        'golf-thread-hint',
        copying ? 'Enter copies · Shift+Enter new line' : 'Enter sends · Shift+Enter new line',
      ),
      this.status,
    );
    void channel
      .me()
      .then((id) => {
        this.me = id;
        this.draw();
      })
      .catch(() => undefined);
    this.draw();
    if (channel.unavailable) {
      this.status.textContent = channel.unavailable;
      return;
    }
    this.stop = channel.entries(
      itemId,
      async (entries) => {
        this.entries = entries;
        const unknown = [...new Set(entries.map((e) => e.by))].filter(
          (id) => id && id !== 'claude' && !(id in this.names),
        );
        if (unknown.length)
          Object.assign(this.names, await channel.names(unknown).catch(() => ({})));
        this.draw();
        this.dispatchEvent(new Event('change'));
      },
      (code) => {
        this.status.textContent = `The thread could not be read (${code}).`;
      },
    );
  }

  private draw(): void {
    this.list.replaceChildren();
    if (!this.entries.length) {
      this.list.append(line('golf-thread-who', 'No messages yet.'));
      return;
    }
    for (const entry of this.entries) {
      const d = document.createElement('div');
      d.className = 'golf-thread-entry';
      d.dataset.claude = String(entry.by === 'claude');
      d.dataset.mine = String(!!this.me && entry.by === this.me);
      const name =
        entry.by === 'claude'
          ? 'Claude'
          : entry.by === this.me && this.channel.delivery === 'copy'
            ? 'You'
            : this.names[entry.by] || 'Someone';
      d.append(
        line('golf-thread-who', `${name} · ${entry.at?.slice(0, 16).replace('T', ' ') ?? ''}`),
        line('golf-thread-text', entry.text),
      );
      this.list.append(d);
    }
  }

  /** The box as tall as its text, up to its most. */
  private fit(): void {
    this.box.style.height = 'auto';
    this.box.style.height = `${this.box.scrollHeight}px`;
  }

  private syncButton(): void {
    this.sendButton.disabled = !!this.channel.unavailable || this.sending || !this.box.value.trim();
    this.sendButton.title = !this.box.value.trim()
      ? 'Write a message first'
      : this.channel.delivery === 'copy'
        ? 'Copy for the chat (Enter)'
        : 'Send to Claude (Enter)';
  }

  /** The faces the thread is about, as references where its model is given. */
  private faceText(): string {
    const faces = this.options.faces ?? [];
    if (!faces.length) return '';
    const model = this.options.model;
    return `faces ${model ? `${model.name} ` : ''}${faces.join(', ')}\n`;
  }

  /** Saves the box's text as the next entry, dispatching `sent`, then tells the agent. */
  async send(): Promise<void> {
    const text = this.box.value.trim(),
      channel = this.channel;
    if (!text || this.sendButton.disabled || this.sending) return;
    const n = this.entries.reduce((most, e) => Math.max(most, e.n), 0) + 1;
    this.sending = true;
    this.syncButton();
    try {
      await channel.saveEntry(this.itemId, {
        n,
        by: await channel.me(),
        at: new Date().toISOString(),
        text,
        faces: [...(this.options.faces ?? [])],
      });
    } catch (error) {
      const code = (error as { code?: string })?.code;
      this.status.textContent =
        code === 'invalid_argument'
          ? 'You can read this thread but not write to it.'
          : `Not saved (${code ?? 'error'}).`;
      return;
    } finally {
      this.sending = false;
      this.syncButton();
    }
    // Saved, so the box is cleared whether or not the send goes through: the entry keeps the text.
    this.box.value = '';
    this.fit();
    this.syncButton();
    draft.set(this.itemId, '');
    this.dispatchEvent(new CustomEvent('sent', { detail: { n, text } }));
    const result = await channel.notify(
      this.itemId,
      this.options.anchor,
      `Thread: ${this.itemId} #${n}\n${this.options.context ? `${this.options.context}\n` : ''}${this.faceText()}${text}`,
    );
    this.status.textContent = result.status;
  }

  dispose(): void {
    this.stop?.();
    this.stop = undefined;
    this.unthemed?.();
    this.element.remove();
  }
}

/** The conversation `QuestionSet`'s "Answers ready" notices go on: one comment thread, kept at
 * `threads/answers-ready` in an artifact. */
const ANSWERS_THREAD = 'answers-ready';

export interface QuestionSetOptions {
  /** The model a question's `part` names. */
  model(part: string): ReviewModel | undefined;
  /** Every part, which a question that is not about it fades. */
  models(): ReviewModel[];
  /** Only the questions of this set; every set where it is left out. */
  set?: string;
  /** How faded the models a question is not about are. Default `look.faintOpacity` (0.3). */
  ghost?: number;
  /** The heading above the questions. Default "Questions". */
  title?: string;
  /**
   * What finishing the set does: `send` tells the agent through the channel, `copy` copies every
   * answer for the reader to paste into the chat. Default: `copy` on a channel that copies, `send`
   * otherwise. Where a send does not go through, the button copies from then on.
   */
  finish?: 'send' | 'copy';
  /** How opaque `model` is with no question shown, such as 0.2 for an earlier revision the page
   * fades; 1 where it is left out. The set returns each model to it. */
  resting?(model: ReviewModel): number;
}

/**
 * The questions the agent wrote, one at a time in `element`: each lights its faces, frames them and
 * fades the other models, and takes Yes or No, or a chat in its thread, which answers it `other`
 * until Yes or No is chosen. "Finish and send answers" sends one notice that hands the turn back;
 * on a channel that copies, "Finish and copy answers" copies every question with its faces, answer
 * and messages for the chat. A question whose faces the model does not have is shown as an error
 * rather than lighting nothing.
 */
export class QuestionSet extends EventTarget {
  readonly element = document.createElement('div');
  questions: Question[] = [];
  answers = new Map<string, Answer>();
  /** Answers this page has chosen and not yet seen in the snapshot, so a chat sent meanwhile does
   * not replace them with `other`, and a late `other` does not replace a Yes or No. */
  private chosen = new Map<string, Choice>();
  index = 0;
  private stops: Array<() => void> = [];
  private body = document.createElement('div');
  private counter = line('golf-review-count');
  private unthemed: () => void;
  private status = line('golf-review-status');
  private progress = line('golf-review-count');
  private finish: HTMLButtonElement;
  /** What `finish` does now: `send` until a send fails. */
  private finishing: 'send' | 'copy';
  /** Whether the next press of `finish` sends with questions unanswered. */
  private confirming = false;
  private thread?: Thread;
  private channel: ReviewChannel;
  /** The answer controls of the question shown, kept up to date as answers arrive. */
  private shown?: { id: string; choices: HTMLButtonElement[]; saved: HTMLElement };
  /** Counts the questions shown, so the framing of one shown before is not applied after it. */
  private showing = 0;

  readonly viewer: ReviewViewer;
  private options: QuestionSetOptions;

  constructor(
    viewer: ReviewViewer,
    handles: ReviewHandles | ReviewChannel,
    options: QuestionSetOptions,
  ) {
    super();
    this.viewer = viewer;
    this.options = options;
    this.channel = channelOf(handles);
    const channel = this.channel;
    const copying = channel.delivery === 'copy';
    styled(this.element, 'golf-question-set');
    installUiStyles(viewer.element);
    this.unthemed = themed(this.element, viewer);
    // The heading, with Previous, the count and Next as one group of buttons beside it.
    const header = document.createElement('div');
    header.className = 'golf-question-header';
    const heading = document.createElement('h3');
    heading.className = 'golf-question-title';
    heading.textContent = options.title ?? 'Questions';
    const group = document.createElement('div');
    group.className = 'golf-question-nav';
    group.setAttribute('role', 'group');
    group.setAttribute('aria-label', 'Questions');
    const previous = button('Previous', () => this.show(this.index - 1)),
      next = button('Next', () => this.show(this.index + 1));
    this.counter.setAttribute('aria-live', 'polite');
    group.append(previous, this.counter, next);
    header.append(heading, group);
    // Finishing the set is apart from the question shown: it sends or copies every answer.
    this.finishing = options.finish ?? (copying ? 'copy' : 'send');
    this.finish = button('', () => void this.sendAnswers());
    this.finish.classList.add('golf-question-finish');
    this.label();
    this.finish.disabled = !!channel.unavailable;
    const progress = document.createElement('div');
    progress.className = 'golf-question-progress';
    progress.append(this.finish, this.progress, this.status);
    this.element.append(header, this.body, progress);
    if (channel.unavailable) {
      this.body.textContent = channel.unavailable;
      return;
    }
    const timer = setTimeout(() => {
      if (!this.questions.length) this.body.textContent = 'No questions yet.';
    }, 10_000);
    this.stops.push(
      channel.questions(
        (questions) => {
          clearTimeout(timer);
          const shown = this.shown && JSON.stringify(this.current);
          this.questions = questions.filter(
            (q) => options.set === undefined || q.set === options.set,
          );
          const index = Math.min(this.index, Math.max(0, this.questions.length - 1));
          // The question shown is drawn again only where it changed, so a draft in it is kept.
          if (!this.questions.length) this.empty();
          else if (shown && JSON.stringify(this.questions[index]) === shown)
            this.counter.textContent = `${index + 1} / ${this.questions.length}`;
          else this.show(index);
          this.count();
        },
        (code) => {
          clearTimeout(timer);
          this.body.textContent = `The questions could not be read (${code}).`;
        },
      ),
    );
    this.stops.push(
      channel.answers(
        (answers) => {
          this.answers = answers;
          for (const [id, value] of this.chosen) {
            const saved = this.answers.get(id);
            if (saved?.answer === value.answer && saved.text === value.text) this.chosen.delete(id);
          }
          if (this.shown)
            this.mark(this.shown.choices, this.shown.saved, this.choiceOf(this.shown.id));
          this.count();
          this.dispatchEvent(new Event('change'));
        },
        (code) => {
          this.status.textContent = `The answers could not be read (${code}).`;
        },
      ),
    );
  }

  get current(): Question | undefined {
    return this.questions[this.index];
  }

  /** The answer of question `id`: the one this page chose where the snapshot has not caught up. */
  private choiceOf(id: string): Choice | undefined {
    return this.chosen.get(id) ?? this.answers.get(id);
  }
  private answerOf(id: string): Answer['answer'] | undefined {
    return this.choiceOf(id)?.answer;
  }

  /** No questions: an empty state, with nothing lit. */
  private empty(): void {
    ++this.showing;
    this.thread?.dispose();
    this.thread = undefined;
    this.shown = undefined;
    this.counter.textContent = '0 / 0';
    this.body.textContent = 'No questions yet.';
  }

  /** Shows question `index`, lighting and framing its faces. */
  show(index: number): void {
    if (index < 0 || index >= this.questions.length) {
      if (!this.questions.length) this.empty();
      return;
    }
    this.index = index;
    const question = this.questions[index];
    this.counter.textContent = `${index + 1} / ${this.questions.length}`;
    this.thread?.dispose();
    const card = document.createElement('div');
    card.className = 'golf-review golf-question';
    if (question.kind) card.append(line('golf-review-kind', question.kind));
    card.append(line('golf-review-text', question.text));
    const ids = question.faces ?? (question.face ? [question.face] : []);
    const model = this.options.model(question.part);
    const missing = model ? model.missingFaces(ids) : ids;
    const showing = ++this.showing;
    if (!model || missing.length) {
      // Nothing stays lit from the question before.
      this.reset();
      card.append(
        line(
          'golf-review-status golf-review-error',
          model ? `The model has no face ${missing.join(', ')}` : `No model ${question.part}`,
        ),
      );
    } else {
      for (const other of this.options.models()) {
        if (other.name !== model.name)
          other.present(
            Math.min(this.restingOf(other), this.options.ghost ?? look.faintOpacity),
            [],
          );
      }
      model.present(ids.length ? (this.options.ghost ?? look.faintOpacity) : 1, ids);
      if (ids.length && showing === this.showing) model.frame(ids);
    }
    const saved = line('golf-review-status');
    const row = document.createElement('div');
    row.className = 'golf-review-row';
    let choices: HTMLButtonElement[] = [];
    if (question.type === 'text') {
      // Answered in a sentence: a box, saved with its button or Enter.
      const box = document.createElement('textarea');
      box.className = 'golf-review-answer';
      box.rows = 2;
      box.maxLength = 2000;
      box.placeholder = 'Your answer';
      box.setAttribute('aria-label', 'Answer');
      box.value = this.choiceOf(question.id)?.text ?? '';
      const save = () => {
        const text = box.value.trim();
        if (text) void this.answer(question, 'text', saved, choices, text);
      };
      box.addEventListener('keydown', (event) => {
        if (
          event.key === 'Enter' &&
          !event.shiftKey &&
          !event.isComposing &&
          event.keyCode !== 229
        ) {
          event.preventDefault();
          save();
        }
      });
      card.append(box);
      row.append(button('Save answer', save), saved);
    } else {
      choices = (['yes', 'no'] as const).map((value) =>
        button(
          value === 'yes' ? 'Yes' : 'No',
          () => void this.answer(question, value, saved, choices),
        ),
      );
      row.append(...choices, saved);
    }
    this.mark(choices, saved, this.choiceOf(question.id));
    this.shown = { id: question.id, choices, saved };
    card.append(row);
    this.thread = new Thread(this.channel, question.id, {
      anchor: card,
      faces: ids,
      model,
      placeholder:
        this.channel.delivery === 'copy' ? 'Or write more, for the chat' : 'Or tell Claude more',
    });
    // A message on a question not yet answered answers it `other`, the chat; Yes or No stays.
    this.thread.addEventListener('sent', () => {
      if (!this.answerOf(question.id)) void this.answer(question, 'other', saved, choices);
    });
    card.append(this.thread.element);
    this.body.replaceChildren(card);
    this.dispatchEvent(new Event('show'));
  }

  private async answer(
    question: Question,
    value: Answer['answer'],
    saved: HTMLElement,
    choices: HTMLButtonElement[],
    text?: string,
  ): Promise<void> {
    const channel = this.channel;
    if (channel.unavailable) return;
    // Chosen at once, before any wait, so a chat sent meanwhile sees it; an answer chosen while an
    // `other` is being written wins, as the `other` checks again before its write.
    const choice: Choice = text === undefined ? { answer: value } : { answer: value, text };
    this.chosen.set(question.id, choice);
    this.mark(choices, saved, choice);
    const body: Answer = {
      ...choice,
      answeredAt: new Date().toISOString(),
      by: await channel.me(),
      set: question.set,
    };
    if (this.chosen.get(question.id) !== choice) return;
    try {
      // Kept as chosen until the answers snapshot shows it, which clears it.
      await channel.saveAnswer(question.id, body);
    } catch (error) {
      if (this.chosen.get(question.id) === choice) this.chosen.delete(question.id);
      this.mark(choices, saved, this.choiceOf(question.id));
      const code = (error as { code?: string })?.code;
      saved.textContent =
        code === 'invalid_argument'
          ? 'You can read these questions but not answer them.'
          : `Not saved (${code ?? 'error'}).`;
    }
  }

  /** Toggles: the saved answer is pressed, and the words beside them say which. */
  private mark(choices: HTMLButtonElement[], saved: HTMLElement, choice?: Choice): void {
    const answer = choice?.answer;
    for (const [i, b] of choices.entries()) {
      b.setAttribute('aria-pressed', String(answer === (i === 0 ? 'yes' : 'no')));
    }
    const said: Record<string, string> = {
      yes: 'Answered Yes',
      no: 'Answered No',
      text: 'Answer saved',
      other: 'Other: in the chat below',
    };
    saved.textContent = answer ? (said[answer] ?? `Answered ${answer}`) : 'Not answered';
  }

  /** How many questions are answered; finishing is the primary action once all are. */
  private count(): void {
    const answered = this.questions.filter((q) => this.answerOf(q.id)).length;
    this.progress.textContent = `${answered} of ${this.questions.length} answered`;
    this.finish.classList.toggle(
      'golf-review-primary',
      this.questions.length > 0 && answered === this.questions.length,
    );
    this.confirming = false;
  }

  /** The entries kept for `itemId`, as the channel first gives them; none after three seconds. */
  private async entriesOf(itemId: string): Promise<ThreadEntry[]> {
    let stop = () => undefined as unknown;
    const entries = await new Promise<ThreadEntry[]>((resolve) => {
      const timer = setTimeout(() => resolve([]), 3000);
      const done = (e: ThreadEntry[]) => {
        clearTimeout(timer);
        resolve(e);
      };
      stop = this.channel.entries(itemId, done, () => done([]));
    });
    stop();
    return entries;
  }

  /**
   * Every question as text for a chat: its text, faces as references, answer and what readers wrote
   * in its thread, read from the channel so it includes what was written before this page loaded.
   */
  async answersText(): Promise<string> {
    const written = await Promise.all(this.questions.map((q) => this.entriesOf(q.id)));
    const sets = [...new Set(this.questions.map((q) => q.set))];
    const said: Record<string, string> = {
      yes: 'yes',
      no: 'no',
      other: 'other (see what they wrote)',
    };
    const lines = [`Answers to question set "${sets.join('", "')}":`];
    this.questions.forEach((q, i) => {
      const a = this.choiceOf(q.id),
        model = this.options.model(q.part);
      const ids = q.faces ?? (q.face ? [q.face] : []);
      lines.push(`${i + 1}. ${q.text}`);
      if (ids.length) lines.push(`   faces: ${model ? `${model.name} ` : ''}${ids.join(', ')}`);
      lines.push(
        `   answer: ${!a ? 'not answered' : a.answer === 'text' ? JSON.stringify(a.text ?? '') : (said[a.answer] ?? String(a.answer))}`,
      );
      for (const entry of written[i])
        if (entry.by !== 'claude') lines.push(`   wrote: ${JSON.stringify(entry.text)}`);
    });
    return lines.join('\n');
  }

  /** Copies `answersText()`, saying so; where the page may not copy, shows it to select instead. */
  async copyAnswers(): Promise<boolean> {
    const text = await this.answersText(),
      copied = await copyText(text);
    this.status.textContent = copied
      ? 'Copied. Paste it into the chat with the agent.'
      : `Copy this into the chat: ${text}`;
    return copied;
  }

  private label(): void {
    this.finish.textContent =
      this.finishing === 'copy' ? 'Finish and copy answers' : 'Finish and send answers';
  }

  /** Tells the agent the answers are ready, with a line for each, or copies every answer (see
   * `QuestionSetOptions.finish`); with questions not answered, only on a second press. */
  async sendAnswers(): Promise<void> {
    const unanswered = this.questions.filter((q) => !this.answerOf(q.id)).length;
    const verb = this.finishing;
    if (unanswered && !this.confirming) {
      this.confirming = true;
      this.status.textContent = `${unanswered} not answered. Press again to ${verb} anyway.`;
      return;
    }
    this.confirming = false;
    if (this.finishing === 'copy') {
      await this.copyAnswers();
      return;
    }
    const sets = [...new Set(this.questions.map((q) => q.set))];
    const said: Record<string, string> = { yes: 'yes', no: 'no', other: 'other (see the chat)' };
    const summary = this.questions
      .map((q, i) => {
        const a = this.choiceOf(q.id);
        return `${i + 1}. ${!a ? 'not answered' : a.answer === 'text' ? JSON.stringify((a.text ?? '').slice(0, 200)) : (said[a.answer] ?? String(a.answer))}`;
      })
      .join('\n');
    const text = `Answers ready: question set "${sets.join('", "')}". Read them from the "answers" collection.\n${summary}`;
    const result = await this.channel.notify(ANSWERS_THREAD, this.element, text);
    this.status.textContent = result.status;
    // Not sent: copying reaches the agent on any host, so the button does that from here.
    if (!result.sent) {
      this.finishing = 'copy';
      this.label();
      this.status.textContent += ' Copy the answers into the chat instead.';
    }
  }

  private restingOf(model: ReviewModel): number {
    return this.options.resting?.(model) ?? 1;
  }

  /** Lights no face, and returns each model to its resting opacity. */
  private reset(): void {
    for (const model of this.options.models()) model.present(this.restingOf(model), []);
  }

  dispose(): void {
    ++this.showing;
    this.reset();
    this.thread?.dispose();
    for (const stop of this.stops) stop();
    this.stops = [];
    this.unthemed();
    this.element.remove();
  }
}
