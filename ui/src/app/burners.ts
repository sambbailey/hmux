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
/** Dots that fit one line of the sidebar, and three lines of five on its rail. */
export const ROW_MAX = 18;
export const RAIL_MAX = 15;
/** Places the "+N" takes. */
const MORE_SLOTS = 2;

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

const mustShow = (b: Burner) => b.state === 'quiet' || b.state === 'needs_you';

/** What fits; quiet and needs-you are always in `shown`, order kept. */
export function fold(all: Burner[], max: number): { shown: Burner[]; more: number } {
  if (all.length <= max) return { shown: all, more: 0 };
  let room = max - MORE_SLOTS - all.filter(mustShow).length;
  const shown = all.filter((b) => mustShow(b) || room-- > 0);
  return { shown, more: all.length - shown.length };
}
