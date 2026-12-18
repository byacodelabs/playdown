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
    type ProcRow,
  } from "../stores/meters.svelte";
  import { pct, gib, tokens, age, until, elapsed, health, bytes, cpuShare } from "../meters/format";

  // Readings run only while this view is shown.
  $effect(() => untrack(() => meters.acquireSys()));
  $effect(() => untrack(() => meters.acquireAgents()));
  // Agents' login state: asked once when the view opens (it runs their CLIs).
  $effect(() => {
    if (!meters.providers) untrack(() => void meters.loadProviders());
  });

  // Top processes: read only while unfolded (and while this view is shown).
  $effect(() => {
    if (!settings.procsOpen) return;
    return untrack(() => meters.acquireProcs());
  });

  // ---- top processes: a kill takes two clicks ---------------------------
  const procKey = (r: ProcRow) => `${r.pid}:${r.started}`;
  /** The row whose kill button was clicked once; disarms after 3 s. */
  let armed = $state<string | null>(null);
  let armTimer: ReturnType<typeof setTimeout> | undefined;
  /** When SIGTERM went to a process: still listed later = offer a force quit. */
  let termAt = $state<Record<string, number>>({});
  const TERM_GRACE_MS = 2500;
  const forceable = (r: ProcRow) => {
    const t = termAt[procKey(r)];
    return t != null && Date.now() - t > TERM_GRACE_MS;
  };

  function killClick(r: ProcRow) {
    const k = procKey(r);
    clearTimeout(armTimer);
    if (armed !== k) {
      armed = k;
      armTimer = setTimeout(() => (armed = null), 3000);
      return;
    }
    armed = null;
    const force = forceable(r);
    meters.kill(r, force).then(
      () => {
        if (!force) termAt = { ...termAt, [k]: Date.now() };
        ui.flash(force ? `Force quit ${r.name}.` : `Asked ${r.name} to quit.`, "ok", 2500);
      },
      (e) => ui.flash(String(e)),
    );
  }

  function procsBy(by: "cpu" | "mem") {
    if (settings.procsBy === by) return;
    void settings.setProcs({ by }).then(() => meters.readProcs());
  }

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

  function login(p: Provider) {
    if (!p.login_cmd) return;
    if (!settings.terminalOpen) void settings.setTerminalOpen(true);
    terminal.create(p.login_cmd, true);
    ui.flash(`Log in in the new terminal, then press Refresh in Meters.`, "ok", 4000);
  }

  /** Accounts are connected in Settings, so there is one place to manage them. */
  const manage = () => (ui.settingsTab = "terminal");
  const who = (p: Provider) => [p.account, p.plan && planName(p.plan)].filter(Boolean).join(" · ");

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
  const planName = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);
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

