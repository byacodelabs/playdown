<script lang="ts" module>
  import { link } from "../../../remote/link.svelte";

  // The computer's Tailscale address, sent in `hello` once per connection,
  // usually before this view is opened: listen from the moment the module
  // loads (the dock imports it statically), not from mount.
  let tsHost = "";
  link.on("hello", (ev) => {
    tsHost = typeof ev.tailscale === "string" ? ev.tailscale : "";
  });
</script>

<script lang="ts">
  // The phone's terminal view: a 1:1 port of playdown-remote's phone web page
  // (src/page.html, #viewTerm) - same key bar, same gestures, same quick
  // actions, same ops on the wire. Only what the app does differently is
  // changed (see the notes at refit(), the links and the theme).
  import { onMount, onDestroy, untrack, flushSync } from "svelte";
  import type { Terminal } from "@xterm/xterm";
  import type { FitAddon } from "@xterm/addon-fit";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { settings } from "../../../lib/stores/settings.svelte";
  import { press, drag, type Pt } from "./gestures";
  import { bufferLines, findLinks, hostOf, linkRows, type LinkRow } from "./links";
  import { ARCS, MAX_TEMPLATES, SIZES, fan, icon, loadPrefs, savePrefs as storePrefs, type RingItem, type Template } from "./quick";

  /** The terminal session to show. */
  let { id }: { id: string } = $props();

  let mainEl: HTMLElement;
  let termEl: HTMLDivElement;
  let tipEl: HTMLButtonElement;
  let radialEl: HTMLDivElement;
  let fabEl = $state<HTMLButtonElement>();
  let sheetEl = $state<HTMLDivElement>();
  let sheetInput = $state<HTMLTextAreaElement>();

  let current: string | null = null;
  let term: Terminal | null = null;
  let fit: FitAddon | null = null;
  let destroyed = false;
  let err = $state("");
  const cleanups: (() => void)[] = [];

  const enc = new TextEncoder();
  function strToB64(s: string) {
    let bin = "";
    for (const b of enc.encode(s)) bin += String.fromCharCode(b);
    return btoa(bin);
  }
  function b64ToBytes(b64: string) {
    const bin = atob(b64);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  }

  // ---- theme ----------------------------------------------------------------
  // Dark is page.html's palette exactly; Dimmed / Light follow the app theme.
  const tone = $derived(settings.theme === "dim" ? "dim" : settings.isDark ? "dark" : "light");
  function xtermTheme() {
    if (settings.theme === "dim") return { background: "#22272e", foreground: "#adbac7", cursor: "#539bf5", selectionBackground: "#264f78" };
    return settings.isDark
      ? { background: "#0d1117", foreground: "#e6edf3", cursor: "#58a6ff" }
      : { background: "#ffffff", foreground: "#1f2328", cursor: "#0969da", selectionBackground: "#b6d3f5" };
  }
  $effect(() => {
    const th = xtermTheme();
    if (term) term.options.theme = th;
  });

  // ---- input / resize -------------------------------------------------------
  let ctrlArmed = $state(false);

  function sendRaw(d: string) {
    if (link.viewOnly || !current || !link.online) return;
    link.send({ op: "input", id: current, data: strToB64(d) });
  }
  function sendData(d: string) {
    sendRaw(d);
    // Typing while scrolled up in history: snap back to the live prompt.
    if (term) term.scrollToBottom();
  }

  // Resize the PTY to this viewport (tmux-style "last client wins") so TUIs
  // reflow to phone width instead of wrapping 200-col desktop output.
  let resizeTimer: ReturnType<typeof setTimeout> | undefined;
  function sendResize() {
    if (link.viewOnly || !current || !link.online || !term) return;
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(() => {
      if (term && current) link.send({ op: "resize", id: current, cols: term.cols, rows: term.rows });
    }, 250);
  }

  // page.html syncs the body to visualViewport (iOS overlays the keyboard).
  // The app's Android activity already shrinks the WebView by the keyboard
  // inset, so the layout follows it and a ResizeObserver refits instead.
  function refit() {
    if (!term || !fit) return;
    try {
      fit.fit();
    } catch {
      /* not laid out yet */
    }
    sendResize();
  }

  function setCtrl(v: boolean) {
    ctrlArmed = v;
  }

  // ---- terminal interaction modes -------------------------------------------
  // mouseOn(): the app (Claude Code, tmux w/ mouse, herdr/bubbletea) captures
  // the mouse - forward touch gestures as SGR mouse reports.
  // altScreen(): full-screen TUI without its own scrollback.
  const mouseOn = () => {
    const mt = term && term.modes && term.modes.mouseTrackingMode;
    return !!mt && mt !== "none" && !link.viewOnly;
  };
  const altScreen = () => !!term && term.buffer.active.type === "alternate";
  function cellPos(x: number, y: number): [number, number] {
    const t = term!;
    return [
      Math.max(1, Math.min(t.cols, Math.ceil(x / (termEl.clientWidth / t.cols)))),
      Math.max(1, Math.min(t.rows, Math.ceil(y / (termEl.clientHeight / t.rows)))),
    ];
  }

  // Tap = mouse click (press + release) at the touched cell. This is how you
  // switch herdr/tmux tabs or pick list rows from the phone.
  function sendTap(x: number, y: number) {
    if (!mouseOn()) return;
    const [c, r] = cellPos(x, y);
    sendRaw(`\x1b[<0;${c};${r}M\x1b[<0;${c};${r}m`);
  }

  // Scroll the terminal by N lines.
  // - App captures the mouse: SGR wheel reports at the touch position,
  //   batched per animation frame into ONE message.
  // - Alt-screen without mouse (plain tmux, less): arrow keys.
  // - Plain shells: local scrollback via scrollLines.
  let wheelAcc = 0,
    wheelPos: [number, number] = [1, 1],
    wheelRaf = 0;
  function flushWheel() {
    wheelRaf = 0;
    const n = Math.max(-4, Math.min(4, wheelAcc));
    wheelAcc = 0;
    if (!n) return;
    const btn = n > 0 ? 65 : 64; // 65 = wheel down, 64 = wheel up
    sendRaw(`\x1b[<${btn};${wheelPos[0]};${wheelPos[1]}M`.repeat(Math.abs(n)));
  }
  function scrollTerm(lines: number, x: number, y: number) {
    if (!lines || !term) return;
    if (mouseOn()) {
      wheelPos = cellPos(x, y);
      wheelAcc += lines;
      if (!wheelRaf) wheelRaf = requestAnimationFrame(flushWheel);
    } else if (altScreen()) {
      if (link.viewOnly) return;
      const key = lines > 0 ? "\x1b[B" : "\x1b[A";
      sendRaw(key.repeat(Math.min(4, Math.abs(lines))));
    } else {
      term.scrollLines(lines);
    }
  }

  // Touch scrolling - xterm.js has no working touch scroll (touches land on
  // the screen layer, not the scrollable viewport). Translate drags into
  // scrollTerm, with a light momentum flick. A still finger shows Paste.
  const HOLD_MS = 500;
  function initTouchScroll(el: HTMLElement) {
    let lastY: number | null = null,
      lastT = 0,
      lastX = 0,
      acc = 0,
      velocity = 0,
      glide = 0;
    let startX = 0,
      startY = 0,
      startT = 0,
      moved = false;
    let hold: ReturnType<typeof setTimeout> | undefined,
      held = false;
    const cell = () => el.clientHeight / term!.rows;
    const rel = (t: Touch): [number, number] => {
      const r = el.getBoundingClientRect();
      return [t.clientX - r.left, t.clientY - r.top];
    };
    const start = (e: TouchEvent) => {
      lastY = e.touches[0].clientY;
      lastX = e.touches[0].clientX;
      lastT = e.timeStamp;
      startX = lastX;
      startY = lastY;
      startT = e.timeStamp;
      moved = false;
      acc = 0;
      velocity = 0;
      cancelAnimationFrame(glide);
      clearTimeout(hold);
      held = false;
      if (!link.viewOnly && e.touches.length === 1) {
        hold = setTimeout(() => {
          held = true;
          showPasteTip(startX, startY);
        }, HOLD_MS);
      }
    };
    const move = (e: TouchEvent) => {
      if (lastY == null || !term) return;
      e.preventDefault(); // stop page rubber-banding; taps still focus
      const t = e.touches[0];
      if (Math.abs(t.clientX - startX) + Math.abs(t.clientY - startY) > 10) {
        moved = true;
        clearTimeout(hold);
      }
      const dy = lastY - t.clientY;
      const dt = Math.max(1, e.timeStamp - lastT);
      velocity = dy / dt;
      lastY = t.clientY;
      lastX = t.clientX;
      lastT = e.timeStamp;
      acc += dy;
      const lines = Math.trunc(acc / cell());
      if (lines) {
        const [x, y] = rel(t);
        scrollTerm(lines, x, y);
        acc -= lines * cell();
      }
    };
    const cancel = () => clearTimeout(hold);
    const end = (e: TouchEvent) => {
      lastY = null;
      clearTimeout(hold);
      if (!term) return;
      // A hold ends here: the Paste bubble stays up, nothing else happens.
      if (held) {
        held = false;
        velocity = 0;
        e.preventDefault();
        return;
      }
      // Quick tap on a mouse-capturing TUI -> forward as ONE click.
      // preventDefault stops the synthesized mousedown/mouseup afterwards -
      // xterm would translate those into a SECOND click report.
      if (!moved && e.timeStamp - startT < 350 && mouseOn()) {
        e.preventDefault();
        const r = el.getBoundingClientRect();
        sendTap(startX - r.left, startY - r.top);
        term.focus(); // preventDefault also suppressed the focus click
        velocity = 0;
        return;
      }
      // Momentum only for LOCAL scrollback - gliding into a TUI would spray
      // wheel/arrow input and garble it.
      if (mouseOn() || altScreen()) {
        velocity = 0;
        return;
      }
      let v = velocity * 16; // px per frame
      velocity = 0;
      const x = lastX - el.getBoundingClientRect().left;
      const step = () => {
        if (Math.abs(v) < 1 || !term) return;
        acc += v;
        const lines = Math.trunc(acc / cell());
        if (lines) {
          scrollTerm(lines, x, el.clientHeight / 2);
          acc -= lines * cell();
        }
        v *= 0.92;
        glide = requestAnimationFrame(step);
      };
      glide = requestAnimationFrame(step);
    };
    el.addEventListener("touchstart", start, { passive: true });
    el.addEventListener("touchmove", move, { passive: false });
    el.addEventListener("touchcancel", cancel);
    el.addEventListener("touchend", end, { passive: false });
    return () => {
      clearTimeout(hold);
      cancelAnimationFrame(glide);
      el.removeEventListener("touchstart", start);
      el.removeEventListener("touchmove", move);
      el.removeEventListener("touchcancel", cancel);
      el.removeEventListener("touchend", end);
    };
  }

  // ---- key bar --------------------------------------------------------------
  const KEYS_A: [string, string][] = [
    ["esc", "\x1b"],
    ["tab", "\t"],
  ];
  const KEYS_B: [string, string][] = [
    ["↑", "\x1b[A"],
    ["↓", "\x1b[B"],
    ["←", "\x1b[D"],
    ["→", "\x1b[C"],
    ["↵", "\r"],
    ["^C", "\x03"],
  ];
  function setFont(delta: number) {
    if (!term) return;
    term.options.fontSize = Math.max(8, Math.min(20, (term.options.fontSize ?? 13) + delta));
    refit();
  }

  // ---- paste ----------------------------------------------------------------
  // Paste into the terminal: the clipboard API where it is allowed, else the
  // phone's own Paste in a text box - what lands there goes on at once.
  let tipShown = $state(false);
  let tipLeft = $state(0),
    tipTop = $state(0);
  function showPasteTip(x: number, y: number) {
    tipShown = true;
    flushSync();
    const area = mainEl.getBoundingClientRect();
    const w = tipEl.offsetWidth,
      h = tipEl.offsetHeight;
    let top = y - area.top - h - 18; // above the finger, where it can be seen
    if (top < 4) top = y - area.top + 24;
    tipLeft = Math.max(4, Math.min(area.width - w - 4, x - area.left - w / 2));
    tipTop = top;
  }
  function hidePasteTip() {
    tipShown = false;
  }
  function pasteToTerm() {
    hidePasteTip();
    if (link.viewOnly || !term) return;
    const cb = navigator.clipboard as Clipboard | undefined;
    if (!(cb && typeof cb.readText === "function" && window.isSecureContext)) return openPaste();
    cb.readText().then((t) => {
      if (!t) return openPaste();
      term?.paste(t);
      term?.focus();
    }, openPaste);
  }

  // ---- quick actions: floating button + radial menu ---------------------------
  // A floating button for one-handed use: templates, voice, keyboard, links.
  const prefs = $state(loadPrefs());
  const savePrefs = () => storePrefs($state.snapshot(prefs));
  const fabPos = $derived(ARCS[prefs.pos] ? prefs.pos : "br");

  let radialOpen = $state(false);
  let ring = $state<RingItem[]>([]);
  let hover = $state(-1);
  let ringHint = $state("");
  const hintText = $derived(hover >= 0 && ring[hover] ? ring[hover].label : ringHint);

  function openRadial() {
    if (!term || !fabEl) return;
    radialOpen = true;
    const t = term;
    const area = mainEl.getBoundingClientRect(),
      fab = fabEl.getBoundingClientRect();
    const cx = fab.left + fab.width / 2 - area.left,
      cy = fab.top + fab.height / 2 - area.top;
    const kbUp = document.activeElement === t.textarea;
    const acts = [
      { k: "voice", icon: "mic", label: "Voice input", run: openVoice },
      { k: "keyboard", icon: "keys", label: kbUp ? "Hide keyboard" : "Show keyboard", run: () => (kbUp ? t.blur() : t.focus()) },
      { k: "links", icon: "link", label: "Links", run: openLinks },
      { k: "settings", icon: "sliders", label: "Settings", run: openSettings },
    ];
    const tpls = prefs.templates
      .filter((x): x is Template => !!x && !!x.text)
      .slice(0, MAX_TEMPLATES)
      .map((x, i) => {
        const text = x.text,
          run = x.run;
        return { k: "t" + i, text, enter: run, label: text + (run ? "  ↵" : ""), run: () => typeText(text, run) };
      });
    const r1 = fab.width / 2 + 76;
    ring = fan(fabPos, acts, r1, 48, cx, cy, area).concat(fan(fabPos, tpls, r1 + 66, 56, cx, cy, area));
    ringHint = tpls.length ? "Tap, or hold and slide" : "Tap, or hold and slide. Templates: Settings";
    hover = -1;
    flushSync();
    void radialEl.offsetWidth; // commit the folded state so the fan-out animates
    for (const it of ring) it.fold = null;
  }
  function closeRadial() {
    radialOpen = false;
    hover = -1;
  }
  // The ring item under a finger (client coordinates), or -1. Reach is a
  // little past each circle's edge, no further: a template may press Enter.
  function ringAt(p: Pt | null) {
    if (!p || !radialOpen) return -1;
    const area = radialEl.getBoundingClientRect();
    const x = p.clientX - area.left,
      y = p.clientY - area.top;
    let best = -1,
      bestD = Infinity;
    ring.forEach((it, i) => {
      const d = Math.sqrt((it.x - x) * (it.x - x) + (it.y - y) * (it.y - y));
      if (d < it.reach && d < bestD) {
        best = i;
        bestD = d;
      }
    });
    return best;
  }
  function setHover(i: number) {
    hover = i;
  }
  function choose(i: number) {
    const it = ring[i];
    closeRadial();
    it.run();
  }

  // Tap: open (and tap a choice), tap again to close. Hold: slide to a
  // choice and let go; let go anywhere else to close.
  let gesture: { x: number; y: number; wasOpen: boolean; moved: boolean } | null = null;
  const fabDrag = {
    down(p: Pt) {
      gesture = { x: p.clientX, y: p.clientY, wasOpen: radialOpen, moved: false };
      if (!radialOpen) openRadial();
    },
    move(p: Pt) {
      if (!gesture) return;
      // Slack for a tap that drifts; reaching any choice is a longer slide.
      if (Math.abs(p.clientX - gesture.x) + Math.abs(p.clientY - gesture.y) > 24) gesture.moved = true;
      setHover(ringAt(p));
    },
    up(p: Pt | null) {
      const g = gesture;
      gesture = null;
      if (!g) return;
      const i = ringAt(p);
      if (i >= 0) choose(i);
      else if (g.wasOpen || g.moved) closeRadial();
      else setHover(-1);
    },
  };
  // Open menu: a tap on a choice picks it; a tap anywhere else closes.
  let startedOn = -1;
  const radialDrag = {
    down(p: Pt) {
      startedOn = ringAt(p);
      setHover(startedOn);
    },
    move(p: Pt) {
      setHover(ringAt(p));
    },
    up(p: Pt | null) {
      const i = ringAt(p);
      if (i >= 0 && i === startedOn) choose(i);
      else closeRadial();
    },
  };

  // Type into the session as if keyed in. Enter follows a beat later as its
  // own keypress, so the app has taken the text before the submit.
  function typeText(text: string, enter: boolean) {
    if (/[\r\n]/.test(text)) term?.paste(text); // honours bracketed paste
    else sendData(text);
    if (enter) setTimeout(() => sendData("\r"), 120);
  }

  // ---- bottom sheets ----------------------------------------------------------
  type Sheet =
    | { kind: "paste" }
    | { kind: "voice" }
    | { kind: "links"; rows: LinkRow[] }
    | { kind: "link"; rows: LinkRow[] }
    | { kind: "text"; text: string }
    | { kind: "settings" };
  const TITLES: Record<Sheet["kind"], string> = {
    paste: "Paste",
    voice: "Voice input",
    links: "Links",
    link: "Open link",
    text: "Output as text",
    settings: "Quick actions",
  };
  let sheet = $state<Sheet | null>(null);
  let sheetText = $state("");

  function openSheet(s: Sheet) {
    closeRadial();
    sheetText = "";
    sheet = s;
    flushSync();
    if (sheetEl) sheetEl.scrollTop = 0;
  }
  function closeSheet() {
    sheet = null;
    if (rec) {
      try {
        rec.abort();
      } catch {
        /* already stopped */
      }
      rec = null;
    }
  }

  function openPaste() {
    openSheet({ kind: "paste" });
    sheetInput?.focus();
  }
  function onPasteBox(e: ClipboardEvent & { currentTarget: HTMLTextAreaElement }) {
    const t = e.clipboardData && e.clipboardData.getData("text/plain");
    if (!t || e.currentTarget.value) return; // added to typed text: the buttons send it
    e.preventDefault();
    closeSheet();
    term?.paste(t);
    term?.focus();
  }
  const pasteDone = (enter: boolean) => () => {
    const text = sheetText;
    closeSheet();
    if (text) term?.paste(text);
    if (text && enter) setTimeout(() => sendData("\r"), 120);
    else term?.focus();
  };

  // Voice: the mic key on the phone keyboard into a text box; the speech API
  // is a bonus where allowed.
  let rec: any = null;
  let listening = $state(false);
  let voiceNote = $state("");
  let canListen = $state(false);
  const speech = () => (window as any).SpeechRecognition || (window as any).webkitSpeechRecognition;
  function openVoice() {
    voiceNote = "Tap the mic on your keyboard to dictate.";
    listening = false;
    canListen = !!speech() && window.isSecureContext;
    openSheet({ kind: "voice" });
    sheetInput?.focus();
  }
  const voiceDone = (enter: boolean) => () => {
    const text = sheetText.trim();
    closeSheet();
    if (text) typeText(text, enter);
    if (!enter) term?.focus(); // keep typing after the inserted text
  };
  function listen() {
    if (rec) {
      rec.stop();
      return;
    }
    const SR = speech();
    const before = sheetText ? sheetText.replace(/\s*$/, " ") : "";
    const r = (rec = new SR());
    r.lang = navigator.language || "en-US";
    r.interimResults = true;
    r.onresult = (e: any) => {
      let said = "";
      for (let i = 0; i < e.results.length; i++) said += e.results[i][0].transcript;
      sheetText = before + said;
    };
    r.onerror = (e: any) => {
      voiceNote = `Voice stopped (${e.error}). Use the mic on your keyboard instead.`;
    };
    // Ends arrive late: an aborted run must not clear a newer one.
    r.onend = () => {
      if (rec === r) rec = null;
      if (rec === null) listening = false;
    };
    r.start();
    listening = true;
  }

  // Links: "localhost" is rewritten to the address the app reached the
  // computer on (page.html uses the page's own host).
  const rowsFor = (url: string) => linkRows(url, hostOf(link.addr), tsHost);
  function showLink(url: string) {
    term?.blur();
    openSheet({ kind: "link", rows: rowsFor(url) });
  }
  function openLinks() {
    if (!term) return;
    term.blur();
    const rows: LinkRow[] = [];
    for (const url of findLinks(term)) rows.push(...rowsFor(url));
    openSheet({ kind: "links", rows });
  }
  // Fallback for anything the link finder misses: plain, selectable text.
  function openText() {
    if (!term) return;
    const text = bufferLines(term, 400).join("\n").replace(/\s+$/, "");
    openSheet({ kind: "text", text });
    if (sheetEl) sheetEl.scrollTop = sheetEl.scrollHeight;
  }
  // Through the app's opener (the same path every other link in the app takes).
  function follow(e: MouseEvent, href: string) {
    e.preventDefault();
    void openUrl(href);
  }

  // Settings of the quick-action button.
  const POS: [string, string][] = [
    ["br", "Bottom right"],
    ["bl", "Bottom left"],
    ["mr", "Middle right"],
    ["ml", "Middle left"],
  ];
  const SIZE: [string, string][] = [
    ["s", "Small"],
    ["m", "Medium"],
    ["l", "Large"],
  ];
  const EXAMPLES = ["/lavish", "/mr-feedback-review", "", ""];
  let tpl = $state<Template[]>([]);
  function openSettings() {
    term?.blur();
    tpl = Array.from({ length: MAX_TEMPLATES }, (_, i) => {
      const t = prefs.templates[i] || { text: "", run: true };
      return { text: t.text, run: t.run !== false };
    });
    openSheet({ kind: "settings" });
  }
  function setPref(key: "pos" | "size", val: string) {
    prefs[key] = val;
    savePrefs();
  }
  function syncTpl(i: number) {
    prefs.templates[i] = { text: tpl[i].text.trim(), run: tpl[i].run };
    savePrefs();
  }

  // ---- session --------------------------------------------------------------
  /** Show a session: page.html's openSession(), minus the view switching. */
  function show(want: string) {
    const fresh = want !== current;
    current = want;
    if (!term) return;
    try {
      if (fresh) {
        term.reset();
        if (link.online) link.send({ op: "attach", id: want });
        // After the scrollback replay lands, the resize's SIGWINCH makes the
        // TUI redraw itself at phone width.
        sendResize();
      }
      requestAnimationFrame(() => {
        refit();
        term?.focus();
      });
    } catch (e) {
      fail(e);
    }
  }

  function fail(e: unknown) {
    err = `The terminal could not start in this browser: ${(e as Error)?.message ?? e} (tap to hide)`;
    // Don't keep a half-built terminal.
    try {
      term?.dispose();
    } catch {
      /* it never finished */
    }
    term = null;
    fit = null;
  }

  async function initTerm() {
    const [{ Terminal }, { FitAddon }] = await Promise.all([import("@xterm/xterm"), import("@xterm/addon-fit")]);
    await import("@xterm/xterm/css/xterm.css");
    let Webgl: (typeof import("@xterm/addon-webgl"))["WebglAddon"] | null = null;
    try {
      Webgl = (await import("@xterm/addon-webgl")).WebglAddon;
    } catch {
      /* DOM renderer */
    }
    if (destroyed) return;
    const t = new Terminal({
      fontSize: 13,
      fontFamily: "ui-monospace, Menlo, monospace",
      scrollback: 3000,
      cursorBlink: true,
      // Agents mark links with OSC 8, so they can be tapped. xterm's default
      // opens the raw address, and "localhost" then means the phone.
      linkHandler: { activate: (_e, uri) => showLink(uri) },
      theme: xtermTheme(),
    });
    term = t;
    fit = new FitAddon();
    t.loadAddon(fit);
    t.open(termEl);
    // GPU renderer - the DOM renderer chokes on full-screen TUI repaints
    // (every scroll step redraws the whole screen). Graceful fallback.
    try {
      if (Webgl) {
        const gl = new Webgl();
        gl.onContextLoss(() => gl.dispose());
        t.loadAddon(gl);
      }
    } catch {
      /* old WebView -> DOM renderer */
    }
    fit.fit();
    t.onData((d) => {
      if (link.viewOnly) return;
      // Sticky Ctrl from the key bar: next letter becomes a control char.
      if (ctrlArmed && d.length === 1) {
        const c = d.toLowerCase().charCodeAt(0);
        if (c >= 97 && c <= 122) d = String.fromCharCode(c - 96);
        setCtrl(false);
      }
      sendData(d);
    });
    cleanups.push(initTouchScroll(termEl));
  }

  // Follow a change of session while open.
  $effect(() => {
    const want = id;
    untrack(() => {
      if (term && want) show(want);
    });
  });

  onMount(() => {
    const write = (ev: Record<string, any>) => {
      if (ev.id === current && term) term.write(b64ToBytes(ev.data));
    };
    cleanups.push(
      link.on("scrollback", write),
      link.on("output", write),
      // A terminal missed the output while the link was down: start it over
      // from the scrollback replay.
      link.on("open", () => {
        if (current && term) {
          term.reset();
          link.send({ op: "attach", id: current });
          sendResize();
        }
      }),
    );

    // The ring is laid out for the screen it opened on.
    const fold = () => {
      if (radialOpen) closeRadial();
    };
    addEventListener("resize", fold);
    cleanups.push(() => removeEventListener("resize", fold));
    const vv = window.visualViewport;
    if (vv) {
      vv.addEventListener("resize", fold);
      cleanups.push(() => vv.removeEventListener("resize", fold));
    }
    const ro = new ResizeObserver(() => refit());
    ro.observe(termEl);
    cleanups.push(() => ro.disconnect());

    // A touch anywhere but the Paste bubble puts it away.
    const awayFromTip = (e: Event) => {
      if (!tipEl.contains(e.target as Node)) hidePasteTip();
    };
    document.addEventListener("touchstart", awayFromTip, true);
    document.addEventListener("mousedown", awayFromTip, true);
    cleanups.push(() => {
      document.removeEventListener("touchstart", awayFromTip, true);
      document.removeEventListener("mousedown", awayFromTip, true);
    });

    initTerm().then(
      () => {
        if (term && !destroyed) show(untrack(() => id));
      },
      (e) => !destroyed && fail(e),
    );
  });

  onDestroy(() => {
    destroyed = true;
    cleanups.forEach((f) => f());
    clearTimeout(resizeTimer);
    cancelAnimationFrame(wheelRaf);
    closeSheet();
    if (term) {
      term.blur(); // let the keyboard close
      term.dispose();
    }
    term = null;
  });
