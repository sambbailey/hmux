import { AgentDto, WorkspaceDto } from '../api.service';
import { OpenQuestion } from '../open-question';
import { LOCAL } from '../transport-routing';
import { OpenTicket, TicketAt } from './open-tickets.service';
import { Asked } from './questions';
import { buildSidebar, clearedKey, keepOrder, search, SidebarContext, SidebarModel } from './sidebar-model';
import { openTicket } from './testing';

const NOW = 100_000_000;
const MIN = 60_000;
const agent = (id: string, over: Partial<AgentDto> = {}): AgentDto => ({ id, name: id, status: 'running', kind: 'acp', statusChangedMs: NOW - 5 * MIN, ...over });
const ws = (id: string, agents: AgentDto[], over: Partial<WorkspaceDto> = {}): WorkspaceDto => ({ id, name: id, path: `/${id}`, agents, groups: [], ...over });
const at = (id: number, over: Partial<OpenTicket> = {}): TicketAt => ({ connection: LOCAL, t: openTicket({ id, workspaceId: 'w', sinceMs: NOW - 10 * MIN, ...over }) });
const perm = (key: string, agentId: string, min = 1, workspaceId = 'w'): Asked => ({ connection: LOCAL, q: { key, agentId, askedMs: NOW - min * MIN, workspaceId, workspaceName: 'w', from: agentId, kind: 'permission', title: 'Bash ls', options: [] } });
const ticketAsk = (key: string, ticketId: number, agentId: string, min = 1): Asked => ({
  connection: LOCAL,
  q: { key, agentId, askedMs: NOW - min * MIN, workspaceId: 'w', workspaceName: 'w', from: `T-${ticketId}`, kind: 'ticket', ticketId, ticketTitle: 'Asked', question: 'ok?', detail: null, file: null, approval: false, planChange: false } as OpenQuestion,
});
const ctx = (over: Partial<SidebarContext> = {}): SidebarContext => ({ now: NOW, lastActions: new Map(), elapsed: () => null, quiet: () => null, reason: () => null, tabOpen: () => false, ...over });
const build = (list: WorkspaceDto[], tickets: TicketAt[] = [], asked: Asked[] = [], over: Partial<SidebarContext> = {}, cleared: string[] = []) => buildSidebar(list, tickets, asked, new Set(cleared), ctx(over));
const keys = (m: SidebarModel, i = 0) => m.groups[i].rows.map((r) => r.key);

