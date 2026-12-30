import { ChangeDetectionStrategy, Component, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { HmuxApi, StopDto, StopKind } from '../api.service';
import { PaneClipboard } from '../clipboard';
import { formatDuration } from '../elapsed';

const KIND_LABEL: Record<StopKind, string> = {
  question: 'Question',
  permission: 'Permission',
  stopped: 'Stopped',
  tab_exited: 'Error',
  checks: 'Checks',
  review_rounds: 'Review rounds',
  reviewer_failed: 'Reviewer',
  merge_waiting: 'Merge waiting',
  merge_failed: 'Merge',
  proof_rounds: 'Proof',
  proof_failed: "Proof couldn't run",
  proof_held: 'To check',
  merger_result: 'Merger result',
};

const SEEN_KEY = 'hmux.board.stopsSeen.';
const DAY_MS = 86_400_000;

/** Where a stop happened: the agent's tab, and the chat item there. */
export interface ChatPlace {
  agentId: string;
  mark: number | null;
}

interface Section {
  title: string;
  stops: StopDto[];
}

function midnight(ms: number): number {
  return new Date(ms).setHours(0, 0, 0, 0);
}

function dayName(ms: number, now: number): string {
  const back = Math.round((midnight(now) - midnight(ms)) / DAY_MS);
  if (back <= 0) return 'today';
  if (back === 1) return 'yesterday';
  return new Date(ms).toLocaleDateString([], { weekday: 'short', day: 'numeric', month: 'short' });
}

function readSeen(ws: string): number | null {
  try {
    const v = Number(localStorage.getItem(SEEN_KEY + ws));
    return v > 0 ? v : null;
  } catch {
    return null;
  }
}

/** The workspace's stops: open ones first, then by day. */
@Component({
  selector: 'hmx-stops-view',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (!stops().length) {
      <p class="none">Nothing has stopped yet.</p>
    } @else {
      <div class="filters" role="group" aria-label="Kind">
        <button type="button" class="hmx-pill" [class.open]="kind() === null" [attr.aria-pressed]="kind() === null" (click)="kind.set(null)">All {{ stops().length }}</button>
        @for (k of kinds(); track k.kind) {
          <button type="button" class="hmx-pill" [class.open]="kind() === k.kind" [attr.aria-pressed]="kind() === k.kind" (click)="kind.set(k.kind)">{{ k.label }} {{ k.count }}</button>
        }
      </div>
      @for (s of sections(); track s.title) {
        <h3>{{ s.title }}</h3>
        <ul>
          @for (stop of s.stops; track stop.id) {
            <li class="row" [class.open]="stop.closedMs === null" [attr.data-id]="stop.id">
              <span class="dot" aria-hidden="true"></span>
              <span class="kind">{{ label(stop.kind) }}</span>
              <span class="id mono">T-{{ stop.ticketId }}</span>
              <span class="main">
                <span class="title">{{ stop.title }}@if (stop.deleted) { (deleted)}@if (isNew(stop)) {<span class="new">new</span>}</span>
                <span class="why" [title]="stop.reason">{{ stop.reason }}@if (stop.tries > 1) { · {{ stop.tries }} tries}@if (stop.level !== null) { <span class="level mono">L{{ stop.level }}</span>}</span>
              </span>
              <span class="end">
                @if (stop.closedMs === null) {
                  <span class="waiting">waiting for you</span>
                } @else {
                  <span class="who">{{ stop.endedBy }}</span> · {{ stop.outcome }}
                }
              </span>
              <span class="dur mono">{{ duration(stop) }}</span>
              <span class="act">
                @if (stop.agentId && agentIds().has(stop.agentId)) {
                  <button type="button" class="hmx-gbtn" (click)="open(stop)">Open chat</button>
                } @else if (stop.deleted) {
                  <button type="button" class="hmx-gbtn" (click)="copy(stop)">{{ copied() === stop.id ? 'Copied' : 'Copy report' }}</button>
                }
              </span>
            </li>
          }
        </ul>
      }
    }
  `,
  styles: `
    :host { flex: 1; min-width: 0; overflow-y: auto; container-type: inline-size; padding: 12px 40px 24px; }
    .none { margin: 40px 0; text-align: center; color: var(--text-3); }
    .filters { display: flex; flex-wrap: wrap; gap: 6px; }
    .filters .hmx-pill { font: inherit; font-size: calc(12px * var(--text-scale, 1)); }
    .filters .hmx-pill.open { background: var(--selected); color: var(--text); }
    h3 { margin: 16px 0 4px; font-size: calc(12px * var(--text-scale, 1)); font-weight: 600; color: var(--text-2); }
    ul { list-style: none; margin: 0; padding: 0; }
    .row { display: grid; grid-template-columns: 8px 104px 44px minmax(0, 1fr) minmax(0, 220px) 64px 92px; gap: 10px; align-items: center; min-height: 44px; padding: 4px 10px; border-bottom: 1px solid var(--hairline); font-size: calc(12px * var(--text-scale, 1)); }
    .row.open { background: var(--needs-you-bg); }
    .dot { width: 7px; height: 7px; border-radius: 50%; background: var(--st-done); }
    .row.open .dot { background: var(--st-needs-you); }
    .kind, .end { color: var(--text-2); }
    .id, .level, .dur { color: var(--text-3); }
    .main { display: flex; flex-direction: column; min-width: 0; }
    .title { font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; }
    .title, .why, .end { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .why { color: var(--text-2); }
    .new { margin-left: 8px; padding: 0 5px; border-radius: 3px; background: var(--selected); color: var(--text-2); font-size: calc(11px * var(--text-scale, 1)); font-weight: 400; }
    .who { color: var(--text); }
    .waiting { color: var(--st-needs-you); }
    .dur { text-align: right; color: var(--text-2); }
    .act { display: flex; justify-content: flex-end; }
    /* Narrow: the reason takes the width, the rest goes under it. */
    @container (max-width: 720px) {
      .row { grid-template-columns: 8px auto auto minmax(0, 1fr) auto; grid-template-areas: 'dot kind id . dur' '. main main main main' '. end end end act'; row-gap: 2px; padding: 8px 10px; }
      .dot { grid-area: dot; } .kind { grid-area: kind; } .id { grid-area: id; } .main { grid-area: main; }
      .end { grid-area: end; } .dur { grid-area: dur; } .act { grid-area: act; }
      .why { white-space: normal; }
    }
  `,
})
export class StopsViewComponent {
  private readonly api = inject(HmuxApi);
  private readonly clipboard = inject(PaneClipboard);
  readonly workspaceId = input.required<string>();
  /** Open first, then newest first. */
  readonly stops = input.required<StopDto[]>();
  /** The workspace's tabs that still exist. */
  readonly agentIds = input<ReadonlySet<string>>(new Set());
  readonly now = input.required<number>();
  readonly openChat = output<ChatPlace>();
  readonly notify = output<string>();

  protected readonly kind = signal<StopKind | null>(null);
  protected readonly copied = signal<number | null>(null);
  /** When the owner last looked, read once per workspace: stops since then are new. */
  private readonly seen = signal<number | null>(null);

  constructor() {
    effect(() => {
      const ws = this.workspaceId();
      untracked(() => {
        this.seen.set(readSeen(ws));
        try {
          localStorage.setItem(SEEN_KEY + ws, String(this.now()));
        } catch {
          /* storage unavailable: nothing is marked new next time */
        }
      });
    });
  }

  protected readonly kinds = computed(() => {
    const count = new Map<StopKind, number>();
    for (const s of this.stops()) count.set(s.kind, (count.get(s.kind) ?? 0) + 1);
    return [...count].map(([kind, n]) => ({ kind, label: KIND_LABEL[kind], count: n }));
  });

  protected readonly sections = computed<Section[]>(() => {
    const out: Section[] = [];
    const kind = this.kind();
    for (const s of this.stops()) {
      if (kind !== null && s.kind !== kind) continue;
      const title = s.closedMs === null ? 'Stopped now' : `Earlier · ${dayName(s.openedMs, this.now())}`;
      const last = out.at(-1);
      if (last?.title === title) last.stops.push(s);
      else out.push({ title, stops: [s] });
    }
    return out;
  });

  protected label(k: StopKind): string {
    return KIND_LABEL[k];
  }

  protected isNew(s: StopDto): boolean {
    const seen = this.seen();
    return seen !== null && s.openedMs > seen;
  }

  protected duration(s: StopDto): string {
    return formatDuration((s.closedMs ?? this.now()) - s.openedMs);
  }

  protected open(s: StopDto): void {
    const mark = s.chatMark === null ? null : Number(s.chatMark);
    this.openChat.emit({ agentId: s.agentId!, mark });
  }

  protected async copy(s: StopDto): Promise<void> {
    try {
      await this.clipboard.writeText(await this.api.ticketDebugReport(this.workspaceId(), s.ticketId));
      this.copied.set(s.id);
    } catch (e) {
      this.notify.emit(e instanceof Error ? e.message : String(e));
    }
  }
}
