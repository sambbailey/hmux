import { isClaudeTab } from './harness';
import { Component, ElementRef, Injector, afterNextRender, computed, effect, inject, input, output, signal, untracked, viewChild } from '@angular/core';
import { AgentDto, HmuxApi, SubagentDto } from './api.service';
import { BgTasks } from './bg-tasks';
import { isVoiceEligible } from './voice';
import { formatElapsed } from './elapsed';
import { checksOf, claudeLike, commandState, limitWaitMs, shownStatus, tabStatusLabel } from './status';
import { CommandEndComponent } from './command-end.component';
import { ServerLineComponent } from './servers/server-line.component';
import { HeatService } from './heat.service';
import { OverviewViewService } from './overview/overview-view.service';
import { formatWhen } from './usage';
import { showsModel } from './model';
import { showsEffort } from './effort';
import { showsCtx } from './ctx';
import { TerminalPaneComponent } from './terminal-pane.component';
import { ChatPaneComponent } from './chat-pane.component';
import { SubagentPanelComponent } from './subagent-panel.component';
import { BgTaskPanelComponent } from './bg-task-panel.component';
import { BgTasksMenuComponent } from './bg-tasks-menu.component';
import { ModelPickerComponent } from './model-picker.component';
import { EffortPickerComponent } from './effort-picker.component';
import { CtxMeterComponent } from './ctx-meter.component';
import type { ResolvedTheme } from './theme';
import { FindBarComponent } from './find-bar.component';
import { Findable, NO_MATCH } from './find';
import { claimPaneFocus, releasePaneFocus } from './pane-focus';
import { PaneMenuComponent } from './pane-menu.component';
import { PickerShortcuts } from './picker-shortcuts.service';
import { TermLinkLineComponent } from './term-link/term-link-line.component';
import { TermLinks } from './term-link/term-link-store';
import { MachineNameComponent } from './machine-name.component';

/** Below this width a linked terminal's mode moves into ⋯. */
const NARROW = 440;
/** Below this one its folder goes. */
const NO_PATH = 640;

/**
 * One agent's area: status line, then its bg-task panel / subagent panel /
 * chat pane / terminal pane, then the model/effort/context footer. Reads
 * nothing about which agent is selected; everything arrives as inputs, so a
 * split group can render several side by side.
 */
