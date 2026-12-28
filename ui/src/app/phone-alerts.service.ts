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
  /** Numbers the looks; `shown`: the one each machine's view is from. */
  private seq = 0;
  private readonly shown = new Map<string, number>();

  readonly on = computed(() => this.views()[LOCAL]?.on ?? true);
  readonly phones = computed<PhoneRow[]>(() => {
    // This Mac first, whichever answered first.
    const views = Object.entries(this.views()).sort(([a], [b]) => Number(b === LOCAL) - Number(a === LOCAL));
    const removed = this.views()[LOCAL]?.removed ?? [];
    const rows = new Map<string, PhoneRow>();
    for (const [machine, v] of views) {
      for (const p of v.phones) {
        if (removed.includes(p.id)) continue;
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

  /** Runs as long as the app does: the other machines hear from here whether the owner is at this Mac. */
  start(): void {
    if (this.started) return;
    this.started = true;
    for (const said of ['owner_here', 'owner_left']) {
      void this.router.on(said, () => {
        for (const id of this.connected()) this.router.call(said, { connectionId: id }).catch(() => {});
      });
    }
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

  /** This Mac first: when it cannot, nothing has changed. The others are not waited for. */
  private async sync(on: boolean, removed: string[]): Promise<void> {
    await this.router.call('phone_alerts_sync', { connectionId: LOCAL, on, removed });
    const n = ++this.seq;
    this.put(LOCAL, await this.view(LOCAL), n);
    this.tell(on, removed);
  }

  /** One that is away gets it when it connects. */
  private tell(on: boolean, removed: string[]): void {
    for (const id of this.connected()) {
      this.router
        .call('phone_alerts_sync', { connectionId: id, on, removed })
        .catch(() => {})
        .then(() => this.refresh());
    }
  }

  /** A machine came up: it may have missed a change. */
  private async share(): Promise<void> {
    await this.refresh();
    const mine = this.views()[LOCAL];
    if (mine) this.tell(mine.on, mine.removed);
  }

  /** `null`: it is down, or an older hmux. */
  private view(machine: string): Promise<View | null> {
    return this.router.call<View>('phone_alerts', { connectionId: machine }).catch(() => null);
  }

  /** Done when this Mac has answered; each of the others shows as it does. */
  private async refresh(): Promise<void> {
    const n = ++this.seq;
    const ids = this.connected();
    this.views.update((v) => Object.fromEntries(Object.entries(v).filter(([id]) => id === LOCAL || ids.includes(id))));
    for (const id of ids) void this.view(id).then((v) => this.put(id, v, n));
    this.put(LOCAL, await this.view(LOCAL), n);
  }

  /** `n`: the look it is the answer to. An older one's comes too late. */
  private put(machine: string, v: View | null, n: number): void {
    if (n < (this.shown.get(machine) ?? 0)) return;
    this.shown.set(machine, n);
    this.views.update(({ [machine]: _old, ...rest }) => (v ? { ...rest, [machine]: v } : rest));
  }
}
