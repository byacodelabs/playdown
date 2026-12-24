<script lang="ts">
  // One turn (page.html `turnNode()`): your message (pictures and files on it,
  // a command in blue), then Claude's rows, or a divider. Your messages (not
  // commands) carry `pin` + `data-pin`, for the pinned row at the top.
  // `.ubub` keeps white space: no whitespace between its nodes here.
  import Row from "./Row.svelte";
  import { chatCtx } from "./ctx.svelte";
  import { safePic, svg, type Turn } from "./lib";

  let { t, idx }: { t: Turn; idx: number } = $props();
  const c = chatCtx();

  const nPics = $derived(t.i || 0);
  const pin = $derived(!t.c && t.div == null);
  const pinText = $derived(String(t.u || "").trim() || (nPics ? "🖼 Picture" : "Attached files"));
  const said = $derived(t.c ? String(t.u || "").replace(new RegExp("^/" + t.c.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + "\\s*"), "") : String(t.u ?? ""));
  const took = $derived(t.ms != null && t.ms >= 1000 ? Math.round(t.ms / 1000) + "s" : t.ms + "ms");
</script>

<div class="turn">
  {#if t.u != null || t.c}<div class={pin ? "ubub pin" : "ubub"} data-pin={pin ? pinText : undefined}>{#if nPics || (t.fl && t.fl.length)}<div class="atts">{#each { length: nPics }, n}{@const thumb = safePic(t.ims && t.ims[n])}<button class="th2" aria-label="Open picture" onclick={() => c.openPic(t.k, n, thumb || "")}>{#if thumb}<img src={thumb} alt="" />{:else}🖼{/if}</button>{/each}{#each t.fl || [] as name}<div class="fchip">{@html svg("doc")}<span>{name}</span></div>{/each}</div>{/if}{#if t.c}<span class="cmd">{"/" + t.c + " "}</span>{/if}{said}</div>{/if}
  {#if t.div != null}
    <div class="div"><span>{t.div}</span></div>
  {:else}
    {#each t.rows || [] as r, i}<Row {r} k={idx + ":" + i} />{/each}
    {#if t.d && t.ms}<div class="tmeta">{took}</div>{/if}
  {/if}
</div>
