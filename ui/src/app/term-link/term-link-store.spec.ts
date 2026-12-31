import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { AgentDto, HmuxApi, TermUse, WorkspaceDto, GroupDto } from '../api.service';
import { WorkspaceStore } from '../workspace-store';
import { TermLinks } from './term-link-store';

const use = (over: Partial<TermUse> = {}): TermUse => ({ termId: 't1', by: 'agent', agentId: 'c1', name: 'Fix login', secret: false, ...over });
const shell: AgentDto = { id: 't1', name: 'Sporerack', status: 'idle', kind: 'shell' };
const ws = (extra: Partial<WorkspaceDto> = {}): WorkspaceDto => ({ id: 'w1', name: 'w', path: '/x', agents: [shell], groups: [], ...extra });

async function make(uses: (connectionId?: string) => Promise<TermUse[]> = async () => [use()], w = ws()) {
  let changed: (l: TermUse[]) => void = () => {};
  const off = vi.fn();
  const terminalUses = vi.fn(uses);
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { terminalUses, onTerminalsChanged: async (cb: typeof changed) => ((changed = cb), off) } }] });
  TestBed.inject(WorkspaceStore).workspaces.set([w]);
  const store = TestBed.inject(TermLinks);
  const stop = await store.start();
  await store.refresh();
  return { store, stop, off, terminalUses, changed: (l: TermUse[]) => changed(l) };
}

describe('TermLinks', () => {
  it('fills from the runtime and follows the event', async () => {
    const { store, changed, stop, off } = await make();
    expect(store.agentOn('t1')).toBe('Fix login');
    expect(store.use('other')).toBeNull();
    changed([use({ by: 'owner' })]);
    expect([store.agentOn('t1'), store.use('t1')?.by]).toEqual([null, 'owner']);
    stop();
    expect(off).toHaveBeenCalled();
  });

  it('an answer older than an event does not replace it', async () => {
    let answer: (l: TermUse[]) => void = () => {};
    const { store, changed } = await make(async () => []);
    TestBed.inject(HmuxApi).terminalUses = () => new Promise((r) => (answer = r));
    const asked = store.refresh();
    changed([use()]);
    answer([]);
    await asked;
    expect(store.agentOn('t1')).toBe('Fix login');
  });

  it('a runtime without linked terminals has none and offers no link', async () => {
    const { store } = await make(async () => Promise.reject(new Error('unknown command')));
    expect(store.use('t1')).toBeNull();
    expect(store.offers(shell)).toBe(false);
  });

  it('offers a link for a plain terminal, not while Claude runs in it, nor when switched off', async () => {
    const { store } = await make();
    expect(store.offers(shell)).toBe(true);
    expect(store.offers({ ...shell, claudeActive: true })).toBe(false);
    expect(store.offers({ ...shell, kind: 'acp' })).toBe(false);
    store.wanted.set(false);
    expect(store.offers(shell)).toBe(false);
  });

  it('switched off, one its agent opened is still that agent’s: `hmux term` goes on, so Hand back must show', async () => {
    const { store } = await make();
    const linked = (opened: boolean): AgentDto => ({ ...shell, link: { agentId: 'c1', name: 'Fix login', guide: false, opened } });
    store.wanted.set(false);
    expect([store.linked(linked(false)), store.linked(linked(true))]).toEqual([false, true]);
  });

  it('asks the remote a terminal is on whether it can, whatever this Mac can do', async () => {
    const { store, terminalUses } = await make(async (c) => (c === 'old' ? Promise.reject(new Error('unknown command')) : []), ws({ connectionId: 'old' }));
    expect(store.offers(shell)).toBe(false);
    await store.ask(shell);
    expect(terminalUses).toHaveBeenLastCalledWith('old');
    expect(store.offers(shell)).toBe(false);
    TestBed.inject(WorkspaceStore).workspaces.set([ws({ connectionId: 'new' })]);
    await store.ask(shell);
    expect(store.offers(shell)).toBe(true);
    store.wanted.set(false); // this Mac's switch, not the remote's
    expect(store.offers(shell)).toBe(true);
  });

  describe('a drop', () => {
    const agent = (id: string, over: Partial<AgentDto> = {}): AgentDto => ({ id, name: id, status: 'idle', ...over });
    const leaf = (agentId: string) => ({ type: 'leaf' as const, agentId });
    const group = (first: string, ...rest: string[]): GroupDto => ({
      id: 'g1',
      tree: rest.reduce<GroupDto['tree']>((a, id) => ({ type: 'split', dir: 'row', ratio: 0.5, a, b: leaf(id) }), leaf(first)),
    });
    const agents = [shell, { ...shell, id: 't2' }, agent('c1'), agent('c2')];

    it('on another terminal links to the split’s only agent, and to none of several', async () => {
      const { store } = await make(undefined, ws({ agents }));
      expect(store.dropped('t1', 't2', [group('c1', 't2')], [group('c1', 't2', 't1')])?.agentId).toBe('c1');
      expect(store.dropped('t1', 't2', [group('c1', 'c2', 't2')], [group('c1', 'c2', 't2', 't1')])).toBeNull();
      expect(store.dropped('t1', 'c2', [group('c1', 'c2')], [group('c1', 'c2', 't1')])?.agentId).toBe('c2');
    });

    it('of two agents or two terminals links nothing', async () => {
      const { store } = await make(undefined, ws({ agents }));
      expect(store.dropped('c1', 'c2', [], [group('c1', 'c2')])).toBeNull();
      expect(store.dropped('t1', 't2', [], [group('t1', 't2')])).toBeNull();
    });

    it('links nothing with the switch off or on a remote that can’t', async () => {
      const linkTerminal = vi.fn(async () => {});
      const { store } = await make(async (c) => (c === 'old' ? Promise.reject(new Error('unknown command')) : []), ws({ connectionId: 'old' }));
      Object.assign(TestBed.inject(HmuxApi), { linkTerminal });
      await store.linkDropped(shell, 'c1');
      TestBed.inject(WorkspaceStore).workspaces.set([ws()]);
      store.wanted.set(false);
      await store.linkDropped(shell, 'c1');
      expect(linkTerminal).not.toHaveBeenCalled();
      store.wanted.set(true);
      await store.linkDropped(shell, 'c1');
      expect(linkTerminal).toHaveBeenCalledWith('t1', 'c1');
    });
  });
});
