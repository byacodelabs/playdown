<script lang="ts">
  // A Workflow tool card (page.html `wfNode()`): what runs now, the phases on
  // one line (tap for all of them), the latest agents, and a summary line.
  import Agent from "./Agent.svelte";
  import { chatCtx } from "./ctx.svelte";
  import { CHEV, fmtTok, ringClass, shortDur, timedText, type Json } from "./lib";

  let { t, key }: { t: Json; key: string } = $props();
  const c = chatCtx();

  const w = $derived(t.wf as Json);
  const ph = $derived((w.ph ?? []) as [string, string][]);
  const ag = $derived((w.ag ?? []) as Json[]);
  const running = $derived(w.st === "running");
  const open = $derived(c.isOpen(key, true));
  const live = $derived(ag.filter((a) => a.s === "run"));
  /** The newest step of the newest running agent that has one. */
  const doing = $derived.by(() => {
    if (!running) return "";
    for (let i = live.length - 1; i >= 0; i--) {
      const st = (live[i].st ?? []) as string[];
      if (st.length) return live[i].l + ": " + st[st.length - 1];
    }
    return "";
  });

  // Phases: one line ("Phase 2 of 7 · Implement · next: Local run"), tap for all of them.
  const pk = $derived("ph:" + key);
  const po = $derived(c.isOpen(pk, false));
  const cur = $derived(w.cur >= 0 ? ph[w.cur] : null);
  const phRing = $derived(ringClass(cur && cur[1] === "now" ? "run" : cur && cur[1] === "failed" ? "err" : cur ? "ok" : ""));
  const phHead = $derived(w.cur >= 0 ? "Phase " + (w.cur + 1) + " of " + ph.length : ph.length + " phase" + (ph.length === 1 ? "" : "s"));
  const phTail = $derived((cur ? " · " + cur[0] : "") + (w.nx ? " · next: " + w.nx : ""));
  const mark = (s: string) => (s === "done" ? "✓ " : s === "now" ? "● " : s === "failed" ? "✕ " : s === "stopped" ? "■ " : "");

  // Agents: the latest three, older ones on request.
  const ek = $derived("ea:" + key);
  const every = $derived(c.isOpen(ek, false) || ag.length <= 4);
  const shown = $derived(every ? ag : ag.slice(-3));
  const hidden = $derived(ag.length - shown.length);

  // Summary line.
  const summary = $derived.by(() => {
    let run = 0,
      done = 0,
      bad = 0;
    ag.forEach((a) => {
      if (a.s === "run") run++;
      else if (a.s === "err") bad++;
      else done++;
    });
    const st = String(w.st ?? "");
    const word = running ? "Started in the background" : st === "completed" ? "Completed" : st === "unknown" ? "Not finished in this session" : st.charAt(0).toUpperCase() + st.slice(1);
    const bits = [word];
    if (run) bits.push(run + " running");
    if (done) bits.push(done + " done");
    if (bad) bits.push(bad + " failed");
    if (w.tu) bits.push(w.tu + " tool uses");
    if (w.tk) bits.push(fmtTok(w.tk) + " tokens");
    return bits.join(" · ");
  });

  // Header note (desktop: "12 agents · 1h 2m · 240k tokens").
  const note = $derived.by(() => {
    const bits: string[] = [];
    if (ag.length + (w.more ?? 0)) bits.push(count(ag.length + (w.more ?? 0)));
    const t0 = running ? c.started("w:" + t.id, w.el) : 0;
    const ms = t0 ? Math.max(0, c.now - t0) : (w.ms ?? 0);
    if (ms >= 1000) bits.push(shortDur(ms));
    if (w.tk) bits.push(fmtTok(w.tk) + " tokens");
    return bits.join(" · ");
  });
  const count = (n: number) => n + " agent" + (n === 1 ? "" : "s");

  function flipAndRender(k: string, now: boolean) {
    c.flip(k, now);
    c.render(true);
  }
</script>

<div class={"tool wf" + (w.st === "failed" ? " err" : "")} id={"wf-" + t.id}>
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="th" onclick={() => flipAndRender(key, open)}><span class={ringClass(running ? "run" : w.st === "failed" ? "err" : w.st === "completed" ? "ok" : "")}></span><span class="vb">Workflow</span><span class="dt">{[w.nm, w.tid].filter(Boolean).join(" · ") || "starting…"}</span>{#if note}<span class="wn">{note}</span>{/if}<span class="ch">{open ? "▾" : "▸"}</span></div>
  {#if open}
    {#if doing}<div class="wdo">{doing}</div>{/if}
    {#if ph.length}
      <div class={"wph" + (po ? " open" : "")}>
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
        <div class="wpl" onclick={() => flipAndRender(pk, po)}><span class={phRing}></span><span class="tx"><b>{phHead}</b>{phTail}</span>{@html CHEV}</div>
        {#if po}
          <div class="wps">{#each ph as p, i}{#if i}<i>→</i>{/if}<span class={"pz " + p[1]}>{mark(p[1]) + p[0]}</span>{/each}</div>
        {/if}
      </div>
    {/if}
    {#if ag.length}
      <div class="wag">
        {#if hidden > 0}
          <button class="wmore" onclick={() => flipAndRender(ek, false)}>{"Show " + hidden + " earlier agent" + (hidden === 1 ? "" : "s")}</button>
        {:else if every && w.more}
          <div class="wft">{w.more + " older agent" + (w.more === 1 ? "" : "s") + " not shown"}</div>
        {/if}
        {#each shown as a}<Agent {t} {key} {a} dflt={running && a.s === "run" && live.length <= 2} />{/each}
      </div>
    {:else if running}
      <div class="wdo">Starting agents…</div>
    {/if}
    <div class="wft">{timedText(summary, c.started("w:" + t.id, w.el), w.ms, c.now)}</div>
  {/if}
</div>
