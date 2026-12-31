import { AgentDto, WorkspaceDto } from '../api.service';
import { OpenQuestion } from '../open-question';
import { stripItems } from '../strip';
import { LOCAL } from '../transport-routing';
import { OpenTicket, TicketAt } from './open-tickets.service';
import { Asked } from './questions';
import { allRows, buildSidebar, clusters, draggable, keepOrder, search, SidebarContext, SidebarModel } from './sidebar-model';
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
const ctx = (over: Partial<SidebarContext> = {}): SidebarContext => ({ now: NOW, elapsed: () => null, quiet: () => null, reason: () => null, tabOpen: () => false, sims: () => [], ticketTabs: () => [], ...over });
const build = (list: WorkspaceDto[], tickets: TicketAt[] = [], asked: Asked[] = [], over: Partial<SidebarContext> = {}) => buildSidebar(list, tickets, asked, ctx(over));
const titles = (m: SidebarModel, i = 0) => m.groups[i].rows.map((r) => r.title);

describe('buildSidebar', () => {
  it('lists every tab in the workspace’s order, whatever it is doing', () => {
    const list = [ws('w', [agent('i', { status: 'idle' }), agent('zsh', { kind: 'shell', status: 'idle' }), agent('run'), agent('s', { status: 'stopped' }), agent('d', { status: 'done' }), agent('q')])];
    const m = build(list, [], [], { quiet: (a) => (a.id === 'q' ? '9m' : null) });
    expect(titles(m)).toEqual(['i', 'run', 's', 'd', 'q', 'zsh']);
    expect(m.groups[0].counts).toEqual({ needs: 0, quiet: 1, working: 1, done: 1 });
  });

  it('split tabs sit together, as they do there', () => {
    const tree = { type: 'split', dir: 'row', ratio: 0.5, a: { type: 'leaf', agentId: 'a' }, b: { type: 'leaf', agentId: 'c' } } as const;
    const list = [ws('w', [agent('a'), agent('b'), agent('c')], { groups: [{ id: 'g', tree }] })];
    const there = stripItems(list[0].agents, list[0].groups!).flatMap((x) => x.members.map((y) => y.a.name));
    expect(titles(build(list))).toEqual(there);
    expect(there).toEqual(['a', 'c', 'b']);
  });

  it('a split is one box, with the teams of its members in it', () => {
    const tree = { type: 'split', dir: 'row', ratio: 0.5, a: { type: 'leaf', agentId: 'a' }, b: { type: 'leaf', agentId: 'c' } } as const;
    const rows = build([ws('w', [agent('a'), agent('rev', { reviewOf: 'a' }), agent('b'), agent('c')], { groups: [{ id: 'g', tree }] })]).groups[0].rows;
    expect(clusters(rows).map((c) => [c.size, c.rows.map((r) => r.title)])).toEqual([[2, ['a', 'rev', 'c']], [0, ['b']]]);
    expect(rows.map(draggable)).toEqual(['a', null, 'c', 'b']);
  });

  it('a tab keeps its own name with a ticket too, and a merged or tabless ticket adds nothing', () => {
    const m = build([ws('w', [agent('a')])], [at(1, { state: 'done', agentId: 'a' }), at(2, { agentId: 'a', title: 'Split' }), at(3, { agentId: 'gone' }), at(4)]);
    expect(titles(m)).toEqual(['a']);
    expect(m.groups[0].rows[0].ticket?.t.id).toBe(2);
  });

  it('teammates with a tab and reviewers follow their lead; plain subagents have no tab', () => {
    const list = [ws('w', [agent('lead'), agent('plain', { parentId: 'lead' }), agent('mate', { parentId: 'lead' }), agent('rev', { reviewOf: 'lead' }), agent('b')])];
    expect(build(list, [], [], { tabOpen: (a) => a.id === 'mate' }).groups[0].rows.map((r) => [r.title, r.under])).toEqual([['lead', null], ['mate', 'lead'], ['rev', 'lead'], ['b', null]]);
  });

  it('ticket tabs come after the agents, simulators with the terminals', () => {
    const m = build([ws('w', [agent('zsh', { kind: 'shell' }), agent('a')])], [at(5, { title: 'Known' })], [], {
      sims: () => [{ id: 's', udid: 'u', name: 'iPhone', kind: 'simulator' }],
      ticketTabs: () => [{ id: 4, name: 'Mine' }, { id: 5, name: null }, { id: 6, name: null }, { id: 0, name: null }],
    });
    expect(titles(m)).toEqual(['a', 'T-4 Mine', 'T-5 Known', 'T-6', 'New ticket', 'zsh', 'iPhone']);
  });

  it('a ticket tab being planned is at work while its planner is; one past planning is not', () => {
    const list = [ws('w', [agent('p4', { planOf: 'T-4' }), agent('p5', { planOf: 'T-5' }), agent('p6', { planOf: 'T-6', status: 'idle' })])];
    const g = build(list, [at(5)], [], { ticketTabs: () => [4, 5, 6].map((id) => ({ id, name: null })) }).groups[0];
    expect(g.rows.map((r) => r.state)).toEqual(['working', 'idle', 'idle']);
    expect(g.counts.working).toBe(1);
  });

  it('a sub-task’s ticket tab is named T-<epic>.<n>', () => {
    const m = build([ws('w', [])], [at(7, { label: 'T-1.2', title: 'Known' })], [], {
      ticketTabs: () => [{ id: 7, name: null }, { id: 8, name: 'Other', label: 'T-1.3' }, { id: 9, name: null, label: 'T-1.4' }],
    });
    expect(titles(m)).toEqual(['T-1.2 Known', 'T-1.3 Other', 'T-1.4']);
  });

  it('a line stands above the tickets and above the terminals, none in a remote’s one list', () => {
    const list = [ws('w', [agent('k', { ticketOf: 'T-4' }), agent('rev', { reviewOf: 'k' }), agent('zsh', { kind: 'shell' }), agent('a')])];
    const rows = build(list, [], [], { ticketTabs: () => [{ id: 7, name: 'Page' }] }).groups[0].rows;
    expect(clusters(rows).map((c) => [c.rows[0].title, c.line])).toEqual([['a', false], ['k', true], ['rev', false], ['T-7 Page', false], ['zsh', true]]);
    expect(clusters(rows, false).some((c) => c.line)).toBe(false);
    const alone = build([ws('w', [agent('k', { ticketOf: 'T-4' })])]).groups[0].rows;
    expect(clusters(alone).map((c) => c.line)).toEqual([false]);
  });

  it('says at the right what the tab says there', () => {
    const list = [ws('w', [agent('a'), agent('q'), agent('i', { status: 'idle' })])];
    const m = build(list, [], [], { elapsed: (a) => (a.id === 'i' ? null : '3:05'), quiet: (a) => (a.id === 'q' ? '9m' : null) });
    expect(m.groups[0].rows.map((r) => r.time)).toEqual(['3:05', 'quiet 9m', '']);
  });

  it('a ticket at its checks reads working, with which and for how long', () => {
    const checks = (state: 'waiting' | 'running') => ({ state, sinceMs: NOW - 130_000 });
    const list = [ws('w', [agent('a', { status: 'done', checks: checks('waiting') }), agent('b', { status: 'idle', checks: checks('running') }), agent('c', { status: 'done' })])];
    const rows = build(list).groups[0].rows;
    expect(rows.map((r) => [r.state, r.time])).toEqual([['working', 'queued 2:10'], ['working', 'checks 2:10'], ['done', '']]);
  });

  it('who needs you is a card, and still in the list', () => {
    const m = build([ws('w', [agent('a', { status: 'needs_you' }), agent('p', { planOf: 'T-3', status: 'needs_you' })])], [], [], { reason: () => 'Needs permission: Bash' });
    expect(m.needs).toMatchObject([{ key: 'open:a', ask: { kind: 'open', line: 'Needs permission: Bash' } }, { key: 'open:p' }]);
    expect(titles(m)).toEqual(['a']);
  });

  it('a plain subagent’s question is its lead’s card, and two asks are one card', () => {
    const list = [ws('w', [agent('lead'), agent('plain', { parentId: 'lead' })])];
    const m = build(list, [], [perm('1', 'plain', 9), perm('2', 'lead', 2)]);
    expect(m.needs).toMatchObject([{ agent: { id: 'lead' }, title: 'lead', sinceMs: NOW - 9 * MIN, ask: { kind: 'question', asked: { q: { key: '1' } }, more: 1 } }]);
  });

  it('an agent and its ticket both asking are two cards', () => {
    const m = build([ws('w', [agent('a', { status: 'needs_you' })])], [at(7, { title: 'Drop', agentId: 'a', state: 'blocked' })], [perm('p', 'a', 1), ticketAsk('t', 7, 'a', 4)]);
    expect(m.needs.map((n) => [n.title, n.ask.kind === 'question' && n.ask.asked.q.key])).toEqual([['Drop', 't'], ['Drop', 'p']]);
  });

  it('a ticket that asks is not also its agent asking', () => {
    const m = build([ws('w', [agent('a', { status: 'needs_you' })])], [], [ticketAsk('t', 7, 'a')]);
    expect(m.needs.map((n) => [n.key, n.title])).toEqual([[`${LOCAL}:t`, 'Asked']]);
  });

  it('a planner’s question or plan is one card, not also its tab asking', () => {
    const list = [ws('w', [agent('p', { planOf: 'T-3', status: 'needs_you' }), agent('r', { planOf: 'T-4', status: 'needs_you' })])];
    const question: Asked = { connection: LOCAL, q: { key: 'plan:w:3:1', agentId: 'p', askedMs: NOW - 2 * MIN, workspaceId: 'w', workspaceName: 'w', from: 'T-3', kind: 'question', message: 'Where?', ticketId: 3, fields: [] } };
    const approval = ticketAsk('ready:w:4:ab', 4, 'r');
    const m = build(list, [], [question, approval]);
    expect(m.needs.map((n) => n.key)).toEqual([`${LOCAL}:plan:w:3:1`, `${LOCAL}:ready:w:4:ab`]);
  });

  it('a ticket that waits for your merge is a card, with or without a tab', () => {
    const m = build([ws('w', [agent('a', { status: 'done' })])], [at(95, { agentId: 'a', state: 'review', waitsForOwner: true }), at(96, { agentId: 'gone', state: 'review', waitsForOwner: true })]);
    expect(m.needs).toMatchObject([{ key: `merge:${LOCAL}:w:95`, title: 'Ticket 95', ask: { kind: 'merge' } }, { agent: null, ask: { kind: 'merge' } }]);
  });

  it('the longest wait is first across workspaces, an unknown one last', () => {
    const list = [ws('w', [agent('a', { status: 'needs_you', statusChangedMs: undefined })]), ws('v', [agent('b'), agent('c')])];
    expect(build(list, [], [perm('b', 'b', 3, 'v'), perm('c', 'c', 8, 'v')]).needs.map((n) => n.agent?.id)).toEqual(['c', 'b', 'a']);
  });

  it('keeps the order of the workspaces, empty ones too, and tickets on their own machine', () => {
    const list = [ws('w', [agent('a')]), ws('b', []), ws('w', [agent('a')], { connectionId: 'box' })];
    const m = build(list, [{ ...at(1, { agentId: 'a' }), connection: 'box' }]);
    expect(m.groups.map((g) => g.rows.map((r) => r.ticket?.t.id))).toEqual([[undefined], [], [1]]);
  });
});

