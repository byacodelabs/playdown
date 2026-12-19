import js from "@eslint/js";
import { defineConfig } from "eslint/config";
import globals from "globals";
import tseslint from "typescript-eslint";
import svelte from "eslint-plugin-svelte";
import svelteConfig from "./svelte.config.js";

export default defineConfig(
  {
    // Rust homes (src-tauri/, server/) and build output are not web code.
    ignores: ["dist/", "src-tauri/", "server/"],
  },
  js.configs.recommended,
  tseslint.configs.recommended,
  svelte.configs.recommended,
  {
    languageOptions: {
      // browser for the app, node for the vite/svelte/eslint config files.
      globals: { ...globals.browser, ...globals.node },
      parserOptions: {
        extraFileExtensions: [".svelte"],
      },
    },
  },
  {
    // Script blocks inside components and runes stores, parsed as TypeScript.
    files: ["**/*.svelte", "**/*.svelte.ts", "**/*.svelte.js"],
    languageOptions: {
      parserOptions: {
        parser: tseslint.parser,
        svelteConfig,
      },
    },
  },
  {
    // Runs in the AudioWorkletGlobalScope, not the window: its globals are
    // not in `globals.browser`.
    files: ["src/lib/voice/capture-worklet.js"],
    languageOptions: {
      globals: {
        AudioWorkletProcessor: "readonly",
        registerProcessor: "readonly",
        sampleRate: "readonly",
        currentFrame: "readonly",
        currentTime: "readonly",
      },
    },
  },
  {
    rules: {
      // Plain Map/Set/Date are used deliberately for local, non-reactive
      // accumulators (built inside a method or $derived.by and never exposed
      // as reactive state). The rule fires on those too, so it is off.
      "svelte/prefer-svelte-reactivity": "off",
    },
  },
);
