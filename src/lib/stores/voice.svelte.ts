import { invoke } from "@tauri-apps/api/core";
import { settings } from "./settings.svelte";
import { terminal } from "./terminal.svelte";
import { ui } from "./ui.svelte";
import { IS_MAC } from "./keymap.svelte";
import { Recorder } from "../voice/recorder";
import { resample, peakLevel, encodeWav, SPEECH_LEVEL, TARGET_RATE } from "../voice/wav";

export type VoiceState = "idle" | "starting" | "recording" | "transcribing";

/** Released faster than this = a tap: keep recording until the next tap. */
const TAP_MS = 250;
/** Hold-to-talk clips shorter than this are a slip of the finger. */
const MIN_SECS = 0.4;
const MAX_SECS = 120;
const KEY = "AltRight";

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

/** Voice input: hold right Option to talk (or tap it to start and tap again
 *  to stop); the text is pasted where the cursor was, never sent with Enter. */
class Voice {
  state = $state<VoiceState>("idle");
  level = $state(0);
  seconds = $state(0);

  private rec: Recorder | null = null;
  private mode: "hold" | "tap" = "hold";
  private target: Target = null;
  private keyHeld = false;
  private downAt = 0;
  private otherKey = false;
  private swallowUp = false;
  private stopWanted = false;
  private ticker: ReturnType<typeof setInterval> | undefined;

  get enabled(): boolean {
    return IS_MAC && settings.voiceEnabled && !!settings.voiceModel;
  }

  /** Window-level listeners, capture phase, so the key works from the editor,
   *  the terminal and form fields alike. Returns the remover. */
  install(): () => void {
    const down = (e: KeyboardEvent) => this.onKeyDown(e);
    const up = (e: KeyboardEvent) => this.onKeyUp(e);
    const blur = () => this.cancel();
    window.addEventListener("keydown", down, true);
    window.addEventListener("keyup", up, true);
    window.addEventListener("blur", blur);
    return () => {
      window.removeEventListener("keydown", down, true);
      window.removeEventListener("keyup", up, true);
      window.removeEventListener("blur", blur);
      this.cancel();
    };
  }

  /** Command palette / shortcut: start (as a tap) or stop. */
  toggle() {
    if (!this.enabled) {
      ui.flash("Voice input is off: Settings > Terminal > Voice input");
      return;
    }
    if (this.state === "idle") {
      this.mode = "tap";
      void this.begin();
    } else if (this.state === "starting" || this.state === "recording") {
      void this.finish();
    }
  }

  private onKeyDown(e: KeyboardEvent) {
    if (!this.enabled) return;
    if (e.code === KEY) {
      if (e.repeat) return;
      this.keyHeld = true;
      if (this.mode === "tap" && (this.state === "starting" || this.state === "recording")) {
        // Second tap ends a tap-started clip.
        this.swallowUp = true;
        void this.finish();
        return;
      }
      if (this.state !== "idle") return;
      this.downAt = performance.now();
      this.otherKey = false;
      this.swallowUp = false;
      this.mode = "hold";
      void this.begin();
      return;
    }
    if (this.keyHeld && this.state !== "transcribing") {
      // Option + a key types a special character: that is not dictation.
      this.otherKey = true;
      this.cancel();
      return;
    }
    if (e.key === "Escape" && (this.state === "starting" || this.state === "recording")) {
      e.preventDefault();
      e.stopPropagation();
      this.cancel();
    }
  }

  private onKeyUp(e: KeyboardEvent) {
    if (e.code !== KEY || !this.keyHeld) return;
    this.keyHeld = false;
    if (this.swallowUp) {
      this.swallowUp = false;
      return;
    }
    if (this.otherKey || this.mode !== "hold") return;
    if (this.state !== "starting" && this.state !== "recording") return;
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
    try {
      await rec.start();
    } catch (e) {
      rec.close();
      if (this.rec === rec) {
        this.rec = null;
        this.state = "idle";
        ui.flash(micError(e));
      }
      return;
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
    if (this.state !== "starting" && this.state !== "recording") return;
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
