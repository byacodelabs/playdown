export interface MenuItem {
  label: string;
  action: () => void;
  danger?: boolean;
  separator?: boolean;
}

export interface ContextMenuState {
  x: number;
  y: number;
  items: MenuItem[];
}

export interface PromptState {
  title: string;
  placeholder?: string;
  value?: string;
  confirmLabel?: string;
  /** Multi-line input (textarea; Cmd/Ctrl+Enter submits). */
  multiline?: boolean;
  /** Muted context shown above the input (e.g. the quoted text). */
  detail?: string;
  onSubmit: (value: string) => void;
}

/** Transient UI: context menu, prompt modal, sidebar selection. */
class UI {
  menu = $state<ContextMenuState | null>(null);
  prompt = $state<PromptState | null>(null);
  /** Currently selected node in the sidebar tree (for ⌘C copy path, etc.). */
  selectedPath = $state<string | null>(null);
  selectedIsDir = $state(false);
  /** Rows picked with ⌘-click (Ctrl-click off macOS) or Shift-click, in
   *  tree order; empty when only selectedPath is selected. selectedPath
   *  stays the anchor a Shift-click extends from. */
  multi = $state<string[]>([]);
  /** A path the file explorer is asked to show: its folders open up to it. The tree reads
   *  this; showInExplorer (explorerReveal.ts) sets it and clears it again. */
  revealTarget = $state<string | null>(null);
  /** File marked via "Select for Compare" (file-compare flow). */
  compareLeft = $state<string | null>(null);
  /** Transient toast (errors, confirmations). */
  notice = $state<{ text: string; kind: "error" | "ok" } | null>(null);
  /** Settings tab asked for from elsewhere (the Meters view's "Connect in
   *  Settings"); App opens Settings, which takes it and clears it. */
  settingsTab = $state<string | null>(null);
  private noticeTimer: ReturnType<typeof setTimeout> | undefined;

  flash(text: string, kind: "error" | "ok" = "error", ms = 4000) {
    this.notice = { text, kind };
    clearTimeout(this.noticeTimer);
    this.noticeTimer = setTimeout(() => (this.notice = null), ms);
  }

  select(path: string, isDir: boolean) {
    this.selectedPath = path;
    this.selectedIsDir = isDir;
    this.multi = [];
  }

  /** Everything selected in the tree. */
  get selection(): string[] {
    if (this.multi.length) return this.multi;
    return this.selectedPath ? [this.selectedPath] : [];
  }

  isSelected(path: string): boolean {
    return this.multi.length ? this.multi.includes(path) : this.selectedPath === path;
  }

  /** ⌘-click: add or remove one row, keeping the others. */
  toggleSelect(path: string, isDir: boolean) {
    const cur = this.selection;
    if (cur.includes(path)) {
      const rest = cur.filter((p) => p !== path);
      this.multi = rest.length > 1 ? rest : [];
      if (this.selectedPath === path) this.selectedPath = rest[rest.length - 1] ?? null;
      return;
    }
    this.multi = [...cur, path];
    this.selectedPath = path;
    this.selectedIsDir = isDir;
  }

  /** Shift-click: the rows from the anchor to here (paths in tree order). */
  selectRange(paths: string[]) {
    this.multi = paths.length > 1 ? paths : [];
  }

  clearSelection() {
    this.selectedPath = null;
    this.multi = [];
  }

  showMenu(x: number, y: number, items: MenuItem[]) {
    this.menu = { x, y, items };
  }
  closeMenu() {
    this.menu = null;
  }

  showPrompt(state: PromptState) {
    this.prompt = state;
  }
  closePrompt() {
    this.prompt = null;
  }
}

export const ui = new UI();
