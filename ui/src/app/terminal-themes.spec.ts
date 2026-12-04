import { describe, expect, it } from 'vitest';
import { TERMINAL_THEMES, contrast } from './terminal-themes';

describe('terminal themes', () => {
  it('each terminal background equals the theme pane colour', () => {
    expect(TERMINAL_THEMES.dark.background).toBe('#0a0a0b');
    expect(TERMINAL_THEMES.light.background).toBe('#ffffff');
    expect(TERMINAL_THEMES.nord.background).toBe('#2e3440');
  });

  it('ANSI text colours meet 4.5:1 on Light and Nord', () => {
    for (const id of ['light', 'nord'] as const) {
      const t = TERMINAL_THEMES[id];
      for (const k of [
        'foreground', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white',
        'brightBlack', 'brightRed', 'brightGreen', 'brightYellow', 'brightBlue', 'brightMagenta', 'brightCyan',
      ] as const) {
        expect(contrast(t[k]!, t.background!), `${id}.${k}`).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it('every theme defines the full ANSI set', () => {
    for (const id of ['dark', 'light', 'nord'] as const) {
      for (const k of ['black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white', 'brightBlack', 'brightWhite'] as const) {
        expect(TERMINAL_THEMES[id][k], `${id}.${k}`).toMatch(/^#[0-9a-f]{6}$/i);
      }
    }
  });
});
