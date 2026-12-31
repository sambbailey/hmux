import { MateIconComponent } from './mate/mate-icon.component';
import type { Job } from './mate/job';
import { type HarnessId, harnessOf, isClaudeTab } from './harness';
import { agentOfAgent, usageAgentOf } from './local-models';
import { AGENT_IDS, AGENT_NAMES, REMOTE_AGENTS, AgentSetupService, addedAgents, agentOfKind } from './agent-setup.service';
import {
  Component,
  ElementRef,
  Injector,
  afterNextRender,
  afterRenderEffect,
  OnDestroy,
  OnInit,
  HostListener,
  computed,
  effect,
  untracked,
  inject,
  signal,
  viewChild,
} from '@angular/core';
import { PhoneAlertsService } from './phone-alerts.service';
import { RemotesService } from './remotes.service';
import { ClaudeHere } from './claude-here.service';
import { Phase, SERVER_STATUS } from './server-state';
import { StartError } from './transport-server';
import { StartScreenComponent } from './start-screen.component';
import { PaneClipboard } from './clipboard';
import { ConfirmDialogComponent } from './confirm-dialog.component';
import { RemoteFolderDialogComponent } from './remote-folder-dialog.component';
import { RemoteChip } from './project-menu.component';
import { AcpSubagentDto, AgentDto, AgentId, AgentLimitsDto, AgentKind, AgentToastEvent, CommandsDto, GitCommitDto, GroupDto, HmuxApi, NewAgentKind, SimTab, SimTabDto, SubagentDto, SettingsDto, StateDto, TabDto, TicketDto, BoardDto, TicketRef, UpdateDto, UsageDto, UsageStatusDto, WorkspaceDto, isSim } from './api.service';
import { MachineMeterComponent } from './machine-meter.component';
import { UsageMeterComponent } from './usage-meter.component';
import { LinkPillComponent } from './link/link-pill.component';
import { LinkService } from './link/link.service';
import { SharedSettingsService } from './link/shared-settings.service';
import { TicketMoveService } from './link/ticket-move.service';
import { LinkedService } from './linked.service';
import { MachineCounts, machineCounts, MachineHeadComponent } from './machine-head.component';
import { MachineNameComponent } from './machine-name.component';
import { GitPillComponent } from './git-pill.component';
import { GitPaneComponent } from './git/git-pane.component';
import { GitFileDiffComponent } from './git/git-file-diff.component';
import { GitCommitViewComponent } from './git/git-commit-view.component';
import { GitViewComponent } from './git/git-view.component';
import { GitViewService } from './git/git-view.service';
import { FilesViewService } from './files/files-view.service';
import { FilesViewComponent } from './files/files-view.component';
import { ClaudeModels, ModelChoice, ModelSwitcher } from './model';
import { NgTemplateOutlet } from '@angular/common';
import { AgentCellComponent } from './agent-cell.component';
import { GroupViewComponent } from './group-view.component';
import { groupOf, leaves, neighbour, removeFromGroups, setRatio } from './group-layout';
import { DragTarget, TabDrag } from './tab-drag';
import { claudeLike, commandState, limitWaitMs, statusLabel, tabStatusLabel, checksOf, checksTab } from './status';
import { formatWhen } from './usage';
import { FileDropEvent, shellPaths } from './drop';
import { AgentMenuAction, AgentMenuService, CloseAvail } from './agent-menu.service';
import { PaneAction, PaneActions } from './pane-actions.service';
import { borrowPaneFocus, repeatPaneFocus } from './pane-focus';
import { closeTargets, rangeIds, toggled } from './tab-select';
import { WorkspaceMenuService } from './workspace-menu.service';
import { applyOrder, movable, movedBy } from './workspace-order';
import { ProjectMenuComponent } from './project-menu.component';
import { AgentKindListComponent } from './agent-kind-list.component';
import { NewAgentMenuComponent } from './new-agent-menu.component';
import { ServerMenuComponent } from './servers/server-menu.component';
import { serverState } from './servers/server-state.component';
import { ServersService } from './servers/servers.service';
import { isCollapsed, nextTarget, setCollapsed, trayState } from './team-tray';
import { RailLabelComponent, type RailLabel } from './rail-label.component';
import { ClaudeMarkComponent } from './claude-mark.component';
import { BurnerListComponent } from './burner-list.component';
import { BurnerPopup } from './burner-popup';
import { labelledTab, MAX_NAME, SideTabComponent, type TabHost } from './side-tab.component';
import { Burner, burnersOf } from './burners';
import { atWork } from './subagent-chips';
import { chipsFor, isTeammateTab, landing, reviewMark, reviewsOf, subsOf, topLevel } from './acp-subagents';
import { HeatService } from './heat.service';
import { SubagentNames } from './subagent-names.service';
import { BgTasks } from './bg-tasks';
import { RestartWait } from './restart-wait';
import { PaneLoading } from './pane-loading.service';
import { CommandPaletteComponent, PaletteEntry } from './command-palette.component';
import { PickerShortcuts } from './picker-shortcuts.service';
import { formatElapsed, nextWorkAnchor } from './elapsed';
import { tildePath } from './paths';
import { matchShortcut } from './shortcuts';
import { VoiceService } from './voice.service';
import { ScrollEdgesDirective } from './scroll-edges.directive';
import { SettingsPanelComponent, type SettingsSection } from './settings-panel.component';
import { UsageHistoryComponent } from './usage-history.component';
import { BoardComponent } from './board/board.component';
import { FarBoardService } from './board/far-board.service';
import { BoardService } from './board/board.service';
import { BoardCountService, activeTicketCount } from './board/board-count.service';
import { ChatDrafts } from './chat-pane.component';
import { TicketPageComponent } from './board/ticket-page.component';
import { TicketEditorService, TicketMoved } from './board/ticket-editor.service';
import { NEW_TICKET, TicketTabsService } from './board/ticket-tabs.service';
import { TabIconComponent } from './tab-icon.component';
import { DEFAULT_SETTINGS, uiTextScale } from './settings';
import { DEFAULT_PAIR, applyTheme, mirrorPair, mirrorTheme, readStoredPair, readStoredTheme, resolveTheme, systemPrefersDark, watchSystemDark, type ResolvedTheme, type ThemeId, type ThemePair } from './theme';
import { NotificationsComponent } from './notifications.component';
import { NotificationCenter, ago } from './notifications.service';
import { Toasts, type AgentToast } from './toasts.service';
import { WorkspaceStore } from './workspace-store';
import { SimStore } from './sim/sim-store';
import { TermLinks } from './term-link/term-link-store';
import { SimPaneComponent } from './sim/sim-pane.component';
import { OverviewViewService } from './overview/overview-view.service';
import { OverviewComponent, type OverviewHost } from './overview/overview.component';
import type { WorkRow } from './overview/sidebar-model';
import { paletteEntries, type PaletteActions, ticketRows } from './palette-entries';
import { AddCommandComponent } from './add-command.component';
import { cellOf, dropRect, groupsAfterDrop, sectionOf, splitOf, stripItems, type Section, type StripItem } from './strip';
import { labelFor, ticketLabel } from './board/ticket-card.component';

/** Match the backend limits (hmux-core `MAX_AGENT_NAME`, `MAX_WORKSPACE_NAME`). */
const MAX_WS_NAME = 40;

/** macOS gets an overlay title bar (see tauri.conf.json): the tabs clear its traffic lights. */
const IS_MAC = typeof navigator !== 'undefined' && /Mac/.test(navigator.platform || navigator.userAgent);

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export { tildePath } from './paths';

/** Typing in a real text field (inline rename) owns the keyboard; xterm's helper textarea does not. */
/**
 * A form field that owns ⌘-digit etc. Not xterm's hidden textarea or a Claude
 * tab's message box or find field (`data-app-shortcuts`): those always have focus in their
 * tab, so tab and workspace shortcuts must still work there.
 */
function typingInField(el: Element | null): boolean {
  if (el instanceof HTMLInputElement) return !('appShortcuts' in el.dataset);
  return el instanceof HTMLTextAreaElement && !el.classList.contains('xterm-helper-textarea') && !('appShortcuts' in el.dataset);
}

const GIT_PANE_KEY = 'hmux.gitPane';
/** The agent sidebar collapsed to a rail (a view state, kept on this machine only). */
const SIDE_RAIL_KEY = 'hmux.sideRail';
function readFlag(key: string): boolean {
  try {
    return localStorage.getItem(key) === '1';
  } catch {
    return false;
  }
}
function writeFlag(key: string, on: boolean): void {
  try {
    localStorage.setItem(key, on ? '1' : '0');
  } catch {
    /* storage off: the layout still changes for this session */
  }
}

function readGitPaneOpen(): boolean {
  try {
    return localStorage.getItem(GIT_PANE_KEY) === '1';
  } catch {
    return false;
  }
}

/** Held while this Mac's store cannot be saved (see `unsaved.rs`). */
export const UNSAVED_NOTICE = 'Disk full, changes not saved';

@Component({
  selector: 'app-root',
  imports: [MateIconComponent, NgTemplateOutlet, AgentCellComponent, GroupViewComponent, ProjectMenuComponent, NewAgentMenuComponent, ServerMenuComponent, AgentKindListComponent, SideTabComponent, BurnerListComponent, RailLabelComponent, ClaudeMarkComponent, SimPaneComponent, CommandPaletteComponent, AddCommandComponent, ScrollEdgesDirective, SettingsPanelComponent, UsageHistoryComponent, MachineMeterComponent, UsageMeterComponent, GitPillComponent, LinkPillComponent, GitViewComponent, FilesViewComponent, GitPaneComponent, GitFileDiffComponent, GitCommitViewComponent, BoardComponent, TicketPageComponent, TabIconComponent, NotificationsComponent, RemoteFolderDialogComponent, ConfirmDialogComponent, StartScreenComponent, OverviewComponent, MachineHeadComponent, MachineNameComponent],
  host: { '[class.mac]': 'mac', '[class.barred]': 'mac || !!workspace()', '(document:pointerdown)': 'onChromePointer($event)' },
  templateUrl: './app.component.html',
  styleUrl: './app.component.css',
})
export class AppComponent implements OnInit, OnDestroy {
  private readonly api = inject(HmuxApi);
  private readonly voice = inject(VoiceService);
  private readonly pickerShortcuts = inject(PickerShortcuts);
  private readonly remotes = inject(RemotesService);
  private readonly servers = inject(ServersService);
  private readonly claudeHere = inject(ClaudeHere);
  private readonly phoneAlerts = inject(PhoneAlertsService);
  /** Set where the runtime may be a server (see `server-state.ts`). */
  protected readonly server = inject(SERVER_STATUS, { optional: true });
  private readonly clipboard = inject(PaneClipboard);
  protected readonly serverPhase = signal<Phase>('ok');
  protected readonly startError = signal<StartError | null>(null);
  /** The start screen covers the window. */
  protected readonly covering = computed(() => ['starting', 'slow', 'error'].includes(this.serverPhase()));
  /** The name on the start screens; the app answers it with the server down. */
  protected readonly productName = signal('hmux');
  /** A load failed because the server was away: read again once it is back. */
  private missedLoad = false;
  /** Remotes as the project menu shows them. */
  protected readonly remoteChips = computed<RemoteChip[]>(() =>
    this.remotes.remotes().map((r) => ({ id: r.id, name: r.name, state: this.remotes.status()[r.id]?.state ?? 'reconnecting' })),
  );
  /** The remote whose folder browser is open. */
  protected readonly folderBrowser = signal<{ id: string; name: string } | null>(null);
  /** Background tasks of the Claude tabs (badge, status line, panel). */
  protected readonly bg = inject(BgTasks);
  private readonly restartWait = inject(RestartWait);
  protected readonly paneLoading = inject(PaneLoading);
  private readonly menu = inject(AgentMenuService);
  private readonly wsMenu = inject(WorkspaceMenuService);
  /** Looks after linked workspaces whatever is on screen: it fetches, brings in and answers the remote. */
  private readonly links = inject(LinkService);
  /** Copies this Mac's board settings to linked remotes, whatever is on screen. */
  private readonly sharedSettings = inject(SharedSettingsService);
  /** Settles moves and numbers the remote's board when it connects. */
  private readonly ticketMoves = inject(TicketMoveService);
  /** Linked workspaces shown as one: the Mac's and, in a section of it, the remote's. */
  protected readonly linked = inject(LinkedService);
  readonly maxName = MAX_NAME;
  readonly maxWsName = MAX_WS_NAME;
  /** Agent whose name is being edited inline. */
  readonly editingId = signal<string | null>(null);
  /** Workspace whose name is being edited inline (pane header). */
  readonly editingWsId = signal<string | null>(null);
  /** Bumped per agent on restart so its pane remounts and re-attaches. */
  private readonly paneGen = signal<Record<string, number>>({});
  private readonly wsRenameRef = viewChild<ElementRef<HTMLInputElement>>('wsRename');
  private readonly stripRef = viewChild<ElementRef<HTMLElement>>('strip');
  /** The mounted terminal pane: focus goes back to it when settings closes. */
  private readonly paneRef = viewChild<AgentCellComponent>('cell');
  private readonly settingsPanel = viewChild<SettingsPanelComponent>('settingsPanel');
  private readonly simPaneRef = viewChild<SimPaneComponent>('simPane');
  /** By its name, not its class: that would put it in the main bundle. */
  private readonly overviewRef = viewChild<OverviewComponent>('overviewRef');
  private readonly groupRef = viewChild(GroupViewComponent);
  private readonly injector = inject(Injector);
  /** The title bar's ⋯ menu, for narrow windows. */
  protected readonly moreOpen = signal(false);

