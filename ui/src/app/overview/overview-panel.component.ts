import { ChangeDetectionStrategy, Component, computed, ElementRef, inject, input, output, viewChild } from '@angular/core';
import { AgentIconComponent } from '../agent-icon.component';
import { AgentDto, SubagentDto } from '../api.service';
import { ChatPaneComponent } from '../chat-pane.component';
import { HeatService } from '../heat.service';
import { SubagentPanelComponent } from '../subagent-panel.component';
import { OverviewViewService } from './overview-view.service';
import { TerminalTextComponent } from './terminal-text.component';

/** One agent beside the sidebar: its chat, or its terminal's output, or a subagent's work. */
@Component({
  selector: 'hmx-overview-panel',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [AgentIconComponent, ChatPaneComponent, SubagentPanelComponent, TerminalTextComponent],
  host: { role: 'complementary', '[attr.aria-label]': 'agent().name', '(keydown.escape)': 'onEscape($event)' },
  template: `
    @if (head() || sub()) {
    <header>
      @if (sub()) {
        <button type="button" class="ib back" aria-label="Back to lead" title="Back to lead (Esc)" (click)="view.sub.set(null)">
          <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 5l-7 7 7 7"/></svg>
        </button>
      }
      @else {
        <button type="button" class="ib back" aria-label="Back to all agents" title="Back (Esc)" (click)="view.panel.set(null)">
          <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 5l-7 7 7 7"/></svg>
        </button>
      }
      <hmx-agent-icon [agent]="agent()" [connecting]="false" [heat]="heats.tabHeat(agent())" />
      <span class="txt">
        <h2 [title]="name() ?? agent().name">{{ name() ?? agent().name }}</h2>
        <span class="where">{{ where() }}</span>
      </span>
      @if (head()) { <button type="button" class="hmx-gbtn jump" (click)="jump.emit()">Open in workspace</button> }
    </header>
    }
    @if (sub(); as s) {
      @for (k of [s.id]; track k) {
        <hmx-subagent-panel [agentId]="agent().id" [sub]="s" [closable]="false" (messageLead)="messageLead.emit(s)" />
      }
    } @else if (agent().kind === 'acp') {
      @for (k of [agent().id]; track k) {
        <hmx-chat-pane #chat [agent]="agent()" [leadName]="leadName()" [hasTeammates]="hasTeammates()" [active]="false" [peek]="true" (login)="login.emit()" />
      }
    } @else {
      <hmx-terminal-text [agentId]="agent().id" [machine]="machine()" />
      <p class="note">Read-only here. Open the workspace to type in it.</p>
    }
  `,
  styles: `
    :host { flex: 1 1 0; min-width: 0; box-sizing: border-box; display: flex; flex-direction: column; background: var(--pane-bg); }
    header { flex: none; display: flex; align-items: center; gap: 10px; min-height: 52px; box-sizing: border-box; padding: 8px 12px 8px 16px; border-bottom: 1px solid var(--hairline); }
    .txt { flex: 1; min-width: 0; display: flex; flex-direction: column; }
    h2 { margin: 0; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; }
    h2, .where { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .where { font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    .jump { flex: none; color: var(--text); }
    .ib { flex: none; display: grid; place-items: center; width: 26px; height: 26px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); cursor: default; }
    .ib:hover { background: var(--button-hover); color: var(--text); }
    :is(.ib, .jump):focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    hmx-chat-pane { flex: 1 1 0; min-height: 0; padding: 2px 16px 12px; }
    .note { margin: 0; padding: 10px 16px 14px; border-top: 1px solid var(--hairline); font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
  `,
})
export class OverviewPanelComponent {
  readonly agent = input.required<AgentDto>();
  /** Its workspace, and the machine when that is not this Mac. */
  readonly where = input.required<string>();
  readonly machine = input<string | null>(null);
  readonly leadName = input<string | null>(null);
  readonly hasTeammates = input(false);
  /** Say whose it is up here: there is no title bar for it, and a way back to the list. */
  readonly head = input(false);
  /** Its ticket's title. */
  readonly name = input<string | null>(null);
  /** Esc, with nothing left in here to go back from. */
  readonly leave = output<void>();
  /** Open it in its workspace. */
  readonly jump = output<void>();
  readonly login = output<void>();
  readonly messageLead = output<SubagentDto>();

  protected readonly view = inject(OverviewViewService);
  protected readonly heats = inject(HeatService);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  private readonly chat = viewChild<ChatPaneComponent>('chat');
  /** A terminal tab's subagent; a chat shows its own. */
  protected readonly sub = computed(() => this.agent().subagents?.find((s) => s.id === this.view.sub()) ?? null);

  /** One step back, from a subagent to its lead. False when it shows the agent itself. */
  back(): boolean {
    if (this.chat()?.leaveSubagent()) return true;
    if (!this.sub()) return false;
    this.view.sub.set(null);
    return true;
  }

  /** Whatever has the keyboard in here comes first: a menu, the message box's own uses of Esc. */
  protected onEscape(e: Event): void {
    if (e.defaultPrevented || (e as KeyboardEvent).isComposing || this.el.querySelector('[aria-haspopup][aria-expanded="true"]')) return;
    e.preventDefault();
    if (!this.back()) this.leave.emit();
  }
}
