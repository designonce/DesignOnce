// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Agent pages keep this module in components/; the built-in live page copies it to the root.
const {
  createSystemDiagram, createSystemEvents, createSystemInspector, createSystemMeasures,
  createSystemScopes, loadSystemRecording, readSystemRecording,
} = await import(import.meta.url.includes('/components/') ? '../cinema.js' : './cinema.js');

/** Play a file post in an existing viewer. The presenter remains the page's responsibility. */
export function createSystemPlayback({
  feed, viewer, name = 'simulation', container, controls, panels = {}, onShow, onHide,
  partModels = {},
}) {
  let playback;
  let ui = [];
  let selected;
  let loaded;
  let inFlight;
  let generation = feed.state.generation;
  let ticket = 0;
  let visible = false;
  let disposed = false;

  const post = (version) => feed.state.posts.get(version == null ? name : `${name}:${version}`);
  const key = (version) => `${feed.state.generation}:${version ?? ''}:${post(version)?.value?.file?.sha256 ?? ''}`;
  const showError = (error) => { container.textContent = `Simulation: ${error.message}`; };
  const setVisible = (item, show) => {
    for (const model of item?.models.values() ?? []) model.hidden = !show;
  };
  const clearUI = () => {
    for (const item of ui) item.dispose();
    ui = [];
    if (controls) controls.replaceChildren();
    for (const element of Object.values(panels)) element?.replaceChildren();
  };
  const makeUI = (item) => {
    const created = [];
    const hosts = new Map();
    for (const element of [controls, ...Object.values(panels)])
      if (element) hosts.set(element, document.createElement('div'));
    const addUI = (control) => { created.push(control); };
    try {
      if (controls) {
        if (!Object.keys(panels).length) {
          addUI(createSystemInspector(hosts.get(controls), item, { viewer }));
        } else {
          const bar = document.createElement('div');
          const play = document.createElement('button');
          const seek = document.createElement('input');
          const time = document.createElement('output');
          play.type = 'button';
          seek.type = 'range';
          seek.min = String(item.startTime);
          seek.max = String(item.endTime);
          seek.step = 'any';
          play.addEventListener('click', () => item.playing ? item.pause() : item.play());
          seek.addEventListener('input', () => item.seek(Number(seek.value)));
          const update = () => {
            play.textContent = item.playing ? 'Pause' : 'Play';
            seek.value = String(item.currentTime);
            time.textContent = `${item.currentTime.toFixed(2)} s`;
          };
          const stop = item.onChange(update);
          update();
          bar.append(play, seek, time);
          hosts.get(controls).replaceChildren(bar);
          addUI({ dispose() { stop(); bar.remove(); } });
        }
      }
      const creators = {
        scopes: createSystemScopes,
        diagram: createSystemDiagram,
        events: createSystemEvents,
        measures: createSystemMeasures,
      };
      for (const [kind, create] of Object.entries(creators))
        if (panels[kind]) addUI(create(hosts.get(panels[kind]), item));
      if (panels.inspector)
        addUI(createSystemInspector(hosts.get(panels.inspector), item, { viewer }));
    } catch (error) {
      for (const control of created) control.dispose();
      throw error;
    }
    return { created, hosts };
  };

  function select(version) {
    if (disposed) return Promise.resolve();
    selected = version;
    const wanted = key(version);
    if (inFlight?.key === wanted) return inFlight.promise;
    const current = ++ticket;
    const promise = load(version, current, wanted);
    inFlight = { key: wanted, promise };
    void promise.finally(() => { if (inFlight?.promise === promise) inFlight = undefined; });
    return promise;
  }
  async function load(version, current, wanted) {
    if (!post(version)?.value?.file) {
      showError(new Error(`No file post for ${name}${version == null ? '' : `:${version}`}`));
      return;
    }
    if (loaded === wanted && playback) {
      if (!visible) {
        onShow?.();
        visible = true;
        setVisible(playback, true);
        playback.traces = true;
      }
      return;
    }
    playback?.pause();
    let candidate;
    try {
      const bytes = await feed.file(name, version);
      if (current !== ticket || generation !== feed.state.generation || disposed) return;
      const recording = readSystemRecording(JSON.parse(new TextDecoder().decode(bytes)));
      // A candidate's parts stay hidden until the complete recording has loaded. Do not alter
      // viewer.load itself: the page's presenter may load a CAD version at the same time.
      const candidateViewer = new Proxy(viewer, {
        get(target, property) {
          if (property === 'load') return async (source) => {
            const model = await target.load(source);
            model.hidden = true;
            return model;
          };
          const value = Reflect.get(target, property, target);
          return typeof value === 'function' ? value.bind(target) : value;
        },
      });
      candidate = await loadSystemRecording(candidateViewer, recording, {
        traces: false,
        partSource(part) {
          if (Object.hasOwn(partModels, part.name)) return feed.model(partModels[part.name]);
          if (part.transfer) return Uint8Array.from(atob(part.transfer), (c) => c.charCodeAt(0));
          throw new Error(`Part ${part.name} needs a model version; transfer_url is not fetched`);
        },
      });
      if (current !== ticket || generation !== feed.state.generation || disposed) {
        await candidate.dispose();
        return;
      }
      // Construct controls in detached hosts. A panel failure keeps the old view and controls.
      const prepared = makeUI(candidate);
      const previous = playback;
      if (previous) await previous.dispose();
      if (current !== ticket || generation !== feed.state.generation || disposed) {
        for (const control of prepared.created) control.dispose();
        await candidate.dispose();
        return;
      }
      for (const item of ui) item.dispose();
      for (const [host, staging] of prepared.hosts) host.replaceChildren(...staging.childNodes);
      ui = prepared.created;
      playback = candidate;
      loaded = wanted;
      if (!visible) onShow?.();
      visible = true;
      setVisible(candidate, true);
      candidate.traces = true;
      container.textContent = recording.metadata.name;
    } catch (error) {
      if (candidate && candidate !== playback) await candidate.dispose();
      if (current === ticket && !disposed) showError(error);
    }
  }
  function hide() {
    ++ticket;
    inFlight = undefined;
    playback?.pause();
    if (visible) {
      setVisible(playback, false);
      if (playback) playback.traces = false;
      visible = false;
      onHide?.();
    }
  }
  function render() {
    if (disposed) return;
    if (generation !== feed.state.generation) {
      generation = feed.state.generation;
      hide();
      loaded = undefined;
      inFlight = undefined;
      const old = playback;
      playback = undefined;
      clearUI();
      void old?.dispose();
      selected = undefined;
    }
    if (visible && loaded !== key(selected)) void select(selected);
  }
  async function dispose() {
    if (disposed) return;
    hide();
    disposed = true;
    clearUI();
    await playback?.dispose();
    playback = undefined;
  }
  return { select, render, hide, dispose, get playback() { return playback; } };
}
