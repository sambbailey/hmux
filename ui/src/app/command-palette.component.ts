import {
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  afterNextRender,
  afterRenderEffect,
  computed,
  input,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { AgentDto } from './api.service';
import { AgentIconComponent } from './agent-icon.component';
import { BRAND_ICONS } from './brand-icons';
import { filterPalette, PaletteItem } from './palette';

/** A palette row; agents carry their DTO for the kind icon, projects their tile. */
export interface PaletteEntry extends PaletteItem {
  agent?: AgentDto;
  tile?: { initials: string; colour: string };
  /** Leading glyph for actions. */
  icon?: 'plus' | 'terminal' | 'claude' | 'gear' | 'folder' | 'home';
}

/** ⌘K: a centred modal with a fuzzy-filtered list. Enter runs, Esc closes, arrows move. */
@Component({
  selector: 'hmx-command-palette',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [AgentIconComponent],
  template: `
    <div class="backdrop" (pointerdown)="onBackdrop($event)">
      <div class="dialog" role="dialog" aria-modal="true" aria-label="Command palette">
        <div class="field">
          <svg aria-hidden="true" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="11" cy="11" r="7"></circle><path d="m20 20-3.5-3.5"></path></svg>
          <input
            #q
            type="text"
            role="combobox"
            aria-expanded="true"
            aria-controls="cp-list"
            aria-autocomplete="list"
            [attr.aria-activedescendant]="results().length ? 'cp-opt-' + active() : null"
            placeholder="Switch agent or project, or run a command…"
            spellcheck="false"
            autocomplete="off"
            [value]="query()"
            (input)="onInput(q.value)"
            (keydown)="onKeydown($event)"
          />
          <span class="esc mono" aria-hidden="true">esc</span>
        </div>
        <div class="list" id="cp-list" role="listbox" aria-label="Results" #list>
          @for (it of results(); track it.id; let i = $index) {
            @if (i === 0 || results()[i - 1].group !== it.group) {
              <div class="group" role="presentation">{{ it.group }}</div>
            }
            <div
              class="item"
              role="option"
              [id]="'cp-opt-' + i"
              [class.active]="i === active()"
              [attr.aria-selected]="i === active()"
              (pointermove)="active.set(i)"
              (click)="runAt(i)"
            >
              <span class="lead" aria-hidden="true">
                @if (it.agent; as a) {
                  <hmx-agent-icon [agent]="a" />
                } @else if (it.tile; as t) {
                  <span class="tile" [style.--tint]="t.colour">{{ t.initials }}</span>
                } @else {
                  @switch (it.icon) {
                    @case ('claude') {
                      <svg width="14" height="14" viewBox="0 0 24 24" class="ic-claude"><path [attr.d]="claudePath" fill="currentColor"/></svg>
                    }
                    @case ('terminal') {
                      <svg width="14" height="14" viewBox="0 0 16 16"><path d="M2.5 4l4 4-4 4M8.5 12.5h5.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>
                    }
                    @case ('gear') {
                      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/></svg>
                    }
                    @case ('folder') {
                      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/><path d="M12 11v5M9.5 13.5h5"/></svg>
                    }
                    @case ('home') {
                      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M3 11.5 12 4l9 7.5"/><path d="M5.5 10v9.5h13V10"/><path d="M10 19.5v-5h4v5"/></svg>
                    }
                    @default {
                      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M12 5v14M5 12h14"></path></svg>
                    }
                  }
                }
              </span>
              <span class="label">{{ it.label }}</span>
              @if (it.detail) {
                <span class="detail">{{ it.detail }}</span>
              }
              @if (it.hint) {
                <span class="hint" [class.mono]="isKey(it.hint)">{{ it.hint }}</span>
              }
            </div>
          } @empty {
            <div class="none">No matches</div>
          }
        </div>
      </div>
    </div>
  `,
  styles: `
    :host { position: fixed; inset: 0; z-index: 50; }
    .backdrop {
      position: absolute; inset: 0; display: flex; justify-content: center; align-items: flex-start;
      padding: 96px 16px 16px; background: color-mix(in srgb, var(--shade) 50%, transparent); animation: fade 120ms var(--ease);
    }
    .dialog {
      width: 600px; max-width: 100%; max-height: min(460px, calc(100vh - 128px)); display: flex; flex-direction: column;
      background: var(--sidebar-bg); border: 1px solid var(--border); border-radius: 14px; box-shadow: var(--shadow-pop);
      overflow: hidden; animation: pop 140ms var(--ease);
    }
    @keyframes fade { from { opacity: 0; } }
    @keyframes pop { from { opacity: 0; transform: translateY(-6px) scale(0.99); } }
    .field { flex: none; display: flex; align-items: center; gap: 10px; min-height: 50px; padding: 0 16px; border-bottom: 1px solid var(--hairline); color: var(--text-3); }
    input {
      flex: 1; min-width: 0; height: 100%; padding: 0; border: 0; outline: none; background: none;
      font: inherit; font-size: calc(14px * var(--text-scale, 1)); color: var(--text); user-select: text; -webkit-user-select: text;
    }
    input::placeholder { color: var(--text-3); }
    .esc { font-size: calc(11px * var(--text-scale, 1)); padding: 0 6px; line-height: calc(18px * var(--text-scale, 1)); border-radius: 5px; border: 1px solid var(--border); }
    .list { flex: 1; min-height: 0; overflow: hidden auto; padding: 6px; }
    .group { padding: 10px 10px 4px; font-size: calc(11px * var(--text-scale, 1)); font-weight: 500; color: var(--text-3); }
    .group:first-child { padding-top: 4px; }
    .item {
      --icon-cut: var(--sidebar-bg);
      display: flex; align-items: center; gap: 10px; min-height: 34px; padding: 0 10px; border-radius: 8px; color: var(--text-2);
    }
    .item.active { --icon-cut: var(--selected); background: var(--selected); color: var(--text); }
    .lead { flex: none; display: grid; place-items: center; width: 18px; color: var(--text-3); }
    .lead .ic-claude { color: var(--brand-claude); }
    .tile {
      display: grid; place-items: center; width: 18px; height: 18px; border-radius: 5px;
      background: color-mix(in srgb, var(--tint) 13%, var(--sidebar-bg)); color: color-mix(in oklab, var(--tint) var(--ident-strength), var(--text)); font-size: calc(9px * var(--text-scale, 1)); font-weight: 600;
    }
    .label { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .detail { flex: 1 1 0; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .hint { flex: none; margin-left: auto; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .hint.mono { font-size: calc(11px * var(--text-scale, 1)); }
    .item.active .hint { color: var(--text-2); }
    .none { padding: 18px 10px; color: var(--text-3); text-align: center; }
    @media (prefers-reduced-motion: reduce) { .backdrop, .dialog { animation: none; } }
  `,
})
export class CommandPaletteComponent {
  protected readonly claudePath = BRAND_ICONS.claude.path;
  readonly items = input.required<PaletteEntry[]>();
  readonly close = output<void>();

  readonly query = signal('');
  readonly active = signal(0);
  readonly results = computed(() => filterPalette(this.items(), this.query()));

  private readonly inputRef = viewChild.required<ElementRef<HTMLInputElement>>('q');
  private readonly listRef = viewChild.required<ElementRef<HTMLElement>>('list');

  constructor() {
    afterNextRender(() => this.inputRef().nativeElement.focus());
    afterRenderEffect(() => {
      const i = this.active();
      this.listRef().nativeElement.querySelector(`#cp-opt-${i}`)?.scrollIntoView?.({ block: 'nearest' });
    });
  }

  /** Shortcut hints (⌘T) are mono; status words are not. */
  protected isKey(hint: string): boolean {
    return /^[⌘⇧⌥]/.test(hint);
  }

  onInput(value: string): void {
    this.query.set(value);
    this.active.set(0);
  }

  runAt(i: number): void {
    const it = this.results()[i];
    if (!it) return;
    this.close.emit();
    it.run();
  }

  onKeydown(e: KeyboardEvent): void {
    const n = this.results().length;
    switch (e.key) {
      case 'ArrowDown':
        if (n) this.active.update((i) => (i + 1) % n);
        break;
      case 'ArrowUp':
        if (n) this.active.update((i) => (i - 1 + n) % n);
        break;
      case 'Enter':
        this.runAt(this.active());
        break;
      case 'Escape':
        this.close.emit();
        break;
      default:
        return;
    }
    e.preventDefault();
    e.stopPropagation();
  }

  protected onBackdrop(e: PointerEvent): void {
    if (e.target === e.currentTarget) this.close.emit();
  }
}
