import { ChangeDetectionStrategy, Component, computed, inject, input, output } from '@angular/core';
import { AgentDto } from '../api.service';
import { ClaudeMarkComponent } from '../claude-mark.component';
import { SimMenu } from '../sim/sim-menu';
import { TermLinks } from './term-link-store';

/** Which agent a terminal is linked to: opens in the place of the pane's ⋯ menu. */
@Component({
  selector: 'hmx-link-agent-menu',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ClaudeMarkComponent],
  host: { class: 'hmx-sim-menu' },
  template: `
    <div #pop class="hmx-pop end" role="menu" [attr.aria-label]="title()" (keydown)="onKey($event)">
      <div class="hd">{{ title() }}</div>
      @for (t of targets(); track t.agent.id) {
        <button type="button" role="menuitem" class="mi" [class.on]="t.agent.id === linkedTo()" [attr.aria-current]="t.agent.id === linkedTo()" (click)="link(t.agent.id)">
          <hmx-claude-mark [size]="12" /><span class="nm">{{ t.agent.name }}</span>
          @if (t.agent.id === linkedTo()) {
            <span class="v">✓</span>
          } @else if (t.beside) {
            <span class="v">in this split</span>
          }
        </button>
      } @empty {
        <div class="note">No agents in this workspace. Open one, then link it.</div>
      }
      @if (linkedTo()) {
        <div class="sep" role="separator"></div>
        <button type="button" role="menuitem" class="mi" (click)="unlink()">Unlink</button>
      }
      <div class="sep" role="separator"></div>
      <div class="note">Everything shown in this terminal can be sent to the agent's model.</div>
    </div>
  `,
  styles: `
    :host { align-self: stretch; }
    .hmx-pop.end { width: 260px; }
    .v { flex: none; }
    .note { padding: 6px 8px 5px; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); line-height: 1.4; white-space: normal; }
  `,
})
export class LinkAgentMenuComponent extends SimMenu {
  private readonly links = inject(TermLinks);
  /** The terminal. */
  readonly agent = input.required<AgentDto>();
  /** It is done with; true: by the keyboard or a pick, so the ⋯ gets the focus back. */
  readonly closed = output<boolean>();

  protected readonly linkedTo = computed(() => this.agent().link?.agentId ?? null);
  protected readonly title = computed(() => (this.linkedTo() ? 'Linked to' : 'Link to agent'));
  protected readonly targets = computed(() => this.links.targets(this.agent()));

  constructor() {
    super();
    this.open.set(true);
  }

  protected link(agentId: string): void {
    const id = this.agent().id;
    this.close(true);
    if (agentId !== this.linkedTo()) void this.links.run((api) => api.linkTerminal(id, agentId));
  }

  protected unlink(): void {
    const id = this.agent().id;
    this.close(true);
    void this.links.run((api) => api.unlinkTerminal(id));
  }

  protected override close(refocus = false): void {
    super.close();
    this.closed.emit(refocus);
  }
}
