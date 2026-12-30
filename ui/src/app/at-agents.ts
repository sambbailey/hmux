import { shownStatus } from './status';
import { topLevel } from './acp-subagents';
import { AgentDto } from './api.service';

/** Agents shown for a bare `@`. */
const FIRST = 5;
const SCHEME = 'agent:';

/** An agent's name as a file's: one part, and never an image's. */
export function chipName(name: string): string {
  const cleaned = name.replace(/[/\x00-\x1f]/g, '-').replace(/\.(?=(png|jpe?g|gif|webp|heic|bmp|tiff?|svg)$)/i, '-');
  return /^\.*$/.test(cleaned) ? 'agent' : cleaned;
}

/** An agent's ref, in a mention link: `agent:<id>/<name>`. */
export function agentChip(a: Pick<AgentDto, 'id' | 'name'>): string {
  return `${SCHEME}${a.id}/${chipName(a.name)}`;
}

/** The agent of a chip; null for a real file. */
export function chipAgent(file: string): { id: string; name: string } | null {
  if (!file.startsWith(SCHEME)) return null;
  const cut = file.indexOf('/');
  return { id: file.slice(SCHEME.length, cut), name: file.slice(cut + 1) };
}

const rank = (a: AgentDto) => (a.status === 'needs_you' ? 0 : shownStatus(a) === 'running' ? 1 : 2);

/** The tabs and ticket planning chats `@query` offers in the chat of `self`: those that need you first, then running, then the most recent. */
export function agentsFor(agents: AgentDto[], self: string, query: string): AgentDto[] {
  if (query.includes('/') || query.startsWith('~') || query.startsWith('.')) return [];
  const q = query.toLowerCase();
  const found = [...topLevel(agents), ...agents.filter((a) => a.planOf)]
    .filter((a) => a.id !== self && a.acpAgent !== 'local' && a.name.toLowerCase().includes(q))
    .sort((a, b) => rank(a) - rank(b) || (b.statusChangedMs ?? 0) - (a.statusChangedMs ?? 0));
  return q ? found : found.slice(0, FIRST);
}
