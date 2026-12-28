import { vi } from 'vitest';
import { SimVideo } from './sim-video';
import { SimMsg } from './sim-wire';

const info = (o: object = {}): SimMsg => ({ kind: 'info', name: 'iPhone 17', os: '26.5', width: 10, height: 20, codec: 'avc1.640028', description: new Uint8Array([1]), orientation: 0, input: true, ...o });
const pic = (key: boolean): SimMsg => ({ kind: 'frame', key, timeUs: 0, data: new Uint8Array([1]) });

class FakeFrame {
  closed = 0;
  constructor(readonly displayWidth = 10, readonly displayHeight = 20) {}
  close() {
    this.closed++;
  }
}
class FakeDecoder {
  static all: FakeDecoder[] = [];
  state = 'unconfigured';
  config: unknown;
  chunks: string[] = [];
  constructor(readonly cb: { output: (f: FakeFrame) => void; error: (e: Error) => void }) {
    FakeDecoder.all.push(this);
  }
  configure(c: unknown) {
    this.config = c;
    this.state = 'configured';
  }
  decode(c: { type: string }) {
    this.chunks.push(c.type);
  }
  close() {
    this.state = 'closed';
  }
}
const last = () => FakeDecoder.all.at(-1)!;

describe('SimVideo', () => {
  let ctx: { drawImage: ReturnType<typeof vi.fn> };
  let canvas: HTMLCanvasElement;
  let video: SimVideo;
  let got: { drawn: number; full: number; errors: string[] };
  beforeEach(() => {
    FakeDecoder.all = [];
    vi.stubGlobal('VideoDecoder', FakeDecoder);
    vi.stubGlobal('EncodedVideoChunk', class { constructor(o: object) { Object.assign(this, o); } });
    ctx = { drawImage: vi.fn() };
    canvas = { width: 0, height: 0, getContext: () => ctx } as unknown as HTMLCanvasElement;
    got = { drawn: 0, full: 0, errors: [] };
    video = new SimVideo(canvas, { drawn: () => got.drawn++, needFull: () => got.full++, failed: (m) => got.errors.push(m) });
  });
  afterEach(() => void vi.unstubAllGlobals());

  it('skips_what_comes_before_the_first_full_picture', () => {
    video.push(pic(true)); // before any info
    video.push(info());
    video.push(pic(false));
    video.push(pic(true));
    video.push(pic(false));
    expect(last().config).toMatchObject({ codec: 'avc1.640028', optimizeForLatency: true });
    expect(last().chunks).toEqual(['key', 'delta']);
  });

  it('draws_each_picture_when_it_is_decoded', () => {
    video.push(info());
    const f = [new FakeFrame(), new FakeFrame()];
    f.forEach((x) => last().cb.output(x));
    expect(ctx.drawImage).toHaveBeenCalledTimes(2);
    expect(f.map((x) => x.closed)).toEqual([1, 1]);
    expect([canvas.width, canvas.height, got.drawn]).toEqual([10, 20, 2]);
  });

  it('a_new_info_message_starts_a_new_decoder_and_keeps_the_picture_until_the_next', () => {
    video.push(info());
    const old = last();
    old.cb.output(new FakeFrame());
    video.push(info({ width: 30, height: 60 }));
    expect(FakeDecoder.all.length).toBe(2);
    expect(old.state).toBe('closed');
    expect(canvas.width).toBe(10);
    video.push(pic(false));
    expect(last().chunks).toEqual([]);
    const late = new FakeFrame();
    old.cb.output(late);
    expect(late.closed).toBe(1);
    expect(got.drawn).toBe(1);
    last().cb.output(new FakeFrame(30, 60));
    expect(canvas.width).toBe(30);
  });

  it('a_decoder_error_asks_for_a_full_picture_once_then_reports', () => {
    video.push(info());
    video.push(pic(true));
    last().cb.error(new Error('bad data'));
    expect([got.full, got.errors]).toEqual([1, []]);
    video.push(pic(false));
    video.push(pic(true));
    expect(FakeDecoder.all.length).toBe(2);
    expect(last().chunks).toEqual(['key']);
    last().cb.error(new Error('bad again'));
    expect([got.full, got.errors]).toEqual([1, ['bad again']]);
    video.push(pic(true));
    expect(FakeDecoder.all.length).toBe(2);
  });

  it('draws_nothing_after_close', () => {
    video.push(info());
    const d = last();
    video.close();
    d.cb.output(new FakeFrame());
    d.cb.error(new Error('late'));
    video.push(pic(true));
    expect([got.drawn, got.errors.length, d.state]).toEqual([0, 0, 'closed']);
  });
});
