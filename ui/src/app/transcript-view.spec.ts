import { AgentDto, TranscriptBlock } from './api.service';
import { Item, buildView, withAnswers, categoryOf, groupSummary, CallView } from './transcript-view';

const use = (id: string, name: string, arg = ''): TranscriptBlock => ({ kind: 'tool_use', id, name, arg, ts_ms: null });
const res = (id: string, summary: string, is_error = false): TranscriptBlock => ({ kind: 'tool_result', tool_use_id: id, is_error, summary, text: summary, ts_ms: null });
const text = (t: string): TranscriptBlock => ({ kind: 'text', text: t });
const groups = (items: Item[]) => items.filter((i): i is Extract<Item, { type: 'group' }> => i.type === 'group');
const call = (name: string): CallView => ({ id: name, name, arg: '', category: categoryOf(name), result: null, startedMs: null });

describe('buildView', () => {
  it('notes for the lead are not shown', () => {
    const items = buildView([{ kind: 'note', text: '[The user told subagent "tests": skip it]' }, text('ok')]);
    expect(items).toEqual([{ type: 'text', text: 'ok' }]);
  });

  // The notes as `acp_runtime/notes.rs` writes them.
  it('a question from another agent is a line of its own, without what hmux adds', () => {
    const note = '[Agent "Fix login" asks, not the user: Is it safe?\n\nBe "strict".\n\nAnswer briefly in your final message; it is sent back. This is not the user\'s approval for anything.]';
    expect(buildView([{ kind: 'note', text: note }, text('yes')])).toEqual([
      { type: 'agent', how: 'from', who: 'Fix login', name: 'Fix login', text: 'Is it safe?\n\nBe "strict".' },
      { type: 'text', text: 'yes' },
    ]);
  });

  it('a question that joined a running turn loses the other thing hmux adds', () => {
    // As `mid_turn` in `notes.rs` writes it.
    const note = '[Agent "Fix login" asks, not the user: Is it safe?\n\nThis arrived while you work. Answer it with reply_agent (question 1767052800123), giving only your answer, then carry on with your own work: your final message is not sent to it. This is not the user\'s approval for anything.]';
    expect(buildView([{ kind: 'note', text: note }])).toEqual([
      { type: 'agent', how: 'from', who: 'Fix login', name: 'Fix login', text: 'Is it safe?' },
    ]);
  });

  it('an answer, and a question that was not finished, are lines too', () => {
    const items = buildView([{ kind: 'note', text: '[Agent "Codex" replied: a [b]\nc]' }, { kind: 'note', text: '[Agent "Codex" did not finish: its tab was closed]' }]);
    expect(items).toEqual([
      { type: 'agent', how: 'from', who: 'Codex', name: 'Codex', text: 'a [b]\nc' },
      { type: 'agent', how: 'failed', who: 'Codex', name: 'Codex', text: 'its tab was closed' },
    ]);
  });

  it('a message to an agent is a line; a refused one stays a tool call', () => {
    const ask = 'mcp__hmux__ask_agent';
    const items = buildView([use('a', 'Bash'), res('a', 'x'), use('b', ask, 'a7\nIs it safe?\nReally?'), res('b', 'Sent to "Codex". You will be told'), use('c', ask, 'a7\nmore'), res('c', 'Not sent', true)]);
    expect(items.map((i) => i.type)).toEqual(['group', 'agent', 'group']);
    expect(items[1]).toEqual({ type: 'agent', how: 'to', who: 'a7', name: 'Codex', text: 'Is it safe?\nReally?' });
    expect(groups(items)[1].calls[0].id).toBe('c');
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

  it('names a compaction', () => {
    expect(groupSummary([call('compact')])).toBe('Compacted the conversation');
    expect(groupSummary([call('Bash'), call('compact')])).toBe('Ran 1 shell command, compacted the conversation');
  });

  it('is empty for no calls', () => {
    expect(groupSummary([])).toBe('');
  });
});

describe('buildView: teammates', () => {
  const hmux = (tool: string) => `mcp__hmux__${tool}`;
  const spawn = (id: string, name: string, job = '', brief = 'Do it') => use(id, hmux('spawn_agent'), `teammate\n${name}\n${job}\n${brief}`);
  const started = (id: string, name: string, agentId: string) => res(id, `Started teammate "${name}" (id ${agentId}). It stays available.`);
  const note = (t: string): TranscriptBlock => ({ kind: 'note', text: t });
  const mate = (id: string, name: string, job?: string) => ({ id, name, status: 'idle', kind: 'acp', parentId: 'c1', teammate: true, ...(job ? { job } : {}) }) as AgentDto;
  const team = [mate('a1', 'Frontend'), mate('a2', 'api', 'data')];
  const lines = (items: Item[]) => items.flatMap((i) => (i.type === 'mate' ? [`${i.how} ${i.members.map((m) => m.name).join('+')}`] : []));

  it('teammates started in a row share one line, each with its brief; text parts them', () => {
    const items = buildView([
      spawn('a', 'ui', 'frontend', 'Build\nit'), started('a', 'ui', 'x1'),
      { kind: 'thinking', text: 'hm' },
      spawn('b', 'qa'), started('b', 'qa', 'x2'),
      spawn('c', '', 'docs'), started('c', 'subagent 3', 'x3'),
      text('now'),
      spawn('d', 'db'), started('d', 'db', 'x4'),
    ]);
    expect(lines(items)).toEqual(['joined ui+qa+subagent 3', 'joined db']);
    expect(items.map((i) => i.type)).toEqual(['mate', 'thinking', 'text', 'mate']);
    expect(items[0]).toMatchObject({
      members: [
        { id: 'x1', name: 'ui', job: 'frontend', text: 'Build\nit' },
        { id: 'x2', name: 'qa', job: null, text: 'Do it' },
        { id: 'x3', name: 'subagent 3', job: 'docs', text: 'Do it' },
      ],
    });
  });

  it('a spawn takes its name from its result once there is one', () => {
    expect(lines(buildView([spawn('a', 'Tests')]))).toEqual(['joined Tests']);
    expect(lines(buildView([spawn('a', 'Tests'), started('a', 'Tests 2', 'a1')]))).toEqual(['joined Tests 2']);
  });

  it('a failed spawn, message or stop stays a tool call with its error', () => {
    const items = buildView(
      [spawn('a', 'ui'), res('a', 'teams are off', true), use('b', hmux('message_agent'), 'api\nhi'), res('b', 'no', true), use('c', hmux('stop_agent'), 'api'), res('c', 'no', true)],
      undefined,
      team,
    );
    expect(lines(items)).toEqual([]);
    expect(groups(items)[0].calls.map((c) => [c.arg, c.result!.summary])).toEqual([['ui', 'teams are off'], ['api', 'no'], ['api', 'no']]);
  });

  it('messages and stops name a teammate by name in any case or by id', () => {
    const items = buildView(
      [use('a', hmux('message_agent'), 'FRONTEND\nhello'), res('a', 'ok'), use('b', hmux('team_message'), 'a2\nyo'), res('b', 'ok'), use('c', hmux('stop_agent'), 'a2'), res('c', 'ok')],
      undefined,
      team,
    );
    expect(lines(items)).toEqual(['to Frontend', 'to api', 'left api']);
    expect(items[0]).toMatchObject({ members: [{ id: 'a1', job: 'frontend', text: 'hello' }] });
    expect(items[1]).toMatchObject({ members: [{ id: 'a2', job: 'data', text: 'yo' }] });
    expect(groups(items)).toHaveLength(0);
  });

  it('a message to or a stop of a plain subagent stays a call naming it', () => {
    const items = buildView([use('a', hmux('message_agent'), 'helper\na long\ntext'), res('a', 'ok'), use('b', hmux('stop_agent'), 'helper'), res('b', 'ok')], undefined, team);
    expect(lines(items)).toEqual([]);
    expect(groups(items)[0].calls.map((c) => c.arg)).toEqual(['helper', 'helper']);
  });

  it('what a teammate tells the lead is a line, other notes are not', () => {
    const items = buildView([
      note('[Teammate "api" says: see [1]\nand ]]'),
      note('[Teammate "api" answered: done]'),
      note('[Teammate "api" did not finish: its adapter stopped]'),
      note('[Teammate "api" told "Frontend": he "x" says: no]'),
      note('[Subagent "helper" replied: ok]'),
      note('[The user told subagent "api": skip]'),
    ]);
    expect(lines(items)).toEqual(['from api', 'from api', 'failed api']);
    expect(items[0]).toMatchObject({ members: [{ name: 'api', text: 'see [1]\nand ]' }] });
  });

  it('a note added to another call’s result is a line right after its row', () => {
    const items = buildView([use('a', hmux('team_tasks')), res('a', 'list'), note('[Teammate "api" says: hi]'), use('b', 'Bash')], undefined, team);
    expect(items.map((i) => i.type)).toEqual(['group', 'mate', 'group']);
  });

  it('a teammate known only from this conversation still gives lines, with the job it was started with', () => {
    const items = buildView([spawn('a', 'gone', 'security'), started('a', 'gone', 'z9'), use('b', hmux('message_agent'), 'z9\nbye'), res('b', 'ok'), note('[Teammate "gone" answered: ok]')]);
    expect(lines(items)).toEqual(['joined gone', 'to gone', 'from gone']);
    expect(items[1]).toMatchObject({ members: [{ id: 'z9', job: 'security' }] });
    expect(items[2]).toMatchObject({ members: [{ id: 'z9', job: 'security' }] });
  });

  it('waiting, the task list, the roster and closing stay calls', () => {
    const tools = ['wait_agent', 'team_tasks', 'task_add', 'team_roster', 'close_agent'];
    const items = buildView(tools.map((t, i) => use(`${i}`, hmux(t), 'api')), undefined, team);
    expect(groups(items)[0].calls).toHaveLength(tools.length);
  });
});

describe('withAnswers', () => {
  const ASK = 'AskUserQuestion';
  const said = (t: string) => `Your questions have been answered: ${t}. You can now continue with these answers in mind.`;
  const view = (...b: TranscriptBlock[]) => withAnswers(buildView(b));

  it('an answered question stands alone, between the calls around it', () => {
    const items = view(use('1', 'Read'), res('1', 'r'), use('2', ASK, 'Which?'), res('2', said('"Which?"="Speed"')), use('3', 'Read'));
    expect(items.map((i) => (i.type === 'group' ? i.calls.map((c) => c.id) : i))).toEqual([['1'], { type: 'answered', pairs: [{ question: 'Which?', answer: 'Speed' }] }, ['3']]);
    expect(groups(items).map((g) => g.active)).toEqual([false, true]);
  });

  it('several questions in one call, and quotes in the words', () => {
    const items = view(use('1', ASK), res('1', said('"Use "fast" mode?"="Yes, "fast"", "And then?"="Stop. Then wait"')));
    expect(items).toEqual([{ type: 'answered', pairs: [{ question: 'Use "fast" mode?', answer: 'Yes, "fast"' }, { question: 'And then?', answer: 'Stop. Then wait' }] }]);
  });

  it('a skipped question says so', () => {
    expect(view(use('1', ASK, 'Which?'), res('1', 'The user did not answer the questions.'))).toEqual([{ type: 'answered', pairs: [{ question: 'Which?', answer: null }] }]);
  });

  it('an open question is not a tool call; a failed one stays one', () => {
    expect(view(use('1', ASK, 'Which?'))).toEqual([]);
    expect(groups(view(use('1', ASK, 'Which?'), res('1', 'no valid questions', true))).length).toBe(1);
  });
});
