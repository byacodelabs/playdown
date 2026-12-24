<script lang="ts">
  // The same renderer as the desktop chat (lib/markdown/render.ts: markdown-it with tables,
  // task lists, highlighted code), so a message reads the same on both. What is added here is
  // the touch side: a tap on a link opens the browser, a tap on a path opens the file.
  import { onMount } from "svelte";
  import { ensureHighlighter, render } from "../../../lib/markdown/render";
  import { chatCtx } from "./ctx.svelte";
  import { pathOf } from "./lib";

  let { text, cls = "" }: { text: string; cls?: string } = $props();
  const c = chatCtx();

  let highlighted = $state(false);
  onMount(() => {
    void ensureHighlighter().then(() => (highlighted = true));
  });

  const html = $derived.by(() => {
    void highlighted; // render again once code highlighting has loaded
    // linkify turns file names like CLAUDE.md into links (.md is a domain): keep only
    // links written with a scheme (as the desktop chat does).
    return render(text).html.replace(/<a href="https?:\/\/([^"]+)">\1<\/a>/g, "$1");
  });

  // A code span that looks like a path is tappable (the desktop checks that it exists
  // by asking the computer; here the tap does, and says so when it is not there).
  let box: HTMLElement | undefined = $state();
  $effect(() => {
    void html;
    const el = box;
    if (!el) return;
    for (const code of el.querySelectorAll<HTMLElement>("code")) {
      if (code.closest("pre")) continue;
      const ref = pathOf(code.textContent ?? "");
      if (!ref) continue;
      code.classList.add("lk");
      code.dataset.path = ref.raw;
      if (ref.line) code.dataset.line = String(ref.line);
    }
  });

  // One handler for every link and path in the text.
  function tap(e: MouseEvent) {
    const t = e.target as HTMLElement | null;
    const a = t?.closest<HTMLAnchorElement>("a[href]");
    if (a) {
      e.preventDefault();
      const href = a.getAttribute("href") ?? "";
      if (/^(https?:|mailto:|tel:)/i.test(href)) c.openLink(href);
      else if (!href.startsWith("#")) c.openPath(href); // a link to a file in the project
      return;
    }
    const el = t?.closest<HTMLElement>("[data-path]");
    if (el) {
      e.preventDefault();
      c.openPath(el.dataset.path!, el.dataset.line ? Number(el.dataset.line) : undefined);
    }
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class={"md markdown-body" + cls} bind:this={box} onclick={tap}>{@html html}</div>