@Component({
  selector: 'hmx-agent-cell',
  imports: [
    MachineNameComponent,
    TerminalPaneComponent,
    ChatPaneComponent,
    SubagentPanelComponent,
    BgTaskPanelComponent,
    BgTasksMenuComponent,
    ModelPickerComponent,
    EffortPickerComponent,
    CtxMeterComponent,
    PaneMenuComponent,
    CommandEndComponent,
    ServerLineComponent,
    FindBarComponent,
    TermLinkLineComponent,
  ],
  host: {
    '[class.focused]': 'focused()',
    '(pointerdown)': 'focusCell.emit()',
    '(focusin)': 'focusCell.emit()',
  },
  template: `
    @if (finding()) {
      <hmx-find-bar #findBar [state]="findState()" (query)="target()?.find($event)" (step)="target()?.findStep($event)" (closed)="closeFind()" (focusin)="watched(true)" (focusout)="watched(false)" />
    } @else {
    <div class="status-line">
      <hmx-machine-name [tabId]="agent().id" />
      @if (!linked() || !(narrow() || links.use(agent().id)?.secret)) {
        <span class="st" [attr.data-status]="statusTone()">{{ statusText() }}</span>
      }
      @if (checksFor(); as t) {
        <span class="st-time mono">· {{ t }}</span>
      } @else if (limitResets(); as t) {
        <span class="st-time mono">· resets {{ t }}</span>
      } @else if (quiet(); as t) {
        <span class="st-time quiet mono">· quiet {{ t }}</span>
      } @else if (claude() && (agent().status === 'running' || waitingOnBg()) && elapsed(); as t) {
        <span class="st-time mono">· {{ t }}</span>
      }
      @if (isClaudeTab(agent())) {
        <hmx-bg-tasks-menu [agentId]="agent().id" />
      }
      @if (linked()) {
        <hmx-term-link-line [agent]="agent()" [narrow]="narrow()" (acted)="focus()" />
      } @else {
        <span class="sp"></span>
      }
      <!-- The folder: a linked terminal's own words come before it. -->
      @if (!linked() || !(width() > 0 && width() < NO_PATH)) {
        <ng-content />
      }
      <hmx-pane-menu [agent]="agent()" [mode]="linked() && narrow()" />
    </div>
    }
    @if (bgOpen(); as bt) {
      <div class="pane-body sub-body">
        @for (k of [bt.id]; track k) {
          <hmx-bg-task-panel [agentId]="agent().id" [task]="bt" (closed)="bg.open.set(null)" />
        }
      </div>
    } @else if (openSub(); as sb) {
      <div class="pane-body sub-body">
        @for (k of [sb.id]; track k) {
          <hmx-subagent-panel [agentId]="agent().id" [sub]="sb" (closed)="closeSub.emit()" (messageLead)="messageLead.emit(sb)" />
        }
      </div>
    } @else if (agent().kind === 'acp') {
      <div class="pane-body sub-body">
        @for (k of beneath() ? [] : [agent().id]; track k) {
          <hmx-chat-pane #chat [agent]="agent()" [leadName]="leadName()" [hasTeammates]="hasTeammates()" [active]="active()" [peek]="peek()" (login)="login.emit()" (agentSettings)="agentSettings.emit()" />
        }
      </div>
    } @else {
      <div class="pane-body" [class.footed]="hasModel()">
        @for (k of beneath() ? [] : [paneKey()]; track k) {
          <hmx-terminal-pane #pane [agentId]="agent().id" [fontSize]="fontSize()" [theme]="theme()" [active]="active()" [voice]="voiceOk()" [endNote]="!agent().runName && !agent().server" />
        }
      </div>
      @if (agent().runName && agent().status === 'stopped') {
        <hmx-command-end [agent]="agent()" (again)="runAgain.emit()" />
      } @else if (agent().server) {
        <hmx-server-line [agent]="agent()" (again)="runAgain.emit()" />
      }
    }
    @if (hasModel() && !openSub()) {
      <div class="pane-footer">
        <div class="pf-left"></div>
        <div class="pf-right">
          @if (hasCtx()) {
            <hmx-ctx-meter [agent]="agent()" />
          }
          <hmx-model-picker #modelPicker [agent]="agent()" (picked)="pickerDone()" />
          @if (hasEffort()) {
            <hmx-effort-picker #effortPicker [agent]="agent()" (picked)="pickerDone()" />
          }
        </div>
      </div>
    }
  `,
  styles: [
    `
      :host { flex: 1; min-width: 0; min-height: 0; display: flex; flex-direction: column; }
      .status-line {
        flex: none; display: flex; align-items: center; gap: 6px; box-sizing: border-box;
        min-height: 34px; padding: 0 24px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3);
        user-select: none; -webkit-user-select: none; white-space: nowrap; overflow: visible;
      }
      .st[data-status='needs_you'] { color: var(--st-needs-you); }
      .st[data-status='stopped'] { color: var(--st-stopped); }
      .sp { flex: 1; }
      .st-time.quiet { color: var(--st-needs-you); }
      .st-time { font-size: calc(11px * var(--text-scale, 1)); font-variant-numeric: tabular-nums; }
      .pane-body { flex: 1; min-height: 0; padding: 2px 20px 12px 24px; animation: fade-in 160ms var(--ease); }
      .pane-body.footed { padding-bottom: 6px; }
      @keyframes fade-in { from { opacity: 0; } to { opacity: 1; } }
      @media (prefers-reduced-motion: reduce) { .pane-body { animation: none; } }
    `,
  ],
})
export class AgentCellComponent {
  protected readonly isClaudeTab = isClaudeTab;
  protected readonly bg = inject(BgTasks);
  private readonly heats = inject(HeatService);
  private readonly pane = viewChild<Findable>('pane');
  private readonly chat = viewChild<ChatPaneComponent>('chat');
  private readonly findBar = viewChild(FindBarComponent);
  private readonly api = inject(HmuxApi);
  private readonly injector = inject(Injector);
  protected readonly links = inject(TermLinks);
  protected readonly linked = computed(() => this.links.linked(this.agent()));
  protected readonly NO_PATH = NO_PATH;
  protected readonly width = signal(0);
  /** A linked terminal's status line has no room for its state and mode. */
  protected readonly narrow = computed(() => this.width() > 0 && this.width() < NARROW);
  /** What ⌘F searches: the chat or terminal showing now (not a subagent's or task's panel). */
  protected readonly target = computed(() => this.chat() ?? this.pane());
  /** The find bar stands in the status line's place. */
  readonly finding = signal(false);
  protected readonly findState = computed(() => this.target()?.findState() ?? NO_MATCH);
  /** What had the keyboard before find. */
  private findFrom: Element | null = null;
  private readonly modelPicker = viewChild(ModelPickerComponent);
  private readonly effortPicker = viewChild(EffortPickerComponent);

  constructor() {
    const el = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
    effect((stop) => {
      if (!this.linked() || typeof ResizeObserver === 'undefined') return;
      const o = new ResizeObserver(() => this.width.set(el.clientWidth));
      o.observe(el);
      stop(() => o.disconnect());
    });
    // Another tab, a restarted pane or a panel in this cell: find was about what is gone.
    effect(() => {
      this.agent().id;
      this.paneKey();
      this.openSub()?.id;
      this.bgOpen()?.id;
      untracked(() => this.finding.set(false));
    });
    // The ⋯ menu's Model / Effort on a Claude Code tab: open this footer's picker (a chat pane opens its own).
    const shortcuts = inject(PickerShortcuts);
    let seen = untracked(shortcuts.request)?.seq ?? 0;
    effect(() => {
      const r = shortcuts.request();
      if (!r || r.seq === seen) return;
      seen = r.seq;
      if (r.agentId !== untracked(this.agent).id || untracked(this.agent).kind === 'acp') return;
      const p = r.category === 'model' ? this.modelPicker() : r.category === 'thought_level' ? this.effortPicker() : undefined;
      if (p && !p.open()) setTimeout(() => p.toggle());
    });
  }

