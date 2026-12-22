import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { ui } from "./stores/ui.svelte";
import { isRemote } from "./tauri/fs";

const platform = typeof navigator !== "undefined" ? navigator.platform.toLowerCase() : "";

/** What the OS calls "show this file in its folder". */
export const REVEAL_LABEL = platform.includes("mac")
  ? "Reveal in Finder"
  : platform.includes("win")
    ? "Reveal in File Explorer"
    : "Open Containing Folder";

/** Open the OS file manager at a file or folder on this computer (selected there). */
export function reveal(path: string) {
  if (isRemote(path)) return;
  revealItemInDir(path).catch((e) => ui.flash(`Couldn't show it in the file manager: ${e}`));
}
