<script lang="ts">
  // The bottom dock of a project: its terminals and Claude chats as tabs, and
  // the one picked shown below. "＋" starts a terminal, an agent terminal or a
  // chat on the computer, or resumes a past chat.
  import { onMount, onDestroy, untrack } from "svelte";
  import RemoteTerminal from "./RemoteTerminal.svelte";
  import PhoneTerminal from "./phone/terminal/PhoneTerminal.svelte";
  import PhoneChat from "./phone/chat/PhoneChat.svelte";
  import Icon from "./Icon.svelte";
  import { chats } from "./chat/chat.svelte";
  import { link } from "../remote/link.svelte";
  import { setExtraTerminalIds } from "../lib/stores/meters.svelte";

  import { pushLayer } from "./nav";
  import { pullRefresh } from "./pull";
  import { ui } from "../lib/stores/ui.svelte";

  // `phone`: a list of this project's sessions (the same page as the phone web
  // page) and one session at a time full screen, instead of tabs under the editor.
  // `full`: the tablet panel fills the main area (no file open, as on the
  // desktop); `onHide` closes the tablet panel.
  let {
    ws,
    phone = false,
    opened = $bindable(false),
    onFocused,
    focus = undefined,
    full = false,
    onHide = undefined,
  }: { ws?: string; phone?: boolean; opened?: boolean; focus?: string; full?: boolean; onHide?: () => void; onFocused?: () => void } = $props();

  interface Sess {
    id: string;
    label: string;
    title?: string;
    custom?: string;
    status?: string;
    kind?: string;
    ws?: string;
  }
  let all = $state<Sess[]>([]);
  let current = $state<string | null>(null);
  let menu = $state(false);
  /** Where the ＋ menu goes: fixed to the window, because the tab strip
   *  scrolls sideways and would clip anything that sticks out of it. */
  let menuAt = $state({ left: 0, top: 0 });
  function toggleMenu(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menuAt = { left: Math.max(8, Math.min(r.right - 240, window.innerWidth - 248)), top: r.bottom + 4 };
    menu = !menu;
  }

  // Tablet panel height: dragged by its top edge, kept on this device.
  const H_KEY = "pd-tablet-dock-h";
  let height = $state(Number(localStorage.getItem(H_KEY)) || Math.round(window.innerHeight * 0.42));
  function startResize(e: PointerEvent) {
    e.preventDefault();
    const y0 = e.clientY;
    const h0 = height;
    const move = (ev: PointerEvent) => (height = Math.round(Math.min(window.innerHeight * 0.85, Math.max(140, h0 + y0 - ev.clientY))));
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      localStorage.setItem(H_KEY, String(height));
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  }
  let picker = $state(false);
  const offs: (() => void)[] = [];

  const mine = $derived(ws ? all.filter((s) => s.ws === ws) : all);
  const cur = $derived(mine.find((s) => s.id === current) ?? null);
  const name = (s: Sess) => s.custom || s.title || s.label;
  const isChat = (s: Sess | null) => s?.kind === "claude-ui";

  const SECTIONS = [
    { key: "blocked", label: "Needs you" },
    { key: "working", label: "Working" },
    { key: "done", label: "Done" },
    { key: "idle", label: "Idle" },
  ];
  let release: (() => void) | undefined;
  function openSession(id: string) {
    current = id;
    opened = true;
    release = pushLayer(() => {
      release = undefined;
      opened = false;
    });
  }
  function leaveSession() {
    history.back();
  }
  // Asked to show one session (a tapped notification): do it once it is listed.
  let focused = "";
  $effect(() => {
    if (!focus || focus === focused || !mine.some((s) => s.id === focus)) return;
    focused = focus;
    untrack(() => (phone ? openSession(focus) : (current = focus)));
    onFocused?.();
  });
  // A session that disappears while open (closed on the computer) ends the view.
  $effect(() => {
    if (phone && opened && !cur) {
      const r = release;
      release = undefined;
      opened = false;
      r?.();
    }
  });
  /** Right-click, or a long-press on a touch screen. */
  function tabMenu(e: MouseEvent, s: Sess) {
    e.preventDefault();
    if (link.viewOnly) return;
    ui.showMenu(e.clientX, e.clientY, [
      { label: "Rename…", action: () => renameSession(s) },
      { label: "Close session…", action: () => closeSession(s), danger: true, separator: true },
    ]);
  }

  /** The computer names the tab; the next session list shows it. */
  function renameSession(s: Sess) {
    ui.showPrompt({
      title: "Rename session",
      value: name(s),
      placeholder: "e.g. verifier",
      confirmLabel: "Rename",
      onSubmit: (n) => {
        ui.closePrompt();
        link.send({ op: "rename", id: s.id, name: n });
      },
    });
  }

  function closeSession(s: Sess) {
    if (window.confirm(`Close "${name(s)}"? The process will be killed.`)) link.send({ op: "close", id: s.id });
  }

  $effect(() => {
    // The chosen tab is gone (or none yet): take the first one.
    if (!cur) current = mine[0]?.id ?? null;
  });

  onMount(() => {
    // The Meters view shows per-terminal agent usage for what the computer runs.
    setExtraTerminalIds(() => mine.filter((s) => s.kind !== "claude-ui").map((s) => s.id));
    offs.push(link.on("sessions", (ev) => (all = ev.sessions ?? [])));
    link.send({ op: "sessions" });
  });
  onDestroy(() => offs.forEach((f) => f()));

  // After asking for a new tab, jump to it when it shows up.
  let before = new Set<string>();
  // State, so the effect below runs again (and reads the list) once set.
  let waitingNew = $state(false);
  $effect(() => {
    if (waitingNew) {
      const fresh = mine.find((s) => !before.has(s.id));
      if (fresh) {
        waitingNew = false;
        if (phone) openSession(fresh.id);
        else current = fresh.id;
      }
    }
  });
  function expectNew() {
    before = new Set(mine.map((s) => s.id));
    waitingNew = true;
    setTimeout(() => (waitingNew = false), 8000);
  }

  function newTerminal(agent: boolean) {
    menu = false;
    expectNew();
    link.send({ op: "open", ws, agent });
  }
  function newChat() {
    menu = false;
    expectNew();
    chats.open(ws);
  }
  function openPicker() {
    menu = false;
    picker = true;
    chats.loadHistory(ws);
  }
  function resume(id: string, rid: string | null) {
    picker = false;
    if (rid) {
      // already open as a chat
      if (phone) openSession(rid);
      else current = rid;
      return;
    }
    expectNew();
    chats.open(ws, { resume: id });
  }
  const ago = (s: number) => {
    const d = Math.max(0, Date.now() / 1000 - s);
    return d < 3600 ? `${Math.max(1, Math.round(d / 60))} min ago` : d < 86400 ? `${Math.round(d / 3600)} h ago` : `${Math.round(d / 86400)} d ago`;
  };
