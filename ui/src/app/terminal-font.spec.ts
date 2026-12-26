import { describe, expect, it, vi } from 'vitest';
import { loadTerminalFont, terminalFontReady } from './terminal-font';

const fonts = (loaded: boolean) => ({ check: vi.fn(() => loaded), load: vi.fn(async () => []) }) as unknown as FontFaceSet;

describe('terminal font', () => {
  it('is ready once all four faces are loaded', () => {
    expect(terminalFontReady(fonts(true))).toBe(true);
    expect(terminalFontReady(fonts(false))).toBe(false);
    expect(terminalFontReady(undefined)).toBe(true);
  });

  it('loads regular, bold, italic and bold italic', async () => {
    const f = fonts(false);
    await loadTerminalFont(f);
    expect(vi.mocked(f.load).mock.calls.map((c) => c[0])).toEqual([
      '13px "JetBrains Mono"', 'bold 13px "JetBrains Mono"', 'italic 13px "JetBrains Mono"', 'italic bold 13px "JetBrains Mono"',
    ]);
  });

  it('a face that cannot load is not an error', async () => {
    const f = { load: async () => { throw new Error('no'); } } as unknown as FontFaceSet;
    await expect(loadTerminalFont(f)).resolves.toBeUndefined();
  });
});
