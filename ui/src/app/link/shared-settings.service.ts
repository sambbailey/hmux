import { computed, effect, inject, Injectable, Signal, signal, untracked } from '@angular/core';
import { BoardConfigDto, HmuxApi, WorkspaceDto, WorkspaceLinkDto } from '../api.service';
import { LOCAL, RoutingTransport } from '../transport-routing';
import { WorkspaceStore } from '../workspace-store';
import { LinkService } from './link.service';
import { SettingDiff, settingsDiff } from './shared-settings';

type Config = Record<string, unknown>;

interface Linked {
  id: string;
  link: WorkspaceLinkDto;
}

/**
 * Keeps a linked remote's board settings like this Mac's: copied on linking, on
 * each change and at the next connection. Also holds the remote's settings as
 * last read, for the settings page.
 */
@Injectable({ providedIn: 'root' })
export class SharedSettingsService {
  private readonly router = inject(RoutingTransport);
  private readonly api = inject(HmuxApi);
  private readonly links = inject(LinkService);
  private readonly store = inject(WorkspaceStore);

  private readonly lefts = signal<Record<string, string[]>>({});
  private readonly remotes = signal<Record<string, Config>>({});
  private readonly leftViews = new Map<string, Signal<string[]>>();
  private readonly remoteViews = new Map<string, Signal<Config | null>>();
  private readonly running = new Map<string, Promise<void>>();
  private readonly again = new Set<string>();
  /** Told to share before the workspace list says so. */
  private readonly agreed = new Set<string>();

  private readonly linked = computed<Linked[]>(
    () => this.store.workspaces().filter((w): w is WorkspaceDto & { link: WorkspaceLinkDto } => !w.connectionId && !!w.link).map((w) => ({ id: w.id, link: w.link })),
    { equal: (a, b) => JSON.stringify(a) === JSON.stringify(b) },
  );

  constructor() {
    let up = new Set<string>();
    effect(() => {
      const now = new Set(
        this.linked()
          .filter((l) => this.links.online(l.id)())
          .map((l) => `${l.id} ${l.link.remoteWorkspaceId} ${!!l.link.shareSettings}`),
      );
      untracked(() => {
        for (const key of now) if (!up.has(key)) void this.sync(key.split(' ')[0]).catch(() => {});
        up = now;
      });
    });
    void this.api.onBoardConfigChanged((e) => {
      for (const l of this.linked()) if (e.workspaceId === null || e.workspaceId === l.id) void this.sync(l.id).catch(() => {});
    });
  }

  /** Keys the remote did not take at the last copy. */
  left(id: string): Signal<string[]> {
    let v = this.leftViews.get(id);
    if (!v) this.leftViews.set(id, (v = computed(() => this.lefts()[id] ?? [])));
    return v;
  }

  /** The remote's settings as last read; null before the first look. */
  remote(id: string): Signal<Config | null> {
    let v = this.remoteViews.get(id);
    if (!v) this.remoteViews.set(id, (v = computed(() => this.remotes()[id] ?? null)));
    return v;
  }

  /** What copying would change there. */
  async preview(id: string): Promise<SettingDiff[]> {
    const l = this.find(id);
    if (!l) return [];
    const [mac, remote] = await Promise.all([this.mac(id), this.read(l)]);
    return settingsDiff(mac, remote);
  }

  /** The owner agreed to use this Mac's settings there. */
  async share(id: string): Promise<void> {
    this.agreed.add(id);
    await this.links.options(id, { shareSettings: true });
    await this.sync(id);
  }

  /** Copy if the link shares and the remote is there, else just read it. One run at a time. */
  sync(id: string): Promise<void> {
    const busy = this.running.get(id);
    if (busy) {
      this.again.add(id);
      return busy;
    }
    const run = (async () => {
      do {
        this.again.delete(id);
        await this.copy(id);
      } while (this.again.has(id));
    })().finally(() => this.running.delete(id));
    this.running.set(id, run);
    return run;
  }

  /** One setting of the remote's own, such as Run at once. */
  async setRemote(id: string, key: string, value: unknown): Promise<void> {
    const l = this.find(id);
    if (l) await this.write(l, { [key]: value });
  }

  private async copy(id: string): Promise<void> {
    const l = this.find(id);
    if (!l || !this.links.online(id)()) return;
    const remote = await this.read(l);
    if (!l.link.shareSettings && !this.agreed.has(id)) return;
    const mac = await this.mac(id);
    const diff = settingsDiff(mac, remote);
    let partial: Config = Object.fromEntries(diff.map((d) => [d.key, d.mac]));
    const refused: string[] = [];
    let after = remote;
    if (diff.length) {
      try {
        after = await this.write(l, partial);
      } catch (e) {
        const bad = ((e as { errors?: { key: string }[] } | null)?.errors ?? []).map((x) => x.key).filter((k) => k in partial);
        if (!bad.length) throw e;
        refused.push(...bad);
        partial = Object.fromEntries(Object.entries(partial).filter(([k]) => !bad.includes(k)));
        if (Object.keys(partial).length) after = await this.write(l, partial);
      }
    }
    // A null can't replace a value set in the remote's own defaults.
    const left = [...refused, ...settingsDiff(mac, after).map((d) => d.key).filter((k) => !refused.includes(k))];
    this.lefts.update((all) => ({ ...all, [id]: left }));
  }

  private async mac(id: string): Promise<Config> {
    const c = await this.router.call<BoardConfigDto>('board_config_get', { connectionId: LOCAL, workspaceId: id });
    return c.effective;
  }

  private async read(l: Linked): Promise<Config> {
    const c = await this.router.call<BoardConfigDto>('board_config_get', { connectionId: l.link.remoteId, workspaceId: l.link.remoteWorkspaceId });
    this.keep(l.id, c.effective);
    return c.effective;
  }

  private async write(l: Linked, partial: Config): Promise<Config> {
    const c = await this.router.call<BoardConfigDto>('board_config_set', { connectionId: l.link.remoteId, workspaceId: l.link.remoteWorkspaceId, partial });
    this.keep(l.id, c.effective);
    return c.effective;
  }

  private keep(id: string, config: Config): void {
    this.remotes.update((all) => ({ ...all, [id]: config }));
  }

  private find(id: string): Linked | undefined {
    return this.linked().find((l) => l.id === id);
  }
}
