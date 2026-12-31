import { BehaviorSubject, EMPTY, Observable, Subject } from 'rxjs';
import { describe, expect, it, vi } from 'vitest';
import { HmuxApi } from './api.service';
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
  sims: string[] = [];
  openSim(udid: string) {
    this.sims.push(udid);
    return { input: () => {}, size: () => {}, close: () => {} };
  }
  async openPty(agentId: string): Promise<PtyHandle> {
    this.pty.push(agentId);
    return { gen: 1, native: true, write: async () => {}, resize: async () => {}, close: async () => {} };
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
  it('opens a remote ticket\'s mock on this machine', async () => {
    const { r, local, box } = setup();
    await r.call('get_state');
    local.calls = [];
    box.calls = [];
    box.results.set('ticket_mock_html', '<p>x</p>');
    await r.call('ticket_open_mock', { workspaceId: 'wr', id: 4 });
    expect(box.calls).toEqual([['ticket_mock_html', { workspaceId: 'wr', id: 4 }]]);
    expect(local.calls).toEqual([['open_mock_html', { workspaceId: 'wr', id: 4, html: '<p>x</p>' }]]);
  });

  it('a local ticket\'s mock opens as before', async () => {
    const { r, local, box } = setup();
    await r.call('get_state');
    local.calls = [];
    box.calls = [];
    await r.call('ticket_open_mock', { workspaceId: 'wl', id: 4 });
    expect(local.calls).toEqual([['ticket_open_mock', { workspaceId: 'wl', id: 4 }]]);
    expect(box.calls).toEqual([]);
  });

  it('an older remote says to update', async () => {
    const { r, local, box } = setup();
    await r.call('get_state');
    local.calls = [];
    box.fail = 'no such method: ticket_mock_html';
    await expect(r.call('ticket_open_mock', { workspaceId: 'wr', id: 4 })).rejects.toThrow('Update hmux on the remote to open its mocks.');
    expect(local.calls).toEqual([]);
  });

  it('a remote\'s other errors pass on unchanged', async () => {
    const { r, box } = setup();
    await r.call('get_state');
    box.fail = 'T-4 has no mock';
    await expect(r.call('ticket_open_mock', { workspaceId: 'wr', id: 4 })).rejects.toBe('T-4 has no mock');
  });

  it('tells a machine when its tab is no longer on screen, or is covered', async () => {
    const { r, local, box } = setup();
    await r.call('get_state');
    local.calls = [];
    box.calls = [];
    await r.call('set_focused_agent', { agentId: 'ar' });
    await r.call('set_overlay_open', { open: true });
    await r.call('set_focused_agent', { agentId: null });
    await r.call('set_overlay_open', { open: false });
    expect(box.calls).toEqual([
      ['set_overlay_open', { open: false }],
      ['set_focused_agent', { agentId: 'ar' }],
      ['set_overlay_open', { open: true }],
      ['set_focused_agent', { agentId: null }],
      ['set_overlay_open', { open: false }],
    ]);
    box.calls = [];
    await r.call('set_focused_agent', { agentId: 'al' });
    await r.call('set_overlay_open', { open: true });
    expect(box.calls).toEqual([['set_focused_agent', { agentId: null }]]);
    expect(local.calls.filter(([m]) => m === 'set_focused_agent')).toEqual([
      ['set_focused_agent', { agentId: null }],
      ['set_focused_agent', { agentId: 'al' }],
    ]);
  });

  describe("a tab here whose Claude runs on another Mac", () => {
    const leaf = (agentId: string) => ({ type: 'leaf', agentId });
    const pair = (id: string, a: string, b: string) => ({ id, tree: { type: 'split', dir: 'row', ratio: 0.5, a: leaf(a), b: leaf(b) } });
    const far = (id: string) => ({ id, runOn: { appId: 'app-1', name: 'Studio' } });
    const groups = [pair('g1', 'a1', 'a2'), pair('g2', 'f1', 'f2')];
    function withFar() {
      const s = setup();
      const w = { ...ws('wl', ['a1', 'a2', 'a3']), groups };
      s.local.results.set('get_state', { workspaces: [{ ...w, agents: [...w.agents, far('f1'), far('f2')] }], selectedWorkspaceId: 'wl' });
      s.box.results.set('get_state', { workspaces: [{ ...ws('wr', []), agents: [far('fr')] }] });
      return s;
    }

    it('is not listed, while the Mac that runs it lists it', async () => {
      const { r } = withFar();
      const s = await r.call<{ workspaces: { agents: { id: string }[]; groups: { id: string }[] }[] }>('get_state');
      expect(s.workspaces.map((w) => w.agents.map((a) => a.id))).toEqual([['a1', 'a2', 'a3'], ['fr']]);
      expect(s.workspaces[0].groups.map((g) => g.id)).toEqual(['g1']);
    });

    it('keeps its splits when the splits here are saved', async () => {
      const { r, local } = withFar();
      await r.call('get_state');
      const mine = pair('g3', 'a1', 'a3');
      await r.call('set_groups', { workspaceId: 'wl', groups: [mine] });
      expect(local.calls.at(-1)).toEqual(['set_groups', { workspaceId: 'wl', groups: [mine, groups[1]] }]);
    });

    it('raises no toast here, even before it was ever read', async () => {
      const { r, local, box } = withFar();
      const seen: unknown[] = [];
      await r.on('agent-toast', (d) => seen.push((d as { agentId?: string }).agentId));
      for (const agentId of ['f1', 'a1', undefined]) local.emit('agent-toast', { agentId });
      box.emit('agent-toast', { agentId: 'fr' });
      await vi.waitFor(() => expect(seen).toHaveLength(3));
      expect(new Set(seen)).toEqual(new Set(['a1', undefined, 'fr']));
    });
  });

  it("drops a remote's plan usage alerts and keeps this machine's", async () => {
    const { r, local, box } = setup();
    const usage = ['Claude session running out', 'Claude week running out', 'Claude usage 92%'];
    for (const event of ['agent-toast', 'remote-banner']) {
      const seen: string[] = [];
      await r.on<{ title: string }>(event, (d) => seen.push(d.title));
      // A banner names no tab with '', a toast by leaving it out.
      const about = event === 'remote-banner' ? { agentId: '' } : {};
      for (const title of usage) box.emit(event, { ...about, title });
      expect(seen, event).toEqual([]);
      for (const title of usage) local.emit(event, { ...about, title });
      expect(seen, event).toEqual(usage);
      // Its other alerts still come, also a tab's that is named like one.
      box.emit(event, { ...about, title: 'All agents stopped' });
      box.emit(event, { agentId: 'ar', title: usage[0] });
      expect(seen.slice(3), event).toEqual(['All agents stopped', usage[0]]);
    }
  });

  it('merges every connection\'s workspaces and tags the remote ones', async () => {
    const { r } = setup();
    const s = await r.call<{ workspaces: { id: string; connectionId?: string }[]; selectedWorkspaceId: string }>('get_state');
    expect(s.workspaces.map((w) => [w.id, w.connectionId])).toEqual([
      ['wl', undefined],
      ['wr', 'box'],
    ]);
    expect(s.selectedWorkspaceId).toBe('wl');
  });

  it('joins the heats of every connection', async () => {
    const { local, box, r } = setup();
    const heat = (agentId: string) => ({ agentId, sub: null, heat: 'slow', silentMs: 1 });
    local.results.set('get_state', { workspaces: [ws('wl', ['al'])], heats: [heat('al')] });
    expect((await r.call<{ heats: unknown[] }>('get_state')).heats).toEqual([heat('al')]);
    box.results.set('get_state', { workspaces: [ws('wr', ['ar'])], heats: [heat('ar')] });
    expect((await r.call<{ heats: unknown[] }>('get_state')).heats).toEqual([heat('al'), heat('ar')]);
  });

  it("sends a reorder to the machine whose workspaces it names", async () => {
    const { local, box, r } = setup();
    await r.call('get_state');
    await r.call('reorder_workspaces', { ids: ['wr'] });
    await r.call('reorder_workspaces', { ids: ['wl'] });
    expect(box.calls.at(-1)).toEqual(['reorder_workspaces', { ids: ['wr'] }]);
    expect(local.calls.at(-1)).toEqual(['reorder_workspaces', { ids: ['wl'] }]);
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

  it('saves and previews an image on the machine of the agent or workspace it is for', async () => {
    const { local, box, r } = setup();
    await r.call('get_state');
    local.calls = [];
    box.calls = [];
    const api = HmuxApi.over(r);
    await api.savePastedImage('eA==', 'image/png', { agentId: 'ar' });
    await api.imagePreview('/far/a.png', { workspaceId: 'wr' });
    await api.savePastedImage('eA==', 'image/png', { agentId: 'al' });
    await api.imagePreview('/here/a.png');
    expect(box.calls.map((c) => c[0])).toEqual(['save_pasted_image', 'image_preview']);
    expect(local.calls.map((c) => c[0])).toEqual(['save_pasted_image', 'image_preview']);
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
    r.openSim('U1', 900, () => {});
    expect([local.sims, box.sims]).toEqual([['U1'], []]);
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

  it('machine-wide events come from this machine only: a remote cannot overwrite them', async () => {
    const { local, box, r } = setup();
    const usage = vi.fn();
    const settings = vi.fn();
    await r.on('usage-changed', usage);
    await r.on('usage-status', usage);
    await r.on('settings-changed', settings);
    local.emit('usage-changed', 'mine');
    box.emit('usage-changed', 'theirs');
    box.emit('settings-changed', 'theirs');
    local.emit('settings-changed', 'mine');
    expect(usage.mock.calls.flat()).toEqual(['mine']);
    expect(settings.mock.calls.flat()).toEqual(['mine']);
    expect(box.listeners.get('usage-changed') ?? []).toEqual([]);
  });

  it('a_remotes_about_you_event_is_ignored', async () => {
    const { local, box, r } = setup();
    const cb = vi.fn();
    await r.on('about-you-changed', cb);
    box.emit('about-you-changed', 'theirs');
    local.emit('about-you-changed', 'mine');
    expect(cb.mock.calls.flat()).toEqual(['mine']);
  });

  it('a_remotes_agents_never_replace_this_macs', async () => {
    const { local, box, r } = setup();
    const cb = vi.fn();
    await r.on('agents-setup-changed', cb);
    box.emit('agents-setup-changed', 'theirs');
    local.emit('agents-setup-changed', 'mine');
    expect(cb.mock.calls.flat()).toEqual(['mine']);
  });

  it('a_remotes_simulators_never_replace_this_macs', async () => {
    const { local, box, r } = setup();
    const cb = vi.fn();
    await r.on('simulators-changed', cb);
    box.emit('simulators-changed', 'theirs');
    local.emit('simulators-changed', 'mine');
    expect(cb.mock.calls.flat()).toEqual(['mine']);
  });

  it('dictation is this machine only: voice events from a remote are dropped, voice calls go local', async () => {
    const { local, box, r } = setup();
    const voice = vi.fn();
    await r.on('voice:event', voice);
    box.emit('voice:event', 'theirs');
    local.emit('voice:event', 'mine');
    expect(voice.mock.calls.flat()).toEqual(['mine']);
    await r.call('get_state');
    await r.call('voice_start', { lang: 'en-US' });
    expect(local.calls.at(-1)).toEqual(['voice_start', { lang: 'en-US' }]);
    expect(box.calls.map((c) => c[0])).not.toContain('voice_start');
  });

  it('a call that names a lead goes to the connection that owns the lead', async () => {
    const { local, box, r } = setup();
    await r.call('get_state');
    await r.call('acp_remove_subagent', { leadId: 'ar', who: 's1' });
    await r.call('acp_remove_subagent', { leadId: 'al', who: 's1' });
    expect(box.calls.at(-1)).toEqual(['acp_remove_subagent', { leadId: 'ar', who: 's1' }]);
    expect(local.calls.at(-1)![0]).toBe('acp_remove_subagent');
  });

  describe('linked terminals', () => {
    const use = (termId: string) => ({ termId, by: 'agent', agentId: 'a', name: 'n', secret: false });
    const ids = (l: unknown) => (l as { termId: string }[]).map((u) => u.termId);

    it('a command goes to the machine that has the terminal', async () => {
      const { local, box, r } = setup();
      await r.call('get_state');
      await r.call('take_over_terminal', { terminalId: 'ar' });
      expect(box.calls.at(-1)).toEqual(['take_over_terminal', { terminalId: 'ar' }]);
      await r.call('take_over_terminal', { terminalId: 'al' });
      expect(local.calls.at(-1)).toEqual(['take_over_terminal', { terminalId: 'al' }]);
    });

    it('terminal_uses asks one remote when it is named', async () => {
      const { box, r } = setup();
      box.results.set('terminal_uses', [use('ar')]);
      expect(ids(await r.call('terminal_uses', { connectionId: 'box' }))).toEqual(['ar']);
    });

    it('terminal_uses is the union, also in the event, and goes with a remote', async () => {
      const { local, box, r } = setup();
      local.results.set('terminal_uses', [use('al')]);
      box.results.set('terminal_uses', [use('ar')]);
      expect(ids(await r.call('terminal_uses'))).toEqual(['al', 'ar']);
      const cb = vi.fn();
      await r.on('terminals-changed', cb);
      local.emit('terminals-changed', [use('al2')]);
      expect(ids(cb.mock.calls.at(-1)![0])).toEqual(['al2', 'ar']);
      expect(() => box.emit('terminals-changed', { no: 'list' })).not.toThrow();
      expect(ids(cb.mock.calls.at(-1)![0])).toEqual(['al2', 'ar']);
      r.removeRemote('box');
      expect(ids(cb.mock.calls.at(-1)![0])).toEqual(['al2']);
    });
  });

  describe('board confirms', () => {
    const confirm = (id: number, agentId: string) => ({ id, agentId, workspaceId: 'w', ticketId: 1, ticketTitle: 't', action: 'move', expiresMs: 1 });

    it('merges every connection\'s list, keeping ids unique, and answers the right one', async () => {
      const { local, box, r } = setup();
      local.results.set('board_confirms', [confirm(1, 'al')]);
      box.results.set('board_confirms', [confirm(1, 'ar')]);
      const all = await r.call<{ id: number; agentId: string }[]>('board_confirms');
      expect(all.map((c) => c.agentId)).toEqual(['al', 'ar']);
      expect(new Set(all.map((c) => c.id)).size).toBe(2);
      const remote = all.find((c) => c.agentId === 'ar')!;
      await r.call('board_confirm_respond', { id: remote.id, allow: true });
      expect(box.calls.at(-1)).toEqual(['board_confirm_respond', { id: 1, allow: true }]);
      await r.call('board_confirm_respond', { id: all[0].id, allow: false });
      expect(local.calls.at(-1)).toEqual(['board_confirm_respond', { id: 1, allow: false }]);
    });

    it('the event carries the union, so one connection\'s update does not drop the other\'s', async () => {
      const { local, box, r } = setup();
      const cb = vi.fn();
      await r.on('board-confirms', cb);
      local.emit('board-confirms', { confirms: [confirm(1, 'al')] });
      box.emit('board-confirms', { confirms: [confirm(1, 'ar')] });
      const last = cb.mock.calls.at(-1)![0] as { confirms: { agentId: string }[] };
      expect(last.confirms.map((c) => c.agentId)).toEqual(['al', 'ar']);
      local.emit('board-confirms', { confirms: [] });
      expect((cb.mock.calls.at(-1)![0] as { confirms: unknown[] }).confirms.length).toBe(1);
    });

    it('a remote\'s malformed event is ignored', async () => {
      const { local, box, r } = setup();
      const cb = vi.fn();
      await r.on('board-confirms', cb);
      for (const bad of [null, {}, { confirms: 'x' }, { confirms: [null] }]) {
        expect(() => box.emit('board-confirms', bad)).not.toThrow();
      }
      local.emit('board-confirms', { confirms: [confirm(1, 'al')] });
      expect((cb.mock.calls.at(-1)![0] as { confirms: unknown[] }).confirms.length).toBe(1);
    });

    it('a dead remote\'s confirms drop out and do not fail the list', async () => {
      const { local, box, r } = setup();
      local.results.set('board_confirms', [confirm(1, 'al')]);
      box.fail = 'connection lost';
      const all = await r.call<{ agentId: string }[]>('board_confirms');
      expect(all.map((c) => c.agentId)).toEqual(['al']);
    });
  });
});
