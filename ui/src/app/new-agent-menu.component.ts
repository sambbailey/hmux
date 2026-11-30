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
import { AgentKind } from './api.service';

interface Entry {
  kind: AgentKind;
  label: string;
  hint: string;
}

/** The + menu's entries (the shortcuts are handled by the app's keydown). */
const ENTRIES: Entry[] = [
  { kind: 'claude', label: 'Claude Code', hint: '⌘T' },
  { kind: 'shell', label: 'Terminal', hint: '⇧⌘T' },
];

/**
 * Title-bar "+" button: opens a panel under an "Agents" heading listing Claude
 * Code and Terminal with hmux's own icons (a native menu would get macOS's).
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
              @if (e.kind === 'claude') {
                <svg class="ic-claude" width="14" height="14" viewBox="0 0 16 16"><path d="M8 1.25v4.25M8 10.5v4.25M1.25 8H5.5M10.5 8h4.25M3.2 3.2l3 3M9.8 9.8l3 3M12.8 3.2l-3 3M6.2 9.8l-3 3" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/></svg>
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
    .head { padding: 6px 10px; font-size: 11px; font-weight: 500; color: var(--text-3); }
    .row {
      display: flex; align-items: center; gap: 10px; height: 34px; padding: 0 10px 0 8px; border-radius: 8px;
      color: var(--text-2); font-size: 13px; font-weight: 500;
    }
    .row.active { background: var(--selected); color: var(--text); }
    .lead { flex: none; display: grid; place-items: center; width: 14px; height: 14px; }
    .lead svg { display: block; }
    .ic-claude { color: #c96f50; }
    .ic-shell { color: #8a8a93; }
    .label { flex: 1; min-width: 0; white-space: nowrap; }
    .hint { flex: none; font-size: 11px; color: var(--text-3); }
    @media (prefers-reduced-motion: reduce) { .panel { animation: none; } }
  `,
})
export class NewAgentMenuComponent {
  readonly pick = output<AgentKind>();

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
      this.active.set(0);
      this.open.set(true);
    }
  }

  close(refocus = false): void {
    this.open.set(false);
    if (refocus) this.triggerRef().nativeElement.focus();
  }

  choose(kind: AgentKind): void {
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
