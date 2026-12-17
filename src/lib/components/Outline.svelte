<script lang="ts">
  import { outline } from "../markdown/render";
  import { groups } from "../stores/groups.svelte";

  const headings = $derived.by(() => {
    const t = groups.activeTab;
    return t ? outline(groups.docContent(t.path)) : [];
  });

  const minLevel = $derived(
    headings.length ? Math.min(...headings.map((h) => h.level)) : 1,
  );
</script>

<div class="outline-list">
  {#if headings.length === 0}
    <div class="muted">{groups.activeTab ? "No headings" : "Open a document to see its headings"}</div>
  {:else}
    {#each headings as h (h.line)}
      <button
        class="outline-row"
        style="padding-left: {(h.level - minLevel) * 12 + 10}px"
        onclick={() => groups.scrollToHeading(h)}
      >
        <span class="ol-level">H{h.level}</span>
        <span class="ol-text">{h.text}</span>
      </button>
    {/each}
  {/if}
</div>
