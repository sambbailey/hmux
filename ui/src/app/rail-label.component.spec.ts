import { TestBed } from '@angular/core/testing';
import { RailLabelComponent } from './rail-label.component';

describe('RailLabelComponent', () => {
  const at = async (rect: Partial<DOMRect>) => {
    const tab = document.body.appendChild(document.createElement('div'));
    tab.getBoundingClientRect = () => rect as DOMRect;
    const f = TestBed.createComponent(RailLabelComponent);
    const host = f.nativeElement as HTMLElement;
    Object.defineProperty(host, 'offsetHeight', { value: 28 });
    f.componentRef.setInput('label', { tab, name: 'zsh', state: 'Terminal', stopped: false, hint: '⌘3' });
    f.detectChanges();
    await f.whenStable();
    tab.remove();
    return host;
  };

  it('sits_beside_its_tab_centred', async () => {
    const host = await at({ right: 46, top: 100, height: 36 });
    expect([host.style.left, host.style.top]).toEqual(['54px', '104px']);
    expect(host.getAttribute('role')).toBe('tooltip');
    expect(host.querySelector('.state.stopped')).toBeNull();
  });

  it('stays_inside_the_window', async () => {
    const host = await at({ right: 46, top: window.innerHeight - 10, height: 36 });
    expect(host.style.top).toBe(`${window.innerHeight - 36}px`);
  });
});
