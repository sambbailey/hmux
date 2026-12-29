import { ChangeDetectionStrategy, Component, computed, input, linkedSignal, output } from '@angular/core';
import { AGENT_IDS, agentOfKind } from '../agent-setup.service';
import { AGENT_KINDS } from '../agent-kind-list.component';
import { AgentId, NewAgentKind, WorkspaceDto } from '../api.service';
import { BRAND_ICONS } from '../brand-icons';
import { SelectComponent } from '../select.component';
import { TERMINAL_ICON } from '../terminal-icon';

/** Overview with nobody at work: start somebody. */
@Component({
  selector: 'hmx-overview-empty',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [SelectComponent],
  template: `
    <h2>{{ any() ? 'No agents running' : 'No agents yet' }}</h2>
    <p>Agents from every workspace show up here while they work, when they need you and when they finish.</p>
    @if (target(); as w) {
      <div class="kinds">
        @for (k of kinds(); track k.kind) {
          <button type="button" [title]="k.sub" (click)="create.emit({ workspaceId: w.id, kind: k.kind })">
            @if (k.harness; as h) { <svg width="14" height="14" viewBox="0 0 24 24" aria-hidden="true"><path [attr.d]="h.icon" fill="currentColor" fill-rule="evenodd"/></svg> }
            @else if (k.kind === 'shell') { <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true"><path [attr.d]="terminal" fill="currentColor" fill-rule="evenodd"/></svg> }
            @else { <svg class="claude" width="14" height="14" viewBox="0 0 24 24" aria-hidden="true"><path [attr.d]="claude" fill="currentColor"/></svg> }
            {{ k.label }}
          </button>
        }
      </div>
      <div class="in">in <hmx-select ariaLabel="Workspace for the new agent" [options]="options()" [value]="w.id" (changed)="picked.set($event)" /></div>
    }
  `,
  styles: `
    :host { flex: 1; min-width: 0; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 8px; padding: 24px; text-align: center; }
    h2 { margin: 0; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; }
    p { max-width: 420px; margin: 0; font-size: calc(13px * var(--text-scale, 1)); line-height: 1.5; color: var(--text-2); }
    .kinds { margin-top: 12px; display: flex; flex-wrap: wrap; justify-content: center; gap: 8px; }
    .kinds button { display: flex; align-items: center; gap: 8px; height: 32px; padding: 0 12px; border: 1px solid var(--border); border-radius: 8px; background: transparent; color: var(--text); font: inherit; font-size: calc(12.5px * var(--text-scale, 1)); font-weight: 500; cursor: default; }
    .kinds button:hover { background: var(--button-hover); }
    .kinds button:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .kinds svg { color: var(--icon-dim); }
    .kinds .claude { color: var(--brand-claude); }
    .in { margin-top: 4px; display: flex; align-items: center; gap: 8px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); }
  `,
})
export class OverviewEmptyComponent {
  readonly workspaces = input.required<WorkspaceDto[]>();
  /** The workspace underneath: the first choice. */
  readonly selected = input<string | null>(null);
  /** The added agents. */
  readonly agents = input<readonly AgentId[]>(AGENT_IDS);
  readonly create = output<{ workspaceId: string; kind: NewAgentKind }>();

  protected readonly claude = BRAND_ICONS.claude.path;
  protected readonly terminal = TERMINAL_ICON;
  protected readonly picked = linkedSignal(() => this.selected());
  protected readonly any = computed(() => this.workspaces().some((w) => w.agents.length));
  protected readonly target = computed(() => this.workspaces().find((w) => w.id === this.picked()) ?? this.workspaces()[0] ?? null);
  protected readonly options = computed(() => this.workspaces().map((w) => ({ value: w.id, label: w.name })));
  protected readonly kinds = computed(() => {
    // `agents` is about this Mac.
    const added = this.target()?.connectionId ? AGENT_IDS : this.agents();
    return AGENT_KINDS.filter(({ kind }) => {
      const agent = agentOfKind(kind);
      return !agent || added.includes(agent);
    });
  });
}
