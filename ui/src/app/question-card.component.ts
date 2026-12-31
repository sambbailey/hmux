import { ChangeDetectionStrategy, Component, computed, effect, ElementRef, input, output, signal, viewChild } from '@angular/core';
import { AcpTabState, QuestionContent, QuestionField, QuestionOption } from './api.service';
import { QuestionForm } from './question-form';

export type QuestionCard = Extract<AcpTabState, { type: 'question' }>;

let nextId = 0;

/** The adapter's optional free-text box under a question: shown as one compact input. */
const isOther = (f: QuestionField): boolean => f.kind === 'text' && f.title === 'Other';

/**
 * Claude's question (AskUserQuestion, or a simple MCP form) as a card in the
 * chat, one question at a time like Claude Code: tabs name the questions,
 * Next/Back step through them. Single-select as radios, multi-select as tick
 * boxes, the "Other" box under its question. Submit answers with every field
 * the owner filled (nothing is required); Skip declines. ↑/↓ move between a
 * question's options, Enter goes to the next question (submits on the last).
 * The chevron in the header collapses the card to its header and expands it again.
 * All text is interpolated, never rendered as HTML.
 */
@Component({
  selector: 'hmx-question-card',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <form class="q" role="group" [attr.aria-label]="'Question from ' + from()" (submit)="$event.preventDefault(); send()" (keydown)="onKey($event)">
      <div class="q-head">
        <svg class="q-icon" viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="6.5" /><path d="M8 7.2v3.6M8 5.1v.1" /></svg>
        <span class="q-head-title">{{ from() }} has a question</span>
        @if (groups().length > 1) {
          <div class="q-tabs" role="tablist">
            @for (g of groups(); track $index; let i = $index) {
              <button type="button" role="tab" class="q-tab" [class.done]="form.answered(g)" [attr.aria-selected]="i === step()" (click)="step.set(i)">{{ g[0].title || 'Question ' + (i + 1) }}</button>
            }
          </div>
        } @else if (!mock()) {
          <span class="q-status">Waiting for input</span>
        }
        @if (mock()) {
          <button type="button" class="hmx-tb strong q-mock" (click)="openMock.emit()">Open mock</button>
        }
        <button type="button" class="q-toggle" [attr.aria-expanded]="!collapsed()" [attr.aria-label]="collapsed() ? 'Expand question' : 'Collapse question'" [title]="collapsed() ? 'Expand question' : 'Collapse question'" (click)="collapsed.set(!collapsed())">
          <svg viewBox="0 0 16 16" aria-hidden="true"><path [attr.d]="collapsed() ? 'M4 10l4-4 4 4' : 'M4 6l4 4 4-4'" /></svg>
        </button>
      </div>
      @if (!collapsed()) {
      <div #body class="q-body">
        @if (error(); as e) { <div class="q-err" role="alert">{{ e }}</div> }
        @if (mustAsk(); as m) { <div class="q-must">Must ask <span>{{ m }}</span></div> }
        <div class="q-msg">{{ groups().length > 1 ? 'Question ' + (step() + 1) + ' of ' + groups().length : card().message }}</div>
        @for (f of groups()[step()] ?? []; track f.key) {
          <fieldset class="q-field" [class.other]="form.isOther(f)" [attr.data-key]="f.key">
            @if (f.title) {
              <legend class="q-title">{{ f.title }}</legend>
            }
            @if (f.description) {
              <div class="q-desc">{{ f.description }}</div>
            }
            @if (f.kind === 'text') {
              <input
                type="text"
                class="q-text"
                [value]="form.text(f.key)"
                (input)="setText(f.key, $event)"
                [attr.aria-label]="f.title || f.description || card().message || f.key"
                autocomplete="off"
                autocorrect="off"
                autocapitalize="off"
                spellcheck="false"
                writingsuggestions="false"
                [placeholder]="form.isOther(f) ? '' : needsAnswer() ? 'Your answer' : 'Optional'"
              />
            } @else {
              @for (o of options(f); track o.value) {
                <label class="q-opt" [class.on]="form.isPicked(f, o.value)">
                  <input
                    [type]="f.kind === 'multi' ? 'checkbox' : 'radio'"
                    [name]="uid + f.key"
                    [value]="o.value"
                    [checked]="form.isPicked(f, o.value)"
                    (change)="form.toggle(f, o.value)"
                    (focus)="focused.set({ key: f.key, value: o.value })"
                  />
                  <span class="o-title">{{ o.title }}</span>
                  @if (o.description) {
                    <span class="o-desc">{{ o.description }}</span>
                  }
                </label>
              }
              @if (preview(f); as p) {
                <pre class="q-preview">{{ p }}</pre>
              }
            }
          </fieldset>
        }
      </div>
      <div class="q-actions">
        @if (step() > 0) {
          <button type="button" class="act back" (click)="step.set(step() - 1)">Back</button>
        }
        @if (last()) {
          <button type="submit" class="act ok" [disabled]="busy() || !canSend()">Submit</button>
        } @else {
          <button type="button" class="act ok" (click)="next()">Next</button>
        }
        <button type="button" class="act skip" [disabled]="busy()" (click)="skip.emit()">Skip</button>
      </div>
      }
    </form>
  `,
  styles: `
    /* Sits just above the message box, with a small gap. */
    :host { display: block; width: 100%; box-sizing: border-box; margin-bottom: 8px; }
    .q {
      display: flex; flex-direction: column; max-height: 55vh; border-radius: 8px; overflow: hidden;
      background: var(--pop-bg); border: 1px solid var(--field-border); animation: fade-in 160ms var(--ease);
    }
    .q-body { flex: 1; min-height: 0; overflow-y: auto; }
    .q-head {
      display: flex; align-items: center; gap: 8px; min-height: 32px; padding: 0 12px;
      background: var(--surface); border-bottom: 1px solid var(--hairline);
    }
    .q-icon { flex: none; width: 13px; height: 13px; fill: none; stroke: var(--accent); stroke-width: 1.3; stroke-linecap: round; }
    .q-head-title { color: var(--text); font-size: calc(12.5px * var(--text-scale, 1)); font-weight: 500; }
    .q-status { margin-left: auto; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .q-mock { margin-left: auto; }
    .q-tabs + .q-mock, .q-tabs + .q-toggle, .q-status + .q-toggle, .q-mock + .q-toggle { margin-left: 0; }
    .q-toggle {
      flex: none; display: grid; place-content: center; width: 22px; height: 22px; padding: 0; border: none; border-radius: 5px;
      background: transparent; color: var(--text-2); cursor: default;
    }
    .q-toggle:hover { background: var(--hover); color: var(--text); }
    .q-toggle:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .q-toggle svg { width: 12px; height: 12px; fill: none; stroke: currentColor; stroke-width: 1.5; stroke-linecap: round; stroke-linejoin: round; }
    .q-tabs { display: flex; flex-wrap: wrap; gap: 4px; margin-left: auto; }
    .q-tab {
      min-height: 20px; padding: 0 8px; border: 1px solid transparent; border-radius: 5px; background: transparent;
      color: var(--text-3); font: inherit; font-size: calc(11.5px * var(--text-scale, 1)); cursor: default;
    }
    .q-tab:hover { color: var(--text); }
    .q-tab.done { color: var(--text-2); }
    .q-tab[aria-selected='true'] { color: var(--text); background: var(--selected); border-color: var(--border); }
    .q-tab:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .q-body { padding: 10px 12px 12px; }
    .q-must { margin-bottom: 4px; color: var(--st-needs-you); font-size: calc(11.5px * var(--text-scale, 1)); font-weight: 500; }
    .q-must span { color: var(--text-3); font-weight: 400; }
    .q-err { margin-bottom: 4px; color: var(--danger); font-size: calc(12px * var(--text-scale, 1)); }
    .q-msg { color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); overflow-wrap: anywhere; }
    .q-field { margin: 10px 0 0; padding: 0; border: 0; min-width: 0; }
    .q-title { padding: 0; color: var(--text); font-size: calc(12.5px * var(--text-scale, 1)); font-weight: 500; }
    .q-desc { margin: 2px 0 6px; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); line-height: 1.4; overflow-wrap: anywhere; }
    .q-opt {
      display: grid; grid-template-columns: 13px 1fr; column-gap: 10px; row-gap: 1px; align-items: center;
      padding: 6px 10px; margin: 0 0 4px; border: 1px solid var(--hairline); border-radius: 6px;
      font-size: calc(12px * var(--text-scale, 1)); color: var(--text); cursor: default;
    }
    .q-opt:hover { background: var(--surface); }
    .q-opt.on { background: var(--selected); border-color: var(--border); }
    .q-opt input {
      appearance: none; width: 13px; height: 13px; margin: 0; border: 1px solid var(--field-border); border-radius: 50%;
      background: transparent; display: grid; place-content: center;
    }
    .q-opt input[type=checkbox] { border-radius: 4px; }
    .q-opt input:checked { border-color: var(--text); }
    .q-opt input[type=radio]:checked::after { content: ''; width: 6px; height: 6px; border-radius: 50%; background: var(--text); }
    .q-opt input[type=checkbox]:checked { background: var(--text); }
    .q-opt input[type=checkbox]:checked::after {
      content: ''; width: 6px; height: 3px; margin-top: -2px; border: solid var(--pane-bg); border-width: 0 0 1.5px 1.5px; transform: rotate(-45deg);
    }
    .q-opt input:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
    .o-title { font-weight: 500; }
    .o-desc { grid-column: 2; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); overflow-wrap: anywhere; }
    .q-text {
      width: 100%; box-sizing: border-box; height: 28px; padding: 0 10px; border: 1px solid var(--hairline); border-radius: 6px;
      background: transparent; color: var(--text); font: inherit; font-size: calc(12px * var(--text-scale, 1));
    }
    .q-text::placeholder { color: var(--text-3); }
    .q-text:focus { outline: none; border-color: var(--field-border); }
    .q-preview {
      margin: 2px 0 0; padding: 6px 10px; max-height: 160px; overflow: auto; border-radius: 8px; border: 1px solid var(--hairline); background: var(--surface);
      white-space: pre-wrap; overflow-wrap: anywhere; font-family: var(--font-mono); font-size: calc(11px * var(--text-scale, 1)); color: var(--text-2);
    }
    .q-actions { display: flex; justify-content: flex-end; gap: 2px; padding: 4px 6px; border-top: 1px solid var(--hairline); }
    .act {
      display: inline-flex; align-items: center; gap: 5px; min-height: 24px; padding: 0 8px; border: none; border-radius: 5px;
      background: transparent; color: var(--text); font: inherit; font-size: calc(12px * var(--text-scale, 1)); cursor: default;
    }
    .act:hover:not(:disabled) { background: var(--hover); }
    .act:disabled { opacity: 0.4; }
    .act:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .act.ok::before { content: '✓'; color: var(--st-done); }
    .act.skip::before { content: '✕'; color: var(--st-stopped); font-size: .9em; }
    .act.back { margin-right: auto; color: var(--text-2); }
    @media (prefers-reduced-motion: reduce) { .q { animation: none; } }
  `,
})
export class QuestionCardComponent {
  readonly card = input.required<QuestionCard>();
  /** The label of why it must reach the owner. */
  readonly mustAsk = input<string | null>(null);
  /** Nothing to send until something is answered; Skip is there for that. */
  readonly needsAnswer = input(false);
  readonly busy = input(false);
  readonly error = input('');
  /** Who asks: Claude, or one of its subagents by name. */
  readonly from = input('Claude');
  /** Submit: the filled fields only. */
  readonly answer = output<QuestionContent>();
  /** Skip: decline the question. */
  readonly skip = output<void>();
  /** The ticket this question is about has a saved mock: the header offers Open mock. */
  readonly mock = input(false);
  /** Open mock: only opens it; the question, its step and picks stay as they are. */
  readonly openMock = output<void>();

  /** Radio groups need a name unique to this card instance. */
  protected readonly uid = `hmx-q${++nextId}-`;
  protected readonly form = new QuestionForm(computed(() => this.card().fields));
  protected readonly focused = signal<{ key: string; value: string } | null>(null);
  private readonly requestId = computed(() => this.card().request_id);
  protected readonly groups = this.form.groups;
  protected readonly step = signal(0);
  /** Folded to just the header so the chat above can be read; answers are kept. */
  protected readonly collapsed = signal(false);
  private readonly body = viewChild<ElementRef<HTMLElement>>('body');
  protected readonly last = computed(() => this.step() >= this.groups().length - 1);

  constructor() {
    // A new question starts empty.
    effect(() => {
      this.requestId();
      this.form.reset();
      this.focused.set(null);
      this.step.set(0);
      this.collapsed.set(false);
    });
    // Each one is read from its top.
    effect(() => {
      this.step();
      const el = this.body()?.nativeElement;
      if (el) el.scrollTop = 0;
    });
  }

  protected options(f: QuestionField): QuestionOption[] {
    return f.kind === 'text' ? [] : f.options;
  }

  protected setText(key: string, e: Event): void {
    this.form.setText(key, (e.target as HTMLInputElement).value);
  }

  /** The preview of the focused option of this field, else of its (last) pick. */
  protected preview(f: QuestionField): string | null {
    const focus = this.focused();
    const v = this.form.value(f.key);
    const pick = Array.isArray(v) ? v.at(-1) : v;
    const value = focus?.key === f.key ? focus.value : pick;
    return this.options(f).find((o) => o.value === value)?.preview ?? null;
  }

  protected next(): void {
    this.step.update((i) => Math.min(i + 1, this.groups().length - 1));
  }

  protected readonly canSend = computed(() => !this.needsAnswer() || this.groups().some((g) => this.form.answered(g)));

  protected send(): void {
    if (this.busy() || !this.canSend()) return;
    this.answer.emit(this.form.content());
  }

  protected onKey(e: KeyboardEvent): void {
    const t = e.target as HTMLInputElement;
    if (e.key === 'Enter' && (e.isComposing || e.keyCode === 229)) return;
    if (e.key === 'Enter' && !e.shiftKey && t.tagName === 'INPUT') {
      // Also stops the form's own implicit submit, so the answer goes once.
      e.preventDefault();
      if (this.last()) this.send();
      else this.next();
      return;
    }
    if ((e.key === 'ArrowDown' || e.key === 'ArrowUp') && (t.type === 'radio' || t.type === 'checkbox')) {
      const all = Array.from(t.closest('fieldset')!.querySelectorAll<HTMLInputElement>('input[type=radio], input[type=checkbox]'));
      const next = all[all.indexOf(t) + (e.key === 'ArrowDown' ? 1 : -1)];
      e.preventDefault();
      if (!next) return;
      next.focus();
      if (next.type === 'radio') next.click();
    }
  }
}
