import { BehaviorSubject, EMPTY, Observable, Subject } from 'rxjs';
import { describe, expect, it, vi } from 'vitest';
import { ConnState, PtyHandle, Transport } from './transport';
import { RoutingTransport } from './transport-routing';

class Fake implements Transport {
  calls: [string, object | undefined][] = [];
  listeners = new Map<string, ((d: unknown) => void)[]>();
  results = new Map<string, unknown>();
  fail: string | null = null;
  state = new BehaviorSubject<ConnState>('connected');
  resync = new Subject<void>();
  state$: Observable<ConnState> = this.state;
  resync$: Observable<void> = this.resync;
  pty: string[] = [];
  async call<T>(m: string, a?: object): Promise<T> {
    this.calls.push([m, a]);
    if (this.fail) throw this.fail;
    return this.results.get(m) as T;
  }
  async on<T>(e: string, cb: (d: T) => void) {
    const l = this.listeners.get(e) ?? [];
    l.push(cb as (d: unknown) => void);
    this.listeners.set(e, l);
    return () => this.listeners.set(e, (this.listeners.get(e) ?? []).filter((x) => x !== cb));
  }
  async openPty(agentId: string): Promise<PtyHandle> {
    this.pty.push(agentId);
    return { gen: 1, write: async () => {}, resize: async () => {}, close: async () => {} };
  }
  emit(e: string, d: unknown) {
    for (const cb of this.listeners.get(e) ?? []) cb(d);
  }
}

const ws = (id: string, agents: string[]) => ({ id, name: id, path: '/' + id, groups: [], agents: agents.map((a) => ({ id: a })) });

function setup() {
  const local = new Fake();
  const box = new Fake();
  local.results.set('get_state', { workspaces: [ws('wl', ['al'])], selectedWorkspaceId: 'wl' });
  box.results.set('get_state', { workspaces: [ws('wr', ['ar'])], selectedWorkspaceId: 'wr' });
  const r = new RoutingTransport(local);
  r.addRemote('box', box);
  return { local, box, r };
}

describe('RoutingTransport', () => {
  it('merges every connection\'s workspaces and tags the remote ones', async () => {
    const { r } = setup();
    const s = await r.call<{ workspaces: { id: string; connectionId?: string }[]; selectedWorkspaceId: string }>('get_state');
    expect(s.workspaces.map((w) => [w.id, w.connectionId])).toEqual([
      ['wl', undefined],
      ['wr', 'box'],
    ]);
    expect(s.selectedWorkspaceId).toBe('wl');
  });

  it('sends a command to the connection that owns its workspace or agent', async () => {
    const { local, box, r } = setup();
    await r.call('get_state');
    await r.call('create_agent', { workspaceId: 'wr', kind: 'shell' });
    await r.call('stop_agent', { agentId: 'ar' });
    await r.call('stop_agent', { agentId: 'al' });
    await r.call('create_agent', { workspaceId: 'wl', kind: 'shell' });
    expect(box.calls.map((c) => c[0])).toEqual(['get_state', 'create_agent', 'stop_agent']);
    expect(local.calls.map((c) => c[0])).toEqual(['get_state', 'stop_agent', 'create_agent']);
  });

  it('creates a workspace on the connection named, without sending the name on', async () => {
    const { local, box, r } = setup();
    box.results.set('create_workspace', { id: 'wnew', agents: [] });
    await r.call('create_workspace', { name: 'x', path: '/x', connectionId: 'box' });
    expect(box.calls.at(-1)).toEqual(['create_workspace', { name: 'x', path: '/x' }]);
    await r.call('stop_agent', { agentId: 'unknown' });
    await r.call('rename_workspace', { workspaceId: 'wnew', name: 'y' });
    expect(box.calls.at(-1)![0]).toBe('rename_workspace');
    expect(local.calls.map((c) => c[0])).toEqual(['stop_agent']);
  });

  it('records a new agent under the connection that made it', async () => {
    const { box, r } = setup();
    await r.call('get_state');
    box.results.set('create_agent', { id: 'anew' });
    await r.call('create_agent', { workspaceId: 'wr', kind: 'shell' });
    await r.call('stop_agent', { agentId: 'anew' });
    expect(box.calls.at(-1)).toEqual(['stop_agent', { agentId: 'anew' }]);
  });

  it('a dead remote leaves local workspaces and commands working', async () => {
    const { local, box, r } = setup();
    await r.call('get_state'); // learns that wr belongs to the box
    box.fail = 'connection lost';
    const s = await r.call<{ workspaces: { id: string }[] }>('get_state');
    expect(s.workspaces.map((w) => w.id)).toEqual(['wl']);
    await r.call('stop_agent', { agentId: 'al' });
    expect(local.calls.at(-1)).toEqual(['stop_agent', { agentId: 'al' }]);
    // commands for the dead remote fail with its error, not locally
    await expect(r.call('create_agent', { workspaceId: 'wr' })).rejects.toBe('connection lost');
  });

  it('keeps a remote workspace selected across state refetches', async () => {
    const { r } = setup();
    await r.call('get_state');
    await r.call('select_workspace', { workspaceId: 'wr' });
    const s = await r.call<{ selectedWorkspaceId: string }>('get_state');
    expect(s.selectedWorkspaceId).toBe('wr');
    await r.call('select_workspace', { workspaceId: 'wl' });
    expect((await r.call<{ selectedWorkspaceId: string }>('get_state')).selectedWorkspaceId).toBe('wl');
  });

  it('fans events in from every connection, including ones added later, until unlistened', async () => {
    const { local, box, r } = setup();
    const cb = vi.fn();
    const off = await r.on('agent-status', cb);
    const late = new Fake();
    r.addRemote('late', late);
    await Promise.resolve();
    local.emit('agent-status', 1);
    box.emit('agent-status', 2);
    late.emit('agent-status', 3);
    expect(cb.mock.calls.flat()).toEqual([1, 2, 3]);
    off();
    local.emit('agent-status', 4);
    expect(cb).toHaveBeenCalledTimes(3);
    r.removeRemote('late');
    expect(r.connectionOf('x')).toBe('local');
  });

  it('opens a terminal on the owning connection', async () => {
    const { local, box, r } = setup();
    await r.call('get_state');
    await r.openPty('ar', 80, 24, () => {});
    await r.openPty('al', 80, 24, () => {});
    expect(box.pty).toEqual(['ar']);
    expect(local.pty).toEqual(['al']);
  });

  it('resync fires when any connection reconnects; removing a remote forgets its workspaces', async () => {
    const { box, r } = setup();
    const resync = vi.fn();
    r.resync$.subscribe(resync);
    box.resync.next();
    expect(resync).toHaveBeenCalledTimes(1);
    await r.call('get_state');
    r.removeRemote('box');
    const s = await r.call<{ workspaces: { id: string }[] }>('get_state');
    expect(s.workspaces.map((w) => w.id)).toEqual(['wl']);
    expect(r.connectionOf('wr')).toBe('local');
    void EMPTY;
  });
});
