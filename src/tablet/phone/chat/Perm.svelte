<script lang="ts">
  // What Claude waits for (page.html `permNode()`): a question card, a plan to
  // approve, or a tool to allow. View-only devices see it without the buttons.
  import Markdown from "./Markdown.svelte";
  import Diff from "./Diff.svelte";
  import { chatCtx } from "./ctx.svelte";
  import type { Pending } from "./lib";

  let { p }: { p: Pending } = $props();
  const c = chatCtx();
  const ro = $derived(c.viewOnly);
  let why = $state("");

  const picked = (k: string, l: string) => (c.picks[k] || []).indexOf(l) >= 0;
  function pick(k: string, multi: boolean, l: string) {
    const cur = c.picks[k] || [];
    c.picks[k] = multi ? (cur.indexOf(l) >= 0 ? cur.filter((x) => x !== l) : cur.concat([l])) : [l];
    c.redrawPending();
  }
  const done = $derived(!!p.q && p.q.every((_q, qi) => (c.picks[p.r + ":" + qi] || []).length));
  function submit() {
    const answers: Record<string, string> = {};
    (p.q ?? []).forEach((q, qi) => {
      answers[q.q] = (c.picks[p.r + ":" + qi] || []).join(", ");
    });
    c.sendUi({ op: "ui_allow", req: p.r, answers });
  }
  const alwaysLabel = $derived.by(() => {
    const lbl = "Yes, " + p.always;
    return lbl.length > 90 ? lbl.slice(0, 89) + "…" : lbl;
  });
</script>

{#if p.q}
  <div class="perm">
    <div class="pt">Claude has a question</div>
    {#each p.q as q, qi}
      {@const k = p.r + ":" + qi}
      <div class="pq">
        {#if q.h}<small>{q.h.toUpperCase()}</small>{/if}
        <b>{q.q}</b>
        {#each q.o as o}
          <button class={"opt" + (picked(k, o.l) ? " on" : "")} onclick={ro ? undefined : () => pick(k, q.m, o.l)}>{o.l}{#if o.d}<small>{o.d}</small>{/if}</button>
        {/each}
      </div>
    {/each}
    {#if !ro}
      <div class="acts">
        <button class="yes" disabled={!done} onclick={submit}>Submit answers</button>
        <button class="no" onclick={() => c.sendUi({ op: "ui_deny", req: p.r })}>Skip</button>
      </div>
    {/if}
  </div>
{:else if p.plan != null}
  <div class="perm">
    <div class="pt">Ready to code? Claude's plan:</div>
    <Markdown text={p.plan} cls=" blk wrap" />
    {#if !ro}
      <div class="acts">
        <button class="yes" onclick={() => c.sendUi({ op: "ui_allow", req: p.r, mode: "acceptEdits" })}>Yes, auto-accept edits</button>
        <button class="" onclick={() => c.sendUi({ op: "ui_allow", req: p.r, mode: "default" })}>Yes, ask before each edit</button>
        <button class="no" onclick={() => c.sendUi({ op: "ui_deny", req: p.r })}>No, keep planning</button>
      </div>
    {/if}
  </div>
{:else}
  <div class="perm">
    <div class="pt">{"Allow " + (p.v || p.n) + "?"}{#if p.d && !p.cmd}<small>{" " + p.d}</small>{/if}</div>
    {#if p.cmd}<div class="blk wrap">{"$ " + p.cmd}</div>{/if}
    {#if p.diff}<Diff lines={p.diff} />{/if}
    {#if ro}
      <div class="note">View only: answer on the computer.</div>
    {:else}
      <div class="acts">
        <button class="yes" onclick={() => c.sendUi({ op: "ui_allow", req: p.r })}>Yes</button>
        {#if p.always}<button class="" onclick={() => c.sendUi({ op: "ui_allow", req: p.r, always: true })}>{alwaysLabel}</button>{/if}
        <button class="no" onclick={() => c.sendUi({ op: "ui_deny", req: p.r, message: why })}>No</button>
      </div>
      <input class="field why" placeholder="Reason, if No (optional)" bind:value={why} />
    {/if}
  </div>
{/if}
