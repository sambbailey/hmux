import {
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  afterRenderEffect,
  computed,
  effect,
  inject,
  input,
  output,
  signal,
  untracked,
  viewChild,
} from '@angular/core';
import type { AgentDto } from './api.service';
import { PICKER_STYLES } from './picker-styles';
import { ClaudeModels, HELD_HINT, canHoldPick, DEFAULT_MODEL, FAVORITE_MODELS, MODELS, ModelChoice, ModelSwitcher, canSwitchModel, chosenValue } from './model';

/** One clickable row of the panel; `key` is unique (a model can be in both sections). */
interface Row {
  key: string;
  model: ModelChoice;
}
interface Section {
  title: string;
  rows: Row[];
}

/** Gap between the pill and the panel above it. */
const GAP = 6;

/** Every whitespace-separated word of `q` appears in the model's name, note or value. */
export function matchesModel(m: ModelChoice, q: string): boolean {
  const hay = `${m.label} ${m.note ?? ''} ${m.value}`.toLowerCase();
  return q
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((w) => hay.includes(w));
}

/**
 * Pane-footer model switcher: a pill (the usage meter's look) reading
 * "Opus 5.5 ⌃" ("Default · Opus 5.5 ⌃" on Claude Code's default) that opens
 * a panel upward with a search field, Favorites and All models. The ✓ (and
 * the starting highlight) is on the agent's choice, not the reported model. Type to filter; ↑/↓, Enter and Esc work from the field. Picking
 * types `/model <value>` into the agent's pane — only while the agent is idle
 * or done; otherwise rows are disabled under a note. The picked name shows
 * dimmed until the statusline confirms it.
 */
@Component({
  selector: 'hmx-model-picker',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    '(document:pointerdown)': 'onDocPointer($event)',
    '(document:keydown.escape)': 'onEscape()',
    '(window:resize)': 'close()',
  },
  template: `
    <button
      #btn
      type="button"
      class="hmx-pill model-btn"
      [class.pending]="shown().pending"
      [class.open]="open()"
      aria-haspopup="listbox"
      [attr.aria-expanded]="open()"
      [attr.aria-label]="'Model: ' + (shown().isDefault ? 'Default, ' : '') + shown().label + '. Change model'"
      (click)="toggle()"
    >
      @if (shown().isDefault) {
        <span class="def">Default ·</span>
      }
      <span class="name">{{ shown().label }}</span>
      <svg class="chev" width="8" height="8" viewBox="0 0 8 8" aria-hidden="true">
        <path d="M1.5 5l2.5-2.5L6.5 5" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    </button>
    @if (open()) {
      <div class="hmx-pop up panel" [style.bottom.px]="pos().bottom" [style.right.px]="pos().right">
        @if (busy()) {
          <div class="busy hmx-pop-muted" role="note">{{ busyHint }}</div>
        }
        <div class="search">
          <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><circle cx="11" cy="11" r="7"></circle><path d="m20 20-3.5-3.5"></path></svg>
          <input
            #search
            type="text"
            placeholder="Select a model…"
            aria-label="Select a model"
            role="combobox"
            aria-autocomplete="list"
            aria-expanded="true"
            aria-controls="hmx-model-list"
            [attr.aria-activedescendant]="activeRow() ? 'hmx-model-' + activeRow()!.key : null"
            spellcheck="false"
            autocomplete="off"
            [value]="query()"
            (input)="onQuery($any($event.target).value)"
            (keydown)="onKey($event)"
          />
        </div>
        <div class="list" id="hmx-model-list" role="listbox" aria-label="Models" #list>
          @for (s of sections(); track s.title) {
            <div class="section" role="group" [attr.aria-label]="s.title">
              <div class="sec-title hmx-pop-muted" aria-hidden="true">{{ s.title }}</div>
              @for (r of s.rows; track r.key) {
                <button
                  type="button"
                  role="option"
                  tabindex="-1"
                  class="row"
                  [id]="'hmx-model-' + r.key"
                  [attr.data-key]="r.key"
                  [attr.data-value]="r.model.value"
                  [class.active]="r.key === activeRow()?.key"
                  [attr.aria-selected]="r.model.value === current()"
                  [disabled]="stopped()"
                  (pointermove)="hover(r)"
                  (click)="pick(r.model)"
                >
                  <span class="label">{{ r.model.label }}</span>
                  @if (r.model.note) {
                    <span class="note">({{ r.model.note }})</span>
                  }
                  @if (r.model.value === defaultValue && resolved()) {
                    <span class="resolved">· {{ resolved() }}</span>
                  }
                  <span class="check" aria-hidden="true">{{ r.model.value === current() ? '✓' : '' }}</span>
                </button>
              }
            </div>
          } @empty {
            <div class="none hmx-pop-muted">No models match</div>
          }
        </div>
      </div>
    }
  `,
  styles: [
    PICKER_STYLES,
    `
    .model-btn { gap: 6px; }
    .def { color: var(--text-3); }
    .model-btn.pending .name { opacity: 0.55; }

    .search {
      flex: none; display: flex; align-items: center; gap: 8px; min-height: 38px; padding: 0 14px;
      border-bottom: 1px solid var(--hairline); color: var(--text-3);
    }
    .search svg { flex: none; }
    .search input {
      flex: 1; min-width: 0; height: 100%; padding: 0; border: 0; outline: 0; background: transparent;
      font: inherit; font-size: calc(12.5px * var(--text-scale, 1)); color: var(--text);
    }
    .search input::placeholder { color: var(--text-3); }
    .section + .section { margin-top: 4px; padding-top: 4px; border-top: 1px solid var(--hairline); }
    .sec-title { padding: 8px 10px 4px; }
    .note, .resolved { color: var(--text-3); }
    .resolved { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .none { padding: 12px 10px; }
  `,
  ],
})
export class ModelPickerComponent {
  readonly agent = input.required<AgentDto>();
  /** A model was picked: the app hands the keyboard back to the terminal. */
  readonly picked = output<void>();

