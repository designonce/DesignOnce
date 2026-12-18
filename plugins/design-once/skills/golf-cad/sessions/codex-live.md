# Local page in Codex

Run `golf live open` as a persistent background command where CAD commands run, outside Codex's
sandbox (an escalated command): in the sandbox it cannot listen on 127.0.0.1 and `page_error` says
so. Its reply gives `url` (`http://127.0.0.1:PORT/`, the stage: saved models, selection and a
history of your commands), `browser_reachable`, `profile: "codex-live"`, and, when applicable,
`hook_setup`. When `browser_reachable` is true in a local session, give the stage URL immediately
and say “Open it.” This checks the server, not the user's browser. If they cannot open the page,
find out why and offer another page route rather than images. If the stage fails, run
`golf live status`, repair or restart it, and follow the failure output. The URL contains no token.

`browser_reachable` is `null` where golf finds no route to this Codex thread: it cannot tell the
user's computer from a remote workspace. On the user's computer, give the URL and ask whether it
opens. In ChatGPT Work, do not give the URL: run `golf setup --check live=remote` and follow its
next step. `golf live open` and `golf live status` then point to the Site instead of the local page.

Other commands may run in the sandbox. They reach the page through the file queue
(`route_used: "queue"` with a `route_note`): the socket errors in `route_failures` need no repair,
and the page still shows each run, its parts and queries. From the sandbox `browser_reachable` is
`null`, as golf could not check the page: give the URL and ask whether it opens. Never give a
loopback URL to a remote user. Read [live commands](../reference/live-commands.md) for status,
questions and the wake.

## Forwarded

In a ChatGPT or Codex cloud environment that forwards ports to the user, start `golf live open`
outside the sandbox as above and read the port from its `local_url`. Forward that port, then run
`golf live open --public-url URL` with the forwarding URL, such as `https://xyz.preview.example/`.
It updates the running process, which then also accepts that host and origin. Its `url` is then the
forwarding URL: give the user that URL, never `local_url`. golf cannot check the forwarded URL, so
`browser_reachable` is `null`: ask whether it opens. The URL must be the root of its host. Never
write a proxy that rewrites the Host or Origin headers: it turns off the page's protection against
other sites.

## Wake

The local page starts a turn in this Codex thread only for its test event, which confirms the wake
(`agent.confirmed: true` in `golf live status`). The user answers questions in chat. When the user
refers to the page or its geometry, run `golf live selection` to read its format 6 selection record,
including its named `sections` list. Wake uses Codex's internal protocol and may break with a Codex
update.
