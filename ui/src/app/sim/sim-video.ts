import { SimInfo, SimMsg } from './sim-wire';

export interface SimVideoEvents {
  /** A picture is on the canvas. */
  drawn(): void;
  /** Only a full picture makes sense from here on. */
  needFull(): void;
  failed(message: string): void;
}

/** A second decoder error within this of the last one is final. */
const RETRY_MS = 10_000;

/** Decodes a simulator's pictures and draws each one as soon as it is there. */
export class SimVideo {
  private readonly ctx: CanvasRenderingContext2D | null;
  private decoder: VideoDecoder | null = null;
  private info: SimInfo | null = null;
  /** A full picture has come since the decoder started. */
  private started = false;
  private failedAt = -Infinity;

  constructor(
    private readonly canvas: HTMLCanvasElement,
    private readonly on: SimVideoEvents,
  ) {
    this.ctx = canvas.getContext('2d', { alpha: false }) as CanvasRenderingContext2D | null;
  }

  push(m: SimMsg): void {
    if (m.kind === 'info') this.configure(m);
    else if (m.kind === 'frame' && this.decoder && (m.key || this.started)) {
      this.started = true;
      try {
        this.decoder.decode(new EncodedVideoChunk({ type: m.key ? 'key' : 'delta', timestamp: m.timeUs, data: m.data as BufferSource }));
      } catch (e) {
        this.failed(e);
      }
    }
  }

  close(): void {
    const d = this.decoder;
    this.decoder = null;
    this.started = false;
    if (d && d.state !== 'closed') d.close();
  }

  private configure(info: SimInfo): void {
    this.close();
    this.info = info;
    const decoder: VideoDecoder = new VideoDecoder({
      output: (f) => {
        if (this.decoder === decoder) this.draw(f);
        f.close();
      },
      error: (e) => {
        if (this.decoder === decoder) this.failed(e);
      },
    });
    this.decoder = decoder;
    try {
      decoder.configure({
        codec: info.codec,
        codedWidth: info.width,
        codedHeight: info.height,
        ...(info.description.length ? { description: info.description as BufferSource } : {}),
        optimizeForLatency: true,
      });
    } catch (e) {
      this.failed(e);
    }
  }

  private draw(f: VideoFrame): void {
    // Only now: changing the size clears what is there.
    if (this.canvas.width !== f.displayWidth || this.canvas.height !== f.displayHeight) {
      this.canvas.width = f.displayWidth;
      this.canvas.height = f.displayHeight;
    }
    this.ctx?.drawImage(f, 0, 0);
    this.on.drawn();
  }

  private failed(e: unknown): void {
    this.close();
    const now = performance.now();
    const again = now - this.failedAt > RETRY_MS;
    this.failedAt = now;
    if (!again || !this.info) return this.on.failed(e instanceof Error ? e.message : String(e));
    this.configure(this.info);
    this.on.needFull();
  }
}
