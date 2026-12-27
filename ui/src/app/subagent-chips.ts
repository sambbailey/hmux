import type { AgentDto, SubagentDto } from './api.service';

/** At most this many chips are drawn; the rest go behind "+N". */
export const MAX_CHIPS = 5;

export interface ChipState {
  chips: SubagentDto[];
  overflow: SubagentDto[];
  /** Subagents still running (the lead tab's ◯ N badge). */
  running: number;
}

/** Running, or only silent for a while: it may still be at work. */
export function atWork(s: SubagentDto): boolean {
  return s.running || s.silent === true;
}

/** The runtime sends them sorted (running first); this only caps and counts. */
export function chipState(agent: AgentDto): ChipState {
  const all = agent.subagents ?? [];
  return {
    chips: all.slice(0, MAX_CHIPS),
    overflow: all.slice(MAX_CHIPS),
    running: all.filter(atWork).length,
  };
}

/** Tooltip: label · type · state · current tool (running) or last message (finished). */
export function subagentTitle(s: SubagentDto): string {
  const detail = atWork(s) ? s.lastTool : s.lastMessage?.split('\n')[0]?.slice(0, 80);
  return [s.label, s.agentType, s.running ? 'running' : s.silent ? 'quiet' : 'finished', detail].filter((p): p is string => !!p).join(' · ');
}
