<script lang="ts">
  import type { ClaudeUiSession } from "./session.svelte";
  import { agentLine, agentRunning, wfRunning } from "./workflow";

  // Above the composer while workflows run: how many, how many agents, and
  // a list of them that jumps to the workflow's card.
  let { session }: { session: ClaudeUiSession } = $props();

  let open = $state(false);

  const runs = $derived(session.chat.wfTools.filter((t) => wfRunning(t.wf)));
  const active = $derived(runs.reduce((n, t) => n + (t.wf?.agents.filter(agentRunning).length ?? 0), 0));

  $effect(() => {
    if (!runs.length) open = false;
  });

  function jump(toolId: string) {
    open = false;
    document.getElementById(`wf-${toolId}`)?.scrollIntoView({ behavior: "smooth", block: "start" });
  }
</script>

{#if runs.length}
  <div class="cu-pill-wrap">
    {#if open}
      <div class="cu-pop" role="dialog" aria-label="Running agents">
        {#each runs as t (t.id)}
          {@const live = t.wf?.agents.filter(agentRunning) ?? []}
          <button class="cu-pop-wf" onclick={() => jump(t.id)}>
            <span class="cu-pop-name">{t.wf?.name ?? "Workflow"}</span>
            <span class="cu-faint">{live.length} active</span>
          </button>
          {#each live as a (a.agentId ?? a.index)}
            <button class="cu-pop-agent" onclick={() => jump(t.id)}>
              <svg class="tt-spin cu-wf-ring" viewBox="0 0 16 16" width="10" height="10" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M8 1.5a6.5 6.5 0 1 1-4.6 1.9" /></svg>
              <span class="cu-pop-label">{a.label}</span>
              <span class="cu-pop-line">{agentLine(a)}</span>
            </button>
          {:else}
            <div class="cu-pop-agent cu-faint">Between agents…</div>
          {/each}
        {/each}
      </div>
    {/if}
    <button class="cu-agents-pill" onclick={() => (open = !open)} aria-expanded={open}>
      <svg class="tt-spin" viewBox="0 0 16 16" width="10" height="10" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M8 1.5a6.5 6.5 0 1 1-4.6 1.9" /></svg>
      {runs.length === 1 ? "1 workflow running" : `${runs.length} workflows running`} · {active} agent{active === 1 ? "" : "s"} active
      <span class="cu-chev" class:open>›</span>
    </button>
  </div>
{/if}
