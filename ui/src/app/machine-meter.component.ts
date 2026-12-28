import { ChangeDetectionStrategy, Component, ElementRef, OnDestroy, computed, inject, signal } from '@angular/core';
import { HmuxApi, type MachineStatsDto } from './api.service';
import { loadRows, memLine, memPct } from './machine';

const CLOSED_MS = 5_000;
const OPEN_MS = 2_000;
/** CPU needs two readings, so the second one comes soon. */
const SECOND_MS = 1_000;
/** After a failed call (a server too old to know it, or restarting). */
const RETRY_MS = 30_000;
/** Grace before a hover-opened card closes, so the pointer can cross to it. */
const LEAVE_MS = 160;

/**
 * Title-bar CPU and memory of this Mac: two small bars, no numbers. Only when
 * macOS says memory is running low do they grow into a pill with the percent.
 * Hover or click opens a card with the totals and what each tab uses. Hidden
 * where the machine cannot be read.
 */
@Component({
  selector: 'hmx-machine-meter',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    '[class.hidden]': '!stats()',
    '(document:pointerdown)': 'onDocPointer($event)',
    '(document:keydown.escape)': 'close()',
    '(document:visibilitychange)': 'onVisibility()',
    '(pointerenter)': 'onEnter()',
    '(pointerleave)': 'onLeave()',
  },
  template: `
    @if (stats(); as s) {
      <button
        type="button"
        class="btn"
        [class.hmx-pill]="low()"
        [class.open]="open()"
        [attr.data-pressure]="s.pressure"
        aria-haspopup="dialog"
        [attr.aria-expanded]="open()"
        [attr.aria-label]="ariaLabel()"
        (click)="toggle()"
      >
        <span class="bars" aria-hidden="true">
          <span class="v"><i class="cpu" [style.height.%]="cpu() ?? 0"></i></span>
          <span class="v"><i class="mem" [style.height.%]="mem()"></i></span>
        </span>
        @if (low()) {
          <span class="low">RAM {{ mem() }}%</span>
        }
      </button>
      @if (open()) {
        <div class="hmx-pop card" role="dialog" aria-label="CPU and memory">
          <div class="total">
            <div class="head"><span class="title">CPU</span><span class="num">{{ cpu() === null ? '–' : cpu() + '%' }}</span></div>
            <div class="bar" aria-hidden="true"><div [style.width.%]="cpu() ?? 0"></div></div>
            <div class="hmx-pop-muted">{{ s.cores }} cores</div>
          </div>
          <div class="total" [attr.data-pressure]="s.pressure">
            <div class="head"><span class="title">Memory</span><span class="num mem-num">{{ mem() }}%</span></div>
            <div class="bar" aria-hidden="true"><div class="mem" [style.width.%]="mem()"></div></div>
            <div class="hmx-pop-muted num">{{ memLine() }}</div>
          </div>
          <table>
            <thead>
              <tr class="hmx-pop-muted"><th scope="col">By tab</th><th scope="col">CPU</th><th scope="col">Memory</th></tr>
            </thead>
            <tbody>
              @for (r of rows(); track r.key) {
                <tr [class.muted]="r.muted"><th scope="row" [title]="r.name">{{ r.name }}</th><td class="mono">{{ r.cpu }}</td><td class="mono">{{ r.mem }}</td></tr>
              }
            </tbody>
          </table>
        </div>
      }
    }
  `,
  styles: `
    :host { position: relative; display: flex; flex: none; align-items: center; height: 100%; }
    :host(.hidden) { display: none; }
    [data-pressure] { --lvl: var(--text-2); }
    [data-pressure='warn'] { --lvl: var(--st-needs-you); }
    [data-pressure='critical'] { --lvl: var(--danger); }
    .btn:not(.hmx-pill) {
      display: grid; place-items: center; width: 30px; height: 30px; padding: 0; border: 0; border-radius: 8px; background: transparent;
      transition: background-color 120ms var(--ease);
    }
    .btn:not(.hmx-pill):hover { background: var(--hover); }
    .btn:not(.hmx-pill).open { background: var(--selected); }
    .btn:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .btn.hmx-pill { gap: 8px; }
    .bars { display: flex; gap: 3px; }
    .v { display: flex; align-items: flex-end; width: 4px; height: 16px; border-radius: 2px; background: var(--divider); overflow: hidden; }
    .v i { width: 100%; border-radius: 2px; background: var(--text-2); transition: height 300ms var(--ease); }
    .v .mem { background: var(--lvl); }
    .low { color: var(--lvl); font-variant-numeric: tabular-nums; }
    /* Narrow title bar (container on .chrome): the bars' colour says it alone. */
    @container chrome (max-width: 960px) {
      .low { display: none; }
    }
    .card {
      position: absolute; top: calc(100% - 6px); right: 0; width: 320px;
      padding: 12px 14px 8px; display: flex; flex-direction: column; gap: 14px;
    }
    .total { display: flex; flex-direction: column; gap: 7px; }
    .head { display: flex; align-items: baseline; justify-content: space-between; }
    .title { font-weight: 500; }
    .num { font-variant-numeric: tabular-nums; }
    .head .num { color: var(--text-2); }
    .head .mem-num { color: var(--lvl); }
    .bar { height: 4px; border-radius: 2px; background: var(--divider); overflow: hidden; }
    .bar div { height: 100%; border-radius: 2px; background: var(--text-2); }
    .bar .mem { background: var(--lvl); }
    table { width: 100%; table-layout: fixed; border-collapse: collapse; border-top: 1px solid var(--hairline); }
    thead th { padding-top: 10px; }
    th { padding: 0; text-align: left; font-weight: 400; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    th:nth-child(2) { width: 48px; }
    th:nth-child(3) { width: 72px; }
    thead th + th, td { text-align: right; }
    tbody tr { height: 26px; }
    td { padding: 0; color: var(--text-2); font-size: calc(11.5px * var(--text-scale, 1)); }
    .muted th { color: var(--text-3); }
    @media (prefers-reduced-motion: reduce) { .btn, .v i { transition: none; } }
  `,
})
export class MachineMeterComponent implements OnDestroy {
  private readonly api = inject(HmuxApi, { optional: true });
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);

  readonly stats = signal<MachineStatsDto | null>(null);
  readonly open = signal(false);
  readonly low = computed(() => (this.stats()?.pressure ?? 'normal') !== 'normal');
  readonly cpu = computed(() => {
    const pct = this.stats()?.cpuPct ?? null;
    return pct === null ? null : Math.round(pct);
  });
  readonly mem = computed(() => {
    const s = this.stats();
    return s ? memPct(s) : 0;
  });
  readonly memLine = computed(() => {
    const s = this.stats();
    return s ? memLine(s) : '';
  });
  readonly rows = computed(() => {
    const s = this.stats();
    return s ? loadRows(s) : [];
  });
  readonly ariaLabel = computed(() => {
    const cpu = this.cpu();
    return `This Mac: ${cpu === null ? '' : `CPU ${cpu}%, `}memory ${this.mem()}%${this.low() ? ', running low' : ''}`;
  });

  private pollTimer: ReturnType<typeof setTimeout> | null = null;
  private leaveTimer: ReturnType<typeof setTimeout> | null = null;
  /** Opened by a click (stays until dismissed) rather than by hover. */
  private pinned = false;
  /** Bumped to drop the answer of a call that no longer counts. */
  private run = 0;

  constructor() {
    void this.poll();
  }

  /** Ask now, then again after a while. Nothing is asked while the window is hidden. */
  private async poll(): Promise<void> {
    this.stopPolling();
    const run = this.run;
    const asked = document.hidden ? undefined : this.api?.machineStats?.();
    if (!asked) return;
    let s: MachineStatsDto | null = null;
    let next = RETRY_MS;
    try {
      s = await asked;
      if (s) next = s.cpuPct === null ? SECOND_MS : this.open() ? OPEN_MS : CLOSED_MS;
    } catch {
      // Hidden until it answers.
    }
    if (run !== this.run) return;
    this.stats.set(s);
    if (!s) this.close();
    this.pollTimer = setTimeout(() => void this.poll(), next);
  }

  private stopPolling(): void {
    this.run++;
    if (this.pollTimer) clearTimeout(this.pollTimer);
    this.pollTimer = null;
  }

  onVisibility(): void {
    if (document.hidden) this.stopPolling();
    else void this.poll();
  }

  toggle(): void {
    if (this.open() && this.pinned) {
      this.close();
      return;
    }
    this.pinned = true;
    this.show();
  }

  close(): void {
    this.pinned = false;
    this.clearLeave();
    this.open.set(false);
  }

  onEnter(): void {
    this.clearLeave();
    this.show();
  }

  onLeave(): void {
    if (this.pinned) return;
    this.clearLeave();
    this.leaveTimer = setTimeout(() => this.open.set(false), LEAVE_MS);
  }

  onDocPointer(e: Event): void {
    if (this.open() && !this.host.nativeElement.contains(e.target as Node)) this.close();
  }

  ngOnDestroy(): void {
    this.stopPolling();
    this.clearLeave();
  }

  private show(): void {
    if (this.open()) return;
    this.open.set(true);
    void this.poll();
  }

  private clearLeave(): void {
    if (this.leaveTimer) clearTimeout(this.leaveTimer);
    this.leaveTimer = null;
  }
}
