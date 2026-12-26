import { TestBed } from '@angular/core/testing';
import { AgentDto, WorkspaceDto } from './api.service';
import { WorkspaceStore } from './workspace-store';

const agent = (id: string, extra: Partial<AgentDto> = {}): AgentDto => ({ id, name: id, status: 'idle', ...extra }) as AgentDto;
const ws = (id: string, agents: AgentDto[], extra: Partial<WorkspaceDto> = {}): WorkspaceDto => ({ id, name: id, path: `/p/${id}`, agents, groups: [], ...extra });

describe('WorkspaceStore', () => {
  let store: WorkspaceStore;

  beforeEach(() => {
    store = TestBed.inject(WorkspaceStore);
    store.workspaces.set([ws('w1', [agent('a1'), agent('a2')]), ws('w2', [agent('b1')])]);
  });

  it('the_workspace_on_screen_is_the_selected_one_else_the_first', () => {
    expect(store.workspace()?.id).toBe('w1');
    store.selectedWorkspaceId.set('w2');
    expect(store.workspace()?.id).toBe('w2');
    store.selectedWorkspaceId.set('gone');
    expect(store.workspace()?.id).toBe('w1');
  });

  it('a_planning_chat_is_never_the_agent_to_show', () => {
    store.workspaces.set([ws('w1', [agent('pl', { planOf: 'T-9' }), agent('a1')], { lastAgentId: 'pl' })]);
    store.seedLastAgent(store.workspaces()[0]);
    expect(store.agentFor('w1')).toBe('a1');
    store.select('pl');
    expect(store.agentFor('w1')).toBe('a1');
  });

  it('falls_back_to_a_tab_never_a_child_but_returns_to_a_selected_reviewer', () => {
    store.workspaces.set([ws('w1', [agent('kid', { parentId: 'a1' }), agent('rev', { reviewOf: 'a1' }), agent('a1')])]);
    expect(store.agentFor('w1')).toBe('a1');
    store.select('rev');
    expect(store.agentFor('w1')).toBe('rev');
  });

  it('select_remembers_the_agent_as_its_workspaces_last', () => {
    expect(store.agentFor('w1')).toBe('a1');
    store.select('a2');
    expect(store.selectedAgent()?.id).toBe('a2');
    expect(store.agentFor('w1')).toBe('a2');
    store.forgetLastAgent('w1', 'a1');
    expect(store.agentFor('w1')).toBe('a2');
    store.forgetLastAgent('w1', 'a2');
    expect(store.agentFor('w1')).toBe('a1');
  });

  it('a_last_agent_that_is_gone_falls_back_to_the_backends', () => {
    store.select('a2');
    const list = [ws('w1', [agent('a1'), agent('a3')], { lastAgentId: 'a3' })];
    store.syncLastAgents(list);
    store.workspaces.set(list);
    expect(store.agentFor('w1')).toBe('a3');
  });

  it('seeding_never_replaces_a_last_agent_already_known', () => {
    store.select('a2');
    store.seedLastAgent(ws('w1', [], { lastAgentId: 'a1' }));
    expect(store.agentFor('w1')).toBe('a2');
    store.seedLastAgent(ws('w2', [], { lastAgentId: 'b1' }));
    expect(store.agentFor('w2')).toBe('b1');
  });

  it('patch_changes_only_that_agent', () => {
    store.patchAgent('a2', { name: 'renamed' });
    expect(store.workspaces()[0].agents.map((a) => a.name)).toEqual(['a1', 'renamed']);
    expect(store.workspaces()[1].agents[0].name).toBe('b1');
  });

  it('a_status_event_during_a_fetch_wins_over_the_fetched_snapshot', () => {
    const seq = store.beginFetch();
    store.setStatus('a1', 'running', true);
    const fetched = [ws('w1', [agent('a1'), agent('a2')])];
    const list = store.withLiveStatus(fetched, seq);
    expect(list[0].agents[0]).toMatchObject({ status: 'running', claudeActive: true });
    expect(list[0].agents[1].status).toBe('idle');
    // Applied once: the next fetch's snapshot is newer than that event.
    expect(store.withLiveStatus(fetched, store.beginFetch())[0].agents[0].status).toBe('idle');
  });

  it('a_status_event_older_than_the_fetch_is_dropped', () => {
    store.setStatus('a1', 'running');
    const seq = store.beginFetch();
    expect(store.withLiveStatus([ws('w1', [agent('a1')])], seq)[0].agents[0].status).toBe('idle');
  });

  it('only_the_newest_fetch_counts', () => {
    const first = store.beginFetch();
    const second = store.beginFetch();
    expect(store.isNewestFetch(first)).toBe(false);
    expect(store.isNewestFetch(second)).toBe(true);
  });

  it('a_repeated_status_keeps_its_clock_and_a_new_one_restarts_it', () => {
    store.patchAgent('a1', { status: 'running', statusChangedMs: 5 });
    store.setStatus('a1', 'running');
    expect(store.workspaces()[0].agents[0].statusChangedMs).toBe(5);
    store.setStatus('a1', 'done');
    expect(store.workspaces()[0].agents[0].statusChangedMs).toBeGreaterThan(5);
  });
});
