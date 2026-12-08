// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The live page end to end through the golf command line.
// node live.mjs --golf GOLF --project DIR --scripts DIR [--assets DIR]

import { spawn, spawnSync } from 'node:child_process';
import { copyFile } from 'node:fs/promises';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';

const { values: args } = parseArgs({
  options: {
    golf: { type: 'string' },
    project: { type: 'string' },
    scripts: { type: 'string' },
    assets: { type: 'string' },
  },
});

const check = (ok, what) => {
  if (!ok) throw new Error(what);
};
const env = {
  ...process.env,
  CLAUDE_CODE_SESSION_ID: `live-page-test-${process.pid}`,
  CLAUDE_PID: String(process.pid),
  ...(args.assets ? { GOLF_LIVE_ASSETS: args.assets } : {}),
};
const command = (parts, input) => {
  const done = spawnSync(args.golf, ['--project', args.project, ...parts], {
    cwd: args.project,
    env,
    input: input === undefined ? undefined : JSON.stringify(input),
    encoding: 'utf8',
    timeout: 120000,
  });
  check(done.status === 0, `${parts.join(' ')} failed: ${done.stderr}`);
  return JSON.parse(done.stdout);
};
const server = spawn(args.golf, ['--project', args.project, 'live', 'open'], {
  cwd: args.project,
  env,
  stdio: ['ignore', 'pipe', 'inherit'],
});
const { chromium } = await import(
  pathToFileURL(join(process.env.PLAYWRIGHT_MODULE, 'index.mjs')).href
);
let browser;
try {
  const lines = createInterface({ input: server.stdout });
  let output = '';
  const opened = await new Promise((resolve, reject) => {
    lines.on('line', (line) => {
      output += `${line}\n`;
      try {
        resolve(JSON.parse(output));
      } catch {
        // The CLI prints formatted JSON over several lines.
      }
    });
    server.on('exit', (code) => reject(new Error(`live open exited ${code}: ${output}`)));
  });
  // This test process stands in for Claude Code, which normally installs the Stop hook.
  const agentUrl = new URL('agent', opened.url);
  const attached = await fetch(agentUrl, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({
      request: 'attach',
      agent: {
        session: { harness: 'claude-code', id: env.CLAUDE_CODE_SESSION_ID },
        route: { kind: 'claude-hook' },
        reason: null,
        process: String(process.pid),
      },
    }),
  });
  check(attached.ok, `attach test session: ${await attached.text()}`);
  browser = await chromium.launch({
    headless: true,
    args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--ignore-gpu-blocklist'],
  });
  const page = await browser.newPage({ viewport: { width: 1200, height: 800 } });
  page.on('pageerror', (error) => console.error(`page: ${error.message}`));
  await page.goto(opened.url);

  command(['live', 'message'], { message: 'Making a plate', title: 'Plate' });
  await copyFile(join(args.scripts, 'plate.py'), join(args.project, 'plate.py'));
  const run = command(['run', 'plate.py', '--label', 'first']);
  check(run.version !== undefined || run.status !== undefined, 'the run reply has a version');
  const exported = command(['export', 'transfer']);
  check(
    exported.files?.[0]?.file?.endsWith('assembly.golf-transfer') &&
      exported.viewer?.files?.includes('cinema.js'),
    'the transfer export names the file and viewer',
  );
  command(['live', 'close'], {
    summary: 'The plate is made',
    questions: [{ text: 'Is 6 mm thick enough?', options: ['Yes', 'No'] }],
  });
  const input = page.locator('#conversation textarea');
  await input.waitFor({ timeout: 30000 });
  await input.fill('Yes, keep 6 mm');
  await input.press('Control+Enter');

  const hook = spawnSync(args.golf, ['--project', args.project, 'live', 'hook'], {
    cwd: args.project,
    env: { ...env, CLAUDE_PID: '', GOLF_LIVE_HOOK_SECONDS: '5' },
    input: JSON.stringify({ hook_event_name: 'Stop', session_id: env.CLAUDE_CODE_SESSION_ID }),
    encoding: 'utf8',
    timeout: 15000,
  });
  check(
    hook.status === 2 && hook.stderr.includes('Yes, keep 6 mm'),
    `the hook receives the answer: ${hook.status} ${hook.stderr}`,
  );
  console.log('LIVE_END_TO_END ok');
} finally {
  await browser?.close();
  if (server.exitCode === null) {
    const stopped = spawnSync(args.golf, ['--project', args.project, 'live', 'stop'], {
      env,
      encoding: 'utf8',
      timeout: 10000,
    });
    check(stopped.status === 0, `live stop failed: ${stopped.stderr}`);
  }
  server.kill();
}
