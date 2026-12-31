import { Injectable, computed, signal } from '@angular/core';
import { topLevel } from './acp-subagents';
import { AgentDto, RunEnd, SimTabDto, WorkspaceDto } from './api.service';

/**
 * The projects and their tabs as the window knows them, and what is selected.
 * The backend owns the truth: this is the last state fetched, patched by the
 * events that arrived since.
 */
@Injectable({ providedIn: 'root' })
export class WorkspaceStore {
  readonly workspaces = signal<WorkspaceDto[]>([]);
  readonly selectedWorkspaceId = signal<string | null>(null);
  /** Selected agent of the selected workspace. */
  readonly selectedId = signal<string | null>(null);
  /** The workspace on screen: the selected one, else the first (never a stale id). */
  readonly workspace = computed(() => {
    const list = this.workspaces();
    const id = this.selectedWorkspaceId();
    return list.find((w) => w.id === id) ?? list[0] ?? null;
  });
  /** Any agent by id, hidden planners included; null when unknown. */
  agentById(id: string | null): AgentDto | null {
    if (!id) return null;
    for (const w of this.workspaces()) {
      const a = w.agents.find((x) => x.id === id);
      if (a) return a;
    }
    return null;
  }
  readonly selectedAgent = computed(() => {
    const id = this.selectedId();
    return this.workspace()?.agents.find((a) => a.id === id) ?? null;
  });
  /** The selected tab when it is a simulator's. */
  readonly selectedSim = computed<SimTabDto | null>(() => {
    const id = this.selectedId();
    const s = this.workspace()?.sims?.find((x) => x.id === id);
    return s ? { ...s, kind: 'simulator' } : null;
  });
  /** Last-selected agent per workspace (seeded from the backend's lastAgentId). */
  private lastAgent: Record<string, string> = {};
  /** Orders state fetches: only the newest one is applied. */
  private seq = 0;
  /** Latest agent-status per agent, tagged with the fetch seq current when it arrived. */
  private readonly liveStatus = new Map<string, { status: string; statusChangedMs?: number; claudeActive?: boolean; runEnd?: RunEnd; serverExit?: number; seq: number }>();

  /** Select an agent and remember it as its workspace's last agent. */
  select(id: string | null): void {
    this.selectedId.set(id);
    const ws = id ? this.workspaceOf(id) : null;
    // A ticket's planning chat is never a tab to come back to.
    if (ws && id && !ws.agents.some((a) => a.id === id && a.planOf)) this.lastAgent[ws.id] = id;
  }

  /** The agent to show for a workspace: its last agent if still there (a reviewer
   *  counts), else the first tab of its own, never a subagent or reviewer.
   *  `sims`: its simulator tabs that can be shown. */
  agentFor(wsId: string | null, sims: SimTabDto[] = []): string | null {
    const ws = this.workspaces().find((w) => w.id === wsId);
    if (!ws) return null;
    const last = this.lastAgent[ws.id];
    const kept = ws.agents.find((a) => a.id === last && !a.planOf) ?? sims.find((s) => s.id === last);
    return (kept ?? topLevel(ws.agents)[0] ?? sims[0])?.id ?? null;
  }

  /** The workspace of an agent or a simulator tab. */
  workspaceOf(tabId: string): WorkspaceDto | null {
    return this.workspaces().find((w) => w.agents.some((a) => a.id === tabId) || w.sims?.some((s) => s.id === tabId)) ?? null;
  }

  patchAgent(agentId: string, patch: Partial<AgentDto>): void {
    this.workspaces.update((l) =>
      l.map((w) => ({
        ...w,
        agents: w.agents.map((a) => (a.id === agentId ? { ...a, ...patch } : a)),
      })),
    );
  }

  /** A workspace's last agent as the backend saved it, unless one is already known here. */
  seedLastAgent(ws: WorkspaceDto): void {
    if (ws.lastAgentId && !this.lastAgent[ws.id]) this.lastAgent[ws.id] = ws.lastAgentId;
  }

  /** After a fetch: keep each last agent that still exists, else take the backend's. */
  syncLastAgents(list: WorkspaceDto[]): void {
    for (const w of list) {
      const mine = this.lastAgent[w.id];
      if (mine && (w.agents.some((a) => a.id === mine) || w.sims?.some((s) => s.id === mine))) continue;
      if (w.lastAgentId) this.lastAgent[w.id] = w.lastAgentId;
      else delete this.lastAgent[w.id];
    }
  }

  /** Forget a workspace's last agent: all of it, or only if it is `agentId`. */
  forgetLastAgent(wsId: string, agentId?: string): void {
    if (agentId === undefined || this.lastAgent[wsId] === agentId) delete this.lastAgent[wsId];
  }

  /** Start a state fetch; its number says whether it is still the newest when it returns. */
  beginFetch(): number {
    return ++this.seq;
  }

  isNewestFetch(seq: number): boolean {
    return seq === this.seq;
  }

  /** An agent-status event: patch the agent, and keep it for a fetch already in flight. */
  setStatus(agentId: string, status: string, claudeActive?: boolean, runEnd?: RunEnd, serverExit?: number): void {
    const prev = this.workspaceOf(agentId)?.agents.find((a) => a.id === agentId);
    const statusChangedMs = prev ? (prev.status === status ? prev.statusChangedMs : Date.now()) : undefined;
    this.liveStatus.set(agentId, { status, statusChangedMs, claudeActive, runEnd, serverExit, seq: this.seq });
    this.patchAgent(agentId, {
      status, statusChangedMs, runEnd,
      ...(claudeActive === undefined ? {} : { claudeActive }),
      ...(prev?.server ? { server: { id: prev.server.id, exit: serverExit } } : {}),
    });
  }

  /**
   * Apply to a fetched list the agent-status events that arrived while fetch
   * `seq` was in flight: they are newer than its snapshot (events and invoke
   * replies use separate channels). Clears them.
   */
  withLiveStatus(list: WorkspaceDto[], seq: number): WorkspaceDto[] {
    const out = list.map((w) => ({
      ...w,
      agents: w.agents.map((a) => {
        const s = this.liveStatus.get(a.id);
        if (!s || s.seq < seq) return a;
        return {
          ...a,
          status: s.status,
          // An event that beat the first load has no clock yet: keep the saved one while the status holds.
          statusChangedMs: s.statusChangedMs ?? (a.status === s.status ? a.statusChangedMs : Date.now()),
          claudeActive: s.claudeActive ?? a.claudeActive,
          runEnd: s.runEnd,
          ...(a.server ? { server: { id: a.server.id, exit: s.serverExit } } : {}),
        };
      }),
    }));
    this.liveStatus.clear();
    return out;
  }
}
