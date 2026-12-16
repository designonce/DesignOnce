// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

try {
  history.replaceState(null, '', '/parts/review/');
  const requests = [];
  window.fetch = async (input) => {
    requests.push(new URL(String(input), location.href).pathname);
    if (requests.at(-1) === '/api/events')
      return new Response(
        JSON.stringify({
          events: [
            {
              cursor: 1,
              id: 'run:p:1',
              schema: 1,
              type: 'state_changed',
              data: { activities: [], progress_id: 1 },
            },
            {
              cursor: 2,
              id: 'run:p:2',
              schema: 1,
              type: 'content_posted',
              data: { name: 'note', value: 'Hello', progress_id: 2 },
            },
          ],
          has_more: false,
        }),
        { headers: { 'Content-Type': 'application/json' } },
      );
    return new Response('', { status: 404 });
  };
  const { openFeed } = await import('/golf-feed.js');
  const feed = await openFeed({ host: 'site' });
  if (
    requests.filter((path) => path === '/api/events').length !== 1 ||
    feed.state.posts.get('note')?.value !== 'Hello'
  )
    throw Error(`Site endpoints or post missing: ${requests.join(', ')}`);
  feed.close();
  const offlineRequests = [];
  window.fetch = async (input) => {
    const path = new URL(String(input), location.href).pathname;
    offlineRequests.push(path);
    if (path === '/snapshots/stand/state.json')
      return Response.json({ generation: 'saved', activities: [], progress_id: 1 });
    return new Response('', { status: 404 });
  };
  const saved = await openFeed({ host: 'site', resourceBase: '/snapshots/stand/' });
  if (saved.state.generation !== 'saved' || offlineRequests.includes('/state.json'))
    throw Error(`Static resources used the wrong base: ${offlineRequests.join(', ')}`);
  saved.close();
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
