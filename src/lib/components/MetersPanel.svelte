<script lang="ts">
  import { untrack } from "svelte";
  import { terminal } from "../stores/terminal.svelte";
  import { settings } from "../stores/settings.svelte";
  import { ui } from "../stores/ui.svelte";
  import {
    meters,
    type AgentSession,
    type TermMeter,
    type Provider,
    type Health,
  } from "../stores/meters.svelte";
  import { pct, gib, tokens, age, until, elapsed, health } from "../meters/format";

  // Readings run only while this view is shown.
  $effect(() => untrack(() => meters.acquireSys()));
  $effect(() => untrack(() => meters.acquireAgents()));
  // Agents' login state: asked once when the view opens (it runs their CLIs).
  $effect(() => {
    if (!meters.providers) untrack(() => void meters.loadProviders());
  });

  let now = $state(Date.now());
  $effect(() => {
    const t = setInterval(() => (now = Date.now()), 15_000);
    return () => clearInterval(t);
  });

  const sys = $derived(meters.sys);
  const memShare = $derived(sys?.mem_total && sys.mem_used != null ? sys.mem_used / sys.mem_total : null);
  const HEALTH_WORD: Record<Health, string> = { ok: "Normal", warn: "Busy", critical: "Critical" };

  // ---- gauges: a 270° ring of segments, lit up to the value ------------
  const SEGMENTS = 28;
  const R = 41;
  function polar(deg: number): string {
    const a = (deg * Math.PI) / 180;
    return `${(50 + R * Math.cos(a)).toFixed(2)} ${(50 + R * Math.sin(a)).toFixed(2)}`;
  }
  const SEG_PATHS = Array.from({ length: SEGMENTS }, (_, i) => {
    const step = 270 / SEGMENTS;
    const a0 = 135 + i * step + 1.3;
    const a1 = 135 + (i + 1) * step - 1.3;
    return `M ${polar(a0)} A ${R} ${R} 0 0 1 ${polar(a1)}`;
  });
  const lit = (share: number | null | undefined) =>
    share == null ? 0 : Math.round(Math.min(1, Math.max(0, share)) * SEGMENTS);

  // ---- CPU sparkline with a hover read-out -----------------------------
  const SPARK_W = 60;
  const SPARK_H = 30;
  const spark = $derived.by(() => {
    const h = meters.cpuHistory;
    if (h.length < 2) return null;
    const x = (i: number) => ((SPARK_W * (i + SPARK_W - h.length)) / (SPARK_W - 1)).toFixed(2);
    const y = (v: number) => (SPARK_H - 1 - v * (SPARK_H - 2)).toFixed(2);
    const line = h.map((v, i) => `${x(i)},${y(v)}`).join(" ");
    return { line, area: `${x(0)},${SPARK_H} ${line} ${x(h.length - 1)},${SPARK_H}` };
  });
  let hoverIdx = $state<number | null>(null);
  function sparkMove(e: PointerEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const h = meters.cpuHistory;
    const slot = Math.round(((e.clientX - r.left) / r.width) * (SPARK_W - 1));
    const i = slot - (SPARK_W - h.length);
    hoverIdx = i >= 0 && i < h.length ? i : null;
  }
  const hoverText = $derived.by(() => {
    const h = meters.cpuHistory;
    if (hoverIdx == null || hoverIdx >= h.length) return null;
    const ago = (h.length - 1 - hoverIdx) * 2;
    return `${pct(h[hoverIdx])} · ${ago ? `${ago}s ago` : "now"}`;
  });
  const hoverX = $derived(
    hoverIdx == null ? 0 : ((hoverIdx + SPARK_W - meters.cpuHistory.length) / (SPARK_W - 1)) * 100,
  );

  // ---- plan limits -------------------------------------------------------
  interface WindowRow {
    name: string;
    used: number; // 0..1
    resetsAt: number | null;
    windowMinutes: number;
  }

  /** Plan limits are per account: the freshest Claude Code report. */
  const claudePlan = $derived.by(() => {
    let best: TermMeter | null = null;
    for (const m of meters.termMeters) {
      if ((m.five_hour || m.seven_day) && (!best || m.updated_at > best.updated_at)) best = m;
    }
    return best;
  });
  const claudeRows = $derived.by((): WindowRow[] => {
    const p = claudePlan;
    if (!p) return [];
    const rows: WindowRow[] = [];
    if (p.five_hour) rows.push({ name: "5-hour", used: p.five_hour.used_percentage / 100, resetsAt: p.five_hour.resets_at, windowMinutes: 300 });
    if (p.seven_day) rows.push({ name: "Weekly", used: p.seven_day.used_percentage / 100, resetsAt: p.seven_day.resets_at, windowMinutes: 10080 });
    return rows;
  });
  const codexRows = $derived.by((): WindowRow[] => {
    const c = meters.codex;
    if (!c) return [];
    const name = (m: number | null) => (m == null ? "Limit" : m <= 300 ? "5-hour" : m >= 10000 ? "Weekly" : `${Math.round(m / 60)}-hour`);
    return [c.primary, c.secondary]
      .filter((w) => w != null)
      .map((w) => ({ name: name(w!.window_minutes), used: w!.used_percentage / 100, resetsAt: w!.resets_at, windowMinutes: w!.window_minutes ?? 300 }));
  });

  /** At the pace so far, does the window run out before it resets? */
  function outlook(w: WindowRow): { text: string; warn: boolean } | null {
    const gone = elapsed(w.resetsAt, w.windowMinutes, now);
    if (gone == null || gone < 0.1) return null;
    const projected = w.used / gone;
    return projected > 1 ? { text: "may run out", warn: true } : { text: "on track", warn: false };
  }

  const shown = $derived((meters.providers ?? []).filter((p) => p.installed));

  function login(p: Provider) {
    if (!p.login_cmd) return;
    if (!settings.terminalOpen) void settings.setTerminalOpen(true);
    terminal.create(p.login_cmd, true);
    ui.flash(`Log in in the new terminal, then press Refresh in Meters.`, "ok", 4000);
  }

  async function connect(on: boolean) {
    try {
      await meters.connectClaude(on);
      ui.flash(
        on
          ? "Connected: Claude Code sessions started from now on report here (settings.json backup kept)."
          : "Disconnected: your own status line is back.",
        "ok",
        4000,
      );
    } catch (e) {
      ui.flash(String(e));
    }
  }

  // ---- terminals and sessions ------------------------------------------
  const termRows = $derived.by(() => {
    const out: { m: TermMeter; name: string }[] = [];
    for (const m of meters.termMeters) {
      const t = terminal.sessions.find((s) => s.id === m.id);
      if (t) out.push({ m, name: t.custom || t.title || t.label });
    }
    return out.sort((a, b) => b.m.updated_at - a.m.updated_at);
  });
  const bridged = $derived(new Set(meters.termMeters.map((m) => m.session_id).filter(Boolean)));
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
  const IDLE_SECS = 600;
  const baseName = (p: string) => p.split(/[/\\]/).filter(Boolean).pop() ?? p;
  const shortModel = (m: string | null) => (m ? m.replace(/^claude-/, "") : "model n/a");
  const limitName = (kind: string) =>
    kind === "seven_day" ? "Weekly" : kind === "five_hour" ? "5-hour" : kind.replace(/_/g, " ");
  const clamp01 = (v: number | null | undefined) => (v == null ? 0 : Math.min(1, Math.max(0, v)));
