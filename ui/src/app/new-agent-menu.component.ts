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
  /** What the tab opens, so the two Claude rows read apart. */
  sub: string;
  hint: string;
}

/** The + menu's entries (the shortcuts are handled by the app's keydown). */
const ENTRIES: Entry[] = [
  { kind: 'acp', label: 'Claude', sub: 'Chat view', hint: '⌘T' },
  { kind: 'claude', label: 'Claude Code', sub: 'In a terminal', hint: '⌥⌘T' },
  { kind: 'cursor', label: 'Cursor', sub: 'Agent CLI', hint: '' },
  { kind: 'shell', label: 'Terminal', sub: 'Plain shell', hint: '⇧⌘T' },
];

/** Each row's shortcut split into keys, one keycap each. */
const KEYS: string[][] = ENTRIES.map((e) => [...e.hint]);

/**
 * Title-bar "+" button: opens a panel listing Claude, Claude Code, Cursor and Terminal,
 * each with a caption saying what it opens, and hmux's own icons (a native menu would get macOS's).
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
      title="New Claude tab (⌘T) or terminal (⇧⌘T)"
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
              } @else {
                <svg class="ic-shell" width="14" height="14" viewBox="0 0 16 16"><path d="M2.5 4l4 4-4 4M8.5 12.5h5.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>
              }
            </span>
            <span class="text">
              <span class="label">{{ e.label }}</span>
              <span class="sub">{{ e.sub }}</span>
            </span>
            <span class="hint" aria-hidden="true">@for (k of keys[i]; track $index) {<kbd>{{ k }}</kbd>}</span>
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
      position: absolute; z-index: 30; top: calc(100% + 4px); left: 0; width: 236px;
      box-sizing: border-box; display: flex; flex-direction: column; gap: 2px; padding: 4px; outline: none;
      background: var(--pop-bg); border: 1px solid var(--border); border-radius: 10px;
      box-shadow: var(--shadow-pop); animation: pop 140ms var(--ease);
    }
    @keyframes pop { from { opacity: 0; transform: translateY(-4px); } }
    .row {
      display: flex; align-items: center; gap: 10px; min-height: 44px; padding: 0 10px 0 8px; border-radius: 6px;
      color: var(--text-2);
    }
    .row.active { background: var(--selected); color: var(--text); }
    .lead { flex: none; display: grid; place-items: center; width: 14px; height: 14px; }
    .lead svg { display: block; }
    .ic-claude { color: var(--brand-claude); }
    .ic-shell { color: var(--icon-dim); }
    .ic-cursor { color: var(--icon-dim); }
    .text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 1px; }
    .label { white-space: nowrap; font-size: calc(12.5px * var(--text-scale, 1)); }
    .sub { white-space: nowrap; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .hint { flex: none; display: flex; gap: 3px; }
    kbd {
      display: grid; place-items: center; min-width: 20px; height: 20px; padding: 0 5px; box-sizing: border-box;
      border-radius: 5px; background: var(--wash-5); box-shadow: inset 0 0 0 1px var(--border), inset 0 -1px 0 var(--divider);
      color: var(--text-2); font: 500 calc(12px * var(--text-scale, 1)) / 1 var(--font-sans);
    }
    .row.active kbd { color: var(--text); }
    @media (prefers-reduced-motion: reduce) { .panel { animation: none; } }
  `,
})
export class NewAgentMenuComponent {
  protected readonly claudePath = BRAND_ICONS.claude.path;
  protected readonly cursorPath = BRAND_ICONS.cursor.path;
  readonly pick = output<NewAgentKind>();

  protected readonly entries = ENTRIES;
  protected readonly keys = KEYS;
  readonly open = signal(false);
  readonly active = signal(0);

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly panelRef = viewChild<ElementRef<HTMLElement>>('panel');
  private readonly triggerRef = viewChild.required<ElementRef<HTMLButtonElement>>('trigger');

  constructor() {
    // Focus the panel when it opens so arrows / Enter / Esc reach it.
    afterRenderEffect(() => {
      const panel = this.panelRef()?.nativeElement;
      if (!panel) return;
      // Keep it inside the window (in the agent sidebar it opens beside the + wherever that sits).
      panel.style.translate = '';
      const r = panel.getBoundingClientRect();
      const shift = Math.max(Math.min(0, window.innerHeight - 8 - r.bottom), 8 - r.top);
      if (shift) panel.style.translate = `0 ${shift}px`;
      panel.focus({ preventScroll: true });
    });
  }

  toggle(): void {
    if (this.open()) this.close();
    else {
      // The ⌘T entry (Claude chat) is the default pick.
      this.active.set(ENTRIES.findIndex((e) => e.kind === 'acp'));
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
