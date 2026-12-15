import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { describe, expect, it } from 'vitest';
import { ThemePickerComponent } from './theme-picker.component';
import { THEMES, type ThemeId, type ThemePair } from './theme';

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
  const trigger = () => el.querySelector<HTMLButtonElement>('hmx-select button[aria-label="Theme"]')!;
  const open = async () => {
    trigger().click();
    await settle();
  };
  const panel = () => el.querySelector<HTMLElement>('[role=listbox][aria-label="Theme"]')!;
  const rows = () => Array.from(panel().querySelectorAll<HTMLElement>('[role=option]'));
  const key = async (k: string) => {
    panel().dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    await settle();
  };
  return { f, el, h, settle, trigger, open, panel, rows, key };
}

describe('ThemePickerComponent', () => {
  it('shows one Theme dropdown labelled with the saved theme', async () => {
    const { el, trigger } = await setup('nord');
    expect(trigger().textContent).toContain('Nord');
    expect(el.querySelector('[role=radio]')).toBeNull();
    expect(el.querySelector('.hmx-theme-mini')).toBeNull();
  });

  it('lists every theme in THEMES order', async () => {
    const { open, rows } = await setup();
    await open();
    expect(rows().map((r) => r.textContent!.trim())).toEqual(THEMES.map((t) => t.label));
  });

  it('arrow keys preview; Escape reverts without saving', async () => {
    const { h, open, key } = await setup('dark');
    await open();
    await key('ArrowDown');
    await key('ArrowDown');
    expect(h.previews).toEqual(['light', 'nord']);
    await key('Escape');
    expect(h.previews.at(-1)).toBeNull();
    expect(h.changes).toEqual([]);
  });

  it('hovering an option does not preview', async () => {
    const { h, open, rows, settle } = await setup();
    await open();
    rows()[3].dispatchEvent(new PointerEvent('pointerenter'));
    await settle();
    expect(h.previews).toEqual([]);
  });

  it('Enter saves the highlighted theme', async () => {
    const { h, open, key } = await setup('dark');
    await open();
    await key('ArrowDown');
    await key('Enter');
    expect(h.changes).toEqual(['light']);
  });

  it('clicking an option saves it', async () => {
    const { h, open, rows, settle } = await setup();
    await open();
    rows().find((r) => r.textContent!.includes('Gruvbox'))!.click();
    await settle();
    expect(h.changes).toEqual(['gruvbox']);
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
