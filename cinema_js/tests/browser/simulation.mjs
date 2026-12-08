// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { createSimulationInspector, createViewer, loadSimulation } from '/dist/cinema.js';

const check = (ok, message) => {
  if (!ok) throw new Error(message);
};
let viewer;
let playback;
try {
  const response = await fetch('/robot-arm.json');
  check(response.ok, 'recording fixture loads');
  const recording = await response.json();
  viewer = createViewer(document.querySelector('#view'), { preloadKernel: false });
  playback = await loadSimulation(viewer, recording);
  check(playback.models.size === 10, 'robot, carriage, box, pickup stand, and floor load');
  check(playback.frame.joints.length === 6, 'three rotary joints, two fingers, and vertical lift');
  check(playback.frame.joints[0].position === 0, 'initial joint state');
  viewer.camera.setView('iso');
  viewer.camera.fit();
  const initial = await viewer.capture({ width: 600, height: 400 });
  playback.seek(playback.endTime);
  const finalJoints = new Map(playback.frame.joints.map((joint) => [joint.name, joint.position]));
  for (const joint of recording.frames.at(-1).joints) {
    check(
      finalJoints.get(joint.name) === joint.position,
      `${joint.name} displays the recorded position even if it missed its target`,
    );
  }
  const forearm = playback.models.get('forearm');
  const radians = Math.PI / 180;
  const shoulder = finalJoints.get('shoulder') * radians;
  const elbowAngle = finalJoints.get('elbow') * radians;
  const expected = [
    180 * Math.cos(shoulder) + 150 * Math.cos(shoulder + elbowAngle),
    180 * Math.sin(shoulder) + 150 * Math.sin(shoulder + elbowAngle),
  ];
  const displayed = [
    forearm.position.x + 330 * Math.cos(forearm.rotation.z * radians),
    forearm.position.y + 330 * Math.sin(forearm.rotation.z * radians),
  ];
  const endpointToleranceMm = 2;
  check(
    Math.hypot(displayed[0] - expected[0], displayed[1] - expected[1]) < endpointToleranceMm,
    'the displayed gripper follows the two-link forward kinematics',
  );
  playback.seek(2);
  const closed = new Map(playback.frame.joints.map((joint) => [joint.name, joint.position]));
  check(
    closed.get('left_finger') < 0 && closed.get('right_finger') > 0,
    'both gripper jaws close around the box before lifting',
  );
  const pickupCenter = [330, 0, 94];
  const boxPoint = (point) => {
    const pose = playback.frame.parts.find((part) => part.name === 'box');
    const [x, y, z, w] = pose.rotation_xyzw;
    const [px, py, pz] = point;
    const tx = 2 * (y * pz - z * py);
    const ty = 2 * (z * px - x * pz);
    const tz = 2 * (x * py - y * px);
    return [
      px + w * tx + y * tz - z * ty + pose.position_mm[0],
      py + w * ty + z * tx - x * tz + pose.position_mm[1],
      pz + w * tz + x * ty - y * tx + pose.position_mm[2],
    ];
  };
  const boxBottom = () =>
    Math.min(
      ...[-10, 10].flatMap((x) =>
        [-12, 12].flatMap((y) =>
          [-12, 12].map((z) => boxPoint([pickupCenter[0] + x, pickupCenter[1] + y, 94 + z])[2]),
        ),
      ),
    );
  const standHeightMm = 82;
  playback.seek(4);
  check(boxBottom() > standHeightMm, 'finger contact lifts the box clear of the stand');
  playback.seek(8);
  const carried = boxPoint(pickupCenter);
  check(
    boxBottom() > standHeightMm &&
      Math.hypot(carried[0] - pickupCenter[0], carried[1] - pickupCenter[1]) > 150,
    'the box stays in the gripper during transfer',
  );
  playback.seek(playback.endTime);
  const floorContactToleranceMm = 0.2;
  check(Math.abs(boxBottom()) < floorContactToleranceMm, 'released box settles on the floor');
  const impact = recording.events.find(
    (event) =>
      event.time_seconds > 8 && event.parts.includes('box') && event.parts.includes('floor'),
  );
  check(impact, 'recording preserves the box impact with the floor');
  const final = await viewer.capture({ width: 600, height: 400 });
  const first = new Uint8Array(await initial.arrayBuffer());
  const last = new Uint8Array(await final.arrayBuffer());
  check(
    first.length !== last.length || first.some((x, i) => x !== last[i]),
    'render changes after seeking',
  );
  const controlsHost = document.createElement('div');
  document.body.append(controlsHost);
  const controls = createSimulationInspector(controlsHost, playback, { viewer });
  const controlsRoot = controls.element.shadowRoot;
  for (const message of new Set(recording.events.map((event) => event.message))) {
    const button = [...controlsRoot.querySelectorAll('#events button')].find((button) =>
      button.textContent.includes(message),
    );
    check(button, 'recorded collision appears in the inspector');
  }
  [...controlsRoot.querySelectorAll('#events button')]
    .find((button) => button.textContent.includes(impact.message))
    .click();
  check(
    playback.currentTime === impact.time_seconds && !playback.playing,
    'collision event seeks to the collision and pauses playback',
  );
  const choosePart = controlsRoot.querySelector('#part');
  choosePart.value = 'forearm';
  choosePart.dispatchEvent(new Event('change'));
  const control = (label) =>
    [...controlsRoot.querySelectorAll('button')].find((button) => button.textContent === label);
  control('Hide part').click();
  check(
    playback.models.get('forearm').style().visible === false,
    'hide part changes viewer visibility',
  );
  control('Show part').click();
  control('Isolate part').click();
  check(playback.models.get('base').style().visible === false, 'isolation hides other parts');
  controls.dispose();
  check(playback.models.get('base').style().visible === true, 'disposing restores visibility');
  controlsHost.remove();
  playback.seek(0);
  playback.play();
  await new Promise((resolve) => {
    const stop = playback.onChange(() => {
      if (playback.currentTime > 0) {
        stop();
        resolve();
      }
    });
  });
  playback.pause();
  check(!playback.playing, 'pause stops playback');
  await playback.dispose();
  playback = undefined;
  viewer.dispose();
  viewer = undefined;
  const demo = document.createElement('iframe');
  demo.width = '900';
  demo.height = '700';
  demo.src = '/dist/simulation.html';
  const loaded = new Promise((resolve) => {
    demo.onload = resolve;
  });
  document.body.append(demo);
  await loaded;
  const page = demo.contentDocument;
  const until = async (condition) => {
    while (!condition()) {
      check(!page.querySelector('#error').textContent, page.querySelector('#error').textContent);
      await new Promise(requestAnimationFrame);
    }
  };
  await until(() => page.querySelector('#inspector section')?.shadowRoot);
  const inspector = page.querySelector('#inspector section').shadowRoot;
  const play = inspector.querySelector('#play');
  check(
    inspector.querySelector('#joints').textContent.includes('shoulder'),
    'inspector shows joint readings',
  );
  check(
    !inspector.querySelector('.inspector').open,
    'inspector starts collapsed to prioritize the viewport',
  );
  inspector.querySelector('[data-joint=elbow]').click();
  check(inspector.querySelector('.inspector').open, 'joint gizmo opens the inspector');
  const elbow = [...inspector.querySelectorAll('#joints button')].find(
    (button) => button.textContent === 'elbow',
  );
  elbow.click();
  check(
    inspector.querySelector('#joint-details').textContent.includes('upper_arm → forearm'),
    'joint connection details',
  );
  check(
    inspector.querySelector('#joint-details').textContent.includes('120.000 °'),
    'joint limit details',
  );
  const metric = inspector.querySelector('#metric');
  metric.value = 'motor_effort';
  metric.dispatchEvent(new Event('change'));
  check(
    inspector.querySelector('svg path').getAttribute('d').length > 0,
    'motor load history has real samples',
  );
  check(
    inspector.querySelector('svg').getAttribute('aria-label').includes('N'),
    'motor load plot has units',
  );
  const parts = inspector.querySelector('#part');
  parts.value = 'forearm';
  parts.dispatchEvent(new Event('change'));
  check(
    inspector.querySelector('#part-details').textContent.includes('2.000 kg'),
    'selected part mass',
  );
  const loadsToggle = [...inspector.querySelectorAll('button')].find(
    (button) => button.textContent === 'Motor loads',
  );
  loadsToggle.click();
  check(loadsToggle.getAttribute('aria-pressed') === 'false', 'load gizmos toggle off');
  loadsToggle.click();
  play.click();
  await until(() => Number(inspector.querySelector('#time').value) > 0);
  play.click();
  check(play.textContent === 'Play', 'demo pause button');
  const slider = inspector.querySelector('#time');
  slider.value = slider.max;
  slider.dispatchEvent(new Event('input'));
  check(inspector.querySelector('#clock').textContent === '12.000 s', 'demo scrubs to final frame');
  demo.remove();
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
} finally {
  if (playback) await playback.dispose();
  viewer?.dispose();
}
