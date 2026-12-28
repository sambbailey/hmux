import {
  ChangeDetectionStrategy,
  Component,
  DestroyRef,
  ElementRef,
  OnDestroy,
  computed,
  effect,
  inject,
  input,
  output,
  signal,
  untracked,
} from '@angular/core';
import { HmuxApi, type UsageDto, type UsageHistoryDto, type UsageStatusDto } from './api.service';
import { GaugeRingComponent } from './gauge-ring.component';
import { UsageHistoryPeekComponent } from './usage-history-peek.component';
import { type Forecast, forecast, freshnessFooter, type Gauge, gauges, hasUsage, isStale, WEEK_WINDOW_MS } from './usage';

/** How often the reset countdowns refresh while nothing else changes. */
const TICK_MS = 30_000;
/** Grace before a hover-opened card closes, so the pointer can cross to it. */
const LEAVE_MS = 160;

/**
 * Title-bar Claude plan usage: a ring + percent per window (session, week)
 * in a pill styled like the ⌘K button. Hover or click opens a card with
 * bars, where each is heading and reset times; the pill itself says when the
 * session will run out before its reset. Esc or a click outside closes it. Hidden until any
 * usage was ever observed; dimmed when the data is over 6 h old.
 */
@Component({
  selector: 'hmx-usage-meter',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GaugeRingComponent, UsageHistoryPeekComponent],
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
        class="hmx-pill pill"
        [class.stale]="stale()"
        [class.open]="open()"
        aria-haspopup="dialog"
        [attr.aria-expanded]="open()"
        [attr.aria-label]="ariaLabel()"
        (click)="toggle()"
      >
        @for (g of gauges(); track g.key; let last = $last) {
          <span class="gauge" [class.top]="g.key === topKey()" [class.runs-out]="g.key === 'session' && sessionOut()" [attr.data-level]="g.level" [attr.data-key]="g.key">
            <hmx-gauge-ring [pct]="g.pct" />
            <span class="pct">{{ g.pct }}%</span>
            @if (g.key === 'session' && sessionOut(); as at) {
              <span class="out" [attr.data-early]="forecasts().session?.level">out {{ at }}</span>
            } @else {
              <span class="label">{{ g.label }}</span>
            }
          </span>
          @if (!last) {
            <span class="sep" aria-hidden="true"></span>
          }
        }
      </button>
      @if (open()) {
        <div class="hmx-pop card" role="dialog" aria-label="Claude plan usage">
          @for (g of gauges(); track g.key) {
            @let fc = forecasts()[g.key];
            <div
              class="row"
              [class.hoverable]="g.key === 'week'"
              [attr.data-level]="g.level"
              [attr.data-key]="g.key"
              [attr.tabindex]="g.key === 'week' ? 0 : null"
              [attr.role]="g.key === 'week' ? 'button' : null"
              [attr.aria-label]="g.key === 'week' ? 'Weekly usage history' : null"
              (pointerenter)="g.key === 'week' && peekOn($event)"
              (pointerleave)="g.key === 'week' && peekLater()"
              (focus)="g.key === 'week' && peekOn($event)"
              (blur)="g.key === 'week' && peek.set(false)"
              (click)="g.key === 'week' && openHistory()"
              (keydown.enter)="g.key === 'week' && openHistory()"
            >
              <div class="row-head">
                <span class="title">{{ g.title }}</span>
                <span class="row-pct">{{ g.pct }}%</span>
              </div>
              <div class="bar" aria-hidden="true">
                @if (fc && fc.pct > g.pct) {
                  <div class="bar-ahead" [class.warn]="fc.level === 'warn'" [class.crit]="fc.level === 'crit'" [style.width.%]="fc.pct"></div>
                }
                <div class="bar-fill" [style.width.%]="g.pct"></div>
              </div>
              @if (fc) {
                <div class="forecast hmx-pop-muted" [class.warn]="fc.level === 'warn'" [class.crit]="fc.level === 'crit'">{{ fc.text }}</div>
              }
              @if (g.resets) {
                <div class="resets hmx-pop-muted">{{ g.resets }}</div>
              }
            </div>
          }
          @if (peek()) {
            <div class="peek-wrap" [style.top.px]="peekTop()" (pointerenter)="clearPeek()" (pointerleave)="peek.set(false)">
              <hmx-usage-history-peek class="hmx-pop" />
            </div>
          }
          @if (footer(); as f) {
            <div class="footer hmx-pop-muted">
              <span class="fresh">{{ f }}</span>
              <button
                type="button"
                class="refresh"
                aria-label="Check usage now"
                title="Check usage now"
                [disabled]="refreshing()"
                (click)="refresh()"
              >↻</button>
            </div>
            @if (refreshNote(); as n) {
              <div class="refresh-note hmx-pop-muted">{{ n }}</div>
            }
          }
        </div>
      }
    }
  `,
  styles: `
    :host { position: relative; display: flex; flex: none; align-items: center; height: 100%; }
    :host(.hidden) { display: none; }
    .pill.stale { opacity: 0.55; }
    .pill.stale:hover, .pill.stale.open { opacity: 0.85; }
    .gauge { display: flex; align-items: center; gap: 6px; }
    [data-level] { --lvl: var(--text); }
    [data-level='warn'] { --lvl: var(--st-needs-you); }
    [data-level='crit'] { --lvl: var(--danger); }
    .pct { color: var(--text); font-variant-numeric: tabular-nums; }
    .gauge[data-level='warn'] .pct, .gauge[data-level='crit'] .pct { color: var(--lvl); }
    .label { color: var(--text-3); }
    .out { color: var(--text-2); font-variant-numeric: tabular-nums; }
    .out[data-early='warn'] { color: var(--st-needs-you); }
    .out[data-early='crit'] { color: var(--danger); }
    .runs-out hmx-gauge-ring { --lvl: var(--danger); }
    .sep { flex: none; width: 1px; height: 14px; background: var(--border); }
    /* Narrow title bar (container on .chrome): drop the words, then show only the higher gauge. */
    @container chrome (max-width: 1280px) {
      .label { display: none; }
      .pill { gap: 8px; }
    }
    @container chrome (max-width: 960px) {
      .gauge:not(.top), .sep { display: none; }
    }

    /* Look: .hmx-pop (styles.css), shared with the model picker. */
    .card {
      position: absolute; top: calc(100% - 6px); right: 0; width: 248px;
      padding: 12px 14px; display: flex; flex-direction: column; gap: 14px;
      white-space: normal; /* the title bar is nowrap; the card's text must wrap */
    }
    .row { display: flex; flex-direction: column; gap: 7px; }
    .row-head { display: flex; align-items: baseline; justify-content: space-between; gap: 12px; font-size: calc(12.5px * var(--text-scale, 1)); }
    .title { color: var(--text); font-weight: 500; }
    .row-pct { color: var(--text-2); font-variant-numeric: tabular-nums; }
    .row[data-level='warn'] .row-pct, .row[data-level='crit'] .row-pct { color: var(--lvl); }
    .bar { position: relative; height: 4px; border-radius: 2px; background: var(--divider); overflow: hidden; }
    .bar-fill { position: relative; height: 100%; border-radius: 2px; background: var(--lvl); min-width: 0; }
    .row[data-level='ok'] .bar-fill { background: var(--text-2); }
    /* Where it is heading: the same bar, faded, on ahead of the fill. */
    .bar-ahead { position: absolute; inset: 0 auto 0 0; border-radius: 2px; background: var(--lvl); opacity: 0.38; }
    .row[data-level='ok'] .bar-ahead { background: var(--text-2); }
    .row .bar-ahead.warn { background: var(--st-needs-you); }
    .row .bar-ahead.crit { background: var(--danger); }
    .forecast { color: var(--text-2); font-variant-numeric: tabular-nums; }
    .forecast.warn { color: var(--st-needs-you); }
    .forecast.crit { color: var(--danger); }
    .forecast + .resets { margin-top: -5px; }
    .resets { font-variant-numeric: tabular-nums; }
    .footer { margin-top: -2px; padding-top: 10px; border-top: 1px solid var(--hairline); display: flex; align-items: center; justify-content: space-between; gap: 8px; }
    .fresh { min-width: 0; overflow-wrap: anywhere; }
    .row.hoverable { cursor: pointer; border-radius: 6px; margin: -4px -6px; padding: 4px 6px; outline: none; }
    .row.hoverable:hover, .row.hoverable:focus-visible { background: var(--hover); }
    .row.hoverable:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .peek-wrap { position: absolute; top: 0; right: 100%; padding-right: 8px; }
    .refresh { flex: none; border: 0; background: none; color: var(--text-3); font: inherit; cursor: pointer; padding: 0 2px; border-radius: 4px; }
    .refresh:hover:not(:disabled) { color: var(--text); }
    .refresh:disabled { opacity: 0.4; cursor: default; }
    .refresh-note { margin-top: -8px; }
  `,
})
export class UsageMeterComponent implements OnDestroy {
  readonly usage = input<UsageDto | null>(null);
  /** Fixed clock (tests); null follows the wall clock. */
  readonly now = input<number | null>(null);
  /** Poll state ("next check in 4m" while backing off). */
  readonly status = input<UsageStatusDto | null>(null);
  /** The popover's History link: open the usage history view. */
  readonly history = output<void>();

  private readonly api = inject(HmuxApi, { optional: true });
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly clock = signal(Date.now());
  private readonly ticker = setInterval(() => this.clock.set(Date.now()), TICK_MS);
  private leaveTimer: ReturnType<typeof setTimeout> | null = null;
  /** Opened by a click (stays until dismissed) rather than by hover. */
  private pinned = false;

  readonly open = signal(false);
  /** The weekly history flyout beside the card (Week row hovered or focused). */
  readonly peek = signal(false);
  readonly peekTop = signal(0);
  private peekTimer: ReturnType<typeof setTimeout> | null = null;
  readonly refreshing = signal(false);
  /** Why the last ↻ was refused ("next check in 20s"), until the next try. */
  readonly refreshNote = signal<string | null>(null);

  constructor() {
    // An open card counts as foreground for polling.
    effect(() => {
      const open = this.open();
      untracked(() => void this.api?.setUsageCardOpen(open)?.catch(() => {}));
    });
    // The backend may be new: say it again.
    const resync = this.api?.onResync?.(() => void this.api?.setUsageCardOpen(this.open())?.catch(() => {}));
    inject(DestroyRef).onDestroy(() => void resync?.then((un) => un()));
    // Each new reading moves the forecast; so may a while without one, so look again on opening.
    effect(() => {
      this.usage();
      this.open();
      untracked(() => this.loadForecast());
    });
  }
  private readonly t = computed(() => this.now() ?? this.clock());
  readonly visible = computed(() => hasUsage(this.usage()));
  readonly gauges = computed(() => gauges(this.usage(), this.t()));
  private readonly verdicts = signal<UsageHistoryDto | null>(null);
  readonly forecasts = computed<Record<Gauge['key'], Forecast | null>>(() => {
    const d = this.stale() ? null : this.verdicts();
    const used = (key: Gauge['key']) => this.gauges().find((g) => g.key === key)?.pct;
    return { session: forecast(d?.sessionVerdict, this.t(), used('session')), week: forecast(d?.verdict, this.t(), used('week'), WEEK_WINDOW_MS) };
  });
  /** When the session runs out, if that is before its reset. */
  readonly sessionOut = computed(() => this.forecasts().session?.out ?? null);
  /** The one kept when the title bar is narrow: a session about to run out, else the fuller gauge. */
  readonly topKey = computed(() => {
    if (this.sessionOut()) return 'session';
    const gs = this.gauges();
    return gs.length ? gs.reduce((m, g) => (g.pct > m.pct ? g : m)).key : null;
  });
  readonly stale = computed(() => {
    const u = this.usage();
    return !!u && isStale(u, this.t());
  });
  readonly footer = computed(() => {
    const u = this.usage();
    return u ? freshnessFooter(u, this.status(), this.t()) : null;
  });
  readonly ariaLabel = computed(() => {
    const parts = this.gauges().map((g) => [g.aria, this.forecasts()[g.key]?.text].filter(Boolean).join(', '));
    const f = this.footer();
    return `Claude plan usage. ${parts.join('. ')}${f ? `. ${f}` : ''}`;
  });

  private loads = 0;
  private loadForecast(): void {
    const n = ++this.loads;
    // Only the verdicts are read: no day bounds.
    this.api?.getUsageHistory?.([])?.then(
      (d) => n === this.loads && this.verdicts.set(d),
      () => {},
    );
  }

  async refresh(): Promise<void> {
    if (!this.api) return;
    this.refreshing.set(true);
    this.refreshNote.set(null);
    try {
      await this.api.refreshUsage();
    } catch (e) {
      this.refreshNote.set(String(e));
    } finally {
      this.refreshing.set(false);
    }
  }

  peekOn(e: Event): void {
    // Level with the Week row (the card is its offset parent).
    this.peekTop.set((e.currentTarget as HTMLElement).offsetTop);
    this.clearPeek();
    this.peek.set(true);
  }

  /** Leaving the row: close after a beat, so the pointer can cross to the flyout. */
  peekLater(): void {
    this.clearPeek();
    this.peekTimer = setTimeout(() => this.peek.set(false), LEAVE_MS);
  }

  clearPeek(): void {
    if (this.peekTimer) clearTimeout(this.peekTimer);
    this.peekTimer = null;
  }

  openHistory(): void {
    this.close();
    this.history.emit();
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
    this.clearPeek();
    this.peek.set(false);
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
    this.loads++;
    this.clearLeave();
    this.clearPeek();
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
