<script lang="ts">
  import { untrack } from "svelte";
  import type { Side } from "../types";
  import { settings } from "../stores/settings.svelte";
  import { terminal } from "../stores/terminal.svelte";
  import { meters, type AgentSession, type TermMeter } from "../stores/meters.svelte";
  import { pct, gib, level, tokens, age, resetAt } from "../meters/format";

  let { side }: { side: Side } = $props();

  // Readings run only while this panel is mounted.
  $effect(() => untrack(() => meters.acquireSys()));
  $effect(() => untrack(() => meters.acquireAgents()));

  /** Bridge reports for terminals that are still open, newest first. */
  const termRows = $derived.by(() => {
    const out: { m: TermMeter; name: string }[] = [];
    for (const m of meters.termMeters) {
      const t = terminal.sessions.find((s) => s.id === m.id);
      if (t) out.push({ m, name: t.custom || t.title || t.label });
    }
    return out.sort((a, b) => b.m.updated_at - a.m.updated_at);
  });

  /** Plan limits are per account: show the freshest report once. */
  const plan = $derived.by(() => {
    let best: TermMeter | null = null;
    for (const m of meters.termMeters) {
      if ((m.five_hour || m.seven_day) && (!best || m.updated_at > best.updated_at)) best = m;
    }
    return best;
  });

  /** Sessions already shown through the bridge are not listed twice. */
  const bridged = $derived(new Set(meters.termMeters.map((m) => m.session_id).filter(Boolean)));

  /** Sessions grouped by folder, newest first. */
  const folders = $derived.by(() => {
    const map = new Map<string, AgentSession[]>();
    for (const s of meters.agents) {
      if (bridged.has(s.session_id)) continue;
      const list = map.get(s.cwd) ?? [];
      list.push(s);
      map.set(s.cwd, list);
    }
    const out = [...map.entries()].map(([cwd, list]) => ({
      cwd,
      list: list.sort((a, b) => (b.last_activity ?? 0) - (a.last_activity ?? 0)),
    }));
    return out.sort((a, b) => (b.list[0].last_activity ?? 0) - (a.list[0].last_activity ?? 0));
  });

  // Re-render ages without waiting for new data.
  let now = $state(Date.now());
  $effect(() => {
    const t = setInterval(() => (now = Date.now()), 15_000);
    return () => clearInterval(t);
  });

  /** A session with no write for 10 minutes is shown dimmed, with its age. */
  const IDLE_SECS = 600;

  function baseName(p: string): string {
    return p.split(/[/\\]/).filter(Boolean).pop() ?? p;
  }

  function shortModel(m: string | null): string {
    return m ? m.replace(/^claude-/, "") : "model n/a";
  }

  function limitName(kind: string): string {
    return kind === "seven_day" ? "weekly" : kind === "five_hour" ? "5-hour" : kind.replace(/_/g, " ");
  }

  const sys = $derived(meters.sys);
  const memShare = $derived(
    sys?.mem_total && sys.mem_used != null ? sys.mem_used / sys.mem_total : null,
  );

  function width(share: number | null | undefined): string {
    return share == null ? "0%" : `${Math.round(Math.min(1, Math.max(0, share)) * 100)}%`;
  }
</script>

