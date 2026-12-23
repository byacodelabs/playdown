// Android's Back key goes through the WebView's history. Each "deeper" screen
// (a project, a session, a settings sheet) pushes a history entry; Back pops
// it and runs that layer's `close`. With no layers left Back leaves the app.

interface Layer {
  id: number;
  close: () => void;
}
const layers: Layer[] = [];
let next = 0;
let ignore = 0;

/** Register a layer. Returns `release`, which the UI calls when it closes the
 *  layer itself (a Close button): it drops the history entry without running
 *  `close`. */
export function pushLayer(close: () => void): () => void {
  const id = ++next;
  layers.push({ id, close });
  history.pushState({ pd: id }, "");
  return () => {
    const i = layers.findIndex((l) => l.id === id);
    if (i < 0) return;
    const above = layers.length - 1 - i;
    layers.splice(i, 1);
    // Only the top entry can be popped without disturbing the ones above it.
    if (above === 0) {
      ignore++;
      history.back();
    }
  };
}

/** Forget every layer and drop their history entries (a jump to Home). */
export function unwind() {
  const k = layers.length;
  if (!k) return;
  layers.length = 0;
  ignore++;
  history.go(-k);
}

if (typeof window !== "undefined") {
  window.addEventListener("popstate", () => {
    if (ignore > 0) {
      ignore--;
      return;
    }
    layers.pop()?.close();
  });
}
