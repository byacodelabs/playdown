import { invoke } from "@tauri-apps/api/core";
import { settings } from "./settings.svelte";
import { terminal } from "./terminal.svelte";
import { ui } from "./ui.svelte";
import { IS_MAC, keymap } from "./keymap.svelte";
import { Recorder } from "../voice/recorder";
import { resample, peakLevel, encodeWav, SPEECH_LEVEL, TARGET_RATE } from "../voice/wav";

export type VoiceState = "idle" | "starting" | "recording" | "transcribing";

/** Released faster than this = a tap: keep recording until the next tap. */
const TAP_MS = 250;
/** Right Option must be held this long, alone, before the microphone opens:
 *  Option + a key (a special character or a shortcut) never starts a clip. */
const HOLD_DELAY = 150;
/** Hold-to-talk clips shorter than this are a slip of the finger. */
const MIN_SECS = 0.4;
const MAX_SECS = 120;
/** How long the system may take to open the microphone (the first time it
 *  also asks for permission) before the attempt is dropped. */
const START_TIMEOUT = 15_000;
const KEY = "AltRight";
const MODIFIERS = ["Alt", "Shift", "Control", "Meta"];

/** Where the text goes: the text field that had focus when recording
 *  started, or else the active terminal. */
type Target = HTMLInputElement | HTMLTextAreaElement | null;

function captureTarget(): Target {
  const el = document.activeElement;
  if (el instanceof HTMLTextAreaElement && !el.classList.contains("xterm-helper-textarea")) return el;
  if (el instanceof HTMLInputElement && ["text", "search", ""].includes(el.type)) return el;
  return null;
}

function insertInto(el: HTMLInputElement | HTMLTextAreaElement, text: string) {
  const start = el.selectionStart ?? el.value.length;
  const end = el.selectionEnd ?? start;
  const before = el.value.slice(0, start);
  const pad = before && !/\s$/.test(before) ? " " : "";
  el.setRangeText(pad + text, start, end, "end");
  // Svelte's bind:value listens for input events.
  el.dispatchEvent(new Event("input", { bubbles: true }));
  el.focus();
}

function micError(e: unknown): string {
  const name = (e as { name?: string })?.name ?? "";
  if (name === "NotAllowedError") return "Microphone blocked: allow Playdown in System Settings > Privacy & Security > Microphone";
  if (name === "NotFoundError") return "No microphone found";
  if ((e as Error)?.message === "no-mic-api") return "Microphone not available in this window";
  return `Microphone failed: ${String(e)}`;
}

/** Voice input: hold right Option (or the custom shortcut) to talk, or tap it
 *  to start and tap again to stop; the text is pasted where the cursor was,
 *  never sent with Enter. */
class Voice {
  state = $state<VoiceState>("idle");
  level = $state(0);
  seconds = $state(0);

  private rec: Recorder | null = null;
  private mode: "hold" | "tap" = "hold";
  private target: Target = null;
  /** Physical key whose release ends a hold-to-talk clip ("" = none). */
  private holdCode = "";
  private downAt = 0;
  /** Key whose next keyup belongs to a press already handled. */
  private swallowUp = "";
  private pending: ReturnType<typeof setTimeout> | undefined;
  private stopWanted = false;
  private ticker: ReturnType<typeof setInterval> | undefined;

  get enabled(): boolean {
    return IS_MAC && settings.voiceEnabled && !!settings.voiceModel;
  }

  private get active(): boolean {
    return this.state === "starting" || this.state === "recording";
  }

  /** Window-level listeners, capture phase, so the keys work from the editor,
   *  the terminal and form fields alike. Returns the remover. */
  install(): () => void {
    const down = (e: KeyboardEvent) => this.onKeyDown(e);
    const up = (e: KeyboardEvent) => this.onKeyUp(e);
    const blur = () => {
      this.clearPending();
      this.cancel();
    };
    window.addEventListener("keydown", down, true);
    window.addEventListener("keyup", up, true);
    window.addEventListener("blur", blur);
    return () => {
      window.removeEventListener("keydown", down, true);
      window.removeEventListener("keyup", up, true);
      window.removeEventListener("blur", blur);
      blur();
    };
  }

  /** Command palette: start (as a tap) or stop. */
  toggle() {
    if (!this.enabled) {
      ui.flash("Voice input is off: Settings > Terminal > Voice input");
      return;
    }
    if (this.state === "idle") this.startClip("tap", "");
    else if (this.active) void this.finish();
  }

  private startClip(mode: "hold" | "tap", code: string) {
    this.mode = mode;
    this.holdCode = mode === "hold" ? code : "";
    void this.begin();
  }

  private clearPending() {
    clearTimeout(this.pending);
    this.pending = undefined;
  }

  /** A press of the voice shortcut (right Option or the custom one). */
  private press(code: string) {
    if (this.state === "transcribing") return;
    if (this.active) {
      if (this.mode === "hold" && this.holdCode === KEY && code !== KEY) {
        // Right Option was already held when the custom shortcut came: the
        // shortcut's keys now own the clip.
        this.holdCode = code;
        return;
      }
      // Second press ends a tap clip.
      this.swallowUp = code;
      void this.finish();
      return;
    }
    this.downAt = performance.now();
    this.startClip("hold", code);
  }

