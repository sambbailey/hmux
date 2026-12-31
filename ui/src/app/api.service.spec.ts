import { vi } from 'vitest';

const invoke = vi.hoisted(() => vi.fn(async (..._a: unknown[]) => undefined));
const channels = vi.hoisted(() => [] as { onmessage: (m: unknown) => void }[]);
vi.mock('@tauri-apps/api/core', () => ({
  invoke,
  Channel: class {
    onmessage: (m: unknown) => void = () => {};
    constructor() {
      channels.push(this);
    }
  },
}));
const listen = vi.hoisted(() => vi.fn(async (..._a: unknown[]) => () => {}));
vi.mock('@tauri-apps/api/event', () => ({ listen }));
const open = vi.hoisted(() => vi.fn(async (..._a: unknown[]): Promise<unknown> => null));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open, ask: vi.fn() }));

// Imported after the mocks with a fresh module cache: in a full run another
// spec may already have loaded api.service against the real Tauri modules.
let HmuxApi: typeof import('./api.service').HmuxApi;
beforeAll(async () => {
  vi.resetModules();
  ({ HmuxApi } = await import('./api.service'));
});

describe('HmuxApi', () => {
  beforeEach(() => {
    invoke.mockClear();
    channels.length = 0;
  });

  it('linked terminals: each method calls its command', async () => {
    const api = new HmuxApi();
    await api.linkTerminal('t1', 'a1');
    await api.setTerminalGuide('t1', true);
    await api.takeOverTerminal('t1');
    await api.handBackTerminal('t1');
    await api.terminalNotAPassword('t1');
    await api.unlinkTerminal('t1');
    const t = { terminalId: 't1' };
    expect(invoke.mock.calls).toEqual([
      ['link_terminal', { ...t, agentId: 'a1' }],
      ['set_terminal_guide', { ...t, guide: true }],
      ['take_over_terminal', t],
      ['hand_back_terminal', t],
      ['terminal_not_a_password', t],
      ['unlink_terminal', t],
    ]);
  });

  it('acpAnswerQuestion invokes acp_answer_question with camelCase args', async () => {
    const api = new HmuxApi();
    await api.acpAnswerQuestion('a1', '41', 'accept', { question_0: 'Blue', question_1: ['x', 'y'] });
    await api.acpAnswerQuestion('a1', '42', 'decline');
    expect(invoke.mock.calls).toEqual([
      ['acp_answer_question', { agentId: 'a1', requestId: '41', action: 'accept', content: { question_0: 'Blue', question_1: ['x', 'y'] } }],
      ['acp_answer_question', { agentId: 'a1', requestId: '42', action: 'decline', content: null }],
    ]);
  });

  it('voice methods invoke the voice commands and listen to voice:event', async () => {
    const api = new HmuxApi();
    await api.voiceStatus();
    await api.voiceStart('en-GB');
    await api.voiceStop();
    await api.voiceCancel();
    expect(invoke.mock.calls).toEqual([['voice_status', {}], ['voice_start', { lang: 'en-GB' }], ['voice_stop', {}], ['voice_cancel', {}]]);
    await api.onVoiceEvent(() => {});
    expect(listen.mock.calls.at(-1)?.[0]).toBe('voice:event');
  });

  it('getFullRuns and setFullRuns invoke the full-runs commands', async () => {
    await new HmuxApi().getFullRuns();
    expect(invoke.mock.calls.at(-1)?.[0]).toBe('get_full_runs');
    await new HmuxApi().setFullRuns(3);
    expect(invoke).toHaveBeenCalledWith('set_full_runs', { runs: 3 });
  });

  it('createAgent invokes create_agent', async () => {
    await new HmuxApi().createAgent('w1', 'bob');
    expect(invoke).toHaveBeenCalledWith('create_agent', { workspaceId: 'w1', name: 'bob', kind: 'claude' });
    await new HmuxApi().createAgent('w1', undefined, 'shell');
    expect(invoke).toHaveBeenCalledWith('create_agent', { workspaceId: 'w1', name: undefined, kind: 'shell' });
  });

  it('agent actions invoke the right commands', async () => {
    const api = new HmuxApi();
    await api.removeAgent('a1');
    await api.renameAgent('a1', 'builder');
    await api.restartAgent('a1');
    await api.stopAgent('a1');
    expect(invoke.mock.calls).toEqual([
      ['remove_agent', { agentId: 'a1' }],
      ['rename_agent', { agentId: 'a1', name: 'builder' }],
      ['restart_agent', { agentId: 'a1' }],
      ['stop_agent', { agentId: 'a1' }],
    ]);
  });

  it('lists and removes the subagents of a Claude tab', async () => {
    const api = new HmuxApi();
    await api.acpSubagents('lead1');
    await api.acpRemoveSubagent('lead1', 'tests');
    expect(invoke.mock.calls).toEqual([
      ['acp_subagents', { agentId: 'lead1' }],
      ['acp_remove_subagent', { leadId: 'lead1', who: 'tests' }],
    ]);
  });

  it('listens for acp-subagents', async () => {
    listen.mockClear();
    const got: unknown[] = [];
    await new HmuxApi().onAcpSubagents((e) => got.push(e));
    expect(listen.mock.calls.map((c) => c[0])).toEqual(['acp-subagents']);
    (listen.mock.calls[0][1] as (e: unknown) => void)({ payload: { agentId: 'lead1' } });
    expect(got).toEqual([{ agentId: 'lead1' }]);
  });

  it('focusTeammate invokes focus_teammate (null pane = back to the lead)', async () => {
    const api = new HmuxApi();
    await api.focusTeammate('a1', '%2');
    await api.focusTeammate('a1', null);
    expect(invoke.mock.calls).toEqual([
      ['focus_teammate', { agentId: 'a1', paneId: '%2' }],
      ['focus_teammate', { agentId: 'a1', paneId: null }],
    ]);
  });

  it('prefillLead invokes prefill_lead', async () => {
    await new HmuxApi().prefillLead('a1', 'Tell the "x" agent: ');
    expect(invoke.mock.calls).toEqual([['prefill_lead', { agentId: 'a1', text: 'Tell the "x" agent: ' }]]);
  });

  it('subagentTranscript invokes subagent_transcript with the offset', async () => {
    invoke.mockResolvedValueOnce({ rows: [], offset: 3 } as never);
    const got = await new HmuxApi().subagentTranscript('a1', 's1', 7);
    expect(invoke.mock.calls).toEqual([['subagent_transcript', { agentId: 'a1', subId: 's1', fromOffset: 7 }]]);
    expect(got).toEqual({ rows: [], offset: 3 });
  });

  it('listens for teammates-changed', async () => {
    listen.mockClear();
    const got: unknown[] = [];
    await new HmuxApi().onTeammatesChanged((e) => got.push(e));
    expect(listen.mock.calls.map((c) => c[0])).toEqual(['teammates-changed']);
    (listen.mock.calls[0][1] as (e: unknown) => void)({ payload: { agentId: 'a1', teammates: [] } });
    expect(got).toEqual([{ agentId: 'a1', teammates: [] }]);
  });

  it('listens for agent-removed and agent-updated', async () => {
    listen.mockClear();
    const got: unknown[] = [];
    await new HmuxApi().onAgentRemoved((e) => got.push(e));
    await new HmuxApi().onAgentUpdated((e) => got.push(e));
    expect(listen.mock.calls.map((c) => c[0])).toEqual(['agent-removed', 'agent-updated']);
    (listen.mock.calls[0][1] as (e: unknown) => void)({ payload: { agentId: 'a1' } });
    expect(got).toEqual([{ agentId: 'a1' }]);
  });

  it('attachPane passes a Channel and forwards ArrayBuffer as Uint8Array', async () => {
    const got: Uint8Array[] = [];
    invoke.mockResolvedValueOnce({ gen: 1, native: true } as never);
    await new HmuxApi().attachPane('a1', 80, 24, (b) => got.push(b));
    const [cmd, args] = invoke.mock.calls[0] as unknown as [string, any];
    expect(cmd).toBe('attach_pane');
    expect(args).toMatchObject({ agentId: 'a1', cols: 80, rows: 24, native: true });
    expect(args.onData).toBe(channels[0]);
    channels[0].onmessage(new Uint8Array([1, 2, 3]).buffer);
    expect(got[0]).toBeInstanceOf(Uint8Array);
    expect(Array.from(got[0])).toEqual([1, 2, 3]);
  });

  it('attachPane returns the attach generation and detachPane sends it back', async () => {
    invoke.mockResolvedValueOnce({ gen: 7, native: true } as never);
    const at = await new HmuxApi().attachPane('a1', 80, 24, () => {});
    expect(at).toEqual({ gen: 7, native: true });
    await new HmuxApi().paneColors('a1', '#111111', '#222222');
    expect(invoke.mock.calls.at(-1)).toEqual(['pane_colors', { agentId: 'a1', fg: '#111111', bg: '#222222' }]);
    await new HmuxApi().detachPane('a1', 7);
    expect(invoke.mock.calls.at(-1)).toEqual(['detach_pane', { agentId: 'a1', gen: 7 }]);
  });

  it('workspace actions invoke the right commands', async () => {
    const api = new HmuxApi();
    await api.selectWorkspace('w1');
    await api.renameWorkspace('w1', 'Remux');
    await api.reorderWorkspaces(['w2', 'w1']);
    await api.setFavorite('w1', true);
    await api.removeWorkspace('w1');
    await api.revealWorkspace('w2');
    await api.createWorkspace('', '/p');
    expect(invoke.mock.calls).toEqual([
      ['select_workspace', { workspaceId: 'w1' }],
      ['rename_workspace', { workspaceId: 'w1', name: 'Remux' }],
      ['reorder_workspaces', { ids: ['w2', 'w1'] }],
      ['set_favorite', { workspaceId: 'w1', favorite: true }],
      ['remove_workspace', { workspaceId: 'w1' }],
      ['reveal_workspace', { workspaceId: 'w2' }],
      ['create_workspace', { name: '', path: '/p' }],
    ]);
  });

  it('pickFolder opens a single directory picker', async () => {
    open.mockResolvedValueOnce('/Users/me/proj');
    expect(await new HmuxApi().pickFolder()).toBe('/Users/me/proj');
    expect(open).toHaveBeenCalledWith({ directory: true, multiple: false });
    open.mockResolvedValueOnce(null);
    expect(await new HmuxApi().pickFolder()).toBeNull();
  });

  it('listens for workspace events', async () => {
    listen.mockClear();
    const got: unknown[] = [];
    await new HmuxApi().onWorkspacesChanged(() => got.push('changed'));
    await new HmuxApi().onWorkspaceRemoved((e) => got.push(e));
    expect(listen.mock.calls.map((c) => c[0])).toEqual(['workspaces-changed', 'workspace-removed']);
    (listen.mock.calls[0][1] as (e: unknown) => void)({ payload: {} });
    (listen.mock.calls[1][1] as (e: unknown) => void)({ payload: { workspaceId: 'w1' } });
    expect(got).toEqual(['changed', { workspaceId: 'w1' }]);
  });

  it('setGroups invokes set_groups with the workspace and its groups', async () => {
    const api = new HmuxApi();
    const groups = [
      {
        id: 'g1',
        tree: {
          type: 'split' as const,
          dir: 'row' as const,
          ratio: 0.5,
          a: { type: 'leaf' as const, agentId: 'a1' },
          b: { type: 'leaf' as const, agentId: 'a2' },
        },
      },
    ];
    await api.setGroups('w1', groups);
    expect(invoke.mock.calls).toEqual([['set_groups', { workspaceId: 'w1', groups }]]);
  });

  it('schedule methods invoke the trigger commands', async () => {
    const api = new HmuxApi();
    const schedule = { every: 'hours' as const, n: 6 };
    const input = { name: 'QA', schedule, description: '', acceptance: '', enabled: true };
    await api.triggerList('w1');
    await api.triggerCreate('w1', input);
    await api.triggerUpdate('w1', 2, input);
    await api.triggerDelete('w1', 2);
    await api.triggerRunNow('w1', 2);
    await api.triggerPreview('w1', schedule);
    expect(invoke.mock.calls).toEqual([
      ['trigger_list', { workspaceId: 'w1' }],
      ['trigger_create', { workspaceId: 'w1', input }],
      ['trigger_update', { workspaceId: 'w1', id: 2, input }],
      ['trigger_delete', { workspaceId: 'w1', id: 2 }],
      ['trigger_run_now', { workspaceId: 'w1', id: 2 }],
      ['trigger_preview', { workspaceId: 'w1', schedule }],
    ]);
  });

  it('never saves settings in place of ones it could not read', async () => {
    const api = new HmuxApi();
    const settings = { claudeArgs: '', theme: 'dark' } as never;
    invoke.mockClear();
    invoke.mockRejectedValueOnce('no server');
    await expect(api.getSettings()).rejects.toBe('no server');
    await expect(api.updateSettings(settings)).rejects.toBe('no server');
    expect(invoke.mock.calls).toEqual([['get_settings']]);
    await api.getSettings();
    await api.updateSettings(settings);
    expect(invoke.mock.calls.at(-1)).toEqual(['update_settings', { settings }]);
  });

  it('settings commands invoke the right commands', async () => {
    const api = new HmuxApi();
    const settings = { claudeArgs: '--x', banners: true, sound: false, fontSize: 14, hmuxStatusline: true, hmuxSkill: false, usageMeter: true, usageBackground: true, usagePollMins: 2, agentTeams: false, agentFolders: 'same' as const, theme: 'dark' as const };
    await api.getSettings();
    await api.updateSettings(settings);
    await api.hooksStatus();
    await api.reinstallHooks();
    expect(invoke.mock.calls).toEqual([
      ['get_settings'],
      ['update_settings', { settings }],
      ['hooks_status'],
      ['reinstall_hooks'],
    ]);
  });

  it('usage: get_usage and usage-changed', async () => {
    invoke.mockClear();
    listen.mockClear();
    await new HmuxApi().getUsage();
    expect(invoke.mock.calls).toEqual([['get_usage']]);
    const got: unknown[] = [];
    await new HmuxApi().onUsageChanged((e) => got.push(e));
    expect(listen.mock.calls[0][0]).toBe('usage-changed');
    const payload = { fiveHour: { pct: 26, resetsAt: 1 }, sevenDay: null, observedMs: 2 };
    (listen.mock.calls[0][1] as (e: unknown) => void)({ payload });
    expect(got).toEqual([payload]);
  });

  it('usage history: get_usage_history', async () => {
    invoke.mockClear();
    await new HmuxApi().getUsageHistory([1, 2]);
    expect(invoke.mock.calls).toEqual([['get_usage_history', { dayBoundsMs: [1, 2] }]]);
  });

  it('machine stats: machine_stats', async () => {
    invoke.mockClear();
    await new HmuxApi().machineStats();
    expect(invoke.mock.calls).toEqual([['machine_stats']]);
  });

  it('usage poll: refresh_usage, set_usage_card_open, get_usage_status, usage-status', async () => {
    invoke.mockClear();
    listen.mockClear();
    const api = new HmuxApi();
    await api.refreshUsage();
    await api.setUsageCardOpen(true);
    await api.getUsageStatus();
    expect(invoke.mock.calls).toEqual([['refresh_usage'], ['set_usage_card_open', { open: true }], ['get_usage_status']]);
    const got: unknown[] = [];
    await api.onUsageStatus((e) => got.push(e));
    expect(listen.mock.calls[0][0]).toBe('usage-status');
    const payload = { nextCheckMs: 5, backingOff: false };
    (listen.mock.calls[0][1] as (e: unknown) => void)({ payload });
    expect(got).toEqual([payload]);
  });

  it('git: invoke names and args', async () => {
    invoke.mockClear();
    const api = new HmuxApi();
    await api.gitStatus('w1');
    await api.gitLog('w1', 200);
    await api.gitFileDiff('w1', 'a b.txt');
    await api.gitCommit('w1', ['a.txt'], 'msg');
    await api.gitPush('w1');
    expect(invoke.mock.calls).toEqual([
      ['git_status', { workspaceId: 'w1' }],
      ['git_log', { workspaceId: 'w1', limit: 200 }],
      ['git_file_diff', { workspaceId: 'w1', path: 'a b.txt' }],
      ['git_commit', { workspaceId: 'w1', paths: ['a.txt'], message: 'msg' }],
      ['git_push', { workspaceId: 'w1' }],
    ]);
  });

  it('listens for settings-changed', async () => {
    listen.mockClear();
    const got: unknown[] = [];
    await new HmuxApi().onSettingsChanged((e) => got.push(e));
    expect(listen.mock.calls[0][0]).toBe('settings-changed');
    const payload = { claudeArgs: '', banners: true, sound: true, fontSize: 13, hmuxStatusline: false };
    (listen.mock.calls[0][1] as (e: unknown) => void)({ payload });
    expect(got).toEqual([payload]);
  });

  it('over(transport) sends commands, events and terminals through that transport only', async () => {
    const calls: unknown[][] = [];
    const written: string[] = [];
    const closed: number[] = [];
    const off = () => {};
    const t = {
      call: async (...a: unknown[]) => {
        calls.push(a);
        return undefined;
      },
      on: async () => off,
      openPty: async () => ({
        gen: 4,
        native: true,
        write: async (d: string) => void written.push(d),
        resize: async () => {},
        close: async () => void closed.push(4),
      }),
    };
    const api = HmuxApi.over(t as never);
    await api.removeAgent('a1');
    const { gen } = await api.attachPane('a1', 80, 24, () => {});
    await api.writePane('a1', 'ls\n');
    await api.detachPane('a1', gen);
    expect(calls).toEqual([['remove_agent', { agentId: 'a1' }]]);
    expect(written).toEqual(['ls\n']);
    expect(closed).toEqual([4]);
    expect(invoke).not.toHaveBeenCalled();
  });
});
