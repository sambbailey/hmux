import { TicketTabsService } from './ticket-tabs.service';

function memStorage(): Storage {
  const m = new Map<string, string>();
  return {
    get length() { return m.size; },
    clear: () => m.clear(),
    getItem: (k: string) => m.get(k) ?? null,
    key: (i: number) => [...m.keys()][i] ?? null,
    removeItem: (k: string) => void m.delete(k),
    setItem: (k: string, v: string) => void m.set(k, v),
  };
}

describe('TicketTabsService', () => {
  it('open_with_plan_marks_wantsPlan_until_cleared', () => {
    const s = new TicketTabsService(memStorage());
    s.open('w', 5, { plan: true });
    s.open('w', 6);
    expect(s.wantsPlan('w', 5)).toBe(true);
    expect(s.wantsPlan('w', 6)).toBe(false);
    s.clearPlan('w', 5);
    expect(s.wantsPlan('w', 5)).toBe(false);
  });

  it('open adds a tab once and makes it active', () => {
    const s = new TicketTabsService(memStorage());
    s.open('w', 42);
    s.open('w', 42);
    expect(s.tabs('w')).toEqual([42]);
    expect(s.active()).toEqual({ ws: 'w', id: 42 });
  });

  it('closing the active tab clears active', () => {
    const s = new TicketTabsService(memStorage());
    s.open('w', 42);
    s.close('w', 42);
    expect(s.tabs('w')).toEqual([]);
    expect(s.active()).toBeNull();
  });

  it('prune drops tabs whose ticket is gone, and the active one with them', () => {
    const s = new TicketTabsService(memStorage());
    s.open('w', 1);
    s.open('w', 2);
    s.prune('w', new Set([1]));
    expect(s.tabs('w')).toEqual([1]);
    expect(s.active()).toBeNull();
  });

  it('activate(null) leaves tabs open; activeFor remembers each workspace', () => {
    const s = new TicketTabsService(memStorage());
    s.open('a', 1);
    s.open('b', 2);
    expect(s.activeFor('a')).toBe(1);
    s.activate('b', null);
    expect(s.tabs('b')).toEqual([2]);
    expect(s.active()).toBeNull();
    expect(s.activeFor('b')).toBeNull();
  });

  it('tabs are per workspace and survive a new instance on the same storage', () => {
    const st = memStorage();
    const s = new TicketTabsService(st);
    s.open('a', 1);
    s.open('a', 3);
    const again = new TicketTabsService(st);
    expect(again.tabs('a')).toEqual([1, 3]);
    expect(again.tabs('b')).toEqual([]);
    expect(again.active()).toBeNull();
  });

  it('corrupt storage reads as no tabs', () => {
    const st = memStorage();
    st.setItem('hmux.ticketTabs.w', '{nope');
    expect(new TicketTabsService(st).tabs('w')).toEqual([]);
    st.setItem('hmux.ticketTabs.w', '["x", 2]');
    expect(new TicketTabsService(st).tabs('w')).toEqual([2]);
  });

  it('hide takes the tab off screen but remembers it for its workspace', () => {
    const s = new TicketTabsService(memStorage());
    s.open('a', 1);
    s.hide();
    expect(s.active()).toBeNull();
    expect(s.activeFor('a')).toBe(1);
  });
});
