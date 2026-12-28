import { ChangeDetectionStrategy, Component, ElementRef, Injector, afterNextRender, computed, effect, inject, input, signal } from '@angular/core';
import { AboutYouService } from './about-you.service';
import { RuleSuggestionDto } from './api.service';

/**
 * The rules a tab's agent suggests about the owner. One quiet line until
 * Review opens a checklist: untick what you don't want, use the rest in every
 * project. Unticked and dismissed rules are turned down for good. It never
 * takes focus by itself. All text is interpolated or bound, never HTML.
 */
@Component({
  selector: 'hmx-rule-suggestions',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (rules().length) {
      <div class="card" role="group" aria-label="Suggested rules">
        <div class="head" [class.open]="open()">
          <svg class="mark" viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2.5h8v11l-4-3-4 3z" /></svg>
          <span class="title">{{ rules().length === 1 ? '1 suggested rule' : rules().length + ' suggested rules' }}</span>
          @if (!open()) {
            <button type="button" class="act dismiss" [disabled]="busy()" (click)="answer(false)">Dismiss</button>
          }
          <button type="button" class="act toggle" [class.strong]="!open()" [attr.aria-expanded]="open()" (click)="open.set(!open())">{{ open() ? 'Hide' : 'Review' }}</button>
        </div>
        @if (open()) {
          <div class="list">
            @for (r of rules(); track r.id) {
              <div class="row" [class.off]="off().has(r.id)">
                <label class="hmx-check">
                  <input type="checkbox" [attr.aria-label]="text(r)" [checked]="!off().has(r.id)" [disabled]="busy()" (change)="toggle(r.id)" />
                  <span aria-hidden="true"><svg class="on" viewBox="0 0 12 12"><path d="M2.5 6.2l2.3 2.3 4.7-4.7" /></svg></span>
                </label>
                @if (editing() === r.id) {
                  <input #field type="text" class="edit" aria-label="Edit rule" maxlength="200" [value]="text(r)" (blur)="save(r, field.value)" (keydown)="onEditKey($event, r, field)" />
                } @else {
                  <button type="button" class="text" title="Edit" [attr.data-rule]="r.id" [disabled]="busy()" (click)="edit(r.id)">{{ text(r) }}</button>
                }
              </div>
            }
          </div>
        }
        @if (error(); as e) {
          <div class="err" role="alert">{{ e }}</div>
        }
        @if (open()) {
          <div class="foot">
            <span class="note">Used in every project</span>
            <button type="button" class="act dismiss" [disabled]="busy()" (click)="answer(false)">Dismiss</button>
            <button type="button" class="act use" [disabled]="busy() || !picked()" (click)="answer(true)">{{ useLabel() }}</button>
          </div>
        }
      </div>
    }
  `,
  styles: `
    :host { display: block; width: 100%; box-sizing: border-box; }
    .card { margin-bottom: 8px; border: 1px solid var(--field-border); border-radius: 8px; overflow: hidden; background: var(--pop-bg); animation: fade-in 160ms var(--ease); }
    .card:not(:has(.open)) { border-color: var(--border); }
    .head { display: flex; align-items: center; gap: 4px; min-height: 34px; padding: 0 6px 0 12px; color: var(--text-2); }
    .head.open { background: var(--surface); border-bottom: 1px solid var(--hairline); color: var(--text); font-weight: 500; }
    .mark { flex: none; width: 13px; height: 13px; margin-right: 4px; fill: none; stroke: var(--text-3); stroke-width: 1.6; stroke-linejoin: round; }
    .title { margin-right: auto; font-size: calc(12.5px * var(--text-scale, 1)); }
    /* Scrolls by itself, so many rules never push the chat or the message box out of view. */
    .list { max-height: min(226px, 40cqh); overflow-y: auto; overscroll-behavior: contain; padding: 4px; }
    .row { display: flex; align-items: flex-start; gap: 10px; padding: 6px 8px; border-radius: 6px; }
    .row:hover { background: var(--hover); }
    .hmx-check { margin-top: 2px; }
    .text, .edit { flex: 1; min-width: 0; margin: 0; padding: 0; border: 0; background: transparent; color: var(--text); font: inherit; font-size: calc(12.5px * var(--text-scale, 1)); line-height: calc(18px * var(--text-scale, 1)); text-align: left; overflow-wrap: anywhere; }
    .text { cursor: text; user-select: none; -webkit-user-select: none; }
    .off .text { color: var(--text-3); }
    .edit { outline: none; border-radius: 3px; background: var(--input-bg); box-shadow: 0 0 0 3px var(--input-bg), 0 0 0 4px var(--focus-border); }
    .err { padding: 6px 12px; color: var(--st-stopped); font-size: calc(11.5px * var(--text-scale, 1)); }
    .foot { display: flex; align-items: center; gap: 4px; min-height: 40px; padding: 0 6px 0 12px; border-top: 1px solid var(--hairline); }
    .note { margin-right: auto; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .act { flex: none; min-height: 26px; padding: 0 10px; border: 0; border-radius: 6px; background: transparent; color: var(--text-2); font: inherit; font-weight: 400; font-size: calc(12px * var(--text-scale, 1)); cursor: default; }
    .act.strong { color: var(--text); }
    .act:hover:not(:disabled) { background: var(--hover); color: var(--text); }
    .act.use { background: var(--primary-bg); color: var(--primary-fg); font-weight: 500; }
    .act.use:hover:not(:disabled) { background: var(--primary-hover); color: var(--primary-fg); }
    .act:disabled { opacity: .45; }
    .act:focus-visible, .text:focus-visible { outline: 2px solid var(--accent); outline-offset: -1px; }
    @keyframes fade-in { from { opacity: 0; } to { opacity: 1; } }
    @media (prefers-reduced-motion: reduce) { .card { animation: none; } }
  `,
})
export class RuleSuggestionsComponent {
  readonly agentId = input.required<string>();
  private readonly about = inject(AboutYouService);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly injector = inject(Injector);

  protected readonly rules = computed(() => this.about.forAgent(this.agentId())());
  private readonly batch = computed(() => (this.rules().length ? this.agentId() : null));
  protected readonly open = signal(false);
  protected readonly error = signal<string | null>(null);
  protected readonly editing = signal<number | null>(null);
  protected readonly busy = signal(false);
  /** Unticked rules, by id. */
  protected readonly off = signal<ReadonlySet<number>>(new Set());
  private readonly edits = signal<Readonly<Record<number, string>>>({});

  protected readonly picked = computed(() => this.rules().filter((r) => !this.off().has(r.id)).length);
  protected readonly useLabel = computed(() => {
    const n = this.picked();
    if (this.rules().length === 1) return 'Use rule';
    return n === 0 ? 'Use rules' : n === 1 ? 'Use 1 rule' : `Use ${n} rules`;
  });

  constructor() {
    // Back to the quiet line for another tab, and once every rule is answered.
    effect(() => {
      this.batch();
      this.open.set(false);
      this.error.set(null);
      this.editing.set(null);
    });
  }

  protected text(r: RuleSuggestionDto): string {
    return this.edits()[r.id] ?? r.text;
  }

  protected toggle(id: number): void {
    const off = new Set(this.off());
    if (!off.delete(id)) off.add(id);
    this.off.set(off);
  }

  protected edit(id: number): void {
    this.editing.set(id);
    this.focus('.edit');
  }

  /** Blank text keeps what was there. */
  protected save(r: RuleSuggestionDto, value: string): void {
    if (this.editing() !== r.id) return;
    this.editing.set(null);
    const text = value.trim();
    if (text) this.edits.update((all) => ({ ...all, [r.id]: text }));
  }

  protected onEditKey(e: KeyboardEvent, r: RuleSuggestionDto, field: HTMLInputElement): void {
    if (e.isComposing || (e.key !== 'Enter' && e.key !== 'Escape')) return;
    e.preventDefault();
    // Esc here must not also stop the turn.
    e.stopPropagation();
    if (e.key === 'Enter') this.save(r, field.value);
    else this.editing.set(null);
    this.focus(`[data-rule="${r.id}"]`);
  }

  /**
   * Use the ticked rules and turn down the rest, or turn them all down. One
   * failure stops it: the rules not answered yet stay, with the reason.
   */
  protected async answer(use: boolean): Promise<void> {
    if (this.busy()) return;
    const all = this.rules().map((r) => ({ id: r.id, text: this.text(r), use: use && !this.off().has(r.id) }));
    this.busy.set(true);
    this.error.set(null);
    try {
      // Used ones first: if one can't be saved, nothing has been turned down.
      for (const r of [...all.filter((r) => r.use), ...all.filter((r) => !r.use)]) {
        await this.about.answer(r.id, r.use, r.text);
      }
    } catch (e) {
      this.error.set(typeof e === 'string' ? e : e instanceof Error ? e.message : 'Could not answer.');
    } finally {
      this.busy.set(false);
    }
  }

  private focus(selector: string): void {
    afterNextRender(() => this.el.nativeElement.querySelector<HTMLElement>(selector)?.focus(), { injector: this.injector });
  }
}
