<script lang="ts">
  // page.html `diffBlock()`: one line per span, coloured by its sign.
  import { diffLine } from "./lib";

  let { lines }: { lines: [string, string][] } = $props();
</script>

<div class="blk df">{#each lines as l}{@const d = diffLine(l)}<span class={d.cls}>{d.text}</span>{/each}</div>