  private readonly switcher = inject(ModelSwitcher);
  private readonly claudeModels = inject(ClaudeModels);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly btn = viewChild.required<ElementRef<HTMLButtonElement>>('btn');
  private readonly searchEl = viewChild<ElementRef<HTMLInputElement>>('search');
  private readonly listEl = viewChild<ElementRef<HTMLElement>>('list');

  protected readonly busyHint = HELD_HINT;
  protected readonly defaultValue = DEFAULT_MODEL;
  readonly open = signal(false);
  readonly query = signal('');
  readonly active = signal(0);
  /** Distance from the window's bottom/right edges: the panel grows upward from the pill. */
  readonly pos = signal({ bottom: 0, right: 0 });
  /** Mid-task: picks are held, not sent. */
  readonly busy = computed(() => canHoldPick(this.agent()));
  /** Process gone: nothing can be picked. */
  readonly stopped = computed(() => !canSwitchModel(this.agent()) && !canHoldPick(this.agent()));
  readonly shown = computed(() => {
    this.switcher.pending();
    this.switcher.choices();
    return this.switcher.display(this.agent());
  });
  /** The value the agent chose (or was just switched to), for the check mark. */
  readonly current = computed(() => {
    const p = this.switcher.pending()[this.agent().id];
    if (this.shown().pending && p) return p.value;
    this.switcher.choices();
    return chosenValue(this.switcher.withChoice(this.agent()));
  });
  /** On Default: the model it resolved to, shown after the Default row. */
  readonly resolved = computed(() => (this.current() === DEFAULT_MODEL ? (this.agent().model ?? null) : null));
  readonly sections = computed<Section[]>(() => {
    const q = this.query();
    const rows = (prefix: string, ms: readonly ModelChoice[]): Row[] =>
      ms.filter((m) => matchesModel(m, q)).map((model) => ({ key: `${prefix}-${model.value}`, model }));
    const all = MODELS();
    const favs = all.filter((m) => FAVORITE_MODELS.includes(m.value));
    return [
      { title: 'Favorites', rows: rows('fav', favs) },
      { title: 'All models', rows: rows('all', all) },
    ].filter((s) => s.rows.length > 0);
  });
  private readonly rows = computed(() => this.sections().flatMap((s) => s.rows));
  readonly activeRow = computed<Row | null>(() => this.rows()[this.active()] ?? null);

  constructor() {
    // Autofocus the search field when the panel opens.
    afterRenderEffect(() => this.searchEl()?.nativeElement.focus());
    // A pick made mid-task goes out once the agent is back at its prompt.
    effect(() => {
      const a = this.agent();
      this.switcher.held();
      untracked(() => void this.switcher.flush(a).catch((e) => console.warn('model switch failed', e)));
    });
  }

  toggle(): void {
    if (this.open()) {
      this.close();
      return;
    }
    // Pick up a model Claude Code learned since (cached server-side, so cheap).
    void this.claudeModels.refresh();
    const r = this.btn().nativeElement.getBoundingClientRect();
    this.pos.set({ bottom: Math.round(window.innerHeight - r.top + GAP), right: Math.round(window.innerWidth - r.right) });
    this.query.set('');
    // Start on the chosen row, so the highlight and the ✓ agree.
    this.active.set(Math.max(0, this.rows().findIndex((r) => r.model.value === this.current())));
    this.open.set(true);
    this.scrollActive();
  }

  close(): void {
    this.open.set(false);
  }

  onQuery(q: string): void {
    this.query.set(q);
    this.active.set(0);
  }

  hover(r: Row): void {
    const i = this.rows().findIndex((x) => x.key === r.key);
    if (i >= 0) this.active.set(i);
  }

  onKey(e: KeyboardEvent): void {
    const n = this.rows().length;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (!n) return;
      this.active.update((i) => (i + (e.key === 'ArrowDown' ? 1 : n - 1)) % n);
      this.scrollActive();
    } else if (e.key === 'Enter') {
      e.preventDefault();
      const r = this.activeRow();
      if (r) void this.pick(r.model);
    }
  }

  onEscape(): void {
    if (!this.open()) return;
    this.close();
    this.btn().nativeElement.focus();
  }

  async pick(m: ModelChoice): Promise<void> {
    if (this.stopped()) return;
    this.close();
    this.picked.emit();
    if (this.switcher.hold(this.agent(), m)) return;
    try {
      await this.switcher.choose(this.agent(), m);
    } catch (e) {
      console.warn('model switch failed', e);
    }
  }

  onDocPointer(e: Event): void {
    if (this.open() && !this.host.nativeElement.contains(e.target as Node)) this.close();
  }

  private scrollActive(): void {
    const key = this.activeRow()?.key;
    queueMicrotask(() => {
      const el = this.listEl()?.nativeElement.querySelector<HTMLElement>(`[data-key="${key}"]`);
      el?.scrollIntoView?.({ block: 'nearest' });
    });
  }
}