  protected onChromePointer(e: Event): void {
    const t = e.target as Element | null;
    if (this.moreOpen() && !t?.closest?.('.more-wrap')) this.moreOpen.set(false);
  }
  /** Projects, tabs and the selection (see `WorkspaceStore`). */
  protected readonly store = inject(WorkspaceStore);
  readonly workspaces = this.store.workspaces;
  /** The first state load finished (or failed): until then there is nothing to
   * show, and the first-run card must not flash while projects are on their way. */
  readonly loaded = signal(false);
  readonly selectedWorkspaceId = this.store.selectedWorkspaceId;
  /** Selected agent of the selected workspace. */
  readonly selectedId = this.store.selectedId;
  readonly error = signal<string | null>(null);
  readonly version = signal<string | null>(null);
  /** hmux Dev build (compile-time flavour): shows a DEV tag in the title bar. */
  /** Title-bar tag for the side-by-side builds (DEV / QA); none in prod. */
  readonly flavorTag = signal<{ label: string; tone: string; title: string } | null>(null);
  /** Settings is a modal over the pane (which stays mounted behind it). */
  readonly settingsOpen = signal(false);
  /** Usage history is a modal over the pane, like Settings (opened from the usage card or ⌘K). */
  readonly usageHistoryOpen = signal(false);
  /** The Settings section to open on (Board when arriving from the board's link). */
  protected readonly settingsSection = signal<SettingsSection | undefined>(undefined);
  /** The agents offered for new tabs. */
  protected readonly added = computed(() => addedAgents(this.settings()));
  /** The agents the open workspace offers: all of them on a remote, since `added` is about this Mac. */
  protected readonly offered = computed<readonly AgentId[]>(() => (this.workspace()?.connectionId ? REMOTE_AGENTS : this.added()));
  protected readonly agentSetup = inject(AgentSetupService);
  protected readonly settingsAgent = signal<AgentId | undefined>(undefined);
  /** The workspace Settings › Board opens on when it is not the one on screen. */
  protected readonly settingsBoardWorkspace = signal<string | undefined>(undefined);
  /** The Git view (history graph and the main checkout's changes) replaces the tab area while open, like the board. */
  private readonly gitView = inject(GitViewService);
  readonly gitOpen = this.gitView.visible;
  /** The Files view (project tree and editor) replaces the tab area while open, like Git. */
  private readonly filesView = inject(FilesViewService);
  readonly filesOpen = this.filesView.visible;
  /** Overview lies over the tabs, or over whatever covers them. */
  protected readonly overview = inject(OverviewViewService);
  /** Git or Files covers the tabs. */
  readonly fullViewOpen = computed(() => this.gitOpen() || this.filesOpen());
  /** Whether the current project is a git repo (reported by the pill). */
  readonly gitRepo = signal(false);
  private gitWanted = false;
  /** Bumped after a commit or push so the pill refreshes at once. */
  protected readonly gitTick = signal(0);
  /** The Git side pane beside the tabs (⇧⌘G); remembered across launches. */
  readonly gitPaneOpen = signal(readGitPaneOpen());
  /** The tabs' sidebar collapsed to an icon rail (⌘\). */
  readonly sideRail = signal(readFlag(SIDE_RAIL_KEY));
  /** Shown while open, for a git project, unless a full-window view covers the tabs. */
  readonly gitPaneShown = computed(() => this.gitPaneOpen() && this.gitAvailable() && !this.fullViewOpen() && !this.overview.visible() && !this.settingsOpen() && !this.usageHistoryOpen());
  /** The project the Git pane is of: the tab's machine, but the Mac's beside either board. */
  protected readonly paneWs = computed(() => (this.boardOpen() ? (this.home() ?? this.workspace()) : this.workspace()));
  /** The file (and its project) whose diff the Git pane opened over the tabs. */
  readonly paneDiff = signal<{ ws: string; path: string } | null>(null);
  /** The commit (and its project) the Git pane's History opened over the tabs. */
  readonly paneCommit = signal<{ ws: string; commit: GitCommitDto } | null>(null);
  /** That commit, while the pane is up on the same project. */
  readonly paneCommitShown = computed(() => {
    const c = this.paneCommit();
    return c && this.gitPaneShown() && c.ws === this.paneWs()?.id ? c.commit : null;
  });
  /** That diff, while the pane is up on the same project. */
  readonly paneDiffShown = computed(() => {
    const d = this.paneDiff();
    return d && this.gitPaneShown() && d.ws === this.paneWs()?.id ? d.path : null;
  });
  /** The ticket board replaces the tab area while open. */
  protected readonly boardSvc = inject(BoardService);
  /** Active tickets in the current project, for the board icon's badge. */
  private readonly boardCounter = inject(BoardCountService);
  private readonly farBoard = inject(FarBoardService);
  /** A linked pair's board holds both machines' tickets, so its icon counts both. */
  protected readonly boardCount = computed(() => {
    const t = this.farBoard.twin();
    return this.boardCounter.count() + (t && !t.offline ? activeTicketCount(this.farBoard.board()?.tickets ?? []) : 0);
  });
  /** Changed files in the current project, for the git side-pane icon's badge. */
  protected readonly gitChanged = computed(() => this.gitView.changed()[this.paneWs()?.id ?? ''] ?? 0);
  private readonly ticketTabs = inject(TicketTabsService);
  private readonly ticketEditor = inject(TicketEditorService);
  private readonly chatDrafts = inject(ChatDrafts);
  private readonly ticketPage = viewChild(TicketPageComponent);
  protected readonly newTicketId = NEW_TICKET;
  /** The listed workspace on screen; a linked one's twin belongs to it. */
  protected readonly home = this.linked.home;
  protected readonly twin = this.linked.twin;
  protected readonly twinName = computed(() => this.home()?.link?.remoteName ?? '');
  protected readonly twinOffline = computed(() => !!this.twin() && this.linked.offline(this.twin()!.id));
  /** The workspace on screen is a remote that can't be reached. */
  protected readonly unreachable = computed(() => {
    const w = this.workspace();
    return !!w && this.linked.offline(w.id);
  });
  protected readonly twinFolded = computed(() => !!this.twin() && this.overview.isFolded(this.twin()!.id));
  protected readonly twinCounts = computed<MachineCounts>(() => machineCounts(this.twinOffline() ? [] : (this.twin()?.agents ?? []), (a) => !!this.heats.tabQuiet(a, this.now())));
  /** The agents the sidebar's own + offers: the listed workspace's. */
  protected readonly homeOffered = computed<readonly AgentId[]>(() => (this.home()?.connectionId ? REMOTE_AGENTS : this.added()));
  protected readonly remoteAgents = REMOTE_AGENTS;
  /** As the workspace menu and ⌘K list them: one row for a linked pair, with the agents of both. */
  protected readonly menuWorkspaces = computed(() => {
    const twins = this.linked.twins();
    return this.linked.listed().map((w) => {
      const t = twins.get(w.id);
      return t && !this.linked.offline(t.id) ? { ...w, agents: [...w.agents, ...t.agents] } : w;
    });
  });
  /** The ticket tab on screen in this workspace, if any. */
  readonly ticketTabOpen = computed(() => {
    const a = this.ticketTabs.active();
    return a && a.ws === this.workspace()?.id ? a.id : null;
  });
  protected readonly ticketTabIds = computed(() => {
    const ws = this.workspace()?.id;
    return ws ? this.ticketTabs.tabs(ws) : [];
  });
  /** The strip's ticket tabs with what identifies each: a blank tab keeps its key when it gets its ticket. */
  protected readonly ticketTabRows = computed(() => this.ticketRowsOf(this.home()?.id));
  protected readonly twinTicketRows = computed(() => this.ticketRowsOf(this.twin()?.id));
  readonly boardOpen = this.boardSvc.visible;
  /** The board, Settings or a full view covers the tabs. */
  private readonly covered = computed(() => {
    if (this.settingsOpen() || this.usageHistoryOpen()) return true;
    // A chat shown over the tabs is as good as a pane (see `tellWhatIsShown`).
    if (this.agentOver()) return false;
    return this.overview.visible() || this.boardOpen() || this.fullViewOpen() || this.ticketTabOpen() !== null;
  });
  /** Overview's sidebar reaches the top of the window: the title bar starts beside it. */
  protected readonly barStart = computed(() => (this.settingsOpen() || this.usageHistoryOpen() ? 0 : this.overview.barStart()));
  /** Overview's open agent's workspace, as the menu lists it. */
  protected readonly overviewOn = computed(() => {
    const ws = this.overviewTitle()?.ws;
    return ws ? (this.workspaces().find((w) => w.id === this.linked.homeOf(ws.id)) ?? ws) : null;
  });
  protected readonly overviewTitle = computed(() => (this.settingsOpen() || this.usageHistoryOpen() || this.overview.narrow() ? null : (this.overviewRef()?.title() ?? null)));
  /** What the title bar names: the tab on screen, not a chat an open ticket covers. */
  protected readonly barTitle = computed<{ name: string; ws: string | null; agent: AgentDto | null; sim: SimTabDto | null; ticket: number | null } | null>(() => {
    const none = { ws: this.workspace()?.id ?? null, agent: null, sim: null, ticket: null };
    if (this.overview.visible()) {
      const t = this.overviewTitle();
      return t && { ...none, ws: t.ws.id, agent: t.agent, name: t.name };
    }
    const ticket = this.ticketTabOpen();
    if (ticket !== null) return { ...none, ticket, name: this.ticketTabName(ticket).trim() };
    const [agent, sim] = [this.selectedAgent(), this.selectedSim()];
    return agent ? { ...none, agent, name: agent.name } : sim ? { ...none, sim, name: sim.name } : null;
  });
  /** The agent open in Overview. */
  private readonly panelAgent = computed(() => (this.overview.visible() ? this.overview.panel() : null));
  /** The agent whose chat lies over the panes: Overview's, or the planner on the open ticket. */
  private readonly agentOver = computed(() => {
    if (this.overview.visible()) return this.panelAgent();
    if (this.boardOpen() || this.fullViewOpen() || this.ticketTabOpen() === null) return null;
    return this.ticketPage()?.chatAgentId() ?? null;
  });
  /** Another screen lies over the agents' panes. */
  protected readonly paneCovered = computed(
    () => this.overview.visible() || this.boardOpen() || this.settingsOpen() || this.usageHistoryOpen() || this.fullViewOpen() || this.ticketTabOpen() !== null || !!this.paneDiffShown() || !!this.paneCommitShown(),
  );
  /** ⌘K command palette, also a modal over the pane. */
  readonly paletteOpen = signal(false);
  /** The palette shows a form (Add command…) instead of its list. */
  readonly paletteCapture = signal(false);
  /** That form is Add command…. */
  readonly addingCommand = signal(false);
  /** Wall clock for the running timers; ticks each second only while one is shown. */
  readonly now = signal(Date.now());
  /** Starts on the mirrored theme (not Dark) so the first settings-less frame keeps the pre-boot theme. */
  readonly settings = signal<SettingsDto>({ ...DEFAULT_SETTINGS, theme: readStoredTheme(), ...pairSettings(readStoredPair()) });
  /** macOS is in dark appearance (live; drives the `system` theme). */
  private readonly systemDark = signal(systemPrefersDark());
  /** A theme being previewed in Settings' picker (not saved); null = show the saved one. */
  protected readonly themePreview = signal<ThemeId | null>(null);
  /** The theme the window and terminals render: preview, else saved, `system` resolved. */
  protected readonly resolvedTheme = computed<ResolvedTheme>(() =>
    resolveTheme((this.settingsOpen() ? this.themePreview() : null) ?? this.settings().theme, this.systemDark(), this.themePair()),
  );
  /** The dark/light themes `system` switches between (saved settings, defaults when absent). */
  private readonly themePair = computed<ThemePair>(() => ({
    dark: this.settings().themeDark ?? DEFAULT_PAIR.dark,
    light: this.settings().themeLight ?? DEFAULT_PAIR.light,
  }));
  /** Claude plan usage (title-bar meter); null until any was observed. */
  readonly usage = signal<UsageDto | null>(null);
  /** What the Codex and Grok Build accounts have left. */
  readonly accountLimits = signal<AgentLimitsDto[]>([]);
  /** Usage poll state for the card's footer. */
  readonly usageStatus = signal<UsageStatusDto | null>(null);
  /** A newer hmux ready to install: shows the title bar's Update pill. */
  readonly update = signal<UpdateDto | null>(null);
  private readonly notifications = inject(NotificationCenter);
  /** In-app toasts: the notice after an update or from the board, and agent alerts. */
  protected readonly toasts = inject(Toasts);
  readonly toast = this.toasts.shown;
  readonly agentToasts = this.toasts.agents;
  /** Downloading and installing; the app relaunches when done. */
  readonly updating = signal(false);
  /** The workspace on screen: the selected one, else the first (never a stale id). */
  readonly workspace = this.store.workspace;
  /** Files needs a project folder: every workspace but home. */
  readonly filesAvailable = computed(() => {
    const w = this.workspace();
    return !!w && !w.isHome;
  });
  /** hmux runs git here. Not until the owner trusts a new project's folder. */
  protected readonly trusted = computed(() => this.workspace()?.trusted !== false);
  /** The board needs a git project hmux may use: never the home workspace. */
  readonly boardAvailable = computed(() => this.filesAvailable() && this.trusted());
  /** Git needs a project that is a repo: never the home workspace. */
  readonly gitAvailable = computed(() => {
    const w = this.workspace();
    return !!w && !w.isHome && this.trusted() && this.gitRepo();
  });
  /** The project whose "Trust this folder?" question is showing. */
  private readonly trustAsk = signal<string | null>(null);
  protected readonly trustDialog = computed(() => {
    const w = this.workspace();
    return w && w.trusted === false && w.id === this.trustAsk() ? w : null;
  });
  /** Whose cards the board may show: the workspace on screen, and both of a linked pair. */
  private boardAgents() {
    return [...new Set([this.workspace(), this.home(), this.twin()])].flatMap((w) => w?.agents ?? []);
  }
  /** Agent id → last status change, for the board's ticket timers (they match the tabs). */
  protected readonly agentSince = computed(() => {
    const out: Record<string, number> = {};
    const anchors = this.workAnchors();
    for (const a of this.boardAgents()) {
      const since = anchors[a.id] ?? a.statusChangedMs;
      if (since != null) out[a.id] = since;
    }
    return out;
  });
  /** Agent id → when the usage limit it waits for lifts (ms), for the board's cards. */
  protected readonly agentLimits = computed(() => {
    const out: Record<string, number> = {};
    for (const a of this.boardAgents()) {
      const at = limitWaitMs(a);
      if (at !== null) out[a.id] = at;
    }
    return out;
  });
  /**
   * The split group the selected tab belongs to (its focused cell), if two or
   * more of its members still exist. A non-member shows full-screen and leaves
   * every group untouched.
   */
  readonly activeGroup = computed(() => splitOf(this.workspace(), this.selectedId(), this.simTabs())?.group ?? null);
  /**
   * The cell a tab lives in: a subagent or reviewer tab shows inside its
   * lead's cell (so a group never changes shape), anything else is its own.
   */
  protected cellIdOf(id: string | null): string | null {
    if (!id) return null;
    return cellOf(this.workspace()?.agents ?? [], id);
  }
  /** The selected subagent/reviewer tab and the lead cell it fills, if any. */
  protected readonly shownChild = computed(() => {
    const a = this.selectedAgent();
    const lead = a ? this.cellIdOf(a.id) : null;
    return a && lead && lead !== a.id ? { leadId: lead, agent: a } : null;
  });
  readonly selectedAgent = this.store.selectedAgent;
  protected readonly sims = inject(SimStore);
  private readonly termLinks = inject(TermLinks);
  /** The workspace's simulator tabs, after its agents'; none while simulators are not shown. */
  protected readonly simTabs = computed(() => this.sims.tabs(this.workspace()));
  /** The selected tab when it is a simulator's that can be shown. */
  protected readonly selectedSim = computed(() => (this.sims.available() ? this.store.selectedSim() : null));
  protected readonly isSim = isSim;
  /** Something hides the panes: a simulator there needs no pictures. Settings leaves them in view. */
  protected readonly simCovered = computed(() => this.overview.visible() || this.boardOpen() || this.fullViewOpen() || this.ticketTabOpen() !== null || !!this.paneDiffShown() || !!this.paneCommitShown());
  /** String keys, so status events and refetches (new objects, same ids) don't re-run effects reading them. */
  private readonly workspaceKey = computed(() => this.workspace()?.id ?? null);
  private readonly selectedAgentKey = computed(() => this.selectedAgent()?.id ?? null);
  /** Whose limits the title-bar meter shows: the open tab's harness, else Claude (null). */
  protected readonly meterAgent = computed(() => {
    const a = this.selectedAgent();
    return a ? usageAgentOf(a) : null;
  });
  /** On Overview: how many of this Mac's agents use each account (their subagents are part of them). */
  protected readonly accountAgents = computed(() => {
    if (!this.overview.visible()) return null;
    const n: Partial<Record<HarnessId | 'claude', number>> = {};
    for (const w of this.workspaces()) {
      if (w.connectionId) continue;
      for (const a of w.agents) {
        if (a.kind === 'shell' || a.parentId) continue;
        const id = agentOfAgent(a);
        // Local runs on no account.
        if (id === 'local') continue;
        n[id] = (n[id] ?? 0) + 1;
      }
    }
    return n;
  });
  protected readonly remoteUp = computed(() => Object.values(this.remotes.status()).some((s) => s?.state === 'connected'));
  readonly mac = IS_MAC;
  private readonly paletteActions: PaletteActions = {
    focusAgent: (id) => this.focusAgent(id),
    pickWorkspace: (id) => this.pickListed(id),
    newAgent: (kind) => void this.newAgent(kind),
    addAgent: () => this.openSettingsAt('agents'),
    addWorkspace: () => void this.addWorkspace(),
    openOverview: () => this.openOverview(),
    toggleBoard: () => this.toggleBoard(),
    newTicket: () => this.newTicket(),
    openUsageHistory: () => this.openUsageHistory(),
    openSettings: () => this.openSettingsAt(undefined),
    openGit: () => this.openGit(),
    openFiles: () => this.openFiles(),
    toggleGitPane: () => this.toggleGitPane(),
    runCommand: (name) => void this.runCommand(name),
    editCommands: () => void this.editCommands(),
    addCommand: () => this.addCommand(),
    openSimulator: (udid) => void this.openSimulator(udid),
    openServer: (id) => void this.openServer(id),
  };
  /** The current project's saved commands, fetched each time ⌘K opens. */
  private readonly paletteCommands = signal<CommandsDto | null>(null);
  /** ⌘K Model… / Effort… / Mode…: open that footer picker on the selected Claude tab. */
  private pickerEntries(): PaletteEntry[] {
    const a = this.selectedAgent();
    if (a?.kind !== 'acp') return [];
    const rows = [['model', 'Model…', '⌥P'], ['thought_level', 'Effort…', '⌥E'], ['mode', 'Mode…', '⌥M']] as const;
    return rows.map(([category, label, hint]) => ({ id: `picker:${category}`, group: 'Actions' as const, label, hint, run: () => this.pickerShortcuts.ask(a.id, category) }));
  }
  /** Everything ⌘K can do: switch agent (any project), switch project, actions. */
  readonly paletteItems = computed<PaletteEntry[]>(() =>
    paletteEntries(
      {
        current: this.menuWorkspaces().find((w) => w.id === this.home()?.id) ?? null,
        workspaces: this.menuWorkspaces(),
        machineOf: (a) => this.linked.machineOf(this.store.workspaceOf(a.id)?.id ?? ''),
        agents: this.offered(),
        now: this.now(),
        status: (a) => this.paletteStatus(a),
        reason: (a) => this.needsReason(a),
        plainSub: (a) => this.landingOf(a.id) !== a.id,
        pickers: this.pickerEntries(),
        board: this.boardAvailable(),
        files: this.filesAvailable(),
        usageHistory: this.settings().usageMeter,
        git: this.gitAvailable(),
        commands: this.paletteCommands(),
        simulators: this.sims.available() ? this.sims.devices() : null,
        servers: this.servers.servers(),
      },
      this.paletteActions,
    ),
  );
  /** ⌘K's rows that make a ticket out of the typed text; none without a board. */
  protected readonly paletteTicketRows = computed(() => (this.boardAvailable() && this.offered().includes('claude') ? (text: string) => ticketRows(text, (t) => this.newTicket(t)) : null));
  /** Whether each workspace was on its board (not its tabs) when you left it. */
  private boardWas: Record<string, boolean> = {};
  /** A focus-agent event that arrived before the state did. */
  private pendingFocus: string | null = null;
  /** A ticket to open once the state has loaded (see `openTicket`). */
  private pendingTicket: TicketRef | null = null;
  /** Workspace whose removal is in flight (its agent-removed events must not select a sibling). */
  private removingWs: string | null = null;
  private unlisteners: (() => void)[] = [];
  private destroyed = false;

  /** When the account was last checked (ms), to throttle the checks. */
  private authCheckedAt = 0;

  /**
   * Ask Rust for the login status. It reloads the Claude tabs when the account
   * changed, so a login done in a Terminal tab or outside hmux is noticed even
   * with no chat pane mounted. At most once per 2 s; errors ignored.
   */
  private checkAccount(): void {
    const now = Date.now();
    if (now - this.authCheckedAt < 2000) return;
    this.authCheckedAt = now;
    try {
      this.api.authStatus().catch(() => {});
    } catch {
      // not available
    }
  }

  @HostListener('window:focus')
  protected onWindowFocus(): void {
    this.checkAccount();
    // One may have been added or deleted in Xcode.
    void this.sims.refresh();
    // Nothing changed while you were away, so the effect won't run: read what you came back to.
    this.readOnScreen();
  }

  @HostListener('document:visibilitychange')
  protected onVisibility(): void {
    if (document.visibilityState === 'visible') this.checkAccount();
  }

  private telling = false;
  private toldCovered: boolean | null = null;
  /** The agent over the panes the backend knows of, and how to give its focus back. */
  private borrowed: { id: string; giveBack: () => Promise<void> } | null = null;

  /** Tell the backend what is on screen, one thing after the other: the order decides who counts as seen (`borrowPaneFocus`). */
  private async tellWhatIsShown(): Promise<void> {
    if (this.telling) return; // the loop looks again
    this.telling = true;
    const cover = (open: boolean) => {
      this.toldCovered = open;
      return this.api.setOverlayOpen(open).catch(() => {});
    };
    for (;;) {
      const id = this.agentOver();
      if (id && id !== this.borrowed?.id) {
        this.borrowed = { id, giveBack: await borrowPaneFocus(this.api, id) };
      } else if (!id && this.borrowed) {
        const { giveBack } = this.borrowed;
        this.borrowed = null;
        await cover(true);
        await giveBack();
      } else if (this.covered() !== this.toldCovered) {
        await cover(this.covered());
      } else break;
    }
    this.telling = false;
  }

