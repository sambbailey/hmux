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
                      <svg width="14" height="14" viewBox="0 0 24 24" class="ic-claude"><path d="m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z" fill="currentColor"/></svg>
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
