import { ChangeDetectionStrategy, Component, input, output } from '@angular/core';

/**
 * A ticket tab's top bar, the Git view's bar for tickets (ticket-topbar mock
 * A): status dot, T-n, title, state word, the state's actions (projected,
 * `.hmx-gbtn`), then close. One bar for every ticket state.
 */
@Component({
  selector: 'hmx-ticket-bar',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (dot(); as d) { <span class="dot" [attr.data-status]="d" aria-hidden="true"></span> }
    @if (label()) { <span class="tid mono">{{ label() }}</span> }
    @if (title()) { <span class="tt" [title]="title()">{{ title() }}</span> }
    @if (state()) { <span class="st">{{ title() ? '· ' : '' }}{{ state() }}</span> }
    <span class="sp"></span>
    <span class="acts"><ng-content /></span>
    <button type="button" class="x" aria-label="Close ticket" title="Close (Esc)" (click)="closed.emit()">
      <svg aria-hidden="true" width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M3 3l6 6M9 3l-6 6"/></svg>
    </button>
  `,
  styles: `
    :host { flex: none; display: flex; align-items: center; gap: 8px; height: 44px; padding: 0 12px 0 16px; border-bottom: 1px solid var(--hairline); min-width: 0; }
    .dot { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-idle); }
    .dot[data-status='running'] { background: var(--st-running); }
    .dot[data-status='needs_you'] { background: var(--st-needs-you); }
    .dot[data-status='done'] { background: var(--st-done); }
    .dot[data-status='limited'] { box-sizing: border-box; width: 7px; height: 7px; background: transparent; border: 1.5px solid var(--text-3); }
    .dot[data-status='checks'] { background: var(--st-running); animation: pulse 1.8s ease-in-out infinite; }
    @keyframes pulse { 50% { opacity: 0.3; } }
    @media (prefers-reduced-motion: reduce) { .dot[data-status='checks'] { animation: none; } }
    .tid { flex: none; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .tt { min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; font-weight: 600; font-size: calc(13px * var(--text-scale, 1)); color: var(--text); }
    .st { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); white-space: nowrap; }
    .sp { flex: 1 0 0; }
    .acts { flex: none; display: flex; align-items: center; gap: 8px; }
    .acts:empty { display: none; }
    .x { flex: none; display: grid; place-items: center; width: 28px; height: 28px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); cursor: default; }
    .x:hover { background: var(--hover); color: var(--text); }
    .x:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
  `,
})
export class TicketBarComponent {
  /** `T-90` (empty: not a ticket yet), or `T-90.1` for a sub-task. */
  readonly label = input.required<string>();
  /** Empty when the page itself shows the title. */
  readonly title = input('');
  /** The state in words (Done, In progress, Draft…); empty hides it. */
  readonly state = input('');
  /** A status token name (running, needs_you, done, idle), or `limited` (hollow) or `checks` (pulsing); null hides the dot. */
  readonly dot = input<string | null>(null);
  readonly closed = output<void>();
}