  /** Mark read what is on screen: the ticket tab (and its planner), the board's ticket or the agent, unless covered. */
  private readOnScreen(): void {
    if (this.settingsOpen() || this.usageHistoryOpen()) return;
    if (this.overview.visible()) {
      const shown = this.panelAgent();
      if (shown) untracked(() => this.notifications.markAgentRead(shown));
      return;
    }
    if (this.fullViewOpen()) return;
    const ws = this.workspaceKey();
    const tab = this.ticketTabOpen();
    if (ws && tab !== null) {
      const planner = this.agentOver();
      untracked(() => {
        this.notifications.markTicketRead(ws, tab);
        if (planner) this.notifications.markAgentRead(planner);
      });
      return;
    }
    if (this.boardOpen()) {
      const t = ws ? this.boardSvc.selectedId(ws) : null;
      if (ws && t !== null) untracked(() => this.notifications.markTicketRead(ws, t));
      return;
    }
    const id = this.selectedAgentKey();
    if (id) untracked(() => this.notifications.markAgentRead(id));
  }

  constructor() {
    this.drag.onDrop = (id, target) => this.dropTab(id, target);
    // A split belongs to one workspace; Overview lists them all.
    this.drag.accepts = (id, target) => !('agentId' in target) || this.store.workspaceOf(id) === this.store.workspaceOf(target.agentId);
    this.watchServer();
    inject(PaneActions).handle((action, agent, err) => void this.onPaneAction(action, agent, err));
    // Appearance > Font size scales all UI text (CSS calc against --text-scale; see uiTextScale).
    effect(() => {
      document.documentElement.style.setProperty('--text-scale', String(uiTextScale(this.settings().fontSize)));
    });
    // Theme: `<html data-theme>` always holds the resolved id (previews included).
    effect(() => applyTheme(this.resolvedTheme()));
    // Nothing left to list: closed, not just undrawn, or it would still take the next Esc.
    effect(() => {
      const open = this.burnerPopup.shown();
      if (!open) return;
      const lead = this.store.agentById(open.leadId);
      const empty = !lead || !(this.workingSubs(lead).length || this.finishedList(lead).length);
      if (empty) untracked(() => this.burnerPopup.hide());
    });
    // A preview never outlives Settings (closing mid-hover destroys the picker before it can end it).
    effect(() => {
      if (!this.settingsOpen()) untracked(() => this.themePreview.set(null));
    });
    // The saved setting (never a preview) is mirrored for the next launch's pre-boot apply.
    effect(() => mirrorTheme(this.settings().theme));
    effect(() => mirrorPair(this.themePair()));
    // macOS appearance: follow live; tell the backend so new Claude Code tabs launch matching.
    const stopWatching = watchSystemDark((dark) => this.systemDark.set(dark));
    this.unlisteners.push(stopWatching);
    effect(() => void this.api.setSystemDark(this.systemDark()).catch(() => {}));
    // Tell the backend when the board or Settings covers the tabs, so a
    // pane under it still gets its toasts and banners.
    effect(() => {
      this.covered();
      this.agentOver();
      untracked(() => void this.tellWhatIsShown());
    });
    const simAsks = [this.sims.settings$.subscribe(() => this.openSettingsAt('simulators')), this.sims.show$.subscribe((id) => this.pickAgent(id))];
    this.unlisteners.push(() => simAsks.forEach((s) => s.unsubscribe()));
    effect(() => this.sims.wanted.set(this.settings().showSimulators !== false));
    effect(() => this.termLinks.wanted.set(this.settings().agentTerminals !== false));
    // Simulators went away (Xcode removed, switched off): their tabs hide, so show another.
    effect(() => {
      const hidden = this.store.selectedSim();
      if (!hidden || this.sims.available()) return;
      untracked(() => {
        const ws = this.workspace();
        const tree = groupOf(ws?.groups ?? [], hidden.id)?.tree;
        const mate = tree ? leaves(tree).find((id) => ws?.agents.some((a) => a.id === id)) : null;
        this.selectedId.set(mate ?? this.shownAgent(ws?.id ?? null));
      });
    });
    // Looking at a tab or an open ticket reads its notifications (they stay in the center).
    effect(() => this.readOnScreen());
    // A ticket, or the blank page, sent to the other machine opens there.
    effect(() => {
      const m = this.ticketEditor.moved();
      if (m) untracked(() => this.onTicketMoved(m));
    });
    // A ticket that left the board takes its tab with it.
    effect(() => {
      const b = this.boardSvc.board();
      const ws = this.boardSvc.loadedFor();
      if (b && ws) untracked(() => this.ticketTabs.prune(ws, new Set(b.tickets.map((t) => t.id))));
    });
    // The same for the linked remote, only while it is there to say so.
    effect(() => {
      const t = this.farBoard.twin();
      const b = this.farBoard.board();
      if (t && !t.offline && b) untracked(() => this.ticketTabs.prune(t.ws, new Set(b.tickets.map((x) => x.id))));
    });
    // The board icon's count follows the current project (none on home).
    effect(() => {
      const ws = this.boardAvailable() ? (this.home()?.id ?? null) : null;
      untracked(() => this.boardCounter.watch(ws));
    });
    // The git icon's count stays live: agents change files as they work, so re-read git
    // whenever one of this project's tabs changes status (the pill's 30 s poll is the backstop).
    let gitSig = '';
    effect(() => {
      const sig = (this.workspace()?.agents ?? []).map((x) => `${x.id}:${x.status}`).join();
      untracked(() => {
        if (gitSig && sig !== gitSig && this.gitAvailable()) this.gitTick.update((n) => n + 1);
        gitSig = sig;
      });
    });
    // Back from an outage: read git now, not at the pill's next poll.
    let cut: string | null = null;
    effect(() => {
      const id = this.workspace()?.id;
      const away = !!id && this.linked.offline(id);
      untracked(() => {
        if (away) cut = id;
        else if (cut === id && id) {
          cut = null;
          this.gitTick.update((n) => n + 1);
        }
      });
    });
    // Landing on the home workspace takes the board with it (no board there), and
    // Files too: home has no project folder.
    effect(() => {
      if (!this.boardAvailable()) untracked(() => this.boardOpen.set(false));
    });
    effect(() => {
      if (!this.filesAvailable()) untracked(() => this.closeFiles());
    });
    // Likewise Git: home, or a folder that is not a repo, closes it.
    effect(() => {
      if (!this.gitAvailable()) untracked(() => this.closeGit());
    });
    // The meter turning off takes its history view with it.
    effect(() => {
      if (!this.settings().usageMeter) this.usageHistoryOpen.set(false);
    });
    // Selecting a Claude tab: has the account changed meanwhile?
    effect(() => {
      const sel = this.selectedAgent();
      if (sel && isClaudeTab(sel)) untracked(() => this.checkAccount());
    });
    // Focus and select an inline rename field when it appears.
    effect(() => {
      const el = this.wsRenameRef()?.nativeElement;
      if (el) {
        el.focus();
        el.select();
      }
    });
    // Settings or the palette closing hands the keyboard back to the terminal.
    let wasOpen = false;
    let wasOver = false;
    afterRenderEffect(() => {
      const over = this.settingsOpen() || this.paletteOpen();
      const inOverview = this.overview.visible();
      const open = over || this.boardOpen() || this.fullViewOpen() || inOverview || this.covering();
      if (wasOpen && !open) this.focusMain();
      // Overview has its own way in; here only what lay over it is gone.
      else if (wasOver && !over && inOverview) this.focusMain();
      wasOpen = open;
      wasOver = over;
    });
    // Keep the selected tab in view when the sidebar overflows (⌘N, banners).
    afterRenderEffect(() => {
      this.selectedId();
      this.ticketTabOpen();
      const tab = this.stripRef()?.nativeElement.parentElement?.querySelector<HTMLElement>('.tab.selected');
      this.workspace();
      tab?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
    });
    // Keep each agent's working clock across a turn that ends while a background task runs.
    effect(() => {
      const prev = untracked(() => this.workAnchors());
      const next: Record<string, number> = {};
      for (const w of this.workspaces()) {
        for (const a of w.agents) {
          const v = nextWorkAnchor(prev[a.id], a.status, a.statusChangedMs ?? null, this.bg.running(a.id));
          if (v !== undefined) next[a.id] = v;
        }
      }
      const same = Object.keys(next).length === Object.keys(prev).length && Object.keys(next).every((k) => next[k] === prev[k]);
      if (!same) this.workAnchors.set(next);
    });
    // Tick once a second, but only while a running Claude tab (or a running
    // subagent chip) shows its timer.
    effect((onCleanup) => {
      const live = this.overview.visible() || this.bothSides().flatMap((w) => w.agents).some(
        (a) =>
          this.isClaude(a) &&
          ((a.status === 'running' && a.statusChangedMs != null) || checksOf(a) !== null || this.waitingOnBg(a) || a.subagents?.some((s) => s.running)),
      );
      if (!live) return;
      this.now.set(Date.now());
      const t = setInterval(() => this.now.set(Date.now()), 1000);
      onCleanup(() => clearInterval(t));
    });
    // A tab drawn anew (its split dissolved, another workspace) leaves its old element behind, which never says the pointer left.
    afterRenderEffect(() => {
      this.workspace();
      this.onRail();
      if (this.hovered()?.tab.isConnected === false) this.hovered.set(null);
    });
  }

  private watchServer(): void {
    const server = this.server;
    if (!server) return;
    const error = server.error$.subscribe((e) => this.startError.set(e));
    const phase = server.phase$.subscribe((p) => {
      this.serverPhase.set(p);
      if (p === 'error') server.giveUp();
      if (p === 'ok' && this.missedLoad) {
        this.missedLoad = false;
        void this.refetch();
      }
    });
    this.unlisteners.push(() => error.unsubscribe(), () => phase.unsubscribe());
  }

  protected retryServer(): void {
    this.server?.retry();
  }

  protected copyLog(text: string): void {
    this.clipboard.writeText(text).catch(() => {});
  }

  async ngOnInit(): Promise<void> {
    // Capture phase: runs before xterm's textarea handlers see the key.
    window.addEventListener('keydown', this.onKeydown, true);
    void this.remotes.init();
    this.servers.init();
    this.phoneAlerts.start();
    const subs = await Promise.all([
      this.api.onAgentStatus((e) => {
        const before = this.store.workspaceOf(e.agentId)?.agents.find((a) => a.id === e.agentId)?.status;
        this.store.setStatus(e.agentId, e.status, e.claudeActive, e.runEnd, e.serverExit);
        // Read or answered, maybe on another Mac: the bell here has nothing new to say of it.
        // Done and working again, or an ask that lapsed, is neither.
        const seen = (before === 'done' && e.status === 'idle') || (before === 'needs_you' && e.status === 'running');
        if (seen) this.notifications.markAgentRead(e.agentId);
      }),
      this.api.onFocusAgent((e) => this.focusAgent(e.agentId)),
      this.api.onPaneRestarted((e) => this.remountPane(e.agentId)),
      this.api.onAgentToast((e) => this.onAgentToast(e)),
      this.api.onStoreSaved((saved) => this.showUnsaved(!saved)),
      this.api.onOpenTicket((e) => this.openTicket(e.workspaceId, e.ticketId)),
      this.api.onAgentRemoved((e) => this.dropAgent(e.agentId)),
      this.api.onAgentUpdated((e) => this.store.patchAgent(e.agentId, { name: e.name })),
      this.api.onAgentModel((e) =>
        this.store.patchAgent(
          e.agentId,
          {
            model: e.model,
            modelId: e.modelId,
            ...(e.modelChoice === undefined ? {} : { modelChoice: e.modelChoice }),
            ...(e.effort === undefined ? {} : { effort: e.effort }),
            ...(e.contextPct === undefined ? {} : { contextPct: e.contextPct }),
          },
        ),
      ),
      this.api.onTeammatesChanged((e) => this.onTeammates(e.agentId, e.teammates)),
      this.api.onAgentHeat((e) => this.heats.apply(e)),
      this.api.onSubagentsChanged((e) => this.store.patchAgent(e.agentId, { subagents: e.subagents })),
      this.api.onAcpSubagents((e) => void this.refreshSubs(e.agentId)),
      this.api.onWorkspacesChanged(() => void this.refetch()),
      // A remote came up, went away or reconnected: events may have been missed.
      this.api.onResync(() => {
        // The backend may be new: say what is on screen, the cover first.
        this.api.setSystemDark(this.systemDark()).catch(() => {});
        this.api.setOverlayOpen(this.covered()).catch(() => {});
        repeatPaneFocus(this.api);
        void this.refetch();
        this.loadRest();
      }),
      // A remote's alert: its machine has no screen, so this one shows the banner.
      this.api.onRemoteBanner((b) => void this.api.showBanner(b).catch(() => {})),
      this.api.onFileDrop((e) => this.onFileDrop(e)),
      this.api.onWorkspaceRemoved((e) => this.dropWorkspace(e.workspaceId)),
      this.api.onSettingsChanged((s) => {
        this.settings.set(s);
      }),
      this.api.onUsageChanged((u) => this.usage.set(u)),
      this.api.onAgentLimits((l) => {
        this.have.add('agentLimits');
        this.accountLimits.set(l);
      }),
      this.api.onUsageStatus((s) => this.usageStatus.set(s)),
      this.api.onUpdateAvailable((u) => this.update.set(u)),
      this.sims.start(),
      this.termLinks.start(),
    ]);
    if (this.destroyed) subs.forEach((u) => u());
    else this.unlisteners.push(...subs);
    this.api.updatedTo().then((v) => v && this.showToast(`Updated to hmux ${v}`), () => {});
    this.loadRest();
    await this.refetch();
  }

  /** What has been read once; a resync reads the rest again. */
  private readonly have = new Set<string>();

  private loadOnce<T>(key: string, read: () => Promise<T>, use: (v: T) => void): void {
    if (this.have.has(key)) return;
    read().then(
      (v) => {
        this.have.add(key);
        use(v);
      },
      () => {},
    );
  }

  /** The first load, besides the state; again on a resync, for a server that came up late. */
  private loadRest(): void {
    void this.claudeModels.refresh();
    void this.sims.refresh();
    void this.termLinks.refresh();
    this.loadOnce('version', () => this.api.appVersion(), (v) => this.version.set(v));
    this.loadOnce('flavor', () => this.api.appFlavor(), (f) => {
      this.productName.set(f === 'qa' ? 'hmux QA' : f === 'dev' ? 'hmux Dev' : 'hmux');
      this.flavorTag.set(
        f === 'dev'
          ? { label: 'Dev', tone: 'dev', title: 'hmux Dev build: separate data, tmux server and app from hmux' }
          : f === 'qa'
            ? { label: 'QA', tone: 'qa', title: 'hmux QA build: its own data, tmux server and app, for testing' }
            : { label: 'Beta', tone: 'beta', title: 'hmux is in beta' },
      );
    });
    // Defaults until (or if never) loaded: a missing settings file is not an error.
    this.readSettings().catch(() => {});
    this.loadOnce('usageStatus', () => this.api.getUsageStatus(), (s) => this.usageStatus.set(s));
    this.loadOnce('agentLimits', () => this.api.getAgentLimits(), (l) => {
      if (!this.accountLimits().length) this.accountLimits.set(l);
    });
    this.loadOnce('update', () => this.api.updateAvailable(), (u) => u && this.update.set(u));
    // An event that raced ahead of this fetch is newer; keep it.
    this.loadOnce('usage', () => this.api.getUsage(), (u) => {
      if (u && (this.usage()?.observedMs ?? -1) < u.observedMs) this.usage.set(u);
    });
  }

  private async readSettings(): Promise<void> {
    const before = this.settings();
    const s = await this.api.getSettings();
    // A change made meanwhile is newer.
    if (this.settings() !== before) return;
    // The same settings again would reset what is being edited in Settings.
    if (JSON.stringify(s) !== JSON.stringify(before)) this.settings.set(s);
  }

  private showToast(text: string): void {
    this.toasts.show(text);
  }

  /** This Mac's changes are only in memory (disk full): say so until they are saved. */
  private showUnsaved(unsaved: boolean): void {
    if (unsaved) this.toasts.hold(UNSAVED_NOTICE);
    else this.toasts.release();
  }

  /** An alert about a plain subagent belongs to its lead, whose chat holds its card. */
  private onAgentToast(e: AgentToastEvent): void {
    const agentId = e.agentId && this.landingOf(e.agentId);
    if (!agentId || agentId === e.agentId) {
      this.toasts.add(e);
      return;
    }
    // Its card is already in view: keep a record, but don't point at it.
    const seen = e.toast !== false && !this.covered() && this.selectedId() === agentId;
    this.toasts.add({ ...e, agentId, ...(seen ? { toast: false } : {}) });
    if (seen) this.notifications.markAgentRead(agentId);
  }

  /** A toast was clicked: go to what it is about. */
  openAgentToast(t: AgentToast): void {
    if (t.ticket) this.openTicket(t.ticket.workspaceId, t.ticket.ticketId);
    else this.focusAgent(t.agentId);
    this.toasts.read(t);
  }

  /** ⌘J: open the newest agent toast, else the newest unread notification that leads somewhere. */
  jumpToLatest(): void {
    // The Add command form holds typed text: don't leave it behind.
    if (this.paletteCapture() || this.addingCommand()) return;
    const latest = this.agentToasts().at(-1) ?? this.notifications.items().find((n) => !n.read && (n.agentId || n.ticket));
    if (!latest) return;
    this.closePalette();
    this.usageHistoryOpen.set(false);
    const { ticket, agentId } = latest;
    // One press covers every alert about the same place, so the next press moves on.
    if (ticket) {
      this.openTicket(ticket.workspaceId, ticket.ticketId);
      this.notifications.markTicketRead(ticket.workspaceId, ticket.ticketId);
    } else if (agentId) {
      this.focusAgent(agentId);
      this.notifications.markAgentRead(agentId);
    }
    const read = new Set(this.notifications.items().filter((n) => n.read).map((n) => n.id));
    this.agentToasts().filter((t) => t === latest || read.has(t.nid)).forEach((t) => this.toasts.read(t));
  }

  ngOnDestroy(): void {
    void this.borrowed?.giveBack();
    this.drag.cancel();
    this.toasts.clear();
    this.destroyed = true;
    window.removeEventListener('keydown', this.onKeydown, true);
    this.unlisteners.forEach((u) => u());
  }

  label(status: string): string {
    return statusLabel(status);
  }

  tilde(path: string): string {
    return tildePath(path);
  }

  /** Select an agent and remember it as its workspace's last agent. */
  select(id: string | null): void {
    this.store.select(id);
  }

  /** Presented as Claude: a Claude agent, or a Terminal running Claude Code. */
  isClaude(agent: AgentDto): boolean {
    return claudeLike(agent);
  }

