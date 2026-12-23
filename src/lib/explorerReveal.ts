import { workspace } from "./stores/workspace.svelte";
import { settings } from "./stores/settings.svelte";
import { ui } from "./stores/ui.svelte";

/** Is `path` inside the folder open in the file explorer? */
export function inWorkspace(path: string): boolean {
  const root = workspace.root?.replace(/[/\\]+$/, "");
  return !!root && (path.startsWith(root + "/") || path.startsWith(root + "\\"));
}

/** Show `path` in the file explorer: bring the Files view up, open the folders down to it,
 *  select it and scroll it into view. False when it is not in the open folder (so there is
 *  no row to show). Does not take the keyboard focus. */
export async function showInExplorer(path: string, isDir: boolean): Promise<boolean> {
  if (!inWorkspace(path)) return false;
  if (!settings.sidebarVisible || !settings.sideViews.includes("files")) settings.showSideView("files");
  if (settings.sideFolded.includes("files")) settings.toggleSideFold("files");
  ui.select(path, isDir);
  ui.revealTarget = path;
  // The rows of nested folders appear one frame after their parent opens.
  let shown = false;
  for (let i = 0; i < 30 && !shown; i++) {
    await new Promise((r) => requestAnimationFrame(r));
    const row = document.querySelector(`.filetree .row[data-path="${CSS.escape(path)}"]`);
    if (row) {
      row.scrollIntoView({ block: "nearest" });
      shown = true;
    }
  }
  ui.revealTarget = null;
  return shown;
}
