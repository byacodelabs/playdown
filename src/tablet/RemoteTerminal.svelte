<script lang="ts">
  // The computer's terminal sessions, mirrored. The desktop TerminalPanel owns
  // the PTYs (it calls term_open), so it can't be reused here: this view only
  // attaches to sessions that already exist, through the companion's v1 ops
  // (sessions / attach / output / input / resize).
  import { onMount, onDestroy, untrack } from "svelte";
  import { link } from "../remote/link.svelte";
  import { settings } from "../lib/stores/settings.svelte";

  // The terminal session to show (the dock picks it); the output is the computer's.
  let { id: want }: { id: string | null } = $props();

  let current = $state<string | null>(null);
  let el: HTMLDivElement;
  let term: any = null;
  let fit: any = null;
  let ctrl = $state(false);
  let ro: ResizeObserver | undefined;
  const offs: (() => void)[] = [];

  const enc = new TextEncoder();
  const toB64 = (s: string) => {
    let bin = "";
    for (const b of enc.encode(s)) bin += String.fromCharCode(b);
    return btoa(bin);
  };
  const fromB64 = (b: string) => Uint8Array.from(atob(b), (c) => c.charCodeAt(0));

  function theme() {
    if (settings.theme === "dim")
      return { background: "#22272e", foreground: "#adbac7", cursor: "#539bf5", selectionBackground: "#264f78" };
    return settings.isDark
      ? { background: "#0d1117", foreground: "#e6edf3", cursor: "#58a6ff", selectionBackground: "#1c4f9c" }
      : { background: "#ffffff", foreground: "#1f2328", cursor: "#0969da", selectionBackground: "#b6d3f5" };
  }

  function sendSize() {
    if (current && term) link.send({ op: "resize", id: current, cols: term.cols, rows: term.rows });
  }

  function attach(id: string) {
    current = id;
    term?.reset();
    link.send({ op: "attach", id });
    requestAnimationFrame(() => {
      try {
        fit?.fit();
      } catch {
        /* not laid out yet */
      }
      sendSize();
    });
  }

  function send(data: string) {
    if (!current) return;
    if (ctrl && data.length === 1) {
      const c = data.toUpperCase().charCodeAt(0);
      if (c >= 64 && c <= 95) data = String.fromCharCode(c - 64);
      ctrl = false;
    }
    link.send({ op: "input", id: current, data: toB64(data) });
  }

  const KEYS: [string, string][] = [
    ["esc", "\x1b"],
    ["tab", "\t"],
    ["↑", "\x1b[A"],
    ["↓", "\x1b[B"],
    ["←", "\x1b[D"],
    ["→", "\x1b[C"],
    ["↵", "\r"],
    ["^C", "\x03"],
  ];

  onMount(async () => {
    const [{ Terminal }, { FitAddon }] = await Promise.all([import("@xterm/xterm"), import("@xterm/addon-fit")]);
    await import("@xterm/xterm/css/xterm.css");
    term = new Terminal({
      fontFamily: 'ui-monospace, "SF Mono", Menlo, Consolas, monospace',
      fontSize: 13,
      cursorBlink: true,
      scrollback: 5000,
      theme: theme(),
      allowProposedApi: true,
    });
    fit = new FitAddon();
    term.loadAddon(fit);
    term.open(el);
    term.onData((d: string) => send(d));
    term.onResize(() => sendSize());
    ro = new ResizeObserver(() => {
      try {
        fit.fit();
      } catch {
        /* ignore */
      }
    });
    ro.observe(el);

    offs.push(
      link.on("scrollback", (ev) => ev.id === current && term.write(fromB64(ev.data))),
      link.on("output", (ev) => ev.id === current && term.write(fromB64(ev.data))),
      // A dropped link missed output: start over from the scrollback replay.
      link.on("open", () => current && attach(current)),
    );
    if (want) attach(want);
  });

  // Follow the dock's choice (and attach once the terminal is ready).
  $effect(() => {
    const id = want;
    untrack(() => {
      if (!term) return;
      if (id && id !== current) attach(id);
      else if (!id) {
        current = null;
        term.reset();
      }
    });
  });

  $effect(() => {
    const th = theme();
    if (term) term.options.theme = th;
  });

  onDestroy(() => {
    offs.forEach((f) => f());
    ro?.disconnect();
    term?.dispose();
  });
</script>

<div class="rt">
  <div class="rt-term" bind:this={el}></div>
  <div class="rt-keys">
    <button class:on={ctrl} onclick={() => (ctrl = !ctrl)}>ctrl</button>
    {#each KEYS as [label, seq] (label)}
      <button onclick={() => send(seq)}>{label}</button>
    {/each}
  </div>
</div>

<style>
  .rt {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
    background: var(--bg, #0d1117);
    border-top: 1px solid var(--border, #30363d);
  }
  .rt-keys button {
    background: transparent;
    color: inherit;
    border: 1px solid var(--border, #30363d);
    border-radius: 6px;
    padding: 6px 12px;
    font: inherit;
    font-size: 13px;
    white-space: nowrap;
    min-height: 44px;
  }
  .rt-keys button.on {
    background: var(--accent, #1f6feb);
    border-color: transparent;
    color: #fff;
  }
  .rt-term {
    flex: 1;
    min-height: 0;
    padding: 4px 6px;
  }
  .rt-keys {
    display: flex;
    gap: 4px;
    padding: 4px 6px;
    overflow-x: auto;
    flex: none;
  }
</style>
