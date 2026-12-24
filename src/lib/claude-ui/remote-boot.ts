// The phone side of chat-UI sessions (remote.ts) is only loaded when a phone
// first asks for something: the chat UI's code is fetched on first use, not at
// startup, and a phone connecting must not change that. This file is the small
// part that is always there: it listens for the bridge's requests and loads
// remote.ts when the first one arrives.

import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { terminal } from "../stores/terminal.svelte";
import type { Req } from "./remote";

type Remote = typeof import("./remote");
let loaded: Remote | null = null;
let loading: Promise<Remote> | null = null;

/** One import, in order: requests that arrive while it loads wait their turn. */
function remote(): Promise<Remote> {
  loading ??= import("./remote").then((m) => (loaded = m));
  return loading;
}

// Events reach every window; exactly one acts. A request that names a window
// (`ws`: opening a chat in a project) goes to that window; one about a session
// goes to the window that holds the session; anything else (older companions)
// to the main window, as before.
const label = () => getCurrentWebviewWindow().label;
const owns = (id: unknown) => typeof id === "string" && terminal.sessions.some((x) => x.id === id);
const mine = (m: { ws?: unknown; id?: unknown }) =>
  typeof m.ws === "string" ? label() === m.ws : m.id !== undefined ? owns(m.id) : label() === "main";

void listen<Req & { ws?: string }>("bridge://ui", (e) => {
  if (mine(e.payload)) void remote().then((m) => m.handleUi(e.payload));
});
void listen<string>("bridge://ui-attach", (e) => {
  if (owns(e.payload)) void remote().then((m) => m.uiRemote.attach(e.payload));
});
void listen<string>("bridge://ui-detach", (e) => {
  if (owns(e.payload)) void remote().then((m) => m.uiRemote.detach(e.payload));
});

/** A chat row was closed: stop telling phones about it. */
export function forgetPhone(id: string) {
  loaded?.uiRemote.forget(id);
}
