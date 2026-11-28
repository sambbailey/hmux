import { DEFAULT_SETTINGS, validateSettings } from './settings';

describe('validateSettings', () => {
  const ok = DEFAULT_SETTINGS;

  it('accepts the defaults and the edges of the ranges', () => {
    expect(validateSettings(ok)).toBeNull();
    expect(validateSettings({ ...ok, fontSize: 10 })).toBeNull();
    expect(validateSettings({ ...ok, fontSize: 20 })).toBeNull();
    expect(validateSettings({ ...ok, claudeArgs: 'x'.repeat(500) })).toBeNull();
  });

  it('rejects font sizes outside 10–20 or not whole', () => {
    expect(validateSettings({ ...ok, fontSize: 9 })).toMatch(/font size/i);
    expect(validateSettings({ ...ok, fontSize: 21 })).toMatch(/font size/i);
    expect(validateSettings({ ...ok, fontSize: 12.5 })).toMatch(/font size/i);
    expect(validateSettings({ ...ok, fontSize: NaN })).toMatch(/font size/i);
  });

  it('rejects long flags and newlines', () => {
    expect(validateSettings({ ...ok, claudeArgs: 'x'.repeat(501) })).toMatch(/500/);
    expect(validateSettings({ ...ok, claudeArgs: 'a\nb' })).toMatch(/newline/i);
    expect(validateSettings({ ...ok, claudeArgs: 'a\rb' })).toMatch(/newline/i);
  });
});
