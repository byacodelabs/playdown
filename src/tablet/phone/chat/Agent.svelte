<script lang="ts">
  // One agent of a workflow (page.html `agentNode()`): its label, type and
  // numbers; open, its latest steps and, on request, every step it took.
  import { untrack } from "svelte";
  import { chatCtx } from "./ctx.svelte";
  import { fmtTok, ringClass, timedText, type Json } from "./lib";

  let { t, key, a, dflt }: { t: Json; key: string; a: Json; dflt: boolean } = $props();
  const c = chatCtx();

  const st = $derived((a.st ?? []) as string[]);
  const ak = $derived("ag:" + key + ":" + (a.aid || a.l));
  const open = $derived(c.isOpen(ak, dflt));
  const nums = $derived.by(() => {
    const n: string[] = [];
    if (a.tc) n.push(a.tc + " tool" + (a.tc === 1 ? "" : "s"));
    if (a.tk) n.push(fmtTok(a.tk) + " tok");
    return n.join(" · ");
  });

  // "Show all N steps": only when the agent has more than the latest few.
  const canAll = $derived(!!a.aid && (a.tc > st.length || !st.length));
  const sk = $derived(t.id + ":" + a.aid);
  const lk = $derived("all:" + sk);
  const all = $derived(c.steps[sk]);
  const showing = $derived(c.isOpen(lk, false));
  const waitText = $derived.by(() => {
    const q = c.asked[sk];
    return q && q.n >= 3 && !c.online ? "Could not load the steps." : q && q.n >= 3 ? "Could not load the steps. Close the list and open it again." : "Loading…";
  });

  function toggleRow() {
    c.flip(ak, open);
    c.render(true);
  }
  function toggleAll() {
    if (!showing && !(c.online && c.id)) {
      c.flash("Not connected to Playdown");
      return;
    }
    if (!showing) delete c.asked[sk];
    c.flip(lk, showing);
    c.render(true);
  }

  // An open list asks for the steps (again) while it has none, or the agent has moved on since.
  $effect(() => {
    void c.rev;
    if (!open || !canAll || !showing) return;
    const got = c.steps[sk];
    if (!got || (a.s === "run" && got.tc !== a.tc)) untrack(() => c.askSteps(t.id, a, sk));
  });

  // Opens at the newest step; after that it keeps where the user scrolled to.
  let ol = $state<HTMLOListElement>();
  $effect(() => {
    void c.rev;
    void all?.steps.length;
    const el = ol;
    if (!el) return;
    const pos = untrack(() => c.listPos[lk]);
    requestAnimationFrame(() => {
      el.scrollTop = pos == null || pos.bottom ? el.scrollHeight : pos.top;
    });
  });
  function onListScroll() {
    if (!ol) return;
    c.listPos[lk] = { top: ol.scrollTop, bottom: ol.scrollHeight - ol.scrollTop - ol.clientHeight < 8 };
  }
</script>

<div class="ag">
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="ar" onclick={toggleRow}><span class={ringClass(a.s)}></span><div class="nm"><span class="lb">{a.l}</span>{#if a.ty}<span class="ty">{a.ty}</span>{/if}{#if !open}<span class={"ln" + (a.s === "err" ? " bad" : "")}>{a.ln}</span>{/if}</div><span class="num">{timedText(nums, c.started("a:" + t.id + ":" + (a.aid || a.l), a.el), a.ms, c.now)}</span></div>
  {#if open}
    <div class="ast">
      {#if a.s !== "run"}<div class={"ln" + (a.s === "err" ? " bad" : "")}>{a.ln}</div>{/if}
      {#if st.length}
        {#each st as x, i}<div class={"stp" + (i === st.length - 1 && a.s === "run" ? " now" : "")}>{x}</div>{/each}
      {:else if a.s === "run"}
        <div class="stp">Starting…</div>
      {/if}
      {#if canAll}
        <button class="wall" onclick={toggleAll}>{showing ? "Hide steps" : "Show all " + (a.tc || "") + " steps"}</button>
        {#if showing}
          <ol class="wlist" start={all ? Math.max(1, all.count - all.steps.length + 1) : undefined} bind:this={ol} onscroll={onListScroll}>
            {#if all}
              {#each all.steps as x}<li>{x}</li>{/each}
              {#if !all.steps.length}<li>No steps recorded.</li>{/if}
            {:else}
              <li>{waitText}</li>
            {/if}
          </ol>
          {#if all && all.count > all.steps.length}<div class="ln">{"The oldest " + (all.count - all.steps.length) + " steps are left out."}</div>{/if}
        {/if}
      {/if}
    </div>
  {/if}
</div>
