// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { cinemaReview, QuestionSet } from '/dist/cinema.js';
import { openPage, treeItems } from '/dist/page.js';
import { createReview } from '/dist/review.js';
import { createSpin } from '/dist/spin.js';

const check = (ok, message) => {
  if (!ok) throw new Error(message);
};
const until = async (predicate, what = 'the page') => {
  for (let i = 0; i < 240; i++) {
    if (predicate()) return;
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  throw new Error(`Timed out waiting for ${what}`);
};
const visible = (node) => node.getClientRects().length > 0;
const button = (label, parent = document) => {
  const found = [...parent.querySelectorAll('button')].find(
    (node) => node.textContent === label && visible(node),
  );
  check(found, `Button ${label} exists`);
  return found;
};
const click = (label, parent) => {
  const found = button(label, parent);
  check(!found.disabled, `${label} is enabled`);
  found.click();
};
const answer = () => document.querySelector('textarea[aria-label="Your answer"]');
const write = (box, value) => {
  box.value = value;
  box.dispatchEvent(new Event('input', { bubbles: true }));
};
const enter = (box) =>
  box.dispatchEvent(
    new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }),
  );
const finding = (id) => document.querySelector(`#item-${id}`);
const texts = () =>
  [...document.querySelectorAll('.golf-thread-text')].map((node) => node.textContent);
const openFinding = async (example, id = 'fit') => {
  const row = [...document.querySelectorAll('button.finding')].find((node) =>
    node.textContent.includes(id === 'fit' ? 'The pin needs' : 'The bore is'),
  );
  check(row, 'finding row exists');
  row.click();
  await until(() => example.current?.id === id && finding(id), `finding ${id}`);
};
const send = async (text, { stays = true } = {}) => {
  const box = [...document.querySelectorAll('.golf-thread-composer textarea')].find(visible);
  check(box, 'conversation composer exists');
  write(box, text);
  const action = box.parentElement.querySelector('.golf-thread-send');
  check(!action.disabled, 'a message enables Send');
  action.click();
  if (stays) await until(() => texts().includes(text), `message "${text}"`);
};
/** Clicks New thread in `parent` and answers the viewer's next pick with `face` of `instance`. */
const pickThread = async (example, instance, face, parent, opened) => {
  const on = example.viewer.on.bind(example.viewer);
  let handler = null;
  example.viewer.on = (type, listener) => {
    if (type !== 'pick') return on(type, listener);
    handler = listener;
    return () => {
      handler = null;
    };
  };
  click('New thread', parent);
  await until(() => handler, 'pick mode');
  check(
    document.querySelector('#app').dataset.picking === 'true',
    'New thread waits for a surface',
  );
  handler({
    hits: [
      {
        kind: 'face',
        instance: instance.path,
        id: face,
        point: { toArray: () => instance.centre(face) },
      },
    ],
  });
  example.viewer.on = on;
  await until(opened, 'the new thread');
};
// What the user said in the chat before the page was made.
const fixtureFingerprint = 'a'.repeat(64);
const BRIEF = { read: 'Both', said: 'Will the pin stay put?', answers: [] };
const fixture = (id) => ({
  id,
  fingerprint: fixtureFingerprint,
  brief: BRIEF,
  title: 'Block and pin review',
  model: '/assembly.golf-transfer',
  parts: { before: 'block', after: 'pin' },
  questions: [
    {
      id: 'function',
      kind: 'function',
      text: 'What does this pin do?',
      input: 'text',
      part: 'pin',
      faces: [],
    },
    { id: 'locating', kind: 'feature', text: 'Is it a locating pin?', part: 'pin', faces: [] },
  ],
  findings: [
    {
      id: 'fit',
      kind: 'Fit',
      text: 'The pin needs a defined fit',
      settle: 'What fit is intended?',
      still: 'The mating bore still needs a specified clearance.',
      part: 'pin',
      faces: [],
      tier: 'stop',
      who: 'Assembler',
      reference: 'The block bore',
    },
    {
      id: 'bore',
      kind: 'Bore',
      text: 'The bore is unconfirmed',
      settle: 'What bore tolerance applies?',
      part: 'pin',
      faces: [],
      tier: 'mention',
    },
  ],
  verdict: ['Intent unknown', 'Geometry loaded', 'Outcome unresolved'],
  coverage: { checked: ['Geometry'], notChecked: ['Fit'] },
  downloads: { before: 'data:text/plain,ISO-10303-21%3B' },
  proposals: [
    {
      id: 'p1',
      finding: 'fit',
      title: 'Checked pin',
      talk: 'Try a narrower pin?',
      part: 'pin',
      checks: { pass: false },
    },
  ],
});
// The tree's rows: revisions by label, nested groups in the order shown, copies of one body as one
// row, the diff's regions by role, then the rest.
{
  const at = (name, groups = [], body) => ({ name, groups, body });
  const bolts = [at('bolt', ['B', 'frame'], 7), at('bolt_2', ['B', 'frame'], 7)];
  const parts = [
    at('A'),
    at('plate', ['B'], 1),
    ...bolts,
    at('cover', ['B', 'frame'], 2),
    at('d/removed[0]'),
    at('jig'),
  ];
  const rows = treeItems(parts, {
    parts: { before: 'A', after: 'B' },
    regions: { removed: ['d/removed[0]'] },
    label: (name) => (name === 'A' ? 'Rev A' : 'Rev B'),
  });
  const shape = (item) =>
    item.children
      ? `${item.name}(${item.children.map(shape).join(',')})`
      : `${item.name}${item.count > 1 ? `×${item.count}` : ''}`;
  const got = rows.map(shape).join(' ');
  if (got !== 'Rev A Rev B(plate,frame(bolt×2,cover)) Diff(Removed(Removed 1)) jig') {
    throw new Error(`tree rows: ${got}`);
  }
  const one = treeItems(parts, {
    parts: { before: 'A', after: 'B' },
    regions: { removed: ['d/removed[0]'] },
    together: 'Duct',
  });
  const together = one.map(shape).join(' ');
  if (together !== 'Duct jig' || one[0].instances.length !== 6) {
    throw new Error(`tree rows together: ${together}, ${one[0].instances.length} drawn`);
  }
  // One revision alone: the other parts keep rows of their own.
  const alone = treeItems([at('B'), at('jig'), at('foam')], {
    parts: { after: 'B' },
    together: 'Duct',
  });
  if (alone.map(shape).join(' ') !== 'Duct jig foam') {
    throw new Error(`tree rows of one revision: ${alone.map(shape).join(' ')}`);
  }
}

{
  const instances = ['one', 'two'].map((name) => ({
    name: 'bolt',
    groups: ['same'],
    groupRefs: ['/0'],
    body: 1,
    model: { name },
  }));
  const rows = treeItems(instances);
  check(
    rows.length === 2 && rows.every((r) => r.instances.length === 1),
    'group references and body indices are scoped to their model',
  );
}

const spinFixture = (id) => ({
  id,
  fingerprint: fixtureFingerprint,
  brief: BRIEF,
  title: 'Block and pin spin',
  about: 'a pin in a block',
  model: '/assembly.golf-transfer',
  parts: { before: 'block', after: 'pin' },
  pool: [
    {
      id: 'function',
      kind: 'question',
      sentence: 'What does this pin do in the machine?',
      part: 'pin',
      faces: [],
      label: 'function',
      visual: { kind: 'light' },
    },
    {
      id: 'process',
      kind: 'question',
      sentence: 'What material and process will you use?',
      part: 'pin',
      faces: [],
      label: 'material',
      visual: { kind: 'light' },
    },
    {
      id: 'fit',
      kind: 'finding',
      sentence: 'Does the pin need a press fit in its bore?',
      part: 'pin',
      faces: [],
      label: 'pin fit',
      visual: { kind: 'light' },
    },
    {
      id: 'chamfer',
      kind: 'finding',
      sentence: 'Does the pin need a lead-in chamfer for assembly?',
      part: 'pin',
      faces: [],
      label: 'lead-in',
      visual: { kind: 'light' },
    },
  ],
  coverage: { checked: ['Geometry'], notChecked: ['Fit'] },
  proposals: [],
});
const opening = async (example, notices) => {
  await until(() => example.current?.id === 'function' && answer(), 'the first question');
  check(button('Save answer').disabled, 'empty open answers cannot be submitted');
  write(answer(), 'Locates the block');
  enter(answer());
  await until(() => example.current?.id === 'locating', 'Enter saving the answer');
  check(answer().hidden, 'binary questions hide the optional explanation');
  click('Something else');
  check(!answer().hidden, 'Something else opens the text box');
  if (notices) check(notices.length === 0, 'opening answers do not notify individually');
  click('Yes');
  await until(() => document.querySelector('button.finding'), 'the findings list');
  if (notices) check(notices.length === 1, 'opening completion sends one notification');
};
const artifact = () => {
  const docs = new Map(),
    subscriptions = new Set(),
    notices = [],
    downloads = [],
    prompts = [],
    // Error codes the next sends to Claude are refused with, in turn.
    refusals = [];
  const snapshot = (path) => ({
    docs: [...docs]
      .filter(([name]) => name.startsWith(`${path}/`) && !name.slice(path.length + 1).includes('/'))
      .map(([name, data]) => ({ id: name.split('/').at(-1), exists: true, data: () => data })),
  });
  const db = {
    doc: (path) => ({
      get: async () => ({ exists: docs.has(path), data: () => docs.get(path) }),
      set: async (data) => {
        docs.set(path, data);
        for (const sub of subscriptions) sub.next(snapshot(sub.path));
      },
      // As the host does: an update needs the document to exist.
      update: async (data) => {
        if (!docs.has(path))
          throw {
            code: 'invalid-argument',
            message: 'The request was malformed or exceeds a limit.',
          };
        docs.set(path, { ...docs.get(path), ...data });
        for (const sub of subscriptions) sub.next(snapshot(sub.path));
      },
    }),
    collection: (path) => ({
      get: async () => snapshot(path),
      orderBy() {
        return this;
      },
      onSnapshot(next) {
        const sub = { path, next };
        subscriptions.add(sub);
        queueMicrotask(() => next(snapshot(path)));
        return () => subscriptions.delete(sub);
      },
    }),
  };
  // What `canSendToClaude` answers: `no_session` where no Claude session watches the page.
  let can = 'available';
  const comments = {
    canSendToClaude: async () => can,
    anchorFor: async (element) => ({ title: element.textContent }),
    sendToClaude: async (notice) => {
      const refused = refusals.shift();
      if (refused) throw { code: refused };
      notices.push(notice);
      return { threadId: 'wake-thread' };
    },
  };
  const handles = {
    db,
    comments,
    user: { id: async () => 'viewer', profiles: async () => ({ viewer: { name: 'Viewer' } }) },
    downloads: {
      save: async (file) => {
        downloads.push(file);
      },
    },
    // Claude on the page, replying in a comment or a thread.
    sample: async (prompt) => {
      prompts.push(prompt);
      return { text: 'Good point. The face is a cylinder; is it ground?' };
    },
  };
  return {
    docs,
    db,
    subscriptions,
    notices,
    downloads,
    prompts,
    refusals,
    handles,
    set can(value) {
      can = value;
    },
    use: async (key) => {
      if (!(key in handles)) throw new Error('Unavailable capability');
      return handles[key];
    },
  };
};

