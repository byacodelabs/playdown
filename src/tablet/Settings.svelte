<script lang="ts">
  // App settings: theme (the same three as the desktop, or Auto) and what the
  // phone may tell you while the app is closed. Notification choices live in
  // the Rust core (prefs.json); the theme is the desktop store's own setting.
  import { onMount, onDestroy } from "svelte";
  import { invoke } from "@real-tauri/core";
  import { settings } from "../lib/stores/settings.svelte";
  import { link } from "../remote/link.svelte";

  let { onClose }: { onClose: () => void } = $props();

  const inApp = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

  interface Prefs {
    keep_connected: boolean;
    notify_blocked: boolean;
    notify_done: boolean;
    show_text_on_lock: boolean;
    muted: string[];
  }
  interface Mon {
    id: string;
    name: string;
    state: string;
  }
  let prefs = $state<Prefs | null>(null);
  let canNotify = $state(true);
  let batteryOk = $state(true);
  let monitors = $state<Mon[]>([]);
  let timer: ReturnType<typeof setInterval> | undefined;

  async function load() {
    if (!inApp) return;
    const r = await invoke<{ prefs: Prefs; canNotify: boolean; batteryOk: boolean; monitors: Mon[] }>("notify_get");
    // Do not overwrite a toggle the user is in the middle of changing.
    if (!saving) prefs = r.prefs;
    canNotify = r.canNotify;
    batteryOk = r.batteryOk;
    monitors = r.monitors;
  }
  let saving = false;
  onMount(() => {
    void load();
    // Permission and connection state change outside the page.
    timer = setInterval(load, 1500);
  });
  onDestroy(() => clearInterval(timer));

  async function save(patch: Partial<Prefs>) {
    if (!prefs) return;
    saving = true;
    const next = { ...prefs, ...patch };
    prefs = next;
    try {
      await invoke("notify_set", { prefs: next });
    } finally {
      saving = false;
    }
    void load();
  }

  async function keepConnected(on: boolean) {
    if (on && !canNotify) await invoke("notify_request_permission");
    await save({ keep_connected: on });
  }

  const roots = $derived.by(() => {
    const seen = new Map<string, string>();
    for (const w of link.workspaces) seen.set(w.root, w.name || w.root);
    for (const m of prefs?.muted ?? []) if (!seen.has(m)) seen.set(m, m);
    return [...seen.entries()];
  });
  function toggleMute(root: string) {
    if (!prefs) return;
    const has = prefs.muted.includes(root);
    void save({ muted: has ? prefs.muted.filter((m) => m !== root) : [...prefs.muted, root] });
  }

  const stateText = (s: string) =>
    s === "connected" ? "Connected" : s === "revoked" ? "Removed this device" : s === "offline" ? "Can't reach it — retrying" : "Connecting…";
</script>

