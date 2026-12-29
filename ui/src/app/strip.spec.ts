import { AgentDto, GroupDto, LayoutNode, SimTabDto } from './api.service';
import { dropRect, groupsAfterDrop, isTerminalItem, sectionOf, stripItems } from './strip';

const agent = (id: string, extra: Partial<AgentDto> = {}): AgentDto => ({ id, name: id, status: 'idle', ...extra }) as AgentDto;
const leaf = (agentId: string): LayoutNode => ({ type: 'leaf', agentId });
const pair = (id: string, a: string, b: string): GroupDto => ({ id, tree: { type: 'split', dir: 'row', ratio: 0.5, a: leaf(a), b: leaf(b) } });

const sim = (id: string): SimTabDto => ({ id, kind: 'simulator', udid: `U-${id}`, name: 'iPhone 17' });

describe('stripItems', () => {
  it('solo_tabs_keep_their_order_and_are_numbered_as_shown', () => {
    const items = stripItems([agent('a'), agent('b')], []);
    expect(items.map((i) => [i.key, i.grouped, i.members.map((m) => m.i)])).toEqual([
      ['a', false, [0]],
      ['b', false, [1]],
    ]);
  });

  it('a_group_sits_where_its_first_member_is_with_its_members_together', () => {
    const items = stripItems([agent('a'), agent('b'), agent('c')], [pair('g', 'c', 'a')]);
    expect(items.map((i) => i.key)).toEqual(['g', 'b']);
    expect(items[0].members.map((m) => [m.a.id, m.i])).toEqual([
      ['c', 0],
      ['a', 1],
    ]);
    expect(items[1].members[0].i).toBe(2);
  });

  it('a_group_with_one_live_member_shows_as_a_plain_tab', () => {
    const items = stripItems([agent('a')], [pair('g', 'a', 'gone')]);
    expect(items).toEqual([{ key: 'a', grouped: false, members: [{ a: agent('a'), i: 0 }] }]);
  });
});

describe('stripItems terminals', () => {
  const t = (id: string) => agent(id, { kind: 'shell' });

  it('terminals_go_last_and_are_numbered_as_shown', () => {
    const items = stripItems([t('t1'), agent('a'), t('t2'), agent('b')], []);
    expect(items.map((i) => [i.key, i.members[0].i])).toEqual([['a', 0], ['b', 1], ['t1', 2], ['t2', 3]]);
  });

  it('a_mixed_split_goes_with_the_agents_and_an_all_terminal_one_with_the_terminals', () => {
    const tops = [t('t1'), t('t2'), t('t3'), agent('a')];
    const items = stripItems(tops, [pair('tt', 't1', 't2'), pair('mix', 't3', 'a')]);
    expect(items.map((i) => [i.key, isTerminalItem(i)])).toEqual([['mix', false], ['tt', true]]);
    expect(items.flatMap((i) => i.members.map((m) => m.i))).toEqual([0, 1, 2, 3]);
  });

  it('claude_in_a_terminal_stays_with_the_terminals', () => {
    const claude = agent('t1', { kind: 'shell', claudeActive: true });
    expect(stripItems([claude, agent('a')], []).map((i) => i.key)).toEqual(['a', 't1']);
  });
});

describe('stripItems ticket agents', () => {
  const t = (id: string) => agent(id, { kind: 'shell' });
  const on = (id: string) => agent(id, { ticketOf: 'T-9' });

  it('they_stand_between_the_chats_and_the_terminals_and_are_numbered_so', () => {
    const items = stripItems([on('k1'), t('t1'), agent('a'), on('k2'), agent('b')], []);
    expect(items.map((i) => [i.key, sectionOf(i), i.members[0].i])).toEqual([
      ['a', 'chats', 0], ['b', 'chats', 1], ['k1', 'tickets', 2], ['k2', 'tickets', 3], ['t1', 'terminals', 4],
    ]);
  });

  it('a_split_with_a_chat_is_a_chats_and_one_without_stays_with_the_tickets', () => {
    const tops = [on('k1'), on('k2'), on('k3'), agent('a'), t('t1'), sim('s1')];
    const items = stripItems(tops, [pair('mix', 'k1', 'a'), pair('term', 'k2', 't1'), pair('sim', 'k3', 's1')]);
    expect(items.map((i) => [i.key, sectionOf(i)])).toEqual([['mix', 'chats'], ['term', 'tickets'], ['sim', 'tickets']]);
  });
});

