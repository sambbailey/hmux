import { afterRenderEffect, ChangeDetectionStrategy, Component, computed, ElementRef, inject, input, output, untracked, viewChild } from '@angular/core';
import { AgentCellComponent } from '../agent-cell.component';
import { AgentIconComponent } from '../agent-icon.component';
import { AgentDto, GroupDto, SubagentDto } from '../api.service';
import { GroupViewComponent } from '../group-view.component';
import { HeatService } from '../heat.service';
import { tildePath } from '../paths';
import type { ResolvedTheme } from '../theme';
import type { OverviewHost } from './overview.component';
import { OverviewViewService } from './overview-view.service';

/** One agent beside the sidebar, or the whole split it is part of, in the same `hmx-agent-cell` or `hmx-group-view` as in its workspace. Only the narrow window's heading is its own. */
@Component({
  selector: 'hmx-overview-panel',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [AgentCellComponent, AgentIconComponent, GroupViewComponent],
  host: { role: 'complementary', '[attr.aria-label]': 'agent().name', '(keydown.escape)': 'onEscape($event)' },
  template: `
    @if (head()) {
      <header>
        <button type="button" class="ib back" aria-label="Back to all agents" title="Back (Esc)" (click)="view.panel.set(null)">
          <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 5l-7 7 7 7"/></svg>
        </button>
        <hmx-agent-icon [agent]="agent()" [connecting]="false" [heat]="heats.tabHeat(agent())" />
        <span class="txt">
          <h2 [title]="agent().name">{{ agent().name }}</h2>
          <span class="where">{{ where() }}</span>
        </span>
        <button type="button" class="hmx-gbtn ov-go ov-jump jump" aria-label="Open in workspace" title="Open in workspace (⌘O)" (click)="jump.emit()"><svg aria-hidden="true" width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5 11 11.5 4.5M6 4.5h5.5V10"/></svg></button>
      </header>
    }
    @if (split(); as s) {
      @for (k of [s.group.id]; track k) {
        <hmx-group-view #group [group]="s.group" [focusedId]="view.sim() ?? s.cell" [shownChild]="s.child" [agents]="s.ws.agents" [sims]="s.sims" [covered]="covered()" [peek]="true"
          [paneKey]="paneKeyOf" [leadName]="leadNameOf" [hasTeammates]="hasTeammatesOf" [elapsed]="elapsedOf" [waitingOnBg]="waitingOf" [openSub]="subOf"
          [fontSize]="fontSize()" [theme]="theme()" [pathText]="tilde(path())" [pathTitle]="path()"
          (focusCell)="view.focusCell($event)" (ratioChange)="ratioChange.emit({ group: s.group, path: $event.path, ratio: $event.ratio })"
          (login)="login.emit($event)" (runAgain)="runAgain.emit($event)" (closeSub)="view.sub.set(null)" (messageLead)="messageLead.emit({ lead: $event.agent, sub: $event.sub })" />
      }
    } @else {
    <hmx-agent-cell #cell [attr.data-cell]="agent().id" [agent]="agent()" [peek]="true" [active]="false" [paneKey]="paneKey()" [leadName]="leadName()" [hasTeammates]="hasTeammates()" [fontSize]="fontSize()" [theme]="theme()" [elapsed]="elapsed()" [waitingOnBg]="waitingOnBg()" [openSub]="sub()"
      (login)="login.emit(agent())" (runAgain)="runAgain.emit(agent())" (closeSub)="view.sub.set(null)" (messageLead)="messageLead.emit({ lead: agent(), sub: $event })">
      <span class="path mono" [title]="path()">{{ tilde(path()) }}</span>
    </hmx-agent-cell>
    }
  `,
  styles: `
    :host { flex: 1 1 0; min-width: 0; box-sizing: border-box; display: flex; flex-direction: column; background: var(--pane-bg); }
    header { flex: none; display: flex; align-items: center; gap: 10px; min-height: 52px; box-sizing: border-box; padding: 8px 12px 8px 16px; border-bottom: 1px solid var(--hairline); user-select: none; -webkit-user-select: none; }
    .txt { flex: 1; min-width: 0; display: flex; flex-direction: column; }
    h2 { margin: 0; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; }
    h2, .where { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .where { font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    .ib { flex: none; display: grid; place-items: center; width: 26px; height: 26px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); cursor: default; }
    .ib:hover { background: var(--button-hover); color: var(--text); }
    :is(.ib, .jump):focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    hmx-agent-cell, hmx-group-view { flex: 1 1 0; min-height: 0; }
    .path { overflow: hidden; text-overflow: ellipsis; font-size: calc(11px * var(--text-scale, 1)); }
  `,
})
export class OverviewPanelComponent {
  readonly agent = input.required<AgentDto>();
  /** Its workspace, and the machine when that is not this Mac. */
  readonly where = input.required<string>();
  /** Asked about each agent of a split. Without it there are none. */
  readonly host = input<OverviewHost | null>(null);
  /** Settings or the usage history lies over it. */
  readonly covered = input(false);
  /** What its view needs in its workspace too. */
  readonly path = input('');
  readonly paneKey = input('');
  readonly fontSize = input(13);
  readonly theme = input<ResolvedTheme>('dark');
  readonly elapsed = input<string | null>(null);
  readonly waitingOnBg = input(false);
  readonly leadName = input<string | null>(null);
  readonly hasTeammates = input(false);
  /** Say whose it is up here: there is no title bar for it, and a way back to the list. */
  readonly head = input(false);
  /** Esc, with nothing left in here to go back from. */
  readonly leave = output<void>();
  /** Open it in its workspace. */
  readonly jump = output<void>();
  readonly login = output<AgentDto>();
  /** Run again on a finished command. */
  readonly runAgain = output<AgentDto>();
  readonly ratioChange = output<{ group: GroupDto; path: ('a' | 'b')[]; ratio: number }>();
  protected readonly tilde = tildePath;
  readonly messageLead = output<{ lead: AgentDto; sub: SubagentDto }>();

