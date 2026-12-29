import { countWords, dropWords, isVoiceEligible, isVoiceHotkey, spliceDraft } from './voice';

const key = (o: Partial<KeyboardEvent>) => ({ code: 'Space', altKey: true, metaKey: false, ctrlKey: false, shiftKey: false, ...o });

describe('isVoiceHotkey', () => {
  it('is ⌥Space only', () => {
    expect(isVoiceHotkey(key({}))).toBe(true);
    expect(isVoiceHotkey(key({ altKey: false }))).toBe(false);
    expect(isVoiceHotkey(key({ metaKey: true }))).toBe(false);
    expect(isVoiceHotkey(key({ ctrlKey: true }))).toBe(false);
    expect(isVoiceHotkey(key({ code: 'KeyA' }))).toBe(false);
  });
});

describe('isVoiceEligible', () => {
  it('excludes Claude Code tabs, which have their own /voice', () => {
    expect(isVoiceEligible({ kind: 'acp' })).toBe(true);
    expect(isVoiceEligible({ kind: 'shell' })).toBe(true);
    expect(isVoiceEligible({ kind: 'shell', claudeActive: true })).toBe(false);
    expect(isVoiceEligible({ kind: 'claude' })).toBe(false);
    expect(isVoiceEligible({})).toBe(false);
  });
});

describe('spliceDraft', () => {
  it('adds a space after a word', () => {
    expect(spliceDraft('fix', 3, 0, 'the bug')).toEqual({ draft: 'fix the bug', len: 8 });
  });
  it('adds no space after whitespace or at the start', () => {
    expect(spliceDraft('fix ', 4, 0, 'it')).toEqual({ draft: 'fix it', len: 2 });
    expect(spliceDraft('', 0, 0, 'hi')).toEqual({ draft: 'hi', len: 2 });
  });
  it('replaces the previously inserted span', () => {
    expect(spliceDraft('a xy', 1, 3, 'xyz')).toEqual({ draft: 'a xyz', len: 4 });
  });
  it('inserts mid-draft', () => {
    expect(spliceDraft('ab', 1, 0, 'X')).toEqual({ draft: 'a Xb', len: 2 });
  });
  it('spliceDraft empty text is a no-op', () => {
    expect(spliceDraft('abc', 3, 0, '')).toEqual({ draft: 'abc', len: 0 });
  });
  it('empty text removes a previous span (cancel)', () => {
    expect(spliceDraft('fix the bug', 3, 8, '')).toEqual({ draft: 'fix', len: 0 });
  });
});

describe('dropWords', () => {
  it('drops the first words and the punctuation that closes them', () => {
    expect(dropWords('fix the bug. Then test', 3)).toBe('Then test');
    expect(dropWords("don't stop", 1)).toBe('stop');
    expect(dropWords('say "hello"', 1)).toBe('"hello"');
    expect(dropWords('one two', 5)).toBe('');
    expect(dropWords('one two', 0)).toBe('one two');
  });

  it('counts words in languages written without spaces', () => {
    const first = '今日は天気がいい';
    expect(countWords(first)).toBeGreaterThan(1);
    expect(dropWords(first + '。明日', countWords(first))).toBe('明日');
  });
});
