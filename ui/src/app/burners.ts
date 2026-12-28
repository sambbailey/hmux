import type { AgentDto, Heat } from './api.service';
import { atWork } from './subagent-chips';
import type { SubName } from './subagent-names.service';

/** `limited`: waiting for the usage limit, neither active nor quiet. */
export type BurnerState = Heat | 'needs_you' | 'limited';
/** One working subagent, as the small dot under its lead's name. */
export interface Burner {
  id: string;
  name: string;
  state: BurnerState;
}
/** Most leads have one or two: up to this many get a dot each. */
export const DOTS_MAX = 3;

/** Working and needs-you subagents of a lead, in the order they started. `names` are a Claude tab's. */
export function burnersOf(lead: AgentDto, names: SubName[], heat: (agentId: string, sub?: string) => Heat | null, limited: (agentId: string) => boolean = () => false): Burner[] {
  if (lead.kind === 'acp') {
    return names
      .filter((s) => s.state === 'working' || s.state === 'needs_you')
      .map((s) => ({ id: s.id, name: s.name, state: s.state === 'needs_you' ? 'needs_you' : limited(s.id) ? 'limited' : (heat(s.id) ?? 'active') }));
  }
  // The runtime may name the one that asked a little longer than it waits; the lead's status knows better.
  const asking = lead.status === 'needs_you';
  return (lead.subagents ?? [])
    .filter(atWork)
    .sort((a, b) => a.startedMs - b.startedMs)
    .map((s) => ({ id: s.id, name: s.label || s.agentType, state: asking && s.needsYou ? 'needs_you' : (heat(lead.id, s.id) ?? 'active') }));
}

/** What one dot for several says: the state that most needs a look. */
const URGENCY: BurnerState[] = ['needs_you', 'quiet', 'active', 'slow', 'limited'];

/** A dot each, or for more than fit one dot in their most urgent state and how many they are (0: every one is shown). */
export function fold(all: Burner[]): { shown: Burner[]; count: number } {
  if (all.length <= DOTS_MAX) return { shown: all, count: 0 };
  const lead = URGENCY.map((state) => all.find((b) => b.state === state)).find((b) => !!b)!;
  return { shown: [lead], count: all.length };
}
