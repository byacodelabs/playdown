<script lang="ts">
  // Tablet shell around the desktop Playdown components: explorer + editor
  // groups + a mirrored-terminal dock, for one computer. Phase 1/2: the folder
  // is typed by hand (projects come with Phase 3).
  import Sidebar from "../lib/components/Sidebar.svelte";
  import Layout from "../lib/components/Layout.svelte";
  import StatusBar from "../lib/components/StatusBar.svelte";
  import QuickOpen from "../lib/components/QuickOpen.svelte";
  import GlobalSearch from "../lib/components/GlobalSearch.svelte";
  import ContextMenu from "../lib/components/ContextMenu.svelte";
  import PromptModal from "../lib/components/PromptModal.svelte";
  import Dock from "./Dock.svelte";
  import { pushLayer } from "./nav";
  import { opener } from "./open";
  import { isDir } from "../lib/tauri/fs";
  import { pullRefresh } from "./pull";
  import { untrack, onMount, onDestroy } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { link } from "../remote/link.svelte";
  import { device } from "../lib/device";
  import { workspace } from "../lib/stores/workspace.svelte";
  import { groups } from "../lib/stores/groups.svelte";
  import { settings } from "../lib/stores/settings.svelte";
  import { ui } from "../lib/stores/ui.svelte";
  import type { Project } from "./project";
  import Icon from "./Icon.svelte";

  let {
    title,
    project,
    onLeave,
    onSwitch,
    onSettings,
  }: { title: string; project: Project; onLeave: () => void; onSwitch: (p: Project) => void; onSettings: () => void } = $props();

  // Phone: one thing on screen at a time, a tab bar below (Sessions · Files · Meters).
  const mq = typeof window !== "undefined" ? window.matchMedia("(max-width: 700px)") : null;
  let phone = $state(mq?.matches ?? false);
  onMount(() => {
    const f = () => (phone = mq!.matches);
    mq?.addEventListener("change", f);
    return () => mq?.removeEventListener("change", f);
  });
  type PhoneTab = "sessions" | "files" | "meters";
  let ptab = $state<PhoneTab>("sessions");
  let sessionOpen = $state(false);
  // What the computer let this device do (`hello.view_only`): editors open read-only.
  $effect(() => {
    device.readOnly = link.viewOnly;
  });
  // Opened from a notification: show the session it was about.
  $effect(() => {
    if (project.session) untrack(() => (ptab = "sessions"));
  });
  let fileOpen = $state(false);
  // A file opened from a chat: Back returns to that chat, not to the file tree.
  let returnTo = $state<string | undefined>();
  function openEditor() {
    if (fileOpen) return;
    fileOpen = true;
    pushLayer(() => {
      fileOpen = false;
      if (returnTo) ptab = "sessions";
    });
  }
  function closeEditor() {
    history.back();
  }
  // A path tapped in a chat: show the file (on a phone, full screen in the Files tab).
  $effect(() => {
    opener.file = async (path, line, from) => {
      if (await isDir(path)) throw new Error("That is a folder");
      // Read it first, so a missing file is reported before the screen changes.
      await groups.openFile(path);
      if (phone) {
        returnTo = from;
        ptab = "files";
        openEditor();
      }
      // The editor is on screen now: show the line.
      await groups.openFileAt(path, line);
    };
    return () => {
      opener.file = async () => {
        throw new Error("No folder is open");
      };
    };
  });
  // A file picked in the tree opens full screen.
  let seenTab: unknown = null;
  $effect(() => {
    const t = groups.activeTab;
    untrack(() => {
      if (phone && ready && t && t !== seenTab && ptab === "files") openEditor();
      seenTab = t;
    });
  });
  $effect(() => {
    const t = ptab;
    if (!phone) return;
    untrack(() => {
      settings.sideViews = t === "meters" ? ["meters"] : ["files"];
      settings.sidebarVisible = true;
    });
  });
  const tabName = (t: { path?: string; title?: string } | null) => t?.title ?? t?.path?.split("/").pop() ?? "file";

  let quickOpen = $state(false);
  let searchOpen = $state(false);
  let ready = $state(false);
  let switcher = $state(false);
  // As on the desktop: with no file open the session panel fills the main area.
  const termFull = $derived(settings.terminalOpen && ready && !groups.activeTab);
  const connLabel = $derived(
    link.state === "up" ? "Connected" : link.state === "connecting" ? "Connecting…" : link.state === "refused" ? "Not allowed" : "Reconnecting…",
  );

  // Open the folder once the link is up, and again whenever the project
  // changes (no reload: tabs and tree are reset and loaded for the new folder).
  let shown = "";
  let loadedSettings = false;
  $effect(() => {
    const root = project.root;
    if (link.state !== "up" || root === shown) return;
    shown = root;
    untrack(() => void (async () => {
      if (!loadedSettings) {
        loadedSettings = true;
        await settings.load();
        settings.sideViews = ["files"];
        // The session panel starts open on a tablet.
        settings.terminalOpen = true;
      }
      ready = false;
      if (workspace.root !== root) groups.reset();
      if (root) await workspace.setRoot(root);
      groups.ensureInitial();
      ready = true;
    })());
  });

  /** Other projects open on the computer, with how many need attention. */
  const others = $derived(link.workspaces.filter((w) => w.ws !== project.ws));
  // Sessions in this project that wait for you (the Sessions tab badge).
  const blockedHere = $derived(link.workspaces.find((w) => w.ws === project.ws)?.blocked ?? 0);
  const waiting = $derived(others.reduce((n, w) => n + (w.blocked ?? 0), 0));

  function pick(w: { ws: string; root: string; name: string }) {
    if (groups.anyDirty && !window.confirm("Some files have unsaved changes. Switch project and discard them?")) return;
    switcher = false;
    onSwitch({ name: w.name, root: w.root, ws: w.ws });
  }

  // Files edited on the computer (an agent, another editor): open files reload
  // unless they have unsaved changes here, and the tree refreshes.
  let unlistenFs: (() => void) | undefined;
  let refreshTimer: ReturnType<typeof setTimeout> | undefined;
  onMount(async () => {
    unlistenFs = await listen<string[]>("fs-change", (e) => {
      for (const p of e.payload ?? []) if (groups.documents[p]) void groups.reloadFromDisk(p);
      clearTimeout(refreshTimer);
      refreshTimer = setTimeout(() => void workspace.refresh(), 150);
    });
  });
  onDestroy(() => {
    unlistenFs?.();
    clearTimeout(refreshTimer);
  });

  function onKey(e: KeyboardEvent) {
    // The editor's own ⌘S already saved (and handled the key): saving twice
    // would ask about a conflict twice.
    if (e.defaultPrevented) return;
    const mod = e.metaKey || e.ctrlKey;
    if (mod && e.key.toLowerCase() === "s") {
      e.preventDefault();
      void groups.saveActive();
    } else if (mod && e.shiftKey && e.key.toLowerCase() === "f") {
      e.preventDefault();
      searchOpen = true;
    } else if (mod && e.key.toLowerCase() === "p") {
      e.preventDefault();
      quickOpen = true;
    }
  }
