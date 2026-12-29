import { VoiceApi, VoiceService } from './voice.service';
import { typingDelta, VoiceEvent } from './voice';

class FakeApi implements VoiceApi {
  calls: string[] = [];
  cb: ((e: VoiceEvent) => void) | null = null;
  supported = true;
  async voiceStatus() {
    return { supported: this.supported };
  }
  async voiceStart(lang?: string) {
    this.calls.push('start:' + (lang ?? ''));
  }
  async voiceStop() {
    this.calls.push('stop');
  }
  async voiceCancel() {
    this.calls.push('cancel');
  }
  async onVoiceEvent(cb: (e: VoiceEvent) => void) {
    this.cb = cb;
    return () => (this.cb = null);
  }
  resync: (() => void) | null = null;
  async onResync(cb: () => void) {
    this.resync = cb;
    return () => (this.resync = null);
  }
  writes: [string, string][] = [];
  async writePane(id: string, data: string) {
    this.writes.push([id, data]);
  }
  emit(e: VoiceEvent) {
    this.cb!(e);
  }
}

async function setup() {
  const api = new FakeApi();
  const win = new EventTarget();
  const cues: string[] = [];
  const v = new VoiceService(api, win, { start: () => cues.push('start'), stop: () => cues.push('stop') });
  await v.ready;
  const finals: [string, string][] = [];
  const cancels: string[] = [];
  v.onFinal((id, t) => finals.push([id, t]));
  v.onCancel((id) => cancels.push(id));
  return { api, win, v, finals, cancels, cues };
}

const flush = () => vi.advanceTimersByTimeAsync(0);
const text = (settled: string, volatile = ''): VoiceEvent => ({ t: 'text', settled, volatile });

