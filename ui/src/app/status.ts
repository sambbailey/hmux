import type { AgentDto, AgentKind, ChecksDto } from './api.service';
import { formatElapsed } from './elapsed';

/**
 * How an agent is presented: a Terminal running Claude Code looks and
 * behaves like a Claude tab (icon, dot, status, timer, nudges) until Claude
 * exits. Menus that act on the agent (Restart) use the real `kind`.
 */
export function effectiveKind(a: Pick<AgentDto, 'kind' | 'claudeActive'>): AgentKind {
  if (a.kind === 'acp') return 'acp';
  return a.kind === 'shell' && !a.claudeActive ? 'shell' : 'claude';
}

/** A Claude tab of either sort (Claude Code, or hmux's own Claude): status dot, timer, nudges. */
export function claudeLike(a: Pick<AgentDto, 'kind' | 'claudeActive'>): boolean {
  return effectiveKind(a) !== 'shell';
}

const LABELS: Record<string, string> = {
  running: 'Running',
  needs_you: 'Needs you',
  done: 'Done',
  idle: 'Idle',
  stopped: 'Stopped',
};

/** Friendly label for an agent status; unknown values pass through. */
export function statusLabel(status: string): string {
  return LABELS[status] ?? status;
}

/** The checks a tab shows in place of running, done or idle. Needs you and Stopped win. */
export function checksOf(a: Pick<AgentDto, 'status' | 'checks'>): ChecksDto | null {
  return a.status === 'needs_you' || a.status === 'stopped' ? null : (a.checks ?? null);
}

/** The status a tab is sorted and drawn by: at its checks it is at work, not done or idle. */
export function shownStatus(a: Pick<AgentDto, 'status' | 'checks'>): string {
  return checksOf(a) ? 'running' : a.status;
}

export function checksLabel(c: ChecksDto): string {
  if (c.state === 'running') return 'Running checks';
  if (c.state === 'disk') return 'Checks waiting for disk space';
  return c.holder ? `Waiting to run checks · after ${c.holder}` : 'Waiting to run checks';
}

/** The short form for a tab: `queued 2:10`, `disk 2:10` or `checks 3:05`. */
export function checksTab(c: ChecksDto, now: number): string {
  const word = c.state === 'waiting' ? 'queued' : c.state === 'disk' ? 'disk' : 'checks';
  return `${word} ${formatElapsed(now - c.sinceMs)}`;
}

/** When the usage limit an agent waits for lifts (ms), or null when it isn't waiting. */
export function limitWaitMs(a: Pick<AgentDto, 'status' | 'limitedUntil'>): number | null {
  return a.status === 'running' && a.limitedUntil != null ? a.limitedUntil * 1000 : null;
}

export type CommandState = 'running' | 'done' | 'failed' | 'stopped';

/**
 * How a command tab's command stands, or null for any other tab (also while
 * Claude Code runs in it). Ended by Ctrl-C (130) or a plain kill (143) is
 * stopped, as from hmux's own Stop.
 */
export function commandState(a: Pick<AgentDto, 'kind' | 'claudeActive' | 'runName' | 'runEnd' | 'status'>): CommandState | null {
  if (!a.runName || claudeLike(a)) return null;
  if (a.status !== 'stopped') return 'running';
  if (!a.runEnd || a.runEnd.code === 130 || a.runEnd.code === 143) return 'stopped';
  return a.runEnd.code === 0 ? 'done' : 'failed';
}

/** A tab's status in words: agents their status, command tabs how the command stands, shells "Terminal" (or Stopped). */
export function tabStatusLabel(a: AgentDto): string {
  const c = commandState(a);
  if (c) return c[0].toUpperCase() + c.slice(1);
  return claudeLike(a) || a.status === 'stopped' ? agentStatusLabel(a) : 'Terminal';
}

/** An agent's status in words; a running one that waits for the usage limit says so. */
export function agentStatusLabel(a: Pick<AgentDto, 'status' | 'limitedUntil' | 'checks'>): string {
  const c = checksOf(a);
  if (c) return checksLabel(c);
  return limitWaitMs(a) === null ? statusLabel(a.status) : 'Waiting for limit';
}
