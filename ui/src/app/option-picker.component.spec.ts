import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { OptionPickerComponent } from './option-picker.component';

@Component({
  imports: [OptionPickerComponent],
  template: `<hmx-option-picker
    label="Effort"
    [choices]="choices()"
    [current]="current()"
    [disabled]="disabled()"
    disabledHint="no"
    [keyHint]="keyHint()"
    (pick)="picks.push($event)"
  />`,
})
class Host {
  choices = signal([{ value: 'low', name: 'Low' }, { value: 'mid', name: 'Mid' }, { value: 'high', name: 'High' }]);
  current = signal('mid');
  disabled = signal(false);
  keyHint = signal('');
  picks: string[] = [];
}

async function setup() {
  const f = TestBed.createComponent(Host);
  f.detectChanges();
  await f.whenStable();
  const el = f.nativeElement as HTMLElement;
  const btn = () => el.querySelector<HTMLButtonElement>('.hmx-pill')!;
  const list = () => el.querySelector<HTMLElement>('[role=listbox]');
  const key = (k: string) => {
    list()!.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true }));
    f.detectChanges();
  };
  return { f, el, btn, list, key };
}

describe('OptionPickerComponent', () => {
  it('shows the current choice name and marks it selected when opened', async () => {
    const { f, el, btn } = await setup();
    expect(btn().textContent!.trim()).toBe('Mid');
    btn().click();
    f.detectChanges();
    const sel = el.querySelector('[aria-selected=true]')!;
    expect(sel.getAttribute('data-value')).toBe('mid');
    expect(sel.classList).toContain('active');
  });

  it('arrows wrap, Enter picks the highlighted row and closes', async () => {
    const { f, btn, list, key } = await setup();
    btn().click();
    f.detectChanges();
    key('ArrowDown');
    key('ArrowDown');
    key('Enter');
    expect(f.componentInstance.picks).toEqual(['low']);
    expect(list()).toBeNull();
  });

  it('Escape closes without picking', async () => {
    const { f, btn, list } = await setup();
    btn().click();
    f.detectChanges();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    f.detectChanges();
    expect(list()).toBeNull();
    expect(f.componentInstance.picks).toEqual([]);
  });

  it('disabled: does not open, has the hint as title', async () => {
    const { f, btn, list } = await setup();
    f.componentInstance.disabled.set(true);
    f.detectChanges();
    expect(btn().disabled).toBe(true);
    expect(btn().getAttribute('title')).toBe('no');
    btn().click();
    f.detectChanges();
    expect(list()).toBeNull();
  });

  it('keyHint: the title names the label and its key; none without a hint', async () => {
    const { f, btn } = await setup();
    expect(btn().getAttribute('title')).toBeNull();
    f.componentInstance.keyHint.set('⌥E');
    f.detectChanges();
    expect(btn().getAttribute('title')).toBe('Effort (⌥E)');
  });

  it('keyHint: the open panel heads with the label and its key; no head without a hint', async () => {
    const { f, el, btn } = await setup();
    btn().click();
    f.detectChanges();
    expect(el.querySelector('.panel .head')).toBeNull();
    btn().click();
    f.componentInstance.keyHint.set('⌥E');
    f.detectChanges();
    btn().click();
    f.detectChanges();
    const head = el.querySelector<HTMLElement>('.panel .head')!;
    expect(head.querySelector('.head-label')!.textContent!.trim()).toBe('Effort');
    expect(head.querySelector('kbd')!.textContent!.trim()).toBe('⌥E');
    expect(head.getAttribute('aria-hidden')).toBe('true');
  });
});
