import type { ITheme } from '@xterm/xterm';
import type { ResolvedTheme } from './theme';

/** Matches --pane-bg (Dark) in styles.css. */
export const PANE_BG = '#0a0a0b';

/**
 * xterm palettes, one per resolved UI theme (the terminal follows the theme).
 * Dark: ANSI palette tied to the app tokens (styles.css): status amber, red,
 * green and accent blue, so agent output and the UI read as one system;
 * brightBlack (dim text) meets AA on the pane. Light and Nord: every ANSI
 * text colour meets 4.5:1 on that theme's pane (black, brightWhite, background
 * and cursorAccent are background-side colours).
 *
 * Each `background` equals the theme's `--pane-bg` in styles.css.
 */
export const TERMINAL_THEMES: Record<ResolvedTheme, ITheme> = {
  dark: {
    background: PANE_BG,
    foreground: '#dcdce0',
    cursor: '#ededef',
    cursorAccent: PANE_BG,
    selectionBackground: 'rgba(120, 120, 140, 0.35)',
    black: '#000000',
    red: '#ef6a6f',
    green: '#45c46e',
    yellow: '#f5a524',
    blue: '#4c8dff',
    magenta: '#bc3fbc',
    cyan: '#11a8cd',
    white: '#e5e5e5',
    brightBlack: '#7c7c85',
    brightRed: '#ff6b6b',
    brightGreen: '#62d987',
    brightYellow: '#f5c451',
    brightBlue: '#74a7ff',
    brightMagenta: '#d670d6',
    brightCyan: '#29b8db',
    brightWhite: '#ededef',
  },
  light: {
    background: '#ffffff',
    foreground: '#1b1b1f',
    cursor: '#1b1b1f',
    cursorAccent: '#ffffff',
    selectionBackground: 'rgba(79, 79, 214, 0.18)',
    black: '#1b1b1f',
    red: '#c0303a',
    green: '#177a40',
    yellow: '#8a5a00',
    blue: '#2f5fd0',
    magenta: '#9a3a9a',
    cyan: '#0b7285',
    white: '#6b6b73',
    brightBlack: '#66666e',
    brightRed: '#a8262f',
    brightGreen: '#13692f',
    brightYellow: '#744b00',
    brightBlue: '#2250b8',
    brightMagenta: '#86308a',
    brightCyan: '#095e6e',
    brightWhite: '#8c8c94',
  },
  nord: {
    background: '#2e3440',
    foreground: '#d8dee9',
    cursor: '#d8dee9',
    cursorAccent: '#2e3440',
    selectionBackground: 'rgba(67, 76, 94, 0.8)',
    black: '#3b4252',
    red: '#de8790',
    green: '#a3be8c',
    yellow: '#ebcb8b',
    blue: '#81a1c1',
    magenta: '#c58fb8',
    cyan: '#88c0d0',
    white: '#e5e9f0',
    brightBlack: '#9aa4b8',
    brightRed: '#e0949b',
    brightGreen: '#b4cf9d',
    brightYellow: '#f0d399',
    brightBlue: '#8fb0d1',
    brightMagenta: '#cba0c4',
    brightCyan: '#8fbcbb',
    brightWhite: '#eceff4',
  },
};

/** WCAG 2.x contrast ratio of two `#rrggbb` colours. */
export function contrast(a: string, b: string): number {
  const lum = (h: string) => {
    const c = [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16) / 255);
    const [r, g, bl] = c.map((x) => (x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * bl;
  };
  const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}
