import type { AgentDto, WorkspaceDto } from './api.service';
import { effectiveKind } from './status';

export interface Nudge {
  agent: AgentDto;
  workspace: WorkspaceDto;
  /** True when the agent lives in a project other than the one on screen. */
  otherProject: boolean;
  /** Further needs-you agents besides `agent`. */
  more: number;
}

/**
 * The agents (any project) that need you, other than the one on screen:
 * the current project's first, then the rest in project order.
 */
export function needsYouNudge(
  workspaces: WorkspaceDto[],
  currentWsId: string | null,
  selectedAgentId: string | null,
): Nudge | null {
  const ordered = [
    ...workspaces.filter((w) => w.id === currentWsId),
    ...workspaces.filter((w) => w.id !== currentWsId),
  ];
  const hits = ordered.flatMap((w) =>
    w.agents
      .filter((a) => a.status === 'needs_you' && effectiveKind(a) === 'claude' && a.id !== selectedAgentId)
      .map((a) => ({ a, w })),
  );
  if (hits.length === 0) return null;
  const { a, w } = hits[0];
  return { agent: a, workspace: w, otherProject: w.id !== currentWsId, more: hits.length - 1 };
}
