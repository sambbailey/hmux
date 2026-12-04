import {
  AfterViewInit,
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  OnDestroy,
  computed,
  inject,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { HmuxApi, type UsageHistoryDto } from './api.service';
import { CRIT_PCT } from './usage';
import {
  chartModel,
  dayLabels,
  latestPct,
  localDayBounds,
  summaryText,
  verdictText,
} from './usage-history';

const W = 640;
const H = 240;
const MIN_POINTS = 3;
const WEEKDAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];

/**
 * Weekly usage history as a modal over the (still mounted) pane, like
 * Settings: verdict, this week vs last week with the projection to reset,
 * and burn per local day. Esc is the app's. Inline SVG, theme tokens only.
 */
@Component({
  selector: 'hmx-usage-history',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    '(click)': 'onBackdrop($event)',
    '(keydown)': 'trapTab($event)',
  },
  template: `
    <div #dialog class="dialog" role="dialog" aria-modal="true" aria-labelledby="uh-title" tabindex="-1">
      <header class="head">
        <h2 id="uh-title" class="title">Weekly usage</h2>
        @if (chart(); as c) {
          <ul class="legend" aria-hidden="true">
            <li><svg width="22" height="8"><line x1="1" y1="4" x2="21" y2="4" class="sw this" /></svg>This week</li>
            <li><svg width="22" height="8"><line x1="1" y1="4" x2="21" y2="4" class="sw last" /></svg>Last week</li>
            @if (c.projectionPath) {
              <li><svg width="22" height="8"><line x1="1" y1="4" x2="21" y2="4" class="sw proj" /></svg>Projected</li>
            }
          </ul>
        }
        <button #closeBtn type="button" class="close" title="Close (Esc)" aria-label="Close usage history" (click)="close.emit()">
          <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M1.5 1.5l7 7M8.5 1.5l-7 7" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>
        </button>
      </header>
      <div class="body">
        @if (data(); as d) {
          @if (!d.recording) {
            <p class="msg" data-state="off">History is off (usage meter is off or the history database could not be opened)</p>
          } @else if (!chart() || young()) {
            <p class="msg" data-state="young">Recording started {{ since() }}; the graph fills in as you use Claude</p>
          } @else {
            @if (verdict(); as v) {
              <p class="verdict" [attr.data-level]="v.level">
                <span class="pct">{{ pctText() }}</span>
                <span class="vt">{{ v.text }}</span>
              </p>
            }
            @if (fiveHourNote(); as n) {
              <p class="note" data-level="crit">{{ n }}</p>
            }
            <svg class="chart" [attr.viewBox]="'0 0 ' + w + ' ' + h" role="img" [attr.aria-label]="summary()">
              @for (t of chart()!.yTicks; track t.label) {
                <line class="grid" [class.limit]="t.label === '100%'" [attr.x1]="padLeft" [attr.x2]="w - padRight" [attr.y1]="t.y" [attr.y2]="t.y" />
                <text class="axis" [attr.x]="padLeft - 6" [attr.y]="t.y" text-anchor="end" dominant-baseline="middle">{{ t.label }}</text>
              }
              @for (t of chart()!.xTicks; track $index) {
                <text class="axis" [attr.x]="t.x" [attr.y]="h - 4" text-anchor="middle">{{ t.label }}</text>
              }
              @if (chart()!.todayX !== null) {
                <line class="today" [attr.x1]="chart()!.todayX" [attr.x2]="chart()!.todayX" [attr.y1]="padTop" [attr.y2]="h - padBottom" />
              }
              @if (chart()!.lastPath) { <path class="line last" [attr.d]="chart()!.lastPath" /> }
              @if (chart()!.projectionPath) { <path class="line proj" [attr.d]="chart()!.projectionPath" /> }
              @if (chart()!.thisPath) { <path class="line this" [attr.data-level]="verdict()?.level" [attr.d]="chart()!.thisPath" /> }
            </svg>
            @if (days().length) {
              <h3 class="sub">Burned per day <span class="unit">(points of the weekly limit)</span></h3>
              <ul class="bars">
                @for (b of days(); track $index) {
                  <li class="day" [class.nodata]="b.burn === null" [class.max]="b.max" [class.zero]="b.burn === 0">
                    <span class="val">{{ b.burn === null ? 'no data' : b.burn }}</span>
                    <span class="track" aria-hidden="true"><span class="fill" [style.height.%]="barHeight(b.burn)"></span></span>
                    <span class="dl">{{ b.label }}</span>
                    @if (b.partial) { <span class="partial">{{ b.partial.slice(b.label.length + 1) }}</span> }
                  </li>
                }
              </ul>
            }
            <table class="sr-only">
              <caption>Burned per day, points of the weekly limit</caption>
              <thead><tr><th scope="col">Day</th><th scope="col">Burn</th></tr></thead>
              <tbody>
                @for (b of days(); track $index) {
                  <tr><th scope="row">{{ b.partial ?? b.label }}</th><td>{{ b.burn === null ? 'no data' : b.burn }}</td></tr>
                }
              </tbody>
            </table>
          }
        } @else {
          <p class="msg" data-state="loading">Loading…</p>
        }
      </div>
    </div>
  `,
  styles: `
    :host {
      position: fixed; inset: 0; z-index: 100; display: grid; place-items: center;
      padding: 32px; box-sizing: border-box; background: color-mix(in srgb, var(--shade) 55%, transparent);
      animation: fade-in 140ms var(--ease);
    }
    button { font: inherit; color: inherit; cursor: default; }
    .dialog {
      display: flex; flex-direction: column; width: min(720px, 100%); max-height: 100%; overflow: hidden;
      background: var(--sidebar-bg); border: 1px solid var(--border); border-radius: 14px;
      box-shadow: 0 24px 64px color-mix(in srgb, var(--shade) 50%, transparent), 0 2px 8px color-mix(in srgb, var(--shade) 30%, transparent);
      outline: none; animation: pop-in 160ms var(--ease);
    }
    @keyframes fade-in { from { opacity: 0; } to { opacity: 1; } }
    @keyframes pop-in { from { opacity: 0; transform: scale(0.98); } to { opacity: 1; transform: none; } }
    .head { flex: none; display: flex; align-items: center; gap: 16px; min-height: 48px; padding: 0 10px 0 24px; user-select: none; -webkit-user-select: none; }
    .title { margin: 0; flex: 1; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .legend { display: flex; gap: 14px; margin: 0; padding: 0; list-style: none; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); }
    .legend li { display: flex; align-items: center; gap: 6px; }
    .sw { fill: none; stroke-linecap: round; }
    .sw.this { stroke: var(--text); stroke-width: 2.25; }
    .sw.last { stroke: var(--text-3); stroke-width: 1.5; stroke-dasharray: 1 3.5; }
    .sw.proj { stroke: var(--text-2); stroke-width: 1.5; stroke-dasharray: 5 3; }
    .close { flex: none; display: grid; place-items: center; width: 26px; height: 26px; padding: 0; border: none; border-radius: 6px; background: transparent; color: var(--text-2); }
    .close:hover { background: var(--hover); color: var(--text); }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .body { flex: 1; min-height: 0; overflow: auto; padding: 4px 24px 24px; }
    .msg { margin: 24px 0; color: var(--text-2); }
    .verdict { margin: 0 0 4px; display: flex; flex-wrap: wrap; align-items: baseline; gap: 4px 12px; --lvl: var(--text); }
    .verdict[data-level='warn'] { --lvl: var(--st-needs-you); }
    .verdict[data-level='crit'] { --lvl: var(--danger); }
    .verdict .pct { font-size: calc(22px * var(--text-scale, 1)); font-weight: 600; color: var(--lvl); font-variant-numeric: tabular-nums; }
    .verdict .vt { color: var(--text-2); }
    .note { margin: 0 0 4px; font-size: calc(12px * var(--text-scale, 1)); color: var(--danger); }
    .chart { display: block; width: 100%; height: auto; margin-top: 8px; overflow: visible; }
    .grid { stroke: var(--hairline); stroke-width: 1; }
    .grid.limit { stroke: var(--divider); stroke-dasharray: 2 3; }
    .axis { fill: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); font-variant-numeric: tabular-nums; }
    .today { stroke: var(--accent); stroke-width: 1; stroke-dasharray: 1 3; }
    .line { fill: none; stroke-linecap: round; stroke-linejoin: round; }
    .line.this { stroke: var(--text); stroke-width: 2.25; }
    .line.this[data-level='warn'] { stroke: var(--st-needs-you); }
    .line.this[data-level='crit'] { stroke: var(--danger); }
    .line.last { stroke: var(--text-3); stroke-width: 1.5; stroke-dasharray: 1 3.5; }
    .line.proj { stroke: var(--text-2); stroke-width: 1.5; stroke-dasharray: 5 3; }
    .sub { margin: 20px 0 8px; font-size: calc(12px * var(--text-scale, 1)); font-weight: 600; color: var(--text-3); text-transform: uppercase; letter-spacing: 0.06em; }
    .unit { text-transform: none; letter-spacing: 0; font-weight: 400; }
    .bars { display: flex; gap: 8px; margin: 0; padding: 0; list-style: none; }
    .day { flex: 1 1 0; min-width: 0; display: flex; flex-direction: column; align-items: center; gap: 4px; font-size: calc(12px * var(--text-scale, 1)); }
    .val { color: var(--text-2); font-variant-numeric: tabular-nums; white-space: nowrap; }
    .day.max .val { color: var(--text); font-weight: 600; }
    .track { position: relative; width: 100%; height: 72px; display: flex; align-items: flex-end; border-bottom: 1px solid var(--divider); }
    .fill { display: block; width: 100%; min-height: 0; border-radius: 3px 3px 0 0; background: var(--text-3); }
    .day.max .fill { background: var(--text); }
    .day.zero .fill { min-height: 2px; }
    .day.nodata .track { border: 1px dashed var(--divider); border-radius: 3px; }
    .day.nodata .val { color: var(--text-3); font-style: italic; }
    .dl { color: var(--text); }
    .partial { color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); white-space: nowrap; }
    .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }
    @media (prefers-reduced-motion: reduce) {
      :host, .dialog { animation: none; }
    }
  `,
})
export class UsageHistoryComponent implements AfterViewInit, OnDestroy {
  private readonly api = inject(HmuxApi);
  readonly close = output<void>();

