# Playdown app (Android): what changes after PR #46 and playdown-remote PR #22 were reworked

A handoff note for the author of the Android app (`feat/mobile-app`). Delete it once the app has
been changed. The lasting references are `BRIDGE_PROTOCOL.md` here and the playdown-remote README
("For apps" and "Supervisor protocol").

## In short

- **Nothing is left for you to do in PR #46 or in playdown-remote PR #22.** The maintainer reworks
  both. A push to those two branches in the meantime would collide with that work.
- **PR #46 (this branch) is done.** The Devices tab stayed and now lists browsers and apps
  together. How it talks to the companion was changed. `rpc` stayed, with one new limit for
  look-only devices.
- **PR #22 is being reworked on its own branch.** Its pairing half is replaced by the companion's
  one device list. The rest stays: `rpc`, the heartbeat, `workspaces`, terminal output per device,
  `rename`, `client_gone`. The companion keeps `proto: 2`. That branch is not pushed yet; this note
  is corrected if the rework changes anything below.
- **The app needs 5 small changes** (below). None of them is about `proto`.

## What changed on the computer, and why

| Before (PR #46 and PR #22 as opened) | Now |
|---|---|
| Settings talks to the companion over the bridge socket, capability `pair` (`src/app_ctl.rs`) | Settings talks to the companion it started, over that process's stdin and stdout. The bridge has no `pair` capability any more |
| Two device lists: browsers in `remote-devices.json`, apps in `app-devices.json` (`src/app_devices.rs`, `src/app_pairing.rs`) | One list for browsers and apps: `~/.playdown/remote-devices.json`, in `src/devices.rs`. The pairing window is in `src/pairing.rs`, the person's decisions in `src/control.rs` |
| One code, single use, 5 minutes | One pairing window of 10 minutes with two codes: 6 digits for a browser, 8 characters for an app. A code works for several devices while the window is open |
| Access is chosen once, at approval | Access is chosen at approval and can be changed later in Settings |
| A look-only device may run every read command, on any path | A look-only device reads only inside the folders that are open in Playdown |
| Any number of paired devices | At most 12, browsers and apps together |
| Tab text: "Pair a phone or tablet…" | "Pair a device…", then "In the Playdown app" in the dialog |

Why the bridge was dropped for pairing: every connected companion got the pairing lines, and a
companion without pairing left the dialog waiting for a code. A pipe to one known process has
neither problem. It also leaves one place that says who is paired and what each device may do.

## What stays as it is (no change in the app)

- The QR link: `playdown://pair?c=K7Q2-9XMF&a=100.88.14.7%3A7423&a=192.168.1.20%3A7423&n=my-mac`,
  Tailscale addresses first, at most 6.
- The six digits: first 4 bytes of `SHA-256("<CODE>:<nonce>")`, big-endian, modulo 1,000,000.
  Your vector still holds (`K7Q2-9XMF`, `nonce-a` gives `129724`), and it is asserted in
  playdown-remote too.
- `GET /info` answers `proto: 2`, so the check in `mobile/src-tauri/src/pair.rs` stays.
- `POST /pair` body (`code`, `deviceName`, `platform`, `nonce`) and its 200 answer (`token`,
  `access`, `deviceId`, `computerName`). Waiting 135 seconds on one connection is right: the
  computer answers within 120.
- `GET /ws?dt=<token>`; status 401 means the device was removed, never retry.
- `{"op":"ping"}` is answered with `{"ev":"pong"}`. A connection that sent nothing for 45 seconds
  is closed, as in PR #22.
- `hello` carries `proto`, `version` and `view_only`.
- `rpc` and `rpc_result`, `fs_change`, `workspaces`, `rename`, and terminal output only for the
  sessions a device attached: as in PR #22.
- Known errors: `invalid_or_expired`, `declined`, `timeout`, `cancelled`. (`cancelled` now comes
  with status 409 instead of 410. The app reads the `error` text, so nothing changes.)

## What to change in the app

### 1. Three new answers from `POST /pair`

Add texts in `src/tablet/paircode.ts` (`pairErrorText`):

| Status | `error` | Meaning | Suggested text |
|---|---|---|---|
| 429 | `busy` | Another app is waiting for its answer. One is asked about at a time | "Another device is being paired right now. Try again in a moment." |
| 409 | `full` | 12 devices are paired | "This computer has 12 paired devices already. Remove one in Settings ▸ Devices, then try again." |
| 400 | `bad_request` | The body is wrong (a bug, not a user error) | keep the default text |

### 2. The code is not single use

A code stays valid for the whole 10 minute window and several devices can use it. Five wrong
codes close the window.

- `invalid_or_expired`: drop "already used" and the "New code" button name. For example: "That
  code is wrong, or pairing is not open. On the computer open Settings ▸ Devices ▸ Pair a device…
  and scan again."
- `mobile/README.md`: the path on the computer is now Settings ▸ Devices ▸ **Pair a device…** ▸
  **In the Playdown app**.

### 3. What the device may do can change after pairing

`mobile/src-tauri/src/monitor.rs` reads `c.access == "full"` from the value stored at pairing.
That value can be out of date: Settings can switch a device between everything and look only at
any time.

- Take it from `hello.view_only` on every connect, and write it back to the stored computer.
- When it is changed on the computer, the companion closes the device's connection. Reconnect as
  usual and read `hello` again. This is not a removal: a removal is the 401.
- The companion refuses input and writes from a look-only device, so a stale value in the app
  cannot do harm. It only shows buttons that do nothing.

### 4. A look-only device reads only inside the open folders

New in this PR (`src-tauri/src/rpc.rs`, described in `BRIDGE_PROTOCOL.md`). For a look-only
device these commands answer `ok: false` with `error: "outside the folders open in Playdown"`
when a path is not inside the `root` of an entry in `workspaces`: `list_dir_tree`, `is_dir`,
`read_file`, `fs_read_stamped`, `read_image_data_url`, `is_git_repo`, `search_in_files`,
`git_head_content`, `fs_watch`. A path that does not exist gets the same answer as one that
does. `agent_usage` leaves out folders that are not open. With no folder open, a look-only
device reads no file at all. A device that may do everything is not limited.

- On a look-only device, offer only the folders from `workspaces`: no folder picker that walks
  the whole disk, no typed path.
- Show that error as a line of text, not as an empty tree or an empty file.

Why: a device paired to look should see the work that is on screen, not every file the user can
read. This matters most on plain Wi-Fi, where the token can be read by others on the network.

### 5. Say which address is not encrypted

Already there, keep it. The computer now shows the same warning before approval and in the device
list ("Wi-Fi, not encrypted"). Over plain Wi-Fi the code, the answer and the token travel as plain
text: anyone on the same network can read the token and use it until the device is removed. The
maintainer allows this with the warning. Keep trying the Tailscale address first.

## What happens to playdown-remote PR #22

Replaced, because PR #46 no longer sends `pair_open` over the bridge, so that pairing window
would never open:

- `src/app_ctl.rs`, `src/app_devices.rs`, `src/app_pairing.rs` and the `--app-devices` flag.
- `pair` in the `caps` of the bridge `hello`, and the `pair_*`, `device_*` and `devices` lines on
  the bridge.
- The `sha2` dependency: `ring`, which the companion already has, does the hashing.
- `tests/e2e-pair.mjs` and `tests/fake_bridge.py`: the same ground is covered in `cargo test`
  now, with a stand-in for Playdown on the bridge socket, so it runs in CI.

Kept, on top of the one device list:

- `rpc` with its list of allowed commands; `cid` and `ro` set by the companion, never taken from
  the device. `ro` follows the device's access as it is now, not as it was at pairing. Only an app
  connection (`dt`) can send `rpc`: a browser gets `not available on this connection`. While
  Playdown is not running the answer is `Playdown is not running`, at once.
- An `rpc_result` or `fs_change` is handed to the connection that asked, and is no longer put on
  the line that every phone reads.
- The heartbeat and the 45 second limit, joined with the page's own check for a computer that
  went to sleep. A WebSocket ping frame counts as a sign of life too.
- `GET /auth?dt=<token>`: 204 for a paired app, 401 for a removed one.
- `workspaces` replayed to a new device, terminal output only for attached sessions (attach again
  after a reconnect), `rename`, `client_gone`, and `proto: 2`.

## Trying the app against the new companion

Once the branch of PR #22 has been updated, from a terminal and without Playdown's Settings:

```bash
gh pr checkout 22 --repo z-alamsyah/playdown-remote
cargo build --release
./target/release/playdown-remote --port 7424
```

Playdown must run with Remote access on (the companion needs its bridge socket). The other port
keeps it apart from the companion Playdown starts itself on 7423. The QR carries the port; when
typing the address by hand, add `:7424`.

Then type `pair` in that terminal. It prints the 8 character code, the addresses and the QR for
the app. When the app asks, the terminal shows who it is and six digits: type `approve`, `approve
view` (look only) or `deny`. `devices` lists what is paired, `revoke <number>` removes one.

With Playdown: build this branch of PR #46, put the companion binary where Playdown finds it
(`~/.local/bin/playdown-remote`), and use Settings ▸ Devices.

## Reference: the three calls

`GET /info`, no key needed:

```json
{ "name": "my-mac", "proto": 2, "version": "0.7.0", "pairing": true }
```

`POST /pair`, JSON of at most 4096 bytes. `nonce`: 8 to 64 letters, digits, `-` or `_`, new for
each request (your 32 hex digits are fine).

| Status | Body |
|---|---|
| 200 | `{"token","access","deviceId","computerName"}`, `access` is `full` or `view` |
| 400 | `{"error":"bad_request"}` |
| 403 | `{"error":"invalid_or_expired"}` or `{"error":"declined"}` |
| 408 | `{"error":"timeout"}` |
| 409 | `{"error":"cancelled"}` or `{"error":"full"}` |
| 429 | `{"error":"busy"}` |

`GET /ws?dt=<token>`: the bridge protocol as JSON text frames. 401 on the upgrade means removed.
The first frame is `{"ev":"hello","proto":2,"view_only":false,...}`.