  /** Status in words: Claude agents their status, command tabs how the command stands, shells "Terminal" (or Stopped). */
  statusText(agent: AgentDto): string {
    // A shell on a saved server: how its connection is.
    const on = agent.server && agent.status !== 'stopped' && !claudeLike(agent) ? this.servers.byId(agent.server.id) : undefined;
    return on ? serverState(on.state).label : tabStatusLabel(agent);
  }

  /** When the usage limit a waiting tab waits for lifts ("16:10"), or null. */
  protected limitResets(a: AgentDto): string | null {
    const at = limitWaitMs(a);
    return at === null ? null : formatWhen(at, this.now());
  }

  /** Running time since the last status change ("4:12"), or null when unknown. */
  /** Palette status: a running Claude agent also shows how long it has been running, like its tab. */
  /** A finished one says how long ago it finished ("Done · 2m ago"). */
  private paletteStatus(a: AgentDto): string {
    const checks = checksOf(a);
    if (checks) return `${this.statusText(a)} · ${formatElapsed(this.now() - checks.sinceMs)}`;
    if (a.status === 'done' && a.statusChangedMs != null) {
      const t = ago(a.statusChangedMs, this.now());
      return `${this.statusText(a)} · ${t === 'now' ? 'just now' : `${t} ago`}`;
    }
    const t = this.limitResets(a) ?? (this.isClaude(a) && a.status === 'running' ? this.elapsed(a) : null);
    return t ? `${this.statusText(a)} · ${t}` : this.statusText(a);
  }

  /** Why a needs-you tab is waiting: the newest needs-you alert for it ("Needs permission: Bash"). */
  private needsReason(a: AgentDto): string | null {
    // Only an alert from this wait: an older one may be about a question long answered.
    const since = (a.statusChangedMs ?? 0) - 5_000;
    const n = this.notifications.items().find((x) => x.kind === 'needs-you' && x.agentId === a.id && x.at >= since);
    return n?.body || null;
  }

  elapsed(agent: AgentDto): string | null {
    const since = this.workAnchors()[agent.id] ?? agent.statusChangedMs;
    return since == null ? null : formatElapsed(this.now() - since);
  }

  /** Start of each agent's continuous working clock (see `nextWorkAnchor`). */
  private readonly workAnchors = signal<Record<string, number>>({});

  /** The turn ended but a background command (a test run) is still going: the agent is still working. */
  protected waitingOnBg(a: AgentDto): boolean {
    return this.workAnchors()[a.id] !== undefined && this.bg.running(a.id) > 0;
  }

  /** Download, install and relaunch. On success the app restarts, so this only returns on failure. */
  async installUpdate(): Promise<void> {
    if (this.updating()) return;
    this.updating.set(true);
    try {
      await this.api.installUpdate();
    } catch (e) {
      this.updating.set(false);
      this.error.set(String(e));
    }
  }

  togglePalette(): void {
    if (!this.paletteOpen()) this.beforePalette = document.activeElement as HTMLElement | null;
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.settingsOpen.set(false);
    this.usageHistoryOpen.set(false);
    this.paletteCapture.set(false);
    this.addingCommand.set(false);
    // Its commands and views are about the agent on screen.
    if (!this.paletteOpen()) this.toShownWorkspace();
    this.paletteOpen.update((o) => !o);
    if (!this.paletteOpen()) return;
    void this.loadPaletteCommands();
    void this.sims.refresh();
  }

  private async loadPaletteCommands(): Promise<void> {
    const ws = this.workspace();
    this.paletteCommands.set(null);
    if (!ws) return;
    try {
      const c = await this.api.listCommands(ws.id);
      if (this.workspace()?.id === ws.id) this.paletteCommands.set(c);
    } catch (e) {
      this.paletteCommands.set({ commands: [], errors: [`Could not read commands: ${errText(e)}`] });
    }
  }

  /** ⌘K Commands row: run it in a Terminal tab named after it, or go to its open tab (a finished one runs again there). */
  async runCommand(name: string): Promise<void> {
    const ws = this.workspace();
    if (!ws) return;
    try {
      const r = await this.api.runCommand(ws.id, name);
      if (r.created) this.addAndSelect(ws.id, r.agent);
      else {
        if (r.restarted) this.remountPane(r.agent.id);
        this.focusAgent(r.agent.id);
      }
    } catch (e) {
      this.error.set(`Could not run ${name}: ${errText(e)}`);
    }
  }

  /** ⌘K Edit commands…: the project's `.hmux/commands.json` in the Files view (home: the default editor). */
  async editCommands(): Promise<void> {
    const ws = this.workspace();
    if (!ws) return;
    try {
      // No Files view on home.
      if (ws.isHome) return await this.api.editCommandsFile(ws.id);
      await this.api.commandsFile(ws.id);
      if (this.workspace()?.id !== ws.id) return;
      if (!this.filesAvailable()) throw 'the Files view is not available here';
      this.openFiles();
      this.filesView.ask(ws.id, '.hmux/commands.json');
    } catch (e) {
      this.error.set(`Could not open commands file: ${errText(e)}`);
    }
  }

  /** ⌘K Add command…: the palette turns into the Add command form. */
  addCommand(): void {
    if (!this.workspace()) return;
    this.addingCommand.set(true);
    this.paletteCapture.set(true);
    this.paletteOpen.set(true);
  }

  closePalette(): void {
    this.paletteOpen.set(false);
    this.paletteCapture.set(false);
    this.addingCommand.set(false);
  }

  /** Tabs as drawn, agent ids and ticket numbers: what ⌘N counts. Open ticket pages follow the ticket agents. */
  private readonly drawnTabs = computed<(string | { ws: string; ticket: number })[]>(() => {
    const ids = (items: StripItem[]) => items.flatMap((it) => it.members.map((m) => m.a.id));
    // The listed workspace's first, then its remote's.
    return [this.home(), this.twin()].flatMap((ws) => {
      if (!ws) return [];
      const groups = this.sideGroups(ws);
      const open = this.ticketTabs.tabs(ws.id).map((ticket) => ({ ws: ws.id, ticket }));
      return [...ids(groups.chats), ...ids(groups.tickets), ...open, ...ids(groups.terminals)];
    });
  });

  /** Tab tooltip: name, status, its ⌘N shortcut (first nine only) and the agent that opened it. */
  tabTitle(agent: AgentDto, _stripIndex: number): string {
    return [`${agent.name} — ${this.statusText(agent)}`, this.useOf(agent), ...this.tabHints(agent)].filter(Boolean).join(' · ');
  }

  private tabHints(tab: TabDto): string[] {
    const index = this.drawnTabs().indexOf(tab.id);
    return [...(index >= 0 && index < 9 ? [`⌘${index + 1}`] : []), ...(!isSim(tab) && tab.createdBy ? [`created by ${tab.createdBy}`] : [])];
  }

  /** The sidebar is shown and collapsed. */
  protected readonly onRail = this.sideRail.asReadonly();
  /** Tab under the pointer or keyboard focus: an agent's id, or a ticket's number. */
  protected readonly hovered = signal<{ tab: HTMLElement; id: string | number } | null>(null);

  protected hoverTab(e: Event, id: string | number): void {
    const tab = labelledTab(e);
    if (tab || e.type !== 'focusin') this.hovered.set(tab && { tab, id });
  }

  /** The label moves with its tab, until that is scrolled out of view. */
  protected onStripScroll(e: Event): void {
    const h = this.hovered();
    if (h) {
      const list = (e.currentTarget as HTMLElement).getBoundingClientRect();
      const tab = h.tab.getBoundingClientRect();
      const middle = (tab.top + tab.bottom) / 2;
      this.hovered.set(middle < list.top || middle > list.bottom ? null : { ...h });
    }
  }

  /** What the collapsed sidebar says beside that tab; null when there is nothing to say or something else is in front. */
  protected readonly railLabel = computed<RailLabel | null>(() => {
    const h = this.hovered();
    if (!h || !this.onRail() || this.editingId() || this.drag.state() || this.burnerPopup.shown()) return null;
    if (typeof h.id === 'number') {
      const ws = [this.home(), this.twin()].find((w) => w && this.ticketTabs.tabs(w.id).includes(h.id as number));
      if (!ws) return null;
      return { tab: h.tab, name: this.ticketTabName(h.id, ws.id), state: '', stopped: false, hint: '' };
    }
    const both = [this.home(), this.twin()].flatMap((w) => (w ? [w] : []));
    // One under its lead is no tab of the strip's own.
    const a = both.flatMap((w) => this.shownTabs(w)).find((t) => t.id === h.id) ?? both.flatMap((w) => w.agents).find((t) => t.id === h.id);
    if (!a) return null;
    return { tab: h.tab, name: a.name, ...this.tabHost.railState(a), hint: this.tabHints(a).join(' · ') };
  });

  /** How a simulator tab's device stands, in words; nothing while it runs. */
  protected simState(s: SimTabDto): string {
    const words = { on: '', starting: 'starting', stopping: 'shutting down', off: 'off' };
    return words[this.sims.device(s.udid)?.state ?? 'off'];
  }

  protected simTablet(s: SimTabDto): boolean {
    return this.sims.device(s.udid)?.tablet ?? s.name.includes('iPad');
  }

  /** Which agent is using a simulator or a linked terminal, in words. */
  private useOf(t: TabDto): string {
    const agent = isSim(t) ? this.sims.agentOn(t.udid) : this.termLinks.agentOn(t.id);
    return agent ? `${agent} is using it` : '';
  }

  protected simTitle(s: SimTabDto): string {
    const state = this.simState(s);
    return [state ? `${s.name} — ${state}` : s.name, this.useOf(s), ...this.tabHints(s)].filter(Boolean).join(' · ');
  }

  protected openSimMenu(ev: MouseEvent, s: SimTabDto): void {
    ev.preventDefault();
    const running = ['on', 'starting'].includes(this.sims.device(s.udid)?.state ?? 'off');
    this.menu
      .showSim(running, (action) => {
        if (action === 'close') void this.closeSim(s);
        else this.api.shutdownSimulator(s.udid).catch((e: unknown) => this.error.set(`Could not shut down ${s.name}: ${errText(e)}`));
      })
      .catch((e: unknown) => this.error.set(`Could not open menu: ${errText(e)}`));
  }

  /** Close a simulator's tab. Nothing is lost, so nothing is asked: the device keeps running. */
  protected async closeSim(s: SimTabDto): Promise<void> {
    this.dropAgent(s.id);
    try {
      await this.api.closeSimulator(s.id);
    } catch (e) {
      this.error.set(`Could not close ${s.name}: ${errText(e)}`);
      void this.refetch();
    }
  }

  /** Tab ×: same as the menu's Remove (confirm first). */
  closeTab(agent: AgentDto): Promise<void> {
    return this.onMenuAction('remove', agent);
  }

  /** Tab click: show it (closing settings). */
  /** Teammate pane shown in each lead's terminal (`null`/absent = the lead). */
  protected readonly focusedPane = signal<Record<string, string | null>>({});
  private readonly collapsedLeads = signal<Record<string, boolean>>({});

  protected tray(a: AgentDto) {
    return trayState(a, this.isCol(a.id));
  }
  protected isCol(leadId: string): boolean {
    return this.collapsedLeads()[leadId] ?? isCollapsed(leadId);
  }

  protected toggleTray(leadId: string): void {
    const next = !this.isCol(leadId);
    setCollapsed(leadId, next);
    this.collapsedLeads.update((m) => ({ ...m, [leadId]: next }));
  }

  /** Click on a lead tab: select it and, if a teammate was showing, go back to the lead. */
  protected pickLead(a: AgentDto): void {
    this.pickAgent(a.id);
    // With a team, always ask: tmux's own zoom may have changed behind our back.
    if (a.teammates?.length) this.showPane(a.id, null, true);
    // The tab may already be the selected one.
    this.readOnScreen();
  }

  protected pickTeammate(a: AgentDto, paneId: string): void {
    this.pickAgent(a.id);
    this.showPane(a.id, paneId, true);
    this.readOnScreen();
  }

  /**
   * Show `paneId` (null = the lead) in the lead's terminal: hmux zooms one
   * pane at a time, so teammates are tabs, never tmux splits. `force` asks
   * tmux even if we think it already shows that pane.
   */
  private showPane(leadId: string, paneId: string | null, force = false): void {
    const current = this.focusedPane()[leadId] ?? null;
    if (current === paneId && !force) return;
    this.focusedPane.update((m) => ({ ...m, [leadId]: paneId }));
    this.api
      .focusTeammate(leadId, paneId)
      .catch((e: unknown) => this.error.set(`Could not switch pane: ${errText(e)}`));
  }

  /** teammates-changed: store them; a focused teammate that vanished sends the view back. */
  private onTeammates(leadId: string, teammates: AgentDto['teammates']): void {
    const before = this.store.workspaceOf(leadId)?.agents.find((a) => a.id === leadId)?.teammates ?? [];
    this.store.patchAgent(leadId, { teammates });
    const list = teammates ?? [];
    if (list.length === 0) {
      // The team is gone (tmux returns the lone pane to full size itself).
      this.focusedPane.update((m) => ({ ...m, [leadId]: null }));
      return;
    }
    const focused = this.focusedPane()[leadId] ?? null;
    const target = focused !== null && list.some((t) => t.paneId === focused) ? focused : null;
    // A new pane splits the window and unzooms it: show the current view again.
    const grew = list.some((t) => !before.some((b) => b.paneId === t.paneId));
    if (grew || target !== focused) this.showPane(leadId, target, true);
  }

  pickAgent(picked: string): void {
    this.toSideOf(picked);
    const id = this.landOn(picked);
    this.overview.close();
    this.hideTicketTab();
    this.settingsOpen.set(false);
    this.boardOpen.set(false);
    this.gitView.hide();
    this.filesView.hide();
    this.closeSub();
    this.bg.open.set(null);
    // A banner or chip can point at a teammate whose tab was closed.
    if (this.store.workspaceOf(id)?.agents.find((a) => a.id === id)?.parentId) this.openSubTabIds.update((s) => new Set(s).add(id));
    this.select(id);
  }

  /** The workspace on screen, and its linked twin. */
  private bothSides(): WorkspaceDto[] {
    const twin = this.twin();
    const home = this.home();
    const one = this.workspace();
    return home && twin ? [home, twin] : one ? [one] : [];
  }

  /** A tab of the linked pair's other side: that side goes on screen first. */
  private toSideOf(tabId: string): void {
    const ws = this.store.workspaceOf(tabId);
    if (ws && ws.id !== this.workspace()?.id && this.linked.homeOf(ws.id) === this.home()?.id) this.switchWorkspace(ws.id);
  }

  /** Picking a listed workspace shows the side of it that was last on screen. */
  protected pickListed(id: string): void {
    this.pickWorkspace(this.linked.sideOf(id));
  }

  /** The + under Tickets: the listed workspace's own board. */
  protected newHomeTicket(): void {
    const home = this.home();
    if (home) this.switchWorkspace(home.id);
    this.newTicket();
  }

  /** Folds or opens the remote's section; Overview shares the fold. */
  protected toggleTwinFold(): void {
    const t = this.twin();
    if (t) this.overview.setFold(t.id, !this.overview.isFolded(t.id));
  }

  /** Opens the remote's section when a tab in it is shown, so the tab can be seen. */
  private unfoldTwin(wsId: string): void {
    if (wsId === this.twin()?.id && this.twinFolded()) this.overview.setFold(wsId, false);
  }

  /** Nothing can be asked of a remote that is away: says so. */
  private cantReach(tabOrWorkspaceId: string): boolean {
    const ws = this.store.workspaceOf(tabOrWorkspaceId)?.id ?? tabOrWorkspaceId;
    if (!this.linked.offline(ws)) return false;
    this.showToast(`Can’t reach ${this.linked.machineOf(ws)}.`);
    return true;
  }

  /** Plain subagents have no tab: selecting one lands on its lead. */
  private landingOf(id: string): string {
    const agents = this.store.workspaceOf(id)?.agents ?? [];
    const lead = agents.find((a) => a.id === id)?.parentId;
    return landing(id, agents, lead ? (this.acpSubs()[lead] ?? []) : []);
  }

  /** Picked before its lead's subagents were first listed: shown after all if it is a teammate. */
  private awaited: string | null = null;

  /** `landingOf`, for a selection. */
  private landOn(id: string): string {
    const to = this.landingOf(id);
    this.awaited = to !== id && !this.acpSubs()[to] ? id : null;
    return to;
  }

  /** The agent to show for a workspace. */
  private shownAgent(wsId: string | null): string | null {
    const id = this.store.agentFor(wsId, this.sims.tabs(this.workspaces().find((w) => w.id === wsId) ?? null));
    return id && this.landOn(id);
  }

  /** hmux-owned subagents of each Claude tab, as the backend last listed them. */
  protected readonly acpSubs = signal<Record<string, AcpSubagentDto[]>>({});
  /** Teammates whose tab is open (a closed one is a chip). */
  private readonly openSubTabIds = signal<ReadonlySet<string>>(new Set());
  private readonly seenSubs = new Set<string>();
  private readonly subNames = inject(SubagentNames);

  /** A teammate picked in the party opens as its tab would; Overview stays. */
  private readonly openPickedMate = effect(() => {
    const id = this.subNames.mateToOpen();
    if (!id) return;
    this.subNames.mateOpened();
    untracked(() => {
      if (!this.overview.visible()) return this.pickAgent(id);
      this.openSubTabIds.update((s) => new Set(s).add(id));
      this.overview.show(id);
    });
  });
  protected readonly heats = inject(HeatService);
  protected readonly top = topLevel;

  /** Something shows with this lead's tab, so a box goes round them. The rail hides chips, reviewers and the toggle. */
  protected inTray(agents: AgentDto[], lead: AgentDto): boolean {
    const subs = this.openSubTabs(agents, lead);
    const team = this.tray(lead);
    if (this.onRail()) return team.visible.length > 0 || subs.some((s) => !s.reviewOf);
    return team.team || subs.length > 0 || this.subChips(lead).length > 0;
  }

  protected openSubTabs(agents: AgentDto[], lead: AgentDto): AgentDto[] {
    const open = this.openSubTabIds();
    return [...this.matesOf(agents, lead).filter((s) => open.has(s.id)), ...reviewsOf(agents, lead.id)];
  }

  protected workingSubs(a: AgentDto): Burner[] {
    return burnersOf(a, a.kind === 'acp' ? this.subNames.names(a.id) : [], (id, sub) => this.heats.heat(id, sub), (id) => {
      const s = this.store.agentById(id);
      return !!s && limitWaitMs(s) !== null;
    });
  }

