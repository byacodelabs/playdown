// Touch helpers ported 1:1 from playdown-remote's phone page (page.html:
// press() and drag()). Svelte actions here, so the listeners go away with the
// element. They are added by hand, not as `on…` attributes: Svelte makes
// touchstart/touchmove passive, and these need preventDefault.

export type Pt = { clientX: number; clientY: number };

/** A tap that keeps focus on the terminal (a click would close the soft
 *  keyboard). It acts on release and only if the finger didn't travel, so
 *  dragging to scroll the key bar doesn't fire what it started on. */
export function press(node: HTMLElement, fn: () => void) {
  let x = 0,
    y = 0,
    armed = false;
  let run = fn;
  const near = (p: Pt) => Math.abs(p.clientX - x) + Math.abs(p.clientY - y) <= 10;
  const down = (e: PointerEvent) => {
    e.preventDefault();
    x = e.clientX;
    y = e.clientY;
    armed = true;
  };
  const up = (e: PointerEvent) => {
    if (armed && near(e)) run();
    armed = false;
  };
  const cancel = () => (armed = false); // a scroll took over
  node.addEventListener("pointerdown", down);
  node.addEventListener("pointerup", up);
  node.addEventListener("pointercancel", cancel);
  return {
    update(f: () => void) {
      run = f;
    },
    destroy() {
      node.removeEventListener("pointerdown", down);
      node.removeEventListener("pointerup", up);
      node.removeEventListener("pointercancel", cancel);
    },
  };
}

export interface DragHandlers {
  down(p: Pt): void;
  move(p: Pt): void;
  up(p: Pt | null): void;
}

/** Press, slide and release on one element. Touch: the finger stays with the
 *  element it started on. preventDefault keeps focus (and the keyboard) on the
 *  terminal and stops the copied mouse events, so the mouse listeners only
 *  hear a real mouse or pen. */
export function drag(node: HTMLElement, on: DragHandlers) {
  let h = on;
  const pt = (e: TouchEvent): Pt => e.changedTouches[0];
  const ts = (e: TouchEvent) => {
    e.preventDefault();
    h.down(pt(e));
  };
  const tm = (e: TouchEvent) => {
    e.preventDefault();
    h.move(pt(e));
  };
  const te = (e: TouchEvent) => {
    e.preventDefault();
    h.up(pt(e));
  };
  const tc = () => h.up(null);
  let active = false;
  const md = (e: MouseEvent) => {
    e.preventDefault();
    active = true;
    h.down(e);
  };
  const mm = (e: MouseEvent) => {
    if (active) h.move(e);
  };
  const mu = (e: MouseEvent) => {
    if (active) {
      active = false;
      h.up(e);
    }
  };
  node.addEventListener("touchstart", ts, { passive: false });
  node.addEventListener("touchmove", tm, { passive: false });
  node.addEventListener("touchend", te);
  node.addEventListener("touchcancel", tc);
  node.addEventListener("mousedown", md);
  addEventListener("mousemove", mm);
  addEventListener("mouseup", mu);
  return {
    update(n: DragHandlers) {
      h = n;
    },
    destroy() {
      node.removeEventListener("touchstart", ts);
      node.removeEventListener("touchmove", tm);
      node.removeEventListener("touchend", te);
      node.removeEventListener("touchcancel", tc);
      node.removeEventListener("mousedown", md);
      removeEventListener("mousemove", mm);
      removeEventListener("mouseup", mu);
    },
  };
}
