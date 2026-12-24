<script lang="ts">
  // page.html `markdown()`: fenced code, headings, lists, pipe tables, `code`,
  // **bold**. All of it as text. Written without whitespace between nodes:
  // code blocks keep it as typed.
  import { markdown, inline } from "./lib";
  import { chatCtx } from "./ctx.svelte";

  let { text, cls = "" }: { text: string; cls?: string } = $props();
  const blocks = $derived(markdown(text));
  const c = chatCtx();

  // One handler for every link and path in the text (a tap, not a hover).
  function tap(e: MouseEvent) {
    const el = (e.target as HTMLElement | null)?.closest<HTMLElement>("[data-url], [data-path]");
    if (!el) return;
    e.preventDefault();
    if (el.dataset.url) c.openLink(el.dataset.url);
    else c.openPath(el.dataset.path!, el.dataset.line ? Number(el.dataset.line) : undefined);
  }
</script>

{#snippet inl(s: string)}{#each inline(s) as x}{#if x.k === "code"}{#if x.path}<code class="lk" data-path={x.path.raw} data-line={x.path.line}>{x.s}</code>{:else}<code>{x.s}</code>{/if}{:else if x.k === "url"}<button type="button" class="lk" data-url={x.url}>{x.s}</button>{:else if x.k === "b"}<b>{x.s}</b>{:else}{x.s}{/if}{/each}{/snippet}

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class={"md" + cls} onclick={tap}>{#each blocks as b}{#if b.k === "p"}<p>{@render inl(b.text)}</p>{:else if b.k === "code"}<pre><code>{b.text}</code></pre>{:else if b.k === "table"}<pre>{b.text}</pre>{:else if b.k === "list"}{#if b.ord}<ol>{#each b.items as it}<li>{@render inl(it)}</li>{/each}</ol>{:else}<ul>{#each b.items as it}<li>{@render inl(it)}</li>{/each}</ul>{/if}{:else}<h4>{@render inl(b.text)}</h4>{/if}{/each}</div>