  protected finishedList(a: AgentDto): SubagentDto[] {
    return a.kind === 'acp' ? [] : (a.subagents ?? []).filter((s) => !atWork(s));
  }

  protected readonly burnerPopup = inject(BurnerPopup);

  /** Picked in the burners' list: show that subagent's work, as its name in the chat does. */
  protected openWork(lead: AgentDto, id: string): void {
    this.burnerPopup.hide();
    const sub = (lead.subagents ?? []).find((s) => s.id === id);
    if (this.overview.visible()) {
      this.overview.show(lead.id, sub ? id : null);
      if (lead.kind === 'acp') this.subNames.requestPin(lead.id, id);
      return;
    }
    if (lead.kind !== 'acp') {
      if (sub) this.openSubagent(lead, sub);
      return;
    }
    this.pickAgent(lead.id);
    this.subNames.requestPin(lead.id, id);
  }

  /** Subagents working for this tab. */
  private workingCount(a: AgentDto): number {
    return a.kind === 'acp' ? this.subNames.working(a.id) : (a.subagents ?? []).filter(atWork).length;
  }

  /** The tab's status in words, with its working subagents. */
  protected tabStatusText(a: AgentDto): string {
    const n = this.workingCount(a);
    const quiet = this.heats.tabQuiet(a, this.now());
    const still = this.workingSubs(a).filter((b) => b.state === 'quiet').length;
    return this.statusText(a) + (quiet ? `, quiet ${quiet}` : '') + (n ? `, ${n} agent${n === 1 ? '' : 's'} working` : '') + (still ? `, ${still} quiet` : '');
  }

  private matesOf(agents: AgentDto[], lead: AgentDto): AgentDto[] {
    const mates = new Set((this.acpSubs()[lead.id] ?? []).filter((s) => s.teammate).map((s) => s.id));
    return subsOf(agents, lead.id).filter((s) => mates.has(s.id));
  }

  /** The lead has a teammate (its Tasks button shows). */
  protected hasTeammates(lead: AgentDto): boolean {
    return (this.acpSubs()[lead.id] ?? []).some((s) => s.teammate);
  }

  protected subTitle(lead: AgentDto, s: AgentDto): string {
    const branch = (this.acpSubs()[lead.id] ?? []).find((m) => m.id === s.id)?.worktreeBranch;
    return s.name + ' — ' + this.statusText(s) + (branch ? ` · ${branch}` : '');
  }

  protected subChips(lead: AgentDto) {
    // A subagent removed since the last listing has no agent here any more.
    const here = new Set((this.store.workspaceOf(lead.id)?.agents ?? []).map((a) => a.id));
    return chipsFor((this.acpSubs()[lead.id] ?? []).filter((s) => s.teammate && here.has(s.id)), this.openSubTabIds());
  }

  /** Right-click on a closed teammate's chip: the agent menu (Remove). */
  protected openSubChipMenu(ev: MouseEvent, id: string): void {
    const agent = this.store.workspaceOf(id)?.agents.find((a) => a.id === id);
    if (agent) this.openMenu(ev, agent);
  }

  protected leadNameOf(a: AgentDto): string | null {
    return a.parentId ? (this.store.workspaceOf(a.id)?.agents.find((x) => x.id === a.parentId)?.name ?? null) : null;
  }

  /** Close a teammate's tab: stop its process, keep its conversation, leave a chip. */
  protected closeSubTab(s: AgentDto): void {
    this.openSubTabIds.update((o) => {
      const n = new Set(o);
      n.delete(s.id);
      return n;
    });
    // A remote running an older hmux cannot remember it: stop it as before.
    void this.api.closeTeammate(s.id).catch(() => this.api.stopAgent(s.id).catch(() => {}));
    if (!s.parentId) return;
    if (this.overview.visible()) {
      // Overview stays: `pickAgent` would leave it.
      if (this.overview.panel() === s.id) this.overview.show(s.parentId);
      if (this.selectedId() === s.id) this.select(s.parentId);
    } else if (this.selectedId() === s.id) this.pickAgent(s.parentId);
  }

  protected reopenSubTab(id: string): void {
    this.pickAgent(id);
  }

  /** Ask for a Claude tab's subagents; open new teammates as tabs, drop vanished ones. */
  private async refreshSubs(leadId: string): Promise<void> {
    let subs: AcpSubagentDto[];
    try {
      subs = await this.api.acpSubagents(leadId);
    } catch {
      return;
    }
    if (this.destroyed) return;
    const before = this.acpSubs()[leadId] ?? [];
    this.acpSubs.update((m) => ({ ...m, [leadId]: subs }));
    this.subNames.update(leadId, subs);
    const ws = this.store.workspaceOf(leadId);
    if (!ws) return;
    const known = new Set(ws.agents.map((a) => a.id));
    const fresh = subs.filter((s) => !known.has(s.id)).map((s) => s.agent);
    if (fresh.length) {
      this.workspaces.update((l) => l.map((w) => (w.id === ws.id ? { ...w, agents: [...w.agents, ...fresh] } : w)));
    }
    // The lead or the owner may have changed a teammate's job or character.
    for (const s of subs) {
      const a = ws.agents.find((x) => x.id === s.id);
      if (a && (a.job !== s.agent.job || a.look !== s.agent.look || !!a.teammate !== !!s.agent.teammate)) this.store.patchAgent(s.id, { job: s.agent.job, look: s.agent.look, teammate: s.agent.teammate });
    }
    // Only teammates are tabs; plain subagents are names in the lead's chat (SubagentNames).
    const toOpen = subs.filter((s) => isTeammateTab(s) && !this.seenSubs.has(s.id)).map((s) => s.id);
    for (const s of subs) this.seenSubs.add(s.id);
    // A teammate that ended is a chip; one that starts again is a tab again.
    // Only the moment it ends: one the owner then opened from its chip stays open.
    const ended = subs.filter((s) => s.teammate && s.ended && before.some((b) => b.id === s.id && !b.ended)).map((s) => s.id);
    const back = subs.filter((s) => isTeammateTab(s) && !this.openSubTabIds().has(s.id) && before.some((b) => b.id === s.id && b.ended)).map((s) => s.id);
    toOpen.push(...back);
    for (const id of ended) if (this.selectedId() === id) this.pickAgent(leadId);
    // A selection remembered from before plain subagents lost their tabs.
    if (subs.some((s) => !s.teammate && s.id === this.selectedId())) this.select(leadId);
    if (toOpen.length || ended.length) {
      this.openSubTabIds.update((o) => {
        const n = new Set([...o, ...toOpen]);
        for (const id of ended) n.delete(id);
        return n;
      });
    }
    const live = new Set(subs.map((s) => s.id));
    for (const gone of subsOf(ws.agents, leadId).filter((a) => !live.has(a.id))) this.dropAgent(gone.id);
    if (this.awaited && live.has(this.awaited)) {
      const id = this.awaited;
      this.awaited = null;
      if (this.selectedId() === leadId && subs.some((s) => s.id === id && s.teammate)) this.pickAgent(id);
    }
  }

  private refreshAllSubs(): void {
    for (const w of this.workspaces()) for (const a of topLevel(w.agents)) if (isClaudeTab(a)) void this.refreshSubs(a.id);
    for (const w of this.workspaces()) for (const a of w.agents) if (isClaudeTab(a)) void this.bg.refresh(a.id);
  }

  /** The subagent whose transcript panel is open (agent id + subagent id). */
  private readonly openSub = signal<{ agentId: string; subId: string } | null>(null);

  /** The open subagent for lead `a`, live from its list (null once it is gone). */
  protected openSubFor(a: AgentDto): SubagentDto | null {
    const o = this.openSub();
    return o && o.agentId === a.id ? (a.subagents ?? []).find((s) => s.id === o.subId) ?? null : null;
  }

  protected openSubagent(a: AgentDto, s: SubagentDto): void {
    this.pickAgent(a.id);
    this.bg.open.set(null);
    this.openSub.set({ agentId: a.id, subId: s.id });
  }

  protected closeSub(): void {
    this.openSub.set(null);
  }