</script>

{#snippet gauge(label: string, share: number | null | undefined, h: Health, sub: string)}
  <div class="mt-gauge h-{h}" title="{label}: {pct(share)} · {HEALTH_WORD[h]}">
    <svg viewBox="0 0 100 100" aria-hidden="true">
      {#each SEG_PATHS as d, i (i)}
        <path {d} class="seg" class:on={i < lit(share)} />
      {/each}
    </svg>
    <div class="mt-gauge-center">
      <span class="mt-gauge-val">{pct(share)}</span>
      <span class="mt-gauge-label">{label}</span>
    </div>
    <div class="mt-gauge-sub">{sub}</div>
    <div class="mt-state"><span class="mt-dot"></span>{HEALTH_WORD[h]}</div>
  </div>
{/snippet}

{#snippet windowRow(w: WindowRow)}
  {@const h = health(w.used)}
  {@const gone = elapsed(w.resetsAt, w.windowMinutes, now)}
  {@const o = outlook(w)}
  <div class="mt-win">
    <div class="mt-win-top">
      <span class="mt-win-name">{w.name}</span>
      <span class="mt-num">{pct(w.used)}</span>
    </div>
    <div class="mt-meter h-{h}" title="{pct(w.used)} used{gone != null ? `, ${pct(gone)} of the window gone (marker)` : ''}">
      <span class="mt-meter-fill" style="width: {clamp01(w.used) * 100}%"></span>
      {#if gone != null}<span class="mt-pace" style="left: {gone * 100}%"></span>{/if}
    </div>
    <div class="mt-win-foot">
      <span>{w.resetsAt ? `resets in ${until(w.resetsAt, now)}` : "reset time n/a"}</span>
      {#if o}
        <span
          class:mt-warn-text={o.warn}
          title={o.warn ? "At the pace so far, this runs out before it resets" : "At the pace so far, this lasts until it resets"}
          >{o.text}</span
        >
      {/if}
    </div>
  </div>
{/snippet}

<div class="meters-body">
  <div class="mt-section">Computer</div>
  <div class="mt-gauges">
    {@render gauge("CPU", sys?.cpu_busy, meters.cpuHealth, sys?.cores ? `${sys.cores} cores` : "")}
    {@render gauge(
      "Memory",
      memShare,
      meters.memHealth,
      `${gib(sys?.mem_used)}/${gib(sys?.mem_total)} GB`,
    )}
  </div>
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="mt-spark" onpointermove={sparkMove} onpointerleave={() => (hoverIdx = null)}>
    <div class="mt-spark-head">
      <span>CPU, last 2 min</span>
      <span class="mt-num">{hoverText ?? pct(meters.cpuSmooth)}</span>
    </div>
    <svg viewBox="0 0 {SPARK_W} {SPARK_H}" preserveAspectRatio="none" aria-label="CPU use over the last two minutes">
      <line x1="0" x2={SPARK_W} y1={SPARK_H * 0.3} y2={SPARK_H * 0.3} class="mt-spark-grid" />
      {#if spark}
        <polygon points={spark.area} class="mt-spark-area" />
        <polyline points={spark.line} class="mt-spark-line" />
      {/if}
    </svg>
    {#if hoverIdx != null}<span class="mt-spark-cursor" style="left: {hoverX}%"></span>{/if}
  </div>
  {#if sys?.pressure}
    <div class="mt-note">Memory state is macOS's own pressure reading: a full RAM is normal on a Mac.</div>
  {/if}

  <div class="mt-section mt-section-row">
    <span>Plan limits</span>
    <button class="mt-link" onclick={() => void meters.loadProviders()} disabled={meters.providersBusy}>
      {meters.providersBusy ? "Checking…" : "Refresh"}
    </button>
  </div>
  {#if !meters.providers}
    <div class="mt-note">Checking your agents…</div>
  {:else if !shown.length}
    <div class="mt-note">No coding agent found (Claude Code, Codex or opencode).</div>
  {/if}
  {#each shown as p (p.id)}
    <div class="mt-card">
      <div class="mt-card-head">
        <span class="mt-prov">{p.name}</span>
        {#if p.limits === "none"}
          <span class="mt-badge">Not available</span>
        {:else if p.logged_in === false}
          <span class="mt-badge warn">Not logged in</span>
        {:else if p.id === "claude" && !p.connected}
          <span class="mt-badge">Not connected</span>
        {:else if (p.id === "claude" && claudePlan) || (p.id === "codex" && meters.codex)}
          <span class="mt-badge live"><span class="mt-dot"></span>Live</span>
        {:else}
          <span class="mt-badge">Waiting</span>
        {/if}
      </div>
      {#if p.limits === "none"}
        <div class="mt-note">{p.note}</div>
      {:else if p.logged_in === false}
        <div class="mt-note">Log in to {p.name} first, then its plan limits can show here.</div>
        {#if p.login_cmd}
          <button class="btn-primary mt-cta" onclick={() => login(p)}>Log in to {p.name}</button>
        {:else}
          <div class="mt-note">Run <code>codex login</code> in a terminal.</div>
        {/if}
      {:else if p.id === "claude"}
        {#if !p.connected}
          <div class="mt-note">
            Claude Code reports its limits only to its status line. Connect adds Playdown's meter in front of
            yours in <code>~/.claude/settings.json</code> (a backup is kept; Disconnect puts it back).
          </div>
          <button
            class="btn-primary mt-cta"
            class:busy={meters.providersBusy}
            disabled={meters.providersBusy}
            onclick={() => connect(true)}
          >
            {meters.providersBusy ? "Connecting…" : "Connect Claude Code"}
          </button>
        {:else}
          {#each claudeRows as w (w.name)}{@render windowRow(w)}{/each}
          {#if !claudeRows.length}
            <div class="mt-note">Connected. Limits show after the next Claude Code reply in a Playdown terminal.</div>
          {/if}
          <div class="mt-card-foot">
            {#if claudePlan}<span>reported {age(claudePlan.updated_at, now)} ago</span>{:else}<span></span>{/if}
            <button class="mt-link" disabled={meters.providersBusy} onclick={() => connect(false)}>Disconnect</button>
          </div>
        {/if}
      {:else}
        {#each codexRows as w (w.name)}{@render windowRow(w)}{/each}
        {#if meters.codex}
          <div class="mt-card-foot"><span>from Codex's last session, {age(meters.codex.updated_at, now)} ago</span></div>
        {:else}
          <div class="mt-note">Read from Codex's session files: shows after your next Codex session.</div>
        {/if}
      {/if}
    </div>
  {/each}

  {#if termRows.length}
    <div class="mt-section">Terminals</div>
    {#each termRows as { m, name } (m.id)}
      {@const share = m.context_used != null && m.context_size ? m.context_used / m.context_size : null}
      <div class="mt-item">
        <div class="mt-item-top">
          <span class="mt-item-name" title={name}>{name}</span>
          <span class="mt-chip">{shortModel(m.model)}</span>
        </div>
        <div class="mt-meter thin h-{health(share)}" title="Context window used">
          <span class="mt-meter-fill" style="width: {clamp01(share) * 100}%"></span>
        </div>
        <div class="mt-item-foot">
          <span>context {tokens(m.context_used)} / {tokens(m.context_size)}</span>
          {#if m.cost_usd != null}<span title="Estimate">${m.cost_usd.toFixed(2)}</span>{/if}
        </div>
      </div>
    {/each}
  {/if}

  <div class="mt-section">Sessions <span class="mt-sub">Claude Code, last 6 h</span></div>
  {#if !meters.agentsAt}
    <div class="mt-note">Reading…</div>
  {:else if !folders.length}
    <div class="mt-note">No other Claude Code session for the open folder or local terminals.</div>
  {/if}
  {#each folders as f (f.cwd)}
    <div class="mt-folder" title={f.cwd}>{baseName(f.cwd)}</div>
    {#each f.list as s (s.session_id)}
      {@const idle = s.last_activity != null && now / 1000 - s.last_activity > IDLE_SECS}
      <div class="mt-item" class:idle>
        <div class="mt-item-top">
          <span class="mt-chip" title={s.model ?? ""}>{shortModel(s.model)}</span>
          <span class="mt-age" title="Last activity">{age(s.last_activity, now)}</span>
        </div>
        <div class="mt-kv"><span>Context</span><span class="mt-num">{tokens(s.context_tokens)}</span></div>
        <div class="mt-kv">
          <span>New in / out</span>
          <span class="mt-num">{tokens(s.input + s.cache_write)} / {tokens(s.output)}</span>
        </div>
        <div class="mt-kv"><span>Cache read</span><span class="mt-num">{tokens(s.cache_read)}</span></div>
        {#if s.cost_usd != null}
          <div class="mt-kv"><span>Cost <span class="muted-inline">estimate</span></span><span class="mt-num">${s.cost_usd.toFixed(2)}</span></div>
        {/if}
        {#if s.limit}
          <div class="mt-kv mt-warn-text"><span>{limitName(s.limit.kind)} limit reached</span><span>resets in {until(s.limit.resets_at, now)}</span></div>
        {/if}
      </div>
    {/each}
  {/each}
</div>
