<script lang="ts">
  import type { ClaudeUiSession } from "./session.svelte";
  import { agentLine, agentRunning, wfRunning } from "./workflow";
  import { bgPhase } from "./tools";

  // Above the composer while workflows run: how many, how many agents, and
  // a list of them that jumps to the workflow's card.
  let { session }: { session: ClaudeUiSession } = $props();

  let open = $state(false);

  const runs = $derived(session.chat.wfTools.filter((t) => wfRunning(t.wf)));
  const active = $derived(runs.reduce((n, t) => n + (t.wf?.agents.filter(agentRunning).length ?? 0), 0));

  // Plain background agents (an Agent call, not a workflow) still working.
  const solo = $derived(session.chat.bgAgents.filter((t) => bgPhase(t) === "running"));
  const total = $derived(runs.length + solo.length);

  $effect(() => {
    if (!total) open = false;
  });

  function jump(id: string) {
    open = false;
    document.getElementById(id)?.scrollIntoView({ behavior: "smooth", block: "start" });
  }

  const agentName = (t: { input?: Record<string, any> }) => String(t.input?.description ?? t.input?.subagent_type ?? "Agent");
</script>

{#if total}
  <div class="cu-pill-wrap">
    {#if open}
      <div class="cu-pop" role="dialog" aria-label="Running agents">
        {#each runs as t (t.id)}
          {@const live = t.wf?.agents.filter(agentRunning) ?? []}
          <button class="cu-pop-wf" onclick={() => jump(`wf-${t.id}`)}>
            <span class="cu-pop-name">{t.wf?.name ?? "Workflow"}</span>
            <span class="cu-faint">{live.length} active</span>
          </button>
          {#each live as a (a.agentId ?? a.index)}
            <button class="cu-pop-agent" onclick={() => jump(`wf-${t.id}`)}>
              <svg class="tt-spin cu-wf-ring" viewBox="0 0 16 16" width="10" height="10" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M8 1.5a6.5 6.5 0 1 1-4.6 1.9" /></svg>
              <span class="cu-pop-label">{a.label}</span>
              <span class="cu-pop-line">{agentLine(a)}</span>
            </button>
          {:else}
            <div class="cu-pop-agent cu-faint">Between agents…</div>
          {/each}
        {/each}
        {#each solo as t (t.id)}
          <button class="cu-pop-agent" onclick={() => jump(`cu-tool-${t.id}`)}>
            <svg class="tt-spin cu-wf-ring" viewBox="0 0 16 16" width="10" height="10" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M8 1.5a6.5 6.5 0 1 1-4.6 1.9" /></svg>
            <span class="cu-pop-label">{agentName(t)}</span>
            <span class="cu-pop-line">background agent</span>
          </button>
        {/each}
      </div>
    {/if}
    <button class="cu-agents-pill" onclick={() => (open = !open)} aria-expanded={open}>
      <svg class="tt-spin" viewBox="0 0 16 16" width="10" height="10" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M8 1.5a6.5 6.5 0 1 1-4.6 1.9" /></svg>
      {#if runs.length}{runs.length === 1 ? "1 workflow running" : `${runs.length} workflows running`} · {active + solo.length} agent{active + solo.length === 1 ? "" : "s"} active{:else}{solo.length} background agent{solo.length === 1 ? "" : "s"} running{/if}
      <span class="cu-chev" class:open>›</span>
    </button>
  </div>
{/if}
