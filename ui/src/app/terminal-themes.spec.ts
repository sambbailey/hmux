import { describe, expect, it } from 'vitest';
import { TERMINAL_THEMES, contrast } from './terminal-themes';
import { THEMES, type ResolvedTheme } from './theme';

const IDS = THEMES.filter((t) => t.kind !== 'auto').map((t) => t.id as ResolvedTheme);
/** Each theme's --pane-bg in styles.css (also the backend THEMES bg). */
const PANE_BG: Record<ResolvedTheme, string> = {
  dark: '#0a0a0b', light: '#ffffff', nord: '#2e3440', 'tokyo-night': '#1a1b26', mocha: '#1e1e2e',
  gruvbox: '#282828', 'rose-pine': '#191724',
  'kanagawa-wave': '#1f1f28', 'kanagawa-dragon': '#181616', everforest: '#2d353b', 'github-dimmed': '#22272e',
  'gruvbox-material': '#282828', 'cutie-pro': '#181818', latte: '#eff1f5', 'solarized-light': '#fdf6e3',
};
const paneBg = (id: ResolvedTheme) => PANE_BG[id];

describe('terminal themes', () => {
  it('every theme has a palette whose background equals its --pane-bg', () => {
    for (const id of IDS) {
      expect(TERMINAL_THEMES[id], id).toBeDefined();
      expect(TERMINAL_THEMES[id].background, id).toBe(paneBg(id));
    }
  });

  it('ANSI text colours meet 4.5:1 on every theme but Dark', () => {
    for (const id of IDS.filter((i) => i !== 'dark')) {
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
    for (const id of IDS) {
      for (const k of ['black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white', 'brightBlack', 'brightWhite'] as const) {
        expect(TERMINAL_THEMES[id][k], `${id}.${k}`).toMatch(/^#[0-9a-f]{6}$/i);
      }
    }
  });
});
