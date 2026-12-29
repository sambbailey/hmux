import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { WorkspaceDto } from '../api.service';
import { LOCAL } from '../transport-routing';
import { OverviewViewService } from './overview-view.service';
import { clearedKey, Group } from './sidebar-model';
import { openTicket } from './testing';

const group = (id: string, working: number): Group => ({ ws: { id, name: id, path: '/', agents: [], groups: [] } as WorkspaceDto, rows: [], idle: [], counts: { quiet: 0, working, done: 0 } });
const fresh = () => {
  TestBed.resetTestingModule();
  return TestBed.inject(OverviewViewService);
};

describe('OverviewViewService', () => {
  beforeEach(() => localStorage.clear());
  afterEach(() => vi.restoreAllMocks());

  it('a workspace nobody folded is folded only while nothing goes on in it', () => {
    const s = fresh();
    expect([s.isFolded(group('a', 1)), s.isFolded(group('a', 0))]).toEqual([false, true]);
  });

  it('a fold by hand stays, whatever goes on, and after a restart', () => {
    fresh().toggleFold(group('a', 1));
    const s = fresh();
    expect([s.isFolded(group('a', 1)), s.isFolded(group('a', 0)), s.isFolded(group('b', 1))]).toEqual([true, true, false]);
    s.toggleFold(group('a', 1));
    expect(fresh().isFolded(group('a', 0))).toBe(false);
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

  it('a cleared ticket stays cleared for a day; finished again, it shows', () => {
    const now = Date.now();
    const x = { connection: LOCAL, t: openTicket({ id: 1, state: 'done', sinceMs: now - 1000 }) };
    const old = { connection: LOCAL, t: openTicket({ id: 2, state: 'done', sinceMs: now - 24 * 3_600_000 - 1 }) };
    fresh().clear([x, old]);
    const s = fresh();
    expect([...s.cleared()]).toEqual([clearedKey(x)]);
    expect(s.cleared().has(clearedKey({ ...x, t: { ...x.t, sinceMs: now } }))).toBe(false);
  });

  it('junk or no storage gives the defaults', () => {
    for (const k of ['folds', 'width', 'rail', 'cleared']) localStorage.setItem(`hmux.overview.${k}`, '{nope');
    const check = () => {
      const s = fresh();
      expect([s.width(), s.rail(), s.cleared().size, s.isFolded(group('a', 1))]).toEqual([320, false, 0, false]);
      return s;
    };
    check();
    for (const k of ['folds', 'cleared', 'width']) localStorage.setItem(`hmux.overview.${k}`, '7');
    localStorage.setItem('hmux.overview.width', '"x"');
    check();
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => { throw new Error('off'); });
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => { throw new Error('off'); });
    const s = check();
    s.toggleFold(group('a', 1));
    expect(s.isFolded(group('a', 1))).toBe(true);
  });

  it('an agent and a merged ticket are never both open', () => {
    const s = fresh();
    s.show('a');
    s.showMerged('t:w:1');
    expect([s.panel(), s.merged()]).toEqual([null, 't:w:1']);
    s.show('a');
    expect([s.panel(), s.merged()]).toEqual(['a', null]);
  });
});