</script>

<svelte:window onkeydown={onKey} />

{#snippet switcherMenu()}
  {#if switcher}
    <div class="menu" role="menu">
      {#each link.workspaces as w (w.ws)}
        <button class="item" class:on={w.ws === project.ws} onclick={() => pick(w)}>
          <span>{w.name || w.root}</span>
          <span class="meta">{w.sessions} terminal{w.sessions === 1 ? "" : "s"}</span>
          {#if w.blocked}<span class="badge">{w.blocked} needs you</span>{/if}
        </button>
      {:else}
        <span class="meta pad">No project is open on the computer</span>
      {/each}
    </div>
  {/if}
{/snippet}

{#if !phone}
  <div class="window">
    <div class="tw-bar">
      <button class="tw-ico" onclick={onLeave} aria-label="All projects" title="All projects"><Icon name="back" size={20} /></button>
      <span class="ttl-wrap">
        <button class="tw-proj" onclick={() => (switcher = !switcher)} aria-label="Switch project" title="Switch project">
          <Icon name="folder" size={18} />
          <b class="ttl">{project.name || title}</b>
          <span class="sub">{title}</span>
          <Icon name="dropDown" size={20} />
          {#if waiting}<span class="badge">{waiting}</span>{/if}
        </button>
        {@render switcherMenu()}
      </span>
      <span class="tw-conn" title="{connLabel} · {link.addr}"><span class="md-dot {link.state}"></span>{connLabel}</span>
      <span class="sp"></span>
      <button class="tw-ico" onclick={() => (quickOpen = true)} aria-label="Find file" title="Find file (⌘P)"><Icon name="search" size={20} /></button>
      <button class="tw-ico" onclick={() => (searchOpen = true)} aria-label="Search in files" title="Search in files (⌘⇧F)"><Icon name="manageSearch" size={20} /></button>
      <button class="tw-ico" class:on={settings.terminalOpen} onclick={() => (settings.terminalOpen = !settings.terminalOpen)} aria-label="Sessions panel" title={settings.terminalOpen ? "Hide sessions" : "Show sessions"}><Icon name="terminal" size={20} /></button>
    </div>
    <div class="app">
      <div class="pull-wrap" use:pullRefresh={() => workspace.refresh()}><Sidebar side="left" /></div>
      <main class="main">
        <div class="main-body" class:term-full={termFull}>
          {#if !termFull}
            <div class="editor-area">
              {#if ready && groups.layout}
                <Layout node={groups.layout} />
              {:else}
                <div class="wait">{link.state === "up" ? "Opening folder…" : "Waiting for the computer…"}</div>
              {/if}
            </div>
          {/if}
          {#if settings.terminalOpen}
            <Dock ws={project.ws} focus={project.session} full={termFull} onHide={() => (settings.terminalOpen = false)} />
          {/if}
        </div>
        <StatusBar onOpenSettings={onSettings} />
      </main>
    </div>
  </div>
{:else}
  <div class="phone md">
    {#if !(ptab === "sessions" && sessionOpen) && !fileOpen}
      <div class="md-topbar p-top">
        <button class="md-icon-btn lead" onclick={onLeave} aria-label="All projects" title="All projects"><Icon name="back" /></button>
        <span class="ttl-wrap">
          <button class="p-proj md-state" onclick={() => (switcher = !switcher)} aria-label="Switch project">
            <b class="ttl">{project.name || title}</b>
            <Icon name="dropDown" />
            {#if waiting}<span class="md-badge">{waiting}</span>{/if}
          </button>
          {@render switcherMenu()}
        </span>
        <span class="md-dot {link.state}" title={link.state === "up" ? "Connected" : "Not connected"}></span>
        <span class="sp"></span>
        {#if ptab === "files"}
          <button class="md-icon-btn" onclick={() => (quickOpen = true)} aria-label="Find file" title="Find file"><Icon name="search" /></button>
          <button class="md-icon-btn" onclick={() => (searchOpen = true)} aria-label="Search in files" title="Search in files"><Icon name="manageSearch" /></button>
        {/if}
        <button class="md-icon-btn" onclick={onSettings} aria-label="Settings" title="Settings"><Icon name="settings" /></button>
      </div>
    {/if}
    <div class="p-body">
      {#if ptab === "sessions"}
        <Dock ws={project.ws} focus={returnTo ?? project.session} onFocused={() => (returnTo = undefined)} phone bind:opened={sessionOpen} />
      {:else if ptab === "files"}
        {#if fileOpen}
          <div class="md-topbar p-fhead">
            <button class="md-icon-btn lead" onclick={closeEditor} aria-label="Back to files" title="Back to files"><Icon name="back" /></button>
            <b class="md-title">{tabName(groups.activeTab)}</b>
            {#if !link.viewOnly}<button class="md-btn text md-state" onclick={() => void groups.saveActive()}>Save</button>{/if}
          </div>
          <div class="p-editor">
            {#if ready && groups.layout}<Layout node={groups.layout} />{/if}
          </div>
        {:else}
          {#if groups.activeTab}
            <button class="p-cont md-state" onclick={openEditor}><Icon name="edit" size={20} /><span class="grow">Editing {tabName(groups.activeTab)}</span><Icon name="chevronRight" /></button>
          {/if}
          <div class="p-side" use:pullRefresh={() => workspace.refresh()}><Sidebar side="left" /></div>
        {/if}
      {:else}
        <div class="p-side" use:pullRefresh={() => workspace.refresh()}><Sidebar side="left" /></div>
      {/if}
    </div>
    {#if !(ptab === "sessions" && sessionOpen) && !fileOpen}
      <nav class="md-navbar">
        <button class:on={ptab === "sessions"} onclick={() => (ptab = "sessions")}>
          <span class="ind"><Icon name="terminal" />{#if blockedHere}<span class="md-badge">{blockedHere}</span>{/if}</span>Sessions
        </button>
        <button class:on={ptab === "files"} onclick={() => (ptab = "files")}><span class="ind"><Icon name="folder" /></span>Files</button>
        <button class:on={ptab === "meters"} onclick={() => (ptab = "meters")}><span class="ind"><Icon name="speed" /></span>Meters</button>
      </nav>
    {/if}
  </div>
{/if}
  {#if quickOpen}<QuickOpen onClose={() => (quickOpen = false)} />{/if}
  {#if searchOpen}<GlobalSearch onClose={() => (searchOpen = false)} />{/if}
  <ContextMenu />
  <PromptModal />
  {#if ui.notice}<div class="toast {ui.notice.kind}">{ui.notice.text}</div>{/if}

<style>
  /* ---- tablet: a slim bar like the desktop title bar ---- */
  .tw-bar {
    display: flex;
    align-items: center;
    gap: 4px;
    height: 44px;
    padding: 0 6px;
    flex: none;
    background: var(--bg-elev);
    border-bottom: 1px solid var(--border);
    font-size: 13px;
  }
  .tw-bar .sp {
    flex: 1;
  }
  .tw-ico {
    width: 40px;
    height: 40px;
    flex: none;
    display: grid;
    place-items: center;
    padding: 0;
    border: none;
    border-radius: 8px;
    background: none;
    color: var(--text-muted);
  }
  .tw-ico.on {
    color: var(--accent);
  }
  .tw-proj {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 36px;
    max-width: 46vw;
    padding: 0 6px 0 10px;
    border: 1px solid transparent;
    border-radius: 8px;
    background: none;
    color: var(--text);
    font: inherit;
  }
  .tw-proj :global(.md-ico) {
    flex: none;
    color: var(--text-muted);
  }
  .tw-proj .ttl,
  .tw-proj .sub {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .tw-conn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    margin-left: 6px;
    color: var(--text-muted);
    font-size: 12px;
    white-space: nowrap;
  }
  .ttl {
    font-size: 13px;
  }
  .ttl-wrap {
    position: relative;
  }
  .sub,
  .meta {
    opacity: 0.6;
    font-weight: normal;
  }
  .badge {
    background: #d29922;
    color: #000;
    border-radius: 9px;
    padding: 0 6px;
    font-size: 11px;
    font-weight: 600;
  }
  .menu {
    position: absolute;
    top: 100%;
    left: 0;
    z-index: 50;
    min-width: 280px;
    background: var(--bg-elev, #161b22);
    border: 1px solid var(--border, #30363d);
    border-radius: 8px;
    padding: 4px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .menu .item {
    display: flex;
    gap: 10px;
    align-items: center;
    justify-content: space-between;
    text-align: left;
    min-height: 44px;
  }
  .menu .item.on {
    outline: 1px solid var(--accent, #58a6ff);
  }
  .pad {
    padding: 10px;
  }
  .wait {
    padding: 40px;
    opacity: 0.6;
  }
  /* ---- phone: Material 3 bars (m3.css) around the shared views ---- */
  .phone {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
    background: var(--md-surface);
  }
  .p-top {
    gap: 0;
    padding-right: 4px;
  }
  .p-top .sp {
    flex: 1;
  }
  .p-top .md-dot {
    margin: 0 8px 0 4px;
  }
  .p-proj {
    display: flex;
    align-items: center;
    gap: 4px;
    max-width: 52vw;
    height: 40px;
    padding: 0 8px 0 12px;
    border: none;
    border-radius: 20px;
    background: none;
    color: var(--md-on-surface);
    font-family: var(--md-font);
    cursor: pointer;
  }
  .p-proj .ttl {
    font-size: 22px;
    line-height: 28px;
    font-weight: 400;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .p-proj .md-badge {
    margin-left: 2px;
  }
  .phone .ttl-wrap :global(.menu) {
    min-width: 260px;
    background: var(--md-surface-high);
    border: none;
    border-radius: 4px;
    padding: 8px 0;
    box-shadow: var(--md-shadow-3);
    gap: 0;
  }
  .phone .ttl-wrap :global(.menu .item) {
    position: relative;
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    min-height: 56px;
    padding: 8px 16px;
    border: none;
    border-radius: 0;
    background: none;
    color: var(--md-on-surface);
    font-family: var(--md-font);
    font-size: 16px;
    text-align: left;
  }
  .phone .ttl-wrap :global(.menu .item:active) {
    filter: none;
    background: color-mix(in srgb, var(--md-on-surface) 12%, transparent);
  }
  .phone .ttl-wrap :global(.menu .item.on) {
    background: var(--md-secondary-container);
  }
  .phone .ttl-wrap :global(.menu .item .meta) {
    margin-left: auto;
    font-size: 14px;
    color: var(--md-on-surface-variant);
    opacity: 1;
  }
  .phone .ttl-wrap :global(.menu .badge) {
    background: var(--md-error-container);
    color: var(--md-on-error-container);
    border-radius: 8px;
    padding: 2px 8px;
  }
  .p-fhead {
    background: var(--md-surface-container);
    padding-right: 8px;
  }
  .p-fhead .md-title {
    font-size: 18px;
  }
  .p-body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .p-editor,
  .p-side {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: flex;
  }
  .p-side :global(.sidebar) {
    width: 100% !important;
    flex: 1;
  }
  .p-side :global(.side-rail),
  .p-side :global(.panel-resize) {
    display: none;
  }
  .p-cont {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 8px 16px 4px;
    min-height: 56px;
    padding: 0 12px 0 16px;
    border: none;
    border-radius: 12px;
    background: var(--md-secondary-container);
    color: var(--md-on-secondary-container);
    font-family: var(--md-font);
    font-size: 14px;
    font-weight: 500;
    text-align: left;
    cursor: pointer;
  }
  .p-cont .grow {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  /* Phone: the tree rows are the main thing you tap, so they are taller.
     The tablet keeps the desktop explorer as it is. */
  @media (pointer: coarse) {
    .phone :global(.tree .row) {
      min-height: 44px;
      align-items: center;
    }
  }
  .pull-wrap {
    display: contents;
  }
</style>