describe('dropRect', () => {
  const r = { left: 10, top: 20, width: 100, height: 60 };

  it('an_edge_zone_is_that_half_and_center_is_the_whole_cell', () => {
    expect(dropRect(r, 'left')).toEqual({ left: 10, top: 20, width: 50, height: 60 });
    expect(dropRect(r, 'right')).toEqual({ left: 60, top: 20, width: 50, height: 60 });
    expect(dropRect(r, 'top')).toEqual({ left: 10, top: 20, width: 100, height: 30 });
    expect(dropRect(r, 'bottom')).toEqual({ left: 10, top: 50, width: 100, height: 30 });
    expect(dropRect(r, 'center')).toEqual(r);
  });
});

describe('groupsAfterDrop', () => {
  const tops = [agent('a'), agent('b'), agent('c')];

  it('a_tab_dropped_on_a_solo_tab_pairs_with_it', () => {
    const next = groupsAfterDrop(tops, [], 'a', { kind: 'tab', agentId: 'b' });
    expect(next).toHaveLength(1);
    expect(new Set(next!.flatMap((g) => (g.tree.type === 'split' ? [g.tree.a, g.tree.b] : [])).map((n) => (n.type === 'leaf' ? n.agentId : '')))).toEqual(new Set(['a', 'b']));
  });

  it('a_grouped_tab_released_on_the_strip_leaves_its_group', () => {
    expect(groupsAfterDrop(tops, [pair('g', 'a', 'b')], 'a', { kind: 'strip' })).toEqual([]);
  });

  it('nothing_changes_for_a_solo_tab_on_the_strip_or_a_drop_on_nothing', () => {
    expect(groupsAfterDrop(tops, [], 'a', { kind: 'strip' })).toBeNull();
    expect(groupsAfterDrop(tops, [], 'a', { kind: 'none' })).toBeNull();
  });

  it('a_subagent_or_reviewer_tab_is_never_grouped', () => {
    const withKid = [...tops, agent('kid', { parentId: 'a' }), agent('rev', { reviewOf: 'b' })];
    expect(groupsAfterDrop(withKid, [], 'kid', { kind: 'tab', agentId: 'b' })).toBeNull();
    expect(groupsAfterDrop(withKid, [], 'rev', { kind: 'cell', agentId: 'a', zone: 'left' })).toBeNull();
  });
});

describe('simulator tabs', () => {
  const t = (id: string) => agent(id, { kind: 'shell' });

  it('alone_or_with_a_terminal_it_goes_with_the_terminals_and_with_an_agent_with_the_agents', () => {
    const tabs = [t('t1'), agent('a'), agent('b'), sim('s1'), sim('s2'), sim('s3')];
    const items = stripItems(tabs, [pair('ts', 't1', 's1'), pair('as', 'a', 's2')]);
    expect(items.map((i) => [i.key, isTerminalItem(i)])).toEqual([['as', false], ['b', false], ['ts', true], ['s3', true]]);
    expect(items.flatMap((i) => i.members.map((m) => [m.a.id, m.i]))).toEqual([['a', 0], ['s2', 1], ['b', 2], ['t1', 3], ['s1', 4], ['s3', 5]]);
  });

  it('dropped_on_an_agents_cell_it_splits_that_cell', () => {
    const next = groupsAfterDrop([agent('a'), sim('s1')], [], 's1', { kind: 'cell', agentId: 'a', zone: 'right' });
    expect(next![0].tree).toEqual({ type: 'split', dir: 'row', ratio: 0.5, a: leaf('a'), b: leaf('s1') });
  });

  it('two_simulators_can_share_a_split', () => {
    const next = groupsAfterDrop([agent('a'), sim('s1'), sim('s2')], [pair('g', 'a', 's1')], 's2', { kind: 'cell', agentId: 's1', zone: 'bottom' });
    expect(next).toHaveLength(1);
    expect(JSON.stringify(next)).toContain('s2');
  });
});
