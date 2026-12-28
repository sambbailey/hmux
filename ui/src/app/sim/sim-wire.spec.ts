import { keyEvent, parseSim } from './sim-wire';

function msg(kind: number, payload: Uint8Array | string = ''): Uint8Array {
  const p = typeof payload === 'string' ? new TextEncoder().encode(payload) : payload;
  return new Uint8Array([kind, ...p]);
}

describe('parseSim', () => {
  it('reads_the_info_message', () => {
    const o = { name: 'iPhone 17', os: '26.5', width: 644, height: 1400, codec: 'avc1.640028', description: 'AWQA', orientation: 270, input: true };
    expect(parseSim(msg(1, JSON.stringify(o)))).toEqual({ ...o, kind: 'info', description: new Uint8Array([1, 100, 0]) });
  });

  it('reads_pictures_also_with_times_above_32_bits', () => {
    const p = new Uint8Array([0, 0, 0, 2, 0, 0, 0, 3, 7, 8]);
    expect(parseSim(msg(2, p))).toEqual({ kind: 'frame', key: true, timeUs: 2 * 2 ** 32 + 3, data: new Uint8Array([7, 8]) });
    expect(parseSim(msg(3, p))).toMatchObject({ kind: 'frame', key: false });
  });

  it('reads_a_message_inside_a_larger_buffer', () => {
    const all = new Uint8Array([9, 9, 9, 9, 2, 0, 0, 0, 0, 0, 0, 0, 5, 1]);
    expect(parseSim(all.subarray(4))).toEqual({ kind: 'frame', key: true, timeUs: 5, data: new Uint8Array([1]) });
  });

  it('reads_errors', () => {
    expect(parseSim(msg(4, '{"code":"shutdown","message":"off"}'))).toEqual({ kind: 'error', code: 'shutdown', message: 'off' });
  });

  it('a_cut_off_or_unknown_message_is_an_error', () => {
    const bad = [new Uint8Array(), msg(2, new Uint8Array(3)), msg(1, '{"wid'), msg(1, 'null'), msg(1, '{"width":0,"height":0}'), msg(9)];
    for (const b of bad) expect(parseSim(b)).toMatchObject({ kind: 'error', code: 'bad_frame' });
  });
});

describe('keyEvent', () => {
  const key = (k: string, o: KeyboardEventInit = {}, type = 'keydown') => keyEvent(new KeyboardEvent(type, { key: k, ...o }));

  it('types_the_character_whatever_the_layout', () => {
    // AZERTY's 1 needs Shift.
    expect(key('1', { code: 'Digit1', shiftKey: true })).toEqual({ t: 'text', s: '1' });
    expect(key('é', { code: 'Digit2' })).toEqual({ t: 'text', s: 'é' });
    expect(key('€', { altKey: true })).toEqual({ t: 'text', s: '€' });
    expect(key('1', {}, 'keyup')).toBeNull();
  });

  it('other_keys_go_down_and_up', () => {
    const want = { Enter: 40, Escape: 41, Backspace: 42, Tab: 43, Delete: 76, ArrowRight: 79, ArrowLeft: 80, ArrowDown: 81, ArrowUp: 82 };
    for (const [k, usage] of Object.entries(want)) {
      expect(key(k), k).toEqual({ t: 'key', usage, down: true });
      expect(key(k, {}, 'keyup'), k).toEqual({ t: 'key', usage, down: false });
    }
    // iOS repeats a held key itself.
    expect(key('Backspace', { repeat: true })).toBeNull();
  });

  it('leaves_shortcuts_dead_keys_and_the_rest_alone', () => {
    expect(key('v', { metaKey: true })).toBeNull();
    expect(key('Backspace', { metaKey: true })).toBeNull();
    expect(key('a', { ctrlKey: true })).toBeNull();
    for (const k of ['Dead', 'Shift', 'F5', 'constructor', 'Unidentified']) expect(key(k), k).toBeNull();
    expect(key('a', { isComposing: true })).toBeNull();
  });
});
