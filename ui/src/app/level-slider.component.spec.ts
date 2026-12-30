import { TestBed } from '@angular/core/testing';
import { LevelSliderComponent } from './level-slider.component';

function setup(value: number) {
  const f = TestBed.createComponent(LevelSliderComponent);
  f.componentRef.setInput('value', value);
  const moved: number[] = [];
  const picked: number[] = [];
  f.componentInstance.moved.subscribe((n) => moved.push(n));
  f.componentInstance.picked.subscribe((n) => picked.push(n));
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  const track = el.querySelector<HTMLElement>('.hmx-level')!;
  track.getBoundingClientRect = () => ({ left: 100, width: 200 }) as DOMRect;
  const at = (type: string, x: number) =>
    track.dispatchEvent(new MouseEvent(type, { clientX: x, bubbles: true, cancelable: true }));
  return { f, el, at, moved, picked };
}

describe('LevelSliderComponent', () => {
  it('marks the level and the ones under it', () => {
    const { el } = setup(6);
    expect(el.querySelector('.at')?.textContent).toBe('6');
    expect(el.querySelectorAll('.in').length).toBe(6);
  });

  it('has stops 0 to 10, and no 11', () => {
    const { el } = setup(6);
    const stops = [...el.querySelectorAll('.hmx-level > span')].map((s) => s.textContent);
    expect(stops).toEqual(['0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '10']);
    expect(el.querySelector('input')!.max).toBe('10');
  });

  it('follows a drag and picks once, on release', () => {
    const { at, moved, picked } = setup(6);
    at('pointerdown', 218);
    at('pointermove', 236);
    at('pointermove', 237);
    at('pointermove', 900);
    expect(moved).toEqual([6, 7, 10]);
    expect(picked).toEqual([]);
    at('pointerup', 900);
    expect(picked).toEqual([10]);
  });

  it('shows no focus ring from the pointer, only from the keyboard', () => {
    const { el, at, f } = setup(6);
    at('pointerdown', 230);
    f.detectChanges();
    expect(el.querySelector('.hmx-level.pointer')).not.toBeNull();
    el.querySelector('input')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight' }));
    f.detectChanges();
    expect(el.querySelector('.hmx-level.pointer')).toBeNull();
  });

  it('ignores a pointer that only passes over', () => {
    const { at, moved } = setup(6);
    at('pointermove', 110);
    expect(moved).toEqual([]);
  });

  it('picks by keyboard through the native range', () => {
    const { el, picked } = setup(6);
    const r = el.querySelector('input')!;
    r.value = '10';
    r.dispatchEvent(new Event('input'));
    expect(picked).toEqual([10]);
  });
});
