import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { describe, expect, it } from 'vitest';
import { ThemePickerComponent } from './theme-picker.component';
import type { ThemeId, ThemePair } from './theme';

@Component({
  imports: [ThemePickerComponent],
  template: `<hmx-theme-picker [value]="val()" [pair]="pair()"
    (changed)="changes.push($event)" (pairChanged)="pairs.push($event)"
    (previewed)="previews.push($event)" (previewEnded)="previews.push(null)" />`,
})
class Host {
  val = signal<ThemeId>('dark');
  pair = signal<ThemePair>({ dark: 'dark', light: 'light' });
  changes: ThemeId[] = [];
  pairs: ThemePair[] = [];
  previews: (ThemeId | null)[] = [];
}

async function setup(val: ThemeId = 'dark') {
  const f = TestBed.createComponent(Host);
  f.componentInstance.val.set(val);
  f.detectChanges();
  await f.whenStable();
  const el: HTMLElement = f.nativeElement;
  const h = f.componentInstance;
  const settle = async () => {
    f.detectChanges();
    await f.whenStable();
  };
  const cards = () => Array.from(el.querySelectorAll<HTMLButtonElement>('[role=radio]'));
  const card = (id: string) => el.querySelector<HTMLButtonElement>(`[role=radio][data-id="${id}"]`)!;
  const grid = () => el.querySelector<HTMLElement>('[role=radiogroup]')!;
  const key = async (k: string) => {
    (document.activeElement as HTMLElement).dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    await settle();
  };
  const filter = async (label: string) => {
    Array.from(el.querySelectorAll<HTMLButtonElement>('.seg button')).find((b) => b.textContent!.trim() === label)!.click();
    await settle();
  };
  return { f, el, h, settle, cards, card, grid, key, filter };
}

describe('ThemePickerComponent', () => {
  it('shows every theme as a radio card with a live mini-window; the saved one is checked', async () => {
    const { cards, card } = await setup('nord');
    expect(cards().map((c) => c.dataset['id'])).toEqual([
      'system', 'dark', 'light', 'nord', 'tokyo-night', 'mocha', 'gruvbox', 'rose-pine', 'latte', 'solarized-light',
    ]);
    expect(card('nord').getAttribute('aria-checked')).toBe('true');
    expect(card('dark').getAttribute('aria-checked')).toBe('false');
    expect(card('nord').tabIndex).toBe(0);
    expect(card('dark').tabIndex).toBe(-1);
    expect(card('gruvbox').querySelector('.hmx-theme-mini')!.getAttribute('data-theme')).toBe('gruvbox');
    expect(card('gruvbox').textContent).toContain('Gruvbox');
  });

  it('hovering a card previews it; leaving the grid ends the preview', async () => {
    const { h, card, grid, settle } = await setup();
    card('gruvbox').dispatchEvent(new MouseEvent('mouseenter'));
    await settle();
    expect(h.previews).toEqual(['gruvbox']);
    grid().dispatchEvent(new MouseEvent('mouseleave'));
    await settle();
    expect(h.previews).toEqual(['gruvbox', null]);
    expect(h.changes).toEqual([]);
  });

  it('arrow keys move focus and preview: right by one, down by a row of three', async () => {
    const { h, card, key } = await setup('dark');
    card('dark').focus();
    await key('ArrowRight');
    expect(document.activeElement).toBe(card('light'));
    await key('ArrowDown');
    expect(document.activeElement).toBe(card('mocha'));
    expect(h.previews.slice(-2)).toEqual(['light', 'mocha']);
  });

  it('Enter saves the focused card; Escape drops the preview', async () => {
    const { h, card, key } = await setup('dark');
    card('dark').focus();
    await key('ArrowRight');
    await key('Escape');
    expect(h.previews.at(-1)).toBeNull();
    card('latte').focus();
    await key('Enter');
    expect(h.changes).toEqual(['latte']);
  });

  it('clicking a card saves it', async () => {
    const { h, card, settle } = await setup();
    card('rose-pine').click();
    await settle();
    expect(h.changes).toEqual(['rose-pine']);
  });

  it('the Light filter keeps System and light themes; the saved theme stays saved', async () => {
    const { h, cards, filter } = await setup('mocha');
    await filter('Light');
    expect(cards().map((c) => c.dataset['id'])).toEqual(['system', 'light', 'latte', 'solarized-light']);
    expect(cards()[0].tabIndex).toBe(0);
    expect(h.changes).toEqual([]);
    await filter('Dark');
    expect(cards().map((c) => c.dataset['id'])).toEqual(['system', 'dark', 'nord', 'tokyo-night', 'mocha', 'gruvbox', 'rose-pine']);
  });

  it('System shows pair pickers limited by kind; changing one emits the new pair', async () => {
    const none = await setup('dark');
    expect(none.el.querySelector('.pair')).toBeNull();
    const { h, el, settle } = await setup('system');
    const triggers = el.querySelectorAll<HTMLButtonElement>('.pair hmx-select button.trigger');
    expect(Array.from(triggers).map((t) => t.getAttribute('aria-label'))).toEqual(['System dark theme', 'System light theme']);
    triggers[0].click();
    await settle();
    const labels = Array.from(el.querySelectorAll('.pair .panel .row .label')).map((l) => l.textContent);
    expect(labels).toEqual(['Dark', 'Nord', 'Tokyo Night', 'Catppuccin Mocha', 'Gruvbox', 'Rosé Pine']);
    Array.from(el.querySelectorAll<HTMLElement>('.pair .panel .row')).find((r) => r.textContent!.includes('Gruvbox'))!.click();
    await settle();
    expect(h.pairs).toEqual([{ dark: 'gruvbox', light: 'light' }]);
  });
});
