<script lang="ts">
  // Permission-mode picker (same five choices and wording as Claude Code).
  import type { ClaudeUiSession } from "./session.svelte";
  import { MODE_INFO } from "./protocol";

  let { session, onclose }: { session: ClaudeUiSession; onclose: () => void } = $props();

  // Bypass lets Claude run commands and edit files without asking, so it takes
  // a second, explicit step. Cancel (or Esc) keeps the current mode.
  let confirming = $state(false);

  function pick(mode: string) {
    if (mode === "bypassPermissions" && session.chat.permissionMode !== mode) {
      confirming = true;
      return;
    }
    void session.setMode(mode);
    onclose();
  }
  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      if (confirming) confirming = false;
      onclose();
    }
  }
</script>

<svelte:window onkeydown={onKey} />
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="cu-mm-scrim" onmousedown={onclose}></div>
{#if confirming}
  <div class="cu-mm cu-mode cu-bypass" role="alertdialog" aria-labelledby="cu-bypass-title" aria-describedby="cu-bypass-text">
    <div class="cu-bypass-title" id="cu-bypass-title">Bypass permissions?</div>
    <p class="cu-bypass-text" id="cu-bypass-text">
      Claude will run commands and edit files <b>without asking you first</b>, for the rest of this session. It can delete files or change things outside this folder.
      Use it only for work you trust. Plan and Manual mode are one click away.
    </p>
    <div class="cu-bypass-actions">
      <!-- svelte-ignore a11y_autofocus -->
      <button class="btn-secondary" autofocus onclick={onclose}>Cancel</button>
      <button class="cu-danger-btn" onclick={() => { void session.setMode("bypassPermissions"); onclose(); }}>Bypass permissions</button>
    </div>
  </div>
{:else}
<div class="cu-mm cu-mode" role="dialog" aria-label="Permission mode">
  <div class="cu-mm-head cu-mode-head">
    <span>Mode</span>
    <span class="cu-mode-keys"><kbd>Shift</kbd><kbd>Tab</kbd> to switch</span>
  </div>
  {#each MODE_INFO as m (m.mode)}
    <button class="cu-mm-item cu-mode-item" class:on={session.chat.permissionMode === m.mode} class:danger={m.danger} onclick={() => pick(m.mode)}>
      <svg class="cu-mode-ico" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        {#if m.mode === "default"}
          <path d="M8 13V5.5a1.5 1.5 0 0 1 3 0V12M11 11V4a1.5 1.5 0 0 1 3 0v8M14 11.5V6a1.5 1.5 0 0 1 3 0v7.5M8 13l-1.6-2.3a1.5 1.5 0 0 0-2.4 1.8L7 18a5 5 0 0 0 4 2h2a5 5 0 0 0 5-5v-3.5" />
        {:else if m.mode === "acceptEdits"}
          <path d="m8 8-4 4 4 4M16 8l4 4-4 4M13.5 6 10.5 18" />
        {:else if m.mode === "plan"}
          <path d="M6 3h9l3 3v15H6zM9 9h6M9 13h6M9 17h3" />
        {:else if m.mode === "auto"}
          <circle cx="12" cy="12" r="9" /><path d="m8.5 16 3.5-8 3.5 8M9.8 13.5h4.4" />
        {:else}
          <path d="M12 3 5 6v5c0 4.5 3 8 7 10 4-2 7-5.5 7-10V6zM9 9l6 6M15 9l-6 6" />
        {/if}
      </svg>
      <span class="cu-mode-text">
        <span class="cu-mm-title">{m.label}</span>
        <span class="cu-mm-sub">{m.hint}</span>
      </span>
      {#if session.chat.permissionMode === m.mode}<span class="cu-mm-check" aria-hidden="true">✓</span>{/if}
    </button>
  {/each}
</div>
{/if}
