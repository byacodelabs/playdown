<script lang="ts">
  // The devices the companion lets in without a new link, browsers and apps
  // in one list, with what a person can do about each.
  import { onMount } from "svelte";
  import { confirm } from "@tauri-apps/plugin-dialog";
  import { pairing, type Access, type PairedDevice } from "../stores/pairing.svelte";
  import { ui } from "../stores/ui.svelte";

  /** The companion can set what a device may do (it knows apps). */
  let { canSetAccess }: { canSetAccess: boolean } = $props();

  // "online now" and "5 min ago" are told by the companion's list, which
  // arrives when something changes. The age is counted here in between.
  let now = $state(Date.now());
  onMount(() => {
    const tick = setInterval(() => (now = Date.now()), 30_000);
    return () => clearInterval(tick);
  });

  const failed = (e: unknown) => ui.flash(String(e), "error", 4000);

  function seen(d: PairedDevice): string {
    if (d.online) return "online now";
    if (!d.seen) return "never connected";
    const s = Math.max(0, Math.floor(now / 1000 - d.seen));
    if (s < 90) return "just now";
    if (s < 3600) return `${Math.floor(s / 60)} min ago`;
    if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
    return `${Math.floor(s / 86400)} d ago`;
  }

  const VIA: Record<string, string> = { https: "HTTPS", tailscale: "Tailscale", lan: "Wi-Fi, not encrypted" };

  function about(d: PairedDevice): string {
    return [d.kind === "app" ? "App" : "Browser", d.platform, VIA[d.via], seen(d)].filter(Boolean).join(" · ");
  }

  function rename(d: PairedDevice) {
    ui.showPrompt({
      title: "Rename device",
      value: d.name,
      placeholder: "e.g. Work tablet",
      confirmLabel: "Rename",
      onSubmit: (name) => {
        ui.closePrompt();
        if (name.trim()) void pairing.rename(d.id, name.trim()).catch(failed);
      },
    });
  }

  async function remove(d: PairedDevice) {
    const ok = await confirm(`Remove “${d.name}”? It is cut off now and has to be paired again to come back.`, {
      title: "Remove device",
      kind: "warning",
    });
    if (ok) await pairing.revoke(d.id).catch(failed);
  }

  function setAccess(d: PairedDevice, access: Access) {
    if (d.access !== access) void pairing.setAccess(d.id, access).catch(failed);
  }
</script>

{#if pairing.unsaved !== null}
  <p class="muted small phone-error">
    The device list could not be saved ({pairing.unsaved}). A device you removed stays out while
    playdown-remote runs, but a restart would let it in again. It is tried again every 30 seconds.
  </p>
{/if}
{#if pairing.devices.length === 0}
  <p class="muted small">No device is paired yet.</p>
{:else}
  {#each pairing.devices as d (d.id)}
    <div class="setting-row client-row dev-row">
      <span class="dev-who">
        <b>{d.name}</b>
        <span class="muted-inline">{about(d)}</span>
      </span>
      <span class="dev-actions">
        {#if canSetAccess}
          <div class="seg dev-access" title="What this device may do">
            <button class:on={d.access === "full"} onclick={() => setAccess(d, "full")}>Everything</button>
            <button class:on={d.access === "view"} onclick={() => setAccess(d, "view")}>Look only</button>
          </div>
        {/if}
        <button class="btn-secondary" onclick={() => rename(d)}>Rename</button>
        <button class="btn-secondary" onclick={() => remove(d)}>Remove</button>
      </span>
    </div>
  {/each}
{/if}

<style>
  .dev-row {
    flex-wrap: wrap;
    row-gap: 6px;
  }
  .dev-who {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .dev-actions {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: none;
    margin-left: auto;
  }
  .dev-access :global(button) {
    padding: 4px 9px;
    font-size: 12px;
  }
</style>
