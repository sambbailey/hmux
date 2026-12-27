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
    expect(el.querySelector('.more')).toBeNull();
  });

  it('folds what does not fit, sooner on the rail', () => {
    expect(render(many(25)).querySelector('.more')!.textContent).toBe('+9');
    expect(render(many(16)).querySelector('.more')).toBeNull();
    expect(render(many(16), { rail: true }).querySelector('.more')!.textContent).toBe('+3');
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
