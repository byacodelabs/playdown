/** A folder the app has open on a computer. */
export interface Project {
  name: string;
  root: string;
  /** The Playdown window it is open in on the computer (absent for a typed folder). */
  ws?: string;
  /** A session to bring up when the project opens (from a tapped notification). */
  session?: string;
}

/** Last folders typed by hand for one computer, newest first. */
export function recentFolders(computerId: string): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(`pd-recent:${computerId}`) ?? "[]");
    return Array.isArray(v) ? v.filter((x) => typeof x === "string").slice(0, 8) : [];
  } catch {
    return [];
  }
}

export function rememberFolder(computerId: string, root: string): string[] {
  const list = [root, ...recentFolders(computerId).filter((r) => r !== root)].slice(0, 8);
  localStorage.setItem(`pd-recent:${computerId}`, JSON.stringify(list));
  return list;
}

export function folderName(root: string): string {
  return root.split(/[/\\]/).filter(Boolean).pop() ?? root;
}

/** Projects seen open on a computer, newest first: offered again after the
 *  window is closed there ("recently open"). */
export function seenProjects(computerId: string): { root: string; name: string }[] {
  try {
    const v = JSON.parse(localStorage.getItem(`pd-seen:${computerId}`) ?? "[]");
    return Array.isArray(v) ? v.filter((x) => x && typeof x.root === "string").slice(0, 12) : [];
  } catch {
    return [];
  }
}

export function rememberSeen(computerId: string, open: { root: string; name: string }[]): void {
  const fresh = open.filter((w) => w.root);
  if (!fresh.length) return;
  const roots = new Set(fresh.map((w) => w.root));
  const list = [...fresh.map((w) => ({ root: w.root, name: w.name || folderName(w.root) })), ...seenProjects(computerId).filter((x) => !roots.has(x.root))].slice(0, 12);
  localStorage.setItem(`pd-seen:${computerId}`, JSON.stringify(list));
}

export function forgetSeen(computerId: string, root: string): void {
  localStorage.setItem(`pd-seen:${computerId}`, JSON.stringify(seenProjects(computerId).filter((x) => x.root !== root)));
  localStorage.setItem(`pd-recent:${computerId}`, JSON.stringify(recentFolders(computerId).filter((x) => x !== root)));
}