  /** Type a prefix into the lead's prompt (no Enter) and go back to it. */
  protected messageViaLead(a: AgentDto, s: SubagentDto): void {
    const label = (s.label || s.agentType).replace(/[\u0000-\u001f\u007f-\u009f"]/g, ' ').trim().slice(0, 60);
    // Straight into the lead's tmux pane: the terminal view is not mounted while the panel is open.
    this.error.set(null);
    this.api
      .prefillLead(a.id, `Tell the "${label}" agent: `)
      .catch((e: unknown) => this.error.set(`Could not type into the lead: ${errText(e)}`));
    if (this.overview.visible()) this.overview.sub.set(null);
    else this.closeSub();
    setTimeout(() => this.focusPane());
  }

  /** Project menu pick: show it (closing settings, even for the tile already shown). */
  pickWorkspace(id: string): void {
    this.overview.close();
    this.settingsOpen.set(false);
    this.switchWorkspace(id);
  }

  /** A ticket's or a simulator's tab picked in Overview. */
  protected openOverviewTab({ ws, sim, ticketTab }: WorkRow): void {
    this.pickWorkspace(ws.id);
    if (sim) this.pickAgent(sim.id);
    else if (ticketTab !== null) this.showTicketTab(ticketTab);
  }

  /** × and ⌘W in Overview, which stays: as in the tab's own workspace. */
  protected closeOverviewTab({ ws, agent, sim, ticketTab }: WorkRow): void {
    if (sim) void this.closeSim(sim);
    else if (ticketTab !== null) this.closeTicketTab(ticketTab, ws.id);
    else if (agent?.parentId) this.closeSubTab(agent);
    else if (agent) void this.closeTab(agent);
  }

  protected openOverviewMenu(ev: MouseEvent, { agent, sim }: WorkRow): void {
    if (sim) this.openSimMenu(ev, sim);
    else if (agent) this.showAgentMenu(agent, ev);
  }

  /** ⌘B: Tabs ⇄ Board (from Settings it goes to the Board). */
  toggleBoard(): void {
    this.setView(this.settingsOpen() || this.overview.visible() ? true : !this.boardOpen());
  }

  /** The blank ticket in its tab (⌘K, the board's buttons), started with a title or straight into planning when given one. */
  newTicket(opts: { title?: string; plan?: string } = {}): void {
    const ws = this.newTicketWs();
    if (!ws || !this.boardAvailable()) return;
    this.closePalette();
    void this.openBlank(ws, opts);
  }

  /** A linked pair makes new tickets where its "New tickets run on" says, on this Mac while the remote is away. */
  private newTicketWs(): string | null {
    const home = this.home();
    if (!home?.link) return this.workspace()?.id ?? null;
    return home.link.newOnRemote && this.twin() && !this.twinOffline() ? this.twin()!.id : home.id;
  }

  private async openBlank(ws: string, { title, plan }: { title?: string; plan?: string }): Promise<void> {
    this.switchWorkspace(ws);
    const { text } = this.ticketEditor.session(ws, NEW_TICKET);
    let saved = true;
    // One blank page: what it holds becomes a ticket before new words go on it.
    if (plan) saved = await this.ticketEditor.saveBlank(ws, ...this.takeMessage(ws));
    else if (title && Object.values(text()).some((v) => v.trim())) saved = await this.ticketEditor.saveBlank(ws);
    if (this.workspace()?.id !== ws) return;
    this.boardSvc.select(ws, null);
    this.setView(false);
    // Unsaved, the old page stays; the new words wait in Claude's box.
    if (plan || !saved) {
      const key = this.ticketTabs.keyOf(ws, NEW_TICKET);
      this.chatDrafts.set(key, [this.chatDrafts.get(key), plan ?? title].filter(Boolean).join('\n\n'));
    }
    this.ticketTabs.openNew(ws, { plan: saved && !!plan });
    if (saved && title) this.ticketEditor.session(ws, NEW_TICKET).set('title', title);
    if (!plan) setTimeout(() => this.ticketPage()?.focusTitle?.());
  }

  /** The blank page's unsent message to Claude, taken out of its box. */
  private takeMessage(ws: string): [string, string[]] {
    // A page not opened since a relaunch has its message in storage.
    this.ticketEditor.session(ws, NEW_TICKET);
    const key = this.ticketTabs.keyOf(ws, NEW_TICKET);
    const message: [string, string[]] = [this.chatDrafts.get(key), this.chatDrafts.files(key)];
    this.chatDrafts.set(key, '');
    this.chatDrafts.setFiles(key, []);
    return message;
  }

  showTabs(): void {
    this.setView(false);
  }

  showBoard(): void {
    this.setView(true);
  }

  /** ⌥⌘0: Overview over whatever is open, which stays as it is. */
  openOverview(): void {
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.paletteOpen.set(false);
    this.settingsOpen.set(false);
    this.usageHistoryOpen.set(false);
    this.overview.open(this.selectedAgent()?.id);
  }

  toggleOverview(): void {
    if (this.overview.visible() && !this.settingsOpen() && !this.usageHistoryOpen()) this.overview.close();
    else this.openOverview();
  }

  private setView(board: boolean): void {
    this.overview.close();
    this.hideTicketTab();
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.paletteOpen.set(false);
    this.settingsOpen.set(false);
    this.usageHistoryOpen.set(false);
    this.gitView.hide();
    this.filesView.hide();
    this.boardOpen.set(board && this.boardAvailable());
  }

  /** Show the Git view (optionally with the push confirm, or a branch picked out). */
  openGit(what: 'view' | 'push' = 'view', branch?: string | null): void {
    if (!this.gitAvailable()) return;
    this.leaveFarBoard();
    this.overview.close();
    this.hideTicketTab();
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.paletteOpen.set(false);
    this.settingsOpen.set(false);
    this.usageHistoryOpen.set(false);
    this.boardOpen.set(false);
    this.filesView.hide();
    this.gitView.show(what === 'push' ? { push: true } : { branch });
  }

  /** On a board, Files and Git are the Mac's, whichever machine's board it is. */
  private leaveFarBoard(): void {
    const home = this.home();
    if (home && this.boardOpen()) this.switchWorkspace(home.id);
  }

  /** The bring-in pill is the Mac workspace's: its Git view, wherever the tab is. */
  protected openHomeGit(): void {
    const home = this.home();
    if (!home || this.boardOpen() || home.id === this.workspace()?.id) return this.openGit();
    this.switchWorkspace(home.id);
    // The branch pill has yet to read this repo: open once it has.
    this.gitWanted = true;
  }

  protected onRepo(repo: boolean): void {
    this.gitRepo.set(repo);
    if (!repo || !this.gitWanted) return;
    this.gitWanted = false;
    this.openGit();
  }

  closeGit(): void {
    this.gitView.hide();
  }

  /** Show the Files view. */
  openFiles(): void {
    if (!this.filesAvailable()) return;
    this.leaveFarBoard();
    this.overview.close();
    this.hideTicketTab();
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.paletteOpen.set(false);
    this.settingsOpen.set(false);
    this.usageHistoryOpen.set(false);
    this.boardOpen.set(false);
    this.gitView.hide();
    this.filesView.show();
  }

  closeFiles(): void {
    this.filesView.hide();
  }

  /** ⌘\: the agent sidebar between full width and an icon rail. */
  toggleSideRail(): void {
    this.sideRail.update((v) => !v);
    writeFlag(SIDE_RAIL_KEY, this.sideRail());
  }

  /** ⌘E: Tabs ⇄ Files. */
  toggleFiles(): void {
    if (this.filesOpen() && !this.settingsOpen() && !this.overview.visible()) this.closeFiles();
    else this.openFiles();
  }

  /** ⇧⌘G: the Git side pane on or off. */
  toggleGitPane(): void {
    if (!this.gitAvailable()) return;
    const on = !this.gitPaneShown();
    if (on) {
      this.overview.close();
      this.closeGit();
      this.settingsOpen.set(false);
      this.usageHistoryOpen.set(false);
    }
    this.gitPaneOpen.set(on);
    if (!on) {
      this.paneDiff.set(null);
      this.paneCommit.set(null);
    }
    try {
      localStorage.setItem(GIT_PANE_KEY, on ? '1' : '0');
    } catch {
      /* storage off: the pane still toggles for this session */
    }
  }

  /** ⌘G: Tabs ⇄ Git. */
  toggleGit(): void {
    if (this.gitOpen() && !this.settingsOpen() && !this.overview.visible()) this.closeGit();
    else if (this.gitAvailable()) this.openGit();
  }

  protected openSettingsAt(section: SettingsSection | undefined, agent?: AgentId, boardWorkspace?: string): void {
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.paletteOpen.set(false);
    this.settingsSection.set(section);
    this.settingsAgent.set(agent);
    this.settingsBoardWorkspace.set(boardWorkspace);
    // Already open: it reads where to start only once.
    if (section) this.settingsPanel()?.go(section, agent, boardWorkspace);
    this.usageHistoryOpen.set(false);
    this.settingsOpen.set(true);
  }

  /** Open the usage history view (only while the usage meter is on). */
  openUsageHistory(): void {
    if (!this.settings().usageMeter) return;
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.paletteOpen.set(false);
    this.settingsOpen.set(false);
    this.usageHistoryOpen.set(true);
  }

  /** Close it and hand focus back to the usage pill (else the pane). */
  closeUsageHistory(): void {
    this.usageHistoryOpen.set(false);
    afterNextRender(
      () => {
        const pill = document.querySelector<HTMLElement>('hmx-usage-meter .pill');
        if (pill) pill.focus();
        else this.focusMain();
      },
      { injector: this.injector },
    );
  }

  onBoardNotify(text: string): void {
    this.showToast(text);
  }

  toggleSettings(): void {
    if (this.settingsOpen()) this.settingsOpen.set(false);
    else this.openSettingsAt(undefined);
  }

  /** Show another workspace. Its agents keep running; only the pane re-attaches. */
  switchWorkspace(id: string): void {
    if (id === this.workspace()?.id || !this.workspaces().some((w) => w.id === id)) return;
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.error.set(null);
    this.gitWanted = false;
    const from = this.workspace()?.id;
    if (from) this.boardWas[from] = this.boardOpen();
    this.ticketTabs.hide();
    this.selectedWorkspaceId.set(id);
    this.selectedId.set(this.shownAgent(id));
    this.boardOpen.set((this.boardWas[id] ?? false) && this.boardAvailable());
    const tab = this.ticketTabs.activeFor(id);
    if (!this.boardOpen() && tab !== null && this.ticketTabs.tabs(id).includes(tab)) this.ticketTabs.activate(id, tab);
    this.linked.shown(id);
    // Nobody to tell while its remote is away.
    if (this.linked.offline(id)) return;
    this.api
      .selectWorkspace(id)
      .catch((e: unknown) => this.error.set(`Could not switch workspace: ${errText(e)}`));
  }

  /** "Add workspace…" and the first-run card: pick a folder, add it (or find it) and show it.
   *  With a remote's id the folder is chosen on that machine instead. */
  async addWorkspace(remoteId: string | null = null): Promise<void> {
    if (remoteId) {
      const r = this.remotes.remotes().find((x) => x.id === remoteId);
      if (r) this.folderBrowser.set({ id: r.id, name: r.name });
      return;
    }
    let path: string | null;
    let ws: WorkspaceDto;
    try {
      path = await this.api.pickFolder();
      if (!path) return;
      ws = await this.api.createWorkspace('', path);
    } catch (e) {
      this.error.set(`Could not add workspace: ${errText(e)}`);
      return;
    }
    this.showAdded(ws);
  }

  /** The remote folder browser chose `path` on remote `id`. */
  async addRemoteWorkspace(id: string, path: string): Promise<void> {
    this.folderBrowser.set(null);
    let ws: WorkspaceDto;
    try {
      ws = await this.api.createWorkspace('', path, id);
    } catch (e) {
      this.error.set(`Could not add workspace: ${errText(e)}`);
      return;
    }
    this.showAdded({ ...ws, connectionId: id });
  }

  private showAdded(ws: WorkspaceDto): void {
    this.error.set(null);
    this.overview.close();
    this.settingsOpen.set(false);
    const added = { ...ws, agents: ws.agents ?? [] };
    this.workspaces.update((l) => (l.some((w) => w.id === added.id) ? l : [...l, added]));
    this.store.seedLastAgent(added);
    // The backend already selected it (create selects, dedupe included).
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.selectedWorkspaceId.set(added.id);
    this.selectedId.set(this.shownAgent(added.id));
    if (added.trusted === false) this.askTrust(added.id);
  }

  /** Ask "Trust this folder?": after adding a project, and from its Not trusted pill. */
  protected askTrust(id: string): void {
    this.trustAsk.set(id);
  }

  protected closeTrust(): void {
    this.trustAsk.set(null);
  }

  protected async trustFolder(ws: WorkspaceDto): Promise<void> {
    this.closeTrust();
    try {
      await this.api.trustWorkspace(ws.id);
      this.workspaces.update((l) => l.map((w) => (w.id === ws.id ? { ...w, trusted: true } : w)));
    } catch (e) {
      this.error.set(`Could not trust the folder: ${errText(e)}`);
    }
  }

  /** Orders being saved, oldest first: a refetch landing meanwhile must not undo them. */
  private pendingOrders: string[][] = [];
  /** Saves run one at a time, so the last order made is the one that sticks. */
  private orderSaves: Promise<void> = Promise.resolve();

  /** Put one machine's workspaces in this order: at once here, then saved. A failure resyncs from the backend. */
  reorderWorkspaces(listed: string[]): void {
    const all = this.workspaces();
    const machine = all.find((w) => w.id === listed[0])?.connectionId ?? null;
    // A machine saves all its workspaces' order: the twins it has go last.
    const ids = [...listed, ...all.filter((w) => (w.connectionId ?? null) === machine && this.linked.isTwin(w.id)).map((w) => w.id)];
    this.workspaces.update((l) => applyOrder(l, ids));
    this.pendingOrders.push(ids);
    this.orderSaves = this.orderSaves.then(async () => {
      try {
        await this.api.reorderWorkspaces(ids);
        this.pendingOrders = this.pendingOrders.filter((o) => o !== ids);
      } catch (e) {
        this.pendingOrders = this.pendingOrders.filter((o) => o !== ids);
        this.error.set(`Could not reorder workspaces: ${errText(e)}`);
        await this.refetch();
      }
    });
  }

  /** Star or unstar a workspace: at once here, then saved. A failure resyncs from the backend. */
  async toggleFavorite(ws: WorkspaceDto): Promise<void> {
    const favorite = !ws.favorite;
    this.workspaces.update((l) => l.map((w) => (w.id === ws.id ? { ...w, favorite } : w)));
    try {
      await this.api.setFavorite(ws.id, favorite);
    } catch (e) {
      this.error.set(`Could not update favorites: ${errText(e)}`);
      await this.refetch();
    }
  }

  openWorkspaceMenu(ws: WorkspaceDto): void {
    const list = this.linked.listed();
    const step = (by: -1 | 1) => {
      const ids = movedBy(list, ws.id, by);
      return ids && (() => this.reorderWorkspaces(ids));
    };
    this.wsMenu
      .open(ws, {
        rename: () => this.startWsRename(ws.id),
        reveal: () =>
          void this.api
            .revealWorkspace(ws.id)
            .catch((e: unknown) => this.error.set(`Could not reveal workspace: ${errText(e)}`)),
        remove: () => void this.removeWorkspace(ws.id),
        enableBoard: () => void this.enableBoard(ws),
        link: () => this.openSettingsAt('board', undefined, ws.id),
        favorite: () => void this.toggleFavorite(ws),
        ...(movable(list, ws.id).length > 1 ? { move: { up: step(-1), down: step(1) } } : {}),
      })
      .catch((e: unknown) => this.error.set(`Could not open menu: ${errText(e)}`));
  }

  /** A plain folder becomes a repo (after asking), so it gets the board and git panel. */
  private async enableBoard(ws: WorkspaceDto): Promise<void> {
    if (!(await this.wsMenu.confirmGitInit(ws))) return;
    try {
      await this.api.boardGitInit(ws.id);
    } catch (e) {
      this.error.set(`Could not enable the board: ${errText(e)}`);
      return;
    }
    await this.refetch();
  }

  async removeWorkspace(id: string): Promise<void> {
    const ws = this.workspaces().find((w) => w.id === id);
    if (!ws || !(await this.wsMenu.confirmRemove(ws))) return;
    this.removingWs = id;
    // Its agent-removed events arrive before the invoke resolves: unmount the
    // pane now so no neighbour agent of the doomed workspace gets attached.
    if (this.workspace()?.id === id) this.selectedId.set(null);
    try {
      await this.api.removeWorkspace(id);
    } catch (e) {
      this.error.set(`Could not remove workspace: ${errText(e)}`);
      await this.refetch();
      return;
    } finally {
      this.removingWs = null;
    }
    this.error.set(null);
    this.dropWorkspace(id);
  }

  /** Rename edits the title-bar project name, so a hidden workspace (or settings' cover) gives way first. */
  private startWsRename(id: string): void {
    this.overview.close();
    this.settingsOpen.set(false);
    this.switchWorkspace(id);
    this.editingWsId.set(id);
  }

  async commitWsRename(ws: WorkspaceDto, value: string): Promise<void> {
    // Enter then blur (or Esc then blur) must act only once.
    if (this.editingWsId() !== ws.id) return;
    this.editingWsId.set(null);
    if (!value.trim() || value.trim() === ws.name) return;
    try {
      const updated = await this.api.renameWorkspace(ws.id, value);
      this.workspaces.update((l) => l.map((w) => (w.id === ws.id ? { ...w, name: updated.name } : w)));
      this.error.set(null);
    } catch (e) {
      this.error.set(`Could not rename workspace: ${errText(e)}`);
    }
  }

  cancelWsRename(): void {
    this.editingWsId.set(null);
  }

  async newAgent(kind: NewAgentKind = 'claude', wsId = this.workspace()?.id): Promise<void> {
    const ws = this.workspaces().find((w) => w.id === wsId);
    if (!ws || this.cantReach(ws.id)) return;
    let agent: AgentDto;
    try {
      agent = await this.api.createAgent(ws.id, undefined, kind);
    } catch (e) {
      this.error.set(`Could not start ${kind === 'shell' ? 'terminal' : 'agent'}: ${errText(e)}`);
      return;
    }
    this.addAndSelect(ws.id, agent);
  }

  /** The arrow beside Terminals' + has something to list. The connections are this Mac's. */
  protected serversFor(ws: WorkspaceDto): boolean {
    return !ws.connectionId && (this.servers.servers().length > 0 || this.servers.available().length > 0);
  }

  /** A new shell on a saved server, in a tab of its own. */
  async openServer(id: string, wsId = this.home()?.id): Promise<void> {
    const ws = this.workspaces().find((w) => w.id === wsId);
    if (!ws || ws.connectionId) return;
    try {
      this.addAndSelect(ws.id, await this.servers.open(ws.id, id));
    } catch (e) {
      this.error.set(`Could not open ${this.servers.byId(id)?.name ?? 'the server'}: ${errText(e)}`);
    }
  }

  /** Settings › Servers › Sign in: its terminal, where ssh asks. */
  async signInServer(id: string): Promise<void> {
    const ws = this.toLocalWorkspace();
    if (ws) await this.openServer(id, ws.id);
  }

  /** Open a simulator beside the focused tab, or show the tab it has. No `udid`: the one this workspace opens first. */
  async openSimulator(udid?: string): Promise<void> {
    // Simulators are this Mac's: beside its own tabs.
    const ws = this.home();
    if (!ws) return;
    let tab: SimTab;
    try {
      tab = await this.api.openSimulator(ws.id, { udid, besideId: this.workspace()?.id === ws.id ? (this.selectedId() ?? undefined) : undefined });
    } catch (e) {
      this.error.set(`Could not open simulator: ${errText(e)}`);
      return;
    }
    this.error.set(null);
    if (this.home()?.id !== ws.id) return;
    this.focusAgent(tab.id);
    // Its tab comes with the state, which then selects it.
    if (this.pendingFocus === tab.id) await this.refetch();
  }

  /**
   * Agents › Claude › About you › Find rules: a Claude tab on this Mac that reads the
   * project notes and suggests rules. Settings closes, so errors can be seen.
   */
  async findRules(): Promise<void> {
    const ws = this.toLocalWorkspace();
    if (!ws) return;
    let agent: AgentDto;
    try {
      agent = await this.api.createAgent(ws.id, 'Find rules', 'acp');
    } catch (e) {
      this.error.set(`Could not start agent: ${errText(e)}`);
      return;
    }
    let prompt: string;
    try {
      prompt = await this.api.aboutYouFind(agent.id);
    } catch (e) {
      await this.api.removeAgent(agent.id).catch(() => {});
      this.error.set(errText(e));
      return;
    }
    this.addAndSelect(ws.id, agent);
    try {
      await this.api.acpPrompt(agent.id, prompt);
    } catch (e) {
      this.error.set(errText(e));
    }
  }

  /** Close Settings for a tab that has to be on this Mac: the open workspace, else the first one here. */
  private toLocalWorkspace(): WorkspaceDto | null {
    this.settingsOpen.set(false);
    const current = this.workspace();
    const ws = [current, this.home(), ...this.workspaces()].find((w) => w && !w.connectionId);
    if (!ws) {
      this.error.set('Add a workspace on this Mac first.');
      return null;
    }
    this.switchWorkspace(ws.id);
    return ws;
  }

  /** Settings › Agents › Sign in: a Terminal tab with that agent's own login. */
  async signInAgent(id: AgentId): Promise<void> {
    // Local has no sign-in.
    if (id === 'local') return;
    const ws = this.toLocalWorkspace();
    if (!ws) return;
    try {
      this.addAndSelect(ws.id, await this.api.acpLogin(ws.id, id));
    } catch (e) {
      this.error.set(`Could not open ${AGENT_NAMES[id]} to log in: ${errText(e)}`);
    }
  }

  /** A Claude tab isn't logged in: open a Terminal tab running Claude Code, where the user logs in. */
  async agentLogin(agent: AgentDto): Promise<void> {
    // A remote's tab whose Claude runs here signs in here.
    const ws = this.claudeHere.mine(agent)
      ? this.toLocalWorkspace()
      : (this.store.workspaceOf(agent.id) ?? this.workspace());
    if (!ws) return;
    const harness = harnessOf(agent);
    try {
      this.addAndSelect(ws.id, await this.api.acpLogin(ws.id, usageAgentOf(agent) ?? undefined));
    } catch (e) {
      this.error.set(`Could not open ${harness?.label ?? 'Claude Code'} to log in: ${errText(e)}`);
    }
  }

  /** A new tab, shown where the owner is: in Overview it opens there, and is its workspace's selected tab too. */
  private addAndSelect(wsId: string, agent: AgentDto): void {
    this.error.set(null);
    this.settingsOpen.set(false);
    if (this.linked.homeOf(wsId) === this.home()?.id && !this.overview.visible()) this.switchWorkspace(wsId);
    if (this.overview.visible()) {
      this.usageHistoryOpen.set(false);
      this.workspaces.update((l) => l.map((w) => (w.id === wsId ? { ...w, agents: [...w.agents, agent] } : w)));
      this.showInOverview(agent.id);
      return;
    }
    this.hideTicketTab();
    this.boardOpen.set(false);
    this.gitView.hide();
    this.filesView.hide();
    this.workspaces.update((l) => l.map((w) => (w.id === wsId ? { ...w, agents: [...w.agents, agent] } : w)));
    this.select(agent.id);
  }

  /**
   * Files dropped on a terminal tab (Claude Code or Terminal): type their
   * escaped paths, as Terminal.app does. A Claude tab's chat pane handles
   * its own drops; an open subagent panel takes none.
   */
  private onFileDrop(e: FileDropEvent): void {
    const id = this.overviewInFront() ? this.panelAgent() : null;
    const a = id ? this.store.agentById(id) : this.selectedAgent();
    if ((id ? this.overview.sub() : this.paneCovered()) || e.type !== 'drop' || !e.paths.length || !a || a.kind === 'acp' || (!id && this.openSubFor(a))) return;
    // Dictation must not go on to erase what is about to be typed.
    if (this.voice.ownerId() === a.id) this.voice.detach();
    void this.api.writePane(a.id, shellPaths(e.paths)).catch((err: unknown) => this.error.set(`Could not drop files: ${errText(err)}`));
  }

  paneKey(id: string): string {
    return `${id}:${this.paneGen()[id] ?? 0}`;
  }

  /** What had the keyboard when ⌘K opened. */
  private beforePalette: HTMLElement | null = null;

  /** Hand the keyboard back to the focused cell's terminal. */
  private focusMain(): void {
    if (this.overview.visible()) return this.overviewRef()?.focusPanel();
    if (this.ticketTabOpen() !== null) {
      // The terminal is behind the ticket: back to where the caret was on it.
      if (this.beforePalette?.isConnected) this.beforePalette.focus({ preventScroll: true });
      this.beforePalette = null;
      return;
    }
    (this.groupRef() ?? this.paneRef() ?? this.simPaneRef())?.focus();
  }

  // Per-cell lookups handed to the group view (stable references).
  protected readonly paneKeyFn = (id: string) => this.paneKey(id);
  protected readonly leadNameFn = (a: AgentDto) => this.leadNameOf(a);
  protected readonly hasTeammatesFn = (a: AgentDto) => this.hasTeammates(a);
  private agentsBeside(a: AgentDto): AgentDto[] {
    return this.workspaces().find((w) => w.agents.some((x) => x.id === a.id))?.agents ?? [];
  }

  private reviewWords(a: AgentDto): string {
    const mark = reviewMark(this.agentsBeside(a), a.id);
    return mark ? { needs_you: 'reviewer needs you', working: 'reviewer running', done: 'reviewer done' }[mark] : '';
  }

  /** What a tab shows, wherever it is listed. */
  protected readonly tabHost: TabHost = {
    statusText: (a) => this.tabStatusText(a),
    elapsed: (a) => (this.isClaude(a) && (a.status === 'running' || this.waitingOnBg(a)) ? this.elapsed(a) : null),
    checks: (a) => {
      const c = checksOf(a);
      return c ? checksTab(c, this.now()) : null;
    },
    quiet: (a) => this.heats.tabQuiet(a, this.now()),
    limitResets: (a) => this.limitResets(a),
    burners: (a) => this.workingSubs(a),
    finished: (a) => this.finishedList(a).length,
    review: (a) => reviewMark(this.agentsBeside(a), a.id),
    renaming: (a) => this.editingId() === a.id,
    rename: (a, name) => (name === null ? this.cancelRename() : void this.commitRename(a, name)),
    simState: (s) => this.simState(s),
    simTablet: (s) => this.simTablet(s),
    railState: (t) => (isSim(t) ? { state: this.useOf(t) || this.simState(t), stopped: false } : { state: [this.useOf(t) || this.statusText(t), this.reviewWords(t)].filter(Boolean).join(' · '), stopped: t.status === 'stopped' && commandState(t) !== 'done' }),
  };

  protected readonly overviewHost: OverviewHost = {
    ...this.tabHost,
    reason: (a) => this.needsReason(a),
    tabOpen: (a) => this.openSubTabIds().has(a.id),
    leadName: (a) => this.leadNameOf(a),
    hasTeammates: (a) => this.hasTeammates(a),
    sims: (ws) => this.sims.tabs(ws),
    ticketTabs: (ws) => this.ticketTabs.tabs(ws.id).map((id) => {
      const current = ws.id === this.workspace()?.id;
      const t = current ? this.ticketOf(id) : null;
      return { id, name: (current && this.ticketTitle(id)) || null, label: t ? ticketLabel(t) : undefined };
    }),
    paneKey: (a) => this.paneKey(a.id),
    fontSize: () => this.settings().fontSize,
    theme: () => this.resolvedTheme(),
    waitingOnBg: (a) => this.waitingOnBg(a),
    machine: (ws) => (ws.connectionId ? (this.remotes.remotes().find((r) => r.id === ws.connectionId)?.name ?? null) : null),
    twinOf: (ws) => {
      const t = this.linked.twins().get(ws.id);
      return t ? { ws: t, name: ws.link!.remoteName, offline: this.linked.offline(t.id) } : null;
    },
    toBring: (ws) => (ws.link && !ws.connectionId ? (this.links.state(ws.id)()?.tickets.length ?? 0) : 0),
  };
  protected readonly elapsedFn = (a: AgentDto) => this.elapsed(a);
  protected readonly waitingOnBgFn = (a: AgentDto) => this.waitingOnBg(a);
  protected readonly openSubFn = (a: AgentDto) => this.openSubFor(a);

  /** The cell under the pointer or keyboard became the focused one. Idempotent: a click fires both pointerdown and focusin. */
  protected onFocusCell(id: string): void {
    if (this.cellIdOf(this.selectedId()) !== id) this.select(id);
  }

  protected readonly drag = inject(TabDrag);

  /**
   * Strip order: a group's members sit together (in layout order) where its
   * first member is; solo tabs stay put. A group with under two live top-level
   * members shows as plain tabs. Chats, then ticket agents, then terminals.
   */
  protected stripItems(ws: WorkspaceDto): StripItem[] {
    // Simulators are this Mac's: none under a remote's section.
    const sims = this.linked.isTwin(ws.id) ? [] : this.sims.tabs(ws);
    return stripItems([...this.top(ws.agents), ...sims], ws.groups ?? []);
  }

  /** The sidebar's groups, in `stripItems` order. */
  protected sideGroups(ws: WorkspaceDto): Record<Section, StripItem[]> {
    const items = this.stripItems(ws);
    const of = (s: Section) => items.filter((i) => sectionOf(i) === s);
    return { chats: of('chats'), tickets: of('tickets'), terminals: of('terminals') };
  }

  /** Top-level tabs in the order the strip shows them (group members together). */
  protected shownTabs(ws: WorkspaceDto): TabDto[] {
    return this.stripItems(ws).flatMap((it) => it.members.map((m) => m.a));
  }

  protected dragName(id: string): string {
    const ws = this.store.workspaceOf(id);
    return [...(ws?.agents ?? []), ...(ws?.sims ?? [])].find((a) => a.id === id)?.name ?? '';
  }

  /** The tab under the pointer while dragging, for its drop highlight. */
  protected dropTabId(): string | null {
    const o = this.drag.over();
    return o.kind === 'tab' ? o.agentId : null;
  }

  /** Where the dragged tab would land: the hovered cell's rect, narrowed to the zone's edge (all of it for center). */
  protected dropHighlight(): { left: number; top: number; width: number; height: number } | null {
    const o = this.drag.over();
    if (o.kind !== 'cell') return null;
    const el = document.querySelector<HTMLElement>(`${this.overview.visible() ? 'hmx-overview ' : ''}[data-cell="${CSS.escape(o.agentId)}"]`);
    if (!el) return null;
    return dropRect(el.getBoundingClientRect(), o.zone);
  }

  /** Press on a top-level tab: a click selects as ever; moving 6px starts a drag. */
  protected onTabDown(ev: PointerEvent, a: TabDto): void {
    if (ev.button !== 0 || this.editingId() === a.id) return;
    const t = ev.target as HTMLElement | null;
    if (t?.closest('.close, input') || ev.shiftKey || ev.metaKey || ev.ctrlKey) return;
    this.drag.start(a.id, ev);
  }

  /** A tab was released over `target`: regroup, apply locally, save. Anything refused changes nothing. */
  private dropTab(dragId: string, target: DragTarget): void {
    const ws = this.store.workspaceOf(dragId);
    if (!ws) return;
    const next = groupsAfterDrop([...this.top(ws.agents), ...this.sims.tabs(ws)], ws.groups ?? [], dragId, target);
    if (!next) return;
    this.workspaces.update((l) => l.map((w) => (w.id === ws.id ? { ...w, groups: next } : w)));
    const saved = this.saveGroups(ws.id, next);
    const link = target.kind === 'cell' || target.kind === 'tab' ? this.termLinks.dropped(dragId, target.agentId, ws.groups ?? [], next) : null;
    // Linking puts a terminal in no split beside its agent, so the split must be saved first.
    if (link) void saved.then((ok) => (ok ? this.termLinks.linkDropped(link.terminal, link.agentId) : undefined));
  }

  /** Groups being saved, per workspace: a refetch landing meanwhile must not undo them. */
  private readonly pendingGroups = new Map<string, { groups: GroupDto[]; saves: number }>();

  /** Save groups already applied locally; false when it failed, which resyncs from the backend. */
  private saveGroups(wsId: string, groups: GroupDto[]): Promise<boolean> {
    this.pendingGroups.set(wsId, { groups, saves: (this.pendingGroups.get(wsId)?.saves ?? 0) + 1 });
    const settle = () => {
      const p = this.pendingGroups.get(wsId);
      if (!p) return;
      if (p.saves <= 1) this.pendingGroups.delete(wsId);
      else this.pendingGroups.set(wsId, { ...p, saves: p.saves - 1 });
    };
    return this.api.setGroups(wsId, groups).then(
      () => (settle(), true),
      (err: unknown) => {
        settle();
        this.error.set(`Could not save layout: ${errText(err)}`);
        void this.refetch();
        return false;
      },
    );
  }

  /** A divider drag ended: apply the ratio locally, then save the groups. */
  protected onRatioChange(wsId: string, g: GroupDto, e: { path: ('a' | 'b')[]; ratio: number }): void {
    const ws = this.workspaces().find((w) => w.id === wsId);
    if (!ws) return;
    const groups = ws.groups.map((x) => (x.id === g.id ? { ...x, tree: setRatio(x.tree, e.path, e.ratio) } : x));
    this.workspaces.update((l) => l.map((w) => (w.id === ws.id ? { ...w, groups } : w)));
    void this.saveGroups(ws.id, groups);
  }

  /** Tabs ⌘/Ctrl- or Shift-clicked into a multiselection (always two or more, or empty). */
  protected readonly marks = signal<ReadonlySet<string>>(new Set());

  /** Marked tabs that are still in the strip, in strip order. */
  private markedIds(): string[] {
    const m = this.marks();
    return this.markOrder().filter((id) => m.has(id));
  }

  /** Strip tabs that are agents, not Terminal or command tabs, on the machine of `of`. */
  private agentTabIds(of: string): string[] {
    const kind = new Map((this.store.workspaceOf(of)?.agents ?? []).map((a) => [a.id, a.kind]));
    return this.stripOrder(of).filter((id) => kind.get(id) !== 'shell');
  }

  /** One machine's agent tabs in strip order: what "close others" and the like reach. */
  private stripOrder(of: string): string[] {
    const ws = this.store.workspaceOf(of);
    return ws ? this.shownTabs(ws).filter((a) => !isSim(a)).map((a) => a.id) : [];
  }

  /** Every agent tab on screen, the remote's section included: what can be marked together. */
  private markOrder(): string[] {
    return this.bothSides()
      .filter((w) => w.id !== this.twin()?.id || !this.twinFolded())
      .flatMap((w) => this.shownTabs(w))
      .filter((a) => !isSim(a))
      .map((a) => a.id);
  }

  /** Plain click shows the tab; ⌘/Ctrl toggles it in the selection, Shift selects the range from the shown tab. */
  protected onTabClick(ev: MouseEvent, a: AgentDto): void {
    if (!ev.metaKey && !ev.ctrlKey && !ev.shiftKey) {
      this.marks.set(new Set());
      this.pickLead(a);
      return;
    }
    const order = this.markOrder();
    const shown = this.selectedId();
    const next = ev.shiftKey
      ? new Set(rangeIds(order, shown, a.id))
      : toggled(this.marks().size ? this.marks() : new Set(shown && order.includes(shown) ? [shown] : []), a.id);
    this.marks.set(next.size > 1 ? next : new Set());
  }

  /** Confirm once, then remove each agent; one failure stops the rest and reports. */
  private async removeMany(ids: string[]): Promise<void> {
    const agents = this.bothSides().flatMap((w) => w.agents).filter((a) => ids.includes(a.id));
    if (!agents.length || !(await this.menu.confirmRemoveMany(agents))) return;
    this.marks.set(new Set());
    await this.run('remove', async () => {
      for (const a of agents) {
        await this.api.removeAgent(a.id);
        this.dropAgent(a.id);
      }
    });
  }

  openMenu(ev: MouseEvent, agent: AgentDto): void {
    ev.preventDefault();
    const all = this.markOrder();
    const order = this.stripOrder(agent.id);
    const marked = this.markedIds();
    if (marked.length > 1 && marked.includes(agent.id)) {
      this.menu
        .showMarked(marked.length, closeTargets(all, marked, 'others').length > 0, (action) =>
          void this.removeMany(action === 'remove' ? marked : closeTargets(all, marked, 'others')),
        )
        .catch((e: unknown) => this.error.set(`Could not open menu: ${errText(e)}`));
      return;
    }
    if (this.marks().size) this.marks.set(new Set());
    const close = order.includes(agent.id)
      ? {
          left: closeTargets(order, [agent.id], 'left').length > 0,
          right: closeTargets(order, [agent.id], 'right').length > 0,
          others: closeTargets(order, [agent.id], 'others').length > 0,
          agents: this.agentTabIds(agent.id).length > 0,
        }
      : undefined;
    this.showAgentMenu(agent, ev, close);
  }

  private showAgentMenu(agent: AgentDto, ev: MouseEvent, close?: CloseAvail): void {
    ev.preventDefault();
    this.menu
      .show(
        this.models.withChoice(agent),
        (action) => void this.onMenuAction(action, agent),
        (choice) => void this.switchModel(agent, choice),
        close,
        (job) => void this.setJob(agent, job),
        () => void this.newLook(agent),
      )
      .catch((e: unknown) => this.error.set(`Could not open menu: ${errText(e)}`));
  }

  private readonly models = inject(ModelSwitcher);
  private readonly claudeModels = inject(ClaudeModels);

  /** Hand the keyboard back to the terminal (after the model picker). */
  focusPane(): void {
    this.focusMain();
  }

  /** Tab menu → Model ▸: show that agent (its pane must be attached), then type `/model`. */
  async switchModel(agent: AgentDto, choice: ModelChoice): Promise<void> {
    if ((this.overview.visible() ? this.panelAgent() : this.selectedAgent()?.id) !== agent.id) this.focusAgent(agent.id);
    try {
      await this.models.choose(agent, choice);
    } catch (e) {
      this.error.set(`Could not switch model: ${errText(e)}`);
    }
    this.focusPane();
  }

  /** Tab menu → Character ▸ New Character. */
  private async newLook(agent: AgentDto): Promise<void> {
    try {
      const saved = await this.api.newAgentLook(agent.id);
      this.store.patchAgent(saved.id, { look: saved.look });
    } catch (e) {
      this.error.set(`Could not change the character: ${errText(e)}`);
    }
  }

  /** Tab menu → Character ▸, a job. */
  private async setJob(agent: AgentDto, job: Job): Promise<void> {
    try {
      const saved = await this.api.setAgentJob(agent.id, job);
      this.store.patchAgent(saved.id, { job: saved.job });
    } catch (e) {
      this.error.set(`Could not change the character: ${errText(e)}`);
    }
  }

  /** Its session is a new one: mount the pane afresh so it attaches to that. */
  private remountPane(id: string): void {
    this.paneGen.update((g) => ({ ...g, [id]: (g[id] ?? 0) + 1 }));
  }

  async onMenuAction(action: AgentMenuAction, agent: AgentDto): Promise<void> {
    if (this.cantReach(agent.id)) return;
    switch (action) {
      case 'rename':
        // Overview's collapsed list has no names to write in.
        if (this.overview.visible() && this.overview.rail() && !this.overview.narrow()) this.overview.toggleRail();
        this.editingId.set(agent.id);
        return;
      case 'restart':
        return this.run('restart', async () => {
          // A chat tab at work restarts by itself once that is over.
          if (agent.kind === 'acp' && (await this.restartWait.begin(agent.id))) return;
          // Status comes from the backend's agent-status events only: a
          // local patch here could clobber a newer one.
          await this.api.restartAgent(agent.id);
          this.remountPane(agent.id);
        });
      case 'stop':
        return this.run('stop', () => this.api.stopAgent(agent.id));
      case 'close-left':
      case 'close-right':
      case 'close-others': {
        const scope = action === 'close-left' ? 'left' : action === 'close-right' ? 'right' : 'others';
        return this.removeMany(closeTargets(this.stripOrder(agent.id), [agent.id], scope));
      }
      case 'close-agents':
        // Every agent tab (Claude, Claude Code, Codex, Grok Build); Terminal and command tabs stay. One confirm.
        return this.removeMany(this.agentTabIds(agent.id));
      case 'remove': {
        if (!(await this.menu.confirmRemove(agent))) return;
        return this.run('remove', async () => {
          await this.api.removeAgent(agent.id);
          this.dropAgent(agent.id);
        });
      }
    }
  }

  /** A pane's ⋯ menu: the tab actions, Reload for a chat, and the account rows' follow-ups. */
  async onPaneAction(action: PaneAction, agent: AgentDto, err?: unknown): Promise<void> {
    switch (action) {
      case 'reload':
        return this.run('reload', async () => {
          if (!(await this.restartWait.begin(agent.id))) await this.api.acpReload(agent.id);
        });
      case 'login-terminal':
        return this.agentLogin(agent);
      case 'login-failed':
      case 'logout-failed':
        this.error.set(`Could not ${action === 'login-failed' ? 'log in' : 'log out'}: ${errText(err)}`);
        return;
      default:
        return this.onMenuAction(action, agent);
    }
  }

  async commitRename(agent: AgentDto, value: string): Promise<void> {
    // Enter then blur (or Esc then blur) must act only once.
    if (this.editingId() !== agent.id) return;
    this.editingId.set(null);
    if (!value.trim()) return;
    await this.run('rename', async () => {
      const a = await this.api.renameAgent(agent.id, value);
      this.store.patchAgent(agent.id, { name: a.name });
    });
  }

  cancelRename(): void {
    this.editingId.set(null);
  }

  /**
   * ⌘1-9 -> tab N in the current workspace, ⌥⌘1-9 -> workspace N, ⌘T / ⇧⌘T / ⌥⌘C / ⌥⌘G -> new Claude tab / terminal / Codex tab / Grok Build tab, ⌘W -> close the selected tab
   * (not while typing in a field);
   * ⌘, toggles settings, ⌘K the palette and ⌘J opens the newest alert anywhere; Esc closes settings unless a tab
   * rename field has it.
   */
  private readonly onKeydown = (e: KeyboardEvent): void => {
    // No shortcut reaches what the start screen covers.
    if (this.covering()) return;
    const active = document.activeElement;
    // The notifications panel takes the first Esc (closes itself).
    if (e.key === 'Escape' && active?.closest('hmx-notifications .panel')) return;
    // A rule being edited in Settings takes the first Esc (cancels the edit).
    if (e.key === 'Escape' && active?.matches('hmx-about-you-settings input')) return;
    // An open dropdown takes the first Esc (closes itself; a theme preview reverts).
    if (e.key === 'Escape' && active?.closest('hmx-select .panel')) return;
    // The theme picker takes the first Esc while a theme is previewed (reverts it).
    if (e.key === 'Escape' && this.themePreview() !== null && active?.closest('hmx-theme-picker')) return;
    if (e.key === 'Escape' && this.moreOpen()) {
      e.preventDefault();
      this.moreOpen.set(false);
      return;
    }
    if (e.key === 'Escape' && this.overview.visible() && !this.paletteOpen() && !this.settingsOpen() && !this.usageHistoryOpen()) {
      // In the panel the chat has its own uses for it first; the panel goes back on what it leaves.
      if (active?.closest('hmx-overview-panel')) return;
      // A name being edited takes the first Esc.
      if (active?.matches('hmx-overview-sidebar .rename')) return;
      // The workspace menu and other fields of the title bar, and a typed filter, take the first Esc; so does the subagents' list.
      if (typingInField(active) && (!active?.closest('hmx-overview') || (active as HTMLInputElement).value)) return;
      if (this.burnerPopup.shown() || active?.closest('hmx-new-agent-menu, hmx-group-menu, hmx-confirm-dialog')) return;
      e.preventDefault();
      this.overviewRef()?.back(); // it never closes Overview: ⌥⌘0 does
      return;
    }
    if (e.key === 'Escape' && this.gitOpen() && !this.paletteOpen() && !this.overview.visible()) {
      // The bar and changes pane take Esc first (push confirm, commit menu), as do an open
      // right-click menu and a merge/delete confirm; the view closes on what they leave.
      if (active?.closest('hmx-git-changes, hmx-git-bar') || typingInField(active)) return;
      if (document.querySelector('hmx-git-view .bmenu, hmx-git-view hmx-confirm-dialog')) return;
      // An open diff takes the first Esc (back to the graph); the view handles it.
      if (document.querySelector('hmx-git-view.filemode')) return;
      e.preventDefault();
      this.closeGit();
      return;
    }
    if (e.key === 'Escape' && this.filesOpen() && !this.paletteOpen() && !this.settingsOpen() && !this.overview.visible()) {
      // The editor (search panel, selections) and the close confirm keep Esc.
      if (active?.closest('.cm-editor') || document.querySelector('hmx-files-view hmx-confirm-dialog')) return;
      e.preventDefault();
      this.closeFiles();
      return;
    }
    if (e.key === 'Escape' && this.usageHistoryOpen()) {
      e.preventDefault();
      this.closeUsageHistory();
      return;
    }
    if (e.key === 'Escape' && this.settingsOpen()) {
      if (typingInField(active) && !active?.closest('hmx-settings-panel')) return;
      e.preventDefault();
      this.settingsOpen.set(false);
      return;
    }
    if (e.key === 'Escape' && this.boardOpen() && !this.settingsOpen() && !this.paletteOpen()) {
      if (typingInField(active) && !active?.closest('hmx-board')) return;
      // A ticket drawer takes the first Esc.
      if (active?.closest('hmx-ticket-drawer, hmx-review-drawer')) return;
      // So do the board's schedules list and form, wherever focus is.
      if (document.querySelector('hmx-schedules-menu, hmx-schedule-dialog')) return;
      e.preventDefault();
      this.boardOpen.set(false);
      return;
    }
    const s = matchShortcut(e);
    if (!s) return;
    // The schedule form holds typed text: no shortcut may cover it or leave it behind.
    if (document.querySelector('hmx-schedule-dialog')) {
      e.preventDefault();
      return;
    }
    // What these open is about the agent on screen: Overview's, not the workspace underneath.
    if (['git', 'files', 'gitPane', 'board', 'new'].includes(s.kind) && !(s.kind === 'new' && typingInField(active))) this.toShownWorkspace();
    if (s.kind === 'git') {
      e.preventDefault();
      this.toggleGit();
      return;
    }
    if (s.kind === 'sidebar') {
      e.preventDefault();
      if (this.overview.visible()) {
        if (!this.settingsOpen() && !this.usageHistoryOpen() && !this.overview.narrow()) this.overview.toggleRail();
      } else this.toggleSideRail();
      return;
    }
    if (s.kind === 'find') {
      if (this.overview.visible() && !this.paletteOpen() && !this.settingsOpen() && !this.usageHistoryOpen()) {
        e.preventDefault();
        this.overviewRef()?.find(active);
        return;
      }
      // Under another screen there is no pane to search; Files' editor has its own ⌘F.
      if (this.paneCovered() || this.paletteOpen()) return;
      e.preventDefault();
      (this.groupRef() ?? this.paneRef())?.openFind();
      return;
    }
    if (s.kind === 'files') {
      e.preventDefault();
      this.toggleFiles();
      return;
    }
    if (s.kind === 'gitPane') {
      e.preventDefault();
      this.toggleGitPane();
      return;
    }
    if (s.kind === 'jump') {
      e.preventDefault();
      if (!e.repeat) this.jumpToLatest();
      return;
    }
    if (s.kind === 'openInWorkspace') {
      const id = this.overviewInFront() ? this.panelAgent() : null;
      if (!id) return;
      e.preventDefault();
      this.openInWorkspace(id);
      return;
    }
    if (s.kind === 'overview') {
      e.preventDefault();
      if (this.workspace()) this.toggleOverview();
      return;
    }
    if (s.kind === 'board') {
      e.preventDefault();
      if (this.boardAvailable()) this.toggleBoard();
      return;
    }
    if (s.kind === 'settings') {
      e.preventDefault();
      if (this.workspace()) this.toggleSettings();
      return;
    }
    if (s.kind === 'palette') {
      e.preventDefault();
      if (this.workspace()) this.togglePalette();
      return;
    }
    if (typingInField(active)) return;
    e.preventDefault();
    if (s.kind === 'new') {
      const agent = agentOfKind(s.agent);
      if (agent && !this.offered().includes(agent)) this.openSettingsAt('agents');
      else void this.newAgent(s.agent);
    } else if (this.overview.visible() && !this.overviewInFront() && (s.kind === 'teammate' || s.kind === 'restart' || s.kind === 'close')) {
      // Something lies over Overview: not about an agent nobody sees.
    } else if (s.kind === 'close' && this.overviewInFront()) {
      if (!e.repeat) this.overviewRef()?.closeOpen();
    } else if ((s.kind === 'agent' || s.kind === 'workspace') && this.overviewInFront()) {
      if (s.kind === 'agent') this.overviewRef()?.pickTab(s.index);
      else this.overviewRef()?.pickGroup(s.index);
    } else if (!this.overview.visible() && (this.filesOpen() || this.ticketTabOpen() !== null) && (s.kind === 'teammate' || s.kind === 'restart' || s.kind === 'close')) {
      // Files or a ticket tab is in front: ⌘W closes its file or the ticket tab; agent-only shortcuts do nothing.
      if (s.kind === 'close') this.filesOpen() ? this.filesView.closeActive?.() : this.closeTicketTab(this.ticketTabOpen()!);
    } else if (s.kind === 'teammate') {
      const agent = this.shownAgentTab();
      if (agent?.teammates?.length) {
        this.showPane(agent.id, nextTarget(agent, this.focusedPane()[agent.id] ?? null, s.dir), true);
      }
    } else if (s.kind === 'restart') {
      const agent = this.shownAgentTab();
      if (agent) void this.onMenuAction('restart', agent);
    } else if (s.kind === 'close') {
      const agent = this.selectedAgent();
      const sim = this.selectedSim();
      if (agent) void this.closeTab(agent);
      else if (sim) void this.closeSim(sim);
    } else if (s.kind === 'workspace') {
      const ws = this.linked.listed()[s.index];
      if (ws) this.pickListed(ws.id);
    } else {
      const tab = this.drawnTabs()[s.index];
      if (typeof tab === 'string') this.pickAgent(tab);
      else if (tab) this.showTicketTab(tab.ticket, tab.ws);
    }
  };

  /** The agent on screen: Overview's, else the selected tab's. */
  private shownAgentTab(): AgentDto | null {
    const id = this.panelAgent();
    return (this.overview.visible() ? !this.overview.sim() && id && this.store.agentById(id) : this.selectedAgent()) || null;
  }

  private toShownWorkspace(): void {
    const id = this.overviewInFront() ? this.panelAgent() : null;
    if (id) this.selectBeneath(id);
  }

  /** The workspace under Overview goes to this agent's tab too. */
  private selectBeneath(id: string): void {
    const ws = this.store.workspaceOf(id);
    if (!ws) return;
    this.switchWorkspace(ws.id);
    if (this.selectedId() !== id) this.select(this.landOn(id));
  }

  /** An agent or terminal, for an owner who is in Overview: it stays, and shows it. */
  private showInOverview(id: string): void {
    // A teammate whose tab was closed.
    if (this.store.agentById(id)?.parentId) this.openSubTabIds.update((s) => new Set(s).add(id));
    this.selectBeneath(id);
    this.overview.wanted.set(id);
  }

  /** Overview is on screen with nothing over it. */
  private overviewInFront(): boolean {
    return this.overview.visible() && !this.settingsOpen() && !this.usageHistoryOpen() && !this.paletteOpen();
  }

  /**
   * Ticket toast, banner or notification: switch to the ticket's project and
   * show its tab. Before the state has loaded it waits for it (like
   * `pendingFocus`); a ticket that is gone shows the tab's "no longer on the board".
   */
  openTicket(workspaceId: string, ticketId: number): void {
    if (!this.workspaces().some((w) => w.id === workspaceId)) {
      this.pendingTicket = { workspaceId, ticketId };
      return;
    }
    this.overview.close();
    this.settingsOpen.set(false);
    this.switchWorkspace(workspaceId);
    this.openTicketTab(ticketId);
  }

  private onTicketMoved({ from, to }: TicketMoved): void {
    this.ticketEditor.moved.set(null);
    this.ticketEditor.discard(from.ws, from.id);
    if (to.id !== NEW_TICKET) return this.openTicket(to.ws, to.id);
    this.switchWorkspace(to.ws);
    this.setView(false);
    this.unfoldTwin(to.ws);
    this.ticketTabs.openNew(to.ws);
  }

  /** Banner click or tray: show the agent, switching workspace if needed. */
  focusAgent(target: string, inWorkspace = false): void {
    const agentId = this.landOn(target);
    const ws = this.store.workspaceOf(agentId);
    if (!ws) {
      this.pendingFocus = agentId;
      return;
    }
    // A planning chat has no tab of its own: show its ticket's tab (the chat sits beside the draft).
    const planOf = ws.agents.find((a) => a.id === agentId)?.planOf;
    const ticket = planOf ? Number(planOf.replace(/^T-/, '')) : NaN;
    if (Number.isInteger(ticket)) {
      this.openTicket(ws.id, ticket);
      return;
    }
    if (!inWorkspace && this.overview.visible() && this.store.agentById(agentId)) {
      this.settingsOpen.set(false);
      this.usageHistoryOpen.set(false);
      this.showInOverview(agentId);
      return;
    }
    const selected = this.selectedAgentKey() === agentId;
    this.overview.close();
    this.settingsOpen.set(false);
    this.gitView.hide();
    this.filesView.hide();
    this.switchWorkspace(ws.id);
    this.unfoldTwin(ws.id);
    this.hideTicketTab();
    this.boardOpen.set(false);
    this.select(agentId);
    // Already selected: nothing changes, so the effect won't read it.
    if (selected) this.readOnScreen();
  }

  /** ⌘O in Overview, its arrow, or a double-click on a tab there. */
  protected openInWorkspace(id: string): void {
    this.focusAgent(id, true);
  }

  /** Open a ticket in its own tab (or show the tab it already has). */
  openTicketTab(id: number, opts?: { plan?: boolean }): void {
    const ws = this.workspace()?.id;
    if (!ws) return;
    this.boardSvc.select(ws, null);
    this.setView(false);
    this.unfoldTwin(ws);
    this.ticketTabs.open(ws, id, opts);
  }

  protected showTicketTab(id: number, ws = this.workspace()?.id): void {
    if (!ws) return;
    if (ws !== this.workspace()?.id) this.switchWorkspace(ws);
    this.setView(false);
    this.unfoldTwin(ws);
    this.ticketTabs.activate(ws, id);
  }

  /** Save what's typed, then close; a tab that can't be saved stays, and is shown. */
  protected closeTicketTab(id: number, ws = this.workspace()?.id): void {
    if (!ws) return;
    const closing = id === NEW_TICKET ? this.ticketEditor.closeBlank(ws, ...this.takeMessage(ws)) : this.ticketEditor.close(ws, id);
    void closing.then((closed) => {
      if (closed) return;
      if (this.overview.visible()) this.pickWorkspace(ws);
      if (this.workspace()?.id === ws || this.linked.homeOf(ws) === this.home()?.id) this.showTicketTab(this.ticketEditor.session(ws, id).id() ?? NEW_TICKET, ws);
    });
  }

  /** A ticket tab's name: `T-42 Snooze a toast`, or `New ticket`. */
  protected ticketTabName(id: number, ws = this.workspace()?.id): string {
    if (id === NEW_TICKET) return 'New ticket';
    const key = `${ws}:${id}`;
    // Only the board on screen is loaded: a pair's other side keeps the name it had.
    const board = ws ? this.boardOf(ws) : null;
    const t = board?.tickets.find((x) => x.id === id) ?? null;
    if (board) this.ticketNames.set(key, `${labelFor(id, t)} ${t?.title ?? ''}`);
    return this.ticketNames.get(key) ?? `${labelFor(id, null)} `;
  }
  private readonly ticketNames = new Map<string, string>();

  private ticketRowsOf(ws: string | undefined): { id: number; key: string }[] {
    return ws ? this.ticketTabs.tabs(ws).map((id) => ({ id, key: this.ticketTabs.keyOf(ws, id) })) : [];
  }

  /** What a ticket tab is tracked by: it stays the same when a blank one gets its ticket. */
  protected ticketTabKey(id: number): string {
    return this.ticketTabs.keyOf(this.workspace()?.id ?? '', id);
  }

  protected gitPaneTitle(): string {
    const n = this.gitChanged();
    return n ? `Git side pane (⇧⌘G) · ${n} changed file${n === 1 ? '' : 's'}` : 'Git side pane (⇧⌘G)';
  }

  protected gitPaneLabel(): string {
    const n = this.gitChanged();
    return n ? `Git side pane, ${n} changed file${n === 1 ? '' : 's'}` : 'Git side pane';
  }

  /** Board icon title and label, with the active ticket count when there is one. */
  protected boardTitle(): string {
    const n = this.boardCount();
    return n ? `Board (⌘B) · ${n} active ticket${n === 1 ? '' : 's'}` : 'Board (⌘B)';
  }

  protected boardLabel(): string {
    const n = this.boardCount();
    return n ? `Board, ${n} active ticket${n === 1 ? '' : 's'}` : 'Board';
  }

  /** A workspace's board, when one of the two held is it: the open one, or the linked remote's. */
  private boardOf(ws: string): BoardDto | null {
    if (this.boardSvc.loadedFor() === ws) return this.boardSvc.board();
    return this.farBoard.twin()?.ws === ws ? this.farBoard.board() : null;
  }

  /** The tab's ticket, once this workspace's board is loaded. */
  protected ticketOf(id: number): TicketDto | null {
    const ws = this.workspace()?.id;
    return (ws && this.boardOf(ws)?.tickets.find((t) => t.id === id)) || null;
  }

  /** The tab's title: the ticket's, once this workspace's board is loaded. */
  protected ticketTitle(id: number): string {
    return this.ticketOf(id)?.title ?? '';
  }

  private hideTicketTab(): void {
    const ws = this.workspace()?.id;
    if (ws) this.ticketTabs.activate(ws, null);
  }

  /** Workspaces whose left-over new ticket has its tab back. */
  private readonly draftsRestored = new Set<string>();

  /** The banner text of a failed fetch, so that the next good one can take it down. */
  private loadError: string | null = null;

  /** Fetch the state; keep the selection if it still exists, else the backend's. */
  private async refetch(): Promise<void> {
    const seq = this.store.beginFetch();
    const asked = Date.now();
    let state: StateDto;
    try {
      state = await this.api.getState();
    } catch (e) {
      // The title bar or the start screen already says so, and there is no answer yet.
      if (this.server?.away) {
        this.missedLoad = true;
        return;
      }
      this.loadError = `Could not load workspaces: ${errText(e)}`;
      this.error.set(this.loadError);
      this.loaded.set(true);
      return;
    }
    if (!this.store.isNewestFetch(seq) || this.destroyed) return;
    if (this.error() === this.loadError) this.error.set(null);
    this.heats.seed(state.heats, asked);
    this.applyState(state, seq);
    this.loaded.set(true);
    this.refreshAllSubs();
  }

  private applyState(state: StateDto, appliedSeq: number): void {
    this.showUnsaved(state.unsaved === true);
    const fetched = state.workspaces.map((w) => {
      const saving = this.pendingGroups.get(w.id);
      return { ...w, agents: w.agents ?? [], ...(saving ? { groups: saving.groups } : {}) };
    });
    // Status events that arrived while this getState was in flight are newer than it.
    // An unreachable remote drops out: a linked workspace's twin stays.
    const list = this.linked.apply(this.pendingOrders.reduce(applyOrder, this.store.withLiveStatus(fetched, appliedSeq)));
    // Saved notifications (from before a restart) can't open tabs that are gone.
    this.notifications.keepAgents(new Set(list.flatMap((w) => w.agents.map((a) => a.id))));
    this.store.syncLastAgents(list);
    this.workspaces.set(list);
    for (const w of list) {
      if (this.draftsRestored.has(w.id)) continue;
      this.draftsRestored.add(w.id);
      this.ticketEditor.restore(w.id);
    }
    const cur = this.selectedWorkspaceId();
    const keep = list.find((w) => w.id === cur);
    const ws = keep ?? list.find((w) => w.id === state.selectedWorkspaceId) ?? list[0] ?? null;
    if (!keep) {
      this.editingWsId.set(null);
      this.selectedWorkspaceId.set(ws?.id ?? null);
    }
    const sel = this.selectedId();
    if (!ws) this.selectedId.set(null);
    else if (!keep || ![...ws.agents, ...this.sims.tabs(ws)].some((a) => a.id === sel)) this.selectedId.set(this.shownAgent(ws.id));
    const pending = this.pendingFocus;
    this.pendingFocus = null;
    if (pending && this.store.workspaceOf(pending)) this.focusAgent(pending);
    const ticket = this.pendingTicket;
    this.pendingTicket = null;
    if (ticket && list.some((w) => w.id === ticket.workspaceId)) this.openTicket(ticket.workspaceId, ticket.ticketId);
  }

  private async run(what: string, f: () => Promise<unknown>): Promise<void> {
    try {
      await f();
      this.error.set(null);
    } catch (e) {
      this.error.set(`Could not ${what} agent: ${errText(e)}`);
    }
  }

  /** Remove a workspace; if it (or a twin dropped with it) was on screen, show the next (else previous, else first-run). */
  private dropWorkspace(id: string): void {
    const list = this.workspaces();
    const i = list.findIndex((w) => w.id === id);
    if (i < 0) return;
    const on = this.workspace();
    this.store.forgetLastAgent(id);
    delete this.boardWas[id];
    if (this.editingWsId() === id) this.editingWsId.set(null);
    if (list[i].agents.some((a) => a.id === this.editingId())) this.editingId.set(null);
    for (const a of list[i].agents) this.notifications.forgetAgent(a.id);
    // A twin kept from memory goes with its link: it was never this Mac's to list by itself.
    const gone = this.linked.twins().get(id);
    const left = list.filter((w) => w.id !== id && !(gone && w.id === gone.id && this.linked.offline(gone.id)));
    this.workspaces.set(left);
    // What is on screen may be the offline twin that went with it, not the removed id itself.
    if (!on || left.includes(on)) return;
    // The backend selected the same neighbour when it removed the workspace.
    const next = list.slice(i + 1).find((w) => left.includes(w)) ?? left.at(-1) ?? null;
    this.selectedWorkspaceId.set(next?.id ?? null);
    this.selectedId.set(this.shownAgent(next?.id ?? null));
  }

  /** Remove an agent's or a simulator's tab; if it was selected, select the next tab (else previous, else none) in its workspace. */
  private dropAgent(agentId: string): void {
    this.bg.forget(agentId);
    this.notifications.forgetAgent(agentId);
    const ws = this.store.workspaceOf(agentId);
    if (!ws) return;
    // Only tabs are candidates: landing on a planner, subagent or reviewer
    // would show a chat with no tab in the strip.
    const tops: TabDto[] = [...topLevel(ws.agents), ...this.sims.tabs(ws)];
    // The sidebar shows its tabs by group: the next tab is the next one on screen.
    const tabs = stripItems(tops, ws.groups ?? []).flatMap((it) => it.members.map((m) => m.a));
    const i = tabs.findIndex((a) => a.id === agentId);
    const gone = ws.agents.find((a) => a.id === agentId);
    const lead = gone?.parentId ?? gone?.reviewOf;
    const next = i >= 0 ? (tabs[i + 1] ?? tabs[i - 1] ?? null) : (tabs.find((a) => a.id === lead) ?? tabs[0] ?? null);
    this.store.forgetLastAgent(ws.id, agentId);
    if (this.editingId() === agentId) this.editingId.set(null);
    // A grouped leaf hands focus to its neighbour in the group, chosen from
    // the tree before the group is pruned below.
    const tree = groupOf(ws.groups ?? [], agentId)?.tree;
    const mate = tree ? neighbour(tree, agentId) : null;
    const focusNext = mate && [...ws.agents, ...this.sims.tabs(ws)].some((a) => a.id === mate) ? mate : (next?.id ?? null);
    // Overview too stays on what is left of the split.
    if (mate && this.overview.panel() === agentId && ws.agents.some((a) => a.id === mate)) {
      this.overview.show(mate);
      setTimeout(() => document.activeElement === document.body && this.focusMain());
    }
    this.workspaces.update((l) =>
      l.map((w) =>
        w.id === ws.id
          ? { ...w, agents: w.agents.filter((a) => a.id !== agentId && a.parentId !== agentId), sims: w.sims?.filter((s) => s.id !== agentId), groups: removeFromGroups(w.groups ?? [], agentId) }
          : w,
      ),
    );
    if (this.selectedId() === agentId) this.select(ws.id === this.removingWs ? null : focusNext);
  }
}

/** A mirrored System pair as settings fields. */
function pairSettings(p: ThemePair): Pick<SettingsDto, 'themeDark' | 'themeLight'> {
  return { themeDark: p.dark, themeLight: p.light };
}
