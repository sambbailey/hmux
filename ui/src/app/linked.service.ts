import { computed, inject, Injectable, Injector, signal } from '@angular/core';
import type { AgentDto, WorkspaceDto } from './api.service';
import { linkedName, listed, Saved, twinsOf, withOffline } from './linked';
import { RemotesService } from './remotes.service';
import { WorkspaceStore } from './workspace-store';

const KEY = 'hmux.linked.offline';

/** The linked workspaces as the window shows them (see `linked.ts`). */
@Injectable({ providedIn: 'root' })
export class LinkedService {
  private readonly store = inject(WorkspaceStore);
  private readonly injector = inject(Injector);
  /** Asked for when first needed: naming a machine needs no live remotes. */
  private get remotes(): RemotesService {
    return this.injector.get(RemotesService);
  }

  /** Twins by their home's id. */
  readonly twins = computed(() => twinsOf(this.store.workspaces()));
  readonly listed = computed(() => listed(this.store.workspaces()));
  private readonly homes = computed(() => new Map([...this.twins()].map(([home, t]) => [t.id, home])));
  /** The listed workspace that holds the one on screen. */
  readonly home = computed<WorkspaceDto | null>(() => {
    const w = this.store.workspace();
    const id = w && this.homes().get(w.id);
    return (id && this.store.workspaces().find((x) => x.id === id)) || w;
  });
  /** The home's twin, when the workspace on screen is one of a pair. */
  readonly twin = computed(() => this.twins().get(this.home()?.id ?? '') ?? null);

  /** The side each pair last showed. */
  private readonly lastSide = new Map<string, string>();
  private saved: Saved = read();
  /** Twins on the list from memory: no fetch has them, so nothing can be asked of them yet. */
  private readonly kept = signal<readonly string[]>([]);

  homeOf(id: string): string {
    return this.homes().get(id) ?? id;
  }

  isTwin(id: string): boolean {
    return this.homes().has(id);
  }

  /** The remote's name for a twin; null for anything else. */
  machineOf(id: string): string | null {
    const home = this.homes().get(id);
    return (home && this.store.workspaces().find((w) => w.id === home)?.link?.remoteName) || null;
  }

  /** A twin whose remote can't be reached just now. */
  offline(id: string): boolean {
    const home = this.homes().get(id);
    const twin = home ? this.twins().get(home) : undefined;
    return !!twin && (this.kept().includes(twin.id) || this.remotes.status()[twin.connectionId!]?.state !== 'connected');
  }

  /** An agent's or simulator's tab of an unreachable twin. */
  offlineTab(tabId: string): boolean {
    const ws = this.store.workspaceOf(tabId);
    return !!ws && this.offline(ws.id);
  }

  /** The tabs a chat of workspace `id` can `@`: its own, and on the Mac's side its twin's while that can be reached. */
  mentionable(id: string): AgentDto[] {
    const twin = this.twins().get(id);
    return twin && !this.offline(twin.id) ? this.known(id) : this.agentsOf(id);
  }

  /** Every tab a chat of workspace `id` may name: its own, and the other machine's with the machine after the name. */
  known(id: string): AgentDto[] {
    const own = this.agentsOf(id);
    const other = this.twins().get(id)?.id ?? this.homes().get(id);
    if (!other) return own;
    const machine = this.machineOf(other) ?? 'Mac';
    return [...own, ...this.agentsOf(other).map((a) => ({ ...a, name: linkedName(a.name, machine) }))];
  }

  /** Of the agents `ids`, those on workspace `id`'s twin, by their own names. */
  onTwin(id: string, ids: readonly string[]): { id: string; name: string }[] {
    const twin = this.twins().get(id);
    return (twin?.agents ?? []).filter((a) => ids.includes(a.id)).map((a) => ({ id: a.id, name: a.name }));
  }

  private agentsOf(id: string): AgentDto[] {
    return this.store.workspaces().find((w) => w.id === id)?.agents ?? [];
  }

  /** `id` was put on screen. */
  shown(id: string): void {
    this.lastSide.set(this.homeOf(id), id);
  }

  /** What picking a listed workspace shows: the side it last did. */
  sideOf(id: string): string {
    const side = this.lastSide.get(id);
    return side && (side === id || this.twins().get(id)?.id === side) ? side : id;
  }

  /** A fetched list, with the twins of unreachable remotes kept. */
  apply(fetched: WorkspaceDto[]): WorkspaceDto[] {
    const { list, saved, kept } = withOffline(fetched, this.saved, (r) => this.remotes.status()[r]?.state === 'connected');
    this.saved = saved;
    this.kept.set(kept);
    try {
      if (Object.keys(saved).length) localStorage.setItem(KEY, JSON.stringify(saved));
      else localStorage.removeItem(KEY);
    } catch {
      /* storage off: kept until hmux quits */
    }
    return list;
  }
}

function read(): Saved {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(KEY) ?? 'null');
    return v && typeof v === 'object' ? (v as Saved) : {};
  } catch {
    return {};
  }
}
