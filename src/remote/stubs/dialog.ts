// Stand-in for the dialog plugin. No native file picker on the tablet (folders
// are chosen in the app); messages are a small in-page modal.

export async function open(): Promise<null> {
  return null;
}

interface MessageOptions {
  title?: string;
  kind?: string;
  buttons?: { yes?: string; no?: string; cancel?: string; ok?: string } | string;
}

/** A modal with the requested buttons; resolves with the label of the one pressed. */
export function message(text: string, opts: MessageOptions = {}): Promise<string> {
  const b = typeof opts.buttons === "object" && opts.buttons ? opts.buttons : {};
  const labels = [b.yes, b.no, b.cancel].filter((x): x is string => !!x);
  if (labels.length === 0) labels.push(b.ok ?? "OK");
  return new Promise((resolve) => {
    const veil = document.createElement("div");
    veil.setAttribute("role", "dialog");
    veil.style.cssText =
      "position:fixed;inset:0;z-index:2000;display:flex;align-items:center;justify-content:center;background:rgba(0,0,0,.55)";
    const card = document.createElement("div");
    card.style.cssText =
      "max-width:460px;margin:16px;padding:18px;border-radius:10px;background:var(--bg-elev,#161b22);color:var(--text,#e6edf3);border:1px solid var(--border,#30363d);font-size:14px";
    if (opts.title) {
      const h = document.createElement("div");
      h.textContent = opts.title;
      h.style.cssText = "font-weight:600;margin-bottom:8px";
      card.append(h);
    }
    const p = document.createElement("div");
    p.textContent = text; // text, never HTML
    p.style.cssText = "white-space:pre-wrap;margin-bottom:14px";
    card.append(p);
    const row = document.createElement("div");
    row.style.cssText = "display:flex;gap:8px;justify-content:flex-end;flex-wrap:wrap";
    for (const label of labels) {
      const btn = document.createElement("button");
      btn.textContent = label;
      btn.style.cssText = "min-height:44px;padding:8px 14px";
      btn.onclick = () => {
        veil.remove();
        resolve(label);
      };
      row.append(btn);
    }
    card.append(row);
    veil.append(card);
    document.body.append(veil);
  });
}

export async function ask(m: string): Promise<boolean> {
  return window.confirm(m);
}

export async function confirm(m: string): Promise<boolean> {
  return window.confirm(m);
}