<div class="veil" role="presentation" onclick={(e) => e.target === e.currentTarget && onClose()}>
  <div class="sheet" role="dialog" aria-label="Settings">
    <header>
      <h2>Settings</h2>
      <button onclick={onClose} aria-label="Close">✕</button>
    </header>

    <section>
      <h3>Appearance</h3>
      <div class="seg">
        <button class:on={settings.themeAuto} onclick={() => settings.setThemeAuto(true)}>Auto</button>
        <button class:on={!settings.themeAuto && settings.theme === "dark"} onclick={() => settings.setTheme("dark")}>🌙 Dark</button>
        <button class:on={!settings.themeAuto && settings.theme === "dim"} onclick={() => settings.setTheme("dim")}>🌗 Dimmed</button>
        <button class:on={!settings.themeAuto && settings.theme === "light"} onclick={() => settings.setTheme("light")}>☀️ Light</button>
      </div>
      <p class="sub">Auto follows the time of day, the same as on the computer.</p>
    </section>

    {#if inApp && prefs}
      <section>
        <h3>Notifications</h3>
        {#if !canNotify}
          <div class="note">
            Notifications are off for Playdown.
            <button onclick={() => invoke("notify_request_permission")}>Allow notifications</button>
          </div>
        {/if}
        <label class="toggle">
          <input type="checkbox" checked={prefs.notify_blocked} onchange={(e) => save({ notify_blocked: e.currentTarget.checked })} />
          <span><b>Needs you</b><small>A terminal or Claude chat is waiting for an answer.</small></span>
        </label>
        <label class="toggle">
          <input type="checkbox" checked={prefs.notify_done} onchange={(e) => save({ notify_done: e.currentTarget.checked })} />
          <span><b>Finished</b><small>A session that was working has stopped.</small></span>
        </label>
        <label class="toggle">
          <input type="checkbox" checked={prefs.show_text_on_lock} onchange={(e) => save({ show_text_on_lock: e.currentTarget.checked })} />
          <span><b>Show details on the lock screen</b><small>Off: the lock screen only says “A session needs you”. Project and command stay hidden until you unlock.</small></span>
        </label>
      </section>

      <section>
        <h3>Staying connected</h3>
        <label class="toggle">
          <input type="checkbox" checked={prefs.keep_connected} onchange={(e) => keepConnected(e.currentTarget.checked)} />
          <span>
            <b>Keep connected in the background</b>
            <small>Playdown stays connected to your paired computers (a quiet “Watching” notification stays in the shade) so alerts arrive with the app closed. No cloud service is involved: the phone talks straight to your computer.</small>
          </span>
        </label>
        {#if prefs.keep_connected}
          {#each monitors as m (m.id)}
            <p class="mon"><span class="dot {m.state}"></span><b>{m.name}</b> — {stateText(m.state)}</p>
          {/each}
          {#if !batteryOk}
            <div class="note">
              Battery optimisation may stop the connection when the screen is off.
              <button onclick={() => invoke("notify_battery_settings")}>Open battery settings</button>
              <small>Find Playdown and choose “Don't optimise”.</small>
            </div>
          {/if}
          <p class="sub">After restarting the phone, open Playdown once to resume.</p>
        {/if}
      </section>

      {#if roots.length}
        <section>
          <h3>Projects</h3>
          <p class="sub">Silence a project you don't want alerts from.</p>
          {#each roots as [root, name] (root)}
            <label class="toggle">
              <input type="checkbox" checked={!prefs.muted.includes(root)} onchange={() => toggleMute(root)} />
              <span><b>{name}</b><small>{root}</small></span>
            </label>
          {/each}
        </section>
      {/if}
    {/if}
  </div>
</div>

<style>
  button {
    background: var(--bg-elev, #161b22);
    color: var(--text);
    border: 1px solid var(--border, #30363d);
    border-radius: 8px;
  }
  button:disabled {
    opacity: 0.5;
  }
  .veil {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.55);
    display: grid;
    place-items: center;
    z-index: 200;
  }
  .sheet {
    width: min(560px, 96vw);
    max-height: 92vh;
    overflow: auto;
    background: var(--bg-elev, #161b22);
    color: var(--text);
    border: 1px solid var(--border, #30363d);
    border-radius: 12px;
    padding: 6px 20px 20px;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    position: sticky;
    top: 0;
    background: var(--bg-elev, #161b22);
    padding: 12px 0;
  }
  h2 {
    margin: 0;
    font-size: 18px;
  }
  h3 {
    margin: 18px 0 8px;
    font-size: 12px;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    opacity: 0.65;
  }
  .sub,
  small {
    font-size: 12.5px;
    opacity: 0.7;
    margin: 6px 0 0;
  }
  button {
    min-height: 40px;
    padding: 8px 14px;
  }
  .seg {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  .seg .on {
    border-color: var(--accent, #58a6ff);
    outline: 1px solid var(--accent, #58a6ff);
  }
  .toggle {
    display: flex;
    gap: 12px;
    align-items: flex-start;
    padding: 10px 0;
    border-bottom: 1px solid var(--border, #30363d);
  }
  .toggle input {
    width: 22px;
    height: 22px;
    margin-top: 2px;
    flex: none;
  }
  .toggle span {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    word-break: break-word;
  }
  .note {
    border: 1px solid #d29922;
    border-radius: 8px;
    padding: 10px 12px;
    margin: 8px 0;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    font-size: 14px;
  }
  .mon {
    margin: 8px 0 0;
    font-size: 14px;
  }
  .dot {
    display: inline-block;
    width: 9px;
    height: 9px;
    border-radius: 50%;
    margin-right: 8px;
    background: #d29922;
  }
  .dot.connected {
    background: #3fb950;
  }
  .dot.revoked {
    background: #f85149;
  }
</style>