describe('VoiceService', () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it('reports support from the engine', async () => {
    const { v } = await setup();
    expect(v.supported()).toBe(true);
  });

  it('an engine that cannot report status counts as unsupported, and start is a no-op', async () => {
    const api = {} as VoiceApi;
    const v = new VoiceService(api, new EventTarget());
    await v.ready;
    expect(v.supported()).toBe(false);
    await v.start('a1');
    expect(v.phase()).toBe('idle');
  });

  it('starts once, owned by the tab, passing the browser language', async () => {
    const { api, v } = await setup();
    await v.start('a1');
    await v.start('a2');
    expect(v.phase()).toBe('recording');
    expect(v.ownerId()).toBe('a1');
    expect(api.calls).toEqual(['start:' + navigator.language]);
  });

  it('tracks settled and volatile text and level', async () => {
    const { api, v } = await setup();
    await v.start('a1');
    api.emit(text('hello', 'wor'));
    api.emit({ t: 'level', rms: 0.4 });
    expect(v.settled()).toBe('hello');
    expect(v.volatile()).toBe('wor');
    expect(v.level()).toBe(0.4);
  });

  it('stop then ended delivers the final text once and goes idle', async () => {
    const { api, v, finals } = await setup();
    await v.start('a1');
    vi.advanceTimersByTime(1000);
    api.emit(text('hello', 'world'));
    v.stop();
    expect(v.phase()).toBe('stopping');
    api.emit(text('hello world'));
    api.emit({ t: 'ended' });
    expect(api.calls).toContain('stop');
    expect(finals).toEqual([['a1', 'hello world']]);
    expect(v.phase()).toBe('idle');
    expect(v.ownerId()).toBeNull();
  });

  it('cancel discards: no final, cancel hook fires', async () => {
    const { api, v, finals, cancels } = await setup();
    await v.start('a1');
    api.emit(text('oops'));
    v.cancel();
    api.emit({ t: 'ended' });
    expect(api.calls).toContain('cancel');
    expect(finals).toEqual([]);
    expect(cancels).toEqual(['a1']);
    expect(v.phase()).toBe('idle');
  });

  it('cancel clears the text and ignores late text from the engine', async () => {
    const { api, v } = await setup();
    await v.start('a1');
    api.emit(text('oops'));
    v.cancel();
    expect(v.settled()).toBe('');
    api.emit(text('oops more'));
    expect(v.settled()).toBe('');
  });

  it('a pane session types into its own pane as you speak, with no newline', async () => {
    const { api, v } = await setup();
    await v.start('t1', 'pane');
    api.emit(text('ls the', 'dir'));
    await flush();
    expect(api.writes).toEqual([['t1', 'ls the dir']]);
    v.stop();
    api.emit(text('ls the dir'));
    api.emit({ t: 'ended' });
    await flush();
    expect(api.writes).toEqual([['t1', 'ls the dir']]);
  });

  describe('live typing', () => {
    async function pane() {
      const r = await setup();
      await r.v.start('t1', 'pane');
      const say = async (settled: string, volatile = '') => {
        r.api.emit(text(settled, volatile));
        await flush();
      };
      const sent = () => r.api.writes.map((w) => w[1]);
      return { ...r, say, sent };
    }

    it('types each update, rewriting only the revised tail', async () => {
      const { say, sent } = await pane();
      await say('ran', 'the');
      await say('', 'run the');
      expect(sent()).toEqual(['ran the', '\x7f'.repeat(6) + 'un the']);
    });

    it('an unchanged update writes nothing', async () => {
      const { say, sent } = await pane();
      await say('', 'hi');
      await say('hi');
      expect(sent()).toEqual(['hi']);
    });

    it('counts one DEL per code point', () => {
      expect(typingDelta('a \u{1F389}', 'a ')).toBe('\x7f');
    });

    it('control characters are typed as spaces', async () => {
      const { say, sent } = await pane();
      await say('ls\r\nrm\x1b');
      expect(sent()).toEqual(['ls rm ']);
    });

    it('ended applies the final text', async () => {
      const { api, v, say, sent } = await pane();
      await say('', 'ls');
      v.stop();
      await say('ls -a');
      api.emit({ t: 'ended' });
      await flush();
      expect(sent()).toEqual(['ls', ' -a']);
    });

    it('an empty final keeps what was typed', async () => {
      const { api, say, sent } = await pane();
      await say('ls');
      await say('');
      api.emit(text(''));
      api.emit({ t: 'ended' });
      await flush();
      expect(sent().join('')).toBe('ls');
    });

    it('cancel erases what was typed', async () => {
      const { v, say, sent } = await pane();
      await say('oops');
      v.cancel();
      await flush();
      expect(sent()).toEqual(['oops', '\x7f'.repeat(4)]);
    });

    it('after detach nothing more is written, cancel included', async () => {
      const { v, say, sent } = await pane();
      await say('a');
      v.detach();
      await say('a b');
      v.cancel();
      await flush();
      expect(sent()).toEqual(['a']);
    });

    it('a failed write detaches', async () => {
      const { api, v, say, sent } = await pane();
      const ok = api.writePane.bind(api);
      api.writePane = async () => {
        api.writePane = ok;
        throw new Error('gone');
      };
      await say('a');
      await say('a b');
      v.cancel();
      await flush();
      expect(sent()).toEqual([]);
    });

    it('never sends DELs over a character made of several code points', async () => {
      const { v, say, sent } = await pane();
      await say('I \u2764\ufe0f it');
      await say('I love it');
      v.cancel();
      await flush();
      expect(sent()).toEqual(['I \u2764\ufe0f it']);
    });

    it('accented text is typed composed, one DEL per letter', async () => {
      const { say, sent } = await pane();
      await say('cafe\u0301');
      await say('cafe');
      expect(sent()).toEqual(['caf\u00e9', '\x7fe']);
    });

    it('a reconnect detaches: a write may have been lost', async () => {
      const { api, say, sent } = await pane();
      await say('a');
      api.resync!();
      await say('a b');
      expect(sent()).toEqual(['a']);
    });

    it('a new session starts from nothing', async () => {
      const { api, v, say, sent } = await pane();
      await say('x');
      v.detach();
      v.stop();
      api.emit({ t: 'ended' });
      await v.start('t1', 'pane');
      await say('x');
      expect(sent()).toEqual(['x', 'x']);
    });
  });

  it('empty final writes nothing', async () => {
    const { api, v } = await setup();
    await v.start('t1', 'pane');
    vi.advanceTimersByTime(1000);
    v.stop();
    api.emit(text(''));
    api.emit({ t: 'ended' });
    expect(api.writes).toEqual([]);
  });

  it('a composer session never writes to a pane', async () => {
    const { api, v } = await setup();
    await v.start('a1');
    api.emit(text('hello'));
    v.stop();
    api.emit({ t: 'ended' });
    expect(api.writes).toEqual([]);
  });

  it('an engine that never ends after stop is given up on, keeping the text', async () => {
    const { api, v, finals } = await setup();
    await v.start('a1');
    vi.advanceTimersByTime(1000);
    api.emit(text('kept'));
    v.stop();
    vi.advanceTimersByTime(4999);
    expect(v.phase()).toBe('stopping');
    vi.advanceTimersByTime(1);
    expect(v.phase()).toBe('idle');
    expect(finals).toEqual([['a1', 'kept']]);
    api.emit({ t: 'ended' });
    expect(finals).toHaveLength(1);
  });

  it('blur stops recording', async () => {
    const { api, win, v } = await setup();
    await v.start('a1');
    win.dispatchEvent(new Event('blur'));
    expect(api.calls).toContain('stop');
    expect(v.phase()).toBe('stopping');
  });

  it('one started by a click outlives blur and a key release, until it is stopped', async () => {
    const { api, win, v } = await setup();
    await v.start('a1', 'composer', false);
    win.dispatchEvent(new Event('blur'));
    v.release();
    expect(v.phase()).toBe('recording');
    api.emit(text('said elsewhere'));
    expect(v.settled()).toBe('said elsewhere');
    v.stop();
    expect(api.calls).toContain('stop');
  });

  it('one started by a click still stops after 20 min', async () => {
    const { api, v } = await setup();
    await v.start('a1', 'composer', false);
    vi.advanceTimersByTime(20 * 60_000);
    expect(api.calls).toContain('stop');
  });

  it('stops after 20 min', async () => {
    const { api, v } = await setup();
    await v.start('a1');
    vi.advanceTimersByTime(20 * 60_000 - 1);
    expect(api.calls).not.toContain('stop');
    vi.advanceTimersByTime(1);
    expect(api.calls).toContain('stop');
  });

  it('counts elapsed time while recording', async () => {
    const { v } = await setup();
    await v.start('a1');
    vi.advanceTimersByTime(4200);
    expect(Math.floor(v.elapsedMs() / 1000)).toBe(4);
  });

  it('engine error ends session keeping text', async () => {
    const { api, v, finals } = await setup();
    await v.start('a1');
    vi.advanceTimersByTime(1000);
    api.emit(text('half a', 'sente'));
    api.emit({ t: 'error', code: 'engine', msg: 'exited' });
    api.emit({ t: 'ended' });
    expect(finals).toEqual([['a1', 'half a sente']]);
    expect(v.phase()).toBe('idle');
  });

  it('denied marks the mic blocked and ends', async () => {
    const { api, v, finals } = await setup();
    await v.start('a1');
    api.emit({ t: 'error', code: 'denied', msg: 'no' });
    api.emit({ t: 'ended' });
    expect(v.blocked()).toBe(true);
    expect(finals).toEqual([]);
    expect(v.phase()).toBe('idle');
  });

  it('a new start clears blocked, so granting access in System Settings then retrying works', async () => {
    const { api, v } = await setup();
    await v.start('a1');
    api.emit({ t: 'error', code: 'denied', msg: 'no' });
    api.emit({ t: 'ended' });
    await v.start('a1');
    expect(v.blocked()).toBe(false);
  });

  it('a short press with no text leaves no trace', async () => {
    const { api, v, finals } = await setup();
    await v.start('a1');
    vi.advanceTimersByTime(200);
    v.stop();
    api.emit({ t: 'ended' });
    expect(finals).toEqual([]);
  });

  it('stop while idle does nothing', async () => {
    const { api, v } = await setup();
    v.stop();
    v.cancel();
    expect(api.calls).toEqual([]);
  });

  it('start failure returns to idle', async () => {
    const { api, v } = await setup();
    api.voiceStart = async () => {
      throw 'busy';
    };
    await v.start('a1');
    expect(v.phase()).toBe('idle');
  });

  it('plays a cue when recording starts and when stop is requested, not on cancel or a failed start', async () => {
    const { v, cues, api } = await setup();
    await v.start('a1');
    expect(cues).toEqual(['start']);
    v.stop();
    v.stop();
    expect(cues).toEqual(['start', 'stop']);
    api.emit({ t: 'ended' });
    await v.start('a1');
    v.cancel();
    expect(cues).toEqual(['start', 'stop', 'start']);
  });

  it('no start cue when the engine fails to start', async () => {
    const { v, cues, api } = await setup();
    api.voiceStart = async () => {
      throw new Error('x');
    };
    await v.start('a1');
    expect(cues).toEqual([]);
  });
});
