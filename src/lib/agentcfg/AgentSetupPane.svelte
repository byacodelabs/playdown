<script lang="ts">
  import { untrack } from "svelte";
  import { agentcfg } from "./store.svelte";
  import type { Extra, Kind } from "./types";
  import Matrix from "./Matrix.svelte";
  import { groups } from "../stores/groups.svelte";
  import { ui } from "../stores/ui.svelte";
  import { reveal, REVEAL_LABEL } from "../reveal";
  import "./agentcfg.css";

  const KINDS: { id: Kind; label: string; empty: string }[] = [
    { id: "skills", label: "Skills", empty: "No skills in the folders these agents read." },
    {
      id: "rules",
      label: "Rules",
      empty: 'No rules found. A rule is a "## " section in an agent\'s instruction file.',
    },
    { id: "subagents", label: "Subagents", empty: "No subagents in the folders these agents read." },
  ];

  // Read the files when the tab opens, and again when the open folder
  // changes. Nothing else triggers a scan except Refresh and the scope switch.
  $effect(() => {
    void agentcfg.projectRoot;
    untrack(() => void agentcfg.load());
  });

  const scan = $derived(agentcfg.scan);
  const kind = $derived(KINDS.find((k) => k.id === agentcfg.kind) ?? KINDS[0]);
  const notes = $derived(scan ? scan.notes.filter((n) => n.kind === agentcfg.kind) : []);
  const extras = $derived(scan ? scan.extras.filter((e) => e.kind === agentcfg.kind) : []);
  const absent = $derived(scan ? scan.agents.filter((a) => !a.present).length : 0);
  const rootName = $derived(agentcfg.projectRoot?.split("/").filter(Boolean).pop() ?? "");

  async function openExtra(e: Extra) {
    try {
      await groups.openFile(e.path);
    } catch (err) {
      ui.flash(`Couldn't open it: ${err}`);
    }
  }
</script>

<div class="ac">
  <header class="ac-head">
    <h2>Agent setup <span class="ac-beta">beta</span></h2>
    <div class="seg" role="group" aria-label="Scope">
      <button
        class:on={agentcfg.scope === "global"}
        aria-pressed={agentcfg.scope === "global"}
        title="Your own files, used in every project"
        onclick={() => agentcfg.setScope("global")}>Global</button>
      <button
        class:on={agentcfg.scope === "project"}
        aria-pressed={agentcfg.scope === "project"}
        disabled={!agentcfg.projectRoot}
        title={agentcfg.projectRoot
          ? `The files inside ${agentcfg.projectRoot}`
          : "Open a folder on this computer to see its own files"}
        onclick={() => agentcfg.setScope("project")}>Project{rootName ? `: ${rootName}` : ""}</button>
    </div>
    <button class="btn-secondary" disabled={agentcfg.loading} onclick={() => agentcfg.load()}>
      {agentcfg.loading ? "Reading…" : "Refresh"}
    </button>
  </header>

  {#if scan?.sandbox}
    <p class="ac-band">Sandbox home: {scan.sandbox}</p>
  {/if}

  {#if agentcfg.error}
    <p class="ac-band bad">Couldn't read the agent files: {agentcfg.error}</p>
  {:else if !scan}
    <p class="muted">Reading…</p>
  {:else if !scan.supported}
    <p class="muted">Not available on Windows yet.</p>
  {:else}
    <div class="ac-bar">
      <div class="ac-kinds" role="tablist" aria-label="What to show">
        {#each KINDS as k (k.id)}
          <button
            role="tab"
            class:on={agentcfg.kind === k.id}
            aria-selected={agentcfg.kind === k.id}
            onclick={() => (agentcfg.kind = k.id)}
          >{k.label} <span class="ac-count">{scan[k.id].length}</span></button>
        {/each}
      </div>
      {#if absent > 0}
        <label class="ac-all" title="Agents whose config folder and command were not found here">
          <input type="checkbox" bind:checked={agentcfg.showAll} />
          Show all agents
        </label>
      {/if}
    </div>

    {#if notes.length}
      <ul class="ac-notes">
        {#each notes as n (n.text)}
          <li>{n.text}</li>
        {/each}
      </ul>
    {/if}

    <Matrix rows={scan[agentcfg.kind]} agents={scan.agents} kind={agentcfg.kind} home={scan.home} empty={kind.empty} />

    {#if extras.length}
      <div class="ac-extras">
        <h3>Also read by the agents</h3>
        <ul>
          {#each extras as e (e.path + e.text)}
            <li>
              <span>{e.text}</span>
              {#if e.path.endsWith(".md")}
                <button class="link-btn" onclick={() => openExtra(e)}>Open</button>
              {/if}
              <button class="link-btn" onclick={() => reveal(e.path)}>{REVEAL_LABEL}</button>
            </li>
          {/each}
        </ul>
      </div>
    {/if}

    <p class="ac-foot">
      ● reads it &nbsp; ○ does not &nbsp; ≠ reads a copy with different content &nbsp; ? not known.
      This version only shows what each agent reads. It reads the files when the tab opens and on
      Refresh; nothing runs in the background.
    </p>
  {/if}
</div>
