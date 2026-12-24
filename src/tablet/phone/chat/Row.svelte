<script lang="ts">
  // One row of a turn (page.html `rowNode()` + `toolNode()`): text, thinking,
  // a note, a compaction divider, a tool card (a subagent's rows nested in it),
  // or a background task that ended.
  import Row from "./Row.svelte";
  import Markdown from "./Markdown.svelte";
  import Diff from "./Diff.svelte";
  import Workflow from "./Workflow.svelte";
  import { chatCtx } from "./ctx.svelte";
  import type { Json } from "./lib";

  let { r, k }: { r: Json; k: string } = $props();
  const c = chatCtx();

  const hasBody = $derived(!!(r.cmd || r.out || r.diff || r.todos || r.plan || r.res || (r.kids && r.kids.length)));
  const open = $derived(c.isOpen(k, !!r.todos));
  function toggle() {
    c.flip(k, open);
    c.render(true);
  }
  const thought = (x: Json) => (x.on ? "Thinking…" : x.ms ? "Thought for " + Math.max(1, Math.round(x.ms / 1000)) + "s" : "Thought");
</script>

{#if r.t === "text"}
  <Markdown text={r.x} />
{:else if r.t === "think"}
  <div class="think">{thought(r)}</div>
{:else if r.t === "note"}
  <div class={"note" + (r.l === "error" ? " error" : "")}>{r.x}</div>
{:else if r.t === "compact"}
  <div class="div"><span>Conversation compacted</span></div>
{:else if r.t === "tool" && r.n === "Workflow" && r.wf}
  <Workflow t={r} key={k} />
{:else if r.t === "tool"}
  <div class={"tool" + (r.s === "err" ? " err" : "")} id={r.id ? "tool-" + r.id : undefined}>
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="th" onclick={hasBody ? toggle : undefined}><span class={r.s === "run" ? "spin" : "dot " + (r.s === "err" ? "blocked" : "done")}></span><span class="vb">{r.v || r.n}</span>{#if r.d}<span class="dt">{r.d}</span>{/if}{#if hasBody}<span class="ch">{open ? "▾" : "▸"}</span>{/if}</div>
    {#if hasBody && open}
      <div class="tb">
        {#if r.cmd}<div class="blk wrap">{"$ " + r.cmd}</div>{/if}
        {#if r.diff}<Diff lines={r.diff} />{/if}
        {#if r.todos}
          {#each r.todos as td}<div class={"todo " + td[0]}><b>{td[0] === "completed" ? "✓" : td[0] === "in_progress" ? "▸" : "○"}</b><span>{td[1]}</span></div>{/each}
        {/if}
        {#if r.plan}<Markdown text={r.plan} />{/if}
        {#if r.kids && r.kids.length}
          <div class="kids">
            {#each r.kids as kid, i}<Row r={kid} k={k + "." + i} />{/each}
          </div>
        {/if}
        {#if r.res}<div class="blk wrap">{r.res}</div>{/if}
        {#if r.out}<div class="blk wrap">{r.out}</div>{/if}
      </div>
    {/if}
  </div>
{:else if r.t === "tl"}
  <div class={"tl" + (r.ok ? "" : " bad")}><span class={"dot " + (r.ok ? "done" : "blocked")}></span><span>{r.w}</span>{#if r.n}<span class="nm">{"\u201c" + r.n + "\u201d"}</span>{/if}{#if r.e}<span class="en">{r.e}</span>{/if}</div>
{/if}