  private onKeyDown(e: KeyboardEvent) {
    if (!this.enabled) return;
    // Custom shortcut (Settings > Shortcuts): hold to talk or tap, like right
    // Option. Handled here so neither the terminal nor the app sees it.
    if (!e.repeat && keymap.match(e) === "toggleVoice") {
      e.preventDefault();
      e.stopImmediatePropagation();
      this.clearPending();
      // Right Option, still held, already ended a clip: this key is part of
      // the same press, not a new one.
      if (this.swallowUp !== KEY) this.press(e.code);
      return;
    }
    if (e.code === KEY) {
      if (e.repeat) return;
      if (this.active || this.state === "transcribing") {
        this.press(KEY);
        return;
      }
      this.downAt = performance.now();
      this.pending = setTimeout(() => {
        this.pending = undefined;
        this.startClip("hold", KEY);
      }, HOLD_DELAY);
      return;
    }
    if (this.pending) {
      // Option was a modifier for this key.
      this.clearPending();
      return;
    }
    if (!this.active) return;
    if (e.key === "Escape" || (this.mode === "hold" && !MODIFIERS.includes(e.key))) {
      // Esc cancels; typing during a hold means the keys were for something else.
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
      }
      this.cancel();
    }
  }

  private onKeyUp(e: KeyboardEvent) {
    if (e.code === KEY && this.pending) {
      // Released before the microphone opened: a tap.
      this.clearPending();
      this.startClip("tap", "");
      return;
    }
    if (this.swallowUp && e.code === this.swallowUp) {
      this.swallowUp = "";
      return;
    }
    if (!this.holdCode || this.mode !== "hold" || !this.active) return;
    // The clip's key, or for a custom shortcut any of its keys (the modifier
    // may be let go first).
    if (e.code !== this.holdCode && !(this.holdCode !== KEY && MODIFIERS.includes(e.key))) return;
    this.holdCode = "";
    if (performance.now() - this.downAt < TAP_MS) {
      this.mode = "tap";
      return;
    }
    void this.finish();
  }

  private async begin() {
    this.target = captureTarget();
    this.state = "starting";
    this.stopWanted = false;
    this.seconds = 0;
    this.level = 0;
    const rec = new Recorder();
    this.rec = rec;
    rec.onLevel = (v) => (this.level = v);
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      await Promise.race([
        rec.start(),
        new Promise((_, reject) => {
          timer = setTimeout(() => reject(new Error("timeout")), START_TIMEOUT);
        }),
      ]);
    } catch (e) {
      rec.close();
      if (this.rec === rec) {
        this.rec = null;
        this.state = "idle";
        this.holdCode = "";
        ui.flash((e as Error)?.message === "timeout" ? "The microphone did not start: try again" : micError(e));
      }
      return;
    } finally {
      clearTimeout(timer);
    }
    if (this.rec !== rec) {
      // Cancelled while the microphone was opening.
      rec.close();
      return;
    }
    this.state = "recording";
    this.ticker = setInterval(() => {
      this.seconds = rec.seconds;
      if (rec.seconds >= MAX_SECS) void this.finish();
    }, 200);
    if (this.stopWanted) void this.finish();
  }

  /** Stop recording and drop the clip. */
  cancel() {
    if (!this.active) return;
    this.holdCode = "";
    clearInterval(this.ticker);
    this.rec?.close();
    this.rec = null;
    this.state = "idle";
    this.level = 0;
  }

  private async finish() {
    if (this.state === "starting") {
      this.stopWanted = true;
      return;
    }
    if (this.state !== "recording" || !this.rec) return;
    this.holdCode = "";
    const rec = this.rec;
    this.rec = null;
    clearInterval(this.ticker);
    this.state = "transcribing";
    this.level = 0;
    try {
      const { samples, rate } = await rec.stop();
      const pcm = resample(samples, rate, TARGET_RATE);
      if (pcm.length / TARGET_RATE < MIN_SECS) return;
      if (peakLevel(pcm) < SPEECH_LEVEL) {
        ui.flash("No speech heard", "ok", 2000);
        return;
      }
      const text = await invoke<string>("voice_transcribe", encodeWav(pcm), {
        headers: { "x-model": settings.voiceModel, "x-lang": settings.voiceLang },
      });
      this.deliver(text.trim());
    } catch (e) {
      ui.flash(`Voice input failed: ${String(e)}`);
    } finally {
      this.state = "idle";
    }
  }

  private deliver(text: string) {
    if (!text) {
      ui.flash("No speech recognized", "ok", 2000);
      return;
    }
    const t = this.target;
    this.target = null;
    if (t && t.isConnected && !t.disabled && !t.readOnly) {
      insertInto(t, text);
      return;
    }
    if (!settings.terminalOpen) void settings.setTerminalOpen(true);
    terminal.ensureOne();
    // Bracketed paste: the shell or agent gets the text, never an Enter.
    terminal.requestPaste(text + " ");
  }
}

export const voice = new Voice();
