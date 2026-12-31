import { vi } from 'vitest';
import { AgentDto, SimDeviceDto, WorkspaceDto } from './api.service';
import { paletteEntries, PaletteActions, PaletteState } from './palette-entries';
import { server } from './servers/testing';

const agent = (id: string): AgentDto => ({ id, name: id, status: 'idle' }) as AgentDto;
const ws = (id: string, agents: AgentDto[], extra: Partial<WorkspaceDto> = {}): WorkspaceDto => ({ id, name: id, path: `/p/${id}`, agents, groups: [], ...extra });

function actions() {
  return {
    focusAgent: vi.fn<PaletteActions['focusAgent']>(),
    pickWorkspace: vi.fn<PaletteActions['pickWorkspace']>(),
    newAgent: vi.fn<PaletteActions['newAgent']>(),
    addWorkspace: vi.fn<PaletteActions['addWorkspace']>(),
    openOverview: vi.fn<PaletteActions['openOverview']>(),
    toggleBoard: vi.fn<PaletteActions['toggleBoard']>(),
    newTicket: vi.fn<PaletteActions['newTicket']>(),
    openUsageHistory: vi.fn<PaletteActions['openUsageHistory']>(),
    openSettings: vi.fn<PaletteActions['openSettings']>(),
    openGit: vi.fn<PaletteActions['openGit']>(),
    openFiles: vi.fn<PaletteActions['openFiles']>(),
    toggleGitPane: vi.fn<PaletteActions['toggleGitPane']>(),
    runCommand: vi.fn<PaletteActions['runCommand']>(),
    editCommands: vi.fn<PaletteActions['editCommands']>(),
    addCommand: vi.fn<PaletteActions['addCommand']>(),
    addAgent: vi.fn<PaletteActions['addAgent']>(),
    openSimulator: vi.fn<PaletteActions['openSimulator']>(),
    openServer: vi.fn<PaletteActions['openServer']>(),
  };
}

const home = ws('home', [agent('h1')], { isHome: true });
const proj = ws('proj', [agent('p1')]);
const state = (over: Partial<PaletteState> = {}): PaletteState => ({
  current: proj,
  workspaces: [home, proj],
  status: (a) => `status of ${a.id}`,
  pickers: [],
  board: false,
  usageHistory: false,
  git: false,
  commands: null,
  ...over,
});

