<script lang="ts">
  // The phone's Claude chat: a 1:1 port of the chat view of playdown-remote's
  // phone page (playdown-remote/src/page.html, "Claude chat view"): the same
  // DOM, look and behaviour. The tablet shows it too, in its session panel.
  //
  // Your message is pinned at the top once scrolled past, the view follows
  // the bottom while you are there, what Claude waits for sits above the
  // composer, and the mode / model / running-agents sheets open from below.
  import "./phone-chat.css";
  import { onDestroy, onMount, tick, untrack } from "svelte";
  import { link } from "../../../remote/link.svelte";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { opener } from "../../open";
  import { ChatCtx, setChatCtx } from "./ctx.svelte";
  import Turn from "./Turn.svelte";
  import Perm from "./Perm.svelte";
  import { MAX_ATTACH, MAX_FILE, MAX_SIDE, MAX_TOTAL, MODE_ICON, PIC_TYPE, absPath, drafts, fileSize, modeInfo, shortDur, svg, type Attach, type Json } from "./lib";

  let { id }: { id: string } = $props();

  const c = new ChatCtx();
  setChatCtx(c);

  let scroller = $state<HTMLDivElement>();
  let pinRowEl = $state<HTMLDivElement>();
  let pinnedEl = $state<HTMLButtonElement>();
  let pinTextEl = $state<HTMLSpanElement>();
  let sheetEl = $state<HTMLDivElement>();
  let cin = $state<HTMLTextAreaElement>();
  let fCam = $state<HTMLInputElement>();
  let fPhoto = $state<HTMLInputElement>();
  let fFile = $state<HTMLInputElement>();

  let toBottomShown = $state(false);
  let text = $state("");
  let files = $state<Attach[]>([]);
  let flashMsg = $state<string | null>(null);
  let menuOpen = $state(false);
  let sheet = $state<"" | "mode" | "model" | "wf">("");
  let micOn = $state(false);
  let pic = $state<{ k: string; n: number; src: string; full: boolean; zoom: boolean } | null>(null);

  const meta = $derived(c.meta);
  const viewOnly = $derived(link.viewOnly);
  const wfs = $derived(meta?.wfs ?? []);

  // ---- scrolling: follow the bottom while you are there ----
  function nearBottom() {
    const s = scroller;
    return !s || s.scrollHeight - s.scrollTop - s.clientHeight < 90;
  }
  function toBottom() {
    if (scroller) scroller.scrollTop = scroller.scrollHeight;
    toBottomShown = false;
  }
  /** page.html `renderTurnsFrom()`: after the DOM follows the state, stay at
   *  the bottom, or keep the place and offer the jump down. */
  function render(force: boolean) {
    const stick = (c.stick = force ? c.stick : nearBottom());
    const keepTop = scroller ? scroller.scrollTop : 0;
    c.rev++;
    void tick().then(() => {
      if (stick) toBottom();
      else {
        if (scroller) scroller.scrollTop = keepTop;
        toBottomShown = true;
      }
      schedulePin();
    });
  }
  c.render = render;
  function onScroll() {
    // As on the desktop: the button is there whenever the view is not following the bottom.
    c.stick = nearBottom();
    toBottomShown = !c.stick;
    schedulePin();
  }

  // ---- your message pinned at the top ----
  // Once one of your messages scrolls out of view it stays at the top, until
  // the next one comes up and pushes it out. Tap it to go back to it.
  let pinRaf = 0;
  let pinEl: HTMLElement | null = null;
  function schedulePin() {
    if (!pinRaf)
      pinRaf = requestAnimationFrame(() => {
        pinRaf = 0;
        updatePin();
      });
  }
  function updatePin() {
    const root = scroller,
      row = pinRowEl,
      pin = pinnedEl,
      ptx = pinTextEl;
    if (!root || !row || !pin || !ptx) return;
    if (!c.id) {
      row.className = "hide";
      return;
    }
    const top = root.getBoundingClientRect().top;
    const els = root.querySelectorAll<HTMLElement>(".ubub.pin");
    let cur: HTMLElement | null = null,
      next: HTMLElement | null = null;
    for (let i = 0; i < els.length; i++) {
      if (els[i].getBoundingClientRect().bottom <= top + 2) cur = els[i];
      else {
        next = els[i];
        break;
      }
    }
    pinEl = cur;
    if (!cur) {
      row.className = "hide";
      return;
    }
    const t = cur.getAttribute("data-pin") || "";
    if (ptx.textContent !== t) ptx.textContent = t;
    row.className = "";
    const gap = next ? next.getBoundingClientRect().top - top : 1e9;
    const shift = Math.min(0, gap - pin.offsetHeight - 14);
    row.style.transform = shift ? "translateY(" + shift + "px)" : "";
  }
  /** Scroll so `el` sits at the top of the chat. */
  function scrollToTop(el: Element, smooth: boolean) {
    if (!scroller) return;
    const top = scroller.scrollTop + el.getBoundingClientRect().top - scroller.getBoundingClientRect().top;
    if (smooth) scroller.scrollTo({ top, behavior: "smooth" });
    else scroller.scrollTop = top;
  }
  // Scroll `el` to the top, just under your pinned message (which covers the top once
  // something of yours is above it).
  function jumpTo(el: Element | null) {
    if (!el || !scroller || !pinRowEl) return;
    scrollToTop(el, false);
    updatePin();
    if (pinRowEl.className !== "hide") scroller.scrollTop -= pinRowEl.offsetHeight - 8;
    schedulePin();
  }
  function goPinned() {
    if (pinEl) scrollToTop(pinEl, true);
  }

  // ---- what arrives ----
  let pendSig = "";
  function drawPending(force: boolean) {
    const sig = JSON.stringify(c.pending);
    if (!force && sig === pendSig) return;
    pendSig = sig;
    if (c.stick) void tick().then(toBottom);
  }
  c.redrawPending = () => drawPending(true);

  function onUi(ev: Json) {
    if (ev.id !== c.id) return;
    c.rx = Date.now();
    // Playdown sends the turns that changed, from index `from` on, in a window
    // that starts at turn `offset`. A change only fits the turns held here if
    // nothing was missed since: before the whole chat arrived, after updates
    // were lost, or once the window moved, it would land in the wrong place.
    const off = ev.offset || 0;
    if (ev.from > 0 && (c.wait || off !== c.offset || ev.from > c.turns.length)) {
      if (!c.wait && link.online) {
        c.wait = true;
        c.asked = {};
        link.send({ op: "ui_attach", id: c.id }); // the whole chat again
      }
      return;
    }
    c.wait = false;
    const first = !c.seen;
    c.seen = true;
    const from = Math.max(0, Math.min(ev.from || 0, c.turns.length));
    const fresh: Json[] = Array.isArray(ev.turns) ? ev.turns : [];
    for (const t of fresh) c.noteStarts(t.rows);
    c.offset = off;
    c.turns = c.turns.slice(0, from).concat(fresh as any[]);
    c.meta = ev.meta || c.meta;
    c.pending = ev.pending || [];
    c.now = Date.now();
    // Decide "following the bottom" before anything resizes the scroll area.
    c.stick = first || nearBottom();
    drawPending(false);
    drawBar();
    render(true);
    if (c.stick) requestAnimationFrame(toBottom); // after the layout settles
  }

  function onSteps(ev: Json) {
    if (ev.id !== c.id) return;
    const sk = ev.tool + ":" + ev.agent;
    c.steps[sk] = { count: ev.count || 0, steps: ev.steps || [], tc: (c.asked[sk] || ({} as any)).tc };
    render(false);
  }

  // ---- a picture from the chat, full size ----
  function closePic() {
    pic = null;
  }
  function openPic(k: string, n: number, thumb: string) {
    closePic();
    pic = { k, n, src: thumb, full: false, zoom: false };
    if (link.online && c.id) link.send({ op: "ui_pic", id: c.id, k, n });
  }
  c.openPic = openPic;

  // A link in the text opens in the phone's browser; a path opens the file in the Files tab.
  c.openLink = (url) => {
    openUrl(url).catch((err) => flash("Couldn't open the link: " + err));
  };
  c.openPath = (raw, line) => {
    const abs = absPath(raw, meta?.cwd ?? "");
    if (!abs) return flash(raw.startsWith("~") ? "Can't tell this computer's home folder from here: " + raw : "Not found on this computer: " + raw);
    opener.file(abs, line, id).catch((err) => {
      const m = String(err?.message ?? err);
      flash(/folder/i.test(m) ? "That is a folder: " + raw : /outside|view-only/i.test(m) ? m : "Not found on this computer: " + raw);
    });
  };
  function onPic(ev: Json) {
    if (ev.id !== c.id || !pic || ev.k !== pic.k || ev.n !== pic.n || !PIC_TYPE.test(ev.mime)) return;
    pic.src = "data:" + ev.mime + ";base64," + ev.data;
    pic.full = true;
  }

  // ---- composer, mode and model sheets ----
  let flashTimer: ReturnType<typeof setTimeout> | undefined;
  function flash(msg: string) {
    flashMsg = msg;
    clearTimeout(flashTimer);
    flashTimer = setTimeout(drawBar, 3500);
  }
  c.flash = flash;
  /** page.html `drawBar()`: the bar shows the session again (a flash ends). */
  function drawBar() {
    flashMsg = null;
  }
  const status = $derived.by(() => {
    const m = meta;
    if (!m) return "";
    if (m.starting) return "Starting Claude…";
    if (m.busy) return "Working…";
    const sub: string[] = [];
    if (m.cwd) sub.push(m.cwd.split("/").filter(Boolean).pop() || m.cwd);
    if (m.tok) sub.push((m.tok >= 1000 ? (m.tok / 1000).toFixed(1) + "k" : m.tok) + " tokens");
    if (m.cost) sub.push("$" + m.cost.toFixed(2));
    return sub.join(" · ");
  });
  const effort = $derived(meta ? (meta.ultra ? "Ultracode" : meta.effort ? meta.effort.charAt(0).toUpperCase() + meta.effort.slice(1) : "") : "");
  const hasText = $derived(!!text.trim() || files.length > 0);
  // While Claude works, the button is Stop unless something is typed.
  const sendBtn = $derived(
    !meta
      ? { icon: "up", cls: "rb send", off: false }
      : meta.busy && !hasText
        ? { icon: "stop", cls: "rb send stop", off: false }
        : { icon: "up", cls: "rb send" + (hasText ? " on" : ""), off: !hasText },
  );

  function openSheet(kind: "mode" | "model" | "wf") {
    sheet = kind;
    void tick().then(() => {
      if (sheetEl) sheetEl.scrollTop = 0;
    });
  }
  function closeSheet() {
    sheet = "";
  }
  // The pill's sheet closes once no workflow runs.
  $effect(() => {
    if (!bgTotal && untrack(() => sheet) === "wf") closeSheet();
  });

  function openModes() {
    if (!meta) return;
    openSheet("mode");
  }
  function pickMode(mo: [string, string, string, boolean]) {
    if (mo[0] === meta?.mode) return closeSheet();
    if (mo[3] && !confirm("Bypass permissions lets Claude run any command and edit any file without asking. Use it?")) return;
    c.sendUi({ op: "ui_mode", mode: mo[0] });
    closeSheet();
  }
  function openModels() {
    if (!meta) return;
    openSheet("model");
  }
  function pickModel(v: string) {
    c.sendUi({ op: "ui_model", model: v });
    closeSheet();
  }
  function pickEffort(level: string, on?: boolean) {
    c.sendUi(on === undefined ? { op: "ui_effort", level } : { op: "ui_effort", level, on });
    closeSheet();
  }
  function jumpWf(wid: string) {
    closeSheet();
    jumpTo(scroller?.querySelector("#" + CSS.escape("wf-" + wid)) ?? null);
  }

  function sendChat() {
    const t = text.trim();
    const busy = meta && meta.busy;
    if (!t && !files.length) {
      if (busy) c.sendUi({ op: "ui_interrupt" });
      return;
    }
    if (!link.online) {
      flash("Not connected: your message was kept.");
      return;
    }
    c.sendUi({
      op: "ui_send",
      text: t,
      files: files.map((f) => ({ name: f.name, mime: f.mime, data: f.data })),
    });
    text = "";
    files = [];
    void growInput();
    c.stick = true;
    drawBar();
  }
  // Grows with the text up to 5 lines, then scrolls inside the box.
  async function growInput() {
    await tick();
    if (!cin) return;
    cin.style.height = "auto";
    cin.style.height = Math.min(126, cin.scrollHeight) + "px";
  }

  // ---- attachments: images are shrunk here, other files go as they are ----
  function total() {
    return files.reduce((n, f) => n + f.data.length, 0);
  }
  function keep(f: Attach) {
    if (files.length >= MAX_ATTACH) return flash("At most " + MAX_ATTACH + " attachments.");
    if (total() + f.data.length > MAX_TOTAL) return flash("Too much to send at once.");
    files.push(f);
    drawBar();
  }
  function removeFile(i: number) {
    files.splice(i, 1);
    drawBar();
  }
  function readB64(file: File, cb: (b64: string) => void) {
    const r = new FileReader();
    r.onload = () => {
      const u = String(r.result);
      cb(u.slice(u.indexOf(",") + 1));
    };
    r.onerror = () => flash("Could not read " + file.name);
    r.readAsDataURL(file);
  }
  function addImage(file: File) {
    const url = URL.createObjectURL(file);
    const img = new Image();
    img.onload = () => {
      const k = Math.min(1, MAX_SIDE / Math.max(img.naturalWidth, img.naturalHeight));
      const cv = document.createElement("canvas");
      cv.width = Math.max(1, Math.round(img.naturalWidth * k));
      cv.height = Math.max(1, Math.round(img.naturalHeight * k));
      const cx = cv.getContext("2d")!;
      cx.fillStyle = "#fff"; // a transparent PNG would turn black as JPEG
      cx.fillRect(0, 0, cv.width, cv.height);
      cx.drawImage(img, 0, 0, cv.width, cv.height);
      URL.revokeObjectURL(url);
      const data = cv.toDataURL("image/jpeg", 0.85);
      const b64 = data.slice(data.indexOf(",") + 1);
      keep({ name: (file.name || "photo").replace(/\.[^.]*$/, "") + ".jpg", mime: "image/jpeg", data: b64, url: data, size: Math.round(b64.length * 0.75) });
    };
    img.onerror = () => {
      URL.revokeObjectURL(url);
      // A format this browser can't draw (HEIC...): send it untouched as a file.
      addPlain(file);
    };
    img.src = url;
  }
  function addPlain(file: File) {
    if (file.size > MAX_FILE) return flash(file.name + " is over " + fileSize(MAX_FILE) + ".");
    readB64(file, (b64) => keep({ name: file.name || "file", mime: file.type || "application/octet-stream", data: b64, url: "", size: file.size }));
  }
  function addFiles(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const list = Array.prototype.slice.call(input.files || []) as File[];
    input.value = "";
    for (const f of list) {
      if (/^image\//.test(f.type)) addImage(f);
      else addPlain(f);
    }
  }

  // ---- "+" menu ----
  function closeMenu() {
    menuOpen = false;
  }
  function openMenu() {
    menuOpen = true;
  }
  function menuPick(input: HTMLInputElement | undefined) {
    closeMenu();
    input?.click();
  }

  // ---- dictation: the browser's speech API needs https; otherwise point at the keyboard mic ----
  let dictating: any = null;
  function dictate() {
    const w = window as any;
    const SR = w.SpeechRecognition || w.webkitSpeechRecognition;
    if (!(SR && window.isSecureContext)) {
      cin?.focus();
      return flash("Use the microphone on your keyboard to dictate.");
    }
    if (dictating) {
      dictating.stop();
      return;
    }
    const before = text ? text.replace(/\s*$/, " ") : "";
    const r = (dictating = new SR());
    r.lang = navigator.language || "en-US";
    r.interimResults = true;
    r.onresult = (e: any) => {
      let said = "";
      for (let i = 0; i < e.results.length; i++) said += e.results[i][0].transcript;
      text = before + said;
      void growInput();
      drawBar();
    };
    r.onerror = (e: any) => flash("Voice stopped (" + e.error + ").");
    r.onend = () => {
      if (dictating === r) dictating = null;
      micOn = false;
    };
    r.start();
    micOn = true;
  }

  // ---- open / leave (page.html `openChat()` / `leaveChat()`) ----
  function openChat(nid: string) {
    if (c.id && c.id !== nid) leaveChat();
    if (c.id !== nid) {
      c.id = nid;
      c.turns = [];
      c.meta = null;
      c.pending = [];
      c.offset = 0;
      c.seen = false;
      c.wait = true;
      c.opened.clear();
      c.steps = {};
      c.asked = {};
      c.starts = {};
      pendSig = "";
      if (pinRowEl) pinRowEl.className = "hide";
      files = [];
      text = drafts[nid] || "";
      delete drafts[nid];
      void growInput();
    }
    if (link.online) link.send({ op: "ui_attach", id: nid });
  }
  function leaveChat() {
    closePic();
    if (dictating) {
      const d = dictating;
      dictating = null;
      d.abort();
      micOn = false;
    }
    if (c.id && text) drafts[c.id] = text;
    text = "";
    if (link.online && c.id) link.send({ op: "ui_detach", id: c.id });
    c.id = null;
    cin?.blur();
  }

  $effect(() => {
    const nid = id;
    untrack(() => openChat(nid));
  });

  const offs: (() => void)[] = [];
  offs.push(
    link.on("ui", onUi),
    link.on("ui_pic", onPic),
    link.on("ui_steps", onSteps),
    // A dropped connection forgets what we watched: ask for the whole chat again.
    link.on("open", () => {
      if (!c.id) return;
      c.wait = true;
      c.asked = {};
      link.send({ op: "ui_attach", id: c.id });
    }),
  );

  // The keyboard (or a rotation) resizes the chat: stay at the bottom if there.
  let vvTimer: ReturnType<typeof setTimeout> | undefined;
  function syncViewport() {
    clearTimeout(vvTimer);
    vvTimer = setTimeout(() => {
      if (c.stick) toBottom();
    }, 50);
  }
  onMount(() => {
    // Durations of what still runs tick on the phone.
    const tickTimer = setInterval(() => (c.now = Date.now()), 1000);
    const vv = window.visualViewport;
    vv?.addEventListener("resize", syncViewport);
    vv?.addEventListener("scroll", syncViewport);
    addEventListener("resize", syncViewport);
    return () => {
      clearInterval(tickTimer);
      vv?.removeEventListener("resize", syncViewport);
      vv?.removeEventListener("scroll", syncViewport);
      removeEventListener("resize", syncViewport);
    };
  });
  onDestroy(() => {
    offs.forEach((f) => f());
    leaveChat();
    clearTimeout(flashTimer);
    clearTimeout(vvTimer);
    if (pinRaf) cancelAnimationFrame(pinRaf);
  });

  // The bar above the composer: what works in the background (desktop AgentsPill).
  const bgAgents = $derived((meta?.bg ?? []).filter((r) => r.k === "agent"));
  const bgCmds = $derived((meta?.bg ?? []).filter((r) => r.k === "cmd"));
  const bgTotal = $derived(wfs.length + bgAgents.length + bgCmds.length);
  const count = (n: number, what: string) => n + " " + what + (n === 1 ? "" : "s");
  const runningLabel = $derived.by(() => {
    const active = wfs.reduce((n, w) => n + (w.ag || []).length, 0);
    return [
      wfs.length ? count(wfs.length, "workflow") + " running (" + count(active, "agent") + ")" : "",
      bgAgents.length ? count(bgAgents.length, "agent") + " running" : "",
      bgCmds.length ? count(bgCmds.length, "command") + (wfs.length || bgAgents.length ? "" : " in background") : "",
    ]
      .filter(Boolean)
      .join(" · ");
  });
  const spinning = $derived(wfs.length > 0 || bgAgents.length > 0);
  function jumpBg(id: string) {
    closeSheet();
    jumpTo(scroller?.querySelector("#" + CSS.escape("tool-" + id)) ?? null);
  }
  const modeSub = $derived(meta ? modeInfo(meta, meta.mode)[1] : "");
</script>

<div id="viewChat" class="pdc">
  <div id="chatScroll" bind:this={scroller} onscroll={onScroll}>
    {#if !c.seen || !c.turns.length}<div id="chatEmpty">{c.seen ? "Say something to Claude to begin." : "Loading…"}</div>{/if}
    {#each c.turns as t, i (c.offset + i)}<Turn {t} idx={c.offset + i} prev={c.turns[i - 1]} />{/each}
  </div>
  <div id="pinClip"><div id="pinRow" class="hide" bind:this={pinRowEl}><button id="pinned" aria-label="Go to this message" bind:this={pinnedEl} onclick={goPinned}><span id="pinText" bind:this={pinTextEl}></span></button></div></div>
  <!-- Zero-height anchor at the bottom edge of the scroll area, so the button sits just above
       the composer instead of on top of its send button. -->
  <div id="toBottomWrap"><button id="toBottom" class:hide={!toBottomShown} title="Jump to the latest message and follow new output" onclick={() => ((c.stick = true), toBottom())}>{@html svg("down")}<span>Latest</span></button></div>
  <div id="pend">
    {#each c.pending as p (p.r)}<Perm {p} />{/each}
  </div>
  <div id="cerr" class:hide={!meta?.err}>{meta?.err ?? ""}</div>
  <div id="wfpill" class:hide={!bgTotal}>
    {#if bgTotal}<button onclick={() => openSheet("wf")}>{#if spinning}<span class="spin"></span>{:else}<span class="dot done"></span>{/if}<span>{runningLabel}</span></button>{/if}
  </div>
  <div id="cbar"><span class="st" id="cst">{flashMsg ?? status}</span></div>
  <div id="composer" class:bypass={meta?.mode === "bypassPermissions"} style:display={viewOnly ? "none" : "block"}>
    <div class="card">
      <div id="chips" class:hide={!files.length}>
        {#each files as f, i}<div class="chip">{#if f.url}<img src={f.url} alt="" />{:else}<span class="fi">{@html svg("doc")}</span>{/if}<span class="nm">{f.name}<small>{fileSize(f.size)}</small></span><button aria-label="Remove" onclick={() => removeFile(i)}>×</button></div>{/each}
      </div>
      <textarea
        id="cin"
        rows="1"
        placeholder="Message Claude…"
        enterkeyhint="enter"
        bind:this={cin}
        bind:value={text}
        oninput={() => {
          void growInput();
          drawBar();
        }}
      ></textarea>
      <div class="tools">
        <button id="plusBtn" class="rb" aria-label="Attach" onclick={openMenu}>{@html svg("plus")}</button>
        <button id="modeBtn" class={"rb" + (meta?.mode === "bypassPermissions" ? " warn" : "")} aria-label="Permission mode" title={meta ? modeInfo(meta, meta.mode)[1] : undefined} onclick={openModes}>{#if meta}{@html svg(MODE_ICON[meta.mode ?? ""] || "shield")}{/if}</button>
        <button id="modelBtn" class="mpill" onclick={openModels}>{#if meta}{meta.modelName || "Model"}{#if effort}<span>{effort}</span>{/if}{/if}</button>
        <span class="grow"></span>
        <button id="micBtn" class={micOn ? "rb warn" : "rb"} aria-label="Dictate" onclick={dictate}>{@html svg("mic")}</button>
        <button id="csend" class={sendBtn.cls} aria-label="Send" disabled={sendBtn.off} onclick={sendChat}>{@html svg(sendBtn.icon)}</button>
      </div>
    </div>
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div id="menuShade" class:hide={!menuOpen} onclick={closeMenu}></div>
    <div id="plusMenu" class:hide={!menuOpen}>
      <button id="mCam" onclick={() => menuPick(fCam)}>{@html svg("cam")}<span>Camera</span></button>
      <button id="mPhoto" onclick={() => menuPick(fPhoto)}>{@html svg("photo")}<span>Photos</span></button>
      <button id="mFile" onclick={() => menuPick(fFile)}>{@html svg("file")}<span>Files</span></button>
      <div class="msep"></div>
      <button
        id="mMode"
        onclick={() => {
          closeMenu();
          openModes();
        }}>{@html svg(MODE_ICON[meta?.mode ?? ""] || "shield")}<span>Permission{#if modeSub}<small>{modeSub}</small>{/if}</span></button
      >
    </div>
    <input type="file" id="fCam" accept="image/*" capture="environment" class="hide" bind:this={fCam} onchange={addFiles} />
    <input type="file" id="fPhoto" accept="image/*" multiple class="hide" bind:this={fPhoto} onchange={addFiles} />
    <input type="file" id="fFile" multiple class="hide" bind:this={fFile} onchange={addFiles} />
  </div>

  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div id="sheetShade" class:hide={!sheet} onclick={closeSheet}></div>
  <div id="sheet" class:hide={!sheet} bind:this={sheetEl}>
    <div class="sh-head"><b id="sheetTitle">{sheet === "mode" ? "Mode" : sheet === "model" ? "Model" : sheet === "wf" ? "Running in the background" : ""}</b><button id="sheetClose" onclick={closeSheet}>Done</button></div>
    <div id="sheetBody">
      {#if sheet === "mode" && meta}
        {#each meta.modes ?? [] as mo}
          {@const on = mo[0] === meta.mode}
          <button class={"mrow" + (mo[3] ? " danger" : "") + (on ? " on" : "")} disabled={viewOnly} onclick={() => pickMode(mo)}>{(on ? "✓ " : "") + mo[1]}<small>{mo[2]}</small></button>
        {/each}
      {:else if sheet === "model" && meta}
        {@const models = meta.models ?? []}
        {@const old = models.filter((x) => x.e)}
        {#snippet modelRow(x: { v: string; t: string; s?: string })}
          {@const on = meta?.model ? meta.model === x.v : x.v === "default"}
          <button class={"mrow" + (on ? " on" : "")} disabled={viewOnly} onclick={() => pickModel(x.v)}>{(on ? "✓ " : "") + x.t}{#if x.s}<small>{x.s}</small>{/if}</button>
        {/snippet}
        {#each models.filter((x) => !x.e) as x}{@render modelRow(x)}{/each}
        {#if old.length}
          <div class="h">EARLIER VERSIONS</div>
          {#each old as x}{@render modelRow(x)}{/each}
        {/if}
        <div class="h">{"EFFORT" + (meta.busy ? " (wait until Claude is idle)" : "")}</div>
        <div class="pseg">
          {#each (meta.levels ?? []).concat([["auto", "Auto"]]) as l}
            <button class={(l[0] === "auto" ? !meta.effort : meta.effort === l[0]) ? "on" : ""} disabled={viewOnly || !!meta.busy} onclick={() => pickEffort(l[0])}>{l[1]}</button>
          {/each}
        </div>
        {#if meta.ultraOk}
          <button class={"mrow" + (meta.ultra ? " on" : "")} disabled={viewOnly || !!meta.busy} onclick={() => pickEffort("ultracode", !meta.ultra)}
            >{(meta.ultra ? "✓ " : "") + "Ultracode " + (meta.ultra ? "on" : "off")}<small>{"Tap to turn " + (meta.ultra ? "off" : "on")}</small></button
          >
        {/if}
      {:else if sheet === "wf"}
        {#each wfs as w}
          <button class="wsh-wf" onclick={() => jumpWf(w.id)}>{w.nm}<span>{w.ag.length + " active"}</span></button>
          {#if !w.ag.length}<div class="wsh-ag">Between agents…</div>{/if}
          {#each w.ag as a}<button class="wsh-ag" onclick={() => jumpWf(w.id)}><span class="spin"></span><div><b>{a[0]}</b><small>{a[1]}</small></div></button>{/each}
        {/each}
        {#each bgAgents as r}<button class="wsh-ag" onclick={() => jumpBg(r.id)}><span class="spin"></span><div><b>{r.nm}</b><small>{[r.ty && r.ty !== "general-purpose" ? r.ty : "", r.ln].filter(Boolean).join(" · ")}</small></div><span class="wsh-t">{shortDur(r.el ?? 0)}</span></button>{/each}
        {#each bgCmds as r}<button class="wsh-ag" onclick={() => jumpBg(r.id)}><span class="dot done"></span><div><b>{r.nm}</b><small>command</small></div><span class="wsh-t">{shortDur(r.el ?? 0)}</span></button>{/each}
      {/if}
    </div>
  </div>

  {#if pic}
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div id="viewer" class:zoom={pic.zoom} onclick={closePic}>
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
      <img
        alt=""
        src={pic.src || undefined}
        data-full={pic.full ? "1" : undefined}
        onclick={(e) => {
          e.stopPropagation();
          if (pic && pic.full) pic.zoom = !pic.zoom;
        }}
      />
      <div class="vn">{pic.full ? "Tap the picture to zoom" : "Loading the full picture…"}</div>
      <button
        class="vx"
        aria-label="Close"
        onclick={(e) => {
          e.stopPropagation();
          closePic();
        }}>×</button
      >
    </div>
  {/if}
</div>
