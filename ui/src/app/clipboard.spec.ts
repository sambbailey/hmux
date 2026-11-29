import { MAX_CLIPBOARD_BYTES, decodeOsc52, isCopyKey, isPasteKey } from './clipboard';

const b64 = (s: string) => btoa(String.fromCharCode(...new TextEncoder().encode(s)));

describe('decodeOsc52', () => {
  it('decodes_empty_target_as_tmux_sends_it', () => {
    expect(decodeOsc52(';SEVMTE9fQ0xJUF8xMjM=')).toBe('HELLO_CLIP_123');
  });

  it('accepts_clipboard_and_primary_targets', () => {
    expect(decodeOsc52(`c;${b64('one')}`)).toBe('one');
    expect(decodeOsc52(`p;${b64('two')}`)).toBe('two');
    expect(decodeOsc52(`s0c;${b64('three')}`)).toBe('three');
  });

  it('ignores_targets_other_than_clipboard_or_primary', () => {
    expect(decodeOsc52(`s;${b64('x')}`)).toBeNull();
    expect(decodeOsc52(`0;${b64('x')}`)).toBeNull();
  });

  it('never_answers_clipboard_read_queries', () => {
    expect(decodeOsc52('c;?')).toBeNull();
    expect(decodeOsc52(';?')).toBeNull();
  });

  it('decodes_utf8', () => {
    expect(decodeOsc52(`c;${b64('héllo → ✓ 🐕')}`)).toBe('héllo → ✓ 🐕');
  });

  it('drops_invalid_base64_and_utf8', () => {
    expect(decodeOsc52('c;not base64!')).toBeNull();
    expect(decodeOsc52('c;QQ=QQ')).toBeNull();
    expect(decodeOsc52(`c;${btoa('\xff\xfe')}`)).toBeNull();
    expect(decodeOsc52('no-separator')).toBeNull();
    expect(decodeOsc52('c;')).toBeNull();
  });

  it('caps_size_at_one_megabyte', () => {
    expect(decodeOsc52(`c;${btoa('a'.repeat(MAX_CLIPBOARD_BYTES))}`)).toHaveLength(MAX_CLIPBOARD_BYTES);
    expect(decodeOsc52(`c;${btoa('a'.repeat(MAX_CLIPBOARD_BYTES + 1))}`)).toBeNull();
    expect(decodeOsc52(`c;${'A'.repeat(4 * 1024 * 1024)}`)).toBeNull();
  });
});

describe('copy/paste keys', () => {
  const k = (key: string, mods: KeyboardEventInit = {}) => new KeyboardEvent('keydown', { key, ...mods });
  it('matches_plain_cmd_c_and_cmd_v_only', () => {
    expect(isCopyKey(k('c', { metaKey: true }))).toBe(true);
    expect(isPasteKey(k('v', { metaKey: true }))).toBe(true);
    expect(isCopyKey(k('c'))).toBe(false);
    expect(isCopyKey(k('c', { ctrlKey: true }))).toBe(false);
    expect(isCopyKey(k('c', { metaKey: true, shiftKey: true }))).toBe(false);
    expect(isPasteKey(k('v', { metaKey: true, altKey: true }))).toBe(false);
  });
});