  readonly agent = input.required<AgentDto>();
  /** Dictation into this tab's terminal (not Claude Code, which has `/voice`). */
  protected readonly voiceOk = computed(() => isVoiceEligible(this.agent()));
  readonly focused = input(false);
  /** Whether its terminal may take keyboard focus (only the focused cell of a group). */
  readonly active = input(true);
  readonly paneKey = input('');
  /** The one in Overview. */
  readonly peek = input(false);
  private readonly overview = inject(OverviewViewService);
  /** Overview shows this agent: its chat or terminal is up there, and only there. */
  protected readonly beneath = computed(() => !this.peek() && this.overview.holds(this.agent().id));
  readonly leadName = input<string | null>(null);
  readonly hasTeammates = input(false);
  readonly fontSize = input(13);
  readonly theme = input<ResolvedTheme>('dark');
  /** Running time since the last status change ("4:12"), or null when unknown. */
  readonly elapsed = input<string | null>(null);
  /** The turn ended but a background command is still going. */
  readonly waitingOnBg = input(false);
  /** The subagent whose transcript panel is open in this cell, if any. */
  readonly openSub = input<SubagentDto | null>(null);

  readonly login = output<void>();
  readonly agentSettings = output<void>();
  /** Run again on a finished command, or a new shell on its server. */
  readonly runAgain = output<void>();
  readonly focusCell = output<void>();
  readonly closeSub = output<void>();
  readonly messageLead = output<SubagentDto>();

  protected readonly claude = computed(() => claudeLike(this.agent()));
  /** Shells have no needs-you/done states: they show a dot only when stopped. */
  protected readonly dot = computed(() => this.claude() || this.agent().status === 'stopped');
  protected readonly statusText = computed(() => tabStatusLabel(this.agent()));
  /** What colours the status word: red only for a stop or a failure. */
  protected readonly statusTone = computed(() => {
    const c = commandState(this.agent());
    if (c) return c === 'failed' ? 'stopped' : c;
    return this.dot() ? shownStatus(this.agent()) : 'shell';
  });
  /** How long its ticket's checks have waited or run ("3:05"). */
  protected readonly checksFor = computed(() => {
    this.elapsed(); // changes every second: count along with it
    const c = checksOf(this.agent());
    return c ? formatElapsed(Date.now() - c.sinceMs) : null;
  });
  /** When the usage limit this tab waits for lifts ("16:10"), or null when it isn't waiting. */
  protected readonly limitResets = computed(() => {
    const at = limitWaitMs(this.agent());
    return at === null ? null : formatWhen(at, Date.now());
  });
  /** How long a running tab has been silent ("9m"), once it is quiet. */
  protected readonly quiet = computed(() => {
    this.elapsed(); // changes every second: count along with it
    return this.heats.tabQuiet(this.agent(), Date.now());
  });
  protected readonly hasModel = computed(() => showsModel(this.agent()));
  protected readonly hasEffort = computed(() => showsEffort(this.agent()));
  protected readonly hasCtx = computed(() => showsCtx(this.agent()));
  /** The background task whose panel is open in this cell, live from its list. */
  protected readonly bgOpen = computed(() => {
    const o = this.bg.open();
    return o && o.agentId === this.agent().id ? this.bg.task(o.agentId, o.taskId) : null;
  });

  /** Hand the keyboard back to the terminal (after a picker). A no-op for a chat in its workspace: the composer keeps its own DOM focus. */
  focus(): void {
    if (this.finding()) this.findBar()?.focus();
    else (this.pane() ?? (this.peek() ? this.chat() : undefined))?.focus();
  }

  /** Back from the subagent a chat shows to its lead. False when it shows none. */
  leaveSubagent(): boolean {
    return this.chat()?.leaveSubagent() ?? false;
  }

  /** ⌘F: open the find bar, or go back to its field. */
  openFind(): void {
    if (!this.target()) return;
    if (!this.finding()) {
      this.findFrom = document.activeElement;
      this.finding.set(true);
    }
    afterNextRender(() => this.findBar()?.focus(), { injector: this.injector });
  }

  protected closeFind(): void {
    this.target()?.findClear();
    const from = this.findFrom;
    this.findFrom = null;
    // Focus first: removing the focused field would drop it on the page.
    if (from instanceof HTMLElement && from !== document.body && from.isConnected) from.focus();
    else this.target()?.focus();
    this.finding.set(false);
  }

  /** The keyboard in the find bar still means this pane is being looked at. A chat says so itself. */
  protected watched(on: boolean): void {
    if (this.agent().kind === 'acp') return;
    if (on) claimPaneFocus(this.api, this.agent().id);
    else releasePaneFocus(this.api, this.agent().id);
  }

  /** A model/effort picker closed: make this the focused cell, then give it the keyboard (the terminal only takes focus once active). */
  pickerDone(): void {
    this.focusCell.emit();
    setTimeout(() => this.focus());
  }
}
