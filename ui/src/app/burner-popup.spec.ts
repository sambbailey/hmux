import { Component } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { BurnerAnchorDirective, BurnerPopup } from './burner-popup';

@Component({
  imports: [BurnerAnchorDirective],
  template: `<div class="tab" (click)="tabClicks = tabClicks + 1"><span class="a" [hmxBurnerAnchor]="id"><button type="button">x</button></span></div>`,
})
class Host {
  id: string | null = 'l';
  tabClicks = 0;
}

describe('BurnerPopup', () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  function setup(id: string | null = 'l') {
    const f = TestBed.createComponent(Host);
    f.componentInstance.id = id;
    f.detectChanges();
    const p = TestBed.inject(BurnerPopup);
    const a = (f.nativeElement as HTMLElement).querySelector<HTMLElement>('.a')!;
    const at = (type: string) => a.dispatchEvent(new Event(type));
    return { f, a, at, open: () => p.shown()?.leadId ?? null, p };
  }

  it('opens after a short rest, and stays while the pointer is on the list', () => {
    const { at, open, p } = setup();
    at('pointerenter');
    vi.advanceTimersByTime(119);
    expect(open()).toBeNull();
    vi.advanceTimersByTime(1);
    expect(open()).toBe('l');
    at('pointerleave');
    p.keep();
    vi.advanceTimersByTime(1_000);
    expect(open()).toBe('l');
    p.leave();
    vi.advanceTimersByTime(1_000);
    expect(open()).toBeNull();
  });

  it('a pointer passing by opens nothing', () => {
    const { at, open } = setup();
    at('pointerenter');
    vi.advanceTimersByTime(50);
    at('pointerleave');
    vi.advanceTimersByTime(1_000);
    expect(open()).toBeNull();
  });

  it('opens on focus and on click, without the click reaching the tab', () => {
    const { a, open, f, p } = setup();
    a.dispatchEvent(new Event('focusin'));
    expect(open()).toBe('l');
    p.hide();
    a.querySelector('button')!.click();
    expect(open()).toBe('l');
    expect(f.componentInstance.tabClicks).toBe(0);
  });

  it('Esc closes it and goes no further', () => {
    const { a, open } = setup();
    const heard = vi.fn();
    document.body.addEventListener('keydown', heard);
    const esc = () => document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    a.querySelector('button')!.click();
    TestBed.tick();
    esc();
    expect(open()).toBeNull();
    expect(heard).not.toHaveBeenCalled();
    TestBed.tick();
    esc();
    expect(heard).toHaveBeenCalledTimes(1);
    document.body.removeEventListener('keydown', heard);
  });

  it('without subagents it does nothing, and lets the click through', () => {
    const { a, at, open, f } = setup(null);
    at('pointerenter');
    a.querySelector('button')!.click();
    vi.advanceTimersByTime(1_000);
    expect(open()).toBeNull();
    expect(f.componentInstance.tabClicks).toBe(1);
  });
});
