// Claude Code's stream-json protocol, as far as the chat UI needs it.
// Every field is optional on purpose: the CLI adds fields between versions
// and the UI must keep working with what it gets.

export type Json = Record<string, any>;

export interface ContentBlock {
  type: string;
  text?: string;
  thinking?: string;
  id?: string;
  name?: string;
  input?: Json;
  tool_use_id?: string;
  content?: string | ContentBlock[];
  is_error?: boolean;
  source?: Json;
}

export interface ApiMessage {
  id?: string;
  role?: string;
  model?: string;
  content?: string | ContentBlock[];
  usage?: Json;
}

/** One line from stdout (stream) or one row of a transcript file. */
export interface Line extends Json {
  type?: string;
  subtype?: string;
  uuid?: string;
  /** ISO time the CLI wrote the line (stream lines and transcript rows both have it). */
  timestamp?: string;
  session_id?: string;
  parent_tool_use_id?: string | null;
  message?: ApiMessage;
  event?: Json;
}

/** A can_use_tool request waiting for the user. */
export interface PermissionRequest {
  requestId: string;
  toolName: string;
  displayName?: string;
  input: Json;
  description?: string;
  toolUseId?: string;
  suggestions?: Json[];
  blockedPath?: string;
}

let seq = 0;
export function requestId(): string {
  seq += 1;
  return `pd-${Date.now().toString(36)}-${seq}`;
}

export function userLine(text: string, images: { mediaType: string; data: string }[] = []): string {
  const content: ContentBlock[] = [];
  for (const im of images) {
    content.push({ type: "image", source: { type: "base64", media_type: im.mediaType, data: im.data } });
  }
  content.push({ type: "text", text });
  return JSON.stringify({
    type: "user",
    message: { role: "user", content: images.length ? content : text },
    parent_tool_use_id: null,
    session_id: "",
  });
}

export function controlLine(id: string, request: Json): string {
  return JSON.stringify({ type: "control_request", request_id: id, request });
}

export function allowLine(req: PermissionRequest, updatedInput?: Json, updatedPermissions?: Json[]): string {
  const response: Json = { behavior: "allow", updatedInput: updatedInput ?? req.input };
  if (updatedPermissions?.length) response.updatedPermissions = updatedPermissions;
  return JSON.stringify({
    type: "control_response",
    response: { subtype: "success", request_id: req.requestId, response },
  });
}

export function denyLine(req: PermissionRequest, message: string, interrupt = false): string {
  return JSON.stringify({
    type: "control_response",
    response: {
      subtype: "success",
      request_id: req.requestId,
      response: { behavior: "deny", message: message || "The user declined this action.", interrupt },
    },
  });
}

/** Answer a control request the UI doesn't handle, so nothing waits on it. */
export function unsupportedLine(id: string, subtype: string): string {
  return JSON.stringify({
    type: "control_response",
    response: { subtype: "error", request_id: id, error: `${subtype} is not supported by Playdown` },
  });
}

/** Text of a tool_result's content (string or blocks). */
export function resultText(content: unknown): string {
  if (typeof content === "string") return content;
  if (Array.isArray(content)) {
    return content
      .map((b: any) => (b?.type === "text" ? b.text : b?.type === "image" ? "[image]" : ""))
      .filter(Boolean)
      .join("\n");
  }
  return content == null ? "" : String(content);
}

/** What Shift+Tab steps through. Bypass is left out on purpose: it is picked
 *  from the menu, never reached by accident. */
export const PERMISSION_MODES = ["default", "acceptEdits", "plan", "auto"] as const;
export type PermissionMode = (typeof PERMISSION_MODES)[number] | "bypassPermissions";

/** The mode menu, in order (wording as in Claude Code). */
export const MODE_INFO: { mode: PermissionMode; label: string; hint: string; danger?: boolean }[] = [
  { mode: "default", label: "Manual", hint: "Asks before edits and most commands" },
  { mode: "acceptEdits", label: "Accept edits", hint: "Edits and deletes project files without asking" },
  { mode: "plan", label: "Plan", hint: "Explores and presents a plan before editing" },
  { mode: "auto", label: "Auto", hint: "Runs what it judges lower-risk, blocks the rest, rarely asks" },
  { mode: "bypassPermissions", label: "Bypass permissions", hint: "Runs even dangerous commands without asking", danger: true },
];

export function modeLabel(m: string): string {
  return MODE_INFO.find((x) => x.mode === m)?.label ?? m;
}
