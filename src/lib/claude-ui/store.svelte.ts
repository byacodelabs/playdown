// Registry of chat-UI Claude sessions. Each one is a row in the terminal list
// (terminal store, kind "claude-ui"); this store owns the process side.

import { homeDir } from "@tauri-apps/api/path";
import { terminal } from "../stores/terminal.svelte";
import { settings } from "../stores/settings.svelte";
import { workspace } from "../stores/workspace.svelte";
import { ui } from "../stores/ui.svelte";
import type { ClaudeUiSession } from "./session.svelte";
import { forgetPhone } from "./remote-boot";

class ClaudeUiStore {
  private sessions = new Map<string, ClaudeUiSession>();
  /** "Resume Claude session…" picker. */
  pickerOpen = $state(false);

  get(id: string): ClaudeUiSession | undefined {
    return this.sessions.get(id);
  }

  /** Claude UI sessions run on this computer, in the open folder. */
  async folder(): Promise<string | null> {
    if (workspace.host) {
      ui.flash("Claude UI sessions run on this computer. Use a terminal for server folders.");
      return null;
    }
    return workspace.root ?? (await homeDir().catch(() => null));
  }

  /** A new chat-UI session (the process starts with the first message), or a
   *  past one (`resume`), shown in the terminal list. */
  async open(opts: { resume?: string; title?: string } = {}): Promise<string | null> {
    if (opts.resume) {
      const open = terminal.sessions.find(
        (s) => s.kind === "claude-ui" && this.sessions.get(s.id)?.sessionId === opts.resume,
      );
      if (open) {
        terminal.setActive(open.id);
        return open.id;
      }
    }
    const cwd = await this.folder();
    if (!cwd) return null;
    if (!settings.terminalOpen) void settings.setTerminalOpen(true);
    // The chat UI's code is fetched on first use, not at startup.
    const [{ ClaudeUiSession }] = await Promise.all([import("./session.svelte"), import("./ClaudeView.svelte")]);
    const id = terminal.createClaudeUi(opts.title);
    const s = new ClaudeUiSession(
      id,
      cwd,
      {
        status: (st) => terminal.setClaudeStatus(id, st),
        title: (t) => terminal.setTitle(id, t),
      },
      opts.resume,
    );
    this.sessions.set(id, s);
    if (opts.resume) void s.loadHistory(opts.title);
    return id;
  }

  /** A past session in a plain terminal (`claude --resume <id>`). */
  openInTerminal(sessionId: string, title?: string) {
    if (!/^[0-9a-f-]{36}$/i.test(sessionId)) return;
    if (!settings.terminalOpen) void settings.setTerminalOpen(true);
    terminal.create(`${settings.agentCommand || "claude"} --resume ${sessionId}`, true, { custom: title });
  }

  /** Move a UI session to a terminal: stop the UI process, then resume the
   *  same conversation in a PTY in the same row. Only between turns. */
  async handOff(id: string) {
    const s = this.sessions.get(id);
    if (!s) return;
    const sid = s.sessionId;
    if (!sid || !/^[0-9a-f-]{36}$/i.test(sid)) {
      ui.flash("Send a message first: this session has nothing to continue yet.");
      return;
    }
    if (!s.canHandOff) {
      ui.flash("Claude is working. Wait until the turn ends (or stop it), then try again.");
      return;
    }
    // Resolves once the chat's process has exited, so the terminal's
    // `claude --resume` never shares the session file with a dying process.
    await this.dispose(id);
    terminal.convertToTerminal(id, `${settings.agentCommand || "claude"} --resume ${sid}`, s.cwd);
  }

  /** The row was closed (its ClaudeView unmounted): end the process. */
  async dispose(id: string) {
    const s = this.sessions.get(id);
    if (!s) return;
    this.sessions.delete(id);
    forgetPhone(id);
    await s.dispose();
  }
}

export const claudeUi = new ClaudeUiStore();
