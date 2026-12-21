<script lang="ts">
  import { onDestroy, onMount, tick } from "svelte";
  import { terminal } from "../stores/terminal.svelte";
  import { claudeUi } from "./store.svelte";
  import { fmtDuration, prettyModel } from "./tools";
  import type { Turn } from "./model.svelte";
  import Rows from "./Rows.svelte";
  import PermissionCard from "./PermissionCard.svelte";
  import Composer from "./Composer.svelte";
  import "./claude-ui.css";

  // A chat-UI Claude session in the terminal stage: same slot, same
  // visible/focused contract as <TerminalView>. Never split (the terminal
  // store keeps UI sessions out of split view).
  let { id, visible, focused }: { id: string; visible: boolean; focused: boolean } = $props();

  // svelte-ignore state_referenced_locally
  const session = claudeUi.get(id);

  let scroller = $state<HTMLDivElement>();
  let content = $state<HTMLDivElement>();
  let composer = $state<ReturnType<typeof Composer>>();
  let stick = true;

  /** The CLI answers some commands itself, at no cost: "/model x", "/effort x".
   *  Those read as a divider ("Switched to X") instead of text, so they can't
   *  be mistaken for a message from Claude or from the user. */
  function localReply(t: Turn): { label: string | null; text: string } | null {
    if (!t.user?.command || !t.done || (t.result?.durationMs ?? 0) >= 1000) return null; // answered by the CLI itself, no model call
    // Only plain replies (a model change sent mid-turn adds a second one).
    const replies = t.rows.filter((r) => r.kind === "text" || r.kind === "notice");
    if (!replies.length || replies.length !== t.rows.length) return null;
    const first = replies[0];
    if (first.kind !== "text" && first.kind !== "notice") return null;
    const text = first.text.replace(/`/g, "").trim();
    let label: string | null = null;
    const cap = (w: string) => w[0].toUpperCase() + w.slice(1);
    let m: RegExpExecArray | null;
    if ((m = /^Set model to (.+?)(?: for this session| \(|$)/.exec(text))) label = `Switched to ${prettyModel(m[1])}`;
    else if ((m = /^(?:Set effort level to|Effort level set to) (\w+)/.exec(text))) label = `Effort: ${cap(m[1])}`;
    else if ((m = /^Ultracode (on|off)/.exec(text))) label = `Ultracode ${m[1]}`;
    return { label, text };
  }

  // Stick to the bottom while new output arrives, unless the user scrolled up.
  function onScroll() {
    if (!scroller) return;
    stick = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 40;
  }
  let ro: ResizeObserver | undefined;
  onMount(() => {
    ro = new ResizeObserver(() => {
      if (stick && scroller) scroller.scrollTop = scroller.scrollHeight;
    });
    if (content) ro.observe(content);
  });

  // Take the keyboard when asked (tab click, ⌘J, new session), like a terminal.
  $effect(() => {
    void terminal.focusSeq;
    if (focused && visible && !session?.pending.length) void tick().then(() => composer?.focus());
  });
  $effect(() => {
    if (visible && scroller && stick) scroller.scrollTop = scroller.scrollHeight;
  });

  // Text sent to "the terminal" (voice, annotations, skills) lands in the
  // composer when this session has the keyboard.
  $effect(() => {
    const req = terminal.pasteReq;
    if (!req || !focused || !visible || !composer) return;
    composer.insert(req.text);
    terminal.consumePaste();
  });

  onDestroy(() => {
    ro?.disconnect();
    void claudeUi.dispose(id);
  });
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="term-view cu-view" class:hidden={!visible} onpointerdown={() => terminal.setActive(id)}>
  {#if session}
    <div class="cu-scroll" bind:this={scroller} onscroll={onScroll}>
      <div class="cu-content" bind:this={content}>
        {#if session.loading}
          <div class="cu-faint cu-center">Loading conversation…</div>
        {:else if session.chat.truncated}
          <div class="cu-faint cu-center">Earlier messages are not shown.</div>
        {/if}
        {#if !session.chat.turns.length && !session.loading}
          <div class="cu-empty">
            <div class="cu-empty-title">New Claude session</div>
            <div class="cu-faint">in {session.cwd}</div>
            <div class="cu-faint">Type a message below. Claude Code runs on this computer with your usual settings.</div>
          </div>
        {/if}
        {#each session.chat.turns as t (t.key)}
          {@const lr = localReply(t)}
          <div class="cu-turn">
            {#if lr?.label}
              <div class="cu-divider" title={lr.text}><span>{lr.label}</span></div>
            {:else if lr}
              <div class="cu-cmdline">{t.user?.text}</div>
              <div class="cu-notice">{lr.text}</div>
            {:else}
              {#if t.user?.command}
                <div class="cu-cmdline">{t.user.text}</div>
              {:else if t.user}
                <div class="cu-user">{#if t.user.images}<span class="cu-chip">🖼 {t.user.images}</span>{/if}{t.user.text}</div>
              {/if}
              <Rows rows={t.rows} {session} />
            {/if}
            {#if t.done && t.result?.durationMs && !lr}
              <div class="cu-turn-meta">{fmtDuration(t.result.durationMs)}{t.result.costUsd ? ` · $${t.result.costUsd.toFixed(2)} total` : ""}</div>
            {/if}
          </div>
        {/each}
        {#if session.chat.busy && !session.pending.length}
          <div class="cu-working"><svg class="tt-spin" viewBox="0 0 16 16" width="11" height="11" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M8 1.5a6.5 6.5 0 1 1-4.6 1.9" /></svg> Working…</div>
        {/if}
        {#if session.error}
          <div class="cu-notice error">{session.error}</div>
        {/if}
      </div>
    </div>

    <div class="cu-dock">
      {#if session.pending.length}
        {#key session.pending[0].requestId}
          <PermissionCard {session} req={session.pending[0]} active={focused && visible} />
        {/key}
      {/if}
      <!-- Stays mounted under a request card, so a half-typed message survives. -->
      <Composer bind:this={composer} {session} />
    </div>
  {:else}
    <div class="cu-faint cu-center">This session has ended.</div>
  {/if}
</div>
