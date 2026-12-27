/** Where a session forked from a message starts ("Fork session from here"). */

/** Why there is no fork: the chat or the message is not here (`gone`), what came
 *  before the message is not loaded (`unloaded`), or nothing was sent yet (`empty`). */
export type NoFork = "gone" | "unloaded" | "empty";

interface ForkTurn {
  key: string;
  user?: { text: string } | null;
  lastUuid?: string | null;
}

/** The last reply before the message (`at`; none when it is the first message)
 *  and the message itself. `truncated`: older turns are not loaded. */
export function forkPlan(turns: ForkTurn[], truncated: boolean, sessionId: string | null | undefined, turnKey: string): { at?: string; text: string } | { why: NoFork } {
  const i = turns.findIndex((t) => t.key === turnKey);
  const user = turns[i]?.user;
  if (!user) return { why: "gone" };
  for (let j = i - 1; j >= 0; j--) {
    const at = turns[j].lastUuid;
    if (at) return sessionId ? { at, text: user.text } : { why: "empty" };
  }
  return truncated ? { why: "unloaded" } : { text: user.text };
}