describe('paletteEntries', () => {
  it('lists the saved servers in a workspace on this Mac, not in a remote one', () => {
    const run = actions();
    const servers = [server(), server({ id: 'staging', name: 'staging', state: { kind: 'signIn' } })];
    const rows = (current: WorkspaceDto) => paletteEntries(state({ current, servers }), run).filter((e) => e.group === 'Servers');
    expect(rows(proj).map((e) => [e.label, e.detail, e.hint])).toEqual([
      ['web-1', 'deploy@web-1.example.com', undefined],
      ['staging', 'deploy@web-1.example.com', 'Password needed'],
    ]);
    rows(proj)[1].run();
    expect(run.openServer).toHaveBeenCalledWith('staging');
    expect(rows(ws('far', [], { connectionId: 'r1' }))).toEqual([]);
  });

  it('open_simulator_then_the_devices_running_ones_first', () => {
    const device = (udid: string, state: SimDeviceDto['state'], tablet = false) => ({ udid, name: `Phone ${udid}`, os: 'iOS 26.5', tablet, state, touch: null, bootError: null }) as SimDeviceDto;
    const run = actions();
    const rows = paletteEntries(state({ simulators: [device('A', 'off'), device('B', 'on', true), device('C', 'off')] }), run).filter((e) => e.id.startsWith('sim'));
    expect(rows.map((e) => [e.label, e.detail, e.hint, e.icon])).toEqual([
      ['Open simulator', undefined, undefined, 'phone'],
      ['Open Phone B', 'Simulator · iOS 26.5', 'Running', 'tablet'],
      ['Open Phone A', 'Simulator · iOS 26.5', undefined, 'phone'],
      ['Open Phone C', 'Simulator · iOS 26.5', undefined, 'phone'],
    ]);
    rows[0].run();
    rows[1].run();
    expect(run.openSimulator.mock.calls).toEqual([[], ['B']]);
  });

  it('no_simulator_rows_where_there_are_none', () => {
    for (const s of [state(), state({ simulators: null }), state({ current: null, simulators: [] })]) expect(paletteEntries(s, actions()).some((e) => e.id.startsWith('sim'))).toBe(false);
  });

  it('leaves_out_ticket_planning_chats', () => {
    const planner = { ...agent('plan1'), planOf: 'T-9' } as AgentDto;
    const ids = paletteEntries(state({ current: ws('proj', [agent('p1'), planner]), workspaces: [ws('proj', [agent('p1'), planner])] }), actions()).map((e) => e.id);
    expect(ids).toContain('agent:p1');
    expect(ids).not.toContain('agent:plan1');
  });

  it('lists_a_plain_subagent_only_while_it_needs_you_and_teammates_always', () => {
    const sub = (id: string, status: string) => ({ ...agent(id), status, parentId: 'p1', statusChangedMs: 90 }) as AgentDto;
    const reviewer = { ...agent('rev'), reviewOf: 'p1' } as AgentDto;
    const w = ws('proj', [agent('p1'), sub('run', 'running'), sub('done', 'done'), sub('idle', 'idle'), sub('ask', 'needs_you'), sub('mate', 'idle'), reviewer]);
    const ids = paletteEntries(state({ current: w, workspaces: [w], now: 100, plainSub: (a) => !!a.parentId && a.id !== 'mate' }), actions()).map((e) => e.id);
    expect(ids.filter((id) => id.startsWith('agent:'))).toEqual(['agent:ask', 'agent:p1', 'agent:mate', 'agent:rev']);
  });

  it('lists_the_current_projects_agents_first_then_projects_then_actions', () => {
    const ids = paletteEntries(state(), actions()).map((e) => e.id);
    expect(ids).toEqual(['agent:p1', 'agent:h1', 'ws:home', 'ws:proj', 'new:acp', 'new:codex', 'new:grok', 'new:shell', 'add', 'edit-commands', 'add-command', 'overview', 'settings']);
  });

  it('active_tabs_from_every_project_come_first_most_urgent_then_newest', () => {
    const at = (id: string, status: string, ms: number) => ({ ...agent(id), status, statusChangedMs: ms }) as AgentDto;
    const a = ws('a', [at('run1', 'running', 50), at('idle1', 'idle', 99), at('done1', 'done', 10)]);
    const b = ws('b', [at('needs1', 'needs_you', 5), at('done2', 'done', 30), at('stop1', 'stopped', 99)]);
    const rows = paletteEntries(state({ current: a, workspaces: [a, b], now: 100 }), actions());
    const active = rows.filter((e) => e.group === 'Active');
    expect(active.map((e) => e.id)).toEqual(['agent:needs1', 'agent:done2', 'agent:done1', 'agent:run1']);
    expect(active.map((e) => e.detail)).toEqual(['b', 'b', 'a', 'a']);
    expect(active[0].tone).toBe('needs');
    expect(active.slice(1).every((e) => e.tone === undefined)).toBe(true);
    // Listed once: the rest stay under Agents.
    expect(rows.filter((e) => e.group === 'Agents').map((e) => e.id)).toEqual(['agent:idle1', 'agent:stop1']);
    expect(rows[0].id).toBe('agent:needs1');
  });

  it('a_needs_you_row_shows_why_when_known', () => {
    const n = { ...agent('n1'), status: 'needs_you' } as AgentDto;
    const w = ws('w', [n, { ...agent('n2'), status: 'needs_you' } as AgentDto]);
    const rows = paletteEntries(state({ current: w, workspaces: [w], reason: (a) => (a.id === 'n1' ? 'Needs permission: Bash' : null) }), actions());
    expect(rows.find((e) => e.id === 'agent:n1')!.hint).toBe('Needs permission: Bash');
    expect(rows.find((e) => e.id === 'agent:n2')!.hint).toBe('status of n2');
  });

  it('an_agent_row_shows_its_project_and_status_and_focuses_it', () => {
    const run = actions();
    const row = paletteEntries(state(), run).find((e) => e.id === 'agent:p1')!;
    expect([row.detail, row.hint]).toEqual(['proj', 'status of p1']);
    row.run();
    expect(run.focusAgent).toHaveBeenCalledWith('p1');
  });

  it('home_gets_the_home_icon_and_a_project_its_tile_and_shortcut', () => {
    const rows = paletteEntries(state(), actions());
    const h = rows.find((e) => e.id === 'ws:home')!;
    const p = rows.find((e) => e.id === 'ws:proj')!;
    expect([h.icon, h.tile, h.hint]).toEqual(['home', undefined, '⌥⌘1']);
    expect(p.tile?.name).toBeTruthy();
    expect(p.hint).toBe('⌥⌘2');
  });

  it('picker_rows_sit_after_add_project', () => {
    const picker = { id: 'picker:model', group: 'Actions' as const, label: 'Model…', run: () => {} };
    const ids = paletteEntries(state({ pickers: [picker] }), actions()).map((e) => e.id);
    expect(ids.slice(ids.indexOf('add'))).toEqual(['add', 'picker:model', 'edit-commands', 'add-command', 'overview', 'settings']);
  });

  it('board_usage_history_and_git_rows_appear_only_when_available', () => {
    const run = actions();
    const rows = paletteEntries(state({ board: true, usageHistory: true, git: true }), run);
    const ids = rows.map((e) => e.id);
    expect(ids).toEqual(expect.arrayContaining(['board', 'usage-history', 'git']));
    expect(ids).not.toContain('git-history');
    const git = rows.find((e) => e.id === 'git')!;
    expect(git.label).toBe('Git');
    expect(git.hint).toBe('⌘G');
    git.run();
    expect(run.openGit).toHaveBeenCalledWith();
    // Git needs a project on screen.
    expect(paletteEntries(state({ git: true, current: null }), run).map((e) => e.id)).not.toContain('git');
  });

  it('files_row_follows_the_board_rule_and_opens_the_files_view', () => {
    const run = actions();
    const files = paletteEntries(state({ board: true }), run).find((e) => e.id === 'files')!;
    expect(files.hint).toBe('⌘E');
    files.run();
    expect(run.openFiles).toHaveBeenCalled();
    expect(paletteEntries(state({ board: false }), run).map((e) => e.id)).not.toContain('files');
  });

  it('offers new tabs of the added agents only, and to add one while any is missing', () => {
    const run = actions();
    const ids = (agents: PaletteState['agents']) => paletteEntries(state({ agents }), run).map((e) => e.id).filter((id) => /^new:|^add-agent$/.test(id));
    expect(ids(['claude', 'codex', 'grok', 'local'])).toEqual(['new:acp', 'new:codex', 'new:grok', 'new:local', 'new:shell']);
    // Not known yet: everything but Local, which is only ever added by hand.
    expect(ids(undefined)).toEqual(['new:acp', 'new:codex', 'new:grok', 'new:shell']);
    expect(ids(['codex'])).toEqual(['new:codex', 'new:shell', 'add-agent']);
    expect(ids([])).toEqual(['new:shell', 'add-agent']);
    paletteEntries(state({ agents: [] }), run).find((e) => e.id === 'add-agent')!.run();
    expect(run.addAgent).toHaveBeenCalledOnce();
  });

  it('has no New ticket without Claude', () => {
    const ids = paletteEntries(state({ board: true, agents: ['codex'] }), actions()).map((e) => e.id);
    expect(ids).toContain('board');
    expect(ids).not.toContain('new:ticket');
  });

  it('new_ticket_row_needs_the_board_and_a_project', () => {
    const run = actions();
    const rows = paletteEntries(state({ board: true }), run);
    const row = rows.find((e) => e.id === 'new:ticket')!;
    expect(row.label).toBe('New ticket');
    row.run();
    expect(run.newTicket).toHaveBeenCalled();
    expect(paletteEntries(state({ board: false }), run).map((e) => e.id)).not.toContain('new:ticket');
    expect(paletteEntries(state({ board: true, current: null }), run).map((e) => e.id)).not.toContain('new:ticket');
  });
  it('a tab that finished over an hour ago is not Active', () => {
    const done = (id: string, ms: number) => ({ ...agent(id), status: 'done', statusChangedMs: ms }) as AgentDto;
    const w = ws('w', [done('fresh', 9_000_000), done('stale', 1_000_000)]);
    const rows = paletteEntries(state({ current: w, workspaces: [w], now: 10_000_000 }), actions());
    expect(rows.filter((e) => e.group === 'Active').map((e) => e.label)).toEqual(['fresh']);
    expect(rows.filter((e) => e.group === 'Agents').map((e) => e.label)).toEqual(['stale']);
  });

  it('commands_group_lists_current_project_commands_with_source', () => {
    const run = actions();
    const commands = {
      commands: [
        { name: 'api', line: 'cargo run', env: [], source: 'hmux' as const },
        { name: 'web', line: "npm 'run' 'dev'", env: [], source: 'zed' as const },
      ],
      errors: [],
    };
    const rows = paletteEntries(state({ commands }), run);
    expect(rows.slice(0, 2).map((e) => [e.id, e.group, e.label, e.detail, e.hint, e.icon])).toEqual([
      ['cmd:api', 'Commands', 'api', 'cargo run', 'hmux', 'command'],
      ['cmd:web', 'Commands', 'web', "npm 'run' 'dev'", 'zed', 'command'],
    ]);
    rows[1].run();
    expect(run.runCommand).toHaveBeenCalledWith('web');
    expect(paletteEntries(state({ commands, current: null }), run).some((e) => e.group === 'Commands')).toBe(false);
    rows.find((e) => e.id === 'add-command')!.run();
    expect(run.addCommand).toHaveBeenCalled();
  });

  it('command_file_errors_show_as_rows', () => {
    const run = actions();
    const err = '.zed/tasks.json: expected value at line 1';
    const rows = paletteEntries(state({ commands: { commands: [], errors: [err] } }), run);
    expect(rows[0]).toMatchObject({ group: 'Commands', label: err });
    rows[0].run();
    expect(run.runCommand).not.toHaveBeenCalled();
  });

  it('edit_commands_hidden_for_remote_project', () => {
    const run = actions();
    expect(paletteEntries(state(), run).map((e) => e.id)).toContain('edit-commands');
    const remote = ws('proj', [agent('p1')], { connectionId: 'c1' });
    const rows = paletteEntries(state({ current: remote, workspaces: [remote] }), run);
    expect(rows.map((e) => e.id)).not.toContain('edit-commands');
    expect(rows.map((e) => e.id)).toContain('add-command');
    paletteEntries(state(), run).find((e) => e.id === 'edit-commands')!.run();
    expect(run.editCommands).toHaveBeenCalled();
  });

  it('opens Overview', () => {
    const run = actions();
    const e = paletteEntries({ current: proj, workspaces: [home, proj], status: () => '', pickers: [], board: false, git: false } as unknown as PaletteState, run).find((x) => x.id === 'overview')!;
    expect(e).toMatchObject({ group: 'Actions', label: 'Open Overview', hint: '⌥⌘0' });
    e.run();
    expect(run.openOverview).toHaveBeenCalledOnce();
  });

  it('offers a Local tab only when added', () => {
    const ids = (agents: PaletteState['agents']) => paletteEntries(state({ agents }), actions()).map((e) => e.id);
    expect(ids(['claude', 'local'])).toContain('new:local');
    expect(ids(['claude'])).not.toContain('new:local');
    expect(ids(undefined)).not.toContain('new:local');
  });
});