  private readonly dialog = viewChild.required<ElementRef<HTMLElement>>('dialog');
  private readonly closeBtn = viewChild.required<ElementRef<HTMLButtonElement>>('closeBtn');

  readonly w = W;
  readonly h = H;
  readonly padLeft = 34;
  readonly padRight = 12;
  readonly padTop = 10;
  readonly padBottom = 20;

  readonly data = signal<UsageHistoryDto | null>(null);
  private unlisten: (() => void) | null = null;
  private gone = false;

  readonly chart = computed(() => {
    const d = this.data();
    return d && d.recording && (d.thisWeek || d.lastWeek) ? chartModel(d, W, H) : null;
  });
  readonly young = computed(() => {
    const d = this.data();
    return !d?.thisWeek || d.thisWeek.points.length < MIN_POINTS;
  });
  readonly verdict = computed(() => {
    const d = this.data();
    return d ? verdictText(d.verdict, latestPct(d), d.nowMs) : null;
  });
  readonly pctText = computed(() => {
    const p = latestPct(this.data()!);
    return p == null ? '' : `${Math.round(p)}% used`;
  });
  readonly summary = computed(() => {
    const d = this.data();
    return d ? summaryText(d, d.nowMs) : '';
  });
  readonly days = computed(() => {
    const w = this.data()?.thisWeek;
    return w ? dayLabels(w) : [];
  });
  private readonly maxBurn = computed(() => Math.max(0, ...this.days().map((b) => b.burn ?? 0)));
  readonly fiveHourNote = computed(() => {
    const p = this.data()?.fiveHourPct;
    return p != null && p >= CRIT_PCT ? `5-hour window is at ${Math.round(p)}%` : null;
  });
  readonly since = computed(() => {
    const d = this.data();
    const at = d?.recordingSinceMs;
    if (at == null || !d) return 'today';
    const a = new Date(at);
    const n = new Date(d.nowMs);
    return a.toDateString() === n.toDateString() ? 'today' : WEEKDAYS[a.getDay()];
  });

  constructor() {
    this.load();
    this.api.onUsageChanged(() => this.load()).then(
      (u) => (this.gone ? u() : (this.unlisten = u)),
      () => {},
    );
  }

  ngAfterViewInit(): void {
    this.dialog().nativeElement.focus();
  }

  ngOnDestroy(): void {
    this.gone = true;
    this.unlisten?.();
  }

  private load(): void {
    this.api.getUsageHistory(localDayBounds(Date.now())).then(
      (d) => !this.gone && this.data.set(d),
      () => {},
    );
  }

  barHeight(burn: number | null): number {
    const m = this.maxBurn();
    return burn && m > 0 ? Math.max(3, (burn / m) * 100) : 0;
  }

  onBackdrop(e: MouseEvent): void {
    if (e.target === e.currentTarget) this.close.emit();
  }

  /** Focus stays on the dialog: the close button is its only control. */
  trapTab(e: KeyboardEvent): void {
    if (e.key !== 'Tab') return;
    e.preventDefault();
    this.closeBtn().nativeElement.focus();
  }
}
