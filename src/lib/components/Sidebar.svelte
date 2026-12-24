<script lang="ts">
  import { device } from "../device";
  import type { Side } from "../types";
  import { workspace } from "../stores/workspace.svelte";
  import { settings } from "../stores/settings.svelte";
  import { ui } from "../stores/ui.svelte";
  import {
    promptNewEntry,
    promptRename,
    selectedDir,
    moveEntries,
    deleteEntries,
    closeFolder,
  } from "../fileActions";
  import FileTree from "./FileTree.svelte";
  import UploadBar from "./UploadBar.svelte";
  import { drag } from "../stores/drag.svelte";
  import { shortHost } from "../stores/servers.svelte";
  import { splitRemote } from "../tauri/fs";
  import { SIDE_VIEWS, hiddenSideViews, type SideView } from "../stores/settings.svelte";
  import ServerPanel from "./ServerPanel.svelte";
  import MetersPanel from "./MetersPanel.svelte";
  import Outline from "./Outline.svelte";
  import { groups } from "../stores/groups.svelte";
  import { AGENT_SETUP_PATH } from "../fileKind";

  /** Width of the tab rail that stays when the sidebar is collapsed. */
  const RAIL = 38;

  const TITLES: Record<SideView, string> = {
    files: "Files",
    servers: "Servers",
    meters: "Meters",
    outline: "Outline",
  };
  const ICONS: Record<SideView, string> = {
    files:
      '<path d="M4 20h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.66-.9l-.82-1.2A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13c0 1.1.9 2 2 2Z"/>',
    servers:
      '<rect x="3" y="3" width="18" height="7" rx="2"/><rect x="3" y="14" width="18" height="7" rx="2"/><path d="M7 6.5h.01"/><path d="M7 17.5h.01"/>',
    meters: '<path d="M12 14l3.5-3.5"/><path d="M3.3 17a9 9 0 1 1 17.4 0"/><circle cx="12" cy="14" r="1.2"/>',
    outline: '<path d="M4 6h16"/><path d="M8 12h12"/><path d="M12 18h8"/>',
  };
  const HINTS: Record<SideView, string> = {
    files: "Files (⌘B collapses the sidebar)",
    servers: "Servers: connect over SSH or Tailscale",
    meters: "Meters: CPU, memory, agent tokens and plan limits",
    outline: "Outline of the open document",
  };

  const shown = (v: SideView) => settings.sidebarVisible && settings.sideViews.includes(v);
  // Agent setup is a table too wide for the sidebar: its rail icon opens a
  // tab in the editor area and lights up while that tab is in front.
  const setupActive = $derived(groups.activeTab?.path === AGENT_SETUP_PATH);

  let { side }: { side: Side } = $props();

  function onKey(e: KeyboardEvent) {
    // Enter on a selected node → rename (prevent the row button's activation).
    if (e.key === "Enter" && ui.selectedPath && !ui.multi.length) {
      e.preventDefault();
      promptRename(ui.selectedPath);
    }
    // ⌘⌫ (or Delete) moves the selection to Trash, after one confirmation.
    if ((e.key === "Backspace" && (e.metaKey || e.ctrlKey)) || e.key === "Delete") {
      if (!ui.selection.length) return;
      e.preventDefault();
      void deleteEntries(ui.selection);
    }
    if (e.key === "Escape" && ui.multi.length) {
      e.preventDefault();
      ui.select(ui.selectedPath ?? ui.multi[0], ui.selectedIsDir);
    }
  }

  // The destination folder is resolved on every pointer move (see dnd.ts) and
  // published on the drag store, so the highlight and this drop always agree.
  function onTreeUp() {
    const d = drag.data;
    if (d?.kind === "node" && drag.dropPath) void moveEntries(d.paths ?? [d.path], drag.dropPath);
  }

  const clamp = (v: number, a: number, b: number) => Math.max(a, Math.min(b, v));

  function startResize(e: PointerEvent) {
    e.preventDefault();
    const startX = e.clientX;
    const startW = settings.sidebarWidth;
    const move = (ev: PointerEvent) => {
      const dx = ev.clientX - startX;
      const next = side === "left" ? startW + dx : startW - dx;
      settings.sidebarWidth = clamp(next, 160, window.innerWidth * 0.5);
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      void settings.setSidebarWidth(settings.sidebarWidth);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  }
</script>

<aside
  class="sidebar side-shell panel-{side}"
  class:collapsed={!settings.sidebarVisible}
  style="width: {settings.sidebarVisible ? settings.sidebarWidth : RAIL}px"
>
  {#if settings.sidebarVisible}
    <button class="panel-resize {side}" aria-label="Resize sidebar" onpointerdown={startResize}></button>
  {/if}
  <nav class="side-rail" aria-label="Sidebar views">
    {#each SIDE_VIEWS.filter((x) => !hiddenSideViews.list.includes(x)) as v (v)}
      <button
        class="rail-btn"
        class:on={shown(v)}
        title={HINTS[v]}
        aria-pressed={shown(v)}
        onclick={() => settings.toggleSideView(v)}
      >
        <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">{@html ICONS[v]}</svg>
      </button>
    {/each}
    <span class="rail-sep" aria-hidden="true"></span>
    <button
      class="rail-btn"
      class:on={setupActive}
      title="Agent setup: the skills, rules and subagents each agent reads (beta)"
      aria-label="Agent setup"
      onclick={() => groups.openAgentSetup()}
    >
      <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 10h18"/><path d="M3 15h18"/><path d="M10 4v16"/></svg>
    </button>
  </nav>
  {#if settings.sidebarVisible}
    <div class="side-stack">
      {#each settings.sideViews as v (v)}
        {@const folded = settings.sideFolded.includes(v)}
        <section class="side-sec sec-{v}" class:folded>
          <header class="side-sec-head">
            <button class="side-sec-toggle" aria-expanded={!folded} onclick={() => settings.toggleSideFold(v)}>
              <svg class="side-chev" width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m9 6 6 6-6 6" /></svg>
              <span class="side-sec-title" title={v === "files" ? (workspace.root ?? "") : ""}>
                {v === "files" ? workspace.rootName || "Files" : TITLES[v]}
              </span>
            </button>
            {#if v === "files" && !folded}
              <div class="sidebar-actions">

              {#if workspace.root}
                <button class="icon-btn" title="New file" onclick={() => promptNewEntry(selectedDir()!, false)} aria-label="New file">
                  <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z" />
                    <path d="M14 2v5h5" />
                    <path d="M12 11v6" /><path d="M9 14h6" />
                  </svg>
                </button>
                <button class="icon-btn" title="New folder" onclick={() => promptNewEntry(selectedDir()!, true)} aria-label="New folder">
                  <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M4 20h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.66-.9l-.82-1.2A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13c0 1.1.9 2 2 2Z" />
                    <path d="M12 10v6" /><path d="M9 13h6" />
                  </svg>
                </button>
                <button class="icon-btn" title="Refresh" onclick={() => workspace.refresh()} aria-label="Refresh">
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8" />
                    <path d="M21 3v5h-5" />
                    <path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16" />
                    <path d="M8 16H3v5" />
                  </svg>
                </button>
                {#if !device.remote}
                <button class="icon-btn" title="Close folder" onclick={() => closeFolder()} aria-label="Close folder">
                  <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M4 20h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.66-.9l-.82-1.2A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13c0 1.1.9 2 2 2Z" />
                    <path d="m9.5 10.5 5 5" /><path d="m14.5 10.5-5 5" />
                  </svg>
                </button>
                {/if}
              {/if}
              <!-- A device switches projects from its own screens, not here. -->
              {#if !device.remote}
              <button class="icon-btn" title="Open folder (⌘O)" onclick={() => workspace.openFolder()} aria-label="Open folder">
                <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                  <path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2" />
                </svg>
              </button>
              {/if}
              </div>
            {/if}
          </header>
          {#if !folded}
            {#if v === "files"}
              <!-- svelte-ignore a11y_no_static_element_interactions -->
              <div class="side-sec-body files-body" onkeydown={onKey}>
  {#if workspace.host}
                  {@const where = splitRemote(workspace.root)?.path ?? ""}
                  <div class="srv-where" title="{where} on {workspace.host}">
                    <span class="srv-badge">{shortHost(workspace.host)}</span><span class="srv-path">{where}</span>
                  </div>
                {/if}
                <!-- svelte-ignore a11y_no_static_element_interactions -->
                <div
                class="tree"
                class:root-drop={drag.dropPath !== null && drag.dropPath === workspace.root}
                onpointerup={onTreeUp}
>
                  {#if workspace.loading}
                    <div class="muted">Loading…</div>
                  {:else if !workspace.root}
                    <div class="muted">Open a folder, or drag one onto the window.</div>
                  {:else if workspace.error}
                    <div class="muted">Can't show this folder: {workspace.error}</div>
                  {:else if workspace.tree.length === 0}
                    <div class="muted">No markdown files found.</div>
                  {:else}
                    <FileTree nodes={workspace.tree} depth={0} />
                    {#if workspace.truncated}
                      <div class="muted small tree-note">This folder is very large: only part of it is shown.</div>
                    {/if}
                  {/if}
                </div>
                <UploadBar />
              </div>
            {:else}
              <div class="side-sec-body">
                {#if v === "servers"}<ServerPanel />{:else if v === "meters"}<MetersPanel />{:else}<Outline />{/if}
              </div>
            {/if}
          {/if}
        </section>
      {/each}
    </div>
  {/if}
</aside>
