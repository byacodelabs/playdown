// Pull-to-refresh for touch lists: drag down from the top of a list (already
// scrolled to its top) and let go past the mark to run `refresh`.
//
//   <div use:pullRefresh={() => workspace.refresh()}>…</div>
//
// Only engages when every scrollable box between the finger and `node` is at
// its top, so scrolling a list back up never refreshes by accident.

const MARK = 70; // px of pull that counts

function atTop(from: EventTarget | null, node: HTMLElement): boolean {
  for (let el = from as HTMLElement | null; el && el !== node.parentElement; el = el.parentElement) {
    if (el.scrollTop > 0) return false;
  }
  return (document.scrollingElement?.scrollTop ?? 0) === 0;
}

export function pullRefresh(node: HTMLElement, refresh: () => unknown) {
  let run = refresh;
  let startY = 0;
  let startX = 0;
  let dy = 0;
  let armed = false;
  let busy = false;
  const tip = document.createElement("div");
  tip.setAttribute("role", "status");
  tip.style.cssText =
    "position:fixed;z-index:1500;transform:translateX(-50%);padding:6px 12px;border-radius:999px;" +
    "font-size:13px;pointer-events:none;opacity:0;transition:opacity .15s;" +
    "background:var(--bg-elev,#161b22);color:var(--text,#e6edf3);border:1px solid var(--border,#30363d)";

  const show = (text: string, opacity: number) => {
    // A `display: contents` wrapper has no box of its own: use its child's.
    let r = node.getBoundingClientRect();
    if (!r.width && node.firstElementChild) r = node.firstElementChild.getBoundingClientRect();
    tip.textContent = text;
    tip.style.left = `${r.left + r.width / 2}px`;
    tip.style.top = `${r.top + 8 + Math.min(dy, MARK * 1.5) / 3}px`;
    tip.style.opacity = String(opacity);
    if (!tip.isConnected) document.body.append(tip);
  };
  const hide = () => {
    tip.style.opacity = "0";
    setTimeout(() => !busy && tip.remove(), 200);
  };

  const onStart = (e: TouchEvent) => {
    if (busy || e.touches.length !== 1) return;
    armed = atTop(e.target, node);
    startY = e.touches[0].clientY;
    startX = e.touches[0].clientX;
    dy = 0;
  };
  const onMove = (e: TouchEvent) => {
    if (!armed || busy) return;
    dy = e.touches[0].clientY - startY;
    // A sideways swipe or a push up is not a pull.
    if (dy <= 0 || Math.abs(e.touches[0].clientX - startX) > dy) {
      if (tip.isConnected) hide();
      return;
    }
    if (dy > 12) show(dy >= MARK ? "Release to refresh" : "Pull to refresh", Math.min(1, dy / MARK));
  };
  const onEnd = async () => {
    if (!armed || busy) return;
    armed = false;
    if (dy < MARK) return hide();
    busy = true;
    show("Refreshing…", 1);
    const t0 = Date.now();
    try {
      await run();
    } finally {
      // Long enough to be seen, even when the answer is instant.
      await new Promise((r) => setTimeout(r, Math.max(0, 500 - (Date.now() - t0))));
      busy = false;
      dy = 0;
      hide();
    }
  };

  node.addEventListener("touchstart", onStart, { passive: true });
  node.addEventListener("touchmove", onMove, { passive: true });
  node.addEventListener("touchend", onEnd);
  node.addEventListener("touchcancel", onEnd);
  return {
    update(next: () => unknown) {
      run = next;
    },
    destroy() {
      node.removeEventListener("touchstart", onStart);
      node.removeEventListener("touchmove", onMove);
      node.removeEventListener("touchend", onEnd);
      node.removeEventListener("touchcancel", onEnd);
      tip.remove();
    },
  };
}
