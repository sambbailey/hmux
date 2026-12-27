import { Injectable, computed, inject, signal } from '@angular/core';
import { HmuxApi, TriggerDto, TriggersDto } from '../api.service';
import { needsYou } from './schedule-text';

/**
 * The open workspace's schedules, refetched when its board changes. `data` is
 * null until a first list works: a remote with an older daemon has no
 * schedules, so a failed list is not reported. A later failure keeps the last one.
 */
@Injectable({ providedIn: 'root' })
export class SchedulesService {
  private readonly api = inject(HmuxApi);
  readonly data = signal<TriggersDto | null>(null);
  /** A schedule's last ticket needs the user, so its next run waits. */
  readonly stuck = computed(() => this.data()?.triggers.some((t) => !!t.last && needsYou(t.last.result)) ?? false);
  private ws: string | null = null;
  private seq = 0;
  private unlisten: Promise<() => void> | null = null;
  private onError: ((message: string) => void) | undefined;

  async open(workspaceId: string, onError?: (message: string) => void): Promise<void> {
    if (workspaceId !== this.ws) this.data.set(null);
    this.ws = workspaceId;
    this.onError = onError;
    this.unlisten ??= this.api.onBoardChanged((e) => {
      if (e.workspaceId === this.ws) void this.refetch();
    });
    await this.refetch();
  }

  close(): void {
    this.ws = null;
    this.seq++;
    this.data.set(null);
    void this.unlisten?.then((f) => f());
    this.unlisten = null;
  }

  async refetch(): Promise<void> {
    const ws = this.ws;
    if (!ws) return;
    const seq = ++this.seq;
    try {
      const data = await this.api.triggerList(ws);
      if (seq === this.seq) this.data.set(data);
    } catch {
      /* no schedules on this host (the board hides the button), or a dropped connection */
    }
  }

  /** Switch a schedule on or off; a refusal goes to `open`'s `onError`. */
  async toggle(t: TriggerDto): Promise<void> {
    const ws = this.ws;
    if (!ws) return;
    const { id, name, schedule, description, acceptance, enabled } = t;
    try {
      await this.api.triggerUpdate(ws, id, { name, schedule, description, acceptance, enabled: !enabled });
      await this.refetch();
    } catch (e) {
      this.onError?.(e instanceof Error ? e.message : String(e));
    }
  }
}
