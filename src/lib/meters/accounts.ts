// Extra Claude Code / Codex accounts: each lives in a folder of its own,
// which the agent's own variable selects. Shared by Meters and Settings.

/** The default login command, and the variable that points an agent at
 *  another account's folder. */
const AGENTS: Record<string, { login: string; folderVar: string }> = {
  claude: { login: "claude auth login", folderVar: "CLAUDE_CONFIG_DIR" },
  codex: { login: "codex login", folderVar: "CODEX_HOME" },
};

export const canLogin = (id: string) => id in AGENTS;

/** "/Users/me/.claude-work" -> "~/.claude-work". */
export function homeShort(path: string): string {
  return path.replace(/^\/(?:Users|home)\/[^/]+(?=\/)/, "~");
}

/** "/Users/me/.claude-work" -> "work": short enough for a card title. */
export function folderTag(path: string): string {
  const base = path.split("/").filter(Boolean).pop() ?? path;
  return base.replace(/^\./, "").replace(/^(claude|codex)[-_]/, "") || base;
}

/** What a terminal runs to log in to this account. The folder goes in
 *  quoted, exactly as stored: Claude Code names the Keychain item after
 *  that exact text, and quota-axi gets the same text. */
export function loginCommand(id: string, folder: string | null): string | null {
  const a = AGENTS[id];
  if (!a) return null;
  if (!folder) return a.login;
  return `${a.folderVar}='${folder.replace(/'/g, `'\\''`)}' ${a.login}`;
}