</script>

{#if phone}
  <div class="pl-root">
    {#if opened && cur}
      <div class="md md-topbar pl-head">
        <button class="md-icon-btn lead" onclick={leaveSession} aria-label="Back to sessions" title="Back to sessions"><Icon name="back" /></button>
        <span class={cur.status === "working" ? "pl-spin" : "pl-dot " + (cur.status ?? "idle")} title={cur.status ?? "idle"}></span>
        <b class="pl-name">{name(cur)}</b>
        {#if isChat(cur)}<span class="pl-badge">UI</span>{/if}
        <span class="md-dot {link.state}" title={link.state === "up" ? "Connected" : "Not connected"}></span>
      </div>
      <div class="pl-content">
        {#if isChat(cur)}
          {#key cur.id}<PhoneChat id={cur.id} />{/key}
        {:else}
          <PhoneTerminal id={cur.id} />
        {/if}
      </div>
    {:else}
      <div class="pl-list md" use:pullRefresh={() => link.send({ op: "sessions" })}>
        {#if !link.viewOnly && ws && link.state === "up"}
          <div class="pl-actions md">
            <button class="pl-new md-state" onclick={() => newTerminal(true)} aria-label="New agent terminal"><Icon name="sparkle" />Agent</button>
            <button class="pl-new md-state" onclick={() => newTerminal(false)} aria-label="New terminal"><Icon name="terminal" />Terminal</button>
            <button class="pl-new md-state" onclick={newChat} aria-label="New Claude chat"><Icon name="chat" />Claude chat</button>
            <button class="md-btn outlined md-state wide" onclick={openPicker}><Icon name="history" />Resume a Claude session</button>
          </div>
        {/if}
        {#if !mine.length}
          <div class="pl-empty">{link.state === "up" ? "No sessions in this project." : "Connecting…"}</div>
        {/if}
        {#each SECTIONS as sec (sec.key)}
          {@const items = mine.filter((s) => (s.status ?? "idle") === sec.key)}
          {#if items.length}
            <div class="pl-sect">
              <h2>{sec.label}<span class="pl-count">{items.length}</span></h2>
              {#each items as s (s.id)}
                <div class="pl-row md-state" class:blocked={s.status === "blocked"} role="button" tabindex="0" oncontextmenu={(e) => tabMenu(e, s)} onclick={() => openSession(s.id)} onkeydown={(e) => e.key === "Enter" && openSession(s.id)}>
                  <span class="pl-lead {s.status ?? 'idle'}">
                    <Icon name={isChat(s) ? "chat" : "terminal"} size={20} />
                    <span class={s.status === "working" ? "pl-spin" : "pl-dot " + (s.status ?? "idle")}></span>
                  </span>
                  <div class="pl-meta">
                    <div class="pl-nm">{name(s)}{#if isChat(s)}<span class="pl-badge">UI</span>{/if}</div>
                    {#if s.label && s.label !== name(s)}<div class="pl-sub">{s.label}</div>{/if}
                  </div>
                  {#if !link.viewOnly}
                    <button class="md-icon-btn pl-x" aria-label="Close session" title="Close session" onclick={(e) => { e.stopPropagation(); closeSession(s); }}><Icon name="close" /></button>
                  {/if}
                </div>
              {/each}
            </div>
          {/if}
        {/each}
      </div>
    {/if}
  </div>
{:else}
<div class="terminal-panel bottom tdock" class:full style={full ? "" : `height: ${height}px`}>
  {#if !full}<button class="terminal-resize bottom t-resize" aria-label="Resize panel" onpointerdown={startResize}></button>{/if}
  <div class="terminal-body bottom">
    <div class="terminal-stage">
      {#if cur && isChat(cur)}
        {#key cur.id}<div class="t-chat"><PhoneChat id={cur.id} /></div>{/key}
      {:else if cur}
        <RemoteTerminal id={cur.id} />
      {:else}
        <div class="t-empty md">
          <span class="md-avatar"><Icon name="terminal" /></span>
          <p class="md-item-title">{link.state === "up" ? "No sessions in this project" : "Connecting…"}</p>
          {#if !link.viewOnly && ws && link.state === "up"}
            <div class="t-new">
              <button class="md-btn tonal md-state" onclick={newChat}><Icon name="chat" size={18} />Claude chat</button>
              <button class="md-btn tonal md-state" onclick={() => newTerminal(false)}><Icon name="terminal" size={18} />Terminal</button>
              <button class="md-btn tonal md-state" onclick={() => newTerminal(true)}><Icon name="sparkle" size={18} />Agent terminal</button>
              <button class="md-btn outlined md-state" onclick={openPicker}><Icon name="history" size={18} />Resume a Claude session</button>
            </div>
          {/if}
        </div>
      {/if}
    </div>
    <div class="terminal-tabs">
      <div class="terminal-tabs-head">
        <span class="th-title">Sessions</span>
        <div class="th-actions">
          {#if !link.viewOnly && ws}
            <button class="icon-btn t-act" class:on={menu} onclick={toggleMenu} aria-label="New session" title="New terminal or Claude chat"><Icon name="add" size={20} /></button>
          {/if}
          {#if onHide}<button class="icon-btn t-act" onclick={onHide} aria-label="Hide panel" title="Hide panel"><Icon name="close" size={20} /></button>{/if}
        </div>
      </div>
      <div class="terminal-tabs-list">
        {#each mine as s, i (s.id)}
          <button class="term-tab" class:on={s.id === current} title="{name(s)} — {s.status ?? 'idle'}" onclick={() => (current = s.id)} oncontextmenu={(e) => tabMenu(e, s)}>
            {#if s.status === "working"}
              <svg class="tt-spin" viewBox="0 0 16 16" width="11" height="11" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M8 1.5a6.5 6.5 0 1 1-4.6 1.9" /></svg>
            {:else}
              <span class="tt-dot {s.status ?? 'idle'}"></span>
            {/if}
            {#if isChat(s)}<span class="tt-kind" title="Claude chat UI">UI</span>{/if}
            <span class="tt-name">{i + 1}: {name(s)}</span>
            {#if !link.viewOnly}
              <span class="tt-kill" role="button" tabindex="0" aria-label="Close session" title="Close session" onclick={(e) => { e.stopPropagation(); closeSession(s); }} onkeydown={(e) => e.key === "Enter" && closeSession(s)}>×</span>
            {/if}
          </button>
        {:else}
          <span class="none">Nothing open</span>
        {/each}
      </div>
    </div>
  </div>
  {#if menu}
    <button class="t-shade" aria-label="Close menu" onclick={() => (menu = false)}></button>
    <div class="md-menu t-menu" role="menu" style="left: {menuAt.left}px; top: {menuAt.top}px">
      <button class="md-menu-item md-state" onclick={newChat}><Icon name="chat" size={20} />New Claude chat</button>
      <button class="md-menu-item md-state" onclick={openPicker}><Icon name="history" size={20} />Resume a Claude session…</button>
      <button class="md-menu-item md-state" onclick={() => newTerminal(false)}><Icon name="terminal" size={20} />New terminal</button>
      <button class="md-menu-item md-state" onclick={() => newTerminal(true)}><Icon name="sparkle" size={20} />New agent terminal</button>
    </div>
  {/if}
</div>
{/if}

  {#if picker}
    <div class="veil" role="dialog" aria-label="Resume a chat">
      <div class="card">
        <div class="hd"><b>Resume a chat</b><button onclick={() => (picker = false)}>Close</button></div>
        {#if !chats.history}
          <p class="meta">Loading…</p>
        {:else if chats.history.sessions.length === 0}
          <p class="meta">No past chats in this folder.</p>
        {:else}
          <div class="list">
            {#each chats.history.sessions as h (h.id)}
              <button class="hist" onclick={() => resume(h.id, h.rid)}>
                <b>{h.t || "(untitled)"}</b>
                <span class="meta">{h.p}</span>
                <span class="meta">{ago(h.m)}{h.rid ? " · open" : ""}</span>
              </button>
            {/each}
          </div>
        {/if}
      </div>
    </div>
  {/if}

<style>
  /* ---- tablet: the desktop terminal panel (app.css .terminal-panel),
     bigger touch targets ---- */
  .tdock {
    height: 42%;
    min-height: 140px;
  }
  .tdock.full {
    flex: 1 1 auto;
    height: auto;
  }
  .t-resize {
    top: 0;
    height: 10px;
  }
  .tdock .terminal-tabs-head {
    height: 40px;
  }
  .tdock .terminal-tabs-list .term-tab {
    min-height: 44px;
  }
  .tdock .tt-kill {
    padding: 6px 6px;
    margin-right: -4px;
  }
  .t-act {
    width: 36px;
    height: 36px;
    display: grid;
    place-items: center;
    padding: 0;
    border: none;
    border-radius: 50%;
    background: none;
    color: var(--text-muted);
  }
  .t-act.on {
    color: var(--accent);
  }
  .none {
    color: var(--text-muted);
    padding: 12px 8px;
    font-size: 13px;
  }
  .t-empty {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    padding: 16px;
    text-align: center;
  }
  .t-new {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
    margin-top: 4px;
  }
  .t-shade {
    position: fixed;
    inset: 0;
    z-index: 69;
    border: none;
    padding: 0;
    background: transparent;
  }
  .t-menu {
    position: fixed;
    z-index: 70;
    min-width: 240px;
  }
  /* The chat: a readable column in the middle of a wide panel. */
  .t-chat {
    --gut: max(0px, calc((100% - 920px) / 2));
    position: absolute;
    inset: 0;
    display: flex;
  }
  .t-chat :global(#chatScroll) {
    padding-left: calc(12px + var(--gut));
    padding-right: calc(12px + var(--gut));
  }
  .t-chat :global(#composer),
  .t-chat :global(#pend),
  .t-chat :global(#cbar),
  .t-chat :global(#wfpill) {
    margin-left: var(--gut);
    margin-right: var(--gut);
  }
  .t-chat :global(#cerr) {
    margin-left: calc(10px + var(--gut));
    margin-right: calc(10px + var(--gut));
  }
  .t-chat :global(#pinClip) {
    left: var(--gut);
    right: var(--gut);
  }
  .t-chat :global(#sheet) {
    left: 50%;
    right: auto;
    width: min(560px, 100%);
    transform: translateX(-50%);
  }
  .veil {
    position: fixed;
    inset: 0;
    z-index: 80;
    background: rgba(0, 0, 0, 0.5);
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .card {
    width: min(560px, 94%);
    max-height: 90%;
    overflow: auto;
    background: var(--bg-elev, #161b22);
    border: 1px solid var(--border, #30363d);
    border-radius: 10px;
    padding: 12px;
  }
  .hd {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 8px;
  }
  .list {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .hist {
    text-align: left;
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-height: 44px;
  }
  .meta {
    color: var(--text-muted);
    font-size: 12px;
  }
  /* Phone session list: the same page as the phone web page (page.html). */
  .pl-root {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }
  /* The open session fills what is left under the top bar. Its height must be bounded,
     or the chat never scrolls and the composer is pushed off the bottom. */
  .pl-content {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    position: relative;
    overflow: hidden;
  }
  /* Session page top bar: the same Material 3 bar as the other phone pages. */
  .pl-head {
    gap: 0;
    padding-right: 16px;
    min-width: 0;
  }
  .pl-head > .pl-dot,
  .pl-head > .pl-spin {
    margin: 0 12px 0 8px;
  }
  .pl-name {
    min-width: 0;
    font-size: 22px;
    line-height: 28px;
    font-weight: 400;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .pl-head > .md-dot {
    margin-left: 12px;
  }
  /* ---- phone session list: Material 3 (m3.css) ---- */
  .pl-list {
    flex: 1;
    overflow-y: auto;
    padding: 8px 16px 24px;
    background: var(--md-surface);
  }
  .pl-actions {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 8px;
    margin-bottom: 8px;
  }
  .pl-new {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    min-height: 72px;
    padding: 10px 4px;
    border: none;
    border-radius: 16px;
    background: var(--md-secondary-container);
    color: var(--md-on-secondary-container);
    font-family: var(--md-font);
    font-size: 13px;
    font-weight: 500;
    letter-spacing: 0.1px;
    cursor: pointer;
  }
  .pl-new :global(.md-ico) {
    color: var(--md-primary);
  }
  .pl-actions .wide {
    grid-column: 1 / -1;
    width: 100%;
  }
  .pl-sect {
    margin-bottom: 4px;
  }
  .pl-sect h2 {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0;
    padding: 20px 4px 8px;
    font-size: 14px;
    line-height: 20px;
    font-weight: 500;
    letter-spacing: 0.1px;
    color: var(--md-primary);
  }
  .pl-count {
    color: var(--md-on-surface-variant);
    font-weight: 400;
  }
  .pl-row {
    display: flex;
    align-items: center;
    gap: 16px;
    width: 100%;
    box-sizing: border-box;
    min-height: 72px;
    padding: 8px 4px 8px 16px;
    margin-bottom: 8px;
    border-radius: 16px;
    background: var(--md-surface-container);
    color: var(--md-on-surface);
    text-align: left;
    cursor: pointer;
  }
  .pl-row.blocked {
    background: var(--md-error-container);
    color: var(--md-on-error-container);
  }
  .pl-lead {
    position: relative;
    width: 40px;
    height: 40px;
    flex: none;
    border-radius: 50%;
    display: grid;
    place-items: center;
    background: var(--md-surface-highest);
    color: var(--md-on-surface-variant);
  }
  .pl-lead.blocked {
    background: color-mix(in srgb, var(--md-error) 22%, transparent);
    color: var(--md-error);
  }
  .pl-lead.working {
    background: var(--md-primary-container);
    color: var(--md-on-primary-container);
  }
  .pl-lead.done {
    background: color-mix(in srgb, var(--md-success) 20%, transparent);
    color: var(--md-success);
  }
  /* The status dot sits on the avatar's corner, like a presence badge. */
  .pl-lead > span {
    position: absolute;
    right: -2px;
    bottom: -2px;
    box-shadow: 0 0 0 2px var(--md-surface-container);
    background: var(--md-surface-container);
  }
  .pl-row.blocked .pl-lead > span {
    box-shadow: 0 0 0 2px var(--md-error-container);
  }
  .pl-meta {
    flex: 1;
    min-width: 0;
  }
  .pl-nm {
    display: flex;
    align-items: center;
    font-size: 16px;
    line-height: 24px;
    font-weight: 500;
    letter-spacing: 0.15px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pl-sub {
    font-size: 14px;
    line-height: 20px;
    letter-spacing: 0.25px;
    color: var(--md-on-surface-variant);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pl-row.blocked .pl-sub {
    color: inherit;
    opacity: 0.8;
  }
  .pl-x {
    margin-left: auto;
  }
  .pl-row.blocked .pl-x {
    color: inherit;
  }
  .pl-empty {
    color: var(--md-on-surface-variant);
    font-size: 14px;
    padding: 48px 20px;
    text-align: center;
  }
  /* The "UI" tag of a Claude chat, as on the phone web page. */
  .pl-badge {
    flex-shrink: 0;
    margin-left: 8px;
    padding: 1px 6px;
    border-radius: 5px;
    background: #2f6feb;
    color: #fff;
    font-size: 10.5px;
    font-weight: 800;
    letter-spacing: 0.05em;
  }
  .pl-dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    border: 1.5px solid #6e7681;
    background: transparent;
    flex: none;
    display: inline-block;
  }
  .pl-dot.blocked {
    background: #f85149;
    border-color: #f85149;
  }
  .pl-dot.done {
    background: #3fb950;
    border-color: #3fb950;
  }
  .pl-spin {
    width: 10px;
    height: 10px;
    border-radius: 50%;
    flex: none;
    display: inline-block;
    box-sizing: border-box;
    border: 2px solid rgba(88, 166, 255, 0.3);
    border-top-color: #58a6ff;
    animation: pl-r 0.9s linear infinite;
  }
  @keyframes pl-r {
    to {
      transform: rotate(360deg);
    }
  }
</style>
