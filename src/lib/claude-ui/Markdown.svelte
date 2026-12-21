<script lang="ts">
  import { onMount } from "svelte";
  import { openUrl } from "@tauri-apps/plugin-opener";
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

  // Links open in the browser; the app window never navigates away.
  function onClick(e: MouseEvent) {
    const a = (e.target as HTMLElement).closest("a");
    if (!a) return;
    e.preventDefault();
    const href = a.getAttribute("href") ?? "";
    if (/^https?:\/\//i.test(href)) void openUrl(href);
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="markdown-body cu-md" onclick={onClick}>{@html html}</div>