describe('search', () => {
  const m = build(
    [ws('w', [agent('a'), agent('zsh', { status: 'idle' }), agent('m', { status: 'done' })], { name: 'hmux' }), ws('s', [agent('Cart'), agent('b')], { name: 'storefront' })],
    [at(98, { title: 'Keep split sizes', agentId: 'a' }), at(95, { title: 'Resize', agentId: 'm', state: 'review', waitsForOwner: true })],
  );
  const hits = (text: string) => {
    const r = search(m, text);
    return [r.needs.map((n) => n.title), r.groups.map((g) => [g.ws.name, ...g.rows.map((x) => x.title)])];
  };
  it('matches a ticket’s number and title, an agent and a workspace, ignoring case', () => {
    expect(hits(' t-95 ')).toEqual([['Resize'], [['hmux', 'm']]]);
    expect(hits('SPLIT')).toEqual([[], [['hmux', 'a']]]);
    expect(hits('storefront')).toEqual([[], [['storefront', 'Cart', 'b']]]);
    expect(hits('hmux')).toEqual([['Resize'], [['hmux', 'a', 'zsh', 'm']]]);
    expect(hits('zsh')).toEqual([[], [['hmux', 'zsh']]]);
  });
  it('no text is no search', () => expect(search(m, '  ')).toBe(m));
});

