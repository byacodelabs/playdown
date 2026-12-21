<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { terminal } from "../stores/terminal.svelte";
  import { fuzzyScore } from "../fuzzy";
  import { claudeUi } from "./store.svelte";
  import "./claude-ui.css";
  import { ago } from "./tools";

  // "Resume Claude session…": past sessions of the open folder, newest first.
  // Enter opens one in the chat UI, ⌘Enter in a terminal.
  let { onClose }: { onClose: () => void } = $props();

  interface Hist { id: string; title: string; lastPrompt?: string; modified: number; size: number }

  let all = $state<Hist[]>([]);
  let loading = $state(true);
  let error = $state<string | null>(null);
  let query = $state("");
  let selected = $state(0);
  let inputEl: HTMLInputElement;

  onMount(async () => {
    inputEl?.focus();
    try {
      const cwd = await claudeUi.folder();
      if (!cwd) return onClose();
      all = await invoke<Hist[]>("claude_history_list", { cwd });
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  });

  /** Sessions already open in the list, by Claude session id. */
  const openIds = $derived(
    new Set(terminal.sessions.filter((s) => s.kind === "claude-ui").map((s) => claudeUi.get(s.id)?.sessionId).filter(Boolean)),
  );

  const results = $derived.by(() => {
    const q = query.trim().toLowerCase();
    if (!q) return all.slice(0, 100);
    return all
      .map((h) => ({ h, s: fuzzyScore(q, `${h.title} ${h.lastPrompt ?? ""}`.toLowerCase()) }))
      .filter((x) => x.s >= 0)
      .sort((a, b) => a.s - b.s)
      .slice(0, 100)
      .map((x) => x.h);
  });

  $effect(() => {
    if (selected >= results.length) selected = Math.max(0, results.length - 1);
  });

  function choose(i: number, inTerminal: boolean) {
    const h = results[i];
    if (!h) return;
    onClose();
    if (inTerminal) claudeUi.openInTerminal(h.id, h.title);
    else void claudeUi.open({ resume: h.id, title: h.title });
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      selected = Math.min(selected + 1, results.length - 1);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      selected = Math.max(selected - 1, 0);
    } else if (e.key === "Enter") {
      e.preventDefault();
      choose(selected, e.metaKey || e.ctrlKey);
    }
  }
</script>

<div class="quickopen-backdrop" role="presentation" onclick={onClose}></div>
<div class="quickopen cu-picker" role="dialog" aria-modal="true">
  <input bind:this={inputEl} bind:value={query} onkeydown={onKey} placeholder="Resume a Claude session…" spellcheck="false" />
  <ul>
    {#each results as h, i (h.id)}
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <li
        class:sel={i === selected}
        role="option"
        aria-selected={i === selected}
        tabindex="-1"
        onclick={(e) => choose(i, e.metaKey || e.ctrlKey)}
        onmouseenter={() => (selected = i)}
      >
        <span class="qo-name">{h.title}</span>
        {#if openIds.has(h.id)}<span class="cu-chip">open</span>{/if}
        <span class="qo-rel">{ago(h.modified * 1000)}{h.lastPrompt && h.lastPrompt !== h.title ? ` · ${h.lastPrompt}` : ""}</span>
      </li>
    {/each}
    {#if loading}
      <li class="qo-empty">Loading…</li>
    {:else if error}
      <li class="qo-empty">{error}</li>
    {:else if results.length === 0}
      <li class="qo-empty">{all.length ? "No sessions match" : "No Claude sessions in this folder yet"}</li>
    {/if}
  </ul>
  <div class="cu-picker-foot">↵ open in chat UI · ⌘↵ open in terminal · Esc close</div>
</div>
