import { TranscriptBlock, FileDiffDto } from './api.service';

/** What a tool call is for; groups are summarised by it. */
export type Category = 'search' | 'read' | 'shell' | 'edit' | 'web' | 'other';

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
export type Item =
  | { type: 'prompt'; text: string }
  | { type: 'text'; text: string }
  | { type: 'thinking'; text: string }
  | GroupItem
  | { type: 'orphan_result'; summary: string; text: string; isError: boolean }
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
};

export function categoryOf(toolName: string): Category {
  return CATEGORIES[toolName] ?? 'other';
}

/**
 * Pairs each result with its call and groups consecutive calls: text or the
 * prompt ends a group, thinking does not. Only the last group can be active
 * (a call still without a result); a result whose call is not in `blocks`
 * (it fell off the cap) is kept as an orphan.
 */
export function buildView(blocks: TranscriptBlock[], ends?: ReadonlyMap<number, readonly { id: string }[]>): Item[] {
  const items: Item[] = [];
  const calls = new Map<string, CallView>();
  let group: GroupItem | null = null;
  // End rows go before the block at their index; any past the end go last.
  const endsAt = (i: number): void => {
    const here = ends?.get(i);
    if (!here?.length) return;
    for (const t of here) items.push({ type: 'bg_end', taskId: t.id });
    group = null;
  };
  for (const [i, b] of blocks.entries()) {
    endsAt(i);
    switch (b.kind) {
      case 'prompt':
      case 'text':
        items.push({ type: b.kind, text: b.text });
        group = null;
        break;
      case 'note':
        // What the lead was told about its subagents is for the lead, not the chat.
        break;
      case 'thinking':
        items.push({ type: 'thinking', text: b.text });
        break;
      case 'tool_use': {
        if (!group) {
          group = { type: 'group', calls: [], active: false };
          items.push(group);
        }
        const call: CallView = { id: b.id, name: b.name, arg: b.arg, category: categoryOf(b.name), result: null, startedMs: b.ts_ms };
        const diff = (b as { diff?: FileDiffDto }).diff;
        if (diff) call.diff = diff;
        group.calls.push(call);
        calls.set(b.id, call);
        break;
      }
      case 'tool_result': {
        const call = calls.get(b.tool_use_id);
        if (call) call.result = { isError: b.is_error, summary: b.summary, text: b.text };
        else items.push({ type: 'orphan_result', summary: b.summary, text: b.text, isError: b.is_error });
        break;
      }
    }
  }
  if (ends) for (const i of [...ends.keys()].filter((k) => k >= blocks.length).sort((a, b) => a - b)) endsAt(i);
  const last = [...items].reverse().find((i): i is GroupItem => i.type === 'group');
  if (last) last.active = last.calls.some((c) => c.result === null);
  return items;
}

const ORDER: Category[] = ['search', 'read', 'shell', 'edit', 'web', 'other'];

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