describe('buildSidebar', () => {
  it('a ticket, its agent and its reviewer are one row, titled by the ticket', () => {
    const list = [ws('w', [agent('a'), agent('r', { reviewOf: 'a' })])];
    const m = build(list, [at(7, { title: 'Split sizes', agentId: 'a', reviewerId: 'r', state: 'review', subStatus: 'reviewing' })], [], { lastActions: new Map([['r', 'Read x.ts']]) });
    expect(m.groups[0].rows).toMatchObject([{ key: 't:w:7', title: 'Split sizes', state: 'working', line: 'Reviewer: Read x.ts', agent: { id: 'a' } }]);
    expect(m.groups[0].idle).toEqual([]);
  });

  it('a ticket at work says what its agent did last', () => {
    const m = build([ws('w', [agent('a')])], [at(7, { agentId: 'a' })], [], { lastActions: new Map([['a', 'Edit a.rs']]), elapsed: () => '3:05' });
    expect(m.groups[0].rows).toMatchObject([{ line: 'Edit a.rs', time: '3:05' }]);
  });

  it('an epic’s lead and its sub-task at work are two rows', () => {
    const m = build([ws('w', [agent('lead'), agent('sub')])], [at(1, { kind: 'epic', agentId: 'lead', subtasks: 5, subtasksMerged: 3, sinceMs: 1 }), at(2, { label: 'T-1.1', parentId: 1, agentId: 'sub' })]);
    expect(m.groups[0].rows.map((r) => [r.key, r.line])).toEqual([['t:w:1', '3 of 5 merged'], ['t:w:2', 'Running']]);
  });

  it('without a ticket the tab’s name; a teammate has a row, a plain subagent none', () => {
    const list = [ws('w', [agent('lead'), agent('plain', { parentId: 'lead' }), agent('mate', { parentId: 'lead' })])];
    const m = build(list, [], [], { tabOpen: (a) => a.id === 'mate' });
    expect(m.groups[0].rows.map((r) => [r.title, r.under])).toEqual([['lead', null], ['mate', 'lead']]);
  });

  it('a plain subagent’s question is its lead’s card, and two asks are one card', () => {
    const list = [ws('w', [agent('lead'), agent('plain', { parentId: 'lead' })])];
    const m = build(list, [], [perm('1', 'plain', 9), perm('2', 'lead', 2)]);
    expect(m.needs).toMatchObject([{ agent: { id: 'lead' }, title: 'lead', sinceMs: NOW - 9 * MIN, ask: { kind: 'question', asked: { q: { key: '1' } }, more: 1 } }]);
    expect(m.groups[0]).toMatchObject({ rows: [], counts: { quiet: 0, working: 0, done: 0 } });
  });

  it('an agent and its ticket both asking are two cards, and no row', () => {
    const m = build([ws('w', [agent('a', { status: 'needs_you' })])], [at(7, { title: 'Drop', agentId: 'a', state: 'blocked' })], [perm('p', 'a', 1), ticketAsk('t', 7, 'a', 4)]);
    expect(m.needs.map((n) => [n.title, n.ask.kind === 'question' && n.ask.asked.q.key])).toEqual([['Drop', 't'], ['Drop', 'p']]);
    expect(keys(m)).toEqual([]);
  });

  it('a ticket that asks is not also its agent asking', () => {
    const m = build([ws('w', [agent('a', { status: 'needs_you' })])], [], [ticketAsk('t', 7, 'a')]);
    expect(m.needs.map((n) => [n.key, n.title])).toEqual([[`${LOCAL}:t`, 'Asked']]);
    expect(keys(m)).toEqual([]);
  });

  it('a ticket that waits for your merge is a card', () => {
    const m = build([ws('w', [agent('a', { status: 'done' })])], [at(95, { agentId: 'a', state: 'review', waitsForOwner: true })]);
    expect(m.needs).toMatchObject([{ key: `merge:${LOCAL}:w:95`, title: 'Ticket 95', ask: { kind: 'merge' } }]);
    expect(keys(m)).toEqual([]);
  });

  it('what needs you without saying what is a card to open', () => {
    const m = build([ws('w', [agent('sh', { kind: 'shell', claudeActive: true, status: 'needs_you' }), agent('p', { planOf: 'T-3', status: 'needs_you' })])], [], [], { reason: () => 'Needs permission: Bash' });
    expect(m.needs).toMatchObject([{ key: 'open:sh', ask: { kind: 'open', line: 'Needs permission: Bash' } }, { key: 'open:p' }]);
  });

  it('the longest wait is first across workspaces, an unknown one last', () => {
    const list = [ws('w', [agent('a', { status: 'needs_you', statusChangedMs: undefined })]), ws('v', [agent('b'), agent('c')])];
    expect(build(list, [], [perm('b', 'b', 3, 'v'), perm('c', 'c', 8, 'v')]).needs.map((n) => n.agent?.id)).toEqual(['c', 'b', 'a']);
  });

  it('quiet, then working by length, then done by age; the rest is idle', () => {
    const list = [ws('w', [
      agent('new', { statusChangedMs: NOW - MIN }), agent('d1', { status: 'done', statusChangedMs: NOW - 9 * MIN }), agent('old', { statusChangedMs: NOW - 9 * MIN }), agent('d2', { status: 'done', statusChangedMs: NOW - MIN }),
      agent('q'), agent('i', { status: 'idle' }), agent('s', { status: 'stopped' }), agent('l', { limitedUntil: 99, statusChangedMs: NOW - 2 * MIN }),
    ])];
    const m = build(list, [], [], { quiet: (a) => (a.id === 'q' ? '9m' : null) });
    expect(keys(m)).toEqual(['a:q', 'a:old', 'a:l', 'a:new', 'a:d2', 'a:d1']);
    expect(m.groups[0].idle.map((r) => r.key)).toEqual(['a:i', 'a:s']);
    expect(m.groups[0].counts).toEqual({ quiet: 1, working: 3, done: 2 });
    expect(m.groups[0].rows[0].time).toBe('quiet 9m');
  });

  it('a merged ticket stays with its agent until cleared', () => {
    const list = [ws('w', [agent('a', { status: 'idle' })])];
    const none = at(93, { state: 'done', agentId: 'a', nothingToDo: true, sinceMs: NOW - 31 * MIN });
    expect(build(list, [none]).groups[0].rows).toMatchObject([{ key: 't:w:93', agent: { id: 'a' }, line: 'Nothing to do', time: '31m ago' }]);
    const m = build(list, [none], [], {}, [clearedKey(none)]);
    expect(m.groups[0].rows).toEqual([]);
    expect(m.groups[0].idle.map((r) => r.key)).toEqual(['t:w:93']);
  });

  it('a ticket without a tab in its workspace has no row, whatever its state', () => {
    const m = build([ws('w', [agent('lead'), agent('plain', { parentId: 'lead' })])], [at(1, { state: 'done', agentId: 'gone' }), at(2, { state: 'blocked', agentId: 'gone' }), at(3, { agentId: 'gone' }), at(4), at(5, { agentId: 'plain' })]);
    expect(keys(m)).toEqual(['a:lead']);
    expect(m.groups[0]).toMatchObject({ idle: [], counts: { quiet: 0, working: 1, done: 0 } });
  });

  it('but one that waits for your merge is still a card', () => {
    expect(build([ws('w', [])], [at(95, { agentId: 'gone', state: 'review', waitsForOwner: true })]).needs).toMatchObject([{ agent: null, ask: { kind: 'merge' } }]);
  });

  it('an agent with an earlier ticket too is one row, as it is one tab', () => {
    expect(keys(build([ws('w', [agent('a')])], [at(1, { state: 'done', agentId: 'a' }), at(2, { agentId: 'a' })]))).toEqual(['t:w:2']);
  });

  it('keeps the order of the workspaces, empty ones too, and tickets on their own machine', () => {
    const list = [ws('w', []), ws('b', []), ws('w', [agent('a')], { connectionId: 'box' })];
    const m = build(list, [{ ...at(1, { agentId: 'a' }), connection: 'box' }]);
    expect(m.groups.map((g) => g.rows.length)).toEqual([0, 0, 1]);
  });
});

