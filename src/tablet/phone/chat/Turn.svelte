<script lang="ts">
  // One turn (page.html `turnNode()`): your message (pictures and files on it,
  // a command in blue), then Claude's rows, or a divider. Your messages (not
  // commands) carry `pin` + `data-pin`, for the pinned row at the top.
  // `.ubub` keeps white space: no whitespace between its nodes here.
  import Row from "./Row.svelte";
  import { chatCtx } from "./ctx.svelte";
  import { safePic, svg, type Turn } from "./lib";
  import { dayBreak, fmtClock, fmtDuration, fmtFull } from "../../../lib/claude-ui/tools";

  let { t, idx, prev }: { t: Turn; idx: number; prev?: Turn } = $props();
  const c = chatCtx();

  const nPics = $derived(t.i || 0);
  const pin = $derived(!t.c && t.div == null);
  const pinText = $derived(String(t.u || "").trim() || (nPics ? "🖼 Picture" : "Attached files"));
  const said = $derived(t.c ? String(t.u || "").replace(new RegExp("^/" + t.c.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + "\\s*"), "") : String(t.u ?? ""));
  // As on the desktop: a day divider when the day changes, the time under your message with a
  // copy button, and under Claude's answer when it ended, how long it took and what it cost.
  const day = $derived(dayBreak(prev?.ts ?? prev?.te, t.ts ?? t.te));
  const copyable = $derived(!t.c && !!String(t.u ?? "").trim());
  const meta = $derived(
    t.d && t.div == null
      ? [t.te ? fmtClock(t.te) : "", t.ms ? fmtDuration(t.ms) : "", t.ms && t.cost ? "$" + t.cost.toFixed(2) + " total" : ""].filter(Boolean).join(" · ")
      : "",
  );

  let copied = $state(false);
  let timer: ReturnType<typeof setTimeout> | undefined;
  async function copy() {
    const text = String(t.u ?? "");
    let ok = false;
    try {
      await navigator.clipboard.writeText(text);
      ok = true;
    } catch {
      // No clipboard permission: the old way, through a text box.
      const ta = document.createElement("textarea");
      ta.value = text;
      ta.style.cssText = "position:fixed;opacity:0";
      document.body.appendChild(ta);
      ta.select();
      try {
        ok = document.execCommand("copy");
      } catch {}
      ta.remove();
    }
    if (!ok) return c.flash("Could not copy.");
    copied = true;
    clearTimeout(timer);
    timer = setTimeout(() => (copied = false), 1500);
  }
</script>

{#if day}<div class="div day"><span>{day}</span></div>{/if}
<div class="turn">
  {#if t.u != null || t.c}<div class={pin ? "ubub pin" : "ubub"} data-pin={pin ? pinText : undefined}>{#if nPics || (t.fl && t.fl.length)}<div class="atts">{#each { length: nPics }, n}{@const thumb = safePic(t.ims && t.ims[n])}<button class="th2" aria-label="Open picture" onclick={() => c.openPic(t.k, n, thumb || "")}>{#if thumb}<img src={thumb} alt="" />{:else}🖼{/if}</button>{/each}{#each t.fl || [] as name}<div class="fchip">{@html svg("doc")}<span>{name}</span></div>{/each}</div>{/if}{#if t.c}<span class="cmd">{"/" + t.c + " "}</span>{/if}{said}</div>{/if}
  {#if t.u != null && !t.c && (copyable || t.ts)}<div class="utime">{#if copyable}<button class={"cpy" + (copied ? " on" : "")} aria-label={copied ? "Copied" : "Copy message"} onclick={copy}>{@html svg(copied ? "check" : "copy")}</button>{/if}{#if t.ts}<span title={fmtFull(t.ts)}>{fmtClock(t.ts)}</span>{/if}</div>{/if}
  {#if t.div != null}
    <div class="div"><span>{t.div}</span></div>
  {:else}
    {#each t.rows || [] as r, i}<Row {r} k={idx + ":" + i} />{/each}
    {#if meta}<div class="tmeta" title={t.te ? fmtFull(t.te) : undefined}>{meta}</div>{/if}
  {/if}
</div>
