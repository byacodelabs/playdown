/** Audio helpers for voice input: resample to 16 kHz, detect speech, encode
 *  a WAV for whisper.cpp. Pure functions. */

export const TARGET_RATE = 16_000;

/** Downsample by averaging each output sample's span of input (a simple
 *  low-pass, enough for speech), or interpolate when upsampling. */
export function resample(input: Float32Array, from: number, to = TARGET_RATE): Float32Array {
  if (!input.length || from <= 0) return new Float32Array(0);
  if (from === to) return input.slice();
  const ratio = from / to;
  const n = Math.floor(input.length / ratio);
  const out = new Float32Array(n);
  if (ratio > 1) {
    for (let i = 0; i < n; i++) {
      const a = Math.floor(i * ratio);
      const b = Math.max(a + 1, Math.min(input.length, Math.floor((i + 1) * ratio)));
      let sum = 0;
      for (let j = a; j < b; j++) sum += input[j];
      out[i] = sum / (b - a);
    }
  } else {
    for (let i = 0; i < n; i++) {
      const pos = i * ratio;
      const i0 = Math.floor(pos);
      const i1 = Math.min(i0 + 1, input.length - 1);
      const f = pos - i0;
      out[i] = input[i0] * (1 - f) + input[i1] * f;
    }
  }
  return out;
}

export function rms(x: Float32Array, start = 0, end = x.length): number {
  if (end <= start) return 0;
  let sum = 0;
  for (let i = start; i < end; i++) sum += x[i] * x[i];
  return Math.sqrt(sum / (end - start));
}

/** Loudest 30 ms window. Whole-clip RMS would let a long pause hide a short
 *  phrase; one loud window is enough to call it speech. */
export function peakLevel(x: Float32Array, rate = TARGET_RATE): number {
  const win = Math.max(1, Math.round(rate * 0.03));
  let peak = 0;
  for (let i = 0; i < x.length; i += win) peak = Math.max(peak, rms(x, i, Math.min(x.length, i + win)));
  return peak;
}

/** Below this the clip is treated as silence and never sent (whisper makes
 *  up words like "you" for silence). */
export const SPEECH_LEVEL = 0.015;

/** 16-bit mono PCM WAV. */
export function encodeWav(samples: Float32Array, rate = TARGET_RATE): Uint8Array {
  const data = samples.length * 2;
  const buf = new ArrayBuffer(44 + data);
  const v = new DataView(buf);
  const str = (o: number, s: string) => {
    for (let i = 0; i < s.length; i++) v.setUint8(o + i, s.charCodeAt(i));
  };
  str(0, "RIFF");
  v.setUint32(4, 36 + data, true);
  str(8, "WAVE");
  str(12, "fmt ");
  v.setUint32(16, 16, true);
  v.setUint16(20, 1, true);
  v.setUint16(22, 1, true);
  v.setUint32(24, rate, true);
  v.setUint32(28, rate * 2, true);
  v.setUint16(32, 2, true);
  v.setUint16(34, 16, true);
  str(36, "data");
  v.setUint32(40, data, true);
  for (let i = 0; i < samples.length; i++) {
    const s = Math.max(-1, Math.min(1, samples[i]));
    v.setInt16(44 + i * 2, s < 0 ? s * 0x8000 : s * 0x7fff, true);
  }
  return new Uint8Array(buf);
}
