import { describe, expect, it, vi } from 'vitest';
import { THEMES, applyTheme, isTheme, mirrorTheme, readStoredTheme, resolveTheme, systemPrefersDark } from './theme';

describe('theme', () => {
  it('readStoredTheme falls back to dark on junk and keeps system', () => {
    expect(readStoredTheme({ getItem: () => null })).toBe('dark');
    expect(readStoredTheme({ getItem: () => 'solarized' })).toBe('dark');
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

  it('THEMES lists System, Dark, Light, Nord in order', () => {
    expect(THEMES.map((t) => t.label)).toEqual(['System', 'Dark', 'Light', 'Nord']);
    expect(isTheme('system') && isTheme('nord') && !isTheme('Dark')).toBe(true);
  });
});
