import { BRAND_ICONS } from './brand-icons';
import { TERMINAL_ICON } from './terminal-icon';
import { ChangeDetectionStrategy, Component, input, output, signal } from '@angular/core';
import { NewAgentKind } from './api.service';
import { SimIconComponent } from './sim/sim-icon.component';
import { HARNESSES, Harness } from './harness';

interface Entry {
  kind: NewAgentKind;
  label: string;
  /** What the tab opens, so the two Claude rows read apart. */
  sub: string;
  hint: string;
  harness?: Harness;
}

/** The entries (the shortcuts are handled by the app's keydown). */
const ENTRIES: Entry[] = [
  { kind: 'acp', label: 'Claude', sub: 'Chat view', hint: '⌘T' },
  { kind: 'claude', label: 'Claude Code', sub: 'In a terminal', hint: '⌥⌘T' },
  { kind: 'codex', label: 'Codex', sub: 'Agent CLI', hint: '⌥⌘C', harness: HARNESSES.codex },
  { kind: 'grok', label: 'Grok Build', sub: 'Agent CLI', hint: '⌥⌘G', harness: HARNESSES.grok },
  { kind: 'shell', label: 'Terminal', sub: 'Plain shell', hint: '⇧⌘T' },
];

/** Each row's shortcut split into keys, one keycap each. */
const KEYS: string[][] = ENTRIES.map((e) => [...e.hint]);

const DEFAULT_INDEX = ENTRIES.findIndex((e) => e.kind === 'acp');

let nextId = 0;

/**
 * The list of agent kinds (Claude, Claude Code, Codex, Grok Build, Terminal) shared by the title-bar "+" popout
 * and the empty-workspace screen. Arrows + Enter/Space pick when it has focus; a click picks too.
 */
@Component({
  selector: 'hmx-agent-kind-list',
  imports: [SimIconComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    role: 'menu',
    tabindex: '0',
    '[attr.aria-activedescendant]': 'idPrefix + active()',
    '(keydown)': 'onKeydown($event)',
  },
  template: `
    @for (e of entries; track e.kind; let i = $index) {
      <div
        class="row"
        role="menuitem"
        [id]="idPrefix + i"
        [class.active]="active() === i"
        (pointerenter)="active.set(i)"
        (click)="pick.emit(e.kind)"
      >
        <span class="lead" aria-hidden="true">
          @if (e.harness; as h) {
            <svg class="ic-harness" [class]="'ic-' + h.id" width="14" height="14" viewBox="0 0 24 24"><path [attr.d]="h.icon" fill="currentColor" fill-rule="evenodd"/></svg>
          } @else if (e.kind !== 'shell') {
            <svg class="ic-claude" width="14" height="14" viewBox="0 0 24 24"><path [attr.d]="claudePath" fill="currentColor"/></svg>
          } @else {
            <svg class="ic-shell" width="14" height="14" viewBox="0 0 16 16"><path [attr.d]="terminalPath" fill="currentColor" fill-rule="evenodd"/></svg>
          }
        </span>
        <span class="text">
          <span class="label">{{ e.label }}</span>
          <span class="sub">{{ e.sub }}</span>
        </span>
        <span class="hint" aria-hidden="true">@for (k of keys[i]; track $index) {<kbd>{{ k }}</kbd>}</span>
      </div>
    }
    @if (simulators()) {
      <div class="row" role="menuitem" [id]="idPrefix + entries.length" [class.active]="active() === entries.length" (pointerenter)="active.set(entries.length)" (click)="simulator.emit()">
        <hmx-sim-icon class="ic-shell" aria-hidden="true" />
        <span class="text">
          <span class="label">Simulator</span>
          <span class="sub">iPhone or iPad</span>
        </span>
      </div>
    }
  `,
  styles: `
    :host { display: flex; flex-direction: column; gap: 2px; outline: none; }
    .row {
      display: flex; align-items: center; gap: 10px; min-height: 44px; padding: 0 10px 0 8px; border-radius: 6px;
      color: var(--text-2);
    }
    .row.active { background: var(--selected); color: var(--text); }
    .lead { flex: none; display: grid; place-items: center; width: 14px; height: 14px; }
    .lead svg { display: block; }
    .ic-claude { color: var(--brand-claude); }
    .ic-shell { color: var(--icon-dim); }
    .ic-harness { color: var(--icon-dim); }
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
  `,
})
export class AgentKindListComponent {
  protected readonly claudePath = BRAND_ICONS.claude.path;
  protected readonly terminalPath = TERMINAL_ICON;
  protected readonly entries = ENTRIES;
  protected readonly keys = KEYS;
  protected readonly idPrefix = `akl-${nextId++}-opt-`;

  /** Ends with a row that opens a simulator. */
  readonly simulators = input(false);
  readonly simulator = output<void>();
  readonly pick = output<NewAgentKind>();
  /** The ⌘T entry (Claude chat) is the default pick. */
  readonly active = signal(DEFAULT_INDEX);

  reset(): void {
    this.active.set(DEFAULT_INDEX);
  }

  /** Handles arrows and Enter/Space; returns whether the key was handled. */
  onKeydown(e: KeyboardEvent): boolean {
    const n = ENTRIES.length + (this.simulators() ? 1 : 0);
    switch (e.key) {
      case 'ArrowDown':
        this.active.update((i) => (i + 1) % n);
        break;
      case 'ArrowUp':
        this.active.update((i) => (i - 1 + n) % n);
        break;
      case 'Enter':
      case ' ':
        if (this.active() < ENTRIES.length) this.pick.emit(ENTRIES[this.active()].kind);
        else this.simulator.emit();
        break;
      default:
        return false;
    }
    e.preventDefault();
    e.stopPropagation();
    return true;
  }
}
