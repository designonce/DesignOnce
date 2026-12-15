// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A real transfer through the artifact database and its base64 asset endpoint.
const deepFreeze = (value) => {
  if (value && typeof value === 'object') {
    for (const inner of Object.values(value)) deepFreeze(inner);
    Object.freeze(value);
  }
  return value;
};
const check = (condition, message) => {
  if (!condition) throw new Error(message);
};
const until = async (condition, message) => {
  for (let attempt = 0; attempt < 200; attempt++) {
    if (condition()) return;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  throw new Error(`Timed out: ${message}`);
};
try {
  const realFetch = window.fetch.bind(window);
  const bytes = new Uint8Array(await (await realFetch('/assembly.golf-transfer')).arrayBuffer());
  const sha256 = Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)))
    .map((byte) => byte.toString(16).padStart(2, '0'))
    .join('');
  const base64 = btoa(Array.from(bytes, (byte) => String.fromCharCode(byte)).join(''));
  const requested = [];
  let releaseOldAsset;
  window.fetch = async (input, init) => {
    if (String(input).startsWith('/_blob/')) {
      requested.push(String(input));
      if (String(input) === '/_blob/v3')
        return new Promise((resolve) => {
          releaseOldAsset = () => resolve(new Response(base64));
        });
      return new Response(base64);
    }
    if (String(input) === './event') throw new Error('Artifact viewer tried to post to the agent');
    return realFetch(input, init);
  };
  let notify;
  const presence = [];
  const contextWrites = [];
  window.claude = {
    use: async (name) => {
      if (name === 'room')
        return {
          presence: async (data) => {
            presence.push(structuredClone(data));
          },
          canSendToClaudeSession: async () => 'available',
        };
      if (name === 'user') return { isOwner: async () => true };
      check(name === 'db', 'database capability requested');
      return {
        doc(path) {
          if (path === 'golf_context/runtime')
            return {
              set: (data) => {
                window.projectAck = data.golf_runtime;
              },
            };
          if (path === 'golf_context/runtime_failure')
            return {
              set: (data) => {
                window.projectFailure = structuredClone(data);
              },
              get: async () => ({ data: () => window.projectFailure }),
            };
          check(path === 'golf_context/selection', 'owner selection path');
          return {
            set: async (data) => {
              contextWrites.push(structuredClone(data));
            },
            delete: async () => {
              contextWrites.push(null);
            },
          };
        },
        collection(collection) {
          check(collection === 'golf_sends', 'correct collection');
          return {
            orderBy(field) {
              check(field === 'order', 'records ordered by send');
              return {
                onSnapshot(next) {
                  notify = next;
                },
              };
            },
          };
        },
      };
    },
  };
  const html = await (await realFetch('/live.html')).text();
  const page = new DOMParser().parseFromString(html, 'text/html');
  page.body.querySelector('script').remove();
  document.documentElement.dataset.liveMode = 'artifact';
  document.body.replaceChildren(...page.body.children);
  await import('/live.js');
  await until(() => notify, 'database subscription');
  check(!document.querySelector('#diff-controls'), 'legacy diff controls are gone');
  let nextId = 0;
  const record = (type, data) => {
    const id = ++nextId;
    return {
      id: `test:p:${id}`,
      schema: 1,
      type,
      at: Date.now() / 1000,
      data: { ...data, progress_id: id },
    };
  };
  const thread = {
    id: 1,
    title: 'Plate',
    message: 'Built a plate',
    links: {},
    started: Date.now() / 1000,
    closed: null,
    questions: [],
    activity: [],
    presentation: {},
    version: null,
  };
  const docs = [];
  const publish = (records) => {
    const content = {
      generation: 'test',
      order: `0000000000001:${String(nextId).padStart(8, '0')}`,
      records,
    };
    docs.push({
      id: `test-${String(nextId).padStart(8, '0')}`,
      // The platform's documents are frozen, all the way down.
      data: () => deepFreeze(structuredClone(content)),
    });
    notify({ docs, docChanges: () => [], metadata: { fromCache: false } });
  };
  publish([
    record('state_changed', { threads: [], current_version: null }),
    record('thread_opened', thread),
    record('blob_registered', {
      kind: 'model',
      version: 1,
      asset: 'v1',
      bytes: bytes.length,
      sha256,
    }),
    record('activity_finished', {
      thread: 1,
      activity: {
        id: 0,
        tool: 'run',
        started: Date.now() / 1000,
        finished: Date.now() / 1000,
        version: 1,
        arguments: {},
        presentation: { view: 'iso' },
        error: false,
      },
    }),
    record('version_changed', { version: 1 }),
  ]);
  await until(() => window.live.version === 1, 'first transfer draws');
  check(requested.includes('/_blob/v1'), 'version one loaded from the artifact');
  const now = Date.now() / 1000;
  publish([
    record('blob_registered', {
      kind: 'model',
      version: 2,
      asset: 'v2',
      bytes: bytes.length,
      sha256,
    }),
    record('activity_finished', {
      thread: 1,
      activity: {
        id: 1,
        tool: 'run',
        started: now,
        finished: now,
        version: 2,
        arguments: {},
        presentation: { view: 'iso' },
        error: false,
      },
    }),
    record('version_changed', {
      version: 2,
      label: 'Wider plate',
      status: 'passed',
      parameters: { width: { from: 2, to: 3 } },
    }),
  ]);
  await until(() => window.live.version === 2, 'second version draws');
  check(requested.includes('/_blob/v2'), 'version two loaded from the artifact');
  check(
    !document.querySelector('#selection-controls').hidden,
    'selection status is beside the viewer',
  );
  const selectedPart = window.live.model.children.find((item) => item.faceIds?.length);
  check(
    selectedPart?.faceIds.some((id) => id.startsWith('Face(')),
    'the model has real face ids',
  );
  const face = selectedPart.faceIds.find((id) => id.startsWith('Face('));
  window.live.viewer.select(selectedPart.faces(face));
  await until(
    () =>
      presence.some((entry) =>
        entry.golf_selection?.groups.some((group) =>
          group.faces.some((item) => item.ids.some((pick) => pick.id === face)),
        ),
      ),
    'a real face pick reaches presence',
  );
  await until(
    () =>
      contextWrites.some((entry) =>
        entry?.golf_selection?.groups.some((group) =>
          group.faces.some((item) => item.ids.some((pick) => pick.id === face)),
        ),
      ),
    'a real face pick reaches the owner database',
  );
  window.live.viewer.addReference({
    kind: 'point',
    group: 'orange',
    model: window.live.model.name,
    at: new (await import('/dist/cinema.js')).Vec3(0, 0, 0),
  });
  await until(
    () => contextWrites.at(-1)?.golf_selection?.groups.some((group) => group.references.length),
    'a reference reaches the owner database',
  );
  const publishedReference = contextWrites
    .at(-1)
    .golf_selection.groups.flatMap((group) => group.references)[0];
  check(
    publishedReference.kind === 'point' &&
      publishedReference.artifact === undefined &&
      Array.isArray(publishedReference.at) &&
      publishedReference.at.length === 3 &&
      !('model' in publishedReference),
    'reference uses plain format 2 coordinates',
  );
  window.live.model.hidden = true;
  await until(
    () => contextWrites.at(-1)?.golf_selection?.unsupported === 1,
    'hiding an attached model updates the shared record',
  );
  window.live.model.hidden = false;
  await until(
    () => contextWrites.at(-1)?.golf_selection?.groups.some((group) => group.references.length),
    'showing the model restores its reference publication',
  );
  const shared = presence.find((entry) =>
    entry.golf_selection?.groups.some((group) =>
      group.faces.some((item) => item.ids.some((pick) => pick.id === face)),
    ),
  ).golf_selection;
  check(shared.version === 2 && shared.generation === 'test', 'selection names the shown version');
  check(
    shared.format === 5 &&
      Array.isArray(shared.sections) &&
      shared.tree?.selected === null &&
      shared.revisions === null &&
      shared.groups.some((group) =>
        group.faces.some((item) => item.part === selectedPart.part.name),
      ),
    'selection names the definition',
  );
  const sectionButton = document.querySelector('button[aria-label="Section"]');
  sectionButton.click();
  await until(
    () => presence.at(-1)?.golf_selection?.sections[0]?.on === true,
    'toolbar section reaches artifact presence',
  );
  const offset = document.querySelector('[aria-label="Section offset"]');
  offset.value = String((Number(offset.min) + Number(offset.max)) / 3);
  offset.dispatchEvent(new Event('input', { bubbles: true }));
  offset.dispatchEvent(new Event('change', { bubbles: true }));
  const movedPlane = window.live.viewer.userSectionState.plane;
  await until(
    () =>
      JSON.stringify(contextWrites.at(-1)?.golf_selection?.sections[0]?.plane) ===
      JSON.stringify(movedPlane),
    'moved section reaches the owner document',
  );
  sectionButton.click();
  await until(
    () => contextWrites.at(-1)?.golf_selection?.sections[0]?.on === false,
    'off user remains in the owner document',
  );
  check(
    JSON.stringify(contextWrites.at(-1).golf_selection.sections[0].plane) ===
      JSON.stringify(movedPlane),
    'turning off preserves the shared plane',
  );
  const treeRow = [...document.querySelectorAll('.golf-assembly-row[data-model]')].find(
    (row) => row.dataset.model === window.live.model.name,
  );
  check(treeRow, 'the saved-version page exposes its default assembly tree');
  treeRow.querySelector('.golf-assembly-name').click();
  await until(
    () => presence.at(-1)?.golf_selection?.tree?.selected?.artifact === 'models/2.golf-transfer',
    'saved-version tree selection reaches the artifact without a page adapter',
  );
  const savedTree = presence.at(-1).golf_selection.tree.selected;
  check(/^[0-9a-f]{64}$/.test(savedTree.fingerprint), 'tree identity hashes the verified transfer');
  check(
    document.querySelector('#selection-status').textContent.includes('next chat message'),
    'sharing status is visible',
  );
  check(
    document.querySelector('.golf-controls-hint')?.textContent.includes('Ctrl + C: Copy selection'),
    'copy is available',
  );
  check(
    document.querySelector('#version-list').textContent.includes('Wider plate'),
    'version labels are visible',
  );
  check(
    document.querySelector('#version-list').textContent.includes('width: 2 → 3'),
    'change summary is visible',
  );
  check(
    document.querySelector('#version-list').textContent.includes('No comparison'),
    'missing comparison is named',
  );
  document.querySelector('#version-list [data-version="1"]').click();
  await until(() => window.live.version === 1, 'manual version choice draws');
  check(!document.querySelector('#follow-versions').hidden, 'resume control is visible');
  document.querySelector('#follow-versions').click();
  await until(() => window.live.version === 2, 'follow newest resumes');
  const previous = [...document.querySelectorAll('button')].find((button) =>
    button.textContent.includes('Previous'),
  );
  check(previous && !previous.disabled, 'version navigation available');
  previous.click();
  await until(() => window.live.version === 1, 'previous version selected');
  document.querySelector('#version-list [data-version="1"]').click();
  check(document.querySelector('#connection').textContent.includes('Live'), 'page stays live');
  publish([
    record('blob_registered', {
      kind: 'model',
      version: 3,
      asset: 'v3',
      bytes: bytes.length,
      sha256,
    }),
    record('activity_finished', {
      thread: 1,
      activity: {
        id: 2,
        tool: 'run',
        started: now,
        finished: now,
        version: 3,
        arguments: {},
        presentation: {},
        error: false,
      },
    }),
  ]);
  check(window.live.version === 1, 'manual choice stays shown when new activity arrives');
  check(!document.querySelector('#follow-versions').hidden, 'follow remains paused');
  document.querySelector('#follow-versions').click();
  await until(() => releaseOldAsset, 'old model starts loading');
  check(window.live.version === 1, 'previous model remains while the new model loads');
  const replacement = {
    ...thread,
    title: 'New session',
    message: 'New plate',
    activity: [],
    version: 1,
  };
  docs.push({
    id: 'new-00000002',
    data: () => ({
      generation: 'new',
      order: '0000000000002:00000002',
      records: [
        {
          id: 'new:p:1',
          schema: 1,
          type: 'state_changed',
          data: {
            progress_id: 1,
            current_version: 1,
            threads: [replacement],
          },
        },
        {
          id: 'new:p:2',
          schema: 1,
          type: 'blob_registered',
          data: {
            kind: 'model',
            version: 1,
            asset: 'v1-new',
            bytes: bytes.length,
            sha256,
          },
        },
      ],
    }),
  });
  notify({ docs, docChanges: () => [], metadata: { fromCache: false } });
  await until(
    () => window.live.state?.threads[0]?.title === 'New session',
    'new generation is applied while the old asset is pending',
  );
  check(window.live.version !== 3, 'old model cannot be presented in the new generation');
  releaseOldAsset();
  await until(() => requested.includes('/_blob/v1-new'), 'new generation reloads version one');
  await until(
    () => document.body.textContent.includes('New session'),
    'new generation replaces the old thread',
  );
  check(!document.body.textContent.includes('Built a plate'), 'earlier session is not shown');
  check(document.querySelector('#follow-versions').hidden, 'new generation resumes follow');
  check(
    document.querySelector('#connection').textContent.includes('New run'),
    'reset explains missing versions',
  );
  docs.push({
    id: 'new-00000003',
    data: () =>
      deepFreeze({
        generation: 'new',
        order: '0000000000002:00000003',
        records: [
          {
            id: 'new:p:3',
            schema: 1,
            type: 'thread_closed',
            data: {
              ...replacement,
              progress_id: 3,
              closed: Date.now() / 1000,
              closing_version: 1,
              summary: 'Geometry findings',
              questions: [
                {
                  text: 'Which face?',
                  options: ['Front', 'Back'],
                  links: {},
                  answer: null,
                },
              ],
            },
          },
        ],
      }),
  });
  notify({ docs, docChanges: () => [], metadata: { fromCache: false } });
  await until(
    () => document.body.textContent.includes('Geometry findings'),
    'closed findings appear',
  );
  check(
    document.querySelector('#viewport .golf-section-panel').getClientRects().length === 0,
    'the Section dialog stays closed while hosted findings appear',
  );
  check(
    !document
      .querySelector('#live-cards')
      .querySelector('.question, .choices, textarea, input, #questions-label'),
    'unanswered questions have no card, choices or inputs',
  );
  check(
    !document.body.textContent.includes('YOUR INPUT NEEDED') &&
      !document.body.textContent.includes('Awaiting answer'),
    'no answer history prompts',
  );
  check(!document.querySelector('.send-answer'), 'no answer post button');
  const geometry = `/golf/geometry/${sha256}.golf-transfer`;
  const linkedThread = {
    ...thread,
    message: 'Inspect the [hole](geometry:hole).',
    links: {
      hole: {
        artifact: 'stand',
        fingerprint: 'first',
        annotation: 'Saved hole location',
        feature_section: { planes: [[0, 0, 1, 0]], ghost: false },
        resolved_view: [0, 0, -1],
      },
    },
  };
  const records = [
    {
      id: 'saved-geometry',
      schema: 1,
      type: 'blob_registered',
      data: {
        kind: 'project_geometry',
        path: geometry,
        bytes: bytes.length,
        sha256,
        asset: 'model',
      },
    },
    {
      id: 'saved-catalog',
      schema: 1,
      type: 'state_changed',
      data: {
        threads: [linkedThread],
        events: [],
        catalog_id: 'both',
        catalog: {
          models: {
            stand: { geometry, fingerprint: 'first' },
            variant: { geometry, fingerprint: 'second' },
          },
          reports: {},
        },
      },
    },
  ];
  docs.push({ id: 'saved-project', data: () => ({ generation: 'project', order: '99', records }) });
  notify({ docs, docChanges: () => [], metadata: { fromCache: false } });
  await until(
    () => window.projectAck?.catalog_id === 'both',
    'full page acknowledges project catalog',
  );
  check(
    window.projectAck.models.stand === 'first' && window.projectAck.models.variant === 'second',
    'full page acknowledges both model fingerprints',
  );
  const renderer = window.live.viewer.three.renderer;
  const render = renderer.render.bind(renderer);
  renderer.render = () => {
    renderer.render = render;
    throw Error('Draw failed');
  };
  window.live.viewer.redraw();
  await until(
    () => window.projectFailure?.golf_runtime.renderer.error === 'Draw failed',
    'artifact full page records its failed draw',
  );
  check(
    window.projectFailure.golf_runtime.renderer_message ===
      'The 3D view failed. Reload the page. If it fails again, tell the agent.',
    'full page uses general artifact advice without local repair commands',
  );
  check(
    !document.querySelector('.golf-renderer-failure'),
    'full page does not add a stage failure panel',
  );
  window.live.viewer.redraw();
  await until(
    () => window.projectAck?.renderer.status === 'ready',
    'full page recovers after draw',
  );
  const bodies = window.live.viewer.models
    .slice(-2)
    .map((model) => model.children.find((item) => item.faceIds?.length));
  check(bodies[0].part.name === bodies[1].part.name, 'both models contain the same named part');
  window.live.viewer.select(bodies.map((body) => body.faces(body.faceIds[0])));
  await until(
    () =>
      presence
        .at(-1)
        ?.golf_selection?.groups[0]?.faces.reduce((n, set) => n + set.ids.length, 0) === 2,
    'two occurrences shared',
  );
  check(presence.at(-1).golf_selection.format === 5, 'the selection uses format 5');
  const picks = presence.at(-1).golf_selection.groups[0].faces;
  for (const [artifact, fingerprint] of Object.entries(window.projectAck.models)) {
    const pick = picks.find((item) => item.artifact === artifact);
    check(
      pick?.fingerprint === fingerprint &&
        pick.occurrence === bodies[0].path &&
        pick.ids[0].id === bodies[0].faceIds[0],
      'the face resolves within its model and occurrence',
    );
  }
  const modelCount = window.live.viewer.models.length;
  const holeLink = () =>
    [...document.querySelectorAll('.geometry-link')].find((link) => link.textContent === 'hole');
  await until(holeLink, 'named artifact feature link is available');
  holeLink().click();
  await until(
    () => document.body.textContent.includes('Saved hole location'),
    'feature presentation annotates the loaded model',
  );
  check(window.live.viewer.models.length === modelCount, 'opening a link keeps the loaded models');
  docs.push({
    id: 'rebuilt-stand',
    data: () => ({
      generation: 'project',
      order: '99z',
      records: [
        {
          id: 'rebuilt-catalog',
          schema: 1,
          type: 'state_changed',
          data: {
            threads: [linkedThread],
            events: [],
            catalog_id: 'rebuilt',
            catalog: {
              models: {
                stand: { geometry, fingerprint: 'third' },
                variant: { geometry, fingerprint: 'second' },
              },
              reports: {},
            },
          },
        },
      ],
    }),
  });
  notify({ docs, docChanges: () => [], metadata: { fromCache: false } });
  await until(
    () =>
      window.projectAck?.catalog_id === 'rebuilt' &&
      !document.body.textContent.includes('Saved hole location'),
    'rebuild clears the old feature annotation',
  );
  holeLink().click();
  await until(
    () =>
      document.body.textContent.includes(
        'This link refers to a model that is no longer displayed.',
      ),
    'a stale feature link explains why its geometry cannot be shown',
  );
  check(
    window.live.viewer.models.length === modelCount,
    'retiring a presentation preserves the project models',
  );
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
