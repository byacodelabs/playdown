<script lang="ts">
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { servers, shortHost, type Peer } from "../stores/servers.svelte";
  import { terminal } from "../stores/terminal.svelte";
  import { settings } from "../stores/settings.svelte";

  let host = $state(servers.host ?? servers.recent[0] ?? "");
  let cwd = $state(servers.cwd);
  let peers = $state<Peer[]>([]);
  let peerNote = $state<string | null>(null);
  let peersAsked = false;
  let hostEl = $state<HTMLInputElement>();

  // Between "Connect" and the answer (a login can wait on the browser).
  const busy = $derived(servers.trying !== null);

  const STEPS: Record<string, string> = {
    connecting: "Connecting...",
    login: "Approve this login in your browser, then come back.",
    downloading: "Downloading the server helper (under 1 MB, once per version)...",
    installing: "Installing the server helper in ~/.playdown on the server...",
  };

  // "Connect to server" (palette, status bar) lands here: take the focus.
  $effect(() => {
    if (!servers.pickerOpen || !hostEl) return;
    servers.pickerOpen = false;
    hostEl.focus();
    hostEl.select();
    void loadPeers();
  });

  // The tailnet is asked when the panel is first used, not at every launch
  // (the panel can stay shown in the sidebar).
  async function loadPeers() {
    if (peersAsked) return;
    peersAsked = true;
    try {
      peers = await servers.peers();
      if (!peers.length) peerNote = "No other machines on your tailnet.";
    } catch (e) {
      peerNote = String(e);
    }
  }

  function connect() {
    if (host.trim() && !busy) void servers.connect(host, cwd);
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      connect();
    } else if (e.key === "Escape" && busy) {
      e.preventDefault();
      servers.cancel();
    }
  }

  function newTerminal() {
    if (!settings.terminalOpen) void settings.setTerminalOpen(true);
    terminal.create();
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="server-modal srv-panel" onfocusin={loadPeers} onpointerenter={loadPeers}>
  <div class="srv-panel-body">
    {#if servers.info && servers.host}
      <div class="srv-current">
        <span class="srv-dot {servers.phase}"></span>
        <span class="srv-current-name">
          {servers.phase === "reconnecting" ? "Reconnecting to" : "Connected to"}
          <b>{shortHost(servers.host)}</b>
          <span class="muted">{servers.info.os} {servers.info.arch}</span>
        </span>
        <button class="btn-secondary" onclick={newTerminal}>New terminal</button>
        <button class="btn-secondary" onclick={() => void servers.disconnect()}>Disconnect</button>
      </div>
      {#if servers.phase === "reconnecting" && !busy}
        {#if servers.loginUrl}
          <div class="srv-login">
            <code>{servers.loginUrl}</code>
            <button class="btn-primary" onclick={() => void openUrl(servers.loginUrl!)}>Approve login</button>
          </div>
        {:else if servers.loginText}
          <div class="srv-login"><code>{servers.loginText}</code></div>
        {:else if servers.reconnectError}
          <div class="srv-error">{servers.reconnectError}</div>
        {/if}
      {/if}
    {/if}

    <label class="srv-field">
      <span>Host</span>
      <input
        bind:this={hostEl}
        bind:value={host}
        onkeydown={onKey}
        placeholder="user@host, or a name from ~/.ssh/config"
        spellcheck="false"
        autocomplete="off"
        disabled={busy}
      />
    </label>
    <label class="srv-field">
      <span>Folder</span>
      <input
        bind:value={cwd}
        onkeydown={onKey}
        placeholder="~"
        spellcheck="false"
        autocomplete="off"
        disabled={busy}
      />
    </label>
    <label class="srv-check">
      <input
        type="checkbox"
        checked={servers.openInExplorer}
        onchange={(e) => servers.setOpenInExplorer(e.currentTarget.checked)}
        disabled={busy}
      />
      <span>Show this folder in the explorer</span>
    </label>
    <div class="srv-actions">
      {#if busy}<button class="btn-secondary" onclick={() => servers.cancel()}>Cancel</button>{/if}
      <button class="btn-primary" class:busy onclick={connect} disabled={busy || !host.trim()}>
        {busy ? "Connecting…" : "Connect"}
      </button>
    </div>

    {#if busy}
      <div class="srv-progress">
        <span class="srv-dot connecting"></span>
        <span>{STEPS[servers.step ?? "connecting"]}</span>
      </div>
      {#if servers.loginUrl}
        <div class="srv-login">
          <code>{servers.loginUrl}</code>
          <button class="btn-primary" onclick={() => void openUrl(servers.loginUrl!)}>Open login page</button>
        </div>
      {:else if servers.loginText}
        <!-- Not Tailscale's own site: shown to open by hand, not a button. -->
        <div class="srv-login"><code>{servers.loginText}</code></div>
      {/if}
    {:else if servers.step === "failed" && servers.detail}
      <div class="srv-error">{servers.detail}</div>
    {/if}

    {#if !busy}
      {#if servers.recent.length}
        <h3 class="srv-head">Recent</h3>
        <div class="srv-list">
          {#each servers.recent as h (h)}
            <button class="srv-row" class:on={h === host} onclick={() => (host = h)} ondblclick={connect}>
              <span class="srv-name">{shortHost(h)}</span>
              <span class="srv-meta">{h}</span>
            </button>
          {/each}
        </div>
      {/if}
      <h3 class="srv-head">Tailscale</h3>
      {#if peers.length}
        <div class="srv-list">
          {#each peers as p (p.host)}
            <button
              class="srv-row"
              class:on={p.host === host}
              class:off={!p.online || p.os !== "linux"}
              title={p.os !== "linux" ? "Remote servers are Linux only for now" : p.host}
              onclick={() => (host = p.host)}
              ondblclick={connect}
            >
              <span class="srv-dot" class:connected={p.online}></span>
              <span class="srv-name">{p.name}</span>
              <span class="srv-meta">{p.os}{p.ssh ? " · Tailscale SSH" : ""}{p.online ? "" : " · offline"}</span>
            </button>
          {/each}
        </div>
      {:else}
        <p class="muted small">{peerNote ?? "Looking..."}</p>
      {/if}
    {/if}

    <p class="muted small srv-note">
      Terminals you open while connected run on the server, and keep running if the connection drops.
      Files you drop on a server folder in the explorer are uploaded there. Linux servers, with SSH
      key or Tailscale SSH login.
    </p>
  </div>
</div>