</script>

<div
  class="viewTerm"
  class:dim={tone === "dim"}
  class:light={tone === "light"}
  style:--fab="{SIZES[prefs.size] || SIZES.m}px"
>
  {#if err}
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="err" onclick={() => (err = "")}>{err}</div>
  {/if}
  <main bind:this={mainEl}>
    <div class="term" bind:this={termEl}></div>
    <button class="pasteTip" class:hide={!tipShown} bind:this={tipEl} style:left="{tipLeft}px" style:top="{tipTop}px" onclick={pasteToTerm}>Paste</button>
    <div class="radial" class:hide={!radialOpen} bind:this={radialEl} use:drag={radialDrag}>
      <div class="radialHint">{hintText}</div>
      {#each ring as it, i (it.k)}
        <div
          class="ri"
          class:tp={!it.icon}
          class:on={i === hover}
          data-k={it.k}
          style:left="{it.x}px"
          style:top="{it.y}px"
          style:transform={it.fold}
          style:opacity={it.fold ? "0" : null}
        >
          {#if it.icon}
            {@html icon(it.icon)}
          {:else}
            {(it.text ?? "").length <= 7 ? it.text : (it.text ?? "").slice(0, 6) + "…"}{#if it.enter}<span class="run">↵</span>{/if}
          {/if}
        </div>
      {/each}
    </div>
    {#if !link.viewOnly}
      <button
        class="fab"
        class:at-b={fabPos[0] !== "m"}
        class:at-m={fabPos[0] === "m"}
        class:at-l={fabPos[1] === "l"}
        class:at-r={fabPos[1] !== "l"}
        class:open={radialOpen}
        aria-label="Quick actions"
        bind:this={fabEl}
        use:drag={fabDrag}>{@html icon("plus")}</button
      >
    {/if}
  </main>
  <div class="keybar">
    {#each KEYS_A as [label, seq] (label)}
      <button use:press={() => sendData(seq)}>{label}</button>
    {/each}
    <button class:armed={ctrlArmed} use:press={() => setCtrl(!ctrlArmed)}>ctrl</button>
    {#each KEYS_B as [label, seq] (label)}
      <button use:press={() => sendData(seq)}>{label}</button>
    {/each}
    <!-- click, not press(): Paste opens a box over the screen, and the click a
         browser sends after a pointerup would land on its shade and close it. -->
    {#if !link.viewOnly}<button onclick={pasteToTerm}>paste</button>{/if}
    <button use:press={() => setFont(-1)}>A−</button>
    <button use:press={() => setFont(1)}>A+</button>
  </div>

  {#if sheet}
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="sheetShade" onclick={closeSheet}></div>
    <div class="sheet" bind:this={sheetEl}>
      <div class="sh-head"><b>{TITLES[sheet.kind]}</b><button onclick={closeSheet}>Done</button></div>
      <div>
        {#if sheet.kind === "paste"}
          <textarea class="field" rows="3" placeholder="Hold here, then tap Paste" bind:this={sheetInput} bind:value={sheetText} onpaste={onPasteBox}></textarea>
          <div class="note">Pasted text goes straight to the terminal, without Enter.</div>
          <div class="btns">
            <button onclick={pasteDone(false)}>Insert</button>
            <button class="primary" onclick={pasteDone(true)}>Send</button>
          </div>
        {:else if sheet.kind === "voice"}
          <textarea class="field" rows="3" placeholder="Speak or type, then Send" bind:this={sheetInput} bind:value={sheetText}></textarea>
          <div class="note">{voiceNote}</div>
          <div class="btns">
            {#if canListen}<button onclick={listen}>{listening ? "Stop" : "Listen"}</button>{/if}
            <button onclick={voiceDone(false)}>Insert</button>
            <button class="primary" onclick={voiceDone(true)}>Send</button>
          </div>
        {:else if sheet.kind === "links" || sheet.kind === "link"}
          {#each sheet.rows as r, i (i)}
            <a class="lk" href={r.href} target="_blank" rel="noopener noreferrer" onclick={(e) => follow(e, r.href)}
              >{r.href}{#if r.note}<small>{r.note}</small>{/if}</a
            >
          {/each}
          {#if sheet.kind === "links"}
            {#if !sheet.rows.length}<div class="note">No links in the recent output.</div>{/if}
            <button class="wide" onclick={openText}>Show output as text</button>
          {/if}
        {:else if sheet.kind === "text"}
          <div class="note">Press and hold to select and copy.</div>
          <pre class="plain">{sheet.text}</pre>
        {:else if sheet.kind === "settings"}
          <div class="h">BUTTON POSITION</div>
          <div class="qseg two">
            {#each POS as [val, label] (val)}
              <button class:on={prefs.pos === val} onclick={() => setPref("pos", val)}>{label}</button>
            {/each}
          </div>
          <div class="h">BUTTON SIZE</div>
          <div class="qseg">
            {#each SIZE as [val, label] (val)}
              <button class:on={prefs.size === val} onclick={() => setPref("size", val)}>{label}</button>
            {/each}
          </div>
          <div class="h">TEMPLATES (UP TO 4)</div>
          {#each tpl as t, i (i)}
            <div class="trow">
              <input
                class="field"
                type="text"
                value={t.text}
                placeholder={EXAMPLES[i]}
                autocapitalize="off"
                autocorrect="off"
                spellcheck={false}
                oninput={(e) => {
                  tpl[i].text = e.currentTarget.value;
                  syncTpl(i);
                }}
              />
              <label
                ><input
                  type="checkbox"
                  checked={t.run}
                  onchange={(e) => {
                    tpl[i].run = e.currentTarget.checked;
                    syncTpl(i);
                  }}
                />Enter</label
              >
            </div>
          {/each}
          <div class="note">Enter on: the command runs right away. Off: it is typed so you can add to it. Saved in this browser, for this address.</div>
        {/if}
      </div>
    </div>
  {/if}
</div>

<style>
  /* page.html: * { margin: 0 } (first, so the rules below win over it) */
  .viewTerm * {
    margin: 0;
  }

  /* Colours: Dark is page.html's palette exactly; Dimmed and Light are the
     app's matching theme tokens. */
  .viewTerm {
    --pt-bg: #0d1117;
    --pt-text: #e6edf3;
    --pt-border: #30363d;
    --pt-key: #21262d;
    --pt-key-active: #30363d;
    --pt-armed-bg: #1c4f9c;
    --pt-armed-border: #58a6ff;
    --pt-armed-text: #e6edf3;
    --pt-elev: #161b22;
    --pt-muted: #8d96a0;
    --pt-link: #58a6ff;
    --pt-ri-border: #3d444d;
    --pt-ri-on-bg: #3a2112;
    --pt-ri-on-border: #ff8a2b;
    --pt-shade: rgba(1, 4, 9, 0.55);
    --pt-shadow: rgba(0, 0, 0, 0.5);
    --pt-shadow-strong: rgba(0, 0, 0, 0.55);
    --pt-primary-bg: #238636;
    --pt-primary-border: #2ea043;
    --pt-primary-text: #e6edf3;
    --pt-err-bg: #3d1d1d;
    --pt-err-border: #f85149;
    --pt-err-text: #ffb4ac;
  }
  .viewTerm.dim {
    --pt-bg: #22272e;
    --pt-text: #adbac7;
    --pt-border: #444c56;
    --pt-key: #373e47;
    --pt-key-active: #444c56;
    --pt-armed-bg: #316dca;
    --pt-armed-border: #539bf5;
    --pt-armed-text: #cdd9e5;
    --pt-elev: #2d333b;
    --pt-muted: #768390;
    --pt-link: #539bf5;
    --pt-ri-border: #545d68;
    --pt-ri-on-bg: #4d2d18;
    --pt-ri-on-border: #f69d50;
    --pt-shade: rgba(28, 33, 40, 0.6);
    --pt-shadow: rgba(1, 4, 9, 0.4);
    --pt-shadow-strong: rgba(1, 4, 9, 0.45);
    --pt-primary-bg: #347d39;
    --pt-primary-border: #46954a;
    --pt-primary-text: #ffffff;
    --pt-err-bg: #3f2629;
    --pt-err-border: #e5534b;
    --pt-err-text: #f69d99;
  }
  .viewTerm.light {
    --pt-bg: #ffffff;
    --pt-text: #1f2328;
    --pt-border: #d0d7de;
    --pt-key: #f6f8fa;
    --pt-key-active: #eaeef2;
    --pt-armed-bg: #ddf4ff;
    --pt-armed-border: #0969da;
    --pt-armed-text: #0969da;
    --pt-elev: #f6f8fa;
    --pt-muted: #656d76;
    --pt-link: #0969da;
    --pt-ri-border: #d0d7de;
    --pt-ri-on-bg: #fff1e5;
    --pt-ri-on-border: #fb8f44;
    --pt-shade: rgba(31, 35, 40, 0.4);
    --pt-shadow: rgba(31, 35, 40, 0.15);
    --pt-shadow-strong: rgba(31, 35, 40, 0.2);
    --pt-primary-bg: #1f883d;
    --pt-primary-border: #1a7f37;
    --pt-primary-text: #ffffff;
    --pt-err-bg: #ffebe9;
    --pt-err-border: #cf222e;
    --pt-err-text: #82071e;
  }

  /* ---- terminal (page 2) ---- */
  .viewTerm {
    flex: 1;
    height: 100%;
    min-height: 0;
    display: flex;
    flex-direction: column;
    position: relative;
    background: var(--pt-bg);
    color: var(--pt-text);
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
    overscroll-behavior: none;
    touch-action: manipulation;
  }
  /* The app's buttons dip and ease on press; page.html's don't. */
  .viewTerm button {
    transition: none;
  }
  .viewTerm button:not(:disabled):active {
    filter: none;
  }
  main {
    flex: 1;
    min-height: 0;
    padding: 6px 4px 8px 8px;
    position: relative;
  }
  .term {
    height: 100%;
  }
  /* Terminal key bar - phone keyboards have no Esc/arrows, TUIs need them */
  .keybar {
    display: flex;
    padding: 6px 8px;
    flex-shrink: 0;
    border-top: 1px solid var(--pt-border);
    overflow-x: auto;
    -webkit-overflow-scrolling: touch;
  }
  .keybar button {
    min-width: 44px;
    padding: 8px 10px;
    border-radius: 7px;
    border: 1px solid var(--pt-border);
    background: var(--pt-key);
    color: var(--pt-text);
    font-size: 13px;
    font-family: ui-monospace, Menlo, monospace;
    flex-shrink: 0;
    touch-action: manipulation;
  }
  .keybar button + button {
    margin-left: 6px;
  }
  .keybar button:active {
    background: var(--pt-key-active);
  }
  .keybar button.armed {
    background: var(--pt-armed-bg);
    border-color: var(--pt-armed-border);
    color: var(--pt-armed-text);
  }

  /* ---- quick actions: floating button, its radial menu, bottom sheets ---- */
  .hide {
    display: none !important;
  }
  .pasteTip {
    position: absolute;
    z-index: 5;
    padding: 9px 18px;
    border-radius: 10px;
    border: 1px solid var(--pt-border);
    background: var(--pt-key);
    color: var(--pt-text);
    font-size: 15px;
    font-family: inherit;
    box-shadow: 0 6px 18px var(--pt-shadow-strong);
    touch-action: manipulation;
  }
  .pasteTip:active {
    background: var(--pt-key-active);
  }
  .err {
    padding: 8px 12px;
    flex-shrink: 0;
    cursor: pointer;
    background: var(--pt-err-bg);
    border-bottom: 1px solid var(--pt-err-border);
    color: var(--pt-err-text);
    font-size: 12.5px;
  }
  /* Playdown orange (the logo's #f83800 to #f87810), with a lit gradient rim. */
  .fab {
    position: absolute;
    z-index: 7;
    width: var(--fab);
    height: var(--fab);
    padding: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: 50%;
    border: 3px solid transparent;
    color: #fff;
    background:
      radial-gradient(circle at 34% 28%, #ff9a3c, #f85a00 58%, #e03c00) padding-box,
      linear-gradient(145deg, #ffe0a8, #ff7a1a 45%, #a82600) border-box;
    box-shadow:
      0 6px 18px rgba(248, 72, 0, 0.45),
      0 2px 6px rgba(0, 0, 0, 0.45);
    touch-action: none;
    -webkit-tap-highlight-color: transparent;
  }
  .fab.open {
    box-shadow:
      0 0 0 7px rgba(248, 90, 0, 0.2),
      0 6px 18px rgba(248, 72, 0, 0.5);
  }
  .fab :global(svg) {
    width: 44%;
    height: 44%;
    transition: transform 0.15s;
  }
  .fab.open :global(svg) {
    transform: rotate(45deg);
  }
  .at-r {
    right: 14px;
  }
  .at-l {
    left: 14px;
  }
  .fab.at-b {
    bottom: 14px;
  }
  .fab.at-m {
    top: 50%;
    margin-top: calc(var(--fab) / -2);
  }
  .radial {
    position: absolute;
    top: 0;
    right: 0;
    bottom: 0;
    left: 0;
    z-index: 6;
    background: var(--pt-shade);
    touch-action: none;
  }
  .radialHint {
    position: absolute;
    left: 50%;
    top: 14px;
    max-width: calc(100% - 28px);
    -webkit-transform: translateX(-50%);
    transform: translateX(-50%);
    padding: 7px 14px;
    border-radius: 999px;
    background: var(--pt-elev);
    border: 1px solid var(--pt-border);
    color: var(--pt-text);
    font-size: 13px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    box-shadow: 0 4px 12px var(--pt-shadow);
  }
  .ri {
    position: absolute;
    width: 48px;
    height: 48px;
    margin: -24px 0 0 -24px;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: 50%;
    background: var(--pt-key);
    border: 1px solid var(--pt-ri-border);
    color: var(--pt-text);
    box-shadow: 0 4px 12px var(--pt-shadow);
    transition:
      transform 0.18s ease-out,
      opacity 0.18s,
      border-color 0.1s,
      background 0.1s;
  }
  .ri :global(svg) {
    width: 22px;
    height: 22px;
  }
  .ri.tp {
    width: 56px;
    height: 56px;
    margin: -28px 0 0 -28px;
    font:
      600 10.5px ui-monospace,
      Menlo,
      monospace;
  }
  .ri .run {
    position: absolute;
    top: -3px;
    right: -3px;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    background: #f85a00;
    color: #fff;
    font-size: 11px;
    line-height: 18px;
    text-align: center;
  }
  .ri.on {
    transform: scale(1.18);
    background: var(--pt-ri-on-bg);
    border-color: var(--pt-ri-on-border);
  }
  @media (prefers-reduced-motion: reduce) {
    .ri,
    .fab :global(svg) {
      transition: none;
    }
  }

  .sheetShade {
    position: absolute;
    top: 0;
    right: 0;
    bottom: 0;
    left: 0;
    z-index: 9;
    background: var(--pt-shade);
    cursor: pointer;
  }
  .sheet {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    z-index: 10;
    max-height: 85%;
    overflow-y: auto;
    -webkit-overflow-scrolling: touch;
    background: var(--pt-elev);
    border-top: 1px solid var(--pt-border);
    border-radius: 16px 16px 0 0;
    padding: 14px 14px calc(14px + env(safe-area-inset-bottom));
  }
  .sh-head {
    display: flex;
    align-items: center;
    margin-bottom: 12px;
  }
  .sh-head b {
    font-size: 15px;
  }
  .sh-head button {
    margin-left: auto;
    padding: 4px;
    background: none;
    border: none;
    color: var(--pt-link);
    font-size: 15px;
    font-weight: 600;
    font-family: inherit;
  }
  .h {
    color: var(--pt-muted);
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.08em;
    margin: 16px 2px 8px;
  }
  .qseg {
    display: flex;
    flex-wrap: wrap;
    margin-right: -6px;
  }
  .qseg button {
    flex: 1 1 28%;
    margin: 0 6px 6px 0;
    padding: 10px 6px;
    border-radius: 9px;
    border: 1px solid var(--pt-border);
    background: var(--pt-key);
    color: var(--pt-text);
    font-size: 13px;
    font-family: inherit;
  }
  .qseg.two button {
    flex-basis: 40%;
  }
  .qseg button.on {
    background: var(--pt-armed-bg);
    border-color: var(--pt-armed-border);
    color: var(--pt-armed-text);
  }
  .field {
    width: 100%;
    padding: 10px 11px;
    border-radius: 9px;
    border: 1px solid var(--pt-border);
    background: var(--pt-bg);
    color: var(--pt-text);
    font:
      16px ui-monospace,
      Menlo,
      monospace;
  }
  textarea.field {
    resize: none;
    font-family: inherit;
  }
  .trow {
    display: flex;
    align-items: center;
    margin-bottom: 8px;
  }
  .trow .field {
    flex: 1;
    min-width: 0;
  }
  .trow label {
    display: flex;
    align-items: center;
    margin-left: 10px;
    color: var(--pt-muted);
    font-size: 13px;
    white-space: nowrap;
  }
  .trow input[type="checkbox"] {
    width: 18px;
    height: 18px;
    margin-right: 5px;
  }
  .btns {
    display: flex;
    margin-top: 10px;
  }
  .btns button,
  .wide {
    flex: 1;
    padding: 12px;
    border-radius: 10px;
    border: 1px solid var(--pt-border);
    background: var(--pt-key);
    color: var(--pt-text);
    font-size: 15px;
    font-weight: 600;
    font-family: inherit;
  }
  .btns button + button {
    margin-left: 8px;
  }
  .btns .primary {
    background: var(--pt-primary-bg);
    border-color: var(--pt-primary-border);
    color: var(--pt-primary-text);
  }
  .wide {
    display: block;
    width: 100%;
    margin-top: 4px;
    font-size: 14px;
    color: var(--pt-muted);
  }
  /* page.html styles .note twice (the sheet rule, then the chat rule that
     also matches here and wins): this is what the sheet shows. */
  .note {
    margin: 0 0 8px;
    padding: 7px 10px;
    border-radius: 8px;
    font-size: 13px;
    line-height: 1.4;
    background: var(--pt-elev);
    border: 1px solid var(--pt-border);
    color: var(--pt-muted);
    white-space: pre-wrap;
    word-break: break-word;
    overflow-wrap: anywhere;
  }
  .lk {
    display: block;
    padding: 11px 12px;
    margin-bottom: 8px;
    border-radius: 9px;
    border: 1px solid var(--pt-border);
    background: var(--pt-key);
    color: var(--pt-link);
    text-decoration: none;
    font:
      12.5px ui-monospace,
      Menlo,
      monospace;
    word-break: break-all;
  }
  .lk small {
    display: block;
    margin-top: 5px;
    color: var(--pt-muted);
    font:
      12px -apple-system,
      sans-serif;
    word-break: normal;
  }
  .plain {
    white-space: pre-wrap;
    word-break: break-all;
    color: var(--pt-text);
    font:
      12px ui-monospace,
      Menlo,
      monospace;
    -webkit-user-select: text;
    user-select: text;
  }
</style>
