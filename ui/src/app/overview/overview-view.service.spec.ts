import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import type { AgentDto, WorkspaceDto } from '../api.service';
import { SimStore } from '../sim/sim-store';
import { WorkspaceStore } from '../workspace-store';
import { OverviewViewService } from './overview-view.service';

const fresh = () => {
  TestBed.resetTestingModule();
  return TestBed.inject(OverviewViewService);
};

describe('OverviewViewService', () => {
  beforeEach(() => localStorage.clear());
  afterEach(() => vi.restoreAllMocks());

  it('nothing is folded until somebody folds it, and that stays after a restart', () => {
    expect(fresh().isFolded('a')).toBe(false);
    fresh().setFold('a', true);
    expect([fresh().isFolded('a'), fresh().isFolded('b')]).toEqual([true, false]);
  });

  it('the width stays usable, and null is the usual one', () => {
    const s = fresh();
    expect(s.width()).toBe(320);
    s.setWidth(900);
    expect(fresh().width()).toBe(480);
    s.setWidth(10);
    expect(s.width()).toBe(260);
    s.setWidth(null);
    expect([s.width(), fresh().width()]).toEqual([320, 320]);
  });

  it('collapsed or not is its own to remember', () => {
    fresh().toggleRail();
    expect(fresh().rail()).toBe(true);
    expect(localStorage.getItem('hmux.sideRail')).toBeNull();
  });

  it('open when hmux quit, it is open again on the same agent; closed, it stays closed', () => {
    expect(fresh().visible()).toBe(false);
    const s = fresh();
    s.open('a1');
    s.show('b1');
    const again = fresh();
    expect([again.visible(), again.panel()]).toEqual([true, 'b1']);
    again.close();
    const closed = fresh();
    expect([closed.visible(), closed.panel()]).toEqual([false, null]);
  });

  it('in a narrow window it is open again on its list', () => {
    vi.stubGlobal('innerWidth', 600);
    const s = fresh();
    s.open();
    s.show('b1');
    const again = fresh();
    expect([again.visible(), again.panel()]).toEqual([true, null]);
    vi.unstubAllGlobals();
  });

  it('junk or no storage gives the defaults', () => {
    for (const k of ['folds', 'width', 'rail']) localStorage.setItem(`hmux.overview.${k}`, '{nope');
    const check = () => {
      const s = fresh();
      expect([s.width(), s.rail(), s.isFolded('a')]).toEqual([320, false, false]);
      return s;
    };
    check();
    for (const k of ['folds', 'width']) localStorage.setItem(`hmux.overview.${k}`, '7');
    localStorage.setItem('hmux.overview.width', '"x"');
    check();
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => { throw new Error('off'); });
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => { throw new Error('off'); });
    const s = check();
    s.setFold('a', true);
    expect(s.isFolded('a')).toBe(true);
  });

  describe('split', () => {
    const agent = (id: string, over: Partial<AgentDto> = {}) => ({ id, name: id, status: 'idle', kind: 'acp', ...over }) as AgentDto;
    const leaf = (agentId: string) => ({ type: 'leaf', agentId }) as const;
    function on(id: string, b: string) {
      TestBed.resetTestingModule();
      TestBed.configureTestingModule({ providers: [{ provide: SimStore, useValue: { tabs: () => [{ id: 'sim', name: 'iPhone', udid: 'u', kind: 'simulator' }] } }] });
      const s = TestBed.inject(OverviewViewService);
      const ws: WorkspaceDto = {
        id: 'w', name: 'w', path: '/w', agents: [agent('a'), agent('b'), agent('rev', { reviewOf: 'a' }), agent('solo')],
        groups: [{ id: 'g', tree: { type: 'split', dir: 'row', ratio: 0.5, a: leaf('a'), b: leaf(b) } }],
      };
      TestBed.inject(WorkspaceStore).workspaces.set([ws]);
      s.open();
      s.show(id);
      return s;
    }

    it('every agent of it is up here, and only those', () => {
      const s = on('a', 'b');
      expect(['a', 'b', 'rev', 'solo'].map((x) => s.holds(x))).toEqual([true, true, false, false]);
      s.show('solo');
      expect([s.split(), s.holds('a'), s.holds('solo')]).toEqual([null, false, true]);
      s.close();
      expect(s.holds('solo')).toBe(false);
    });

    it('a reviewer shows in its lead’s cell', () => {
      const s = on('rev', 'b');
      expect([s.split()?.cell, s.split()?.child?.agent.id]).toEqual(['a', 'rev']);
      // A click in that cell is not a change to the lead.
      s.focusCell('a');
      expect(s.panel()).toBe('rev');
      s.focusCell('b');
      expect(s.panel()).toBe('b');
    });

    it('a simulator in it can have the keyboard; the agent stays', () => {
      const s = on('a', 'sim');
      s.focusCell('sim');
      expect([s.panel(), s.sim()]).toEqual(['a', 'sim']);
      s.focusCell('a');
      expect([s.panel(), s.sim()]).toEqual(['a', null]);
    });

    it('a split whose other member is gone is none', () => {
      expect(on('a', 'gone').split()).toBeNull();
    });
  });
});