<aside class="outline meters-panel panel-{side}">
  <div class="panel-header">
    <span class="panel-title">Meters</span>
    <button class="icon-btn" title="Hide meters" onclick={() => settings.setMetersOpen(false)}>×</button>
  </div>
  <div class="meters-body">
    <div class="mt-section">Computer</div>
    <div class="mt-row">
      <span class="mt-label">CPU</span>
      <span class="mt-val">{pct(sys?.cpu_busy)}</span>
    </div>
    <div class="mt-bar" class:unknown={sys?.cpu_busy == null}>
      <span class="mt-fill {level(sys?.cpu_busy)}" style="width: {width(sys?.cpu_busy)}"></span>
    </div>
    <div class="mt-row">
      <span class="mt-label">Memory</span>
      <span class="mt-val">{gib(sys?.mem_used)} / {gib(sys?.mem_total)} GB</span>
    </div>
    <div class="mt-bar" class:unknown={memShare == null}>
      <span class="mt-fill {level(memShare)}" style="width: {width(memShare)}"></span>
    </div>
    {#if sys?.pressure}
      <div class="mt-row">
        <span class="mt-label">Pressure</span>
        <span class="mt-val mt-pressure {sys.pressure}">{sys.pressure}</span>
      </div>
    {/if}
    {#if sys?.cores}
      <div class="mt-note">{sys.cores} cores</div>
    {/if}

    <div class="mt-section">Agents <span class="mt-sub">Claude Code</span></div>
    {#if plan}
      <div class="mt-row">
        <span class="mt-label">Plan limits</span>
        <span class="mt-val mt-age" title="Last report">{age(plan.updated_at, now)}</span>
      </div>
      {#each [["5-hour", plan.five_hour], ["Weekly", plan.seven_day]] as const as [name, w] (name)}
        {#if w}
          <div class="mt-row">
            <span class="mt-label">{name}</span>
            <span class="mt-val">{pct(w.used_percentage / 100)}{w.resets_at ? ` · ${resetAt(w.resets_at)}` : ""}</span>
          </div>
          <div class="mt-bar">
            <span class="mt-fill {level(w.used_percentage / 100)}" style="width: {width(w.used_percentage / 100)}"></span>
          </div>
        {/if}
      {/each}
    {/if}
    {#each termRows as { m, name } (m.id)}
      {@const share = m.context_used != null && m.context_size ? m.context_used / m.context_size : null}
      <div class="mt-folder" title="Terminal">{name}</div>
      <div class="mt-agent">
        <div class="mt-row">
          <span class="mt-label mt-model">{m.model ?? "model n/a"}</span>
          <span class="mt-val mt-age" title="Last report">{age(m.updated_at, now)}</span>
        </div>
        <div class="mt-row">
          <span class="mt-label">Context</span>
          <span class="mt-val">{tokens(m.context_used)} / {tokens(m.context_size)}</span>
        </div>
        <div class="mt-bar" class:unknown={share == null}>
          <span class="mt-fill {level(share)}" style="width: {width(share)}"></span>
        </div>
        {#if m.cost_usd != null}
          <div class="mt-row">
            <span class="mt-label">Cost <span class="muted-inline">estimate</span></span>
            <span class="mt-val">${m.cost_usd.toFixed(2)}</span>
          </div>
        {/if}
      </div>
    {/each}
    {#if !meters.agentsAt}
      <div class="mt-note">Reading…</div>
    {:else if !folders.length && !termRows.length}
      <div class="mt-note">No Claude Code session in the last 6 hours for the open folder or local terminals.</div>
    {/if}
    {#each folders as f (f.cwd)}
      <div class="mt-folder" title={f.cwd}>{baseName(f.cwd)}</div>
      {#each f.list as s (s.session_id)}
        {@const idle = s.last_activity != null && now / 1000 - s.last_activity > IDLE_SECS}
        <div class="mt-agent" class:idle>
          <div class="mt-row">
            <span class="mt-label mt-model" title={s.model ?? ""}>{shortModel(s.model)}</span>
            <span class="mt-val mt-age" title="Last activity">{age(s.last_activity, now)}</span>
          </div>
          <div class="mt-row">
            <span class="mt-label">Context</span>
            <span class="mt-val">{tokens(s.context_tokens)}</span>
          </div>
          <div class="mt-row">
            <span class="mt-label">New in / out</span>
            <span class="mt-val">{tokens(s.input + s.cache_write)} / {tokens(s.output)}</span>
          </div>
          <div class="mt-row">
            <span class="mt-label">Cache read</span>
            <span class="mt-val">{tokens(s.cache_read)}</span>
          </div>
          {#if s.cost_usd != null}
            <div class="mt-row">
              <span class="mt-label">Cost <span class="muted-inline">estimate</span></span>
              <span class="mt-val">${s.cost_usd.toFixed(2)}</span>
            </div>
          {/if}
          {#if s.limit}
            <div class="mt-limit">{limitName(s.limit.kind)} limit reached, resets {resetAt(s.limit.resets_at)}</div>
          {/if}
        </div>
      {/each}
    {/each}
    {#if meters.agentsAt && !meters.termMeters.length}
      <div class="mt-note">Context % and plan limits need the status line bridge: Settings, Terminal, Meters.</div>
    {/if}
  </div>
</aside>
