/**
 * Linked workspaces, stage 2: a Mac workspace (`home`) and its twin on a remote
 * stay two workspaces in the stores, and are shown as one. These are the rules
 * for pairing them, and for keeping the twin while its remote is away.
 */
import type { WorkspaceDto } from './api.service';

type Ws = Pick<WorkspaceDto, 'id' | 'connectionId' | 'link'>;

/** Twins by their home's id. */
export function twinsOf<T extends Ws>(list: T[]): Map<string, T> {
  const out = new Map<string, T>();
  for (const home of list) {
    const link = home.connectionId ? undefined : home.link;
    if (!link) continue;
    const twin = list.find((w) => w.connectionId === link.remoteId && w.id === link.remoteWorkspaceId);
    if (twin) out.set(home.id, twin);
  }
  return out;
}

/** The workspaces that are listed: all but the twins. */
export function listed<T extends Ws>(list: T[]): T[] {
  const twins = new Set(twinsOf(list).values());
  return twins.size ? list.filter((w) => !twins.has(w)) : list;
}

/** The listed workspace that shows `id`: a twin's home, else itself. */
export function homeOf(list: Ws[], id: string): string {
  for (const [home, twin] of twinsOf(list)) if (twin.id === id) return home;
  return id;
}

/** A tab of the pair's other machine, as this one's chat names it. The runtime builds the same name (`named` in `linked_asks.rs`). */
export const linkedName = (agent: string, machine: string) => `${agent} · ${machine}`;

/** Last seen twins, by their home's id. */
export type Saved = Record<string, WorkspaceDto>;

/** Nothing it was doing is known to go on. */
function asleep(w: WorkspaceDto): WorkspaceDto {
  return { ...w, agents: w.agents.map((a) => ({ ...a, status: 'idle', statusChangedMs: undefined, claudeActive: false, runEnd: undefined, teammates: undefined })), sims: [] };
}

/**
 * A fetched list drops an unreachable remote's workspaces. A twin whose remote
 * is away stays, as last seen (empty when it never was).
 */
export function withOffline(fetched: WorkspaceDto[], saved: Saved, up: (remoteId: string) => boolean): { list: WorkspaceDto[]; saved: Saved; kept: string[] } {
  const list = [...fetched];
  const kept: string[] = [];
  const next: Saved = {};
  const twins = twinsOf(fetched);
  for (const home of fetched) {
    const link = home.connectionId ? undefined : home.link;
    if (!link) continue;
    const here = twins.get(home.id);
    if (here) {
      next[home.id] = here;
      continue;
    }
    if (up(link.remoteId)) continue;
    const old = saved[home.id];
    const twin =
      old?.id === link.remoteWorkspaceId && old.connectionId === link.remoteId
        ? old
        : { id: link.remoteWorkspaceId, connectionId: link.remoteId, name: home.name, path: link.remotePath, agents: [], groups: [] };
    next[home.id] = twin;
    list.push(asleep(twin));
    kept.push(twin.id);
  }
  return { list, saved: next, kept };
}
