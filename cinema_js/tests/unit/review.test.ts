// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The review channels with stand-in artifact handles: where answers and messages are kept, and what
// the reader is told when sending works or does not.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  artifactChannel,
  localChannel,
  type ReviewComments,
  type ReviewDb,
  sendToClaude,
} from '../../src/report/review.ts';

/** An artifact database kept in a map, recording each write. */
const database = () => {
  const docs = new Map<string, unknown>();
  const db: ReviewDb = {
    collection: () => ({
      orderBy() {
        return this;
      },
      onSnapshot: () => () => {},
    }),
    doc: <T>(path: string) => ({
      get: async () => ({ exists: docs.has(path), data: () => docs.get(path) as T }),
      set: async (data: T) => {
        docs.set(path, data);
      },
    }),
  };
  return { db, docs };
};

const comments = (can: string, fail?: string): ReviewComments => ({
  canSendToClaude: async () => can,
  anchorFor: async () => ({}),
  sendToClaude: async () => {
    if (fail) throw { code: fail };
    return { threadId: 't1' };
  },
  openComposer: async () => ({}),
});

test('answers and thread entries are kept where the agent reads them', async () => {
  const { db, docs } = database();
  const channel = artifactChannel({ db, comments: null, user: null });
  await channel.saveAnswer('q1', { answer: 'yes', answeredAt: 'now', by: 'u', set: 's' });
  await channel.saveEntry('plate', { n: 1, by: 'u', at: 'now', text: 'Why 6 mm?' });
  assert.deepEqual(docs.get('answers/q1'), { answer: 'yes', answeredAt: 'now', by: 'u', set: 's' });
  assert.equal((docs.get('threads/plate/entries/001') as { text: string }).text, 'Why 6 mm?');
});

test('a send reports whether it reached Claude, and why not', async () => {
  const anchor = {} as Element;
  assert.deepEqual(await sendToClaude(comments('available'), anchor, 'hi'), {
    threadId: 't1',
    status: 'Sent. The reply appears here.',
    sent: true,
  });
  const failed = await sendToClaude(comments('available', 'claude_unavailable'), anchor, 'hi');
  assert.deepEqual([failed.sent, failed.code], [false, 'claude_unavailable']);
  assert.ok(failed.status.length > 0);
  const unwatched = await sendToClaude(comments('no_session'), anchor, 'hi');
  assert.deepEqual([unwatched.sent, unwatched.code], [false, 'no_session']);
  assert.equal((await sendToClaude(null, anchor, 'hi')).sent, false);
});

test('a local channel copies each message for the chat', () => {
  const channel = localChannel({ key: 'test' });
  assert.equal(channel.delivery, 'copy');
});
