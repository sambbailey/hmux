import type { AgentDto, AgentKind } from './api.service';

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

/** When the usage limit an agent waits for lifts (ms), or null when it isn't waiting. */
export function limitWaitMs(a: Pick<AgentDto, 'status' | 'limitedUntil'>): number | null {
  return a.status === 'running' && a.limitedUntil != null ? a.limitedUntil * 1000 : null;
}

/** An agent's status in words; a running one that waits for the usage limit says so. */
export function agentStatusLabel(a: Pick<AgentDto, 'status' | 'limitedUntil'>): string {
  return limitWaitMs(a) === null ? statusLabel(a.status) : 'Waiting for limit';
}
