import { computed, inject, Injectable, signal } from '@angular/core';
import { RemotesService } from './remotes.service';
import { LOCAL, RoutingTransport } from './transport-routing';

export interface PhoneRow {
  id: string;
  name: string;
  lastAlertMs: number | null;
  /** Why the last alert did not go out. */
  error: string | null;
}
/** What one machine says (`phone_alerts`). */
interface View {
  on: boolean;
  phones: PhoneRow[];
  removed: string[];
}

/**
 * The iPhones that get alerts. Each machine sends its own and keeps its own
 * list; this shows them as one, with this Mac's switch and removals for all.
 */
@Injectable({ providedIn: 'root' })
export class PhoneAlertsService {
  private readonly router = inject(RoutingTransport);
  private readonly remotes = inject(RemotesService);
  private readonly views = signal<Record<string, View>>({});
  private started = false;

  readonly on = computed(() => this.views()[LOCAL]?.on ?? true);
  readonly phones = computed<PhoneRow[]>(() => {
    const views = Object.entries(this.views());
    const rows = new Map<string, PhoneRow>();
    for (const [machine, v] of views) {
      for (const p of v.phones) {
        const seen = rows.get(p.id);
        const error = p.error && views.length > 1 ? `${this.name(machine)}: ${p.error}` : p.error;
        rows.set(p.id, {
          id: p.id,
          name: seen?.name ?? p.name,
          lastAlertMs: Math.max(seen?.lastAlertMs ?? 0, p.lastAlertMs ?? 0) || null,
          error: seen?.error ?? error,
        });
      }
    }
    return [...rows.values()];
  });

  /** Runs as long as the app does: the other machines hear from here that the owner is at this Mac. */
  start(): void {
    if (this.started) return;
    this.started = true;
    void this.router.on('owner_here', () => {
      for (const id of this.connected()) this.router.call('owner_here', { connectionId: id }).catch(() => {});
    });
    void this.router.on('phone_alerts_changed', () => void this.refresh());
    this.router.resync$.subscribe(() => void this.share());
    void this.share();
  }

  async setOn(on: boolean): Promise<void> {
    await this.sync(on, this.views()[LOCAL]?.removed ?? []);
  }

  async remove(id: string): Promise<void> {
    await this.sync(this.on(), [...(this.views()[LOCAL]?.removed ?? []), id]);
  }

  /** From every machine that knows the phone: each has a push key of its own. */
  async test(id: string): Promise<void> {
    const from = Object.entries(this.views()).filter(([, v]) => v.phones.some((p) => p.id === id));
    await Promise.all(from.map(([m]) => this.router.call('phone_test', { connectionId: m, phoneId: id })));
  }

  private name(machine: string): string {
    if (machine === LOCAL) return 'This Mac';
    return this.remotes.remotes().find((r) => r.id === machine)?.name ?? 'A remote';
  }

  private connected(): string[] {
    const status = this.remotes.status();
    return this.remotes.remotes().map((r) => r.id).filter((id) => status[id]?.state === 'connected');
  }

  /** This Mac first: when it cannot, nothing has changed. One that is away gets it when it connects. */
  private async sync(on: boolean, removed: string[]): Promise<void> {
    await this.router.call('phone_alerts_sync', { connectionId: LOCAL, on, removed });
    await this.tell(on, removed);
    await this.refresh();
  }

  private async tell(on: boolean, removed: string[]): Promise<void> {
    await Promise.allSettled(
      this.connected().map((id) => this.router.call('phone_alerts_sync', { connectionId: id, on, removed })),
    );
  }

  /** A machine came up: it may have missed a change. */
  private async share(): Promise<void> {
    const mine = await this.view(LOCAL);
    if (mine) await this.tell(mine.on, mine.removed);
    await this.refresh();
  }

  /** `null`: it is down, or an older hmux. */
  private view(machine: string): Promise<View | null> {
    return this.router.call<View>('phone_alerts', { connectionId: machine }).catch(() => null);
  }

  private async refresh(): Promise<void> {
    const ids = [LOCAL, ...this.connected()];
    const got = await Promise.all(ids.map((id) => this.view(id)));
    const views: Record<string, View> = {};
    ids.forEach((id, i) => {
      const v = got[i];
      if (v) views[id] = v;
    });
    this.views.set(views);
  }
}
