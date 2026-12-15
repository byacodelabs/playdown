<script lang="ts">
  import { untrack } from "svelte";
  import type { Side } from "../types";
  import { settings } from "../stores/settings.svelte";
  import { meters } from "../stores/meters.svelte";
  import { pct, gib, level } from "../meters/format";

  let { side }: { side: Side } = $props();

  // Readings run only while this panel is mounted.
  $effect(() => untrack(() => meters.acquireSys()));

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
  </div>
</aside>
