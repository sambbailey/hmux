import { TestBed } from '@angular/core/testing';
import { GRIDS } from './looks';
import { MateIconComponent } from './mate-icon.component';

describe('hmx-mate-icon', () => {
  function render(inputs: Record<string, unknown>): HTMLElement {
    const f = TestBed.createComponent(MateIconComponent);
    for (const [k, v] of Object.entries(inputs)) f.componentRef.setInput(k, v);
    f.detectChanges();
    return f.nativeElement;
  }

  it('draws one rect per run of pixels, sharp, and says nothing', () => {
    const el = render({ job: 'backend', look: 'soy-sauce' });
    const svg = el.querySelector('svg')!;
    const runs = GRIDS['soy-sauce'].flatMap((row) => row.match(/#+/g) ?? []);
    expect(svg.querySelectorAll('rect')).toHaveLength(runs.length);
    expect(svg.getAttribute('shape-rendering')).toBe('crispEdges');
    expect(svg.getAttribute('width')).toBe('20');
    expect(el.getAttribute('aria-hidden')).toBe('true');
    expect(el.getAttribute('data-job')).toBe('backend');
    expect(el.getAttribute('data-look')).toBe('soy-sauce');
  });

  it('has a status dot only when given one', () => {
    expect(render({ job: 'docs', look: 'cat' }).querySelector('.dot')).toBeNull();
    expect(render({ job: 'docs', look: 'cat', dot: 'needs_you' }).querySelector('.dot')!.getAttribute('data-dot')).toBe('needs_you');
  });
});
