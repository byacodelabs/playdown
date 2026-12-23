<script lang="ts">
  import { onDestroy } from "svelte";
  import { copyText } from "../tauri/clipboard";

  let { text, title }: { text: string; title: string } = $props();

  let copied = $state(false);
  let timer: ReturnType<typeof setTimeout> | undefined;

  async function copy() {
    if (!(await copyText(text))) return;
    copied = true;
    clearTimeout(timer);
    timer = setTimeout(() => (copied = false), 1500);
  }
  onDestroy(() => clearTimeout(timer));
</script>

<button class="cu-copy" class:copied title={copied ? "Copied" : title} aria-label={copied ? "Copied" : title} onclick={copy}>
  <svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
    {#if copied}
      <path d="M3 8.5 6.5 12 13 4.5" />
    {:else}
      <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" /><path d="M10.5 5.5V4A1.5 1.5 0 0 0 9 2.5H4A1.5 1.5 0 0 0 2.5 4v5A1.5 1.5 0 0 0 4 10.5h1.5" />
    {/if}
  </svg>
</button>
