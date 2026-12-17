// Loaded through a blob URL: that is what was checked to work in the macOS
// WebKit view (Vite would inline a ?url import this small as a data: URL).
import workletSource from "./capture-worklet.js?raw";
import { rms } from "./wav";

/** Microphone capture for one clip. The microphone is held only between
 *  start() and stop()/close(), so the system's mic indicator goes off as
 *  soon as a clip ends. */
export class Recorder {
  private ctx: AudioContext | null = null;
  private stream: MediaStream | null = null;
  private src: MediaStreamAudioSourceNode | null = null;
  private node: AudioWorkletNode | null = null;
  private sink: GainNode | null = null;
  private chunks: Float32Array[] = [];
  private length = 0;
  private onFlushed: (() => void) | null = null;
  /** Set by close(): a start() still waiting on the system gives back what
   *  it gets instead of keeping the microphone open. */
  private closed = false;
  onLevel: ((level: number) => void) | null = null;

  async start(): Promise<void> {
    if (!navigator.mediaDevices?.getUserMedia) throw new Error("no-mic-api");
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1 },
    });
    if (this.closed) {
      stream.getTracks().forEach((t) => t.stop());
      throw new Error("closed");
    }
    this.stream = stream;
    this.ctx = new AudioContext();
    const url = URL.createObjectURL(new Blob([workletSource], { type: "text/javascript" }));
    try {
      await this.ctx.audioWorklet.addModule(url);
    } finally {
      URL.revokeObjectURL(url);
    }
    if (this.closed) {
      this.release();
      throw new Error("closed");
    }
    this.src = this.ctx.createMediaStreamSource(this.stream);
    this.node = new AudioWorkletNode(this.ctx, "pd-capture");
    this.node.port.onmessage = (e: MessageEvent) => {
      if (e.data instanceof Float32Array) {
        this.chunks.push(e.data);
        this.length += e.data.length;
        this.onLevel?.(rms(e.data));
      } else if (e.data === "flushed") {
        this.onFlushed?.();
      }
    };
    // A silent route to the output keeps the graph pulling the worklet in
    // every engine; nothing is heard.
    this.sink = this.ctx.createGain();
    this.sink.gain.value = 0;
    this.src.connect(this.node);
    this.node.connect(this.sink);
    this.sink.connect(this.ctx.destination);
    if (this.ctx.state === "suspended") await this.ctx.resume();
  }

  get seconds(): number {
    return this.ctx ? this.length / this.ctx.sampleRate : 0;
  }

  /** End the clip: collect what is still in the audio thread, then release
   *  the microphone. */
  async stop(): Promise<{ samples: Float32Array; rate: number }> {
    const rate = this.ctx?.sampleRate ?? 0;
    if (this.node) {
      await new Promise<void>((resolve) => {
        const t = setTimeout(resolve, 300);
        this.onFlushed = () => {
          clearTimeout(t);
          resolve();
        };
        this.node!.port.postMessage("flush");
      });
    }
    const samples = new Float32Array(this.length);
    let o = 0;
    for (const c of this.chunks) {
      samples.set(c, o);
      o += c.length;
    }
    this.close();
    return { samples, rate };
  }

  close() {
    this.closed = true;
    this.release();
  }

  private release() {
    this.stream?.getTracks().forEach((t) => t.stop());
    try {
      this.src?.disconnect();
      this.node?.disconnect();
      this.sink?.disconnect();
    } catch {
      /* already disconnected */
    }
    if (this.node) this.node.port.onmessage = null;
    void this.ctx?.close().catch(() => {});
    this.stream = null;
    this.src = null;
    this.node = null;
    this.sink = null;
    this.ctx = null;
    this.chunks = [];
    this.length = 0;
    this.onLevel = null;
  }
}
