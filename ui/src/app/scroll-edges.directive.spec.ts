import { Component } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { ScrollEdgesDirective } from './scroll-edges.directive';

@Component({ imports: [ScrollEdgesDirective], template: `<div class="tabs" hmxScrollEdges><p>a</p></div>` })
class HostComponent {}

describe('ScrollEdgesDirective', () => {
  let resized: () => void;
  beforeEach(() => {
    vi.stubGlobal('ResizeObserver', class {
      constructor(cb: () => void) { resized = cb; }
      observe() {}
      disconnect() {}
    });
  });
  afterEach(() => vi.unstubAllGlobals());

  function list(scrollHeight: number) {
    const f = TestBed.createComponent(HostComponent);
    f.detectChanges();
    const el = (f.nativeElement as HTMLElement).querySelector<HTMLElement>('.tabs')!;
    Object.defineProperties(el, { clientHeight: { value: 100 }, scrollHeight: { value: scrollHeight } });
    const edges = () => ['more-above', 'more-below'].filter((c) => el.classList.contains(c));
    const scrollTo = (y: number) => {
      el.scrollTop = y;
      el.dispatchEvent(new Event('scroll'));
      return edges();
    };
    return { edges, scrollTo };
  }

  it('says which way there is more', () => {
    const { edges, scrollTo } = list(300);
    resized();
    expect(edges()).toEqual(['more-below']);
    expect(scrollTo(50)).toEqual(['more-above', 'more-below']);
    expect(scrollTo(200)).toEqual(['more-above']);
  });

  it('says nothing when everything fits', () => {
    const { edges } = list(100);
    resized();
    expect(edges()).toEqual([]);
  });
});
