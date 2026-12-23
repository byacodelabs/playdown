import { workspace } from "./stores/workspace.svelte";
import { settings } from "./stores/settings.svelte";
import { ui } from "./stores/ui.svelte";

const root = () => workspace.root?.replace(/[/\\]+$/, "");

/** Is `path` inside the folder open in the file explorer? */
export function inWorkspace(path: string): boolean {
  const r = root();
  return !!r && (path.startsWith(r + "/") || path.startsWith(r + "\\"));
}

/** Show `path` in the file explorer: bring the Files view up, open the folders down to it,
 *  select it and scroll it into view. False when it is not in the open folder (so there is
 *  no row to show). The open folder itself has no row: its files are what there is to see.
 *  Does not take the keyboard focus. */
export async function showInExplorer(path: string, isDir: boolean): Promise<boolean> {
  const isRoot = !!path && path === root();
  if (!isRoot && !inWorkspace(path)) return false;
  if (!settings.sidebarVisible || !settings.sideViews.includes("files")) settings.showSideView("files");
  if (settings.sideFolded.includes("files")) settings.toggleSideFold("files");
  if (isRoot) return true;
  ui.select(path, isDir);
  ui.revealTarget = path;
  // The rows of nested folders appear one frame after their parent opens.
  let shown = false;
  for (let i = 0; i < 30 && !shown && ui.revealTarget === path; i++) {
    await new Promise((r) => requestAnimationFrame(r));
    const row = document.querySelector(`.filetree .row[data-path="${CSS.escape(path)}"]`);
    if (row) {
      row.scrollIntoView({ block: "nearest" });
      shown = true;
    }
  }
  // Another path may have been asked for meanwhile: that one is not done yet.
  if (ui.revealTarget !== path) return true;
  ui.revealTarget = null;
  return shown;
}
