import { DestroyRef, Injectable, computed, inject, signal } from '@angular/core';
import { BgTaskDto, HmuxApi } from './api.service';

/** Ended tasks stay in the status-line list this long, faded, then drop off. */
export const KEEP_ENDED_MS = 10 * 60_000;
/** Longest command shown on a row (the panel shows all of it). */
const LABEL_MAX = 60;

/** The command's first line, clipped: how a task is named on rows and lists. */
export function bgLabel(t: BgTaskDto): string {
  const first = t.command.split('\n')[0].trim() || t.description || 'background command';
  return first.length > LABEL_MAX ? first.slice(0, LABEL_MAX - 1) + '…' : first;
}

/** Running tasks of a list. */
export function bgRunning(tasks: readonly BgTaskDto[]): number {
  return tasks.filter((t) => t.state === 'running').length;
}

/** How long it ran (or has been running), `m:ss` / `h:mm:ss`. */
export function bgElapsed(t: BgTaskDto, now: number): string {
  const s = Math.max(0, Math.floor(((t.endedMs ?? now) - t.startedMs) / 1000));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = String(s % 60).padStart(2, '0');
  return h ? `${h}:${String(m).padStart(2, '0')}:${ss}` : `${m}:${ss}`;
}

/** How it ended, for the end row and the panel. */
export function bgEndWord(t: BgTaskDto): string {
  if (t.state === 'stopped') return 'stopped by you';
  if (t.state === 'failed') return `failed · exit ${t.exitCode}`;
  if (t.state === 'done') return 'finished';
  return t.stopping ? 'stopping…' : 'running';
}

/** The status-line list: running first (oldest first), then recently ended (newest first). */
export function bgMenuList(tasks: readonly BgTaskDto[], now: number): BgTaskDto[] {
  const running = tasks.filter((t) => t.state === 'running');
  const ended = tasks
    .filter((t) => t.state !== 'running' && t.endedMs !== null && now - t.endedMs < KEEP_ENDED_MS)
    .sort((a, b) => (b.endedMs ?? 0) - (a.endedMs ?? 0));
  return [...running, ...ended];
}

/** End rows by the transcript index they go before (see `buildView`). */
export function bgEnds(tasks: readonly BgTaskDto[]): Map<number, BgTaskDto[]> {
  const m = new Map<number, BgTaskDto[]>();
  for (const t of tasks) {
    if (t.state === 'running' || t.endAt === null) continue;
    m.set(t.endAt, [...(m.get(t.endAt) ?? []), t]);
  }
  return m;
}

/**
 * Background tasks of every Claude tab, kept fresh from `acp-bg-tasks` events,
 * plus which one's panel is open. Shared by the tab strip, the status line and
 * the chat.
 */
@Injectable({ providedIn: 'root' })
export class BgTasks {
  private readonly api = inject(HmuxApi);
  private readonly byAgent = signal<Readonly<Record<string, BgTaskDto[]>>>({});
  /** The task whose panel is open. */
  readonly open = signal<{ agentId: string; taskId: string } | null>(null);
  /** Wall clock for elapsed times; ticks each second only while a task runs. */
  readonly now = signal(Date.now());
  private readonly anyRunning = computed(() => Object.values(this.byAgent()).some((l) => bgRunning(l) > 0));
  private timer: ReturnType<typeof setInterval> | null = null;

  constructor() {
    // Older test doubles of the API lack these: background tasks then stay empty.
    const unlisten = Promise.resolve()
      .then(() => this.api.onAcpBgTasks((e) => void this.refresh(e.agentId)))
      .catch(() => null);
    inject(DestroyRef).onDestroy(() => {
      void unlisten.then((u) => u?.());
      this.stopTicking();
    });
  }

  tasks(agentId: string): BgTaskDto[] {
    return this.byAgent()[agentId] ?? [];
  }

  running(agentId: string): number {
    return bgRunning(this.tasks(agentId));
  }

  task(agentId: string, taskId: string): BgTaskDto | null {
    return this.tasks(agentId).find((t) => t.id === taskId) ?? null;
  }

  async refresh(agentId: string): Promise<void> {
    let list: BgTaskDto[];
    try {
      list = await this.api.acpBgTasks(agentId);
    } catch {
      return;
    }
    this.byAgent.update((m) => ({ ...m, [agentId]: list }));
    this.now.set(Date.now());
    this.syncTicking();
  }

  stop(agentId: string, taskId: string): Promise<void> {
    return this.api.acpBgTaskStop(agentId, taskId).then(() => this.refresh(agentId));
  }

  forget(agentId: string): void {
    if (!(agentId in this.byAgent())) return;
    this.byAgent.update((m) => {
      const n = { ...m };
      delete n[agentId];
      return n;
    });
    if (this.open()?.agentId === agentId) this.open.set(null);
    this.syncTicking();
  }

  private syncTicking(): void {
    if (this.anyRunning() && !this.timer) {
      this.timer = setInterval(() => this.now.set(Date.now()), 1000);
    } else if (!this.anyRunning()) {
      this.stopTicking();
    }
  }

  private stopTicking(): void {
    if (this.timer) clearInterval(this.timer);
    this.timer = null;
  }
}
