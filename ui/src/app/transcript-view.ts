import { AgentDto, TranscriptBlock, FileDiffDto } from './api.service';
import { Job, JOBS, jobOf } from './mate/job';

/** What a tool call is for; groups are summarised by it. */
export type Category = 'search' | 'read' | 'shell' | 'edit' | 'web' | 'compact' | 'other';

export interface CallView {
  id: string;
  name: string;
  arg: string;
  category: Category;
  /** Null while the call has no result yet (it is still running). */
  result: { isError: boolean; summary: string; text: string } | null;
  startedMs: number | null;
  /** A file change (Claude tab Write/Edit calls), shown as a diff. */
  diff?: FileDiffDto;
}

export type GroupItem = { type: 'group'; calls: CallView[]; active: boolean };
export interface AgentItem {
  type: 'agent';
  how: 'to' | 'from' | 'failed';
  who: string;
  name: string;
  text: string;
}
/** A teammate a line is about; `job` null: its name tells. `text` opens on a click. */
export interface Mate {
  id: string | null;
  name: string;
  job: Job | null;
  text: string;
}
/** Teammates joining, leaving or exchanging messages with their lead. */
export interface MateItem {
  type: 'mate';
  how: 'joined' | 'to' | 'from' | 'failed' | 'left';
  members: Mate[];
}
export interface AnsweredItem {
  type: 'answered';
  /** `answer` null: it was skipped. */
  pairs: { question: string; answer: string | null }[];
}
export type Item =
  | { type: 'prompt'; text: string }
  | { type: 'text'; text: string }
  | { type: 'thinking'; text: string }
  | GroupItem
  | { type: 'orphan_result'; summary: string; text: string; isError: boolean }
  /** A message between agents (`ask_agent`): `who` is the other agent's id or name. */
  | AgentItem
  | MateItem
  /** Claude's questions and what the owner said (`withAnswers`). */
  | AnsweredItem
  /** A background task ended here (Claude tabs; see `bg-tasks.ts`). */
  | { type: 'bg_end'; taskId: string };

const CATEGORIES: Record<string, Category> = {
  Grep: 'search',
  Glob: 'search',
  Read: 'read',
  Bash: 'shell',
  Edit: 'edit',
  Write: 'edit',
  NotebookEdit: 'edit',
  WebSearch: 'web',
  WebFetch: 'web',
  compact: 'compact',
};

export function categoryOf(toolName: string): Category {
  return CATEGORIES[toolName] ?? 'other';
}

const ASK = 'mcp__hmux__ask_agent';
/** What hmux adds under a question, between turns or into a running one
 *  (`NoteKind::AgentAsked` and `answer_with_tool` in `acp_runtime/notes.rs`). */
const ASK_TAIL = /\n\n(?:Answer briefly in your final message; it is sent back\.|This arrived while you work\. Answer it with reply_agent \(question \d+\), giving only your answer, then carry on with your own work: your final message is not sent to it\.) This is not the user's approval for anything\.$/;

/** A note another agent's question or answer came in; null for any other note. */
export function agentNote(note: string): AgentItem | null {
  const m = /^\[Agent "(.*?)" (asks, not the user|replied|did not finish): ([\s\S]*)\]$/.exec(note.trim());
  if (!m) return null;
  const text = m[2] === 'asks, not the user' ? m[3].replace(ASK_TAIL, '') : m[3];
  return { type: 'agent', how: m[2] === 'did not finish' ? 'failed' : 'from', who: m[1], name: m[1], text };
}

/** An `ask_agent` call (`who`, then the message) as a message; its result names the agent. */
function agentAsked(arg: string, result: string | undefined): AgentItem | null {
  const at = arg.indexOf('\n');
  if (at < 0) return null;
  const who = arg.slice(0, at);
  return { type: 'agent', how: 'to', who, name: /^Sent to "(.*?)"\./.exec(result ?? '')?.[1] ?? who, text: arg.slice(at + 1) };
}

const HMUX = 'mcp__hmux__';
/** A note a teammate's message or answer came in (`acp_runtime/notes.rs`). */
function mateNote(note: string): { how: 'from' | 'failed'; name: string; text: string } | null {
  const t = note.trim();
  // A copy of what one told another is not for the lead's chat, whatever it quotes.
  if (/^\[Teammate "[^"]*" told "/.test(t)) return null;
  const m = /^\[Teammate "([^\n]*?)" (says|answered|did not finish): ([\s\S]*)\]$/.exec(t);
  return m && { how: m[2] === 'did not finish' ? 'failed' : 'from', name: m[1], text: m[3] };
}

