import { PaneLoading } from './pane-loading.service';

describe('PaneLoading', () => {
  it('tracks which agents have a pane that is still connecting', () => {
    const p = new PaneLoading();
    expect(p.ids().size).toBe(0);
    p.set('a1', true);
    p.set('a2', true);
    expect([...p.ids()].sort()).toEqual(['a1', 'a2']);
    p.set('a1', false);
    expect([...p.ids()]).toEqual(['a2']);
  });

  it('keeps the same set when nothing changes, so dependants do not recompute', () => {
    const p = new PaneLoading();
    p.set('a1', true);
    const before = p.ids();
    p.set('a1', true);
    p.set('missing', false);
    expect(p.ids()).toBe(before);
  });
});
