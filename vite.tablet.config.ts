// Build of the Playdown UI for the Android tablet app (mobile/). Same Svelte
// components as the desktop; only the Tauri imports are swapped for stand-ins
// that talk to the computer through playdown-remote (src/remote/).
import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { fileURLToPath } from "node:url";

const r = (p: string) => fileURLToPath(new URL(p, import.meta.url));

export default defineConfig({
  plugins: [svelte()],
  root: r("./src/tablet"),
  base: "./",
  clearScreen: false,
  server: { port: 1430, strictPort: true },
  resolve: {
    alias: [
      // The real Tauri core, for the one place that needs it (the WebSocket plugin).
      { find: "@real-tauri/core", replacement: r("./node_modules/@tauri-apps/api/core.js") },
      { find: "@real-tauri/event", replacement: r("./node_modules/@tauri-apps/api/event.js") },
      { find: "@tauri-apps/api/core", replacement: r("./src/remote/core.ts") },
      { find: "@tauri-apps/api/event", replacement: r("./src/remote/event.ts") },
      { find: "@tauri-apps/api/window", replacement: r("./src/remote/stubs/window.ts") },
      { find: "@tauri-apps/api/webview", replacement: r("./src/remote/stubs/window.ts") },
      { find: "@tauri-apps/api/webviewWindow", replacement: r("./src/remote/stubs/window.ts") },
      { find: "@tauri-apps/api/path", replacement: r("./src/remote/stubs/path.ts") },
      { find: "@tauri-apps/plugin-store", replacement: r("./src/remote/store.ts") },
      { find: "@tauri-apps/plugin-dialog", replacement: r("./src/remote/stubs/dialog.ts") },
      { find: "@tauri-apps/plugin-opener", replacement: r("./src/remote/stubs/opener.ts") },
      { find: "@tauri-apps/plugin-notification", replacement: r("./src/remote/stubs/notification.ts") },
      { find: "@tauri-apps/plugin-clipboard-manager", replacement: r("./src/remote/stubs/clipboard.ts") },
    ],
  },
  build: {
    target: "esnext",
    outDir: r("./dist-tablet"),
    emptyOutDir: true,
    chunkSizeWarningLimit: 2500,
  },
});
