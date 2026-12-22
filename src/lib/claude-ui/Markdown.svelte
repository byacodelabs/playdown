<script lang="ts">
  import { onMount } from "svelte";
  import { render, ensureHighlighter } from "../markdown/render";

  // Playdown's own renderer (raw HTML off) and .markdown-body styles.
  let { text }: { text: string } = $props();

  let highlighted = $state(false);
  onMount(() => {
    void ensureHighlighter().then(() => (highlighted = true));
  });

  const html = $derived.by(() => {
    void highlighted; // re-render once code highlighting has loaded
    // linkify turns file names like CLAUDE.md into links (.md is a domain):
    // keep only links written with a scheme.
    return render(text).html.replace(/<a href="https?:\/\/([^"]+)">\1<\/a>/g, "$1");
  });

</script>

<!-- Link clicks are handled by the transcript (links.ts). -->
<div class="markdown-body cu-md">{@html html}</div>
