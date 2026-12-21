<script lang="ts">
  // Model picker: the models the CLI reports (name, blurb, price), an effort
  // slider and the Ultracode switch. Opens above the composer's model pill.
  import type { ClaudeUiSession } from "./session.svelte";
  import { EFFORT_LEVELS, modelChoices, type ModelChoice } from "./tools";

  let { session, onclose }: { session: ClaudeUiSession; onclose: () => void } = $props();
  const chat = $derived(session.chat);

  const choices = $derived(modelChoices(chat.models));
  const hasUltracode = $derived(
    chat.commands.some((c) => c.name === "effort" && c.argumentHint?.includes("ultracode")),
  );
  const locked = $derived(chat.busy);
  const level = $derived(EFFORT_LEVELS.findIndex((l) => l.v === chat.effort));

  function active(m: ModelChoice): boolean {
    const want = session.wantModel ?? "default";
    return want === m.value || (!!m.resolved && want === m.resolved);
  }
  function pick(m: ModelChoice) {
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
  const effortLabel = $derived(level >= 0 ? EFFORT_LEVELS[level].label : "Model default");
</script>

<svelte:window onkeydown={onKey} />
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="cu-mm-scrim" onmousedown={onclose}></div>
<div class="cu-mm" role="dialog" aria-label="Model and effort">
  <div class="cu-mm-head">Model</div>
  <div class="cu-mm-list">
    {#each choices.filter((m) => !m.earlier) as m (m.value)}
      <button class="cu-mm-item" class:on={active(m)} onclick={() => pick(m)}>
        <span class="cu-mm-title">{m.title}</span>
        <span class="cu-mm-sub">{m.sub}</span>
        {#if active(m)}<span class="cu-mm-check" aria-hidden="true">✓</span>{/if}
      </button>
    {/each}
    <div class="cu-mm-group">Earlier versions</div>
    {#each choices.filter((m) => m.earlier) as m (m.value)}
      <button class="cu-mm-item" class:on={active(m)} onclick={() => pick(m)}>
        <span class="cu-mm-title">{m.title}</span>
        <span class="cu-mm-sub">{m.sub}</span>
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
      <div class="cu-slider-fill" style="width: {level < 0 ? 0 : (level / (EFFORT_LEVELS.length - 1)) * 100}%"></div>
      {#each EFFORT_LEVELS as l, i (l.v)}
        <button
          class="cu-stop"
          class:sel={i === level}
          class:passed={i < level}
          style="left: {(i / (EFFORT_LEVELS.length - 1)) * 100}%"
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
