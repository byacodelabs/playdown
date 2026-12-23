<script lang="ts">
  // page.html `markdown()`: fenced code, headings, lists, pipe tables, `code`,
  // **bold**. All of it as text. Written without whitespace between nodes:
  // code blocks keep it as typed.
  import { markdown, inline } from "./lib";

  let { text, cls = "" }: { text: string; cls?: string } = $props();
  const blocks = $derived(markdown(text));
</script>

{#snippet inl(s: string)}{#each inline(s) as x}{#if x.k === "code"}<code>{x.s}</code>{:else if x.k === "b"}<b>{x.s}</b>{:else}{x.s}{/if}{/each}{/snippet}

<div class={"md" + cls}>{#each blocks as b}{#if b.k === "p"}<p>{@render inl(b.text)}</p>{:else if b.k === "code"}<pre><code>{b.text}</code></pre>{:else if b.k === "table"}<pre>{b.text}</pre>{:else if b.k === "list"}{#if b.ord}<ol>{#each b.items as it}<li>{@render inl(it)}</li>{/each}</ol>{:else}<ul>{#each b.items as it}<li>{@render inl(it)}</li>{/each}</ul>{/if}{:else}<h4>{@render inl(b.text)}</h4>{/if}{/each}</div>
