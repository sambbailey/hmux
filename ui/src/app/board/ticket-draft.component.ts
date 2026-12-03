import { ChangeDetectionStrategy, Component, ElementRef, Injector, afterNextRender, inject, input, model, output } from '@angular/core';

/**
 * A ticket being written: a card-shaped draft at the top of Backlog that can
 * expand to a full-screen editor over the board. Both views edit the same
 * fields (owned by the board, so collapsing or expanding loses nothing);
 * the board creates or discards. Esc collapses the full view, or cancels the
 * inline one; ⌘/Ctrl+Enter creates from either.
 */
@Component({
  selector: 'hmx-ticket-draft',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    '(keydown.escape)': 'onEscape($event)',
    '(keydown.meta.enter)': 'onCreate($event)',
    '(keydown.control.enter)': 'onCreate($event)',
    '[class.full]': 'expanded()',
  },
  template: `
    @if (expanded()) {
      <div class="scrim draft-full" role="dialog" aria-modal="true" aria-label="New ticket">
        <div class="sheet">
          <div class="bar">
            <span class="label">New ticket</span>
            <button type="button" class="icon collapse" aria-label="Collapse to card" title="Collapse (Esc)" (click)="setExpanded(false)">
              <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M10 2v4h4M6 14v-4H2M10 6l4-4M6 10l-4 4" /></svg>
            </button>
          </div>
          <input class="d-title big" type="text" placeholder="Title" aria-label="Title" autocomplete="off" spellcheck="false"
            [value]="title()" (input)="title.set($any($event.target).value)" (keydown.enter)="onCreate($event)" />
          <label class="field">Description (markdown)
            <textarea class="d-desc grow" placeholder="What should the agent do?" spellcheck="false"
              [value]="description()" (input)="description.set($any($event.target).value)"></textarea>
          </label>
          <label class="field">Acceptance criteria
            <textarea class="d-acc" rows="4" placeholder="How will we know it is done?" spellcheck="false"
              [value]="acceptance()" (input)="acceptance.set($any($event.target).value)"></textarea>
          </label>
          @if (error(); as e) { <div class="d-error" role="alert">{{ e }}</div> }
          <div class="actions">
            <span class="hint">⌘↵ to create</span>
            <button type="button" class="btn d-cancel" (click)="cancel.emit()">Cancel</button>
            <button type="button" class="btn primary d-create" [disabled]="!title().trim() || creating()" (click)="create.emit()">Create</button>
          </div>
        </div>
      </div>
    } @else {
      <div class="card">
        <div class="top">
          <span class="dot" aria-hidden="true"></span>
          <span class="label">New ticket</span>
          <button type="button" class="icon expand" aria-label="Expand to full screen" title="Expand" (click)="setExpanded(true)">
            <svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M9.5 2H14v4.5M6.5 14H2V9.5M14 2L9 7M2 14l5-5" /></svg>
          </button>
        </div>
        <input class="d-title" type="text" placeholder="Title" aria-label="Title" autocomplete="off" spellcheck="false"
          [value]="title()" (input)="title.set($any($event.target).value)" (keydown.enter)="onCreate($event)" />
        <textarea class="d-desc" rows="3" placeholder="Short description" aria-label="Description" spellcheck="false"
          [value]="description()" (input)="description.set($any($event.target).value)"></textarea>
        @if (error(); as e) { <div class="d-error" role="alert">{{ e }}</div> }
        <div class="actions">
          <button type="button" class="btn d-cancel" (click)="cancel.emit()">Cancel</button>
          <button type="button" class="btn primary d-create" [disabled]="!title().trim() || creating()" (click)="create.emit()">Create</button>
        </div>
      </div>
    }
  `,
  styles: `
    :host { display: block; }
    button { font: inherit; color: inherit; cursor: default; }
    button:focus-visible, input:focus-visible, textarea:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .card { box-sizing: border-box; padding: 8px 10px; border: 1px solid var(--border); border-radius: 6px; background: var(--surface); font-size: calc(12.5px * var(--text-scale, 1)); }
    .top { display: flex; align-items: center; gap: 6px; min-height: 16px; }
    .dot { flex: none; width: 7px; height: 7px; border-radius: 50%; background: var(--st-idle); }
    .label { color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .icon { margin-left: auto; display: grid; place-items: center; width: 22px; height: 22px; padding: 0; border: 0; border-radius: 4px; background: transparent; color: var(--text-3); }
    .icon:hover { background: var(--hover); color: var(--text); }
    input, textarea {
      width: 100%; box-sizing: border-box; color: var(--text); background: transparent; border: 0; border-radius: 4px;
      font: inherit; font-size: inherit; resize: none;
    }
    .card input { margin-top: 4px; padding: 2px 0; }
    .card textarea { margin-top: 2px; padding: 2px 0; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); }
    input:focus, textarea:focus { outline: none; }
    .card input:focus-visible, .card textarea:focus-visible { outline: none; }
    ::placeholder { color: var(--text-3); }
    .actions { display: flex; align-items: center; justify-content: flex-end; gap: 6px; margin-top: 6px; }
    .btn {
      min-height: 24px; padding: 0 10px; border: 1px solid var(--field-border); border-radius: 6px; background: transparent;
      color: var(--text-2); font-size: calc(12px * var(--text-scale, 1));
    }
    .btn:hover { background: var(--hover); color: var(--text); }
    .btn.primary { background: var(--primary-bg); border-color: var(--primary-bg); color: var(--primary-fg); font-weight: 500; }
    .btn:disabled { opacity: 0.4; }
    .d-error { margin-top: 6px; color: var(--danger); font-size: calc(12px * var(--text-scale, 1)); overflow-wrap: anywhere; }
    .hint { margin-right: auto; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }

    /* Full-screen editor: over the board page. */
    .scrim { position: fixed; inset: 0; z-index: 40; display: flex; justify-content: center; background: var(--pane-bg); overflow-y: auto; }
    .sheet { width: min(860px, 100%); box-sizing: border-box; display: flex; flex-direction: column; gap: 14px; padding: 20px 32px 32px; }
    .bar { display: flex; align-items: center; }
    .bar .label { font-size: calc(12px * var(--text-scale, 1)); }
    .big { padding: 6px 0; font-size: calc(24px * var(--text-scale, 1)); font-weight: 600; border-bottom: 1px solid var(--hairline); border-radius: 0; }
    .field { display: flex; flex-direction: column; gap: 6px; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .field textarea {
      padding: 8px 10px; color: var(--text); border: 1px solid var(--field-border); border-radius: 6px;
      font-size: calc(13.5px * var(--text-scale, 1)); line-height: 1.5; resize: vertical;
    }
    .field textarea:focus { border-color: #5a5a63; }
    .grow { min-height: 40vh; }
  `,
})
export class TicketDraftComponent {
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly injector = inject(Injector);

  readonly title = model('');
  readonly description = model('');
  readonly acceptance = model('');
  readonly expanded = model(false);
  readonly creating = input(false);
  /** Why the last create failed; shown in whichever view is open. */
  readonly error = input('');
  readonly create = output<void>();
  readonly cancel = output<void>();

  constructor() {
    afterNextRender(() => this.focusTitle());
  }

  protected setExpanded(v: boolean): void {
    this.expanded.set(v);
    afterNextRender(() => this.focusTitle(), { injector: this.injector });
  }

  protected onEscape(e: Event): void {
    // The draft takes its own Esc: collapse when full-screen, otherwise cancel.
    e.stopPropagation();
    if (this.expanded()) this.setExpanded(false);
    else this.cancel.emit();
  }

  protected onCreate(e: Event): void {
    e.preventDefault();
    if (this.title().trim() && !this.creating()) this.create.emit();
  }

  private focusTitle(): void {
    this.host.nativeElement.querySelector<HTMLInputElement>('.d-title')?.focus();
  }
}
