import { TestBed } from '@angular/core/testing';
import { AcpSubagentDto } from './api.service';
import { DONE_MS, SubagentNames } from './subagent-names.service';

const sub = (id: string, over: Partial<AcpSubagentDto> = {}): AcpSubagentDto => ({
  id,
  name: id,
  state: { type: 'running' },
  running: true,
  needsYou: false,
  ownerTouched: false,
  teammate: false,
  ended: false,
  tidied: false,
  worktreeBranch: null,
  agent: { id, name: id, status: 'running', kind: 'acp', parentId: 'c1' },
  ...over,
});
const finished = (id: string) => sub(id, { running: false, state: { type: 'ready' } });
const asking = (id: string) => sub(id, { running: false, needsYou: true, state: { type: 'permission', request_id: 'r1', title: 'Run ls', options: [] } });

describe('SubagentNames', () => {
  let s: SubagentNames;
  const ids = () => s.names('c1').map((n) => n.id);
  const states = () => s.names('c1').map((n) => n.state);
  beforeEach(() => (s = TestBed.inject(SubagentNames)));

  it('lists plain subagents in order, without teammates', () => {
    s.update('c1', [sub('a'), sub('m', { teammate: true }), sub('b')]);
    expect(ids()).toEqual(['a', 'b']);
    expect(s.names('other')).toEqual([]);
  });

  it('counts only the working ones', () => {
    s.update('c1', [sub('a'), sub('b'), sub('c')]);
    s.update('c1', [sub('a'), finished('b'), asking('c')]);
    expect(states()).toEqual(['working', 'done', 'needs_you']);
    expect(s.working('c1')).toBe(1);
    expect(s.working('other')).toBe(0);
  });

  it('carries the tab state, for the cards', () => {
    s.update('c1', [asking('a')]);
    expect(s.names('c1')[0].tab).toMatchObject({ type: 'permission', request_id: 'r1' });
  });

  it('a crashed one is failed, not done', () => {
    s.update('c1', [sub('a')]);
    s.update('c1', [sub('a', { running: false, state: { type: 'crashed', stderr_tail: '' } })]);
    expect(states()).toEqual(['failed']);
  });

  it('ones already finished in the first listing (a relaunch) are not listed', () => {
    s.update('c1', [finished('old'), sub('a')]);
    expect(ids()).toEqual(['a']);
  });

  it('one that starts and finishes between two listings is still listed', () => {
    s.update('c1', [sub('a')]);
    s.update('c1', [sub('a'), finished('quick')]);
    expect(ids()).toEqual(['a', 'quick']);
  });

  it('clearFinished drops finished names and keeps working ones', () => {
    s.update('c1', [sub('a'), sub('b'), sub('c')]);
    s.update('c1', [sub('a'), finished('b'), asking('c')]);
    s.clearFinished('c1');
    expect(ids()).toEqual(['a', 'c']);
  });

  it('a cleared one that works again is listed, and stays when it finishes again', () => {
    s.update('c1', [sub('a')]);
    s.update('c1', [finished('a')]);
    s.clearFinished('c1');
    expect(ids()).toEqual([]);
    s.update('c1', [sub('a')]);
    expect(ids()).toEqual(['a']);
    s.update('c1', [finished('a')]);
    expect(states()).toEqual(['done']);
  });

  it('hideWhenDone keeps the name until it stops, then drops it', () => {
    s.update('c1', [sub('a')]);
    s.hideWhenDone('c1', 'a');
    s.update('c1', [sub('a')]);
    expect(ids()).toEqual(['a']);
    s.update('c1', [finished('a')]);
    expect(ids()).toEqual([]);
  });

  describe('two minutes after finishing', () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it('a finished name goes, also when it is listed again meanwhile', () => {
      s.update('c1', [sub('a'), sub('b')]);
      s.update('c1', [finished('a'), sub('b')]);
      vi.advanceTimersByTime(DONE_MS - 1);
      s.update('c1', [finished('a'), sub('b')]);
      expect(ids()).toEqual(['a', 'b']);
      vi.advanceTimersByTime(1);
      expect(ids()).toEqual(['b']);
      s.update('c1', [finished('a'), sub('b')]);
      expect(ids()).toEqual(['b']);
    });

    it('a failed one stays', () => {
      s.update('c1', [sub('a')]);
      s.update('c1', [sub('a', { running: false, state: { type: 'crashed', stderr_tail: '' } })]);
      vi.advanceTimersByTime(DONE_MS * 2);
      expect(states()).toEqual(['failed']);
    });

    it('one being looked at stays until it no longer is', () => {
      s.update('c1', [sub('a')]);
      s.update('c1', [finished('a')]);
      s.setViewed('c1', ['a']);
      vi.advanceTimersByTime(DONE_MS);
      expect(ids()).toEqual(['a']);
      s.setViewed('c1', []);
      expect(ids()).toEqual([]);
    });

    it('one that works again gets the full time after its next finish', () => {
      s.update('c1', [sub('a')]);
      s.update('c1', [finished('a')]);
      vi.advanceTimersByTime(DONE_MS - 1);
      s.update('c1', [sub('a')]);
      vi.advanceTimersByTime(DONE_MS);
      expect(states()).toEqual(['working']);
      s.update('c1', [finished('a')]);
      vi.advanceTimersByTime(DONE_MS - 1);
      expect(ids()).toEqual(['a']);
      vi.advanceTimersByTime(1);
      expect(ids()).toEqual([]);
    });
  });
});

describe('SubagentNames party', () => {
  let s: SubagentNames;
  beforeEach(() => (s = TestBed.inject(SubagentNames)));
  const mate = (id: string, over: Partial<AcpSubagentDto> = {}) => sub(id, { teammate: true, ...over });

  it('is the teammates still on the team, with their characters and states', () => {
    const quiet = { running: false, state: { type: 'ready' } as const };
    s.update('c1', [
      mate('ui'), sub('helper'), mate('gone', { ...quiet, ended: true }),
      mate('qa', { running: false, needsYou: true }), mate('idle', quiet),
      mate('a', { running: false, state: { type: 'crashed', error: 'x' } as never }),
      mate('b', { running: false, state: { type: 'not_logged_in' } as never }),
      mate('c', { running: false, state: { type: 'claude_not_installed' } as never }),
      mate('d', { agent: { id: 'd', name: 'd', status: 'idle', kind: 'acp', job: 'data' } }),
    ]);
    expect(s.party('c1').map((m) => `${m.id} ${m.job} ${m.dot}`)).toEqual([
      'ui frontend running', 'qa tests needs_you', 'idle plain idle', 'a plain stopped', 'b plain stopped', 'c plain stopped', 'd data running',
    ]);
    expect(s.names('c1').map((n) => n.id)).toEqual(['helper']);
    expect(s.party('other')).toEqual([]);
  });

  it('holds the teammate to open until it has been', () => {
    s.openMate('m1');
    expect(s.mateToOpen()).toBe('m1');
    s.mateOpened();
    expect(s.mateToOpen()).toBeNull();
  });
});