const installedPage = async (root, workflow) => {
  const folder = `/dist/installed/${workflow}/`;
  const data = await (await fetch(`${folder}${workflow}.json`)).json();
  const publish = await (await fetch(`${folder}publish.json`)).json();
  const bundle = await (await fetch(`${folder}bundle.json`)).json();
  const selected = bundle.model;
  check(
    selected &&
      selected.fingerprint === data.fingerprint &&
      data.model === selected.path &&
      data.model.startsWith('models/') &&
      publish.entry === 'artifact.html' &&
      publish.seed === 'seed.json' &&
      publish.files.includes(data.model) &&
      publish.files.includes('bundle.json') &&
      !publish.files.includes(publish.entry) &&
      publish.files.every((name) => !name.startsWith('/') && !name.includes('..')),
    `${workflow}: prepared data uses its published nested model`,
  );
  const modelUrl = `${folder}${data.model}`;
  data.model = modelUrl;
  const example = await (workflow === 'review' ? createReview : createSpin)(root, data);
  check(
    performance
      .getEntriesByType('resource')
      .some((entry) => new URL(entry.name).pathname === modelUrl),
    `${workflow}: the viewer requested the declared prepared model`,
  );
  check(
    performance
      .getEntriesByType('resource')
      .some((entry) => new URL(entry.name).pathname === '/dist/cinema.js'),
    `${workflow}: the shared shipping runtime was loaded`,
  );
  const entries = data.sweep.entries.filter((e) => e.check === 'contacts');
  const pair = entries.find((e) => JSON.stringify(e.between) === '["a-b","c"]');
  const other = entries.find((e) => JSON.stringify(e.between) === '["a","b-c"]');
  check(
    pair.clash === 'clash-a-b-c_3' && other.clash === 'clash-a-b-c_4',
    `${workflow}: installed starter's accepted pair names reach the page`,
  );
  check(
    new Set(data.sweep.entries.map((e) => JSON.stringify(e.id))).size === data.sweep.entries.length,
    `${workflow}: tuple coverage IDs stay unique through prepare`,
  );
  const region = example.model.find(`${pair.clash}[0]`);
  check(
    region && example.model.find(`${other.clash}[0]`) && data.diff.name === 'delta_2',
    `${workflow}: suffixed clash and diff references resolve against the actual native export`,
  );
  await example.viewer.inspect(region);
  check(
    example.model.find(`${pair.clash}[0]`).faceIds.length === region.faceIds.length,
    `${workflow}: native inspection preserves the accepted names`,
  );
  example.dispose();
};

const reviewChoices = async (root, id, host) => {
  const before = host?.notices.length;
  const data = {
    ...fixture(id),
    findings: [],
    questions: [
      {
        id: 'carried',
        kind: 'carried',
        text: 'Is this part still used?',
        part: 'pin',
        faces: [],
        choices: ['Still used', 'Recut', 'Removed'],
      },
    ],
  };
  let example = await createReview(root, data);
  await until(() => example.current?.id === 'carried');
  for (const label of data.questions[0].choices) button(label);
  check(
    answer().hidden &&
      ![...root.querySelectorAll('#turn button')].some(
        (b) => visible(b) && ['Yes', 'No', 'Something else'].includes(b.textContent),
      ),
    'carried review choices replace yes/no and typed answers',
  );
  click('Recut');
  await until(() => example.record.some((e) => e.type === 'answer' && e.text === 'Recut'));
  if (host) await until(() => host.notices.length === before + 1, 'the carried answer announced');
  example.dispose();
  example = await createReview(root, data);
  await until(
    () => root.querySelector('#history').textContent.includes('Recut'),
    'the selected carried label restored in history',
  );
  check(
    !answer() || answer().hidden,
    'a saved custom choice does not become a text question after reload',
  );
  example.dispose();
  let refused = false;
  try {
    await createReview(root, { ...data, questions: [{ ...data.questions[0], input: 'text' }] });
  } catch (error) {
    refused = error.message.includes('choices cannot also require a text answer');
  }
  check(refused, 'review refuses choices combined with a typed answer');
};

const occurrenceTree = async (root, id) => {
  const page = await openPage(
    root,
    { id, fingerprint: fixtureFingerprint, title: 'Occurrences', model: '/groups.golf-transfer' },
    {
      workflow: 'review',
      sections: '',
      tree: true,
    },
  );
  root.querySelector('#workspace').style.visibility = 'visible';
  const rows = () => [...root.querySelectorAll('.parts-tree-row[data-group-ref]')];
  const openTree = () => {
    if (root.querySelector('.parts-tree [role="tree"]').hidden)
      root.querySelector('.parts-tree-head').click();
  };
  const groups = () => [0, 1].map((n) => page.instances.filter((i) => i.groupRefs[0] === `/${n}`));
  const assertRows = () => {
    check(rows().length === 2, `${id}: same-named assemblies remain separate rows`);
    check(
      rows().every((r) => r.querySelector('.parts-tree-name').textContent === 'same'),
      `${id}: original group labels remain`,
    );
    check(
      root.querySelectorAll('.parts-tree-count').length === 2 &&
        [...root.querySelectorAll('.parts-tree-count')].every((c) => c.textContent === '×2'),
      `${id}: copies count only within one occurrence`,
    );
  };
  openTree();
  assertRows();
  rows()[0].querySelector('[aria-label="Hide same"]').click();
  check(
    groups()[0].every((i) => i.hidden) && groups()[1].every((i) => !i.hidden),
    `${id}: hiding one occurrence preserves the other`,
  );
  rows()[0].querySelector('[aria-label="Show same"]').click();
  check(
    groups()
      .flat()
      .every((i) => !i.hidden),
    `${id}: showing one occurrence restores its copies`,
  );
  rows()[1].querySelector('[aria-label="Isolate same"]').click();
  check(
    groups()[0].every((i) => i.hidden) && groups()[1].every((i) => !i.hidden),
    `${id}: isolate uses the selected occurrence`,
  );
  const fits = [];
  const fit = page.viewer.camera.fit.bind(page.viewer.camera);
  page.viewer.camera.fit = (target) => {
    fits.push(target.bounds());
    return fit(target);
  };
  rows()[1].querySelector('.parts-tree-name').click();
  check(
    fits.length === 1 && fits[0].min[0] > 10,
    `${id}: fit uses only the selected occurrence's bounds`,
  );
  page.viewer.camera.fit = fit;
  await page.viewer.inspect(groups()[1][0]);
  const refs = page.instances.map((i) => JSON.stringify(i.groupRefs));
  try {
    await page.viewer.run(
      () => {
        while (true) {}
      },
      { name: 'timeout-fixture', timeout: 20 },
    );
    throw new Error('The timeout fixture unexpectedly returned');
  } catch (error) {
    check(error.code === 'KernelLost', `${id}: a timed-out worker reports KernelLost: ${error}`);
  }
  await page.viewer.inspect(groups()[1][0]);
  openTree();
  assertRows();
  check(
    JSON.stringify(page.instances.map((i) => JSON.stringify(i.groupRefs))) === JSON.stringify(refs),
    `${id}: occurrence references survive worker recovery`,
  );
  check(
    groups()[0].every((i) => i.hidden) && groups()[1].every((i) => !i.hidden),
    `${id}: occurrence visibility survives worker recovery`,
  );
  check(
    rows()[1].querySelector('[aria-label="Isolate same"]').getAttribute('aria-pressed') === 'true',
    `${id}: isolation remains selected after recovery`,
  );
  rows()[1].querySelector('[aria-label="Isolate same"]').click();
  check(
    groups()
      .flat()
      .every((i) => !i.hidden),
    `${id}: isolation toggles off after recovery`,
  );
  await page.viewer.run(
    (g, name) => {
      for (const part of g.model(name).parts()) g.remove(part);
      g.show(g.Part.cuboid(3, 3, 3), 'replacement');
    },
    { name: page.model.name, args: page.model.name },
  );
  check(
    rows().length === 0 && page.instances.length === 1 && page.instances[0].name === 'replacement',
    `${id}: replacement removes stale occurrence controls`,
  );
  await page.model.remove();
  check(
    !root.querySelector('.parts-tree-row') && page.instances.length === 0,
    `${id}: dropping the model removes its controls`,
  );
  page.dispose();
};

const spinWorkflowChecks = async (root, id, host) => {
  const proposal = {
    id: 'alternative',
    finding: 'fit',
    title: 'Alternative pin',
    part: 'pin',
    run: 1,
    talk: 'Would you like to see the alternative?',
  };
  const example = await createSpin(root, {
    ...spinFixture(id),
    parts: { after: 'pin' },
    pool: [spinFixture(id).pool.find((item) => item.id === 'fit')],
    opening: [],
    proposals: [proposal],
  });
  await until(() => example.item === 'fit', `${id}: the finding`);
  const ready = () => !button('Send', example.windowElement).disabled;
  const checks = {
    pass: true,
    geometry: true,
    interfaces: true,
    read: true,
    touchedFaces: [example.model.find('pin').faceIds[0]],
    evidence: 'Checked fixture geometry',
  };
  for (const invalid of [
    { run: null },
    { checks: { pass: false } },
    { checks: { geometry: false } },
    { checks: { interfaces: false } },
    { checks: { read: false } },
    { checks: { touchedFaces: [] } },
    { checks: { evidence: '' } },
    { checks: { evidence: '   ' } },
  ]) {
    Object.assign(proposal, { run: 1 }, invalid, { checks: { ...checks, ...invalid.checks } });
    await example.openItem('fit');
    check(
      ![...example.windowElement.querySelectorAll('button')].some(
        (b) => b.textContent === 'Show the proposed change',
      ),
      `${id}: incomplete proposal is not offered: ${JSON.stringify(invalid)}`,
    );
    const requests = example.record.filter((e) => e.type === 'proposal-request').length;
    click('Ask for a change', example.windowElement);
    await until(
      () =>
        example.record.filter((e) => e.type === 'proposal-request').length === requests + 1 &&
        ready(),
      `${id}: request sent`,
    );
    check(
      !example.record.some((e) => e.type === 'proposal-shown'),
      `${id}: incomplete proposal is not drawn`,
    );
  }
  Object.assign(proposal, { run: 1, checks });
  await example.openItem('fit');
  click('Show the proposed change', example.windowElement);
  await until(
    () => example.record.some((e) => e.type === 'proposal-shown') && ready(),
    `${id}: complete proposal drawn`,
  );

  await example.viewer.run((g) => g.show(g.Part.cuboid(3, 3, 3), 'foam (Rev A, carried)'), {
    name: example.model.name,
  });
  const canvas = root.querySelector('#stage canvas');
  let target;
  example.viewer.pickAt = () => [
    {
      kind: 'face',
      instance: target.path,
      id: target.faceIds[0],
      point: [0, 0, 0],
    },
  ];
  const pointer = (type, button = 0, pointerType = 'mouse') =>
    canvas.dispatchEvent(
      new PointerEvent(type, { bubbles: true, button, pointerType, clientX: 10, clientY: 10 }),
    );
  for (const name of ['block', 'foam (Rev A, carried)']) {
    target = example.model.find(name);
    target.visible = true;
    pointer('pointerdown');
    pointer('pointerup');
    check(
      example.pointing.list().some((p) => p.part === name && p.face === target.faceIds[0]),
      `${id}: a visible context or carried face can be lit`,
    );
    pointer('pointerdown', 2);
    pointer('pointerup', 2);
    const comment = root.querySelector('.comment-window');
    check(comment?.textContent.includes(name), `${id}: its comment identifies the actual part`);
    click('Close', comment);
    target.hidden = true;
    check(
      example.pointAt({ clientX: 10, clientY: 10 }) === null,
      `${id}: an unlit hidden context face is skipped`,
    );
    target.hidden = false;
  }
  pointer('pointerdown', 2);
  pointer('pointerup', 2);
  check(root.querySelector('.comment-window'), `${id}: a comment is open before disposal`);
  const timer = globalThis.setTimeout;
  const cancel = globalThis.clearTimeout;
  const pendingTouches = new Set();
  globalThis.setTimeout = (action, delay, ...args) => {
    const handle = timer(action, delay, ...args);
    if (delay === 550) pendingTouches.add(handle);
    return handle;
  };
  globalThis.clearTimeout = (handle) => {
    pendingTouches.delete(handle);
    return cancel(handle);
  };
  try {
    pointer('pointerdown', 0, 'touch');
    check(pendingTouches.size === 1, `${id}: touch is waiting to open a comment`);
    example.dispose();
    check(pendingTouches.size === 0, `${id}: disposal cancels the pending touch action`);
    if (host)
      check(host.subscriptions.size === 0, `${id}: disposal closes every database subscription`);
  } finally {
    for (const handle of pendingTouches) cancel(handle);
    globalThis.setTimeout = timer;
    globalThis.clearTimeout = cancel;
    example.dispose();
  }
};

