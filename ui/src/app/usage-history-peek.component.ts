import { ChangeDetectionStrategy, Component, inject, signal, computed, OnDestroy } from '@angular/core';
import { HmuxApi, type UsageHistoryDto } from './api.service';
import { latestPct, localDayBounds, chartModel, verdictText } from './usage-history';

const W = 280;
const H = 120;
const MIN_POINTS = 3;

/** Compact weekly curve and verdict, shown beside the usage card while the Week row is hovered. */
@Component({
  selector: 'hmx-usage-history-peek',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (data(); as d) {
      @if (chart(); as c) {
        <div class="verdict" [attr.data-level]="verdict()?.level">{{ verdict()?.text }}</div>
        <svg [attr.viewBox]="'0 0 ' + w + ' ' + h" role="img" [attr.aria-label]="verdict()?.text">
          @for (t of c.yTicks; track t.label) {
            <line class="grid" x1="34" [attr.x2]="w - 12" [attr.y1]="t.y" [attr.y2]="t.y" />
            <text class="axis" x="28" [attr.y]="t.y" text-anchor="end" dominant-baseline="middle">{{ t.label }}</text>
          }
          @if (c.todayX !== null) { <line class="today" [attr.x1]="c.todayX" [attr.x2]="c.todayX" y1="10" [attr.y2]="h - 20" /> }
          @if (c.lastPath) { <path class="line last" [attr.d]="c.lastPath" /> }
          @if (c.projectionPath) { <path class="line proj" [attr.d]="c.projectionPath" /> }
          @if (c.thisPath) { <path class="line this" [attr.d]="c.thisPath" /> }
        </svg>
        <div class="foot">This week solid · last week dotted · click for details</div>
      } @else {
        <div class="foot">{{ d.recording ? 'Not enough history yet; it fills in as you use Claude' : 'History is off' }}</div>
      }
    } @else {
      <div class="foot">Loading…</div>
    }
  `,
  styles: `
    :host { display: block; width: 300px; box-sizing: border-box; padding: 12px 14px; white-space: normal; }
    .verdict { color: var(--text); font-weight: 500; margin-bottom: 6px; --lvl: var(--text); }
    .verdict[data-level='warn'] { color: var(--st-needs-you); }
    .verdict[data-level='crit'] { color: var(--danger); }
    svg { display: block; width: 100%; height: auto; }
    .grid { stroke: var(--hairline); }
    .axis { fill: var(--text-3); font-size: 10px; }
    .today { stroke: var(--accent); stroke-dasharray: 1 3; }
    .line { fill: none; stroke-linecap: round; stroke-linejoin: round; }
    .line.this { stroke: var(--text); stroke-width: 2; }
    .line.last { stroke: var(--text-3); stroke-width: 1.5; stroke-dasharray: 1 3.5; }
    .line.proj { stroke: var(--text-2); stroke-width: 1.5; stroke-dasharray: 5 3; }
    .foot { margin-top: 6px; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
  `,
})
export class UsageHistoryPeekComponent implements OnDestroy {
  private readonly api = inject(HmuxApi, { optional: true });
  readonly w = W;
  readonly h = H;
  readonly data = signal<UsageHistoryDto | null>(null);
  private gone = false;
  readonly chart = computed(() => {
    const d = this.data();
    return d && d.recording && d.thisWeek && d.thisWeek.points.length >= MIN_POINTS ? chartModel(d, W, H) : null;
  });
  readonly verdict = computed(() => {
    const d = this.data();
    return d ? verdictText(d.verdict, latestPct(d), d.nowMs) : null;
  });

  constructor() {
    this.api?.getUsageHistory?.(localDayBounds(Date.now())).then(
      (d) => !this.gone && this.data.set(d),
      () => {},
    );
  }

  ngOnDestroy(): void {
    this.gone = true;
  }
}
