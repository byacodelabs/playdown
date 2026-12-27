// Fork from a message, asked for by a device (`ui_open` with `fork`): the real
// store.svelte.ts and the real answer in remote.ts, on stand-ins for the rest.
import assert from "node:assert/strict";
import { registerHooks, stripTypeScriptTypes } from "node:module";
import { readFileSync } from "node:fs";
import { compileModule } from "svelte/compiler";

const calls = (globalThis.calls = []);
const opened = (globalThis.opened = []);
globalThis.windowFolder = "/work/b";
const STAND_INS = {
  "@tauri-apps/api/core": `export const invoke = async (cmd, args) => { calls.push([cmd, args]); return null; };`,
  "@tauri-apps/api/path": `export const homeDir = async () => "/home";`,
  "@tauri-apps/api/webviewWindow": `export const getCurrentWebviewWindow = () => ({ label: "main" });`,
  "../stores/terminal.svelte": `export const terminal = { sessions: [], displayName: () => "Cart", createClaudeUi() { const id = "n" + this.sessions.length; this.sessions.push({ id, kind: "claude-ui" }); return id; }, setActive() {} };`,
  "../stores/settings.svelte": `export const settings = { terminalOpen: true, setTerminalOpen: async () => {} };`,
  "../stores/workspace.svelte": `export const workspace = { get root() { return windowFolder; }, host: null };`,
  "../stores/ui.svelte": `export const ui = { flash: (m) => calls.push(["flash", m]) };`,
  "./session.svelte": `export class ClaudeUiSession { constructor(id, cwd, hooks, resume, fork) { Object.assign(this, { id, cwd, fork, draft: "" }); opened.push(this); } loadHistory(title) { this.title = title; } }`,
  "./ClaudeView.svelte": `export default {};`,
  "./remote-boot": `export const forgetPhone = () => {};`,
};
registerHooks({
  resolve(spec, ctx, next) {
    if (ctx.parentURL?.includes("/src/") && spec in STAND_INS) return { url: `standin:${spec}`, shortCircuit: true };
    try {
      return next(spec, ctx);
    } catch (e) {
      if (spec.startsWith(".") && !spec.endsWith(".ts")) return next(`${spec}.ts`, ctx);
      throw e;
    }
  },
  load(url, ctx, next) {
    if (url.startsWith("standin:")) return { format: "module", source: STAND_INS[url.slice(8)], shortCircuit: true };
    if (!url.endsWith(".svelte.ts")) return next(url, ctx);
    const js = stripTypeScriptTypes(readFileSync(new URL(url), "utf8"), { mode: "transform" });
    return { format: "module", source: compileModule(js, { filename: url, generate: "client" }).js.code, shortCircuit: true };
  },
});
const { forkPlan } = await import("../src/lib/claude-ui/fork.ts");
const { claudeUi } = await import("../src/lib/claude-ui/store.svelte.ts");
const { handleUi } = await import("../src/lib/claude-ui/remote.ts");

// Where a fork starts.
const turns = [
  { key: "k1", user: { text: "one" }, lastUuid: "u1" },
  { key: "k2", user: { text: "two" } },
  { key: "k3", user: { text: "three" }, lastUuid: "u3" },
  { key: "k4", user: null, lastUuid: "u4" },
];
assert.deepEqual(forkPlan(turns, false, "sid", "k3"), { at: "u1", text: "three" }, "the last reply there is before it");
assert.deepEqual(forkPlan(turns, false, "sid", "k1"), { text: "one" }, "the first message: nothing before it");
assert.deepEqual(forkPlan(turns, true, "sid", "k1"), { why: "unloaded" });
assert.deepEqual(forkPlan(turns, false, null, "k3"), { why: "empty" });
assert.deepEqual(forkPlan(turns, false, "sid", "k4"), { why: "gone" }, "not a message of the person");
assert.deepEqual(forkPlan(turns, false, "sid", "nope"), { why: "gone" });

// A chat that runs in folder A, in a window that shows folder B by now.
const from = { id: "c1", cwd: "/work/a", sessionId: "sid", chat: { turns, truncated: false } };
const get = claudeUi.get.bind(claudeUi);
claudeUi.get = (id) => (id === "c1" ? from : get(id));
const ask = async (fork, cid = "q-1") => {
  calls.length = opened.length = 0;
  await handleUi({ op: "ui_open", fork, cid });
};

await ask({ id: "c1", k: "k3" });
assert.equal(opened.length, 1);
assert.equal(opened[0].cwd, "/work/a", "the folder of the chat, not of the window");
assert.deepEqual(opened[0].fork, { id: "sid", at: "u1" });
assert.equal(opened[0].draft, "", "the message is in the composer of the phone");
assert.equal(opened[0].title, "Fork: Claude");
assert.deepEqual(calls, [], "no answer: the new session is the answer");

// Refused: nothing opens, nothing flashes on the computer, and the phone hears why.
const refused = async (fork, id, why) => {
  await ask(fork);
  assert.equal(opened.length, 0);
  assert.deepEqual(calls, [["bridge_ui_ack", { id, cid: "q-1", ok: false, why }]]);
};
await refused({ id: "c1", k: "nope" }, "c1", "gone");
await refused({ id: "c1" }, "c1", "gone");
await refused({ id: "c9", k: "k3" }, "c9", "gone");
from.sessionId = null;
await refused({ id: "c1", k: "k3" }, "c1", "empty");
from.sessionId = "sid";
from.chat.truncated = true;
await refused({ id: "c1", k: "k1" }, "c1", "unloaded");
await ask({ id: "c1", k: "nope" }, null);
assert.deepEqual([opened.length, calls.length], [0, 0], "a device that sent no cid gets no answer");

// On the desktop itself: the message goes in the composer, a refusal is shown there.
calls.length = opened.length = 0;
assert.equal(await claudeUi.forkFrom(from, "k3"), null);
assert.deepEqual([opened[0].cwd, opened[0].draft], ["/work/a", "three"]);
assert.equal(await claudeUi.forkFrom(from, "k1"), "unloaded");
assert.equal(calls[0][0], "flash");
console.log("fork ok");
