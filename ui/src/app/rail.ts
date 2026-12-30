import { commandState, shownStatus } from './status';
import { AgentDto } from './api.service';

export type RailState = 'needs_you' | 'done' | 'working' | 'quiet';

/** A finished tab nobody opened counts as "just finished" for this long; after that it is quiet, not Active. */
export const DONE_FRESH_MS = 60 * 60_000;

/** A working agent, or a command tab whose command hasn't ended (its status stays idle). */
export function isRunning(a: AgentDto): boolean {
  return shownStatus(a) === 'running' || commandState(a) === 'running';
}

/** Whether an agent has recent activity: needs you, running, or finished within DONE_FRESH_MS (unknown time counts as fresh). */
export function isBusy(a: AgentDto, now: number): boolean {
  if (a.status === 'needs_you' || isRunning(a)) return true;
  return a.status === 'done' && (a.statusChangedMs == null || now - a.statusChangedMs < DONE_FRESH_MS);
}

/** Tile state for a workspace: needs_you > done > working > quiet. */
export function railState(agents: AgentDto[]): { state: RailState; needsCount: number } {
  const needsCount = agents.filter((a) => a.status === 'needs_you').length;
  if (needsCount > 0) return { state: 'needs_you', needsCount };
  if (agents.some((a) => shownStatus(a) === 'done')) return { state: 'done', needsCount };
  if (agents.some(isRunning)) return { state: 'working', needsCount };
  return { state: 'quiet', needsCount };
}

/** "Remux" -> "Re", "bailey wedding" -> "BW", blank -> "?". */
export function initials(name: string): string {
  const words = name.trim().split(/\s+/).filter(Boolean);
  if (words.length === 0) return '?';
  if (words.length === 1) {
    const [first, second] = Array.from(words[0]);
    return first.toUpperCase() + (second ?? '').toLowerCase();
  }
  return (Array.from(words[0])[0] + Array.from(words[1])[0]).toUpperCase();
}

/** Muted hues, each readable (>= 4.5:1) as text on #1b1c1f (Dark). Light/Nord render them through --ident-strength (mixed toward --text). */
export const TILE_COLOURS = [
  '#7aa2f7',
  '#9ece6a',
  '#e0af68',
  '#bb9af7',
  '#7dcfff',
  '#f7768e',
  '#73daca',
  '#c0a36e',
] as const;

/** Stable colour for a workspace id (FNV-1a hash). */
export function tileColour(id: string): string {
  let h = 0x811c9dc5;
  for (let i = 0; i < id.length; i++) {
    h ^= id.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return TILE_COLOURS[h % TILE_COLOURS.length];
}
