<script lang="ts">
  import type { Row } from "./model.svelte";
  import type { ClaudeUiSession } from "./session.svelte";
  import { hiddenTool, fmtDuration } from "./tools";
  import Markdown from "./Markdown.svelte";
  import ToolCard from "./ToolCard.svelte";

  let { rows, session, depth = 0 }: { rows: Row[]; session: ClaudeUiSession; depth?: number } = $props();
</script>

{#each rows as r (r.key)}
  {#if r.kind === "text"}
    <div class="cu-text" class:streaming={r.streaming}><Markdown text={r.text} /></div>
  {:else if r.kind === "thinking"}
    <details class="cu-thinking">
      <summary>
        {#if r.streaming}Thinking…{:else}Thought{r.ms ? ` for ${fmtDuration(r.ms)}` : ""}{/if}
      </summary>
      {#if r.text}<div class="cu-thinking-body">{r.text}</div>{/if}
    </details>
  {:else if r.kind === "notice"}
    <div class="cu-notice {r.level}">{r.text}</div>
  {:else if r.kind === "compact"}
    <details class="cu-compact">
      <summary>Conversation compacted</summary>
      {#if r.summary}<div class="cu-thinking-body">{r.summary}</div>{/if}
    </details>
  {:else if r.kind === "tool" && !hiddenTool(r.name)}
    <ToolCard tool={r} {session} {depth} />
  {/if}
{/each}