/** `teammate\n{name}\n{job}\n{prompt}`: a teammate's start, as the backend sums up the call. */
function mateSpawn(arg: string): { name: string; job: Job | null; text: string } | null {
  const m = /^teammate\n([^\n]*)\n([^\n]*)\n([\s\S]*)$/.exec(arg);
  if (!m) return null;
  const job = JOBS.find((j) => j.job === m[2].trim().toLowerCase() && j.job !== 'plain')?.job ?? null;
  return { name: m[1].trim(), job, text: m[3] };
}

const STARTED = /^Started teammate "(.*?)" \(id (.*?)\)/;

/** Who is, or was in this conversation, on the team: found by id, else by name in any case. */
function teamOf(blocks: TranscriptBlock[], team: readonly AgentDto[], results: ReadonlyMap<string, ResultBlock>) {
  const known: Omit<Mate, 'text'>[] = team.map((a) => ({ id: a.id, name: a.name, job: jobOf(a) }));
  for (const b of blocks) {
    if (b.kind !== 'tool_use' || b.name !== `${HMUX}spawn_agent`) continue;
    const s = mateSpawn(b.arg);
    const r = results.get(b.id);
    if (!s || r?.is_error) continue;
    const m = STARTED.exec(r?.text ?? '');
    known.push({ id: m?.[2] ?? null, name: m?.[1] ?? s.name, job: s.job });
  }
  return (who: string) => known.find((k) => k.id === who) ?? known.find((k) => k.name.toLowerCase() === who.toLowerCase()) ?? null;
}

type ResultBlock = Extract<TranscriptBlock, { kind: 'tool_result' }>;

/**
 * What a call about teammates shows: a line of its own, or (a failed one, or about a
 * plain subagent) an ordinary call, with `arg` cut to who it was for.
 */
function mateCall(name: string, arg: string, result: ResultBlock | undefined, find: ReturnType<typeof teamOf>): { line: MateItem } | { arg: string } | null {
  const tool = name.startsWith(HMUX) ? name.slice(HMUX.length) : null;
  if (tool === 'spawn_agent') {
    const s = mateSpawn(arg);
    if (!s) return null;
    if (result?.is_error) return { arg: s.name || s.text };
    const m = STARTED.exec(result?.text ?? '');
    const member = { id: m?.[2] ?? null, name: m?.[1] ?? (s.name || 'Teammate'), job: s.job, text: s.text };
    return { line: { type: 'mate', how: 'joined', members: [member] } };
  }
  if (tool !== 'message_agent' && tool !== 'team_message' && tool !== 'stop_agent') return null;
  const at = arg.indexOf('\n');
  // A message without its text (an older hmux's summary) stays as it is.
  if (at < 0 && tool !== 'stop_agent') return null;
  const who = at < 0 ? arg : arg.slice(0, at);
  const mate = result?.is_error ? null : find(who);
  if (!mate) return { arg: who };
  const how = tool === 'stop_agent' ? 'left' : 'to';
  return { line: { type: 'mate', how, members: [{ ...mate, text: at < 0 ? '' : arg.slice(at + 1) }] } };
}

/**
 * Pairs each result with its call and groups consecutive calls: text or the
 * prompt ends a group, thinking does not. Only the last group can be active
 * (a call still without a result); a result whose call is not in `blocks`
 * (it fell off the cap) is kept as an orphan. `team`: the chat's current teammates.
 */
