import { BRAND_ICONS } from './brand-icons';
import { TERMINAL_ICON } from './terminal-icon';
import { ChangeDetectionStrategy, Component, computed, input, output, signal } from '@angular/core';
import { AGENT_IDS, REMOTE_AGENTS, agentOfKind } from './agent-setup.service';
import { AgentId, NewAgentKind } from './api.service';
import { SimIconComponent } from './sim/sim-icon.component';
import { HARNESSES, Harness } from './harness';

interface Entry {
  kind: NewAgentKind;
  label: string;
  /** What the tab opens. */
  sub: string;
  /** Its shortcut's keys, one keycap each. */
  keys: string[];
  harness?: Harness;
}

/** The entries (the shortcuts are handled by the app's keydown). Claude Code has none: run `claude` in a Terminal. */
export const AGENT_KINDS: Entry[] = [
  { kind: 'acp', label: 'Claude', sub: 'Chat view', keys: ['⌘', 'T'] },
  { kind: 'codex', label: 'Codex', sub: 'Agent CLI', keys: ['⌥', '⌘', 'C'], harness: HARNESSES.codex },
  { kind: 'grok', label: 'Grok Build', sub: 'Agent CLI', keys: ['⌥', '⌘', 'G'], harness: HARNESSES.grok },
  { kind: 'local', label: 'Local', sub: 'On this Mac', keys: [], harness: HARNESSES.local },
  { kind: 'shell', label: 'Terminal', sub: 'Plain shell', keys: ['⇧', '⌘', 'T'] },
];

let nextId = 0;

/**
 * What a new tab can be: the added agents (Claude, Codex, Grok Build, Local) and a terminal. Shared by the
 * title-bar "+" popout and the empty-workspace screen. Arrows + Enter/Space pick when it has focus; a click picks too.
 */
@Component({
  selector: 'hmx-agent-kind-list',
  imports: [SimIconComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    role: 'menu',
    tabindex: '0',
    '[attr.aria-activedescendant]': 'idPrefix + current()',
    '(keydown)': 'onKeydown($event)',
  },
  template: `
    @for (e of entries(); track e.kind; let i = $index) {
      <div
        class="row"
        role="menuitem"
        [id]="idPrefix + i"
        [class.active]="current() === i"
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
        <span class="hint" aria-hidden="true">@for (k of e.keys; track $index) {<kbd>{{ k }}</kbd>}</span>
      </div>
    }
    @if (simulators()) {
      <div class="row" role="menuitem" [id]="idPrefix + entries().length" [class.active]="current() === entries().length" (pointerenter)="active.set(entries().length)" (click)="simulator.emit()">
        <hmx-sim-icon class="ic-shell" aria-hidden="true" />
        <span class="text">
          <span class="label">Simulator</span>
          <span class="sub">iPhone or iPad</span>
        </span>
      </div>
    }
    @if (canAdd()) {
      <div class="sep" role="separator"></div>
      <div class="row add" role="menuitem" [id]="idPrefix + (count() - 1)" [class.active]="current() === count() - 1" (pointerenter)="active.set(count() - 1)" (click)="addAgent.emit()">
        <span class="lead" aria-hidden="true"><svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M8 3.5v9M3.5 8h9"/></svg></span>
        <span class="label">Add agent…</span>
      </div>
    }
  `,
  styles: `
    :host { display: flex; flex-direction: column; gap: 2px; outline: none; }
    .row {
      display: flex; align-items: center; gap: 10px; min-height: 44px; padding: 0 10px 0 8px; border-radius: 6px;
      color: var(--text-2);
    }
    .row.add { min-height: 36px; }
    .sep { height: 1px; margin: 2px 8px; background: var(--hairline); }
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
  protected readonly idPrefix = `akl-${nextId++}-opt-`;

  /** The added agents. */
  readonly agents = input<readonly AgentId[]>(AGENT_IDS);
  /** The last row, while an agent is left to add. */
  readonly addAgent = output<void>();
  /** Has a row that opens a simulator. */
  readonly simulators = input(false);
  readonly simulator = output<void>();
  readonly pick = output<NewAgentKind>();
  /** The first row is the default pick. */
  protected readonly active = signal(0);

  protected readonly entries = computed(() => AGENT_KINDS.filter((e) => {
    const agent = agentOfKind(e.kind);
    return !agent || this.agents().includes(agent);
  }));
  protected readonly canAdd = computed(() => this.agents() !== REMOTE_AGENTS && AGENT_IDS.some((id) => !this.agents().includes(id)));
  /** Every row: the kinds, the simulator, Add agent…. */
  protected readonly count = computed(() => this.entries().length + (this.simulators() ? 1 : 0) + (this.canAdd() ? 1 : 0));
  /** The selected row, also after rows went away. */
  protected readonly current = computed(() => Math.min(this.active(), this.count() - 1));

  reset(): void {
    this.active.set(0);
  }

  /** Handles arrows and Enter/Space; returns whether the key was handled. */
  onKeydown(e: KeyboardEvent): boolean {
    const n = this.count();
    const i = this.current();
    const kinds = this.entries();
    switch (e.key) {
      case 'ArrowDown':
        this.active.set((i + 1) % n);
        break;
      case 'ArrowUp':
        this.active.set((i - 1 + n) % n);
        break;
      case 'Enter':
      case ' ':
        if (i < kinds.length) this.pick.emit(kinds[i].kind);
        else if (this.canAdd() && i === n - 1) this.addAgent.emit();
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
