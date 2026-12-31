import { ChangeDetectionStrategy, Component, computed, input, output } from '@angular/core';
import { BoardConfirmDto, TicketState } from '../api.service';

const VERB: Record<BoardConfirmDto['action'], string> = {
  start: 'start',
  resume: 'resume',
  move: 'move',
  send_back: 'send back',
  approve: 'approve and merge',
  reset: 'reset',
  delete: 'delete',
  // Schedules only.
  create: 'add',
  update: 'change',
  run: 'run',
};

const COLUMN: Partial<Record<TicketState, string>> = { backlog: 'Backlog', in_progress: 'In Progress', review: 'Review' };

/**
 * Claude (in this chat tab) wants to change the board: Allow or Deny. Same
 * head row and spacing as the question card. Enter allows and Escape denies,
 * only while the card has focus. All text is interpolated, never HTML.
 */
@Component({
  selector: 'hmx-board-confirm-card',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="q" role="group" [attr.aria-label]="title()" tabindex="-1" (keydown)="onKey($event)">
      <div class="q-head">
        <svg class="q-icon" viewBox="0 0 16 16" aria-hidden="true"><rect x="2.5" y="2.5" width="11" height="11" rx="2" /><path d="M5.5 6h5M5.5 8.5h3" /></svg>
        <span class="q-head-title">{{ title() }}</span>
        <span class="q-status">Waiting for you</span>
      </div>
      <div class="q-body">
        <!-- A schedule has no title of its own: the head names it. -->
        @if (confirm().ticketTitle) {
          <div class="q-msg">
            <span class="t-id">{{ label() }}</span> · {{ confirm().ticketTitle }}
            @if (target(); as to) {
              <span class="to">to {{ to }}</span>
            }
          </div>
        }
        @if (confirm().notes; as notes) {
          <blockquote class="notes">{{ notes }}</blockquote>
        }
        @if (error()) {
          <div class="err" role="alert">{{ error() }}</div>
        }
      </div>
      <div class="q-actions">
        <button type="button" class="act ok" [class.danger]="danger()" (click)="decide.emit(true)">Allow</button>
        <button type="button" class="act skip" (click)="decide.emit(false)">Deny</button>
      </div>
    </div>
  `,
  styles: `
    :host { display: block; width: 100%; box-sizing: border-box; margin-bottom: 8px; }
    .q {
      display: flex; flex-direction: column; border-radius: 8px; overflow: hidden;
      background: var(--pop-bg); border: 1px solid var(--field-border); animation: fade-in 160ms var(--ease);
    }
    .q:focus { outline: none; }
    .q:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .q-head {
      display: flex; align-items: center; gap: 8px; min-height: 32px; padding: 0 12px;
      background: var(--surface); border-bottom: 1px solid var(--hairline);
    }
    .q-icon { flex: none; width: 13px; height: 13px; fill: none; stroke: var(--accent); stroke-width: 1.3; stroke-linecap: round; }
    .q-head-title { color: var(--text); font-size: calc(12.5px * var(--text-scale, 1)); font-weight: 500; }
    .q-status { margin-left: auto; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .q-body { padding: 10px 12px 12px; }
    .q-body:not(:has(*)) { display: none; }
    .q-msg { color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); overflow-wrap: anywhere; }
    .t-id { color: var(--text); font-weight: 500; }
    .to { margin-left: 4px; color: var(--text); }
    .notes {
      margin: 8px 0 0; padding: 6px 10px; max-height: 160px; overflow: auto; border-left: 2px solid var(--hairline);
      white-space: pre-wrap; overflow-wrap: anywhere; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1));
    }
    .notes:first-child { margin-top: 0; }
    .err { margin-top: 8px; color: var(--st-stopped); font-size: calc(11.5px * var(--text-scale, 1)); }
    .q-actions { display: flex; justify-content: flex-end; gap: 2px; padding: 4px 6px; border-top: 1px solid var(--hairline); }
    .act {
      display: inline-flex; align-items: center; gap: 5px; min-height: 24px; padding: 0 8px; border: none; border-radius: 5px;
      background: transparent; color: var(--text); font: inherit; font-size: calc(12px * var(--text-scale, 1)); cursor: default;
    }
    .act:hover { background: var(--hover); }
    .act:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .act.ok::before { content: '✓'; color: var(--st-done); }
    .act.ok.danger { color: var(--st-stopped); }
    .act.ok.danger::before { color: var(--st-stopped); }
    .act.skip::before { content: '✕'; color: var(--st-stopped); font-size: .9em; }
    @media (prefers-reduced-motion: reduce) { .q { animation: none; } }
  `,
})
export class BoardConfirmCardComponent {
  readonly confirm = input.required<BoardConfirmDto>();
  /** Why the last answer did not go through, if it failed. */
  readonly error = input<string | null>(null);
  /** true = Allow, false = Deny. */
  readonly decide = output<boolean>();

  protected readonly label = computed(() => this.confirm().ticketLabel ?? `T-${this.confirm().ticketId}`);
  protected readonly title = computed(() => `Claude wants to ${VERB[this.confirm().action]} ${this.label()}`);
  protected readonly target = computed(() => {
    const c = this.confirm();
    return c.action === 'move' && c.to ? (COLUMN[c.to] ?? c.to) : null;
  });
  protected readonly danger = computed(() => this.confirm().action === 'delete' || this.confirm().action === 'reset');

  protected onKey(e: KeyboardEvent): void {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      this.decide.emit(false);
    } else if (e.key === 'Enter' && (e.target as HTMLElement).tagName !== 'BUTTON') {
      e.preventDefault();
      this.decide.emit(true);
    }
  }
}
