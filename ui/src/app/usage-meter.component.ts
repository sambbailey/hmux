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
import { AGENT_IDS } from './agent-setup.service';
import { HmuxApi, type AgentId, type AgentLimitsDto, type UsageDto, type UsageHistoryDto, type UsageStatusDto } from './api.service';
import { BRAND_ICONS } from './brand-icons';
import { GaugeRingComponent } from './gauge-ring.component';
import { HARNESSES, type HarnessId } from './harness';
import { UsageHistoryPeekComponent } from './usage-history-peek.component';
import { type Forecast, forecast, freshnessFooter, type Gauge, gauges, isStale, limitGauges, limitsFooter, WEEK_WINDOW_MS } from './usage';

/** How often the reset countdowns refresh while nothing else changes. */
const TICK_MS = 30_000;
/** An agent whose plan the meter knows, and what it says about it. */
interface Plan {
  id: 'claude' | AgentLimitsDto['agent'];
  name: string;
  icon: string;
  plan: string | null;
  gauges: Gauge[];
}
/** Grace before a hover-opened card closes, so the pointer can cross to it. */
const LEAVE_MS = 160;

/**
 * Title-bar plan usage of the open tab's agent (Claude's over a terminal): its
 * icon, then a ring + percent per window (session, week, month) in a pill
 * styled like the ⌘K button. The card ends with a line per other agent.
 * Forecasts and history are Claude's only. Hover or click opens a card with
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
        @if (every()) {
          @for (p of accounts(); track p.id; let last = $last) {
            @let g = p.gauges[0];
            @let out = p.id === 'claude' ? sessionOut() : null;
            <span class="gauge top" [class.runs-out]="out" [attr.data-level]="g.level" [attr.data-account]="p.id" [title]="p.name">
              <svg class="ic" [attr.data-agent]="p.id" width="14" height="14" viewBox="0 0 24 24" aria-hidden="true"><path [attr.d]="p.icon" fill="currentColor" fill-rule="evenodd" /></svg>
              <hmx-gauge-ring [pct]="g.pct" />
              <span class="pct">{{ g.pct }}%</span>
              @if (out) { <span class="out" [attr.data-early]="forecasts()['session']?.level">out {{ out }}</span> }
            </span>
            @if (!last) { <span class="sep" aria-hidden="true"></span> }
          }
        } @else {
          <svg class="ic" [attr.data-agent]="shown()!.id" width="14" height="14" viewBox="0 0 24 24" aria-hidden="true"><path [attr.d]="shown()!.icon" fill="currentColor" fill-rule="evenodd" /></svg>
          @for (g of gauges(); track g.key; let last = $last) {
            <span class="gauge" [class.top]="g.key === topKey()" [class.runs-out]="g.key === 'session' && sessionOut()" [attr.data-level]="g.level" [attr.data-key]="g.key">
              <hmx-gauge-ring [pct]="g.pct" />
              <span class="pct">{{ g.pct }}%</span>
              @if (g.key === 'session' && sessionOut(); as at) {
                <span class="out" [attr.data-early]="forecasts()['session']?.level">out {{ at }}</span>
              } @else {
                <span class="label">{{ g.label }}</span>
              }
            </span>
            @if (!last) {
              <span class="sep" aria-hidden="true"></span>
            }
          }
        }
      </button>
      @if (open()) {
        <div class="hmx-pop card" role="dialog" [attr.aria-label]="cardLabel()">
          @if (every() && remote()) { <div class="hmx-pop-muted">This Mac</div> }
          @for (p of accounts(); track p.id) {
            <div class="account" [attr.data-account]="p.id">
              <div class="head">
                <svg class="ic" [attr.data-agent]="p.id" width="14" height="14" viewBox="0 0 24 24" aria-hidden="true"><path [attr.d]="p.icon" fill="currentColor" fill-rule="evenodd" /></svg>
                <span class="title">{{ p.name }}</span>
                @if (agentsOf(p); as n) { <span class="hmx-pop-muted">{{ n }}</span> }
                @if (p.plan; as name) {
                  <span class="plan hmx-pop-muted">{{ name }}</span>
                }
              </div>
              @for (g of p.gauges; track g.key) {
                @let fc = forecastOf(p, g);
                @let past = g.key === 'week' && p.id === 'claude';
                <div
                  class="row"
                  [class.hoverable]="past"
                  [attr.data-level]="g.level"
                  [attr.data-key]="g.key"
                  [attr.tabindex]="past ? 0 : null"
                  [attr.role]="past ? 'button' : null"
                  [attr.aria-label]="past ? 'Weekly usage history' : null"
                  (pointerenter)="past && peekOn($event)"
                  (pointerleave)="past && peekLater()"
                  (focus)="past && peekOn($event)"
                  (blur)="past && peek.set(false)"
                  (click)="past && openHistory()"
                  (keydown.enter)="past && openHistory()"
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
            </div>
          }
          @if (peek()) {
            <div class="peek-wrap" [style.top.px]="peekTop()" (pointerenter)="clearPeek()" (pointerleave)="peek.set(false)">
              <hmx-usage-history-peek class="hmx-pop" />
            </div>
          }
          @if (others().length) {
            <div class="others">
              <div class="hmx-pop-muted">Other agents</div>
              @for (o of others(); track o.id) {
                <div class="other" [attr.data-other]="o.id">
                  <svg class="ic" [attr.data-agent]="o.id" width="14" height="14" viewBox="0 0 24 24" aria-hidden="true"><path [attr.d]="o.icon" fill="currentColor" fill-rule="evenodd" /></svg>
                  <span class="other-name">{{ o.name }}</span>
                  <span class="other-use">
                    @for (g of o.gauges; track g.key; let last = $last) {
                      <span [class.warn]="g.level === 'warn'" [class.crit]="g.level === 'crit'">{{ g.pct }}% {{ g.label }}</span>{{ last ? '' : ' · ' }}
                    }
                  </span>
                </div>
              }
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
    .ic { flex: none; display: block; color: var(--text-2); }
    .ic[data-agent='claude'] { color: var(--brand-claude); }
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
      position: absolute; top: calc(100% - 6px); right: 0; width: 284px;
      padding: 12px 14px; display: flex; flex-direction: column; gap: 14px;
      white-space: normal; /* the title bar is nowrap; the card's text must wrap */
    }
    .account { display: flex; flex-direction: column; gap: 14px; }
    .account + .account { padding-top: 14px; border-top: 1px solid var(--hairline); }
    .head, .other { display: flex; align-items: center; gap: 8px; }
    .plan, .other-use { margin-left: auto; }
    .others { display: flex; flex-direction: column; gap: 9px; padding-top: 10px; border-top: 1px solid var(--hairline); }
    .other { color: var(--text-2); font-variant-numeric: tabular-nums; white-space: nowrap; }
    .other-use .warn { color: var(--st-needs-you); }
    .other-use .crit { color: var(--danger); }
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
  /** The added agents: the only ones listed beside the open tab's. */
  readonly added = input<readonly AgentId[]>(AGENT_IDS);
  /** The Codex and Grok Build accounts, as far as known. */
  readonly limits = input<AgentLimitsDto[]>([]);
  /** Whose tab is open; null is Claude, and any tab without limits of its own to show. */
  readonly agent = input<HarnessId | null>(null);
  /** On Overview: how many of this Mac's agents use each account. One figure per account then, not the open tab's. */
  readonly every = input<Partial<Record<HarnessId | 'claude', number>> | null>(null);
  /** A remote is connected: say whose accounts these are. */
  readonly remote = input(false);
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
    // Another tab's agent: an old refusal was not about it.
    effect(() => {
      this.agent();
      untracked(() => this.refreshNote.set(null));
    });
    // Each new reading moves the forecast; so may a while without one, so look again on opening.
    effect(() => {
      this.usage();
      this.open();
      untracked(() => this.loadForecast());
    });
  }
  private readonly t = computed(() => this.now() ?? this.clock());
  /** Every agent with something to show. */
  private readonly plans = computed<Plan[]>(() => {
    const t = this.t();
    const claude: Plan = { id: 'claude', name: 'Claude', icon: BRAND_ICONS.claude.path, plan: null, gauges: gauges(this.usage(), t) };
    const rest = this.limits().map((l): Plan => {
      const h = HARNESSES[l.agent];
      return { id: l.agent, name: h.label, icon: h.icon, plan: l.plan, gauges: limitGauges(l, t) };
    });
    return [claude, ...rest].filter((p) => p.gauges.length);
  });
  /** The open tab's. */
  readonly shown = computed(() => this.plans().find((p) => p.id === (this.agent() ?? 'claude')) ?? null);
  readonly others = computed(() => (this.every() ? [] : this.plans().filter((p) => p !== this.shown() && this.added().some((id) => id === p.id))));
  /** What the card describes: the open tab's, or on Overview Claude's and each other one in use here. */
  protected readonly accounts = computed<Plan[]>(() => {
    const every = this.every();
    const shown = this.shown();
    if (every) return this.plans().filter((p) => p.id === 'claude' || every[p.id]);
    return shown ? [shown] : [];
  });
  readonly visible = computed(() => this.accounts().length > 0);
  protected readonly cardLabel = computed(() => (this.every() ? 'Plan usage per account' : `${this.shown()?.name} plan usage`));
  readonly gauges = computed(() => this.shown()?.gauges ?? []);
  /** The open tab's Codex or Grok Build reading; null in Claude's. */
  private readonly limit = computed(() => this.limits().find((l) => l.agent === this.agent()) ?? null);
  private readonly verdicts = signal<UsageHistoryDto | null>(null);
  readonly forecasts = computed<Record<string, Forecast | null>>(() => {
    if (this.agent()) return { session: null, week: null };
    const d = this.stale() ? null : this.verdicts();
    const used = (key: string) => this.gauges().find((g) => g.key === key)?.pct;
    // A history loaded before the account lost its 5-hour limit can still forecast it.
    const session = this.usage()?.fiveHour ? forecast(d?.sessionVerdict, this.t(), used('session')) : null;
    return { session, week: forecast(d?.verdict, this.t(), used('week'), WEEK_WINDOW_MS) };
  });
  /** When the session runs out, if that is before its reset. */
  readonly sessionOut = computed(() => this.forecasts()['session']?.out ?? null);
  /** The one kept when the title bar is narrow: a session about to run out, else the fuller gauge. */
  readonly topKey = computed(() => {
    if (this.sessionOut()) return 'session';
    const gs = this.gauges();
    return gs.length ? gs.reduce((m, g) => (g.pct > m.pct ? g : m)).key : null;
  });
  readonly stale = computed(() => {
    const u = this.agent() ? this.limit() : this.usage();
    return !!u && isStale(u, this.t());
  });
  readonly footer = computed(() => {
    const l = this.limit() ?? (this.every() && !this.usage() ? this.limits().find((x) => x.agent === this.accounts()[0]?.id) : null);
    if (l) return limitsFooter(l, this.t());
    const u = this.usage();
    return u ? freshnessFooter(u, this.status(), this.t()) : null;
  });
  readonly ariaLabel = computed(() => {
    const parts = this.accounts().map((p) => `${p.name} plan usage. ${p.gauges.map((g) => [g.aria, this.forecastOf(p, g)?.text].filter(Boolean).join(', ')).join('. ')}`);
    const f = this.footer();
    return `${parts.join('. ')}${f ? `. ${f}` : ''}`;
  });

  /** Claude's only. */
  protected forecastOf(p: Plan, g: Gauge): Forecast | null {
    return p.id === 'claude' ? (this.forecasts()[g.key] ?? null) : null;
  }

  protected agentsOf(p: Plan): string | null {
    const n = this.every()?.[p.id];
    return n ? `${n} agent${n === 1 ? '' : 's'}` : null;
  }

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
      const api = this.api;
      const ids = this.accounts().map((p) => p.id);
      const asked = await Promise.allSettled(ids.map((id) => (id === 'claude' ? api.refreshUsage() : api.refreshAgentLimits(id))));
      const refused = asked.find((r) => r.status === 'rejected');
      if (refused) throw refused.reason;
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
