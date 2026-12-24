<script lang="ts">
  import { untrack } from "svelte";
  import { terminal } from "../stores/terminal.svelte";
  import { settings } from "../stores/settings.svelte";
  import { ui } from "../stores/ui.svelte";
  import {
    meters,
    type AgentSession,
    type TermMeter,
    type Health,
    type ProcRow,
    type Account,
    type QuotaRow,
    type QuotaWin,
    meterOptions,
  } from "../stores/meters.svelte";
  import { pct, gib, tokens, age, until, elapsed, health, bytes, cpuShare } from "../meters/format";
  import { canLogin, folderTag, homeShort, loginCommand } from "../meters/accounts";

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
  /** One limit window, whoever reported it. */
  interface WindowRow {
    name: string;
    /** Share left, 0..1 (null: a share of another window; see used). */
    left: number | null;
    used: number | null;
    resetsAt: number | null;
    /** Share of the window's time still to run (the marker). */
    timeLeft: number | null;
    outlook: { text: string; warn: boolean } | null;
    spend: string | null;
  }

  const OUTLOOK = {
    ahead: { text: "may run out", warn: true },
    behind: { text: "on track", warn: false },
    on_pace: { text: "on track", warn: false },
  } as Record<string, { text: string; warn: boolean }>;

  /** Claude Code's status line: the freshest report of any terminal. */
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
    const row = (name: string, w: { used_percentage: number; resets_at: number | null }, minutes: number): WindowRow => {
      const used = w.used_percentage / 100;
      const gone = elapsed(w.resets_at, minutes, now);
      // Too early in the window to judge the pace.
      const outlook = gone == null || gone < 0.1 ? null : used / gone > 1 ? OUTLOOK.ahead : OUTLOOK.behind;
      return { name, left: 1 - clamp01(used), used, resetsAt: w.resets_at, timeLeft: gone == null ? null : 1 - clamp01(gone), outlook, spend: null };
    };
    const rows: WindowRow[] = [];
    if (p.five_hour) rows.push(row("5-hour", p.five_hour, 300));
    if (p.seven_day) rows.push(row("Weekly", p.seven_day, 10080));
    return rows;
  });

  const cap = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);
  function quotaWindow(w: QuotaWin): WindowRow {
    const name = w.kind === "weekly" && /^week(ly)?$/i.test(w.label) ? "Weekly" : cap(w.label || w.id.replace(/_/g, " "));
    return {
      name,
      left: w.left,
      used: w.used,
      resetsAt: w.resets_at,
      timeLeft: w.time_left,
      outlook: (w.pace && OUTLOOK[w.pace]) || null,
      spend: w.spend,
    };
  }

  /** What a card shows: quota-axi's windows when it has them, else (Claude
   *  Code) the status line's. */
  function windowsOf(a: Account): { rows: WindowRow[]; from: "quota" | "line" | null } {
    const q = a.row?.windows.map(quotaWindow) ?? [];
    if (q.length) return { rows: q, from: "quota" };
    // The status line runs in ~/.claude only: it speaks for the default account.
    if (a.id === "claude" && !a.folder && claudeRows.length) return { rows: claudeRows, from: "line" };
    return { rows: [], from: null };
  }

  const humane = (s: string) => s.replace(/_/g, " ");

  /** The card's badge, and a line saying what to do when it is not live. */
  function stateOf(a: Account, from: "quota" | "line" | null): { badge: string; tone: "live" | "warn" | ""; note: string | null; login: boolean; keychain: boolean } {
    const r = a.row;
    // Claude Code's status line answered: that is live, whatever quota-axi
    // said (it may lack Keychain access, which the line does not need).
    if (from === "line") return { badge: "Live", tone: "live", note: null, login: false, keychain: false };
    if (!a.viaQuota) {
      return { badge: "Waiting", tone: "", note: "Limits show after the next Claude Code reply in a Playdown terminal.", login: false, keychain: false };
    }
    if (!meters.quota?.installed) {
      return { badge: "Setup", tone: "warn", note: "Install quota-axi in Settings to read this account's limits.", login: false, keychain: false };
    }
    if (!r) {
      return { badge: meters.quotaBusy ? "Reading" : "Waiting", tone: "", note: meters.quotaErr, login: false, keychain: false };
    }
    if (r.status === "fresh") return { badge: "Live", tone: "live", note: null, login: false, keychain: false };
    if (r.status === "stale") return { badge: "Stale", tone: "warn", note: "Last reading kept: the provider did not answer this time.", login: false, keychain: false };
    if (r.reason === "keychain_access_required") {
      return {
        badge: "Keychain",
        tone: "warn",
        note: a.folder
          ? "The login is in the macOS Keychain: allow access once in Settings."
          : "The login is in the macOS Keychain: allow access once in Settings, or connect Claude Code's status line there.",
        login: false,
        keychain: true,
      };
    }
    if (r.status === "rate_limited") return { badge: "Busy", tone: "warn", note: "The provider asked to slow down; the next reading will retry.", login: false, keychain: false };
    const expired = r.auth === "expired_refreshable" || r.auth === "unusable" || r.status === "auth_required";
    return {
      badge: expired ? "Log in" : "Unavailable",
      tone: "warn",
      note: r.error ? cap(humane(r.error)) + "." : expired ? `Log in to ${a.name} again.` : null,
      login: expired && canLogin(a.id),
      keychain: false,
    };
  }

  function login(a: Account) {
    const cmd = loginCommand(a.id, a.folder);
    if (!cmd) return;
    if (!settings.terminalOpen) void settings.setTerminalOpen(true);
    terminal.create(cmd, true);
    ui.flash(`Log in to ${a.name} in the new terminal, then press Refresh in Meters.`, "ok", 4000);
  }

  /** Accounts are connected in Settings, so there is one place to manage them. */
  const manage = () => (ui.settingsTab = "terminal");
  function who(a: Account): string {
    const r: QuotaRow | null = a.row;
    // `claude auth status` reads ~/.claude: the default account's.
    const claude = a.id === "claude" && !a.folder ? meters.providers?.find((p) => p.id === "claude") : null;
    const account = r?.account ?? claude?.account;
    const plan = r?.plan ?? claude?.plan;
    return [account, plan && planName(plan)].filter(Boolean).join(" · ");
  }
  const refresh = () => {
    void meters.loadProviders();
    void meters.readQuota();
  };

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
  const busy = $derived(meters.providersBusy || meters.quotaBusy);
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
  {@const left = w.left}
  {@const h = health(left == null ? w.used : 1 - left)}
  <div class="mt-win">
    <div class="mt-win-top">
      <span class="mt-win-name">{w.name}</span>
      {#if left != null}
        <span class="mt-num">{pct(left)} <span class="mt-unit">left</span></span>
      {:else}
        <span class="mt-num">{pct(w.used)} <span class="mt-unit">used</span></span>
      {/if}
    </div>
    <div
      class="mt-meter h-{h}"
      title="{left != null ? `${pct(left)} left` : `${pct(w.used)} used`}{w.timeLeft != null ? `, ${pct(w.timeLeft)} of the window left (marker)` : ''}"
    >
      <span class="mt-meter-fill" style="width: {(left ?? clamp01(w.used)) * 100}%"></span>
      {#if w.timeLeft != null && left != null}<span class="mt-pace" style="left: {w.timeLeft * 100}%"></span>{/if}
    </div>
    <div class="mt-win-foot">
      <span>{w.resetsAt ? `resets in ${until(w.resetsAt, now)}` : (w.spend ?? "reset time n/a")}</span>
      {#if w.outlook}
        <span
          class:mt-warn-text={w.outlook.warn}
          title={w.outlook.warn ? "At the pace so far, this runs out before it resets" : "At the pace so far, this lasts until it resets"}
          >{w.outlook.text}</span
        >
      {:else if w.resetsAt && w.spend}
        <span>{w.spend}</span>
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

  {#if meterOptions.accounts}
  <div class="mt-section mt-section-row">
    <span>Accounts</span>
    <span class="mt-links">
      <button class="mt-link" onclick={refresh} disabled={busy}>{busy ? "Reading…" : "Refresh"}</button>
      <button class="mt-link" onclick={manage}>Manage</button>
    </span>
  </div>
  {#if !meters.providers && !settings.meterProviders.length}
    <div class="mt-note">Checking your agents…</div>
  {:else if !meters.accounts.length}
    <div class="mt-note">No account connected. Connect your agents in Settings to see their plan limits here.</div>
    <button class="btn-primary mt-cta" onclick={manage}>Connect in Settings</button>
  {/if}
  {/if}
  <!-- One card per connected account: its plan limits, then (Claude Code)
       the terminals that report to it. -->
  {#each meters.accounts as a (a.key)}
    {@const win = windowsOf(a)}
    {@const st = stateOf(a, win.from)}
    {@const label = who(a)}
    <div class="mt-card">
      <div class="mt-card-head">
        <span class="mt-prov">
          {a.name}{#if a.folder}<span class="mt-tag" title={homeShort(a.folder)}>{folderTag(a.folder)}</span>{/if}
        </span>
        <span class="mt-badge {st.tone}">{#if st.tone === "live"}<span class="mt-dot"></span>{/if}{st.badge}</span>
      </div>
      {#if label}<div class="mt-acct" title={label}>{label}</div>{/if}
      {#each win.rows as w (w.name)}{@render windowRow(w)}{/each}
      {#if st.note}<div class="mt-note">{st.note}</div>{/if}
      {#if st.login}
        <button class="btn-primary mt-cta" onclick={() => login(a)}>Log in to {a.name}</button>
      {:else if st.keychain}
        <button class="btn-primary mt-cta" onclick={manage}>Open Settings</button>
      {/if}
      {#if win.from === "quota" && a.row?.refreshed_at}
        <div class="mt-card-foot">
          <span>updated {age(a.row.refreshed_at, now)} ago</span>
          {#if a.row.credits}<span>{a.row.credits}</span>{/if}
        </div>
      {:else if win.from === "line" && claudePlan}
        <div class="mt-card-foot"><span>from the status line, {age(claudePlan.updated_at, now)} ago</span></div>
      {:else if a.row?.credits}
        <div class="mt-card-foot"><span>{a.row.credits}</span></div>
      {/if}
      {#if a.id === "claude" && !a.folder && termRows.length}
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
