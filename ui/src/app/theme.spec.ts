import { describe, expect, it, vi } from 'vitest';
import { DEFAULT_PAIR, THEMES, applyTheme, isTheme, mirrorPair, mirrorTheme, readStoredPair, readStoredTheme, resolveTheme, systemPrefersDark } from './theme';

describe('theme', () => {
  it('readStoredTheme falls back to dark on junk and keeps system', () => {
    expect(readStoredTheme({ getItem: () => null })).toBe('dark');
    expect(readStoredTheme({ getItem: () => 'bogus' })).toBe('dark');
    expect(readStoredTheme({ getItem: () => 'rose-pine' })).toBe('rose-pine');
    expect(readStoredTheme({ getItem: () => { throw new Error('denied'); } })).toBe('dark');
    expect(readStoredTheme({ getItem: () => 'nord' })).toBe('nord');
    expect(readStoredTheme({ getItem: () => 'system' })).toBe('system');
  });

  it('applyTheme sets data-theme on the root; mirrorTheme stores the setting', () => {
    const root = document.createElement('html');
    const set = vi.fn();
    applyTheme('light', root);
    expect(root.dataset['theme']).toBe('light');
    mirrorTheme('system', { setItem: set });
    expect(set).toHaveBeenCalledWith('hmux.theme', 'system');
    expect(() => mirrorTheme('dark', { setItem: () => { throw new Error('full'); } })).not.toThrow();
  });

  it('resolveTheme maps system to dark or light, never nord', () => {
    expect(resolveTheme('system', true)).toBe('dark');
    expect(resolveTheme('system', false)).toBe('light');
    expect(resolveTheme('nord', false)).toBe('nord');
    expect(resolveTheme('light', true)).toBe('light');
  });

  it('systemPrefersDark reads the media query and defaults to dark if unavailable', () => {
    expect(systemPrefersDark(() => ({ matches: false }))).toBe(false);
    expect(systemPrefersDark(() => ({ matches: true }))).toBe(true);
    expect(systemPrefersDark(() => { throw new Error('no matchMedia'); })).toBe(true);
  });

  it('resolveTheme uses the System pair', () => {
    const pair = { dark: 'mocha', light: 'latte' } as const;
    expect(resolveTheme('system', true, pair)).toBe('mocha');
    expect(resolveTheme('system', false, pair)).toBe('latte');
    expect(resolveTheme('gruvbox', false, pair)).toBe('gruvbox');
  });

  it('readStoredPair resets a missing, junk or wrong-kind side alone', () => {
    expect(readStoredPair({ getItem: () => null })).toEqual(DEFAULT_PAIR);
    expect(readStoredPair({ getItem: () => '{oops' })).toEqual(DEFAULT_PAIR);
    expect(readStoredPair({ getItem: () => '{"dark":"latte","light":"latte"}' })).toEqual({ dark: 'dark', light: 'latte' });
    expect(readStoredPair({ getItem: () => '{"dark":"mocha","light":"solarized-light"}' })).toEqual({ dark: 'mocha', light: 'solarized-light' });
    const set = vi.fn();
    mirrorPair({ dark: 'mocha', light: 'latte' }, { setItem: set });
    expect(set).toHaveBeenCalledWith('hmux.themePair', '{"dark":"mocha","light":"latte"}');
  });

  it('THEMES lists every theme in picker order with its kind', () => {
    expect(THEMES.map((t) => t.label)).toEqual([
      'System', 'Dark', 'Light', 'Nord', 'Tokyo Night', 'Catppuccin Mocha', 'Gruvbox', 'Rosé Pine',
      'Kanagawa Wave', 'Kanagawa Dragon', 'Everforest', 'GitHub Dark Dimmed', 'Gruvbox Material', 'Cutie Pro', 'Catppuccin Latte', 'Solarized Light',
    ]);
    expect(THEMES.filter((t) => t.kind === 'light').map((t) => t.id)).toEqual(['light', 'latte', 'solarized-light']);
    expect(isTheme('system') && isTheme('nord') && !isTheme('Dark')).toBe(true);
  });
});
