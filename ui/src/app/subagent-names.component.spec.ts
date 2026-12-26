import { ComponentFixture, TestBed } from '@angular/core/testing';
import { SubagentNamesComponent, fit, naturalWidth } from './subagent-names.component';
import type { SubName, SubState } from './subagent-names.service';

const n = (id: string, state: SubState = 'working', name = id): SubName => ({ id, name, state, tab: { type: 'running' } });

describe('naturalWidth', () => {
  const button = (drawn: number, text: number, textDrawn: number) => {
    const b = document.createElement('button');
    b.innerHTML = '<span class="t"></span>';
    Object.defineProperty(b, 'offsetWidth', { value: drawn });
    Object.defineProperty(b.firstChild!, 'scrollWidth', { value: text });
    Object.defineProperty(b.firstChild!, 'clientWidth', { value: textDrawn });
    return b;
  };
  it('counts what a shortened name would take, up to its widest', () => {
    expect(naturalWidth(button(120, 100, 100))).toBe(120);
    expect(naturalWidth(button(60, 100, 40))).toBe(120);
    expect(naturalWidth(button(200, 400, 180))).toBe(200);
  });
});

describe('fit', () => {
  it('draws all when there is room', () => expect(fit([50, 50], 100, 20, [false, false])).toEqual([true, true]));
  it('leaves room for +N', () => expect(fit([50, 50, 50], 120, 20, [false, false, false])).toEqual([true, true, false]));
  it('always draws one that needs you', () => expect(fit([50, 50, 50], 120, 20, [false, false, true])).toEqual([true, false, true]));
  it('draws none but the kept one when it is very narrow', () => expect(fit([50, 50], 10, 20, [false, true])).toEqual([false, true]));
});

describe('SubagentNamesComponent', () => {
  let f: ComponentFixture<SubagentNamesComponent>;
  let el: HTMLElement;
  let peeks: (string | null)[];
  let pins: string[];
  let stops: string[];
  const btns = () => [...el.querySelectorAll<HTMLButtonElement>('button.sn')];
  const fire = (t: Element, type: string, C: new (t: string, i?: EventInit) => Event = MouseEvent) => {
    t.dispatchEvent(new C(type, { bubbles: true, cancelable: true }));
    f.detectChanges();
  };
  const menu = () => el.querySelector<HTMLElement>('[role=menu]');

  beforeEach(() => {
    vi.useFakeTimers();
    f = TestBed.createComponent(SubagentNamesComponent);
    el = f.nativeElement;
    [peeks, pins, stops] = [[], [], []];
    f.componentInstance.peek.subscribe((x) => peeks.push(x));
    f.componentInstance.pin.subscribe((x) => pins.push(x));
    f.componentInstance.stop.subscribe((x) => stops.push(x));
    f.componentRef.setInput('names', [n('s1', 'working', 'tests'), n('s2', 'done'), n('s3', 'needs_you'), n('s4', 'failed')]);
    f.detectChanges();
  });
  afterEach(() => vi.useRealTimers());

  it('draws a mark and an accessible name for each state', () => {
    expect(btns().map((b) => b.getAttribute('aria-label'))).toEqual(['tests, working', 's2, finished', 's3, needs you', 's4, stopped']);
    expect(btns().map((b) => b.dataset['state'])).toEqual(['working', 'done', 'needs_you', 'failed']);
    expect(btns()[1].querySelector('svg.ok')).toBeTruthy();
    expect(btns()[3].querySelector('svg.ok')).toBeNull();
    expect(btns()[2].querySelector('.bang')!.textContent).toBe('!');
  });

  it('hover peeks after 120ms, leaving clears', () => {
    fire(btns()[0], 'mouseenter');
    vi.advanceTimersByTime(119);
    expect(peeks).toEqual([]);
    vi.advanceTimersByTime(1);
    expect(peeks).toEqual(['s1']);
    fire(btns()[0], 'mouseleave');
    expect(peeks).toEqual(['s1', null]);
  });

  it('a quick pass across the line never peeks', () => {
    fire(btns()[0], 'mouseenter');
    vi.advanceTimersByTime(50);
    fire(btns()[0], 'mouseleave');
    vi.advanceTimersByTime(500);
    expect(peeks.filter((p) => p)).toEqual([]);
  });

  it('focus peeks at once, blur clears, click pins', () => {
    fire(btns()[1], 'focus', FocusEvent);
    expect(peeks).toEqual(['s2']);
    fire(btns()[1], 'blur', FocusEvent);
    expect(peeks).toEqual(['s2', null]);
    btns()[1].click();
    expect(pins).toEqual(['s2']);
  });

  it('marks the pinned one', () => {
    f.componentRef.setInput('shown', 's1');
    f.detectChanges();
    expect(btns().map((b) => b.getAttribute('aria-pressed'))).toEqual(['true', 'false', 'false', 'false']);
  });

  it('right-click offers Stop only while it is going', () => {
    fire(btns()[1], 'contextmenu');
    expect(menu()).toBeNull();
    fire(btns()[0], 'contextmenu');
    menu()!.querySelector('button')!.click();
    f.detectChanges();
    expect(stops).toEqual(['s1']);
    expect(menu()).toBeNull();
  });

  it('Esc in the menu closes it and goes no further; a click elsewhere closes it too', () => {
    const outside = vi.fn();
    document.body.addEventListener('keydown', outside);
    fire(btns()[0], 'contextmenu');
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    f.detectChanges();
    expect(menu()).toBeNull();
    expect(outside).not.toHaveBeenCalled();
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(outside).toHaveBeenCalledTimes(1);
    document.body.removeEventListener('keydown', outside);
    fire(btns()[0], 'contextmenu');
    fire(document.body, 'pointerdown');
    expect(menu()).toBeNull();
  });

  it('names that do not fit go behind +N, whose rows peek and pin', () => {
    f.componentInstance['out'].set(new Set(['s2', 's4']));
    f.detectChanges();
    const more = el.querySelector<HTMLButtonElement>('.sn-more')!;
    expect(more.textContent!.trim()).toBe('+2');
    more.click();
    f.detectChanges();
    const rows = [...el.querySelectorAll<HTMLButtonElement>('.sn-pop button')];
    expect(rows.map((r) => r.textContent!.trim())).toEqual(['s2', 's4']);
    fire(rows[0], 'mouseenter');
    vi.advanceTimersByTime(120);
    expect(peeks).toEqual(['s2']);
    rows[0].click();
    f.detectChanges();
    expect(pins).toEqual(['s2']);
    expect(el.querySelector('.sn-pop')).toBeNull();
  });
});
