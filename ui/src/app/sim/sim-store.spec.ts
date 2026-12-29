import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi, SimListDto, WorkspaceDto } from '../api.service';
import { WorkspaceStore } from '../workspace-store';
import { SimStore } from './sim-store';

const phone = { udid: 'U1', name: 'iPhone 17', os: 'iOS 26.5', tablet: false, state: 'on' as const, touch: 'works' as const, bootError: null };
const listed: SimListDto = { available: true, reason: null, devices: [phone] };
const ws = (extra: Partial<WorkspaceDto> = {}): WorkspaceDto => ({
  id: 'w1', name: 'w', path: '/x', agents: [], groups: [], sims: [{ id: 'sim-1', udid: 'U1', name: 'iPhone 17' }], ...extra,
});

async function make(list: () => Promise<SimListDto> = async () => listed, w = ws()) {
  let changed: (l: SimListDto) => void = () => {};
  const off = vi.fn();
  TestBed.configureTestingModule({
    providers: [{ provide: HmuxApi, useValue: { listSimulators: vi.fn(list), onSimulatorsChanged: async (cb: typeof changed) => ((changed = cb), off) } }],
  });
  TestBed.inject(WorkspaceStore).workspaces.set([w]);
  const store = TestBed.inject(SimStore);
  const stop = await store.start();
  await store.refresh();
  return { store, stop, off, changed: (l: SimListDto) => changed(l) };
}

describe('SimStore', () => {
  it('lists_devices_and_follows_the_event', async () => {
    const { store, changed, stop, off } = await make();
    expect(store.available()).toBe(true);
    expect(store.device('U1')?.state).toBe('on');
    expect(store.device('gone')).toBeNull();
    changed({ ...listed, devices: [{ ...phone, state: 'off' }] });
    expect(store.device('U1')?.state).toBe('off');
    stop();
    expect(off).toHaveBeenCalled();
  });

  it('says_why_there_are_none', async () => {
    const { store } = await make(async () => ({ available: false, reason: 'Xcode is not installed', devices: [] }));
    expect([store.available(), store.reason()]).toEqual([false, 'Xcode is not installed']);
  });

  it('a_runtime_that_does_not_know_simulators_has_none', async () => {
    const { store } = await make(async () => Promise.reject(new Error('unknown command')));
    expect(store.available()).toBe(false);
  });

  it('switched_off_or_in_a_remote_workspace_there_are_no_tabs', async () => {
    const { store } = await make();
    const w = ws();
    expect(store.tabs(w)).toEqual([{ id: 'sim-1', kind: 'simulator', udid: 'U1', name: 'iPhone 17' }]);
    expect(store.tabs(ws({ connectionId: 'r1' }))).toEqual([]);
    store.wanted.set(false);
    expect(store.available()).toBe(false);
    expect(store.tabs(w)).toEqual([]);
    store.wanted.set(true);
    TestBed.inject(WorkspaceStore).workspaces.set([ws({ connectionId: 'r1' })]);
    expect(store.available()).toBe(false);
  });

  it('names_the_agent_using_one', async () => {
    const { store, changed } = await make();
    const with_ = (user: object | null) => changed({ ...listed, devices: [{ ...phone, user } as never] });
    expect(store.agentOn('U1')).toBeNull();
    with_({ by: 'agent', agentId: 'c1', name: 'Fix login' });
    expect(store.agentOn('U1')).toBe('Fix login');
    expect(store.agentOn('gone')).toBeNull();
    with_({ by: 'owner', agentId: 'c1', name: 'Fix login' });
    expect(store.agentOn('U1')).toBeNull();
  });

  it('an_older_list_never_replaces_a_newer_event', async () => {
    let answer: (l: SimListDto) => void = () => {};
    const { store, changed } = await make();
    TestBed.inject(HmuxApi).listSimulators = () => new Promise((r) => (answer = r));
    const asked = store.refresh();
    changed({ ...listed, devices: [{ ...phone, state: 'off' }] });
    answer(listed);
    await asked;
    expect(store.device('U1')?.state).toBe('off');
  });
});