const clashModelRemoval = async (root, id) => {
  for (const loss of ['remove', 'kernel']) {
    const page = await openPage(
      root,
      {
        id: `${id}-${loss}`,
        fingerprint: fixtureFingerprint,
        title: 'Clashes',
        model: '/assembly.golf-transfer',
        parts: { after: 'pin' },
        clashes: [{ name: 'clash', parts: ['clash[0]'] }],
        sweep: { entries: [{ clash: 'clash', between: ['pin', 'block'] }] },
      },
      { workflow: 'spin', sections: '', tree: true },
    );
    if (loss === 'remove') await page.model.remove();
    else {
      await page.viewer.run(
        (g, name) => {
          for (const part of g.model(name).parts()) g.remove(part);
          g.show(g.Part.cuboid(3, 3, 3), 'replacement');
        },
        { name: page.model.name, args: page.model.name },
      );
      try {
        await page.viewer.run(
          () => {
            while (true) {}
          },
          { name: 'timeout-clash', timeout: 20 },
        );
        throw new Error('The timeout fixture unexpectedly returned');
      } catch (error) {
        check(error.code === 'KernelLost', `${id}: native model loss reports KernelLost`);
      }
    }
    check(
      page.instances.length === 0 && !root.querySelector('.parts-tree'),
      `${id}: ${loss} clears the clash tree`,
    );
    page.viewer.pickAt = () => [{ kind: 'face', instance: '/0', id: 'Face(1v1)' }];
    check(
      page.pointAt({ clientX: 0, clientY: 0 }) === null,
      `${id}: ${loss} clears the pointing map`,
    );
    page.dispose();
  }
};

