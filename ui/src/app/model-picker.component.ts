import { ChangeDetectionStrategy, Component, ElementRef, computed, inject, input, output, signal, viewChild } from '@angular/core';
import type { AgentDto } from './api.service';
import { BUSY_HINT, MODEL_CHOICES, ModelChoice, ModelSwitcher, aliasOf, canSwitchModel } from './model';

/**
 * Status-line model switcher: a muted "Opus 5.5 ⌄" button that opens a
 * small card (styled like the usage card) listing Opus / Sonnet / Haiku /
 * Default. Picking one types `/model <alias>` into the agent's pane — only
 * while the agent is idle or done; otherwise the items are disabled with a
 * hint. The picked name shows dimmed until the statusline confirms it.
 */
@Component({
  selector: 'hmx-model-picker',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    '(document:pointerdown)': 'onDocPointer($event)',
    '(document:keydown.escape)': 'close()',
    '(window:resize)': 'close()',
  },
  template: `
    <button
      #btn
      type="button"
      class="model-btn"
      [class.pending]="shown().pending"
      [class.open]="open()"
      aria-haspopup="menu"
      [attr.aria-expanded]="open()"
      [attr.aria-label]="'Model: ' + shown().label + '. Change model'"
      (click)="toggle()"
    >
      <span class="name">{{ shown().label }}</span>
      <svg class="chev" width="8" height="8" viewBox="0 0 8 8" aria-hidden="true">
        <path d="M1.5 3l2.5 2.5L6.5 3" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    </button>
    @if (open()) {
      <div class="card" role="menu" aria-label="Model" [style.top.px]="pos().top" [style.left.px]="pos().left">
        @for (c of choices; track c.alias) {
          <button
            type="button"
            role="menuitemradio"
            class="item"
            [attr.data-alias]="c.alias"
            [attr.aria-checked]="c.alias === current()"
            [disabled]="busy()"
            (click)="pick(c)"
          >
            <span class="check" aria-hidden="true">{{ c.alias === current() ? '✓' : '' }}</span>
            <span>{{ c.label }}</span>
          </button>
        }
        @if (busy()) {
          <div class="hint">{{ busyHint }}</div>
        }
      </div>
    }
  `,
  styles: `
    :host { position: relative; display: flex; flex: none; align-items: center; }
    .model-btn {
      display: flex; align-items: center; gap: 4px; height: 22px; padding: 0 6px; margin: 0 -2px;
      font: inherit; font-size: 12px; color: var(--text-3); background: transparent; border: 0; border-radius: 5px;
      cursor: default; transition: color 120ms var(--ease), background-color 120ms var(--ease);
    }
    .model-btn:hover, .model-btn.open { color: var(--text); background: var(--hover, rgba(255, 255, 255, 0.05)); }
    .model-btn:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .model-btn.pending .name { opacity: 0.55; }
    .chev { flex: none; opacity: 0.8; }

    .card {
      position: fixed; z-index: 30; min-width: 168px; box-sizing: border-box; padding: 4px;
      display: flex; flex-direction: column;
      background: #111113; border: 1px solid var(--border); border-radius: 10px;
      box-shadow: var(--shadow-pop, 0 12px 32px rgba(0, 0, 0, 0.5)); animation: pop 140ms var(--ease);
      cursor: default; user-select: none; -webkit-user-select: none;
    }
    @keyframes pop { from { opacity: 0; transform: translateY(-4px); } }
    .item {
      display: flex; align-items: center; gap: 6px; height: 28px; padding: 0 10px 0 6px; border: 0; border-radius: 6px;
      font: inherit; font-size: 12.5px; color: var(--text); background: transparent; text-align: left;
    }
    .item:hover:not(:disabled) { background: #1c1c20; }
    .item:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .item:disabled { color: var(--text-3); }
    .check { width: 14px; text-align: center; color: var(--text-2); font-size: 11px; }
    .hint {
      margin: 4px 2px 0; padding: 8px 8px 6px; border-top: 1px solid var(--hairline, #1c1c20);
      font-size: 11.5px; color: var(--text-3); white-space: normal; max-width: 200px;
    }
    @media (prefers-reduced-motion: reduce) {
      .card { animation: none; }
      .model-btn { transition: none; }
    }
  `,
})
export class ModelPickerComponent {
  readonly agent = input.required<AgentDto>();
  /** A model was picked: the app hands the keyboard back to the terminal. */
  readonly picked = output<void>();

  private readonly switcher = inject(ModelSwitcher);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly btn = viewChild.required<ElementRef<HTMLButtonElement>>('btn');

  protected readonly choices = MODEL_CHOICES;
  protected readonly busyHint = BUSY_HINT;
  readonly open = signal(false);
  readonly pos = signal({ top: 0, left: 0 });
  readonly busy = computed(() => !canSwitchModel(this.agent()));
  readonly shown = computed(() => {
    this.switcher.pending();
    return this.switcher.display(this.agent());
  });
  /** The alias the agent is on (or was just switched to), for the check mark. */
  readonly current = computed(() => {
    const p = this.switcher.pending()[this.agent().id];
    if (this.shown().pending && p) return p.alias;
    const a = this.agent();
    return aliasOf(a.modelId) ?? aliasOf(a.model);
  });

  toggle(): void {
    if (this.open()) {
      this.close();
      return;
    }
    const r = this.btn().nativeElement.getBoundingClientRect();
    this.pos.set({ top: Math.round(r.bottom + 4), left: Math.round(r.left) });
    this.open.set(true);
  }

  close(): void {
    this.open.set(false);
  }

  async pick(c: ModelChoice): Promise<void> {
    if (this.busy()) return;
    this.close();
    this.picked.emit();
    try {
      await this.switcher.choose(this.agent(), c);
    } catch (e) {
      console.warn('model switch failed', e);
    }
  }

  onDocPointer(e: Event): void {
    if (this.open() && !this.host.nativeElement.contains(e.target as Node)) this.close();
  }
}