describe('keepOrder', () => {
  it('what is shown stays where it is, with its news; the new joins the end', () => {
    const k = (key: string, v = 0) => ({ key, v });
    expect(keepOrder([k('a'), k('b'), k('c')], [k('c', 1), k('d'), k('b')])).toEqual([k('b'), k('c', 1), k('d')]);
  });
});

describe('buildSidebar with a linked workspace', () => {
  const home = ws('w', [agent('a')]);
  const far = ws('far', [agent('d'), agent('n', { status: 'needs_you' })], { connectionId: 'r1' });
  const twinOf = (offline: boolean) => ({ twinOf: (w: WorkspaceDto) => (w.id === 'w' ? { ws: far, name: 'devbox', offline } : null) });

  it('lists it once, counting both machines, with the remote’s questions in Needs you', () => {
    const m = build([home, far], [], [], twinOf(false));
    expect(m.groups.map((g) => g.ws.id)).toEqual(['w']);
    expect(m.groups[0].twin?.rows.map((r) => r.title)).toEqual(['d', 'n']);
    expect(m.groups[0].counts).toEqual({ needs: 1, quiet: 0, working: 2, done: 0 });
    expect(m.groups[0].twin?.counts).toEqual({ needs: 1, quiet: 0, working: 1, done: 0 });
    expect(m.needs.map((c) => [c.title, c.machine])).toEqual([['n', 'devbox']]);
    expect(allRows(m.groups[0]).map((r) => r.title)).toEqual(['a', 'd', 'n']);
    expect(search(m, 'devbox').groups[0].twin?.rows.length).toBe(2);
  });

  it('away, nothing of it asks or runs', () => {
    const m = build([home, far], [], [], twinOf(true));
    expect(m.needs).toEqual([]);
    expect(m.groups[0].counts).toEqual({ needs: 0, quiet: 0, working: 1, done: 0 });
    expect(m.groups[0].twin?.rows.map((r) => r.state)).toEqual(['idle', 'idle']);
  });
});