  protected readonly view = inject(OverviewViewService);
  protected readonly heats = inject(HeatService);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  private readonly solo = viewChild<AgentCellComponent>('cell');
  private readonly group = viewChild<GroupViewComponent>('group');
  /** The one with the agent named above. */
  private readonly cell = computed(() => this.group()?.focusedCell() ?? this.solo());
  protected readonly split = computed(() => (this.host() ? this.view.split() : null));
  /** A terminal tab's subagent; a chat shows its own. */
  protected readonly sub = computed(() => this.subOf(this.agent()));

  constructor() {
    // A tab dropped in or taken out draws the cells anew: the keyboard stays with the agent.
    let was: unknown;
    afterRenderEffect(() => {
      const now = this.split()?.group.tree ?? null;
      const changed = was !== undefined && was !== now;
      was = now;
      if (changed && document.activeElement === document.body) untracked(() => this.focus());
    });
  }

  protected readonly subOf = (a: AgentDto) => a.subagents?.find((s) => s.id === this.view.sub()) ?? null;
  protected readonly paneKeyOf = (id: string) => {
    const a = this.split()?.ws.agents.find((x) => x.id === id);
    return a ? this.host()!.paneKey(a) : id;
  };
  protected readonly leadNameOf = (a: AgentDto) => this.host()!.leadName(a);
  protected readonly hasTeammatesOf = (a: AgentDto) => this.host()!.hasTeammates(a);
  protected readonly elapsedOf = (a: AgentDto) => this.host()!.elapsed(a);
  protected readonly waitingOf = (a: AgentDto) => this.host()!.waitingOnBg(a);

  /** The keyboard to its chat or terminal, as a click on its tab in the workspace does. */
  focus(): void {
    (this.group() ?? this.solo())?.focus();
  }

  /** ⌘F with the keyboard in it. False when it is elsewhere. */
  find(from: Element | null): boolean {
    const cell = from?.closest('hmx-agent-cell') ? this.cell() : undefined;
    cell?.openFind();
    return !!cell;
  }

  /** One step back, from a subagent to its lead. False when it shows the agent itself. */
  back(): boolean {
    if (this.cell()?.leaveSubagent()) return true;
    if (!this.sub()) return false;
    this.view.sub.set(null);
    return true;
  }

  /** Whatever has the keyboard in here comes first: a menu, the message box's own uses of Esc. */
  protected onEscape(e: Event): void {
    // In a terminal it is the program's.
    if ((e.target as Element).closest('hmx-terminal-pane')) return;
    if (e.defaultPrevented || (e as KeyboardEvent).isComposing || this.el.querySelector('[aria-haspopup][aria-expanded="true"]')) return;
    e.preventDefault();
    if (!this.back()) this.leave.emit();
  }
}
