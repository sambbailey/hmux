import { TranscriptBlock } from './api.service';
import { Item, buildView, categoryOf, groupSummary, CallView } from './transcript-view';

const use = (id: string, name: string, arg = ''): TranscriptBlock => ({ kind: 'tool_use', id, name, arg, ts_ms: null });
const res = (id: string, summary: string, is_error = false): TranscriptBlock => ({ kind: 'tool_result', tool_use_id: id, is_error, summary, text: summary, ts_ms: null });
const text = (t: string): TranscriptBlock => ({ kind: 'text', text: t });
const groups = (items: Item[]) => items.filter((i): i is Extract<Item, { type: 'group' }> => i.type === 'group');
const call = (name: string): CallView => ({ id: name, name, arg: '', category: categoryOf(name), result: null, startedMs: null });

describe('buildView', () => {
  it('a note block becomes a note item, in place', () => {
    const items = buildView([{ kind: 'note', text: '[The user told subagent "tests": skip it]' }, text('ok')]);
    expect(items).toEqual([{ type: 'note', text: '[The user told subagent "tests": skip it]' }, { type: 'text', text: 'ok' }]);
  });

  it('merges a result into its call by id', () => {
    const items = buildView([use('a', 'Bash', 'ls'), res('a', 'file.txt')]);
    const g = groups(items);
    expect(g).toHaveLength(1);
    expect(g[0].calls[0]).toMatchObject({ id: 'a', name: 'Bash', arg: 'ls', category: 'shell', result: { isError: false, summary: 'file.txt', text: 'file.txt' } });
    expect(g[0].active).toBe(false);
  });

  it('consecutive tool calls with no text between them form one group', () => {
    const items = buildView([use('a', 'Bash'), res('a', 'x'), use('b', 'Read'), res('b', 'y'), use('c', 'Grep'), use('d', 'Grep')]);
    expect(groups(items)).toHaveLength(1);
    expect(groups(items)[0].calls.map((c) => c.id)).toEqual(['a', 'b', 'c', 'd']);
  });

  it('assistant text between calls splits groups', () => {
    const items = buildView([use('a', 'Bash'), res('a', 'x'), text('now this'), use('b', 'Bash'), res('b', 'y')]);
    expect(items.map((i) => i.type)).toEqual(['group', 'text', 'group']);
  });

  it('thinking between calls does not split the group', () => {
    const items = buildView([use('a', 'Bash'), res('a', 'x'), { kind: 'thinking', text: 'hmm' }, use('b', 'Bash'), res('b', 'y')]);
    expect(groups(items)).toHaveLength(1);
    expect(groups(items)[0].calls).toHaveLength(2);
    expect(items.some((i) => i.type === 'thinking')).toBe(true);
  });

  it('keeps the prompt first as its own item', () => {
    const items = buildView([{ kind: 'prompt', text: 'do it' }, use('a', 'Bash')]);
    expect(items[0]).toEqual({ type: 'prompt', text: 'do it' });
    expect(items[1].type).toBe('group');
  });

  it('a call without a result makes the last group active, and only the last', () => {
    const open = buildView([use('a', 'Bash'), text('t'), use('b', 'Bash')]);
    expect(groups(open).map((g) => g.active)).toEqual([false, true]);
    const done = buildView([use('a', 'Bash'), res('a', 'x')]);
    expect(groups(done)[0].active).toBe(false);
  });

  it('a result that arrives in a later call of buildView merges, parallel calls resolve out of order', () => {
    const items = buildView([use('a', 'Bash'), use('b', 'Bash'), res('b', 'second'), res('a', 'first')]);
    const g = groups(items)[0];
    expect(g.calls.map((c) => c.result?.summary)).toEqual(['first', 'second']);
    expect(g.active).toBe(false);
  });

  it('an orphan result becomes orphan_result and does not throw', () => {
    const items = buildView([res('gone', 'late', true)]);
    expect(items).toEqual([{ type: 'orphan_result', summary: 'late', text: 'late', isError: true }]);
  });

  it('an error result is carried on the call', () => {
    const g = groups(buildView([use('a', 'Bash'), res('a', 'Error: boom', true)]))[0];
    expect(g.calls[0].result?.isError).toBe(true);
  });

  it('returns nothing for no blocks', () => {
    expect(buildView([])).toEqual([]);
  });
});

describe('categoryOf', () => {
  it('maps tools to categories', () => {
    expect(categoryOf('Grep')).toBe('search');
    expect(categoryOf('Glob')).toBe('search');
    expect(categoryOf('Read')).toBe('read');
    expect(categoryOf('Bash')).toBe('shell');
    for (const n of ['Edit', 'Write', 'NotebookEdit']) expect(categoryOf(n)).toBe('edit');
    expect(categoryOf('WebSearch')).toBe('web');
    expect(categoryOf('WebFetch')).toBe('web');
    expect(categoryOf('SubagentHandback')).toBe('other');
  });
});

describe('groupSummary', () => {
  it('summarises by category in a fixed order', () => {
    const calls = [call('Grep'), ...Array.from({ length: 6 }, () => call('Bash'))];
    expect(groupSummary(calls)).toBe('Searched for 1 pattern, ran 6 shell commands');
    expect(groupSummary([call('Read'), call('Read'), call('Edit')])).toBe('Read 2 files, edited 1 file');
  });

  it('uses singular and plural', () => {
    expect(groupSummary([call('Grep'), call('Glob')])).toBe('Searched for 2 patterns');
    expect(groupSummary([call('Bash')])).toBe('Ran 1 shell command');
    expect(groupSummary([call('Read')])).toBe('Read 1 file');
    expect(groupSummary([call('Write'), call('Edit')])).toBe('Edited 2 files');
    expect(groupSummary([call('WebSearch')])).toBe('Searched the web');
    expect(groupSummary([call('WebFetch'), call('WebSearch')])).toBe('Searched the web 2 times');
    expect(groupSummary([call('Foo')])).toBe('Used 1 other tool');
    expect(groupSummary([call('Foo'), call('Bar')])).toBe('Used 2 other tools');
  });

  it('is empty for no calls', () => {
    expect(groupSummary([])).toBe('');
  });
});
