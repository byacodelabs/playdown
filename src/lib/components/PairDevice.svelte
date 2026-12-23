<script lang="ts">
  // "Pair a phone or tablet": a QR + one-time code, then an approval step. The
  // code alone never pairs — nothing happens until Approve is pressed here.
  import { onMount, onDestroy } from "svelte";
  import { pairing, groupDigits, svgDataUri } from "../stores/pairing.svelte";

  let { onClose }: { onClose: () => void } = $props();

  let access = $state<"full" | "view">("full");
  let now = $state(Date.now());
  let release: (() => void) | undefined;
  let tick: ReturnType<typeof setInterval> | undefined;

  onMount(async () => {
    release = await pairing.use();
    await pairing.open();
    tick = setInterval(() => (now = Date.now()), 500);
  });

  // Closing the dialog closes the window: a code must not outlive what is on screen.
  onDestroy(() => {
    clearInterval(tick);
    void pairing.cancel();
    release?.();
  });

  const left = $derived(pairing.code ? Math.max(0, Math.ceil((pairing.code.expiresAt - now) / 1000)) : 0);
  const mmss = $derived(`${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")}`);
  const first = $derived(pairing.code?.addrs[0]);
  const encrypted = $derived(first?.kind === "tailscale");

  const ENDED: Record<string, string> = {
    approved: "Paired. The device can open this computer from its app now.",
    denied: "You denied that request.",
    expired: "The code expired.",
    timeout: "Nobody answered in time, so the request was dropped.",
    cancelled: "Pairing was cancelled.",
    device_left: "The device stopped waiting.",
    companion_gone: "playdown-remote stopped. Turn Remote access off and on, then try again.",
  };

  $effect(() => {
    if (pairing.ended === "approved") {
      const t = setTimeout(onClose, 1500);
      return () => clearTimeout(t);
    }
  });

  function key(e: KeyboardEvent) {
    if (e.key === "Escape") onClose();
  }
</script>

<svelte:window onkeydown={key} />

<div class="modal-backdrop pair-back" role="presentation" onclick={onClose}></div>
<div class="modal pair-modal" role="dialog" aria-modal="true" aria-label="Pair a phone or tablet">
  <div class="modal-header">
    <h2>{pairing.request ? "Approve this device?" : "Pair a phone or tablet"}</h2>
    <button class="icon-btn" title="Close" onclick={onClose}>×</button>
  </div>
  <div class="pair-body">
    {#if pairing.error}
      <p class="pair-err">{pairing.error}</p>
      <div class="pair-actions"><button class="btn-secondary" onclick={onClose}>Close</button></div>
    {:else if pairing.request}
      {@const r = pairing.request}
      <p class="pair-lead"><b>“{r.deviceName}”</b>{r.platform ? ` (${r.platform})` : ""} wants to connect.</p>
      <div class="pair-confirm" aria-label="Confirmation code">{groupDigits(r.confirm)}</div>
      <p class="muted small center">Approve only if the device in your hand shows this same number.</p>
      <p class="muted small center">
        <span class="pair-badge" class:ok={r.encrypted} class:warn={!r.encrypted}>
          {r.encrypted ? "Tailscale — encrypted" : "Wi-Fi — not encrypted"}
        </span>
        {#if !r.encrypted}<br />Anyone on this network can read what it sends. Tailscale is safer.{/if}
      </p>
      <div class="setting-row">
        <span>Access</span>
        <div class="seg">
          <button class:on={access === "full"} onclick={() => (access = "full")}>Full</button>
          <button class:on={access === "view"} onclick={() => (access = "view")}>View only</button>
        </div>
      </div>
      <p class="muted small">
        {access === "full"
          ? "Can edit and save files, type in terminals, and answer Claude."
          : "Can look at files, terminals and chats, but not change anything."}
      </p>
      <div class="pair-actions">
        <button class="btn-secondary" onclick={() => pairing.decide(false, access)}>Deny</button>
        <button class="btn-primary" onclick={() => pairing.decide(true, access)}>Approve</button>
      </div>
    {:else if pairing.ended}
      <p class="pair-lead">{ENDED[pairing.ended] ?? "Pairing ended."}</p>
      <div class="pair-actions">
        {#if pairing.ended !== "approved"}
          <button class="btn-secondary" onclick={() => pairing.open()}>New code</button>
        {/if}
        <button class="btn-primary" onclick={onClose}>Done</button>
      </div>
    {:else if pairing.code}
      {@const c = pairing.code}
      <p class="muted small center">In the Playdown app choose <b>Scan QR code</b>, or <b>Enter code manually</b>.</p>
      {#if c.qrSvg}
        <img class="pair-qr" src={svgDataUri(c.qrSvg)} alt="Pairing QR code" />
      {/if}
      <div class="pair-code">{c.code}</div>
      <p class="muted small center">
        <span class="pair-badge" class:ok={encrypted} class:warn={!encrypted}>
          {encrypted ? "Tailscale — encrypted" : "Wi-Fi — not encrypted"}
        </span>
        <span class="pair-addr">{c.addrs.map((a) => a.addr).join(" · ")}</span>
      </p>
      <p class="muted small center">
        {left > 0 ? `Expires in ${mmss}` : "Expired"} · works once · waiting for a device…
      </p>
      <div class="pair-actions">
        <button class="btn-secondary" onclick={() => pairing.open()}>New code</button>
        <button class="btn-secondary" onclick={onClose}>Cancel</button>
      </div>
    {:else}
      <p class="muted center">Getting a code…</p>
    {/if}
  </div>
</div>

<style>
  .pair-back {
    z-index: 80;
  }
  .pair-modal {
    width: min(400px, 92vw);
    z-index: 81;
  }
  .pair-body {
    padding: 14px 20px 18px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .pair-body p {
    margin: 0;
  }
  .center {
    text-align: center;
  }
  .pair-lead {
    margin: 0;
    text-align: center;
  }
  .pair-qr {
    width: 220px;
    height: 220px;
    align-self: center;
    background: #fff;
    border-radius: 8px;
    padding: 4px;
  }
  .pair-code,
  .pair-confirm {
    text-align: center;
    font-family: ui-monospace, "SF Mono", Menlo, Consolas, monospace;
    letter-spacing: 0.12em;
    font-weight: 600;
  }
  .pair-code {
    font-size: 22px;
  }
  .pair-confirm {
    font-size: 38px;
    padding: 6px 0;
  }
  .pair-badge {
    display: inline-block;
    padding: 1px 8px;
    border-radius: 9px;
    font-size: 11px;
    font-weight: 600;
  }
  .pair-badge.ok {
    background: color-mix(in srgb, #0aac23 18%, transparent);
  }
  .pair-badge.warn {
    background: color-mix(in srgb, #d29922 22%, transparent);
  }
  .pair-addr {
    display: block;
    margin-top: 4px;
    font-family: ui-monospace, Menlo, monospace;
    font-size: 11px;
  }
  .pair-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 4px;
  }
  .pair-err {
    color: #f85149;
    margin: 0;
  }
</style>
