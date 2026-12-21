<script lang="ts">
  // Model picker: the models the CLI reports (name, blurb, price), an effort
  // slider and the Ultracode switch. Opens above the composer's model pill.
  import type { ClaudeUiSession } from "./session.svelte";
  import type { ModelInfo } from "./model.svelte";

  let { session, onclose }: { session: ClaudeUiSession; onclose: () => void } = $props();
  const chat = $derived(session.chat);

  // Shown until the CLI's own list arrives (same wording the CLI uses).
  const FALLBACK: ModelInfo[] = [
    { value: "default", displayName: "Default (recommended)", description: "Use the default model" },
    { value: "opus", displayName: "Opus", description: "Opus 5.5 · For complex work and everyday tasks" },
    { value: "fable", displayName: "Fable", description: "Fable 5.2 · For your toughest challenges" },
    { value: "sonnet", displayName: "Sonnet", description: "Sonnet 5.5 · Most efficient for simpler tasks" },
    { value: "haiku", displayName: "Haiku", description: "Haiku 5.5 · Fastest for quick answers" },
  ];
  // Pinned versions the CLI accepts by full name but its own list omits.
  const EARLIER: ModelInfo[] = [
    { value: "claude-opus-4-8", displayName: "Opus 4.8", description: "Opus 4.8 · Earlier version" },
    { value: "claude-sonnet-4-6", displayName: "Sonnet 4.6", description: "Sonnet 4.6 · Earlier version" },
    { value: "claude-haiku-4-5", displayName: "Haiku 4.5", description: "Haiku 4.5 · Earlier version" },
  ];
  const LEVELS = [
    { v: "low", label: "Low" },
    { v: "medium", label: "Medium" },
    { v: "high", label: "High" },
    { v: "xhigh", label: "Extra high" },
    { v: "max", label: "Max" },
  ];

  const main = $derived(chat.models.length ? chat.models : FALLBACK);
  const hasUltracode = $derived(
    chat.commands.some((c) => c.name === "effort" && c.argumentHint?.includes("ultracode")),
  );
  const locked = $derived(chat.busy);
  const level = $derived(LEVELS.findIndex((l) => l.v === chat.effort));

  /** "Opus 5.5 · blurb · price" → title "Opus 5.5", sub "blurb · price". */
  function parts(m: ModelInfo): { title: string; sub: string } {
    if (m.value === "default") return { title: m.displayName, sub: m.description };
    const [first, ...rest] = m.description.split(" · ");
    return rest.length ? { title: first, sub: rest.join(" · ") } : { title: m.displayName, sub: m.description };
  }
  function active(m: ModelInfo): boolean {
    const want = session.wantModel ?? "default";
    return want === m.value || (!!m.resolvedModel && want === m.resolvedModel);
  }
  function pick(m: ModelInfo) {
    void session.setModel(m.value === "default" ? null : m.value);
    onclose();
  }
  function setLevel(v: string) {
    if (!locked) void session.setEffort(v);
  }
  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onclose();
    }
  }
  const effortLabel = $derived(level >= 0 ? LEVELS[level].label : "Model default");
</script>

<svelte:window onkeydown={onKey} />
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="cu-mm-scrim" onmousedown={onclose}></div>
<div class="cu-mm" role="dialog" aria-label="Model and effort">
  <div class="cu-mm-head">Model</div>
  <div class="cu-mm-list">
    {#each main as m (m.value)}
      {@const p = parts(m)}
      <button class="cu-mm-item" class:on={active(m)} onclick={() => pick(m)}>
        <span class="cu-mm-title">{p.title}</span>
        <span class="cu-mm-sub">{p.sub}</span>
        {#if active(m)}<span class="cu-mm-check" aria-hidden="true">✓</span>{/if}
      </button>
    {/each}
    <div class="cu-mm-group">Earlier versions</div>
    {#each EARLIER as m (m.value)}
      <button class="cu-mm-item" class:on={active(m)} onclick={() => pick(m)}>
        <span class="cu-mm-title">{m.displayName}</span>
        <span class="cu-mm-sub">Pinned version</span>
        {#if active(m)}<span class="cu-mm-check" aria-hidden="true">✓</span>{/if}
      </button>
    {/each}
  </div>

  <div class="cu-mm-sec" class:off={locked}>
    <div class="cu-mm-row">
      <span class="cu-mm-lab">Effort <span class="cu-mm-val">{effortLabel}</span></span>
      {#if chat.effort && !locked}
        <button class="cu-mm-reset" onclick={() => void session.setEffort(null)}>Auto</button>
      {/if}
    </div>
    <div class="cu-slider" role="radiogroup" aria-label="Effort level">
      <div class="cu-slider-track"></div>
      <div class="cu-slider-fill" style="width: {level < 0 ? 0 : (level / (LEVELS.length - 1)) * 100}%"></div>
      {#each LEVELS as l, i (l.v)}
        <button
          class="cu-stop"
          class:sel={i === level}
          class:passed={i < level}
          style="left: {(i / (LEVELS.length - 1)) * 100}%"
          role="radio"
          aria-checked={i === level}
          aria-label={l.label}
          title={l.label}
          disabled={locked}
          onclick={() => setLevel(l.v)}
        ></button>
      {/each}
    </div>
    {#if locked}<div class="cu-mm-note">Available when Claude is not working.</div>{/if}
  </div>

  {#if hasUltracode}
    <div class="cu-mm-sec">
      <div class="cu-mm-row">
        <span class="cu-mm-lab">Ultracode <span class="cu-mm-val">dynamic workflows on every task</span></span>
        <button
          class="cu-switch"
          class:on={chat.ultracode}
          role="switch"
          aria-checked={chat.ultracode}
          aria-label="Ultracode"
          disabled={locked}
          onclick={() => void session.setUltracode(!chat.ultracode)}
        ><span></span></button>
      </div>
    </div>
  {/if}
</div>
