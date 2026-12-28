import { TestBed } from '@angular/core/testing';
import { BurnerRowComponent } from './burner-row.component';
import type { Burner } from './burners';

function render(burners: Burner[], o: { rail?: boolean; finished?: number } = {}) {
  const f = TestBed.createComponent(BurnerRowComponent);
  f.componentRef.setInput('burners', burners);
  for (const [k, v] of Object.entries(o)) f.componentRef.setInput(k, v);
  f.detectChanges();
  return f.nativeElement as HTMLElement;
}
const many = (n: number, state: Burner['state'] = 'active') => Array.from({ length: n }, (_, i): Burner => ({ id: `${i}`, name: `${i}`, state }));

describe('BurnerRowComponent', () => {
  it('draws one dot per subagent in its heat, and says how many', () => {
    const el = render([...many(2), { id: 'q', name: 'q', state: 'quiet' }]);
    expect(Array.from(el.querySelectorAll('.hmx-heat')).map((d) => d.getAttribute('data-heat'))).toEqual(['active', 'active', 'quiet']);
    expect(el.querySelector('button')!.getAttribute('aria-label')).toBe('Show 3 agents');
    expect(el.querySelector('.n')).toBeNull();
  });

  it('more than three become one dot and their number, on the rail too', () => {
    for (const rail of [false, true]) {
      expect(render(many(3), { rail }).querySelectorAll('.hmx-heat').length).toBe(3);
      const el = render([...many(5), { id: 'q', name: 'q', state: 'quiet' }], { rail });
      expect(Array.from(el.querySelectorAll('.hmx-heat')).map((d) => d.getAttribute('data-heat'))).toEqual(['quiet']);
      expect(el.querySelector('.n')!.textContent).toBe('6');
      expect(el.querySelector('button')!.getAttribute('aria-label')).toBe('Show 6 agents');
    }
  });

  it('with none working, a quiet mark leads to the finished ones; not on the rail', () => {
    const el = render([], { finished: 2 });
    expect(el.querySelector('.fin')!.textContent!.trim()).toBe('✓ 2');
    expect(el.querySelector('button')!.getAttribute('aria-label')).toBe('Show 2 finished agents');
    expect(render(many(1), { finished: 2 }).querySelector('.fin')).toBeNull();
    expect(render([], { finished: 2, rail: true }).querySelector('button')).toBeNull();
    expect(render([]).querySelector('button')).toBeNull();
  });
});
