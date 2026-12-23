<script lang="ts">
  import { onMount } from "svelte";
  import { confirm } from "@tauri-apps/plugin-dialog";
  import { pairing, type PairedDevice } from "../stores/pairing.svelte";
  import { ui } from "../stores/ui.svelte";

  onMount(() => {
    let release: (() => void) | undefined;
    let gone = false;
    void pairing.use().then((r) => (gone ? r() : (release = r)));
    return () => {
      gone = true;
      release?.();
    };
  });

  function seen(d: PairedDevice): string {
    if (d.online) return "online now";
    const s = Math.max(0, Math.floor(Date.now() / 1000 - d.last_seen));
    if (s < 90) return "just now";
    if (s < 3600) return `${Math.floor(s / 60)} min ago`;
    if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
    return `${Math.floor(s / 86400)} d ago`;
  }

  function rename(d: PairedDevice) {
    ui.showPrompt({
      title: "Rename device",
      value: d.name,
      placeholder: "e.g. Work tablet",
      confirmLabel: "Rename",
      onSubmit: (name) => {
        ui.closePrompt();
        if (name.trim()) void pairing.rename(d.id, name.trim());
      },
    });
  }

  async function revoke(d: PairedDevice) {
    const ok = await confirm(`Revoke “${d.name}”? It is disconnected now and has to be paired again to come back.`, {
      title: "Revoke device",
      kind: "warning",
    });
    if (ok) await pairing.revoke(d.id).catch((e) => ui.flash(String(e), "error", 4000));
  }
</script>

{#if pairing.devices.length === 0}
  <p class="muted small">No phone or tablet is paired yet.</p>
{:else}
  {#each pairing.devices as d (d.id)}
    <div class="setting-row client-row">
      <span class="dev-who">
        <b>{d.name}</b>
        <span class="muted-inline">
          {[d.platform, d.access === "view" ? "view only" : "full access", d.via === "tailscale" ? "Tailscale" : "Wi-Fi", seen(d)]
            .filter(Boolean)
            .join(" · ")}
        </span>
      </span>
      <span class="dev-actions">
        <button class="btn-secondary" onclick={() => rename(d)}>Rename</button>
        <button class="btn-secondary" onclick={() => revoke(d)}>Revoke</button>
      </span>
    </div>
  {/each}
{/if}

<style>
  .dev-who {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .dev-actions {
    display: inline-flex;
    gap: 6px;
    flex: none;
    margin-left: 12px;
  }
</style>
