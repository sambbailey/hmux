import {
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  OnDestroy,
  computed,
  inject,
  input,
  signal,
} from '@angular/core';
import type { UsageDto } from './api.service';
import { gauges, hasUsage, isStale, staleFooter } from './usage';

/** How often the reset countdowns refresh while nothing else changes. */
const TICK_MS = 30_000;
/** Grace before a hover-opened card closes, so the pointer can cross to it. */
const LEAVE_MS = 160;
/** Ring geometry: 14px box, 2px stroke. */
const R = 6;
const CIRC = 2 * Math.PI * R;

/**
 * Title-bar Claude plan usage: a ring + percent per window (session, week)
 * in a pill styled like the ⌘K button. Hover or click opens a card with
 * bars and reset times; Esc or a click outside closes it. Hidden until any
 * usage was ever observed; dimmed when the data is over 6 h old.
 */
@Component({
  selector: 'hmx-usage-meter',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    '[class.hidden]': '!visible()',
    '(document:pointerdown)': 'onDocPointer($event)',
    '(document:keydown.escape)': 'close()',
    '(pointerenter)': 'onEnter()',
    '(pointerleave)': 'onLeave()',
  },
  template: `
    @if (visible()) {
      <button
        type="button"
        class="pill"
        [class.stale]="stale()"
        [class.open]="open()"
        aria-haspopup="dialog"
        [attr.aria-expanded]="open()"
        [attr.aria-label]="ariaLabel()"
        (click)="toggle()"
      >
        @for (g of gauges(); track g.key; let last = $last) {
          <span class="gauge" [attr.data-level]="g.level" [attr.data-key]="g.key">
            <svg class="ring" width="14" height="14" viewBox="0 0 14 14" aria-hidden="true">
              <circle class="track" cx="7" cy="7" r="${R}" />
              <circle
                class="fill"
                cx="7"
                cy="7"
                r="${R}"
                [attr.stroke-dasharray]="dash(g.pct)"
                transform="rotate(-90 7 7)"
              />
            </svg>
            <span class="pct">{{ g.pct }}%</span>
            <span class="label">{{ g.label }}</span>
          </span>
          @if (!last) {
            <span class="sep" aria-hidden="true"></span>
          }
        }
      </button>
      @if (open()) {
        <div class="card" role="dialog" aria-label="Claude plan usage">
          @for (g of gauges(); track g.key) {
            <div class="row" [attr.data-level]="g.level" [attr.data-key]="g.key">
              <div class="row-head">
                <span class="title">{{ g.title }}</span>
                <span class="row-pct">{{ g.pct }}%</span>
              </div>
              <div class="bar" aria-hidden="true"><div class="bar-fill" [style.width.%]="g.pct"></div></div>
              @if (g.resets) {
                <div class="resets">{{ g.resets }}</div>
              }
            </div>
          }
          @if (footer(); as f) {
            <div class="footer">{{ f }}</div>
          }
        </div>
      }
    }
  `,
  styles: `
    :host { position: relative; display: flex; flex: none; align-items: center; height: 100%; }
    :host(.hidden) { display: none; }
    .pill {
      flex: none; display: flex; align-items: center; gap: 10px; height: 30px; padding: 0 10px; box-sizing: border-box;
      font: inherit; border: 1px solid var(--border); border-radius: 8px; background: transparent; color: var(--text-3);
      cursor: default; transition: border-color 120ms var(--ease), opacity 120ms var(--ease);
    }
    .pill:hover, .pill.open { border-color: #3a3a40; }
    .pill:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .pill.stale { opacity: 0.55; }
    .pill.stale:hover, .pill.stale.open { opacity: 0.85; }
    .gauge { display: flex; align-items: center; gap: 6px; font-size: 12px; line-height: 1; }
    .ring { flex: none; display: block; }
    .track { fill: none; stroke: #26262b; stroke-width: 2; }
    .fill { fill: none; stroke: var(--lvl); stroke-width: 2; stroke-linecap: round; transition: stroke-dasharray 300ms var(--ease); }
    [data-level] { --lvl: #ededef; }
    [data-level='warn'] { --lvl: #f5a524; }
    [data-level='crit'] { --lvl: #ef6a6f; }
    .pct { color: var(--text); font-variant-numeric: tabular-nums; }
    .gauge[data-level='warn'] .pct, .gauge[data-level='crit'] .pct { color: var(--lvl); }
    .label { color: var(--text-3); }
    .sep { flex: none; width: 1px; height: 14px; background: var(--border); }
    @media (max-width: 900px) {
      .label { display: none; }
      .pill { gap: 8px; }
    }

    .card {
      position: absolute; z-index: 30; top: calc(100% - 6px); right: 0; width: 248px; box-sizing: border-box;
      padding: 12px 14px; display: flex; flex-direction: column; gap: 14px;
      background: #111113; border: 1px solid var(--border); border-radius: 10px;
      box-shadow: var(--shadow-pop, 0 12px 32px rgba(0, 0, 0, 0.5)); animation: pop 140ms var(--ease);
      cursor: default; user-select: none; -webkit-user-select: none;
    }
    @keyframes pop { from { opacity: 0; transform: translateY(-4px); } }
    .row { display: flex; flex-direction: column; gap: 7px; }
    .row-head { display: flex; align-items: baseline; justify-content: space-between; gap: 12px; font-size: 12.5px; }
    .title { color: var(--text); font-weight: 500; }
    .row-pct { color: var(--text-2); font-variant-numeric: tabular-nums; }
    .row[data-level='warn'] .row-pct, .row[data-level='crit'] .row-pct { color: var(--lvl); }
    .bar { height: 4px; border-radius: 2px; background: #26262b; overflow: hidden; }
    .bar-fill { height: 100%; border-radius: 2px; background: var(--lvl); min-width: 0; }
    .row[data-level='ok'] .bar-fill { background: #a1a1a8; }
    .resets { font-size: 11.5px; color: var(--text-3); font-variant-numeric: tabular-nums; }
    .footer { margin-top: -2px; padding-top: 10px; border-top: 1px solid var(--hairline, #1c1c20); font-size: 11.5px; color: var(--text-3); }
  `,
})
export class UsageMeterComponent implements OnDestroy {
  readonly usage = input<UsageDto | null>(null);
  /** Fixed clock (tests); null follows the wall clock. */
  readonly now = input<number | null>(null);

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly clock = signal(Date.now());
  private readonly ticker = setInterval(() => this.clock.set(Date.now()), TICK_MS);
  private leaveTimer: ReturnType<typeof setTimeout> | null = null;
  /** Opened by a click (stays until dismissed) rather than by hover. */
  private pinned = false;

  readonly open = signal(false);
  private readonly t = computed(() => this.now() ?? this.clock());
  readonly visible = computed(() => hasUsage(this.usage()));
  readonly gauges = computed(() => gauges(this.usage(), this.t()));
  readonly stale = computed(() => {
    const u = this.usage();
    return !!u && isStale(u, this.t());
  });
  readonly footer = computed(() => {
    const u = this.usage();
    return u ? staleFooter(u, this.t()) : null;
  });
  readonly ariaLabel = computed(() => {
    const parts = this.gauges().map((g) => g.aria);
    const f = this.footer();
    return `Claude plan usage. ${parts.join('. ')}${f ? `. ${f}` : ''}`;
  });

  dash(pct: number): string {
    const len = (CIRC * pct) / 100;
    return `${len.toFixed(2)} ${CIRC.toFixed(2)}`;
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
    if (!this.open()) this.show();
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
    clearInterval(this.ticker);
    this.clearLeave();
  }

  private show(): void {
    this.clock.set(Date.now());
    this.open.set(true);
  }

  private clearLeave(): void {
    if (this.leaveTimer) clearTimeout(this.leaveTimer);
    this.leaveTimer = null;
  }
}
