# Playdown Remote Bridge — Protocol v1

The bridge is Playdown's local extension point: an opt-in **Unix domain
socket** that exposes the running terminal sessions (output, input, agent
status) to companion processes — e.g. [`playdown-remote`](https://github.com/z-alamsyah/playdown-remote).

- Socket: `~/.playdown/bridge.sock` (directory `0700`, same-user access only)
- Framing: **JSON Lines** — one JSON object per `\n`-terminated line, UTF-8
- Terminal data is base64-encoded raw PTY bytes (both directions)
- The bridge is OFF by default (Settings → Terminal & agents → Remote bridge)

## Client → Playdown

| op | fields | effect |
|---|---|---|
| `hello` | `v` (int), `name`?, `version`?, `pid`?, `caps`? | handshake; server replies `hello`. The optional fields identify the companion in Playdown's Settings. `caps` (string list) opts in to extensions: `"claude-ui"` (see [Chat-UI sessions](#chat-ui-sessions-capability-claude-ui)), `"rpc"` (see [Commands for a device](#commands-for-a-device-capability-rpc)). `view_only` (bool) says whether the devices behind this companion may write; absent means they may not. |
| `status` | `viewers` (int) | how many devices this companion is serving; shown in Settings |
| `sessions` | — | server replies a `sessions` snapshot |
| `attach` | `id` | server replies `scrollback` for that session (~64KB replay) |
| `input` | `id`, `data` (b64) | write bytes to the session's PTY |
| `resize` | `id`, `cols`, `rows` | resize the PTY to the client's viewport (tmux-style "last client wins" — the desktop re-asserts its size when it next interacts) |
| `open` | `agent`? (bool), `ws`? | ask Playdown to open a new terminal tab (runs the user's agent preset when `agent` is true) in window `ws` (a project; the main window when absent). A request to the UI — the next `sessions` event confirms it. |
| `close` | `id` | ask Playdown to close that tab (kills the PTY, same as closing it in the UI) |
| `rename` | `id`, `name` | ask Playdown to name that tab (one line, at most 80 characters; an empty name goes back to the automatic one). The next `sessions` event carries it as `custom`. Not for view-only devices. |

## Playdown → client

| ev | fields | meaning |
|---|---|---|
| `hello` | `v`, `app`, `version` | handshake reply |
| `sessions` | `sessions[]` | full session list of **all windows** — sent on connect, on reply, and whenever anything changes |
| `workspaces` | `workspaces[]` | one entry per open Playdown window (a project): `{ ws, root, name, open, sessions, blocked }`. `ws` is the window label (`main`, `win-1`…) and matches `ws` on each session. Sent on connect and whenever a window opens, closes, changes folder or its sessions change. A window that closes disappears from both lists. |
| `scrollback` | `id`, `data` (b64) | recent output replay after `attach` |
| `output` | `id`, `data` (b64) | live PTY output (all sessions; filter client-side) |
| `error` | `msg` | request failed |
| `bye` | - | the user disconnected this companion from Playdown's Settings. Stop; do not reconnect. |

`sessions[]` items: `{ id, label, title?, custom?, status, kind?, ws }` where `status ∈ idle | working | blocked | done` (see the agent-status heuristics in Playdown). `kind` is only ever `"claude-ui"` (a chat-UI session, below) and is only sent to companions that declared that capability.

## Chat-UI sessions (capability `claude-ui`)

A Claude Code session can run as a chat view instead of a terminal. It has no
PTY, so `attach` / `input` / `resize` / `output` do not apply. Playdown parses
the conversation once and gives a companion a small, flat description of it, so
a phone page does not need to understand Claude's stream format. A companion
that does not send `caps: ["claude-ui"]` never sees these sessions (nothing
changes for it). Without the capability the `ui_*` ops are ignored.

Client → Playdown:

| op | fields | effect |
|---|---|---|
| `ui_attach` | `id`, `v`?, `have`? | start watching; replies with a full `ui` event, then updates follow. Counted per companion, so Playdown builds updates only while someone watches. With `v: 2` and `have` (`[[ix, h], …]`, the turns the device already holds) the reply leaves out what it has: see [Chat sync v2](#chat-sync-v2). |
| `ui_detach` | `id` | stop watching |
| `ui_send` | `id`, `text`, `files`?, `cid`? | send a message (text ≤ 64 KB). `cid` (1 to 64 of `A-Z a-z 0-9 . _ : -`, made by the device, one per message; a UUID fits) is kept on the turn the message becomes, answered with `ui_ack` when the message is not sent, and a second `ui_send` with a `cid` already sent is ignored ([Chat sync v2](#chat-sync-v2)). Dropped while the session is working (`meta.busy` or `meta.starting`), like the desktop composer: hold the send button until it is idle. `files` is up to 6 `{ name, mime, data (b64) }` (each ≤ 8 MB of base64, the whole request ≤ 16 MB). Images (`jpeg`, `png`, `gif`, `webp`) go to Claude as images; any other file is saved in a private folder on the computer (`~/.playdown/uploads`, owner-only, one folder per file, removed after 3 days) and its path is added to the message. |
| `ui_allow` | `id`, `req`, `always`?, `mode`?, `answers`? | allow the pending request `req`. `always` = "don't ask again" (when offered); `mode` = a permission mode to switch to (plan approval); `answers` = `{ question: answer }` for a question card |
| `ui_deny` | `id`, `req`, `message`? | refuse it, with optional feedback for Claude |
| `ui_interrupt` | `id` | stop the current turn |
| `ui_mode` | `id`, `mode` | `default`, `acceptEdits`, `plan`, `auto` or `bypassPermissions` |
| `ui_model` | `id`, `model` | a model alias or name (`default` for the default) |
| `ui_effort` | `id`, `level`, `on`? | `low` … `max`, or `auto`; or `level: "ultracode"` with `on` (bool) to switch Ultracode |
| `ui_open` | `resume`?, `title`?, `terminal`? | open a new chat-UI session on the computer; with `resume` (a Claude session id) continue that past session instead, in a terminal when `terminal` is true |
| `ui_history` | - | list past Claude sessions of the folder Playdown has open; answered with a `ui_history` event |
| `ui_pic` | `id`, `k`, `n` | send the full picture `n` of the turn with key `k` (a thumbnail in the chat is only ~144 px). Answered with a `ui_pic` event to companions watching `id`; never cached. Read-only. |
| `ui_steps` | `id`, `tool`, `agent` | every step of one agent of a workflow (`tool` is the workflow row's `id`, `agent` an agent's `aid`). Answered with a `ui_steps` event to companions watching `id`. Read-only. |
| `ui_page` | `id`, `before`, `n`?, `have`? | older turns: up to `n` (default 50, at most 100) turns just before index `before` (a whole number ≥ 0; without one the request is ignored), from the whole chat. Answered with a `ui_page` event to companions watching `id`. Read-only. See [Chat sync v2](#chat-sync-v2). |

Playdown → client:

`{ "ev": "ui", "id", "meta", "pending", "offset", "from", "turns" }`. `turns`
replaces the client's turns from index `from` on (`from: 0` is the whole
conversation), so streaming sends only the turn that changed. `offset` is how
many older turns Playdown left out (only the latest 50 are kept). `n` (turns in
the whole chat) and `win` (`[[ix, h], …]` for the 50) come with every `ui`
event; see [Chat sync v2](#chat-sync-v2). `meta` and
`pending` are always whole. `cmds`, the slash commands for the "/" list
(`[name, hint]`, no leading "/"), comes only with the whole conversation and
when the list changes: keep the last one.

- `meta`: `st` (status), `busy`, `starting`, `mode`, `model`, `modelName`, `effort`, `ultra`, `tok`, `cost`, `cwd`, `err`, `sid` (the Claude session id, once known), and the choices to offer: `models` (`{v,t,s,e}`), `levels` (`[value,label]`), `modes` (`[value,label,hint,danger]`), `ultraOk`; `wfs`: running workflows `{ id (the workflow row), nm, ag: [[agent label, what it is doing]] }`; `bg`: agents and commands in the background `{ id (their tool row), k ("agent"|"cmd"), nm, ty (agent type), ln (what it is doing), el (running for, ms, in steps of 5 s) }`. `busy` is the turn itself; `st` is also `working` while only background agents or workflows run.
- `pending`: waiting requests, each `{ r, n }` plus `v`/`d` (verb, detail), `cmd`, `diff` (`[sign, text]` lines), `always` (label), or `q` (questions `{q,h,m,o:[{l,d}]}`), or `plan`.
- a turn: `{ k, ix, h, d (done), ts? (when the message was sent, ms since the epoch), te? (when the newest reply line was written, ms), u? (user text), i? (image count), ims? (a ~144 px JPEG data URL per image, `""` until ready), fl? (names of files the phone attached), c? (command), cid? (the device's id for the message, from `ui_send`), div? (a divider label instead of rows), ms?, rows }`. A row is `{t:"text",x}`, `{t:"think",on,ms}`, `{t:"note",l,x}`, `{t:"compact"}` or `{t:"tool",n,v,d,s ("run"|"ok"|"err")}` with any of `cmd`, `out`, `diff`, `todos`, `plan`, `res`, `bg`, `kids` (a subagent's own rows, nested). `{t:"tl",w,n,ok,e}` is a background task that ended, as one line (`w`: Workflow, Command, Agent or Task; `n`: its name; `e`: finished, completed, failed, "Exit code N" …).
- a tool row with a background task has `id`. An `Agent` row always has it, and also `now` (what it is doing, while it runs) and `ms` (how long it took); one in the background may have `s: "off"` (stopped, or no result known).
- a `Workflow` tool row also has `id` and `wf`: `{ st (running|completed|failed|stopped|unknown), nm, tid (task id), ph: [[title, done|now|todo|skipped|failed|stopped]], cur (index of the current phase, -1 none), nx (next phase), more (older agents left out), ag, tk (tokens), tu (tool uses), ms, el }`. Each agent: `{ aid, l (label), ty (agent type), s (run|ok|err|stop), ln (what it is doing, or how it ended), st (its latest steps, at most 3), tc (tool calls), tk, ms, el }`. `el` (how long it has been running, ms, in steps of 5 s: the phone has its own clock) is set only while it runs; `ms` once it ended.

`ui_pic` event: `{ "ev": "ui_pic", id, k, n, mime, data (b64) }` (a copy of at most ~1600 px).

`ui_steps` event: `{ "ev": "ui_steps", id, tool, agent, count, steps: [text] }` (the newest 400 at most, oldest first).

`ui_page` event: `{ "ev": "ui_page", id, before, from, n, turns }` (see below).

`ui_ack` event: `{ "ev": "ui_ack", id, cid, ok: false, why }` (see below).

`ui_history` event (to every companion with the capability): `{ "ev": "ui_history", cwd, sessions: [{ id, t (title), p (last prompt), m (modified, seconds), sz (bytes), rid (the open chat row for it, or null) }] }`, newest first, at most 60.

All of it is text a model wrote: render it as text, never as HTML.

### Chat sync v2

So a device can keep its own copy of a chat, open it at once, load older turns
while scrolling up, and show a sent message straight away. All of it is added
on top of the above: a device that does not use it sees the same events as
before, plus fields it can ignore.

**Turn identity.** Every turn has `ix`, its place in the whole chat (0 = the
first turn; the window's turns are `offset` … `offset + 49`), and `h`, a hash of
the turn: 32-bit FNV-1a over the UTF-16 code units of the turn's JSON without
`ix` and `h`, in base 36. Devices only compare `h`, they never compute it. A
turn that does not change keeps its `h` while Playdown runs; after a restart
its `k` is new, so `h` changes and the device gets the turn again. Every `ui` event has `n`
(turns in the whole chat) and `win` (`[[ix, h], …]` for every turn Playdown
holds, at most 50): a device checks its copy against `win` and asks again with
`ui_attach` when a turn is missing or different. `meta.sid` is the Claude
session id once known: key a stored copy by computer and `sid` (the chat's `id`
changes when Playdown restarts), by computer and `id` until then.

**Attach with what the device has.** `{ "op": "ui_attach", "id", "v": 2, "have": [[ix, h], …] }`
(at most 50 pairs, the device's newest turns; more are not read). The reply is
the usual `ui` event with `n`, `win`, `meta`, `pending` and `cmds`, but `turns`
starts at the first turn of the window that is not in `have` with the same `h`
(and `from` says where that is). Usually the device lacks only the newest
turns, and then `turns` is just those. It is not only the missing ones one by
one: the companion hands the reply to every device watching that chat, and an
older one applies it as "replace from `from` on", so it is a valid update for
them too. A v2 device puts each turn at its `ix` and ignores `from`. Without
`v: 2` and `have` the reply is the whole window, as before.

**Older turns.** `{ "op": "ui_page", "id", "before": <ix>, "n": 50, "have": [[ix, h], …] }`
asks for the turns just before `before`. The answer goes to every companion
watching the chat:
`{ "ev": "ui_page", "id", "before", "from", "n": <turns in the chat>, "turns": [...] }`.
`turns` (oldest first, each with `ix` and `h`) holds at most 100, leaves out
turns that are in `have` with the same `h`, and stops early when it gets past
about 2 MB of JSON. `from` is the lowest index the page covers: ask for
`before: from` next. `before: 0` (or `from: 0`) means the top of the chat was
reached. Read-only, so view-only devices may ask.

**Send with an id, and an answer.** A `ui_send` with `cid` puts the `cid` on
the user turn it becomes (`cid` on the turn): that turn arriving IS the
confirmation. When the message is not sent, the device's companion gets
`{ "ev": "ui_ack", "id", "cid", "ok": false, "why" }`, `why` being `busy` (a turn
is running), `starting` (Claude is starting), `empty` (nothing left to send,
for example when every attached file failed to save) or `gone` (no such chat;
Playdown itself answers this one, only to the companion that sent it). Others
go to every companion watching the chat. Playdown remembers the newest 200
`cid`s it sent per chat and ignores a `ui_send` with one of them (a retry after
a lost connection never sends twice); a message that was not sent is
forgotten, so a retry with the same `cid` goes through. A `ui_send` without
`cid` is dropped silently when it cannot be sent, as before. A `ui_send`
whose `cid` is not 1 to 64 of `A-Z a-z 0-9 . _ : -` is not sent at all: it
could not be told from its own retry, and could not be answered. A companion
may answer a message it does not pass on itself, with other `why` values
(playdown-remote: `readonly`, `big`): a device treats any `ok: false` as "not
sent".

`ui_page` and `ui_ack` are not replayed: a companion that falls behind gets
every watched chat again whole (`ui`), but a page or an answer it missed is
gone. Ask for the page again, and treat a message with neither its turn nor an
answer after a while as not sent.

## Commands for a device (capability `rpc`)

A companion that serves an app (not just a terminal page) can run a fixed set of Playdown commands for the device behind it: list and read files, save them, search, meters and processes. The list is in `src-tauri/src/rpc.rs`; anything else is refused. `hello` must carry `caps: ["rpc"]` and `view_only: false` for writes to be possible at all.

Companion → Playdown:

`{ "op": "rpc", "rid": <caller's request id>, "cid": <which device>, "cmd": "read_file", "args": {...}, "ro": <bool> }`

`ro: true` means the device behind this call is view-only: writes are refused even when the connection itself may write. A call is read-only if the connection's `view_only` or `ro` says so. `cid` is the companion's own id for the device (never taken from the device).

A read-only call is also held to the folders that are open in Playdown right now (the `root` of each entry in `workspaces`): `list_dir_tree`, `is_dir`, `read_file`, `fs_read_stamped`, `read_image_data_url`, `is_git_repo`, `search_in_files`, `git_head_content` and `fs_watch` answer `ok: false`, `error: "outside the folders open in Playdown"` for any other path, whether it exists or not. Paths are compared by where they really are, so `..` and a link that leads out of a folder do not get around it; links inside an open folder are followed by the tree and the search, as in Playdown itself. `agent_usage` leaves out folders that are not open. With no folder open a read-only device reads no file at all. A device that may write is not held to the open folders: it can type in a terminal, which reaches every file anyway.

Playdown → companion: `{ "ev": "rpc_result", "rid", "cid", "ok": true, "result": ... }` or `{ ..., "ok": false, "error": "..." }`. The companion hands it only to the device with that `cid`.

`fs_read_stamped` returns `{ text, stamp }`; `fs_write_stamped` takes `expect` (the stamp from the read) and returns `{ stamp }`, or `{ conflict }` when the file changed since, without writing.

`fs_watch` (`path`) / `fs_unwatch`: watch one folder for that device; changes arrive as `{ "ev": "fs_change", "cid", "paths": [...] }` (bursts merged over 250 ms). The companion sends `{ "op": "client_gone", "cid" }` when a device disconnects, which drops its watcher.

`workspace_open` (`path`, a write): open that folder as a new Playdown window, like File ▸ New Window and then opening the folder. Returns `{ ws, existing: false }`, or `{ ws, existing: true }` when a window already has that folder (paths compared after resolving symlinks). The path must be an existing absolute directory. The window then shows up in `workspaces` once it has loaded its folder.

## Paired devices

Pairing is not part of this protocol. The companion owns the pairing window and the device list, and a device talks to the companion only: this socket never carries a pairing code, a device's key, or the list.

For `playdown-remote`, the companion Playdown starts itself, Settings ▸ Devices is the person's side of it. Playdown talks to that one process over its stdin and stdout, in JSON lines: `pair`, `decide`, `access`, `revoke`, `rename` one way, `pairing`, `request`, `devices` the other. Both are in the playdown-remote README: "Supervisor protocol" for those lines, and "For apps" for what a native app does to pair and to connect (`GET /info`, `POST /pair`, `GET /ws?dt=<token>`).

What a paired device may do reaches Playdown only through the companion: `view_only` in `hello` for the whole connection, and `ro` on each `rpc` call for one device.

## Notes for companion authors

- Treat `sessions` as the single source of truth for names/status; re-render on every event.
- Output events flow for **all** sessions on one socket — bandwidth is raw
  terminal text, negligible.
- The socket grants **shell input** to the user's sessions. Never re-expose it
  without authentication (token at minimum), and never bind your remote server
  publicly by default.
