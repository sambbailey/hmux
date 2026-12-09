import { vi } from 'vitest';
import { AgentDto, WorkspaceDto } from './api.service';
import { paletteEntries, PaletteActions, PaletteState } from './palette-entries';

const agent = (id: string): AgentDto => ({ id, name: id, status: 'idle' }) as AgentDto;
const ws = (id: string, agents: AgentDto[], extra: Partial<WorkspaceDto> = {}): WorkspaceDto => ({ id, name: id, path: `/p/${id}`, agents, groups: [], ...extra });

function actions() {
  return {
    focusAgent: vi.fn<PaletteActions['focusAgent']>(),
    pickWorkspace: vi.fn<PaletteActions['pickWorkspace']>(),
    newAgent: vi.fn<PaletteActions['newAgent']>(),
    addWorkspace: vi.fn<PaletteActions['addWorkspace']>(),
    toggleBoard: vi.fn<PaletteActions['toggleBoard']>(),
    newTicket: vi.fn<PaletteActions['newTicket']>(),
    openUsageHistory: vi.fn<PaletteActions['openUsageHistory']>(),
    openSettings: vi.fn<PaletteActions['openSettings']>(),
    openGit: vi.fn<PaletteActions['openGit']>(),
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
  ...over,
});

describe('paletteEntries', () => {
  it('leaves_out_ticket_planning_chats', () => {
    const planner = { ...agent('plan1'), planOf: 'T-9' } as AgentDto;
    const ids = paletteEntries(state({ current: ws('proj', [agent('p1'), planner]), workspaces: [ws('proj', [agent('p1'), planner])] }), actions()).map((e) => e.id);
    expect(ids).toContain('agent:p1');
    expect(ids).not.toContain('agent:plan1');
  });

  it('lists_the_current_projects_agents_first_then_projects_then_actions', () => {
    const ids = paletteEntries(state(), actions()).map((e) => e.id);
    expect(ids).toEqual(['agent:p1', 'agent:h1', 'ws:home', 'ws:proj', 'new:acp', 'new:cursor', 'new:claude', 'new:shell', 'add', 'settings']);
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
    expect(p.tile?.initials).toBeTruthy();
    expect(p.hint).toBe('⌥⌘2');
  });

  it('picker_rows_sit_after_add_project', () => {
    const picker = { id: 'picker:model', group: 'Actions' as const, label: 'Model…', run: () => {} };
    const ids = paletteEntries(state({ pickers: [picker] }), actions()).map((e) => e.id);
    expect(ids.slice(ids.indexOf('add'))).toEqual(['add', 'picker:model', 'settings']);
  });

  it('board_usage_history_and_git_rows_appear_only_when_available', () => {
    const run = actions();
    const rows = paletteEntries(state({ board: true, usageHistory: true, git: true }), run);
    const ids = rows.map((e) => e.id);
    expect(ids).toEqual(expect.arrayContaining(['board', 'usage-history', 'git-history', 'git']));
    rows.find((e) => e.id === 'git')!.run();
    expect(run.openGit).toHaveBeenCalledWith('changes');
    // Git needs a project on screen.
    expect(paletteEntries(state({ git: true, current: null }), run).map((e) => e.id)).not.toContain('git');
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
});
