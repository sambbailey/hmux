import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { describe, expect, it } from 'vitest';
import { ThemePickerComponent } from './theme-picker.component';
import { THEMES, type ThemeId, type ThemePair } from './theme';
import { TERMINAL_THEMES } from './terminal-themes';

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
  const opts = () => Array.from(el.querySelectorAll<HTMLElement>('[role=radio]'));
  const opt = (id: string) => el.querySelector<HTMLElement>(`[role=radio][data-id="${id}"]`)!;
  const list = () => el.querySelector<HTMLElement>('[role=radiogroup][aria-label="Theme"]')!;
  const key = async (k: string) => {
    (document.activeElement as HTMLElement).dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    await settle();
  };
  return { f, el, h, settle, opts, opt, list, key };
}

const ORDER = ['system', ...THEMES.filter((t) => t.kind === 'dark').map((t) => t.id), ...THEMES.filter((t) => t.kind === 'light').map((t) => t.id)];

describe('ThemePickerComponent', () => {
  it('lists System, then dark, then light themes as radio options; the saved one is checked and the tab stop', async () => {
    const { el, opts, opt } = await setup('nord');
    expect(opts().map((o) => o.dataset['id'])).toEqual(ORDER);
    expect(opt('nord').getAttribute('aria-checked')).toBe('true');
    expect(opt('dark').getAttribute('aria-checked')).toBe('false');
    expect(opts().filter((o) => o.tabIndex === 0).map((o) => o.dataset['id'])).toEqual(['nord']);
    expect(opt('gruvbox').textContent).toContain('Gruvbox');
    expect(Array.from(el.querySelectorAll('.cap')).map((c) => c.textContent!.trim())).toEqual(['Dark', 'Light']);
    expect(el.querySelector('hmx-select button[aria-label="Theme"]')).toBeNull();
  });

  it("each swatch is drawn from the theme's terminal palette; System shows its pair", async () => {
    const { opt } = await setup();
    const sw = opt('gruvbox').querySelector<HTMLElement>('.hmx-theme-swatch')!;
    const bars = Array.from(sw.querySelectorAll<HTMLElement>('i')).map((i) => i.style.background);
    const hex = (c: string) => { const d = document.createElement('i'); d.style.background = c; return d.style.background; };
    const t = TERMINAL_THEMES.gruvbox;
    expect(sw.style.background).toBe(hex(t.background!));
    expect(bars).toEqual([t.red, t.green, t.yellow, t.blue].map((c) => hex(c!)));
    expect(opt('system').querySelectorAll('.hmx-theme-swatch .hmx-theme-swatch').length).toBe(2);
  });

  it('hovering an option previews it; leaving the list ends the preview', async () => {
    const { h, opt, list, settle } = await setup();
    opt('gruvbox').dispatchEvent(new MouseEvent('mouseenter'));
    await settle();
    expect(h.previews).toEqual(['gruvbox']);
    list().dispatchEvent(new MouseEvent('mouseleave'));
    await settle();
    expect(h.previews).toEqual(['gruvbox', null]);
    expect(h.changes).toEqual([]);
  });

  it('arrow keys move by visual position and preview: right by one, down to the same column', async () => {
    const { h, opt, key } = await setup('dark');
    opt('dark').focus();
    await key('ArrowRight');
    expect(document.activeElement).toBe(opt('nord'));
    await key('ArrowDown');
    expect(document.activeElement).toBe(opt('mocha'));
    await key('ArrowUp');
    expect(document.activeElement).toBe(opt('nord'));
    expect(h.previews.slice(-3)).toEqual(['nord', 'mocha', 'nord']);
  });

  it('down from System goes to the first dark theme; End goes to the last option', async () => {
    const { opt, key } = await setup('system');
    opt('system').focus();
    await key('ArrowDown');
    expect(document.activeElement).toBe(opt('dark'));
    await key('End');
    expect(document.activeElement).toBe(opt(ORDER.at(-1)!));
  });

  it('Enter saves the focused option; Escape drops the preview', async () => {
    const { h, opt, key } = await setup('dark');
    opt('dark').focus();
    await key('ArrowRight');
    await key('Escape');
    expect(h.previews.at(-1)).toBeNull();
    opt('latte').focus();
    await key('Enter');
    expect(h.changes).toEqual(['latte']);
  });

  it('clicking an option saves it', async () => {
    const { h, opt, settle } = await setup();
    opt('rose-pine').click();
    await settle();
    expect(h.changes).toEqual(['rose-pine']);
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
