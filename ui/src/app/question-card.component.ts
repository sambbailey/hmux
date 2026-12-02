import { ChangeDetectionStrategy, Component, computed, effect, input, output, signal } from '@angular/core';
import { AcpTabState, QuestionContent, QuestionField, QuestionOption } from './api.service';

export type QuestionCard = Extract<AcpTabState, { type: 'question' }>;

let nextId = 0;

/**
 * Claude's question (AskUserQuestion, or a simple MCP form) as a card in the
 * chat: single-select as radios, multi-select as tick boxes, free text as a
 * text box. Submit answers with the fields the owner filled (nothing is
 * required); Skip declines. ↑/↓ move between a field's options, Enter submits.
 * All text is interpolated, never rendered as HTML.
 */
@Component({
  selector: 'hmx-question-card',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <form class="q" role="group" aria-label="Question from Claude" (submit)="$event.preventDefault(); send()" (keydown)="onKey($event)">
      <div class="q-head">
        <span class="q-dot" aria-hidden="true"></span>
        <span class="q-msg">{{ card().message }}</span>
      </div>
      @for (f of card().fields; track f.key) {
        <fieldset class="q-field" [attr.data-key]="f.key">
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
              [value]="text(f.key)"
              (input)="setText(f.key, $event)"
              [attr.aria-label]="f.title || f.key"
              autocomplete="off"
              autocorrect="off"
              autocapitalize="off"
              spellcheck="false"
              writingsuggestions="false"
            />
          } @else {
            @for (o of options(f); track o.value) {
              <label class="q-opt">
                <input
                  [type]="f.kind === 'multi' ? 'checkbox' : 'radio'"
                  [name]="uid + f.key"
                  [value]="o.value"
                  [checked]="isPicked(f, o.value)"
                  (change)="toggle(f, o.value)"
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
      <div class="q-actions">
        <button type="submit" class="primary">Submit</button>
        <button type="button" class="secondary" (click)="skip.emit()">Skip</button>
      </div>
    </form>
  `,
  styles: `
    :host { display: block; width: 100%; max-width: min(100%, 1600px); box-sizing: border-box; }
    .q {
      flex: none; margin: 10px 0 4px; padding: 12px 14px; border-radius: 10px;
      background: #15120b; border: 1px solid rgba(245, 165, 36, 0.3); animation: fade-in 160ms var(--ease);
    }
    .q-head { display: flex; align-items: center; gap: 10px; color: var(--text); }
    .q-dot { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-needs-you); box-shadow: 0 0 0 3px rgba(245, 165, 36, 0.16); }
    .q-msg { min-width: 0; overflow-wrap: anywhere; }
    .q-field { margin: 10px 0 0 16px; padding: 0; border: 0; min-width: 0; }
    .q-title { padding: 0; font-weight: 600; color: var(--text); }
    .q-desc { margin: 2px 0 4px; color: var(--text-2); overflow-wrap: anywhere; }
    .q-opt { display: flex; align-items: baseline; gap: 8px; padding: 3px 0; color: var(--text); cursor: default; }
    .q-opt input { flex: none; margin: 0; accent-color: var(--st-needs-you); }
    .o-desc { color: var(--text-3); overflow-wrap: anywhere; }
    .q-text {
      width: 100%; box-sizing: border-box; margin-top: 4px; padding: 6px 8px; border: 1px solid var(--border); border-radius: 8px;
      background: transparent; color: var(--text); font: inherit;
    }
    .q-text:focus-visible, .q-opt input:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .q-preview {
      margin: 6px 0 0; padding: 8px; max-height: 180px; overflow: auto; border-radius: 6px; background: rgba(255, 255, 255, 0.04);
      white-space: pre-wrap; overflow-wrap: anywhere; font-family: var(--font-mono); font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-2);
    }
    .q-actions { display: flex; gap: 8px; margin: 12px 0 0 16px; }
    .primary, .secondary { min-height: 28px; padding: 0 12px; border-radius: 8px; font-size: calc(12.5px * var(--text-scale, 1)); font-weight: 500; }
    .primary { border: none; background: var(--primary-bg); color: var(--primary-fg); }
    .primary:hover { background: #ffffff; }
    .secondary { border: 1px solid var(--border); background: transparent; color: var(--text); }
    .secondary:hover { background: var(--hover); }
    .primary:focus-visible, .secondary:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    @media (prefers-reduced-motion: reduce) { .q { animation: none; } }
  `,
})
export class QuestionCardComponent {
  readonly card = input.required<QuestionCard>();
  /** Submit: the filled fields only. */
  readonly answer = output<QuestionContent>();
  /** Skip: decline the question. */
  readonly skip = output<void>();

  /** Radio groups need a name unique to this card instance. */
  protected readonly uid = `hmx-q${++nextId}-`;
  private readonly values = signal<QuestionContent>({});
  protected readonly focused = signal<{ key: string; value: string } | null>(null);
  private readonly requestId = computed(() => this.card().request_id);

  constructor() {
    // A new question starts empty.
    effect(() => {
      this.requestId();
      this.values.set({});
      this.focused.set(null);
    });
  }

  protected options(f: QuestionField): QuestionOption[] {
    return f.kind === 'text' ? [] : f.options;
  }

  protected text(key: string): string {
    const v = this.values()[key];
    return typeof v === 'string' ? v : '';
  }

  protected isPicked(f: QuestionField, value: string): boolean {
    const v = this.values()[f.key];
    return Array.isArray(v) ? v.includes(value) : v === value;
  }

  protected toggle(f: QuestionField, value: string): void {
    this.values.update((all) => {
      if (f.kind !== 'multi') return { ...all, [f.key]: value };
      const cur = Array.isArray(all[f.key]) ? (all[f.key] as string[]) : [];
      return { ...all, [f.key]: cur.includes(value) ? cur.filter((x) => x !== value) : [...cur, value] };
    });
  }

  protected setText(key: string, e: Event): void {
    const value = (e.target as HTMLInputElement).value;
    this.values.update((all) => ({ ...all, [key]: value }));
  }

  /** The preview of the focused option of this field, else of its (last) pick. */
  protected preview(f: QuestionField): string | null {
    const focus = this.focused();
    const v = this.values()[f.key];
    const pick = Array.isArray(v) ? v.at(-1) : v;
    const value = focus?.key === f.key ? focus.value : pick;
    return this.options(f).find((o) => o.value === value)?.preview ?? null;
  }

  protected send(): void {
    const out: QuestionContent = {};
    for (const [k, v] of Object.entries(this.values())) {
      if (Array.isArray(v) ? v.length > 0 : v.trim() !== '') out[k] = v;
    }
    this.answer.emit(out);
  }

  protected onKey(e: KeyboardEvent): void {
    const t = e.target as HTMLInputElement;
    if (e.key === 'Enter' && !e.shiftKey && t.tagName === 'INPUT') {
      // Also stops the form's own implicit submit, so the answer goes once.
      e.preventDefault();
      this.send();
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