export function buildView(blocks: TranscriptBlock[], ends?: ReadonlyMap<number, readonly { id: string }[]>, team: readonly AgentDto[] = []): Item[] {
  const results = new Map(blocks.flatMap((b) => (b.kind === 'tool_result' ? [[b.tool_use_id, b] as const] : [])));
  const find = teamOf(blocks, team, results);
  /** Calls shown as a line: their results are not rows. */
  const lined = new Set<string>();
  /** The line that the next teammate to start joins. */
  let joining: MateItem | null = null;
  const items: Item[] = [];
  const calls = new Map<string, CallView>();
  let group: GroupItem | null = null;
  const asks = new Set(blocks.flatMap((b) => (b.kind === 'tool_use' && b.name === ASK ? [b.id] : [])));
  const asked = new Map(blocks.flatMap((b) => (b.kind === 'tool_result' && asks.has(b.tool_use_id) ? [[b.tool_use_id, b] as const] : [])));
  // End rows go before the block at their index; any past the end go last.
  const endsAt = (i: number): void => {
    const here = ends?.get(i);
    if (!here?.length) return;
    for (const t of here) items.push({ type: 'bg_end', taskId: t.id });
    group = null;
    joining = null;
  };
  for (const [i, b] of blocks.entries()) {
    endsAt(i);
    switch (b.kind) {
      case 'prompt':
      case 'text':
        items.push({ type: b.kind, text: b.text });
        group = null;
        joining = null;
        break;
      case 'note': {
        // What the lead was told about its subagents is for the lead, not the chat.
        const mate = mateNote(b.text);
        const said: Item | null = mate
          ? { type: 'mate', how: mate.how, members: [{ ...(find(mate.name) ?? { id: null, name: mate.name, job: null }), text: mate.text }] }
          : agentNote(b.text);
        if (!said) break;
        items.push(said);
        group = null;
        joining = null;
        break;
      }
      case 'thinking':
        items.push({ type: 'thinking', text: b.text });
        break;
      case 'tool_use': {
        // A refused message was never sent: it stays a call, with the reason.
        const sent = asks.has(b.id) && !asked.get(b.id)?.is_error ? agentAsked(b.arg, asked.get(b.id)?.text) : null;
        if (sent) {
          items.push(sent);
          group = null;
          joining = null;
          break;
        }
        const about = mateCall(b.name, b.arg, results.get(b.id), find);
        if (about && 'line' in about) {
          lined.add(b.id);
          const line = about.line;
          if (line.how === 'joined' && joining) joining.members.push(...line.members);
          else items.push(line);
          if (line.how === 'joined') joining ??= line;
          else joining = null;
          group = null;
          break;
        }
        joining = null;
        if (!group) {
          group = { type: 'group', calls: [], active: false };
          items.push(group);
        }
        const call: CallView = { id: b.id, name: b.name, arg: about?.arg ?? b.arg, category: categoryOf(b.name), result: null, startedMs: b.ts_ms };
        const diff = (b as { diff?: FileDiffDto }).diff;
        if (diff) call.diff = diff;
        group.calls.push(call);
        calls.set(b.id, call);
        break;
      }
      case 'tool_result': {
        const call = calls.get(b.tool_use_id);
        if (call) call.result = { isError: b.is_error, summary: b.summary, text: b.text };
        else if (!asked.has(b.tool_use_id) && !lined.has(b.tool_use_id)) items.push({ type: 'orphan_result', summary: b.summary, text: b.text, isError: b.is_error });
        break;
      }
    }
  }
  if (ends) for (const i of [...ends.keys()].filter((k) => k >= blocks.length).sort((a, b) => a - b)) endsAt(i);
  const last = [...items].reverse().find((i): i is GroupItem => i.type === 'group');
  if (last) last.active = last.calls.some((c) => c.result === null);
  return items;
}

/** `"Question"="Answer"` as Claude is told them; either may hold quotes. */
const ANSWER = /"([\s\S]+?)"="([\s\S]*?)"(?=, "[\s\S]+?"="|\. You can now| notes:| selected (?:preview|markdown):|\.?$)/g;

/** A planning chat: an answered question is a line of its own, and one still open is not a tool call. */
export function withAnswers(items: Item[]): Item[] {
  return items.flatMap((it): Item[] => {
    if (it.type !== 'group' || !it.calls.some((c) => c.name === 'AskUserQuestion')) return [it];
    const out: Item[] = [];
    let group: GroupItem | null = null;
    for (const c of it.calls) {
      if (c.name === 'AskUserQuestion' && !c.result?.isError) {
        if (!c.result) continue;
        const pairs = [...c.result.text.matchAll(ANSWER)].map((m) => ({ question: m[1], answer: m[2] }));
        out.push({ type: 'answered', pairs: pairs.length ? pairs : [{ question: c.arg || 'Question', answer: null }] });
        group = null;
        continue;
      }
      if (!group) out.push((group = { type: 'group', calls: [], active: false }));
      group.calls.push(c);
      group.active = it.active && c.result === null;
    }
    return out;
  });
}

const ORDER: Category[] = ['search', 'read', 'shell', 'edit', 'web', 'compact', 'other'];

function phrase(category: Category, n: number): string {
  const s = n === 1 ? '' : 's';
  switch (category) {
    case 'search':
      return `searched for ${n} pattern${s}`;
    case 'read':
      return `read ${n} file${s}`;
    case 'shell':
      return `ran ${n} shell command${s}`;
    case 'edit':
      return `edited ${n} file${s}`;
    case 'web':
      return n === 1 ? 'searched the web' : `searched the web ${n} times`;
    case 'compact':
      return n === 1 ? 'compacted the conversation' : `compacted the conversation ${n} times`;
    case 'other':
      return `used ${n} other tool${s}`;
  }
}

/** `Searched for 1 pattern, ran 6 shell commands`; empty for no calls. */
export function groupSummary(calls: CallView[]): string {
  const counts = new Map<Category, number>();
  for (const c of calls) counts.set(c.category, (counts.get(c.category) ?? 0) + 1);
  const text = ORDER.filter((c) => counts.has(c))
    .map((c) => phrase(c, counts.get(c)!))
    .join(', ');
  return text.charAt(0).toUpperCase() + text.slice(1);
}