describe('search', () => {
  const m = build(
    [ws('w', [agent('a'), agent('zsh', { status: 'idle' }), agent('m', { status: 'done' })], { name: 'hmux' }), ws('s', [agent('Cart'), agent('b')], { name: 'storefront' })],
    [at(98, { title: 'Keep split sizes', agentId: 'a' }), at(95, { title: 'Resize', agentId: 'm', state: 'review', waitsForOwner: true })],
  );
  const hits = (text: string) => {
    const r = search(m, text);
    return [r.needs.map((n) => n.title), r.groups.map((g) => [g.ws.name, ...g.rows.map((x) => x.title), ...g.idle.map((x) => x.title)])];
  };
  it('matches a ticket’s number and title, an agent and a workspace, ignoring case', () => {
    expect(hits(' t-95 ')).toEqual([['Resize'], []]);
    expect(hits('SPLIT')).toEqual([[], [['hmux', 'Keep split sizes']]]);
    expect(hits('storefront')).toEqual([[], [['storefront', 'Cart', 'b']]]);
    expect(hits('hmux')).toEqual([['Resize'], [['hmux', 'Keep split sizes', 'zsh']]]);
    expect(hits('zsh')).toEqual([[], [['hmux', 'zsh']]]);
  });
  it('no text is no search', () => expect(search(m, '  ')).toBe(m));
});

describe('keepOrder', () => {
  it('what is shown stays where it is, with its news; the new joins the end', () => {
    const k = (key: string, v = 0) => ({ key, v });
    expect(keepOrder([k('a'), k('b'), k('c')], [k('c', 1), k('d'), k('b')])).toEqual([k('b'), k('c', 1), k('d')]);
  });

  it.each([
    ['Bash cargo test -p hmux', 'cargo test -p hmux'],
    ['Bash cd /Users/me/dev/hmux && git status', 'git status'],
    ['Bash cd "/a b/c"; ls', 'ls'],
    ['Bash cd /tmp', 'cd /tmp'],
    ['Bash', 'Bash'],
    ['mcp__hmux__spawn_agent Reviewer', 'spawn agent Reviewer'],
    ['mcp__plugin_docs__get-doc', 'get doc'],
    ['Edit /Users/me/dev/hmux/src/a b.rs', 'Edit a b.rs'],
    ['Thinking', 'Thinking'],
  ])('%s reads as %s', (action, line) => {
    expect(build([ws('w', [agent('a')])], [], [], { lastActions: new Map([['a', action]]) }).groups[0].rows[0].line).toBe(line);
  });
});
