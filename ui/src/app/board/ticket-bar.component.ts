import { ChangeDetectionStrategy, Component, input, output, signal } from '@angular/core';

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
    <span class="tid mono">{{ label() }}</span>
    @if (editing()) {
      <input class="tt" type="text" aria-label="Title" spellcheck="false" [value]="draft()" (input)="draft.set($any($event.target).value)" (blur)="commit()" (keydown)="editKey($event)" />
    } @else if (naming()) {
      <span class="tt ph">Naming…</span>
    } @else {
      <span class="tt" [class.editable]="editable()" [title]="title()" (click)="begin()">{{ title() }}</span>
    }
    @if (state()) { <span class="st">· {{ state() }}</span> }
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
    .tid { flex: none; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .tt { min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; font-weight: 600; font-size: calc(13px * var(--text-scale, 1)); color: var(--text); }
    .tt.ph { color: var(--text-3); font-weight: 500; }
    .tt.editable { border-radius: 6px; padding: 2px 6px; margin: 0 -6px; }
    .tt.editable:hover { background: var(--hover); }
    input.tt { flex: 1; max-width: 640px; padding: 2px 6px; margin: 0 -6px; border: 0; border-radius: 6px; outline: 0; background: var(--hover); font-family: inherit; }
    .st { flex: none; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); white-space: nowrap; }
    .sp { flex: 1; }
    .acts { flex: none; display: flex; align-items: center; gap: 8px; }
    .acts:empty { display: none; }
    .x { flex: none; display: grid; place-items: center; width: 28px; height: 28px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); cursor: default; }
    .x:hover { background: var(--hover); color: var(--text); }
    .x:focus-visible, input.tt:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
  `,
})
export class TicketBarComponent {
  /** `T-90`, or `T-90.1` for a sub-task. */
  readonly label = input.required<string>();
  readonly title = input.required<string>();
  /** The state in words (Done, In progress, Draft…); empty hides it. */
  readonly state = input('');
  /** A status token name (running, needs_you, done, idle); null hides the dot. */
  readonly dot = input<string | null>(null);
  /** Claude hasn't named the ticket yet. */
  readonly naming = input(false);
  /** Click the title to rename it (Backlog tickets written by hand). */
  readonly editable = input(false);
  readonly closed = output<void>();
  readonly rename = output<string>();

  protected readonly editing = signal(false);
  protected readonly draft = signal('');

  protected begin(): void {
    if (!this.editable() || this.editing()) return;
    this.draft.set(this.title());
    this.editing.set(true);
  }

  protected commit(): void {
    if (!this.editing()) return;
    this.editing.set(false);
    const v = this.draft().trim();
    if (v && v !== this.title()) this.rename.emit(v);
  }

  protected editKey(e: KeyboardEvent): void {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      this.editing.set(false);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      e.stopPropagation();
      (e.target as HTMLElement).blur();
    }
  }
}
