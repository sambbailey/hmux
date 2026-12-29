import { TestBed } from '@angular/core/testing';
import { tileColour } from './rail';
import { WorkspaceTileComponent } from './workspace-tile.component';

const tile = (ws: { id: string; name: string; isHome?: boolean }, size?: 18 | 24 | 26): HTMLElement => {
  const f = TestBed.createComponent(WorkspaceTileComponent);
  f.componentRef.setInput('ws', ws);
  if (size) f.componentRef.setInput('size', size);
  f.detectChanges();
  return f.nativeElement;
};

describe('WorkspaceTileComponent', () => {
  it('has the workspace’s letters and its own colour, unseen by a screen reader', () => {
    const el = tile({ id: 'w1', name: 'hmux' });
    expect(el.textContent!.trim()).toBe('Hm');
    expect(el.style.getPropertyValue('--tint')).toBe(tileColour('w1'));
    expect(el.getAttribute('aria-hidden')).toBe('true');
    expect(tile({ id: 'w2', name: 'docs site' }).textContent!.trim()).toBe('DS');
  });
  it('Home has a house', () => {
    const el = tile({ id: 'home', name: 'Home', isHome: true });
    expect(el.querySelector('svg')).toBeTruthy();
    expect(el.textContent!.trim()).toBe('');
    expect(el.style.getPropertyValue('--tint')).toBe('var(--ident-home)');
  });
  it('comes in three sizes', () => {
    const ws = { id: 'w', name: 'x' };
    expect([tile(ws), tile(ws, 24), tile(ws, 26)].map((e) => e.dataset['size'])).toEqual(['18', '24', '26']);
  });
  it('identity hues render through --ident-strength so Light/Nord can soften them', () => {
    const css = (WorkspaceTileComponent as unknown as { ɵcmp: { styles: string[] } }).ɵcmp.styles.join('').replaceAll('%NS%', '').replace(/\s+/g, ' ');
    expect(css).toContain('color: color-mix(in oklab, var(--tint) var(--ident-strength), var(--text))');
  });
});
