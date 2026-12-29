import { ChangeDetectionStrategy, Component, ElementRef, OnDestroy, computed, inject, signal } from '@angular/core';
import { HmuxApi, type MachineStatsDto } from './api.service';
import { type Level, CPU_HIGH, level, loadGroups, memLevel, memLine, memPct } from './machine';

const CLOSED_MS = 5_000;
const OPEN_MS = 2_000;
/** CPU needs two readings, so the second one comes soon. */
const SECOND_MS = 1_000;
/** After a failed call (a server too old to know it, or restarting). */
const RETRY_MS = 30_000;
/** Grace before a hover-opened card closes, so the pointer can cross to it. */
const LEAVE_MS = 160;
/** How long the CPU stays high before it takes a colour: a build's short spikes do not. */
const CPU_HOLD_MS = 30_000;

/**
 * Title-bar CPU and memory of this Mac: a small bar and the percent for each,
 * amber when high and red when nearly full. Hover or click opens a card with
 * the totals and what each tab uses, with the simulators it runs. Hidden where the machine cannot be read.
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
        class="btn hmx-pill"
        [class.open]="open()"
        aria-haspopup="dialog"
        [attr.aria-expanded]="open()"
        [attr.aria-label]="ariaLabel()"
        (click)="toggle()"
      >
        <span class="gauge" data-key="cpu" [attr.data-level]="cpuLevel()">
          <span class="v" aria-hidden="true"><i [style.height.%]="cpu() ?? 0"></i></span>
          <span class="label">CPU</span>
          <span class="pct">{{ cpuText() }}</span>
        </span>
        <span class="sep" aria-hidden="true"></span>
        <span class="gauge" data-key="mem" [attr.data-level]="memLevel()">
          <span class="v" aria-hidden="true"><i [style.height.%]="mem()"></i></span>
          <span class="label">RAM</span>
          <span class="pct">{{ mem() }}%</span>
        </span>
      </button>
      @if (open()) {
        <div class="hmx-pop card" role="dialog" aria-label="CPU and memory">
          <div class="total" [attr.data-level]="cpuLevel()">
            <div class="head"><span class="title">CPU</span><span class="num">{{ cpuText() }}</span></div>
            <div class="bar" aria-hidden="true"><div [style.width.%]="cpu() ?? 0"></div></div>
            <div class="hmx-pop-muted">{{ s.cores }} cores</div>
          </div>
          <div class="total" [attr.data-level]="memLevel()">
            <div class="head"><span class="title">Memory</span><span class="num">{{ mem() }}%</span></div>
            <div class="bar" aria-hidden="true"><div [style.width.%]="mem()"></div></div>
            <div class="hmx-pop-muted num">{{ memLine() }}</div>
          </div>
          <table>
            @for (g of groups(); track g.title; let first = $first) {
              <tbody>
                <tr class="sec hmx-pop-muted">
                  <th scope="col">{{ g.title }}</th>
                  @if (first) { <th scope="col">CPU</th><th scope="col">Memory</th> } @else { <td></td><td></td> }
                </tr>
                @for (r of g.rows; track r.key) {
                  <tr [class.muted]="r.muted" [class.nested]="r.nested"><th scope="row" [title]="r.name">{{ r.name }}@if (r.kind) {<small> {{ r.kind }}</small>}</th><td class="mono">{{ r.cpu }}</td><td class="mono">{{ r.mem }}</td></tr>
                }
              </tbody>
            }
          </table>
        </div>
      }
    }
  `,
  styles: `
    :host { position: relative; display: flex; flex: none; align-items: center; height: 100%; }
    :host(.hidden) { display: none; }
    [data-level] { --lvl: var(--text-2); }
    [data-level='warn'] { --lvl: var(--st-needs-you); }
    [data-level='crit'] { --lvl: var(--danger); }
    .btn:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .gauge { display: flex; align-items: center; gap: 6px; }
    .v { display: flex; align-items: flex-end; width: 4px; height: 16px; border-radius: 2px; background: var(--divider); overflow: hidden; }
    .v i { width: 100%; border-radius: 2px; background: var(--lvl); transition: height 300ms var(--ease); }
    .label { color: var(--text-3); }
    /* Room for two digits, so the title bar does not shift at 9% and 10%. */
    .pct { min-width: 3.4ch; text-align: right; color: var(--text); font-variant-numeric: tabular-nums; }
    .gauge[data-level='warn'] .pct, .gauge[data-level='crit'] .pct { color: var(--lvl); }
    .sep { flex: none; width: 1px; height: 14px; background: var(--border); }
    /* Narrow title bar (container on .chrome): only the two bars, in a 30px icon button. */
    @container chrome (max-width: 1100px) {
      .label, .pct, .sep { display: none; }
      .btn { width: 30px; padding: 0; justify-content: center; gap: 3px; border-color: transparent; }
      .btn:hover { background: var(--hover); }
      .btn.open { background: var(--selected); }
    }
    .card {
      position: absolute; top: calc(100% - 6px); right: 0; width: 320px;
      max-height: calc(100vh - 60px); overflow-y: auto; padding: 12px 14px 8px; display: flex; flex-direction: column; gap: 14px;
    }
    .total { display: flex; flex-direction: column; gap: 7px; }
    .head { display: flex; align-items: baseline; justify-content: space-between; }
    .title { font-weight: 500; }
    .num { font-variant-numeric: tabular-nums; }
    .head .num { color: var(--lvl); }
    .bar { height: 4px; border-radius: 2px; background: var(--divider); overflow: hidden; }
    .bar div { height: 100%; border-radius: 2px; background: var(--lvl); }
    table { width: 100%; table-layout: fixed; border-collapse: collapse; border-top: 1px solid var(--hairline); }
    th { padding: 0; text-align: left; font-weight: 400; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    th:nth-child(2) { width: 48px; }
    th:nth-child(3) { width: 72px; }
    th + th, td { text-align: right; }
    tr { height: 26px; }
    .sec th { padding-top: 10px; }
    .nested th { padding-left: 14px; }
    td { padding: 0; color: var(--text-2); font-size: calc(11.5px * var(--text-scale, 1)); }
    .muted th, small { color: var(--text-3); }
    small { margin-left: 3px; font-size: calc(11.5px * var(--text-scale, 1)); }
    @media (prefers-reduced-motion: reduce) { .v i { transition: none; } }
  `,
})
export class MachineMeterComponent implements OnDestroy {
  private readonly api = inject(HmuxApi, { optional: true });
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);

  readonly stats = signal<MachineStatsDto | null>(null);
  readonly open = signal(false);
  readonly cpu = computed(() => {
    const pct = this.stats()?.cpuPct ?? null;
    return pct === null ? null : Math.round(pct);
  });
  readonly cpuText = computed(() => (this.cpu() === null ? '–' : `${this.cpu()}%`));
  readonly cpuLevel = signal<Level>('ok');
  readonly mem = computed(() => {
    const s = this.stats();
    return s ? memPct(s) : 0;
  });
  readonly memLevel = computed<Level>(() => {
    const s = this.stats();
    return s ? memLevel(s) : 'ok';
  });
  readonly memLine = computed(() => {
    const s = this.stats();
    return s ? memLine(s) : '';
  });
  readonly groups = computed(() => {
    const s = this.stats();
    return s ? loadGroups(s) : [];
  });
  readonly ariaLabel = computed(() => {
    const cpu = this.cpu();
    return `This Mac: ${cpu === null ? '' : `CPU ${cpu}%, `}memory ${this.mem()}%${(this.stats()?.pressure ?? 'normal') === 'normal' ? '' : ', running low'}`;
  });

  private pollTimer: ReturnType<typeof setTimeout> | null = null;
  private leaveTimer: ReturnType<typeof setTimeout> | null = null;
  /** Opened by a click (stays until dismissed) rather than by hover. */
  private pinned = false;
  /** Since when the CPU has been at each level or above, without a break. */
  private cpuSince: { warn: number | null; crit: number | null } = { warn: null, crit: null };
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
    this.holdCpu();
    if (!s) this.close();
    this.pollTimer = setTimeout(() => void this.poll(), next);
  }

  /** A CPU level counts once it has held for CPU_HOLD_MS; it ends at the first lower reading. */
  private holdCpu(): void {
    const at = level(this.cpu() ?? 0, CPU_HIGH);
    const now = Date.now();
    this.cpuSince = {
      warn: at === 'ok' ? null : (this.cpuSince.warn ?? now),
      crit: at === 'crit' ? (this.cpuSince.crit ?? now) : null,
    };
    const held = (since: number | null) => since !== null && now - since >= CPU_HOLD_MS;
    this.cpuLevel.set(held(this.cpuSince.crit) ? 'crit' : held(this.cpuSince.warn) ? 'warn' : 'ok');
  }

  private stopPolling(): void {
    this.run++;
    if (this.pollTimer) clearTimeout(this.pollTimer);
    this.pollTimer = null;
  }

  onVisibility(): void {
    if (document.hidden) {
      this.stopPolling();
      // Nobody watched the CPU meanwhile.
      this.cpuSince = { warn: null, crit: null };
    } else void this.poll();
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