try {
  localStorage.clear();
  const root = document.querySelector('#app');
  await spinWorkflowChecks(root, 'local-workflow-checks');
  await clashModelRemoval(root, 'local-clash-removal');
  const workflowHost = artifact();
  globalThis.claude = workflowHost;
  await spinWorkflowChecks(root, 'artifact-workflow-checks', workflowHost);
  await clashModelRemoval(root, 'artifact-clash-removal');
  delete globalThis.claude;
  await occurrenceTree(root, 'local-occurrences');
  await installedPage(root, 'review');
  await installedPage(root, 'spin');
  await reviewChoices(root, 'local-review-choices');

  // ── Pages on one origin (one ChatGPT Site holds every page of a project) keep their own state:
  // pages with other ids, and pages with one id in two folders.
  {
    const home = location.pathname + location.search;
    const at = (folder) => history.replaceState(null, '', `/site/${folder}/index.html`);
    const review = (id) =>
      openPage(
        root,
        { id, fingerprint: fixtureFingerprint, title: id, model: '/assembly.golf-transfer' },
        { workflow: 'review', sections: '' },
      );
    const windowKeys = () =>
      Object.keys(localStorage).filter((key) => key.endsWith(':spin:window'));
    localStorage.clear();
    try {
      at('one');
      let page = await review('origin-a');
      page.log('note', { text: 'only on page a' });
      page.dispose();
      page = await review('origin-b');
      check(
        page.record.length === 0,
        "a page with another id does not read the first page's record",
      );
      page.log('note', { text: 'only on page b' });
      page.dispose();
      at('two');
      page = await review('origin-a');
      check(page.record.length === 0, 'a page with the same id in another folder starts empty');
      page.dispose();
      at('one');
      page = await review('origin-a');
      check(
        page.record.length === 1 && page.record[0].text === 'only on page a',
        'each page keeps its own record on one origin',
      );
      page.dispose();
      // A spin's window position stays with its page.
      let spin = await createSpin(root, spinFixture('spin-a'));
      await until(() => spin.item === 'function', 'the first item');
      const header = spin.windowElement.querySelector('header');
      const grip = header.getBoundingClientRect();
      header.dispatchEvent(
        new PointerEvent('pointerdown', {
          bubbles: true,
          button: 0,
          clientX: grip.left + 10,
          clientY: grip.top + 5,
        }),
      );
      dispatchEvent(
        new PointerEvent('pointermove', { clientX: grip.left + 90, clientY: grip.top - 60 }),
      );
      dispatchEvent(
        new PointerEvent('pointerup', { clientX: grip.left + 90, clientY: grip.top - 60 }),
      );
      await until(() => windowKeys().length === 1, 'the moved window saved under its page');
      spin.dispose();
      at('two');
      spin = await createSpin(root, spinFixture('spin-a'));
      await until(() => spin.item === 'function', 'the first item in another folder');
      check(
        windowKeys().length === 1,
        "a spin in another folder does not take the first one's window",
      );
      spin.dispose();
      spin = await createSpin(root, spinFixture('spin-b'));
      await until(() => spin.item === 'function', 'the first item of another spin');
      spin.dispose();
      // Every key the pages wrote has the page's id and folder.
      const keys = Object.keys(localStorage);
      check(
        keys.length > 0 &&
          keys.every((key) =>
            /^(golf-review:)?golf:(origin|spin)-[ab]:\/site\/(one|two)\/:/.test(key),
          ),
        `every key starts with golf:<page id>:<folder>: ${keys.join(', ')}`,
      );
    } finally {
      history.replaceState(null, '', home);
    }
  }

  // ── The review, on a static host.
  const data = fixture('static-test');
  let example = await createReview(root, data);
  check(
    typeof QuestionSet === 'function' &&
      cinemaReview(example.viewer, document.querySelector('#stage')).model('pin'),
    'public review exports find nested instances',
  );
  check(!document.querySelector('header nav a'), 'the review has no mode switch');
  check(
    document.querySelector('#workspace').style.visibility === 'visible' &&
      !document.querySelector('#scope'),
    'the review opens on its questions, with the read from the chat',
  );
  await opening(example);
  check(
    example.record.filter((event) => event.type === 'answers-ready').length === 1,
    'one opening set is recorded',
  );
  await openFinding(example);
  check(
    !document.querySelector('#finding-nav').hidden &&
      document.querySelector('#findings-panel').hidden,
    'an open finding has its own navigation and hides the list',
  );
  check(
    ![...finding('fit').querySelectorAll('button')].some((node) => node.textContent === 'Yes'),
    'a finding asks its settling question with a typed response',
  );
  write(answer(), 'The mating bore needs a sliding fit');
  click('Save answer');
  await until(() =>
    example.record.some((event) => event.type === 'answer' && event.item === 'fit'),
  );
  check(example.current.id === 'fit', 'saving a finding keeps it open');
  const savedCount = example.record.filter((event) => event.type === 'answer').length;
  click('Save answer');
  await until(
    () => document.querySelector('.card-status').textContent === 'That answer is already saved.',
  );
  check(
    example.record.filter((event) => event.type === 'answer').length === savedCount,
    'identical answers are not submitted twice',
  );
  click('Disagree with the finding');
  await until(
    () =>
      finding('fit').querySelector('.response').textContent.includes('specified clearance') &&
      !finding('fit').querySelector('.response').hidden,
  );
  click('Next', document.querySelector('#finding-nav'));
  await until(() => example.current?.id === 'bore');
  check(
    button('Next', document.querySelector('#finding-nav')).disabled,
    'findings navigation stops at the end',
  );
  click('Previous', document.querySelector('#finding-nav'));
  await until(() => example.current?.id === 'fit');
  check(
    answer().value === 'The mating bore needs a sliding fit',
    'reopening keeps the explanation',
  );
  await send('Check the retained bore fit');
  await until(() => example.threads.docs.get('fit')?.kind === 'item', 'the item thread recorded');
  click('Request proposal');
  await until(() =>
    [...document.querySelectorAll('button')].some((node) => node.textContent === 'Draw it'),
  );
  click('Draw it');
  await until(() => example.record.some((event) => event.type === 'proposal-failed'));
  check(
    !example.record.some((event) => event.type === 'proposal-shown'),
    'an unchecked proposal is never shown',
  );
  data.proposals[0].run = 1;
  data.proposals[0].checks = {
    pass: true,
    geometry: true,
    interfaces: true,
    read: true,
    touchedFaces: [example.model.find('pin').faceIds[0]],
    evidence: 'Synthetic fixture evidence',
  };
  click('Draw it');
  await until(() => example.record.some((event) => event.type === 'proposal-shown'));

  // Measurements: the run's value at once, the page's own after, and none from a stale view.
  const pin = example.model.find('pin');
  const inspect = example.viewer.inspect.bind(example.viewer);
  let release;
  example.viewer.inspect = (...args) =>
    new Promise((resolve, reject) => {
      release = () => inspect(...args).then(resolve, reject);
    });
  const slow = example.present({
    id: 'measure',
    text: 'Measure',
    input: 'text',
    part: 'pin',
    faces: [],
    visual: {
      kind: 'measure',
      faces: pin.faceIds.slice(0, 2),
      field: 'minimumDistance',
      value: 0.004,
      unit: 'mm',
    },
  });
  await until(() => document.querySelector('.cinema-annotation .measure'), 'the run value');
  check(
    document.querySelector('.cinema-annotation .measure').firstChild.textContent === '0.00400',
    'small values keep three significant figures',
  );
  check(release, 'the page measures for itself');
  await example.present(data.findings[1]);
  release();
  await slow;
  check(
    example.current.id === 'bore' && document.querySelectorAll('#turn .card').length === 1,
    'a measurement that finishes late does not replace the newer item',
  );
  check(!document.querySelector('.cinema-annotation .measure'), 'nor draw its label');
  example.viewer.inspect = async (...args) => {
    const result = await inspect(...args);
    const native = result.report.pairs
      .flatMap((pair) => pair.measurements)
      .find((entry) => entry.field === 'MinimumDistance');
    check(native, 'native pair report has minimum distance');
    native.status = 'estimated';
    native.error = 0.0001;
    return result;
  };
  await example.present({
    id: 'measure',
    text: 'Measure',
    input: 'text',
    part: 'pin',
    faces: [],
    visual: { kind: 'measure', faces: pin.faceIds.slice(0, 2), field: 'minimumDistance' },
  });
  check(
    document.querySelector('.cinema-annotation .measure small').textContent === 'mm',
    'measurement units come from the inspection report',
  );
  check(
    example.record.some(
      (event) =>
        event.type === 'measurement' &&
        event.unit === 'mm' &&
        event.status === 'estimated' &&
        event.error === 0.0001,
    ),
    'native value, unit, status and error are recorded unchanged',
  );
  example.viewer.inspect = async () => {
    throw new Error('inspection unavailable');
  };
  await example.present({
    id: 'fallback-measure',
    text: 'Measure',
    part: 'pin',
    faces: [],
    visual: {
      kind: 'measure',
      faces: pin.faceIds.slice(0, 2),
      field: 'minimumDistance',
      value: 0.004,
      unit: 'mm',
    },
  });
  check(
    document.querySelector('.cinema-annotation .measure').textContent.includes('0.00400') &&
      document.querySelector('.cinema-annotation').textContent.includes('inspection unavailable'),
    'the run value remains visible when browser inspection fails',
  );
  example.viewer.inspect = inspect;

  // The diff: every region drawn, faded by the slider, and the exact change beside the mesh's.
  data.diff = {
    name: 'delta',
    method: 'mesh',
    fallback: 'Exact fixture failed',
    deviation: 0.14535366170795075,
    ignored: 1,
    summary: 'Two removed regions',
    regions: { removed: ['pin'], added: [], common: ['block'] },
    volumes: { before: 100, after: 80, net: -20 },
    meshNet: -26,
  };
  await example.present({
    id: 'delta',
    text: 'Difference',
    input: 'text',
    part: 'pin',
    faces: [],
    visual: { kind: 'diff' },
  });
  check(
    example.model.find('pin').visible && example.model.find('block').visible,
    'every disconnected region is drawn',
  );
  check(
    example.model.find('pin').style().color === '#db2924',
    'removed regions use the diff role colour',
  );
  const slider = document.querySelector('#revbar input');
  const slide = (value) => {
    slider.value = String(value);
    slider.dispatchEvent(new Event('input'));
  };
  check(!document.querySelector('#legend'), 'the slider replaces the revision checkboxes');
  slide(0);
  check(
    example.model.find('pin').visible && example.model.find('pin').style().opacity === 1,
    'at Rev A the removed regions are solid',
  );
  slide(0.75);
  check(
    example.model.find('pin').style().opacity === 0.25,
    'the removed regions fade towards Rev B',
  );
  slide(1);
  check(!example.model.find('pin').visible, 'at Rev B the removed regions are gone');
  slide(0.5);
  // What both revisions have has its own opacity slider, beside its key.
  const bothSlider = document.querySelector(
    '#revbar input[aria-label="Opacity of what both revisions have"]',
  );
  check(
    bothSlider?.closest('label').textContent.includes('both') &&
      bothSlider.value === '0.5' &&
      example.model.find('block').style().opacity === 0.5,
    'what both revisions have starts half seen through, so changes inside it show',
  );
  bothSlider.value = '0.4';
  bothSlider.dispatchEvent(new Event('input'));
  check(
    example.model.find('block').style().opacity === 0.4 &&
      example.model.find('pin').style().opacity === 0.5,
    'the both slider fades only what both revisions have',
  );
  bothSlider.value = '0';
  bothSlider.dispatchEvent(new Event('input'));
  check(!example.model.find('block').visible, 'at none it is hidden');
  bothSlider.value = '1';
  bothSlider.dispatchEvent(new Event('input'));
  const swatches = [...document.querySelectorAll('#revbar .revkey-item')].map((item) => {
    const box = item.querySelector('i').getBoundingClientRect();
    const all = item.getBoundingClientRect();
    return Math.abs(box.top + box.height / 2 - (all.top + all.height / 2));
  });
  check(
    swatches.length && swatches.every((off) => off < 1),
    'each key swatch is centred on its label',
  );
  const details = document.querySelector('#item-delta details').textContent;
  check(
    details.includes('Exact volume change: -20.00 mm³') &&
      details.includes('deviation 0.145 mm') &&
      details.includes('differs from the exact change'),
    'the card gives the exact change, a rounded deviation and the gap between them',
  );
  check(
    !document.querySelector('#status').textContent.includes('diff'),
    'the diff summary is not the page status',
  );
  check((await example.viewer.capture()).size > 0, 'the current renderer draws the example');
  // A clash: its regions solid, the parts it is between seen through, the diff put away.
  await example.present({
    id: 'clash',
    text: 'The pin clashes with the block',
    part: 'block',
    faces: [],
    visual: { kind: 'clash', name: 'clash', between: ['block'] },
  });
  const clashPart = example.model.find('clash[0]');
  check(
    clashPart.visible &&
      clashPart.style().opacity === 1 &&
      example.model.find('block').style().opacity === 0.25,
    'a clash visual draws its regions and sees through the parts it is between',
  );
  check(!example.model.find('pin').visible, 'the diff is put away for a clash');
  // A view about a diff region draws it whole, whatever the sliders say.
  slide(1);
  await example.present({ id: 'pin-region', text: 'The removed pin', part: 'pin', faces: [] });
  slide(1);
  check(
    example.model.find('pin').visible && example.model.find('pin').style().opacity === 1,
    'a region a view is about stays whole at either end of the slider',
  );
  // A volume visual lights a whole region in the selection colour, without its faces.
  await example.present({
    id: 'pin-volume',
    text: 'The removed pin, whole',
    part: 'block',
    faces: [],
    visual: { kind: 'volume', regions: ['pin'] },
  });
  slide(1);
  check(
    example.model.find('pin').visible &&
      example.model.find('pin').style().opacity === 1 &&
      String(example.model.find('pin').style().color).toLowerCase() === '#287da8',
    'a volume visual lights the whole region over the sliders',
  );
  try {
    await example.present({ id: 'stale', text: 'Stale', part: 'pin', faces: ['Face(missing)'] });
    throw new Error('Stale face was accepted');
  } catch (error) {
    check(String(error).includes('Stale face'), 'stale face ids are rejected');
  }
  check(example.current === null, 'a failed view is not current');
  delete data.diff;

  // The reader's own thread: New thread at the end of the findings list, on a picked face; it
  // opens like a finding, is renamed, resolved and reopened by a message.
  example.showFindings();
  check(!document.querySelector('#threads'), 'the review lists threads in its findings list');
  const ownCard = () => document.querySelector('#turn .card[id^="thread-"]');
  await pickThread(example, pin, pin.faceIds[0], document.querySelector('#findings'), ownCard);
  check(!document.querySelector('.cinema-annotation'), 'a new thread is not a pinned note');
  check(
    !document.querySelector('#finding-nav').hidden &&
      document.querySelector('#finding-nav').textContent.includes('Your thread'),
    'a new thread has the finding header',
  );
  const title = ownCard().querySelector('.title-edit');
  check(
    title.value === `New thread · Rev B ${pin.faceIds[0]}`,
    'an untitled thread is named by its face',
  );
  write(title, 'Pin end');
  title.dispatchEvent(new Event('change'));
  await until(
    () => [...example.threads.docs.values()].some((t) => t.title === 'Pin end'),
    'the renamed thread',
  );
  await send('Is this end chamfered?');
  click('Resolve', ownCard());
  await until(
    () => [...ownCard().querySelectorAll('button')].some((b) => b.textContent === 'Reopen'),
    'Reopen',
  );
  click('Back to findings list');
  const resolvedList = () => document.querySelector('#findings details.resolved');
  await until(() => resolvedList(), 'the Resolved section');
  check(!resolvedList().open, 'resolved threads start collapsed');
  check(resolvedList().textContent.includes('Pin end'), 'a resolved thread moves to Resolved');
  resolvedList().open = true;
  [...resolvedList().querySelectorAll('button.finding')]
    .find((row) => row.textContent.includes('Pin end'))
    .click();
  await until(() => ownCard(), 'the resolved thread reopened for reading');
  await send('One more thing about the end');
  click('Back to findings list');
  await until(
    () =>
      !resolvedList() &&
      [...document.querySelectorAll('#findings > button.finding')].some((row) =>
        row.textContent.includes('Pin end'),
      ),
    'a new message reopening the thread into the findings list',
  );
  click('Done');
  const remaining = document.querySelector('[aria-label="Remaining concerns"]');
  write(document.querySelector('[aria-label="Sign-off name"]'), 'Engineer');
  write(remaining, 'Nothing else');
  enter(remaining);
  await until(() => example.record.some((event) => event.type === 'sign-off'), 'Enter signing off');
  check(
    example.record.some((event) => event.type === 'coverage'),
    'coverage is recorded',
  );
  example.dispose();

  // ── The CAD spin, on a static host: each item is a thread, gone through with Back and Next.
  const spinData = {
    ...spinFixture('static-spin'),
    diff: { method: 'exact', regions: { removed: ['block'], added: ['pin'], common: [] } },
  };
  example = await createSpin(root, spinData);
  const spinWindow = () => example.windowElement;
  const spinStage = () => spinWindow().closest('#stage');
  const inWindow = (label) => button(label, spinWindow());
  const heading = () => spinWindow().querySelector('header strong').textContent;
  const said = () => [...spinWindow().querySelectorAll('.thread .said')].map((n) => n.textContent);
  check(!document.querySelector('#workspace > aside'), 'the spin has no side column');
  check(
    example.item === 'function' &&
      spinWindow().querySelector('.question').textContent === spinData.pool[0].sentence,
    'the page opens on the first item, with no opening window',
  );
  check(
    [...spinWindow().querySelectorAll('.agent-line')].some(
      (line) => !line.hidden && line.textContent.includes('Messages here reach Claude only from'),
    ),
    'a page that cannot reach the agent says so',
  );
  check(!document.querySelector('[aria-label="New thread"]'), 'no end window before the end');
  // The model opens as an x-ray of the diff, and the slider shows each side.
  const spinSlider = document.querySelector('#revbar input');
  check(spinSlider, 'the slider is over the model');
  const keyX = (label) =>
    [...document.querySelectorAll('#revbar .revkey-item')]
      .find((item) => item.textContent === label)
      ?.getBoundingClientRect().left;
  const sliderX = spinSlider.getBoundingClientRect().left;
  check(
    keyX('removed') < sliderX && keyX('added') > sliderX,
    'removed is on the Rev A side, added on the Rev B side',
  );
  const blockPart = example.model.find('block');
  const pinPart = example.model.find('pin');
  check(blockPart.visible && pinPart.visible, 'both kinds of region show at the middle');
  spinSlider.value = '0';
  spinSlider.dispatchEvent(new Event('input'));
  check(blockPart.visible && !pinPart.visible, 'at Rev A only what Rev A has is shown');
  spinSlider.value = '0.75';
  spinSlider.dispatchEvent(new Event('input'));
  check(
    blockPart.style().opacity === 0.25 && pinPart.style().opacity === 0.75,
    'the slider fades the removed regions out and the added regions in',
  );
  spinSlider.value = '0.5';
  spinSlider.dispatchEvent(new Event('input'));
  const titles = () =>
    [
      ...document.querySelectorAll('.threads-panel .thread-list button.thread-open .thread-title'),
    ].map((n) => n.textContent);
  click('Threads');
  check(
    ['function', 'material', 'pin fit', 'lead-in'].every((name) => titles().includes(name)),
    'Threads lists every item before any answer',
  );
  click('Threads');
  check(!document.querySelector('[aria-label="New thread"]'), 'no end window while a turn is open');
  // The window stays clear of the slider, can be dragged, and a double-click puts it back.
  const bar = document.querySelector('#revbar').getBoundingClientRect();
  const clear = (box) =>
    box.bottom <= bar.top ||
    box.top >= bar.bottom ||
    box.right <= bar.left ||
    box.left >= bar.right;
  check(clear(spinWindow().getBoundingClientRect()), 'the window does not cover the slider');
  // The assembly tree: one row for the part, holding both revisions and the diff, its eye hiding
  // them all over any style.
  const tree = spinStage().querySelector('.parts-tree');
  check(tree, 'the spin has an assembly tree');
  const rows = [...tree.querySelectorAll(':scope > ul > li > .parts-tree-row')];
  const partRow = rows[0];
  check(
    rows.length === 2 &&
      partRow.querySelector('.parts-tree-name').textContent === 'Block and pin spin' &&
      rows[1].querySelector('.parts-tree-name').textContent === 'clash',
    'the revisions and the diff are one row, named for the part, then the clash group',
  );
  partRow.querySelector('[aria-label="Hide Block and pin spin"]').click();
  check(
    blockPart.hidden && pinPart.hidden && !blockPart.visible,
    'the eye hides both revisions and the diff whatever the slider shows',
  );
  check(!tree.querySelector('.parts-tree-all').hidden, 'Show all appears once something is hidden');
  tree.querySelector('.parts-tree-all').click();
  check(!blockPart.hidden && !pinPart.hidden, 'Show all shows every part again');
  tree.querySelector('.parts-tree-name').click();
  check(
    tree.querySelector('.parts-tree-row').getAttribute('aria-current') === 'true',
    'a row clicked is the current one',
  );
  // The ruler's window opens just below the view cube, and its header drags it.
  spinStage().querySelector('[aria-label="Measure surfaces"]').click();
  const ruler = spinStage().querySelector('.golf-inspection');
  const cube = spinStage()
    .querySelector('[aria-label="Measure surfaces"]')
    .closest('.golf-view-cube')
    .getBoundingClientRect();
  const opened = ruler.getBoundingClientRect();
  check(
    opened.top >= cube.bottom &&
      opened.top - cube.bottom < 24 &&
      Math.abs(opened.right - cube.right) < 2,
    'the measurement window opens just below the view cube',
  );
  const grip = ruler.querySelector('.golf-inspection-header');
  const gripBox = grip.getBoundingClientRect();
  const drag = (type, dx, dy) =>
    grip.dispatchEvent(
      new PointerEvent(type, {
        bubbles: true,
        button: 0,
        pointerId: 7,
        clientX: gripBox.left + 20 + dx,
        clientY: gripBox.top + 6 + dy,
      }),
    );
  drag('pointerdown', 0, 0);
  drag('pointermove', -60, 40);
  drag('pointerup', -60, 40);
  const dragged = ruler.getBoundingClientRect();
  check(
    Math.abs(dragged.left - opened.left + 60) < 2 && Math.abs(dragged.top - opened.top - 40) < 2,
    'the measurement window moves with its header',
  );
  spinStage().querySelector('[aria-label="Measure surfaces"]').click();
  // The menus sit at the bottom left and open upward; the window starts clear of them.
  const stageBox = spinStage().getBoundingClientRect();
  const menus = spinStage().querySelector('.stage-buttons').getBoundingClientRect();
  check(
    stageBox.bottom - menus.bottom < 24 && menus.left - stageBox.left < 24,
    'Threads and Record are at the bottom left',
  );
  const windowBox = spinWindow().getBoundingClientRect();
  check(
    windowBox.bottom <= menus.top || windowBox.left >= menus.right,
    'the window starts clear of the menus',
  );
  if (spinStage().querySelector('.threads-panel').hidden) click('Threads');
  const menuPanel = spinStage().querySelector('.threads-panel').getBoundingClientRect();
  check(Math.abs(menuPanel.bottom - menus.top) < 16, 'a menu opens upward from its button');
  click('Threads');
  const header = spinWindow().querySelector('header');
  const at = header.getBoundingClientRect();
  const start = spinWindow().getBoundingClientRect();
  header.dispatchEvent(
    new PointerEvent('pointerdown', {
      bubbles: true,
      button: 0,
      clientX: at.left + 10,
      clientY: at.top + 5,
    }),
  );
  dispatchEvent(new PointerEvent('pointermove', { clientX: at.left + 130, clientY: at.top - 395 }));
  dispatchEvent(new PointerEvent('pointerup', { clientX: at.left + 130, clientY: at.top - 395 }));
  await until(
    () => Math.abs(spinWindow().getBoundingClientRect().left - start.left - 120) < 2,
    'the dragged window position',
  );
  const moved = spinWindow().getBoundingClientRect();
  check(Math.abs(moved.left - start.left - 120) < 2, 'the window moves with its header');
  check(clear(moved), 'a dragged window stays clear of the slider');
  // A face pointed at goes with the reply, and the selection clears.
  example.pointing.toggle({ part: 'pin', face: pinPart.faceIds[0] });
  check(
    spinWindow().querySelector('.selnote').textContent.startsWith('1 face lit'),
    'the window counts the lit faces',
  );
  // A message, sent with Enter, stays in the item's thread with the lit faces; nothing moves on.
  const message = () => spinWindow().querySelector('[aria-label="Message"]');
  check(!spinWindow().querySelector('.answer-row'), 'an item has no answer buttons');
  write(message(), 'It locates the block');
  enter(message());
  await until(() => said().includes('It locates the block'), 'the message in the thread');
  check(example.item === 'function', 'a message does not move on');
  check(
    example.record.some(
      (e) => e.type === 'thread-message' && e.text === 'It locates the block' && e.n === 1,
    ),
    'the message is recorded',
  );
  check(!example.pointing.list().length, 'sending clears the lit faces');
  check(
    example.threads.docs.get(example.turns()[0].id) &&
      example.record.some((e) => e.type === 'thread-message'),
    'the item is a thread once written in',
  );
  // Next goes to the next item, where the window was left.
  inWindow('Next').click();
  await until(() => example.item === 'process', 'Next');
  check(
    Math.abs(spinWindow().getBoundingClientRect().left - moved.left) < 2,
    'the next item opens where the window was left',
  );
  spinWindow()
    .querySelector('header')
    .dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
  await until(
    () => Math.abs(spinWindow().getBoundingClientRect().left - start.left) < 2,
    'the restored window position',
  );
  check(
    Math.abs(spinWindow().getBoundingClientRect().left - start.left) < 2,
    'a double-click puts the window back',
  );
  // Resolve closes an item with nothing written in it.
  click('Resolve', spinWindow());
  await until(
    () => [...spinWindow().querySelectorAll('button')].some((b) => b.textContent === 'Reopen'),
    'an item resolved with nothing written',
  );
  inWindow('Next').click();
  await until(() => example.item === 'fit', 'the finding');
  check(
    [...spinWindow().querySelectorAll('.row button')].map((b) => b.textContent).join('|') ===
      'Send|Ask for a change|Resolve',
    'a finding offers Send, Ask for a change and Resolve',
  );
  // Send writes in the thread and stays; the thread keeps the camera it had then.
  example.viewer.camera.target = [3, 4, 5];
  write(message(), 'Is a press fit needed?');
  click('Send', spinWindow());
  await until(() => said().includes('Is a press fit needed?'), 'the message sent');
  check(example.item === 'fit', 'Send stays on the item');
  click('Resolve', spinWindow());
  await until(
    () => [...spinWindow().querySelectorAll('button')].some((b) => b.textContent === 'Reopen'),
    'the item resolved',
  );
  check(
    example.record.some((e) => e.type === 'thread-resolved'),
    'resolving is recorded',
  );
  inWindow('Next').click();
  await until(() => example.item === 'chamfer', 'Next to the last item');
  inWindow('Back').click();
  await until(() => example.item === 'fit', 'Back');
  check(heading() === 'pin fit', 'Back opens the item before, named by its label');
  const headed = (label) =>
    [...spinWindow().querySelectorAll('header button')].some((b) => b.textContent === label);
  // Threads: every item, each opening its thread; a resolved one under Closed.
  document.querySelector('.threads-button').click();
  const threadsPanel = document.querySelector('.threads-panel');
  check(
    [...threadsPanel.querySelectorAll(':scope > .eyebrow')].map((n) => n.textContent).join('|') ===
      'Agent threads|User threads',
    'Threads groups agent and user threads',
  );
  check(
    !/Turn \d/.test(threadsPanel.textContent),
    'threads are named by their labels, not turn numbers',
  );
  const row = (name) =>
    [...threadsPanel.querySelectorAll('button.thread-open')].find(
      (b) => b.querySelector('.thread-title').textContent === name,
    );
  threadsPanel.querySelector('details.closed-threads').open = true;
  check(
    row('function').textContent.includes('Discussed') &&
      row('lead-in').textContent.includes('Opened') &&
      row('pin fit').closest('details.closed-threads') &&
      row('pin fit').getAttribute('aria-current') === 'true',
    'each item says how far it has gone, a resolved one is Closed, and the one showing is current',
  );
  row('function').click();
  await until(() => example.item === 'function', 'an item opened from Threads');
  check(!headed('Back') && headed('Next'), 'the first item has Next and no Back');
  check(!document.querySelector('.threads-panel').hidden, 'opening a thread keeps the panel open');
  document.querySelector('.threads-button').click();
  check(
    !/Face\(/.test(
      [...document.querySelectorAll('.spin-window, .stage-panel')]
        .map((n) => n.textContent)
        .join(' '),
    ),
    'no face ids in the window, its header or the record',
  );
  // Reload resumes on the item showing, and an item opens with the camera of its first message.
  example.dispose();
  example = await createSpin(root, spinData);
  await until(() => example.item === 'function', 'the resumed item');
  await example.openItem('fit');
  check(
    example.viewer.camera.target.toArray().every((v, i) => Math.abs(v - [3, 4, 5][i]) < 1e-6),
    'an item keeps its camera',
  );
  // Next after the last item opens the end.
  await example.openItem('chamfer');
  inWindow('Next').click();
  await until(() => document.querySelector('[aria-label="New thread"]'), 'the end');
  // An item opened from the end is where a reload resumes.
  await example.openItem('chamfer');
  example.dispose();
  example = await createSpin(root, spinData);
  await until(
    () => example.item === 'chamfer' && !example.state.ended,
    'the item opened from the end',
  );
  inWindow('Next').click();
  await until(() => document.querySelector('[aria-label="New thread"]'), 'the end again');
  check(
    spinWindow().textContent.includes('right-click a face'),
    'the end offers a thread, or a right-click on a face',
  );
  check(!document.querySelector('[aria-label="Sign-off name"]'), 'there is no sign-off');
  // Record and Threads: one open at a time.
  document.querySelector('.record-button').click();
  const coverageText = document.querySelector(
    '.record-panel:not(.threads-panel) .coverage',
  ).textContent;
  check(
    coverageText.includes('Resolved') &&
      coverageText.includes('pin fit') &&
      coverageText.includes('material'),
    'coverage lists what was resolved, written in or not',
  );
  check(
    coverageText.includes('Opened, nothing written') && coverageText.includes('lead-in'),
    'and what was opened with nothing written',
  );
  check(
    !/STEP/.test(document.querySelector('.record-panel').textContent),
    'the record offers no STEP files',
  );
  document.querySelector('.threads-button').click();
  check(
    document.querySelector('.record-panel:not(.threads-panel)').hidden &&
      !document.querySelector('.threads-panel').hidden,
    'opening Threads closes Record',
  );
  document.querySelector('.threads-button').click();
  // A general thread, answered on the page.
  const general = document.querySelector('[aria-label="New thread"]');
  write(general, 'What finish is the pin?');
  enter(general);
  await until(
    () => /Claude can.t reply/.test(spinWindow().textContent),
    'the general thread saved without Claude',
  );
  document.querySelector('.threads-button').click();
  check(
    [...document.querySelectorAll('.threads-panel .thread-list button.thread-open')].some((b) =>
      b.textContent.startsWith('What finish is the pin?'),
    ),
    'Threads lists the general thread',
  );
  click('Resolve', spinWindow());
  await until(
    () =>
      [
        ...document.querySelectorAll('.threads-panel details.closed-threads button.thread-open'),
      ].some((b) => b.textContent.includes('What finish is the pin?')),
    'the resolved thread under Closed',
  );
  document.querySelector('.threads-button').click();
  // A new spin starts again on the first item.
  document.querySelector('.record-button').click();
  click('New spin', document.querySelector('.record-panel:not(.threads-panel)'));
  await until(() => example.item === 'function' && !example.turns().length, 'a new spin');
  // A right-click on a face opens a comment pinned to it, named without its id.
  const canvas = document.querySelector('#stage canvas');
  const box = canvas.getBoundingClientRect();
  const centre = example.viewer.screenPosition(example.model.find('pin').centre());
  const press = (type) =>
    canvas.dispatchEvent(
      new PointerEvent(type, {
        bubbles: true,
        button: 2,
        clientX: box.left + centre.x,
        clientY: box.top + centre.y,
      }),
    );
  // With the ruler on, a click is the ruler's: it lights nothing in the page's colour.
  const rulerButton = canvas.closest('#stage').querySelector('[aria-label="Measure surfaces"]');
  rulerButton.click();
  const leftClick = (type) =>
    canvas.dispatchEvent(
      new PointerEvent(type, {
        bubbles: true,
        button: 0,
        clientX: box.left + centre.x,
        clientY: box.top + centre.y,
      }),
    );
  leftClick('pointerdown');
  leftClick('pointerup');
  check(example.pointing.list().length === 0, 'a click while measuring does not light a face');
  rulerButton.click();
  // With faces lit, a right-click comments on them all.
  const pinIds = example.model.find('pin').faceIds;
  example.pointing.toggle({ part: 'pin', face: pinIds[0] });
  example.pointing.toggle({ part: 'pin', face: pinIds[1] });
  press('pointerdown');
  press('pointerup');
  await until(() => document.querySelector('.comment-window'), 'the comment window');
  const commentWindow = document.querySelector('.comment-window');
  check(/ and \d+ more/.test(commentWindow.textContent), 'the comment window counts the lit faces');
  check(
    !/Face\(/.test(commentWindow.textContent),
    'the comment window names the face without its id',
  );
  const commentBox = commentWindow.querySelector('[aria-label="Comment"]');
  write(commentBox, 'Is this face ground?');
  enter(commentBox);
  await until(
    () =>
      commentWindow.textContent.includes('Claude can’t reply') ||
      commentWindow.textContent.includes("Claude can't reply"),
    'the comment saved without Claude',
  );
  check(example.comments().length === 1, 'the comment is a thread of this spin');
  const about = example.comments()[0].faces.map((f) => f.face);
  check(
    about.length >= 2 && [pinIds[0], pinIds[1]].every((id) => about.includes(id)),
    'the comment is about every face lit when it was opened',
  );
  const pinFaces = example.model.find('pin').faceIds;
  const blockFaces = example.model.find('block').faceIds;
  example.dispose();
  // A face lit on a revision stays lit on the diff region it lies on when the slider shows the diff.
  // Here the block is the part and the pin a removed region whose first face lies on the block's,
  // and whose second lies on two of the block's faces on one surface, as a mesh diff gives it.
  const twinData = {
    ...spinFixture('twin-spin'),
    parts: { before: 'block', after: 'block' },
    diff: {
      method: 'exact',
      regions: { removed: ['pin'], added: [], common: [] },
      faces: {
        pin: {
          [pinFaces[0]]: { block: [blockFaces[0]] },
          [pinFaces[1]]: { block: [blockFaces[1], blockFaces[2]] },
        },
      },
    },
    pool: [
      {
        id: 'face',
        kind: 'finding',
        sentence: 'Is this face ground?',
        part: 'block',
        faces: [blockFaces[0]],
        label: 'face',
      },
      {
        id: 'other',
        kind: 'finding',
        sentence: 'Is the other side ground?',
        part: 'block',
        faces: [],
        label: 'other',
      },
    ],
  };
  example = await createSpin(root, twinData);
  await until(() => example.item === 'face', 'the turn on a face');
  check(
    example.model.find('pin').visible && !example.model.find('block').visible,
    'with the face map, a turn keeps the diff on screen',
  );
  check(!document.querySelector('.parts-box'), 'the spin has no parts list');
  const twin = () => example.model.find('pin').faces([pinFaces[0]]).style();
  check(
    String(twin().color).toLowerCase() === '#287da8',
    'the turn’s face is lit on the region it lies on',
  );
  const under = () =>
    String(example.model.find('block').faces([blockFaces[0]]).style().color).toLowerCase();
  check(under() !== '#287da8', 'and not on the revision under it, where the two would fight');
  const twinSlider = document.querySelector('#revbar input');
  const slideTo = (value) => {
    twinSlider.value = String(value);
    twinSlider.dispatchEvent(new Event('input'));
  };
  slideTo(0.25);
  check(String(twin().color).toLowerCase() === '#287da8', 'moving the slider keeps the face lit');
  slideTo(0.9);
  check(
    twin().opacity === 1 && twin().visible === true,
    'a face a thread is about stays whole however faint its region is',
  );
  // Picking: a region's faces from a quarter opacity up, and a lit face however faint.
  const pickAt = example.viewer.pickAt.bind(example.viewer);
  const regionHit = (id) => [
    { kind: 'face', instance: example.model.find('pin').path, id, point: [0, 0, 0] },
  ];
  example.viewer.pickAt = () => regionHit(pinFaces[0]);
  slideTo(1);
  check(
    example.pointAt({ clientX: 0, clientY: 0 })?.face === blockFaces[0],
    'a lit face is clickable at no opacity',
  );
  example.viewer.pickAt = () => regionHit(pinFaces[1]);
  slideTo(0.5);
  check(
    example.pointAt({ clientX: 0, clientY: 0 })?.face === blockFaces[1],
    'a region face is clickable at half opacity',
  );
  slideTo(0.8);
  check(example.pointAt({ clientX: 0, clientY: 0 }) === null, 'and not below a quarter opacity');
  example.viewer.pickAt = pickAt;
  example.pointing.toggle({ part: 'block', face: blockFaces[0] });
  check(
    String(twin().color).toLowerCase() === example.pointing.colour,
    'a pointed face is lit on the region too',
  );
  check(under() !== example.pointing.colour, 'a pointed face is lit on the region alone');
  example.pointing.toggle({ part: 'block', face: blockFaces[2] });
  check(
    String(example.model.find('pin').faces([pinFaces[1]]).style().color).toLowerCase() ===
      example.pointing.colour,
    'a region face on two faces of one surface is lit by either',
  );
  example.dispose();
  // One part with no diff, its revisions named by the data, and a turn with its own answers.
  const single = {
    ...spinFixture('single-spin'),
    parts: { before: 'block', after: 'block' },
    labels: { before: '2023', after: 'Rev 008' },
    pool: [
      {
        id: 'fit',
        kind: 'finding',
        sentence: 'Do the pins still fit the block?',
        part: 'block',
        faces: [blockFaces[0]],
        label: 'fit',
        choices: ['It fits', { label: 'It clashed', means: 'no' }, 'Not sure'],
      },
    ],
  };
  // A wide stage opens Threads at once, and the window starts beside it.
  root.style.width = '1600px';
  example = await createSpin(root, single);
  const wideStage = () => spinWindow().closest('#stage');
  check(!wideStage().querySelector('.threads-panel').hidden, 'Threads starts open on a wide stage');
  check(!document.querySelector('#revbar'), 'a spin with no diff has no revision slider');
  await until(() => example.item === 'fit', 'the item');
  check(
    spinWindow().getBoundingClientRect().left >=
      wideStage().querySelector('.threads-panel').getBoundingClientRect().right,
    'the window opens beside the open Threads menu',
  );
  check(!headed('Back') && headed('Next'), 'a spin of one item has Next, to the end, and no Back');
  example.dispose();
  root.style.width = '';
  // A clash is not a row of the tree: it shows while either body it lies between does.
  example = await createSpin(root, {
    ...spinFixture('clash-spin'),
    parts: { before: 'block', after: 'block' },
    pool: [
      // The page opens on this item, which draws the block alone.
      {
        id: 'block-face',
        kind: 'question',
        sentence: 'Is this the block?',
        part: 'block',
        faces: [],
        label: 'block',
        visual: { kind: 'light' },
      },
      {
        id: 'pin-clash',
        kind: 'finding',
        sentence: 'Does the pin still fit the block?',
        part: 'block',
        faces: [],
        label: 'pin clash',
        visual: { kind: 'clash', name: 'clash', between: ['block', 'pin'] },
      },
    ],
  });
  const clashTree = spinWindow().closest('#stage').querySelector('.parts-tree');
  const treeNames = () =>
    [...clashTree.querySelectorAll('.parts-tree-name')].map((n) => n.firstChild.textContent);
  check(
    treeNames().includes('pin') && !treeNames().some((name) => name.startsWith('clash')),
    'the carried part is a row of the tree and the clash is not',
  );
  const eye = (name, label) => clashTree.querySelector(`[aria-label="${label} ${name}"]`);
  const clashRegion = example.model.find('clash[0]');
  const carried = example.model.find('pin');
  // The view hides the carried part; the tree says so, and its eye draws it over the view.
  check(eye('pin', 'Show') && !carried.visible, 'the tree shows a part the view hides as hidden');
  eye('pin', 'Show').click();
  check(carried.visible && eye('pin', 'Hide'), 'the eye draws a part the view hid');
  eye('pin', 'Hide').click();
  check(!carried.visible && !clashRegion.hidden, 'a clash shows while one of its bodies does');
  eye('Block and pin spin', 'Hide').click();
  check(clashRegion.hidden, 'a clash hides with both its bodies');
  eye('pin', 'Show').click();
  check(carried.visible && !clashRegion.hidden, 'a clash shows again with either body');
  clashTree.querySelector('.parts-tree-all').click();
  check(
    !carried.visible && !carried.shown && eye('pin', 'Show'),
    'Back to the view drops what the tree changed',
  );
  example.dispose();
  // A clash the run lists is not a row either, though no item draws it.
  example = await createSpin(root, {
    ...spinFixture('listed-clash'),
    clashes: [{ name: 'clash', parts: ['clash[0]'] }],
  });
  const listed = [...spinStage().querySelectorAll('.parts-tree .parts-tree-name')].map(
    (n) => n.firstChild.textContent,
  );
  check(
    listed.length &&
      !listed.some((name) => name.startsWith('clash')) &&
      !example.model.find('clash[0]').hidden,
    'a clash the run showed is kept out of the tree and drawn',
  );
  example.dispose();
  example = await createSpin(root, { ...twinData, labels: { before: '2023', after: 'Rev 008' } });
  const named = document.querySelector('#revbar .revrange');
  check(
    named.textContent.startsWith('2023') && named.textContent.endsWith('Rev 008'),
    'the slider names the revisions from the data',
  );
  example.dispose();
  // On a narrow stage the bar is two even rows inside the stage: the revision slider between its
  // keys, then what both have.
  root.style.width = '480px';
  example = await createSpin(root, {
    ...twinData,
    labels: { before: 'Unaltered', after: 'Altered V23.4' },
  });
  await until(() => {
    const bar = document.querySelector('#revbar').getBoundingClientRect();
    const row = document.querySelector('#revbar .revrange:not(.revboth)').getBoundingClientRect();
    return (
      bar.width > 0 &&
      document.querySelector('#revbar .revboth').getBoundingClientRect().top >= row.bottom
    );
  }, 'the narrow revision bar layout');
  const narrowBar = document.querySelector('#revbar').getBoundingClientRect();
  const narrowStage = document.querySelector('#stage').getBoundingClientRect();
  const revRow = document.querySelector('#revbar .revrange:not(.revboth)').getBoundingClientRect();
  const bothRow = document.querySelector('#revbar .revboth').getBoundingClientRect();
  check(
    narrowBar.left >= narrowStage.left && narrowBar.right <= narrowStage.right,
    'the bar stays inside a narrow stage',
  );
  check(bothRow.top >= revRow.bottom, 'what both have sits on its own row');
  check(
    Math.abs(bothRow.left - narrowBar.left) < 24 && Math.abs(bothRow.right - narrowBar.right) < 24,
    'the second row runs the width of the bar',
  );
  example.dispose();
  root.style.width = '';
  // The edge and axis visuals, drawn from the run's points in the viewer's overlay.
  const visuals = {
    ...spinFixture('visual-spin'),
    pool: [
      {
        id: 'axis',
        kind: 'finding',
        sentence: 'Do the drill exits line up with the pin?',
        part: 'pin',
        faces: [],
        label: 'drill exits',
        visual: { kind: 'axis', axes: [{ from: [0, 0, 0], to: [0, 0, 5], label: 'pin axis' }] },
      },
      {
        id: 'edge',
        kind: 'finding',
        sentence: 'Is the lip too thin to machine?',
        part: 'pin',
        faces: [],
        label: 'lip',
        visual: {
          kind: 'edge',
          label: 'knife edge',
          paths: [
            [
              [0, 0, 0],
              [5, 0, 0],
              [5, 5, 0],
            ],
          ],
        },
      },
    ],
  };
  example = await createSpin(root, visuals);
  const overlays = [];
  const setOverlay = example.viewer.setOverlay.bind(example.viewer);
  example.viewer.setOverlay = (name, shapes) => {
    overlays.push(shapes);
    return setOverlay(name, shapes);
  };
  const drawnLabel = (text) => overlays.some((s) => s?.some((shape) => shape.text === text));
  await example.openItem(example.item);
  await until(() => drawnLabel('pin axis'), 'the axis');
  check(
    spinWindow().querySelector('.key').textContent.includes('pin axis'),
    'the key names the axis',
  );
  inWindow('Next').click();
  await until(() => drawnLabel('knife edge'), 'the edge');
  check(
    spinWindow().querySelector('.key').textContent.includes('knife edge'),
    'the key names the edge',
  );
  example.dispose();

  // ── A review published without `comments`: a snapshot. Answers are kept in the artifact's
  // database, and nothing is sent to the agent.
  {
    const snapshot = artifact();
    delete snapshot.handles.comments;
    globalThis.claude = { use: snapshot.use };
    example = await createReview(root, fixture('snapshot-test'));
    await until(() => example.current?.id === 'function' && answer(), 'the snapshot review');
    check(
      document.querySelector('#status').textContent.includes('Copy messages back to your agent'),
      'a snapshot asks the reader to copy messages to the agent',
    );
    write(answer(), 'Locates the block');
    click('Save answer');
    await until(() => example.current?.id === 'locating');
    click('Yes');
    await until(() => snapshot.docs.has('answers/locating'), 'the answers saved in the database');
    check(snapshot.notices.length === 0, 'a snapshot sends nothing to the agent');
    check(!document.querySelector('#send-again'), 'a snapshot offers no Send to Claude');
    example.dispose();
  }

  // ── The review on an artifact host.
  const host = artifact();
  globalThis.claude = { use: host.use };
  await occurrenceTree(root, 'hosted-occurrences');
  await reviewChoices(root, 'hosted-review-choices', host);
  host.notices.length = 0;
  const hosted = fixture('hosted-test');
  await host.db.doc('reviews/hosted-test').set({ evidence: 'The run measured this geometry' });
  example = await createReview(root, hosted);
  await until(() => example.current?.id === 'function' && answer());
  write(answer(), 'Locates the block');
  click('Save answer');
  await until(() => example.current?.id === 'locating');
  check(host.notices.length === 0, 'partial opening answers do not notify');
  example.dispose();
  example = await createReview(root, hosted);
  check(example.current?.id === 'locating', 'reload resumes the unfinished opening set');
  click('Yes');
  await until(() => host.notices.length === 1 && document.querySelector('button.finding'));
  check(
    host.notices[0].text === 'Reply with "." only. Changed: answers/function, answers/locating',
    'the opening notice names every answer and nothing else',
  );
  await openFinding(example);
  write(answer(), 'Maintain the shaft clearance');
  click('Save answer');
  await until(() => host.notices.length === 2);
  await send('What clearance did you measure?');
  await until(() => host.notices.length === 3);
  check(
    host.notices.slice(1).every((notice) => notice.threadId === 'wake-thread'),
    'all notifications reuse one comment thread',
  );
  check(host.docs.get('threads/fit')?.kind === 'item', 'an item thread is recorded for the list');
  await host.db.doc('threads/fit/entries/002').set({
    n: 2,
    by: 'claude',
    at: new Date().toISOString(),
    text: 'The fixture measurement is in the saved run.',
    faces: [],
  });
  await until(
    () => texts().includes('The fixture measurement is in the saved run.'),
    'the agent reply',
  );
  check(host.notices.length === 3, 'a database reply appears without a new notification');
  // An agent's thread, with the agent's title.
  await host.db.doc('threads/a-check').set({
    kind: 'agent',
    title: 'Check the pin top',
    titleBy: 'claude',
    anchor: { part: 'pin', face: example.model.find('pin').faceIds[0] },
    openedAt: new Date().toISOString(),
    openedBy: 'claude',
  });
  await host.db.doc('threads/a-check/entries/001').set({
    n: 1,
    by: 'claude',
    at: new Date().toISOString(),
    text: 'Is the top face a datum?',
  });
  click('Back to findings list');
  await until(
    () =>
      [...document.querySelectorAll('#findings button.finding')].some(
        (n) =>
          n.textContent.includes('Claude') &&
          n.textContent.includes('Check the pin top') &&
          n.textContent.includes('New reply'),
      ),
    'the agent thread in the findings list, with an unread reply',
  );
  click('Download record');
  await until(() => host.downloads.length === 1);
  check(
    JSON.parse(await host.downloads[0].data.text()).review === 'hosted-test',
    'record downloads use the host',
  );
  click('Download before STEP');
  await until(() => host.downloads.length === 2);
  check(
    host.downloads[1].filename === 'hosted-test-before.step' &&
      (await host.downloads[1].data.text()).startsWith('ISO-10303-21'),
    'STEP files kept as text are saved as STEP',
  );
  await openFinding(example);
  click('Request proposal');
  await until(() => host.docs.has('requests/fit') && host.notices.length === 4);
  check(
    host.docs.get('threads/agent-wake').commentThread === 'wake-thread',
    'the shared notification thread is kept',
  );
  example.dispose();
  example = await createReview(root, hosted);
  check(
    document.querySelector('button.finding'),
    'saved opening answers skip to findings after reload',
  );
  check(host.notices.length === 4, 'reload does not resend the opening notice');
  example.dispose();
  // Another browser, with every opening answer already saved, sends nothing on opening.
  localStorage.clear();
  example = await createReview(root, hosted);
  await until(() => document.querySelector('button.finding'));
  check(host.notices.length === 4, 'a second browser does not announce the opening set again');
  example.dispose();

  // ── A spin on an artifact host: a message in an item's thread goes to the reviewing agent from
  // the key press; one the host refuses as too late after it waits on a button.
  {
    const before = host.notices.length;
    host.refusals.push('claude_unavailable');
    example = await createSpin(root, spinFixture('hosted-thread'));
    await until(() => example.item === 'function', 'the first item');
    const box = example.windowElement.querySelector('[aria-label="Message"]');
    write(box, 'It locates the block');
    enter(box);
    const again = () => document.querySelector('#send-again');
    await until(again, 'the Send to Claude button');
    check(host.notices.length === before, 'a refused notice is not sent');
    const recordKey = `golf:hosted-thread:${location.pathname.replace(/index\.html$/, '')}:spin:${fixtureFingerprint}`;
    const waiting = JSON.parse(localStorage.getItem(recordKey)).waiting;
    check(waiting.length === 1 && waiting[0].thread === 'agent-wake', 'the failed notice is saved');
    example.dispose();
    example = await createSpin(root, spinFixture('hosted-thread'));
    await until(() => again() && !again().disabled, 'the restored retry button');
    check(
      again() && !again().disabled && host.notices.length === before,
      'reload restores a retry without sending',
    );
    again().click();
    await until(
      () => host.notices.length === before + 1 && !again(),
      'the restored notice is sent',
    );
    check(host.notices.at(-1).threadId === 'wake-thread', 'the saved comment thread is reused');
    check(
      JSON.parse(localStorage.getItem(recordKey)).waiting.length === 0,
      'the successful notice is removed',
    );
    check(
      /Changed: threads\/turn-\S+-function\/entries\/001$/.test(host.notices.at(-1).text),
      `the notice names the message: ${host.notices.at(-1).text}`,
    );
    check(!again(), 'the button goes once it has sent');
    example.dispose();
    host.prompts.length = 0;
  }

  // A header retry removes successes and keeps every failure, including its saved payload.
  {
    const page = await openPage(
      root,
      {
        id: 'mixed-retry',
        fingerprint: fixtureFingerprint,
        title: 'Retries',
        model: '/assembly.golf-transfer',
      },
      { workflow: 'review', sections: '' },
    );
    const before = host.notices.length;
    host.refusals.push('claude_unavailable', 'claude_unavailable');
    await page.channel.notify('one', root, 'Thread: first #1\nFirst message');
    await page.channel.notify('two', root, 'Thread: second #1\nSecond message');
    const again = () => root.querySelector('#send-again');
    host.refusals.push(null, 'claude_unavailable');
    again().click();
    await until(
      () => again() && !again().disabled && host.notices.length === before + 1,
      'one notice succeeds and the other remains',
    );
    check(
      page.waitingNotices.length === 1 && page.waitingNotices[0].message.includes('Second message'),
      'only the failed notice remains waiting',
    );
    again().click();
    await until(
      () => !again() && host.notices.length === before + 2,
      'the remaining notice succeeds',
    );
    check(
      host.notices.slice(before).filter((n) => n.text.includes('threads/first/entries/001'))
        .length === 1,
      'a successful notice is not retried',
    );
    const put = Storage.prototype.setItem;
    Storage.prototype.setItem = function (key, value) {
      if (
        key ===
        `golf:mixed-retry:${location.pathname.replace(/index\.html$/, '')}:review:${fixtureFingerprint}`
      )
        throw new DOMException('Full storage', 'QuotaExceededError');
      return put.call(this, key, value);
    };
    try {
      host.refusals.push('claude_unavailable');
      const result = await page.channel.notify('three', root, 'Thread: third #1\nThird message');
      check(
        result.status.includes('this visit only') && page.waitingNotices.length === 1 && again(),
        'a failed save reports that the waiting notice is only in memory and keeps retry available',
      );
    } finally {
      Storage.prototype.setItem = put;
    }
    again().click();
    await until(
      () => !again() && host.notices.length === before + 3,
      'the notice can be sent after a storage failure',
    );
    page.dispose();
  }

  // A send waiting for identity keeps the faces selected at its own click.
  {
    example = await createSpin(root, spinFixture('slow-identity'));
    const identity = host.handles.user.id;
    let releaseIdentity;
    host.handles.user.id = () =>
      new Promise((resolve) => {
        releaseIdentity = () => resolve('viewer');
      });
    try {
      const face = { part: 'pin', face: example.model.find('pin').faceIds[0] };
      example.pointing.only(face);
      const box = example.windowElement.querySelector('[aria-label="Message"]');
      write(box, 'Check this face');
      enter(box);
      await until(() => releaseIdentity, 'identity lookup awaiting a response');
      await example.openItem('process');
      const later = { part: 'pin', face: example.model.find('pin').faceIds[1] };
      example.pointing.only(later);
      releaseIdentity();
      await until(
        () => [...host.docs.values()].some((d) => d.text === 'Check this face'),
        'the original message saved',
      );
      const saved = [...host.docs.values()].find((d) => d.text === 'Check this face');
      check(
        JSON.stringify(saved.faces) === JSON.stringify([face]),
        'the message keeps its original pointed face',
      );
      check(
        JSON.stringify(example.pointing.list()) === JSON.stringify([later]),
        'the later window keeps its own pointed face',
      );
    } finally {
      host.handles.user.id = identity;
      releaseIdentity?.();
      example.dispose();
    }
  }

  // ── The spin on an artifact host: each message goes to the reviewing agent, and Claude on the
  // page replies only where the agent cannot be reached.
  const hostedSpin = spinFixture('hosted-spin');
  example = await createSpin(root, hostedSpin);
  const hostedWindow = () => example.windowElement;
  await until(() => example.item === 'function', 'the first item');
  check(
    [...hostedWindow().querySelectorAll('.agent-line')].every((line) => line.hidden),
    'a page that reaches the agent does not warn',
  );
  const hostedMessage = () => hostedWindow().querySelector('[aria-label="Message"]');
  const before = host.notices.length;
  write(hostedMessage(), 'It locates the block');
  enter(hostedMessage());
  await until(() => host.notices.length === before + 1, 'the agent woken by a message');
  check(example.item === 'function', 'a message stays on its item');
  check(host.prompts.length === 0, 'Claude on the page does not reply when the agent can');
  // Ask for a change: the request is kept, and the agent is asked in the thread.
  await example.openItem('fit');
  click('Ask for a change', hostedWindow());
  await until(() => host.notices.length === before + 2, 'the change asked of the agent');
  check(host.docs.has('requests/fit'), 'the request is kept');
  click('Resolve', hostedWindow());
  const reopen = () =>
    [...hostedWindow().querySelectorAll('button')].find((b) =>
      /^(Resolve|Reopen)$/.test(b.textContent),
    )?.textContent;
  await until(() => reopen() === 'Reopen', 'the item resolved');
  const fitThread = example.turns().find((t) => t.item === 'fit').id;
  await host.db.doc(`threads/${fitThread}/entries/002`).set({
    n: 2,
    by: 'claude',
    at: new Date(Date.now() + 1000).toISOString(),
    text: 'A chamfer would do.',
    faces: [],
  });
  await until(
    () => reopen() === 'Resolve',
    'a reply opens the thread again, and the button follows',
  );
  check(
    [...hostedWindow().querySelectorAll('.thread .said')].some((n) =>
      n.textContent.includes('Please suggest a change'),
    ),
    'the request is a message in the thread',
  );
  // With no session watching the page, Claude on the page replies in the thread.
  host.can = 'no_session';
  await example.openItem('process');
  write(hostedMessage(), 'Turned from bar');
  enter(hostedMessage());
  await until(
    () =>
      [...hostedWindow().querySelectorAll('.thread .said')].some(
        (n) => n.textContent === 'The face is a cylinder; is it ground?',
      ),
    'Claude’s reply in the thread',
  );
  check(host.notices.length === before + 2, 'nothing goes to an agent that is not there');
  check(
    host.prompts.at(-1).includes(BRIEF.said),
    'Claude on the page knows what the user asked for in the chat',
  );
  host.can = 'available';
  check(host.docs.has(`sessions/${example.state.sid}`), 'the session is kept in the database');
  await example.openItem('fit');
  // Another browser resumes the same session from the database.
  const sid = example.state.sid;
  example.dispose();
  localStorage.clear();
  // A thread the agent raised about a pool item: listed with the agent's, opening on its question.
  const raisedItem = hostedSpin.pool.find((item) => item.kind === 'finding' && item.id !== 'fit');
  await host.db.doc('threads/agent-raised').set({
    kind: 'agent',
    item: raisedItem.id,
    title: 'Raised by the agent',
    titleBy: 'claude',
    anchor: { part: raisedItem.part, face: raisedItem.faces?.[0] ?? null },
    openedAt: new Date().toISOString(),
    openedBy: 'claude',
  });
  await host.db.doc('threads/agent-raised/entries/001').set({
    n: 1,
    by: 'claude',
    at: new Date().toISOString(),
    text: 'The run found this before the spin began.',
    faces: [],
  });
  example = await createSpin(root, hostedSpin);
  await until(() => example.state.sid === sid && example.item === 'fit', 'the resumed session');
  // A comment on a face: Claude answers in the window, without the acknowledgement.
  const hostedCanvas = document.querySelector('#stage canvas');
  const hostedBox = hostedCanvas.getBoundingClientRect();
  const pinCentre = example.viewer.screenPosition(example.model.find('pin').centre());
  for (const type of ['pointerdown', 'pointerup'])
    hostedCanvas.dispatchEvent(
      new PointerEvent(type, {
        bubbles: true,
        button: 2,
        clientX: hostedBox.left + pinCentre.x,
        clientY: hostedBox.top + pinCentre.y,
      }),
    );
  await until(() => document.querySelector('.comment-window'), 'the comment window');
  const hostedComment = document.querySelector('.comment-window [aria-label="Comment"]');
  write(hostedComment, 'What finish is this?');
  enter(hostedComment);
  await until(
    () =>
      document
        .querySelector('.comment-window')
        .textContent.includes('The face is a cylinder; is it ground?'),
    'Claude’s reply to the comment',
  );
  check(
    !document.querySelector('.comment-window').textContent.includes('Good point'),
    'the reply drops the acknowledgement',
  );
  // The thread the agent raised, written before this browser opened, is listed with the agent's.
  const raisedStage = hostedWindow().closest('#stage');
  const raisedPanel = raisedStage.querySelector('.threads-panel');
  if (raisedPanel.hidden) raisedStage.querySelector('.threads-button').click();
  await until(
    () =>
      [...raisedPanel.querySelectorAll('button.thread-open')].some((b) =>
        b.textContent.includes('Raised by the agent'),
      ),
    'the raised thread under Agent threads',
  );
  [...raisedPanel.querySelectorAll('button.thread-open')]
    .find((b) => b.textContent.includes('Raised by the agent'))
    .click();
  await until(
    () => hostedWindow().querySelector('.question')?.textContent === raisedItem.sentence,
    'the raised thread opening on its item’s question',
  );
  check(
    hostedWindow().textContent.includes('The run found this before the spin began.'),
    'the raised thread shows the agent’s first message',
  );
  example.dispose();
  delete globalThis.claude;
  // The complete component example reads a real golf bundle, beside the installed runtime.
  const frame = document.createElement('iframe');
  frame.src = '/dist/installed/review/components/example.html?inspect';
  frame.style.cssText = 'width:800px;height:650px';
  document.body.append(frame);
  await until(() => frame.contentWindow?.review?.model, 'the component example model');
  const page = frame.contentWindow.review;
  const sheet = frame.contentDocument;
  const added = page.diff.groups.added[0];
  const common = page.diff.groups.common[0];
  check(added && common && !added.hidden && !common.hidden, 'changes show added and common');
  check(common.style().opacity === 0.2, 'the common region is faint');
  check(!added.style().color, 'the added region has no page colour override');
  const image = await createImageBitmap(await page.viewer.capture());
  const pixels = document.createElement('canvas');
  pixels.width = image.width;
  pixels.height = image.height;
  const context = pixels.getContext('2d');
  context.drawImage(image, 0, 0);
  const rgba = context.getImageData(0, 0, image.width, image.height).data;
  let green = 0;
  for (let i = 0; i < rgba.length; i += 4)
    if (rgba[i + 1] > rgba[i] + 25 && rgba[i + 1] > rgba[i + 2] + 20) green++;
  check(green > 30, `the added model-file colour is green (${green} pixels)`);
  sheet.querySelector('[data-mode="before"]').click();
  check(!page.model.find('bodyA').hidden && added.hidden, 'Rev A shows only the earlier part');
  sheet.querySelector('[data-mode="after"]').click();
  check(!page.model.find('bodyB').hidden && added.hidden, 'Rev B shows only the later part');
  sheet.querySelector('[data-mode="changes"]').click();
  const { createDiff } = await import('/dist/installed/review/components/diff.js');
  const separate = createDiff({
    viewer: page.viewer,
    model: page.model,
    before: 'bodyA',
    after: 'bodyB',
    prefix: 'no-diff-regions',
  });
  check(
    page.model.find('bodyA').style().opacity === 0.2 &&
      page.model.find('bodyB').style().opacity === 1,
    'separate revisions show A faint beside B',
  );
  separate.show('before');
  check(
    !page.model.find('bodyA').hidden && page.model.find('bodyB').hidden,
    'separate revisions switch to A',
  );
  page.diff.show('changes');
  const cards = sheet.querySelectorAll('.component-finding');
  cards[0].click();
  await until(() => cards[0].getAttribute('aria-pressed') === 'true', 'the added-region finding');
  cards[1].click();
  await until(() => cards[1].getAttribute('aria-pressed') === 'true', 'the face finding');
  check(
    page.model.find('bodyB').faces(page.model.find('bodyB').faceIds[0]).style().color === '#a86bd9',
    'the finding highlights its selected face',
  );
  check(page.viewer.camera.direction[2] < -0.9, 'the finding selects the top view');
  sheet.querySelector('[data-mode="changes"]').click();
  check(
    common.style().opacity === 0.2 && cards[1].getAttribute('aria-pressed') === 'false',
    'changing mode restores the diff and clears the finding',
  );
  const { loadViewer } = await import('/dist/installed/review/components/viewer.js');
  const fallback = document.createElement('div');
  fallback.hidden = true;
  const warning = document.createElement('p');
  warning.hidden = true;
  // This missing model is intentional; do not report its handled error as a page failure.
  const reportError = console.error;
  const expectedErrors = [];
  let failure;
  try {
    console.error = (error, ...rest) => {
      if (error?.message === 'The requested model fingerprint is outside this bundle')
        expectedErrors.push(error);
      else reportError(error, ...rest);
    };
    failure = await loadViewer({
      stage: document.createElement('div'),
      message: warning,
      fallback,
      fingerprint: '0'.repeat(64),
    });
  } finally {
    console.error = reportError;
  }
  check(expectedErrors.length === 1, 'the missing-model fallback reported its error');
  check(
    !failure.model &&
      !fallback.hidden &&
      !warning.hidden &&
      warning.textContent.includes('The requested model fingerprint is outside this bundle'),
    'a failed load reveals the images',
  );
  page.viewer.dispose();
  frame.remove();

  // A published page keeps its structure while posts arrive through the feed.
  const { openPostedPage } = await import('/dist/page.js');
  const posts = new Map();
  const listeners = new Set();
  const fakeFeed = {
    host: 'artifact',
    resourceBase: new URL('/', location.href),
    state: { posts, catalog: { models: {}, reports: {} }, generation: 'first' },
    status: { kind: 'live', missing: false },
    projectGeometry: async () => (await fetch('/assembly.golf-transfer')).arrayBuffer(),
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
  const postedRoot = document.createElement('div');
  document.body.append(postedRoot);
  const paths = [];
  const presence = [];
  const savedSelection = new Map();
  globalThis.claude = {
    use: async (name) =>
      ({
        room: {
          presence: async (value) => {
            presence.push(value);
          },
          canSendToClaudeSession: async () => 'available',
        },
        user: { isOwner: async () => true },
        db: {
          doc: (path) => {
            paths.push(path);
            return {
              set: async (value) => {
                savedSelection.set(path, value);
              },
              delete: async () => {
                savedSelection.delete(path);
              },
            };
          },
        },
      })[name],
  };
  const options = { feed: fakeFeed, componentsBase: '/dist/installed/review/components/' };
  const review = await openPostedPage(postedRoot, 'review', options);
  posts.set('review.findings', {
    value: [{ title: '<img src=x onerror=alert(1)>', text: 'Check the edge.' }],
  });
  posts.set('review.questions', { value: ['Should this face move?'] });
  for (const listener of listeners) listener(fakeFeed, { type: 'content_posted' });
  check(
    postedRoot.textContent.includes('<img src=x onerror=alert(1)>') &&
      !postedRoot.querySelector('img') &&
      postedRoot.textContent.includes('Check the edge.') &&
      postedRoot.textContent.includes('New findings appear here') &&
      !postedRoot.textContent.includes('Should this face move?') &&
      !postedRoot.querySelector('textarea, section input, #send-again'),
    'a hosted review shows findings as text without questions or answer inputs',
  );
  posts.set('review.findings', { value: ['New finding'] });
  fakeFeed.status = { kind: 'catching-up', missing: true };
  for (const listener of listeners) listener(fakeFeed, { type: 'content_posted' });
  check(
    postedRoot.querySelector('li').textContent === 'New finding' &&
      postedRoot.querySelector('[role=status]').textContent.includes('Missing update'),
    'a new post replaces the finding and a gap reports missing updates',
  );
  fakeFeed.state.catalog_id = 'review-catalog';
  fakeFeed.state.catalog.models.pin = {
    fingerprint: 'pin-built',
    geometry: '/golf/geometry/pin.golf-transfer',
  };
  for (const listener of listeners) listener(fakeFeed, { type: 'snapshot' });
  await until(
    () => review.viewer?.models.length && review.selection,
    'the posted review selection component',
  );
  const reviewPin = review.viewer.models[0].find('pin');
  review.viewer.select(reviewPin.faces([reviewPin.faceIds[0]]));
  await until(
    () =>
      presence.some((item) => item.golf_selection?.groups.some((group) => group.faces.length)) &&
      savedSelection.has('golf_context/selection'),
    'the posted review selection',
  );
  check(
    postedRoot
      .querySelector('.selection-controls [role=status]')
      .textContent.includes('included with your next chat message') &&
      savedSelection.get('golf_context/selection').golf_selection.groups[0].faces[0].fingerprint ===
        'pin-built' &&
      postedRoot.querySelector('.golf-controls-hint')?.textContent.includes('Copy selection') &&
      paths.every((path) => ['golf_context/selection', 'golf_context/runtime'].includes(path)),
    'the review shares a selected face through presence and the owner document, not answers or threads',
  );
  review.dispose();
  await until(
    () => !savedSelection.has('golf_context/selection'),
    'selection clear on review disposal',
  );
  check(listeners.size === 0, 'the review releases its feed listener');
  delete globalThis.claude;
  fakeFeed.host = 'site';
  posts.clear();
  posts.set('spin.items', { value: [{ sentence: 'Does the bracket fit?' }] });
  const spin = await openPostedPage(postedRoot, 'spin', options);
  await until(
    () => spin.viewer?.models.length && spin.selection,
    'the posted spin selection component',
  );
  const spinPin = spin.viewer.models[0].find('pin');
  spin.viewer.select(spinPin.faces([spinPin.faceIds[0]]));
  await until(
    () =>
      postedRoot
        .querySelector('.selection-controls [role=status]')
        .textContent.includes('copy and paste into chat'),
    'Site selection status',
  );
  check(
    postedRoot.textContent.includes('Does the bracket fit?') &&
      postedRoot.querySelector('.golf-controls-hint')?.textContent.includes('Copy selection') &&
      !postedRoot.querySelector('textarea, section input, #send-again') &&
      paths.every((path) => ['golf_context/selection', 'golf_context/runtime'].includes(path)),
    'the Site spin shows posted items and a copyable selection, without answer inputs or writes',
  );
  spin.dispose();
  postedRoot.remove();
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
