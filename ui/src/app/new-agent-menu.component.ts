import { BRAND_ICONS } from './brand-icons';
import {
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  afterRenderEffect,
  inject,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { NewAgentKind } from './api.service';

interface Entry {
  kind: NewAgentKind;
  label: string;
  hint: string;
}

/** The + menu's entries (the shortcuts are handled by the app's keydown). */
const ENTRIES: Entry[] = [
  { kind: 'acp', label: 'Claude', hint: '⌥⌘T' },
  { kind: 'cursor', label: 'Cursor', hint: '' },
  { kind: 'claude', label: 'Claude Code', hint: '⌘T' },
  { kind: 'shell', label: 'Terminal', hint: '⇧⌘T' },
];

/**
 * Title-bar "+" button: opens a panel under an "Agents" heading listing Claude, Cursor,
 * Claude Code and Terminal with hmux's own icons (a native menu would get macOS's).
 * Arrows + Enter pick, Esc closes, a click outside closes.
 */
@Component({
  selector: 'hmx-new-agent-menu',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '(document:pointerdown)': 'onDocPointer($event)' },
  template: `
    <button
      #trigger
      type="button"
      class="new"
      [class.open]="open()"
      title="New agent (⌘T) or terminal (⇧⌘T)"
      aria-label="New agent"
      aria-haspopup="menu"
      [attr.aria-expanded]="open()"
      (click)="toggle()"
    >
      <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M12 5v14M5 12h14"></path></svg>
    </button>
    @if (open()) {
      <div
        #panel
        class="panel"
        role="menu"
        aria-label="Agents"
        tabindex="-1"
        [attr.aria-activedescendant]="'na-opt-' + active()"
        (keydown)="onKeydown($event)"
      >
        <div class="head">Agents</div>
        @for (e of entries; track e.kind; let i = $index) {
          <div
            class="row"
            role="menuitem"
            [id]="'na-opt-' + i"
            [class.active]="active() === i"
            (pointerenter)="active.set(i)"
            (click)="choose(e.kind)"
          >
            <span class="lead" aria-hidden="true">
              @if (e.kind === 'cursor') {
                <svg class="ic-cursor" width="14" height="14" viewBox="0 0 24 24"><path [attr.d]="cursorPath" fill="currentColor"/></svg>
              } @else if (e.kind !== 'shell') {
                <svg class="ic-claude" width="14" height="14" viewBox="0 0 24 24"><path [attr.d]="claudePath" fill="currentColor"/></svg>
                @if (e.kind === 'claude') {
                  <span class="ic-term" aria-hidden="true"><svg width="6" height="6" viewBox="0 0 6 6"><path d="M1 1.2 2.6 3 1 4.8M3.4 5h1.8" fill="none" stroke="currentColor" stroke-width="1.1" stroke-linecap="round" stroke-linejoin="round"/></svg></span>
                }
              } @else {
                <svg class="ic-shell" width="14" height="14" viewBox="0 0 16 16"><path d="M2.5 4l4 4-4 4M8.5 12.5h5.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>
              }
            </span>
            <span class="label">{{ e.label }}</span>
            <span class="hint mono" aria-hidden="true">{{ e.hint }}</span>
          </div>
        }
      </div>
    }
  `,
  styles: `
    :host { position: relative; display: flex; flex: none; align-items: center; }
    button { font: inherit; color: inherit; cursor: default; }
    .new {
      display: grid; place-items: center; width: 30px; height: 30px; padding: 0; margin-left: 2px;
      border: none; border-radius: 8px; background: transparent; color: var(--text-2);
      transition: background-color 120ms var(--ease), color 120ms var(--ease);
    }
    .new:hover { background: var(--hover); color: var(--text); }
    .new:active, .new.open { background: var(--selected); color: var(--text); }
    .new:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .panel {
      position: absolute; z-index: 30; top: calc(100% + 4px); left: 0; width: 220px;
      box-sizing: border-box; padding: 6px; outline: none;
      background: var(--sidebar-bg); border: 1px solid var(--border); border-radius: 12px;
      box-shadow: var(--shadow-pop); animation: pop 140ms var(--ease);
    }
    @keyframes pop { from { opacity: 0; transform: translateY(-4px); } }
    .head { padding: 6px 10px; font-size: calc(11px * var(--text-scale, 1)); font-weight: 500; color: var(--text-3); }
    .row {
      display: flex; align-items: center; gap: 10px; min-height: 34px; padding: 0 10px 0 8px; border-radius: 8px;
      color: var(--text-2); font-size: calc(13px * var(--text-scale, 1)); font-weight: 500;
    }
    .row.active { background: var(--selected); color: var(--text); }
    .lead { position: relative; flex: none; display: grid; place-items: center; width: 14px; height: 14px; }
    .ic-term {
      position: absolute; left: -3px; top: -3px; display: grid; place-items: center; width: 8px; height: 8px;
      border-radius: 2.5px; background: var(--sidebar-bg); color: var(--text-2);
    }
    .ic-term svg { display: block; }
    .lead svg { display: block; }
    .ic-claude { color: var(--brand-claude); }
    .ic-shell { color: var(--icon-dim); }
    .ic-cursor { color: var(--text-2); }
    .label { min-width: 0; white-space: nowrap; }
    .hint { margin-left: auto; }
    .hint { flex: none; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    @media (prefers-reduced-motion: reduce) { .panel { animation: none; } }
  `,
})
export class NewAgentMenuComponent {
  protected readonly claudePath = BRAND_ICONS.claude.path;
  protected readonly cursorPath = BRAND_ICONS.cursor.path;
  readonly pick = output<NewAgentKind>();

  protected readonly entries = ENTRIES;
  readonly open = signal(false);
  readonly active = signal(0);

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly panelRef = viewChild<ElementRef<HTMLElement>>('panel');
  private readonly triggerRef = viewChild.required<ElementRef<HTMLButtonElement>>('trigger');

  constructor() {
    // Focus the panel when it opens so arrows / Enter / Esc reach it.
    afterRenderEffect(() => {
      this.panelRef()?.nativeElement.focus({ preventScroll: true });
    });
  }

  toggle(): void {
    if (this.open()) this.close();
    else {
      // Claude Code stays the default pick, as before the Claude tab existed.
      this.active.set(ENTRIES.findIndex((e) => e.kind === 'claude'));
      this.open.set(true);
    }
  }

  close(refocus = false): void {
    this.open.set(false);
    if (refocus) this.triggerRef().nativeElement.focus();
  }

  choose(kind: NewAgentKind): void {
    this.close();
    this.pick.emit(kind);
  }

  protected onKeydown(e: KeyboardEvent): void {
    const n = ENTRIES.length;
    switch (e.key) {
      case 'ArrowDown':
        this.active.update((i) => (i + 1) % n);
        break;
      case 'ArrowUp':
        this.active.update((i) => (i - 1 + n) % n);
        break;
      case 'Enter':
      case ' ':
        this.choose(ENTRIES[this.active()].kind);
        break;
      case 'Escape':
        this.close(true);
        break;
      case 'Tab':
        this.close();
        return;
      default:
        return;
    }
    e.preventDefault();
    e.stopPropagation();
  }

  protected onDocPointer(e: PointerEvent): void {
    if (this.open() && !this.host.nativeElement.contains(e.target as Node)) this.close();
  }
}
