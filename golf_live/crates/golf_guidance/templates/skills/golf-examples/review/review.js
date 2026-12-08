// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { checkedProposal, fieldLabel, openPage, submitOnEnter } from './page.js';
import { Thread } from './cinema.js';

const PLACEHOLDER = 'Answer, or clarify the intent';
const NEEDS_TEXT = 'Write an answer first';

/**
 * The structured review, for the read inferred from the request (`brief`): the reader answers
 * the opening questions in order, then reads the verdict and opens each finding, answering its settling question. Answers and each
 * item's messages go to the artifact's database, where the reviewing agent reads them and replies.
 */
export async function createReview(root, data) {
  if ([...data.questions, ...data.findings].some((item) => item.choices && item.input === 'text'))
    throw new Error('An item with choices cannot also require a text answer');
  const page = await openPage(root, data, {
    workflow: 'review',
    sections: `<section id="finding-nav" class="panel" hidden></section>
    <section id="item-panel" class="panel"><div id="turn"></div></section>
    <section id="chat" class="panel" hidden><p class="eyebrow" id="chat-title"></p></section>
    <section id="findings-panel" class="panel"><div id="findings"></div></section>
    <section id="history" class="panel" hidden><details><summary class="eyebrow">Session history <span id="history-count"></span></summary><ol></ol></details>
    <div class="row"><button id="done">Done</button></div></section>`,
  });
  const { el, status, button, text, hint, log, record, channel, threads } = page;
  const answers = new Map();
  let stopAnswers = () => {};
  if (!channel.unavailable)
    await new Promise((resolve) => {
      stopAnswers = channel.answers(
        (next) => {
          answers.clear();
          for (const entry of next) answers.set(...entry);
          resolve();
        },
        (error) => {
          status(`Cannot read answers: ${error}`, true);
          resolve();
        },
      );
    });
  const intro =
    channel.unavailable ??
    (channel.delivery === 'send'
      ? 'Answers and messages are saved here. Your reviewing agent replies in the threads.'
      : page.onArtifact
        ? 'Answers and messages are saved here. Copy messages back to your agent.'
        : 'Answers stay in this browser. Copy messages back to your agent.');
  status(intro);
  for (const item of [...data.questions, ...data.findings]) {
    page.selection(item.part, item.faces ?? []);
    if (item.anchor) page.selection(item.part, [item.anchor]);
  }
  // The user's aim, inferred from the request before the page was made.
  const read = data.brief?.read ?? 'Both';
  let     current = null,
    thread = null,
    // Each presentation has a number; work for an earlier one that finishes late is dropped.
    shown = 0;
  const reset = () => {
    page.resetView();
    thread?.dispose();
    thread = null;
    el('chat').hidden = true;
    current = null;
  };
  const eligible = (item) => !item.reads || read === 'Both' || item.reads.includes(read);
  const pool = () => [...data.questions, ...data.findings.filter(eligible)];
  // A finding states something and asks `settle`; a question asks `text`.
  const isFinding = (item) => Boolean(item.tier);
  const context = (item) =>
    `Review "${data.title}" (${data.id}), model ${data.fingerprint}. Part: ${item.part}. ${isFinding(item) ? `Finding: ${item.text}. ` : ''}Question: ${item.settle ?? item.text}. Evidence and answers: reviews/${data.id}, answers/${item.id}.`;
  const describe = (item, saved) =>
    saved.answer === 'text' || (item.choices && saved.text)
      ? saved.text
      : saved.answer === 'no' && isFinding(item)
        ? 'Disagrees with the finding'
        : { yes: 'Yes', no: 'No' }[saved.answer];
  const message = (item, question, reply, changed) =>
    [
      `Answer on the review page "${data.title}" (review ${data.id}, model ${data.fingerprint}), item ${item.id}${item.kind ? ` (${item.kind})` : ''}${changed ? ', changed' : ''}.`,
      ...(isFinding(item) ? [`Finding: ${item.text}`] : []),
      `Q: ${question}`,
      `A: ${reply}`,
    ].join('\n');
  // Every item opened, in order, so the reader can go back; kept across reloads by the record.
  const byId = new Map([...data.questions, ...data.findings].map((item) => [item.id, item]));
  const history = [];
  for (const event of record)
    if (event.type === 'view' && byId.has(event.item) && !history.includes(event.item))
      history.push(event.item);
  const renderHistory = () => {
    const list = el('history').querySelector('ol');
    list.replaceChildren();
    el('history').hidden = !history.length;
    el('history-count').textContent = `(${history.length})`;
    for (const id of history) {
      const item = byId.get(id);
      if (!item) continue;
      const li = document.createElement('li');
      const name = (isFinding(item) ? item.kind : item.text) ?? item.text;
      const b = button(li, name.length > 60 ? `${name.slice(0, 57)}…` : name, () => present(item));
      b.className = 'link';
      if (current?.id === id) b.setAttribute('aria-current', 'step');
      const saved = answers.get(id);
      if (saved) text(li, describe(item, saved), 'span').className = 'note';
      list.append(li);
    }
  };
  /** Records the item's thread in the thread list the first time someone writes in it. */
  const listItemThread = (item) => {
    if (threads.docs.has(item.id)) return;
    void threads
      .save(item.id, {
        kind: 'item',
        item: item.id,
        title: item.kind ?? item.text.slice(0, 60),
        titleBy: 'page',
        anchor: { part: item.part, face: item.anchor ?? item.faces?.[0] ?? null },
        faces: (item.faces ?? []).map((face) => ({ part: item.part, face })),
      })
      .catch(() => undefined);
  };
  const proposal = (item, container, report) => {
    // Each request replaces what the last one showed.
    const out = document.createElement('div');
    button(
      container,
      'Request proposal',
      async () => {
        log('proposal-request', { item: item.id });
        if (page.handles.db)
          await page.handles.db.doc(`requests/${item.id}`).set({
            kind: 'proposal',
            item: item.id,
            text: item.text,
            by: await channel.me(),
            at: new Date().toISOString(),
          });
        const delivery = await channel.notify(
          `proposal-${item.id}`,
          container,
          `Please propose a checked change for: ${item.text}`,
        );
        report(delivery.status);
        out.replaceChildren();
        const p = (data.proposals ?? []).find((candidate) => candidate.finding === item.id);
        if (!p) {
          text(out, 'Request recorded. Ask your agent to build and check a proposal.').className =
            'note';
          return;
        }
        text(out, p.talk);
        button(
          out,
          'Draw it',
          async () => {
            const c = p.checks;
            if (!checkedProposal(p)) {
              log('proposal-failed', { proposal: p.id, checks: c });
              throw new Error('This proposal has not passed the required checks');
            }
            page.resetView();
            page.paint(p.part, p.faces ?? [], { visible: true, color: '#c37929', opacity: 1 });
            page.viewer.camera.fit(page.part(p.part));
            text(out, `${p.title}. ${c.evidence} Shown here only; your CAD is unchanged.`);
            log('proposal-shown', { proposal: p.id, run: p.run, checks: c });
          },
          report,
        );
      },
      report,
    );
    container.append(out);
  };
  /** The card's top: the label, the finding's statement and basis, and the question. */
  const cardFor = (item) => {
    const box = document.createElement('div');
    box.className = 'card';
    box.id = `item-${item.id}`; // a stable anchor for the item's comments
    text(
      box,
      [item.tier, item.kind ?? (isFinding(item) ? null : 'question')].filter(Boolean).join(' · '),
    ).className = 'eyebrow';
    if (isFinding(item)) {
      text(box, item.text).className = 'statement';
      if (item.who) text(box, [item.who, item.reference].filter(Boolean).join(' · ')).className = 'note';
    }
    const question = isFinding(item) ? item.settle : item.text;
    if (question) text(box, question).className = 'question';
    if (item.visual?.kind === 'diff' && data.diff) {
      const details = document.createElement('details');
      text(details, 'Diff details', 'summary');
      for (const line of page.diffSummary()) text(details, line);
      if (data.diff.fallback) text(details, `Why the mesh method: ${data.diff.fallback}`).className = 'note';
      text(details, data.diff.summary, 'pre');
      box.append(details);
    }
    const line = document.createElement('p');
    line.className = 'note card-status';
    line.hidden = true;
    const report = (value, error = false) => {
      line.hidden = false;
      line.textContent = value;
      line.classList.toggle('error', error);
    };
    return { box, question, line, report };
  };
  let savedOpening = false;
  // Answers are saved; a question advances, a finding stays open beside its thread.
  const reviewCard = (item) => {
    const { box, question, line, report } = cardFor(item);
    const finding = isFinding(item);
    const choices = item.choices?.map((choice) => typeof choice === 'string' ? { label: choice } : choice);
    const typed = !choices && (finding || item.input === 'text');
    const disabled = Boolean(channel.unavailable);
    const savedLine = document.createElement('p');
    savedLine.className = 'note';
    const response = document.createElement('p');
    response.className = 'response';
    const choiceButtons = [];
    const actions = document.createElement('div');
    actions.className = 'row';
    const answer = document.createElement('textarea');
    answer.setAttribute('aria-label', 'Your answer');
    answer.placeholder = PLACEHOLDER;
    answer.value = answers.get(item.id)?.text ?? '';
    const answerHint = document.createElement('p');
    answerHint.className = 'hint';
    answerHint.textContent = 'Enter saves · Shift+Enter new line';
    let saveText;
    const sync = () => {
      if (disabled || !saveText) return;
      saveText.disabled = !answer.value.trim();
      saveText.title = saveText.disabled ? NEEDS_TEXT : '';
    };
    answer.addEventListener('input', sync);
    let open = typed;
    const show = () => {
      const saved = answers.get(item.id);
      savedLine.hidden = !saved;
      if (saved) savedLine.textContent = `Saved answer: ${describe(item, saved)}`;
      for (const [b, choice, label] of choiceButtons)
        b.setAttribute('aria-pressed', String(saved?.answer === choice && (!label || saved.text === label)));
      response.hidden = !(saved?.answer === 'no' && item.still);
      response.textContent = item.still ?? '';
      answer.hidden = !(open || saved?.answer === 'text');
      saveText.hidden = answer.hidden;
      answerHint.hidden = answer.hidden;
    };
    let saving = false;
    const save = async (choice, label) => {
      if (saving) return;
      const written = label ?? answer.value.trim();
      const before = answers.get(item.id);
      if (before?.answer === choice && (before.text ?? '') === written) {
        report('That answer is already saved.');
        return;
      }
      saving = true;
      // Whether the opening set was complete before this answer: only later changes notify alone.
      const wasComplete = openingComplete();
      try {
        const value = {
          answer: choice,
          text: written,
          answeredAt: new Date().toISOString(),
          by: await channel.me(),
          set: data.id,
        };
        await channel.saveAnswer(item.id, value);
        answers.set(item.id, value);
        log('answer', { item: item.id, ...value });
        show();
        renderHistory();
        if (!finding && !wasComplete) savedOpening = true;
        if ((finding || wasComplete) && channel.delivery === 'send') {
          const delivery = await channel.notify(
            `answer-${item.id}`,
            box,
            message(item, question, describe(item, value), Boolean(before)),
          );
          report(delivery.status);
        }
        if (!finding) await advanceQuestions();
      } finally {
        saving = false;
      }
    };
    submitOnEnter(answer, () => {
      if (!saveText.disabled) saveText.click();
    });
    if (choices) {
      for (const { label, means } of choices) {
        const choice = means ?? 'other';
        const b = button(actions, label, () => save(choice, label), report);
        b.disabled = disabled;
        choiceButtons.push([b, choice, label]);
      }
    } else if (!typed) {
      for (const [name, choice] of [
        ['Yes', 'yes'],
        ['No', 'no'],
      ]) {
        const b = button(actions, name, () => save(choice), report);
        b.disabled = disabled;
        choiceButtons.push([b, choice]);
      }
      const other = button(actions, 'Something else', () => {
        open = true;
        show();
        answer.focus();
      });
      other.disabled = disabled;
      choiceButtons.push([other, 'text']);
    }
    saveText = button(actions, 'Save answer', () => save('text'), report);
    saveText.classList.add('primary');
    // Only an item with an authored pushback reply offers "Disagree"; otherwise the reader writes.
    if (finding && item.still) {
      const disagree = button(actions, 'Disagree with the finding', () => save('no'), report);
      disagree.disabled = disabled;
      choiceButtons.push([disagree, 'no']);
    }
    box.append(answer, answerHint, actions, line, response, savedLine);
    if (finding) {
      const moves = document.createElement('div');
      moves.className = 'row';
      proposal(item, moves, report);
      box.append(moves);
      findingHeader(item.id);
    }
    show();
    sync();
    if (disabled) saveText.disabled = true;
    // The conversation about this item has its own panel, apart from the answer.
    el('chat-title').textContent = `Messages about ${item.kind ?? 'this item'}`;
    thread = new Thread(channel, item.id, {
      anchor: el('chat'),
      faces: item.faces,
      model: page.review.model(item.part),
      viewer: page.review.viewer,
      context: context(item),
    });
    thread.addEventListener('sent', (event) => {
      listItemThread(item);
      log('thread-message', { thread: item.id, ...event.detail });
    });
    el('chat').append(thread.element);
    el('chat').hidden = false;
    el('turn').append(box);
    threads.opened = item.id;
    return box;
  };
  // The reader's and the agent's own threads sit in the findings list after the findings.
  const ownThreads = () =>
    threads.ordered().filter((t) => t.kind === 'reader' || t.kind === 'agent');
  /** The findings list in order: the findings for the read, then the open threads. */
  const listed = () => [
    ...data.findings.filter(eligible).map((item) => ({ id: item.id, open: () => present(item) })),
    ...ownThreads()
      .filter((t) => !threads.isResolved(t))
      .map((t) => ({ id: t.id, open: () => presentThread(t.id) })),
  ];
  /** Previous / n of N / Next over the findings list, opening the entry at each step. */
  const stepper = (id) => {
    const order = listed();
    const at = order.findIndex((entry) => entry.id === id);
    const steps = document.createElement('span');
    steps.className = 'pin-nav';
    const prev = button(steps, 'Previous', () => order[at - 1].open());
    prev.disabled = at <= 0;
    text(steps, at < 0 ? 'Resolved' : `${at + 1} / ${order.length}`, 'span').className = 'pin-count';
    const next = button(steps, 'Next', () => order[at + 1].open());
    next.disabled = at < 0 || at >= order.length - 1;
    return steps;
  };
  /** The header for an open finding or thread: its place in the list, and the way back. */
  const findingHeader = (id, label = 'Finding') => {
    const panel = el('finding-nav');
    panel.replaceChildren();
    const top = document.createElement('div');
    top.className = 'nav-row';
    text(top, label, 'span').className = 'eyebrow';
    top.append(stepper(id));
    panel.append(top);
    button(panel, 'Back to findings list', async () => showFindings()).className = 'back';
    panel.hidden = false;
    el('findings-panel').hidden = true;
  };
  /**
   * A thread of the reader's or the agent's, opened like a finding: its title (which the reader
   * can change), its faces lit on the model, Resolve, and its messages in the message panel.
   */
  const presentThread = async (id) => {
    const t = threads.docs.get(id);
    if (!t) return;
    shown += 1;
    reset();
    listing = false;
    status(intro);
    el('turn').replaceChildren();
    current = { id, thread: true };
    const box = document.createElement('div');
    box.className = 'card';
    box.id = `thread-${id}`;
    text(box, t.kind === 'agent' ? 'Raised by Claude' : 'Raised by you', 'p').className = 'eyebrow';
    const title = Object.assign(document.createElement('input'), {
      className: 'title-edit',
      value: threads.titleOf(t),
    });
    title.setAttribute('aria-label', 'Thread title');
    submitOnEnter(title, () => title.blur());
    title.addEventListener('change', async () => {
      const value = title.value.trim();
      if (!value || value === threads.titleOf(threads.docs.get(id) ?? t)) return;
      try {
        await threads.save(id, { title: value, titleBy: threads.me || 'reader' });
      } catch (error) {
        status(`Cannot rename the thread: ${error.message ?? error}`, true);
        return;
      }
      el('chat-title').textContent = `Messages about ${value}`;
      log('thread-renamed', { thread: id, title: value });
    });
    const where = text(box, threads.where(t));
    where.className = 'note';
    const actions = document.createElement('div');
    actions.className = 'row';
    const addFace = button(actions, 'Add face', async () => {
      const picked = await threads.pickFace(addFace);
      if (!picked) return;
      await threads.save(id, { faces: [...threads.facePairs(threads.docs.get(id) ?? t), picked] });
      await presentThread(id);
    });
    const resolve = button(actions, 'Resolve', async () => {
      const done = !threads.isResolved(threads.docs.get(id) ?? t);
      await threads.save(id, {
        resolvedAt: done ? new Date().toISOString() : null,
        resolvedBy: done ? threads.me || 'reader' : null,
      });
      log(done ? 'thread-resolved' : 'thread-reopened', { thread: id });
      sync();
      findingHeader(id, t.kind === 'agent' ? 'Claude’s thread' : 'Your thread');
    });
    box.append(title, where, actions);
    el('turn').append(box);
    findingHeader(id, t.kind === 'agent' ? 'Claude’s thread' : 'Your thread');
    el('chat-title').textContent = `Messages about ${threads.titleOf(t)}`;
    const anchor = t.anchor;
    thread = new Thread(channel, id, {
      anchor: el('chat'),
      faces: threads
        .facePairs(t)
        .filter((f) => f.part === anchor.part)
        .map((f) => f.face),
      model: page.review.model(anchor.part),
      viewer: page.review.viewer,
      context: `Review "${data.title}" (${data.id}), model ${data.fingerprint}. Thread "${threads.titleOf(t)}" on ${threads.where(t)}. Context: reviews/${data.id}, threads/${id}.`,
    });
    const sync = () => {
      const now = threads.docs.get(id) ?? t;
      resolve.textContent = threads.isResolved(now) ? 'Reopen' : 'Resolve';
      addFace.hidden = (thread?.entries.length ?? 0) > 0;
    };
    thread.addEventListener('change', sync);
    thread.addEventListener('sent', (event) => {
      log('thread-message', { thread: id, ...event.detail });
      if ((threads.docs.get(id) ?? t).resolvedAt) void threads.save(id, { resolvedAt: null });
    });
    sync();
    el('chat').append(thread.element);
    el('chat').hidden = false;
    for (const f of threads.facePairs(t)) {
      page.part(f.part).style({ visible: true });
      page.paint(f.part, [f.face], { color: '#287da8', opacity: 1, visible: true });
    }
    page.viewer.camera.fit(page.part(anchor.part));
    threads.opened = id;
  };
  const present = async (item) => {
    const mine = ++shown;
    reset();
    listing = false;
    status(intro);
    el('turn').replaceChildren();
    el('finding-nav').hidden = true;
    el('findings-panel').hidden = false;
    current = item;
    if (byId.has(item.id) && !history.includes(item.id)) history.push(item.id);
    const box = reviewCard(item);
    renderHistory();
    // A measurement's value goes in a note at its first face, filled in when it arrives.
    let target;
    // A measure visual, or an edge or axis visual's measure.
    const v = item.visual?.kind === 'measure' ? item.visual : item.visual?.measure;
    if (v) {
      target = document.createElement('div');
      page.note = page.viewer.annotate({
        point: page.part(v.part ?? item.part).centre(v.faces[0]),
        title: fieldLabel(v.field),
        content: target,
        closable: false,
      });
    }
    try {
      await page.show(item, { live: () => mine === shown, target });
    } catch (error) {
      if (mine !== shown) return;
      reset();
      el('turn').replaceChildren();
      throw error;
    }
    if (mine !== shown) return;
    box.dataset.ready = 'true';
  };
  // Whether the findings list is showing, so a change to the threads redraws it.
  let listing = false,
    resolvedOpen = false;
  const showFindings = () => {
    shown += 1;
    reset();
    threads.opened = null;
    el('finding-nav').hidden = true;
    el('findings-panel').hidden = false;
    el('turn').replaceChildren();
    for (const line of data.verdict ?? []) text(el('turn'), line);
    text(el('turn'), 'Anything urgent, or move on?');
    listing = true;
    drawFindings();
  };
  /** A row of the findings list for a thread: who raised it, its title, its faces and last message. */
  const threadRow = (parent, t) => {
    const row = button(parent, '', () => presentThread(t.id));
    row.className = 'finding';
    text(row, t.kind === 'agent' ? 'Claude' : 'Yours', 'span').className = 'pill ok';
    text(row, threads.titleOf(t), 'span');
    text(row, `${threads.where(t)} · ${threads.lastLine(t)}`, 'span').className = 'note';
    if (threads.unread(t)) text(row, 'New reply', 'span').className = 'pill verify';
  };
  const drawFindings = () => {
    const list = el('findings');
    list.replaceChildren();
    text(list, 'Findings', 'p').className = 'eyebrow';
    for (const item of data.findings.filter(eligible)) {
      // Each row opens its finding.
      const row = button(list, '', () => present(item));
      row.className = 'finding';
      const pill = text(row, item.tier === 'stop' ? 'Stop' : 'Mention', 'span');
      pill.className = `pill ${item.tier === 'stop' ? 'risk' : 'verify'}`;
      text(row, item.text, 'span');
      const saved = answers.get(item.id);
      if (saved) text(row, describe(item, saved), 'span').className = 'note';
    }
    const own = ownThreads();
    for (const t of own.filter((t) => !threads.isResolved(t))) threadRow(list, t);
    // The reader raises their own point on a face, as a finding with only its messages.
    const add = button(list, 'New thread', async () => {
      const id = await threads.start(add);
      if (id) await presentThread(id);
    });
    add.className = 'primary new-thread';
    hint(list, 'Raise your own point: click New thread, then a face of the model');
    const resolved = own.filter((t) => threads.isResolved(t));
    if (resolved.length) {
      const details = document.createElement('details');
      details.className = 'resolved';
      details.open = resolvedOpen;
      details.addEventListener('toggle', () => {
        resolvedOpen = details.open;
      });
      text(details, `Resolved (${resolved.length})`, 'summary').className = 'eyebrow';
      for (const t of resolved) threadRow(details, t);
      list.append(details);
    }
  };
  threads.onListChange = () => {
    if (listing) drawFindings();
  };
  const openingComplete = () => data.questions.every((q) => answers.has(q.id));
  // The opening set notifies once, when this page load completes it.
  const advanceQuestions = async () => {
    const item = data.questions.find((q) => !answers.has(q.id));
    if (item) {
      await present(item);
      return;
    }
    if (savedOpening && data.questions.length) {
      savedOpening = false;
      const paths = data.questions.map((q) => `answers/${q.id}`);
      if (channel.delivery === 'send')
        status((await channel.notify('answers-ready', root.querySelector('h1'), paths.join(', '))).status);
      log('answers-ready', { paths });
    }
    showFindings();
  };
  const finish = () => {
    shown += 1;
    reset();
    listing = false;
    el('turn').replaceChildren();
    el('findings').replaceChildren();
    text(el('turn'), 'What are you still trying to improve?', 'h2');
    const remaining = document.createElement('textarea');
    remaining.setAttribute('aria-label', 'Remaining concerns');
    el('turn').append(remaining);
    hint(el('turn'), 'Enter signs off · Shift+Enter new line');
    const viewed = new Set(record.filter((event) => event.type === 'view').map((event) => event.item));
    const coverage = {
      read,
      ...data.coverage,
      fromUser: record
        .filter((event) => event.type === 'answer')
        .map((event) => ({ item: event.item, text: event.text })),
      notOpened: pool()
        .filter((item) => !viewed.has(item.id))
        .map((item) => item.text),
    };
    text(
      el('turn'),
      `Checked: ${(coverage.checked ?? []).join('; ')}. Not checked: ${(coverage.notChecked ?? []).join('; ')}. Not opened: ${coverage.notOpened.join('; ') || 'none'}.`,
    );
    log('coverage', coverage);
    const name = document.createElement('input');
    name.placeholder = 'Name for sign-off';
    name.setAttribute('aria-label', 'Sign-off name');
    el('turn').append(name);
    const signOff = button(el('turn'), 'Sign off', () => {
      if (!name.value.trim()) throw new Error('Enter a name');
      log('sign-off', { name: name.value.trim(), remaining: remaining.value });
      text(el('turn'), 'Sign-off recorded.');
    });
    signOff.classList.add('primary');
    submitOnEnter(remaining, () => (name.value.trim() ? signOff.click() : name.focus()));
    submitOnEnter(name, () => signOff.click());
  };
  el('done').addEventListener('click', finish);
  renderHistory();
  log('opened', { workflow: 'review', read });
  el('workspace').style.visibility = 'visible';
  await advanceQuestions();
  return {
    viewer: page.viewer,
    model: page.model,
    record,
    present,
    showFindings,
    threads,
    get current() {
      return current;
    },
    dispose() {
      shown += 1;
      reset();
      stopAnswers();
      page.dispose();
    },
  };
}