<!-- Shown as what is left, the number that decides whether to keep going.
     The marker is the time left in the window: a bar shorter than its
     marker is being used up faster than the window runs out. -->
{#snippet windowRow(w: WindowRow)}
  {@const h = health(w.used)}
  {@const left = 1 - clamp01(w.used)}
  {@const gone = elapsed(w.resetsAt, w.windowMinutes, now)}
  {@const timeLeft = gone == null ? null : 1 - clamp01(gone)}
  {@const o = outlook(w)}
  <div class="mt-win">
    <div class="mt-win-top">
      <span class="mt-win-name">{w.name}</span>
      <span class="mt-num">{pct(left)} <span class="mt-unit">left</span></span>
    </div>
    <div
      class="mt-meter h-{h}"
      title="{pct(left)} left ({pct(w.used)} used){timeLeft != null ? `, ${pct(timeLeft)} of the window left (marker)` : ''}"
    >
      <span class="mt-meter-fill" style="width: {left * 100}%"></span>
      {#if timeLeft != null}<span class="mt-pace" style="left: {timeLeft * 100}%"></span>{/if}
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

  <div class="mt-procs-head">
    <button
      class="mt-fold"
      aria-expanded={settings.procsOpen}
      onclick={() => void settings.setProcs({ open: !settings.procsOpen })}
    >
      <svg class="mt-chev" class:open={settings.procsOpen} viewBox="0 0 16 16" width="10" height="10" aria-hidden="true">
        <path d="M6 4l4 4-4 4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
      Top processes
    </button>
    {#if settings.procsOpen}
      <div class="seg mt-seg">
        <button class:on={settings.procsBy === "cpu"} onclick={() => procsBy("cpu")}>CPU</button>
        <button class:on={settings.procsBy === "mem"} onclick={() => procsBy("mem")}>RAM</button>
      </div>
    {/if}
  </div>
  {#if settings.procsOpen}
    <div class="mt-procs">
      {#if !meters.procsSupported}
        <div class="mt-note">macOS only for now.</div>
      {:else if !meters.procs}
        <div class="mt-note">Reading…</div>
      {:else}
        {#each meters.procs as r (procKey(r))}
          {@const k = procKey(r)}
          {@const force = forceable(r)}
          <div class="mt-proc" class:armed={armed === k}>
            <div class="mt-proc-who" title="{r.name} · pid {r.pid}{r.app ? ` · ${r.app}` : ''}">
              <span class="mt-proc-name">{r.name}</span>
              {#if r.app && !r.name.startsWith(r.app)}<span class="mt-proc-app">{r.app}</span>{/if}
            </div>
            <div class="mt-proc-nums">
              {#if settings.procsBy === "cpu"}
                <span class="mt-proc-lead">{cpuShare(r.cpu)}</span><span>{bytes(r.mem)}</span>
              {:else}
                <span class="mt-proc-lead">{bytes(r.mem)}</span><span>{cpuShare(r.cpu)} CPU</span>
              {/if}
            </div>
            {#if r.own}
              <span class="mt-kill-gap" title="Playdown itself"></span>
            {:else}
              <button
                class="mt-kill"
                class:armed={armed === k}
                class:force
                title={armed === k
                  ? `Click again to ${force ? "force quit" : "end"} ${r.name}`
                  : `${force ? "Force quit" : "End"} ${r.name} (asks once more)`}
                onclick={() => killClick(r)}
              >
                {armed === k ? (force ? "Force?" : "Kill?") : force ? "Force" : "✕"}
              </button>
            {/if}
          </div>
        {/each}
      {/if}
    </div>
    <div class="mt-note">Only your own processes. ✕ asks once more before it ends one.</div>
  {/if}

  <div class="mt-section mt-section-row">
    <span>Accounts</span>
    <span class="mt-links">
      <button class="mt-link" onclick={() => void meters.loadProviders()} disabled={meters.providersBusy}>
        {meters.providersBusy ? "Checking…" : "Refresh"}
      </button>
      <button class="mt-link" onclick={manage}>Manage</button>
    </span>
  </div>
  {#if !meters.providers}
    <div class="mt-note">Checking your agents…</div>
  {:else if !meters.accounts.length}
    <div class="mt-note">
      No account connected. Connect Claude Code or Codex in Settings to see its plan limits and terminals here.
    </div>
    <button class="btn-primary mt-cta" onclick={manage}>Connect in Settings</button>
  {/if}
  <!-- One card per connected account: its plan limits, then the terminals
       that report to it. -->
  {#each meters.accounts as p (p.id)}
    {@const rows = p.id === "claude" ? claudeRows : codexRows}
    {@const live = p.id === "claude" ? claudePlan != null : meters.codex != null}
    {@const label = who(p)}
    <div class="mt-card">
      <div class="mt-card-head">
        <span class="mt-prov">{p.name}</span>
        {#if p.logged_in === false}
          <span class="mt-badge warn">Not logged in</span>
        {:else if live}
          <span class="mt-badge live"><span class="mt-dot"></span>Live</span>
        {:else}
          <span class="mt-badge">Waiting</span>
        {/if}
      </div>
      {#if label}<div class="mt-acct" title={label}>{label}</div>{/if}
      {#if p.logged_in === false}
        <div class="mt-note">Log in to {p.name} again, then its plan limits show here.</div>
        {#if p.login_cmd}
          <button class="btn-primary mt-cta" onclick={() => login(p)}>Log in to {p.name}</button>
        {/if}
      {:else}
        {#each rows as w (w.name)}{@render windowRow(w)}{/each}
        {#if !rows.length}
          <div class="mt-note">
            {p.id === "claude"
              ? "Limits show after the next Claude Code reply in a Playdown terminal."
              : "Read from Codex's session files: shows after your next Codex session."}
          </div>
        {/if}
      {/if}
      {#if p.id === "claude" && claudePlan}
        <div class="mt-card-foot"><span>reported {age(claudePlan.updated_at, now)} ago</span></div>
      {:else if p.id === "codex" && meters.codex}
        <div class="mt-card-foot"><span>from Codex's last session, {age(meters.codex.updated_at, now)} ago</span></div>
      {/if}
      {#if p.id === "claude" && termRows.length}
        <div class="mt-card-sub">Terminals</div>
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
    </div>
  {/each}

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
