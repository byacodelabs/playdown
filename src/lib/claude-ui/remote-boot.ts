// The phone side of chat-UI sessions (remote.ts) is only loaded when a phone
// first asks for something: the chat UI's code is fetched on first use, not at
// startup, and a phone connecting must not change that. This file is the small
// part that is always there: it listens for the bridge's requests and loads
// remote.ts when the first one arrives.

import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import type { Req } from "./remote";

type Remote = typeof import("./remote");
let loaded: Remote | null = null;
let loading: Promise<Remote> | null = null;

/** One import, in order: requests that arrive while it loads wait their turn. */
function remote(): Promise<Remote> {
  loading ??= import("./remote").then((m) => (loaded = m));
  return loading;
}

// Only the main window acts, like tab management in the terminal store: the
// events reach every window.
const main = () => getCurrentWebviewWindow().label === "main";

void listen<Req>("bridge://ui", (e) => {
  if (main()) void remote().then((m) => m.handleUi(e.payload));
});
void listen<string>("bridge://ui-attach", (e) => {
  if (main()) void remote().then((m) => m.uiRemote.attach(e.payload));
});
void listen<string>("bridge://ui-detach", (e) => {
  if (main()) void remote().then((m) => m.uiRemote.detach(e.payload));
});

/** A chat row was closed: stop telling phones about it. */
export function forgetPhone(id: string) {
  loaded?.uiRemote.forget(id);
}
