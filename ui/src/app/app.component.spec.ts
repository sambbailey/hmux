import { loadMessageEditor } from './message-box.component';
import { boxField } from './message-box.testing';
import type { Job } from './mate/job';
import { OverviewViewService } from './overview/overview-view.service';
import { SimStore } from './sim/sim-store';
import { ClaudeHere } from './claude-here.service';
import { BurnerPopup } from './burner-popup';
import { SubagentNames } from './subagent-names.service';
import { PhoneAlertsService } from './phone-alerts.service';
import { LinkService } from './link/link.service';
import { SharedSettingsService } from './link/shared-settings.service';
import { TicketMoveService } from './link/ticket-move.service';
import { RemotesService } from './remotes.service';
import { PickerShortcuts } from './picker-shortcuts.service';
import { ComponentFixture, TestBed } from '@angular/core/testing';
import { Component, input, output, signal } from '@angular/core';
import { AppComponent, tildePath } from './app.component';
import { AgentDto, AgentKind, HmuxApi, SettingsDto, StateDto } from './api.service';
import { DEFAULT_SETTINGS } from './settings';
import { TerminalPaneComponent } from './terminal-pane.component';
import { ChatPaneComponent } from './chat-pane.component';
import { AgentCellComponent } from './agent-cell.component';
import { AgentMenuAction, AgentMenuService } from './agent-menu.service';
import { WorkspaceMenuHandlers, WorkspaceMenuService } from './workspace-menu.service';
import { vi } from 'vitest';
import { BehaviorSubject } from 'rxjs';
import { Phase, SERVER_STATUS } from './server-state';
import { VoiceService } from './voice.service';
import { TabDrag } from './tab-drag';
import { MODELS, ModelChoice, modelByValue } from './model';
import { BoardComponent } from './board/board.component';
import { BoardService } from './board/board.service';
import { BacklogPageComponent } from './board/backlog-page.component';
import { TicketPageComponent } from './board/ticket-page.component';
import { TicketTabsService } from './board/ticket-tabs.service';
import { TicketEditorService } from './board/ticket-editor.service';
import { ChatDrafts } from './chat-pane.component';
import { NOTIFICATIONS_KEY, NotificationCenter } from './notifications.service';
import { WorkspaceStore } from './workspace-store';
import { GitViewService } from './git/git-view.service';
import { claimPaneFocus, clearPaneFocus } from './pane-focus';
import { OpenQuestionsService } from './overview/open-questions.service';
import { OpenTicketsService } from './overview/open-tickets.service';
import { ServerCalls } from './overview/server-calls.service';
import { EditorView } from '@codemirror/view';
import { FilesViewComponent } from './files/files-view.component';

// The notification center persists to localStorage; start each test empty.
// The app template lazy-loads some views with @defer, which leaves AppComponent
// with async metadata; resolve it once so every sync setup() below can create it.
beforeAll(async () => {
  TestBed.configureTestingModule({ imports: [AppComponent] });
  await TestBed.compileComponents();
  TestBed.resetTestingModule();
});
beforeEach(() => localStorage.removeItem(NOTIFICATIONS_KEY));

@Component({ selector: 'hmx-terminal-pane', template: '' })
class StubPane {
  readonly endNote = input(true);
  agentId = input.required<string>();
  active = input(true);
  fontSize = input(13);
  theme = input('dark');
  voice = input(false);
  focus = vi.fn();
  findState = signal({ index: -1, total: 0 });
  find = vi.fn();
  findStep = vi.fn();
  findClear = vi.fn();
}

@Component({ selector: 'hmx-board', template: '' })
class StubBoard {
  claude = input(true);
  addClaude = output<void>();
  workspaceId = input.required<string>();
  workspaceName = input<string>('');
  agentSince = input<Record<string, number>>({});
  agentLimits = input<Record<string, number>>({});
  notify = output<string>();
  openTab = output<string>();
  openTicketTab = output<{ workspaceId: string; id: number }>();
}

@Component({ selector: 'hmx-ticket-page', template: '', providers: [{ provide: TicketPageComponent, useExisting: StubTicketPage }] })
class StubTicketPage {
  workspaceId = input.required<string>();
  ticketId = input.required<number>();
  openTab = output<string>();
  openTicketTab = output<number>();
  closed = output<void>();
  chatAgentId = signal<string | null>(null);
}

let menu: {
  show: ReturnType<typeof vi.fn>;
  showMarked: ReturnType<typeof vi.fn>;
  confirmRemoveMany: ReturnType<typeof vi.fn>;
  pickMarked?: (a: AgentMenuAction) => void;
  confirmRemove: ReturnType<typeof vi.fn>;
  pick?: (a: AgentMenuAction) => void;
  showSim: ReturnType<typeof vi.fn>;
  pickSim?: (a: 'close' | 'shutdown') => void;
  pickModel?: (c: ModelChoice) => void;
  pickJob?: (j: Job) => void;
  pickLook?: () => void;
};

let wsMenu: {
  open: ReturnType<typeof vi.fn>;
  confirmRemove: ReturnType<typeof vi.fn>;
  confirmGitInit: ReturnType<typeof vi.fn>;
  handlers?: WorkspaceMenuHandlers;
};

function setup(
  state: StateDto,
  over: Record<string, unknown> = {},
  confirm = true,
) {
  const handlers: Record<string, (e: any) => void> = {};
  menu = {
    show: vi.fn(async (_agent: unknown, onAction: (a: AgentMenuAction) => void, onModel?: (c: ModelChoice) => void, _close?: unknown, onJob?: (j: Job) => void, onLook?: () => void) => {
      menu.pickLook = onLook;
      menu.pickJob = onJob;
      menu.pick = onAction;
      menu.pickModel = onModel;
    }),
    showMarked: vi.fn(async (_n: number, _o: boolean, onAction: (a: AgentMenuAction) => void) => {
      menu.pickMarked = onAction;
    }),
    confirmRemoveMany: vi.fn(async () => confirm),
    confirmRemove: vi.fn(async () => confirm),
    showSim: vi.fn(async (_canShutDown: boolean, onAction: (a: 'close' | 'shutdown') => void) => {
      menu.pickSim = onAction;
    }),
  };
  wsMenu = {
    open: vi.fn(async (_ws: unknown, h: WorkspaceMenuHandlers) => {
      wsMenu.handlers = h;
    }),
    confirmRemove: vi.fn(async () => confirm),
    confirmGitInit: vi.fn(async () => confirm),
  };
  const api = {
    boardState: vi.fn(async () => ({ isGit: true, columns: [], tickets: [], running: 0, maxConcurrent: 1 })),
    onBoardChanged: vi.fn(async () => () => {}),
    selectWorkspace: vi.fn(async () => {}),
    renameWorkspace: vi.fn(async (id: string, name: string) => ({ id, name: name.trim(), path: '/x', agents: [] })),
    reorderWorkspaces: vi.fn(async () => {}),
    setFavorite: vi.fn(async () => {}),
    removeWorkspace: vi.fn(async () => {}),
    revealWorkspace: vi.fn(async () => {}),
    pickFolder: vi.fn(async (): Promise<string | null> => null),
    setFocusedAgent: vi.fn(async (_id: string | null) => {}),
    setGroups: vi.fn(async () => {}),
    setOverlayOpen: vi.fn(async (_open: boolean) => {}),
    removeAgent: vi.fn(async () => {}),
    renameAgent: vi.fn(async (id: string, name: string) => ({ id, name: name.trim(), status: 'running' })),
    restartAgent: vi.fn(async () => {}),
    listCommands: vi.fn(async () => ({ commands: [], errors: [] })),
    stopAgent: vi.fn(async () => {}),
    newAgentLook: vi.fn(async (id: string) => ({ id, name: 'tests', status: 'running', kind: 'acp', parentId: 'c1', teammate: true, look: 'fox' })),
    setAgentJob: vi.fn(async (id: string, job: string | null) => ({ id, name: 'tests', status: 'running', kind: 'acp', parentId: 'c1', teammate: true, ...(job ? { job } : {}) })),
    closeTeammate: vi.fn(async () => {}),
    getState: async () => state,
    appVersion: async () => '0.1.0 · abc1234',
    appFlavor: async () => 'prod',
    setSystemDark: vi.fn(async () => {}),
    createWorkspace: async () => ({}),
    trustWorkspace: vi.fn(async () => ({})),
    createAgent: async () => ({}),
    getSettings: vi.fn(async () => ({ claudeArgs: '', banners: true, sound: true, fontSize: 13, hmuxStatusline: false, usageMeter: true, usageBackground: true, usagePollMins: 1, theme: 'dark' })),
    updateSettings: vi.fn(async (x: unknown) => x),
    hooksStatus: vi.fn(async () => ({ installed: true, settingsPath: '/u/.claude/settings.json' })),
    reinstallHooks: vi.fn(async () => ({ installed: true, settingsPath: '/u/.claude/settings.json' })),
    getUsage: vi.fn(async (): Promise<unknown> => null),
    writePane: vi.fn(async () => {}),
    setModelChoice: vi.fn(async () => {}),
    authStatus: vi.fn(async () => ({ loggedIn: true, email: 'a@b.c', orgName: null, plan: null })),
    updateAvailable: vi.fn(async (): Promise<unknown> => null),
    installUpdate: vi.fn(async () => {}),
    updatedTo: vi.fn(async (): Promise<string | null> => null),
    acpSubagents: vi.fn(async (_id: string): Promise<unknown[]> => []),
    listSimulators: vi.fn(async () => ({ available: false, reason: null, devices: [] as unknown[] })),
    openSim: vi.fn(() => ({ input: () => {}, size: () => {}, close: () => {} })),
    closeSimulator: vi.fn(async () => {}),
    shutdownSimulator: vi.fn(async () => {}),
    ...over,
    onUpdateAvailable: async (cb: any) => ((handlers['update'] = cb), () => {}),
    onUsageChanged: async (cb: any) => ((handlers['usage'] = cb), () => {}),
    onAgentLimits: async (cb: any) => ((handlers['limits'] = cb), () => {}),
    getAgentLimits: async () => [],
    refreshAgentLimits: async () => {},
    onUsageStatus: async () => () => {},
    getUsageStatus: async () => ({ nextCheckMs: null, backingOff: false }),
    setUsageCardOpen: async () => {},
    refreshUsage: async () => {},
    onSettingsChanged: async (cb: any) => ((handlers['settings'] = cb), () => {}),
    onAgentStatus: async (cb: any) => ((handlers['status'] = cb), () => {}),
    onFocusAgent: async (cb: any) => ((handlers['focus'] = cb), () => {}),
    onPaneRestarted: async (cb: any) => ((handlers['paneRestarted'] = cb), () => {}),
    onOpenTicket: async (cb: any) => ((handlers['openTicket'] = cb), () => {}),
    onAgentToast: async (cb: any) => ((handlers['toast'] = cb), () => {}),
    onStoreSaved: async (cb: any) => ((handlers['storeSaved'] = cb), () => {}),
    onPaneExited: async () => () => {},
    onFileDrop: async (cb: any) => ((handlers['drop'] = cb), () => {}),
    onAgentRemoved: async (cb: any) => ((handlers['removed'] = cb), () => {}),
    onAgentUpdated: async (cb: any) => ((handlers['updated'] = cb), () => {}),
    onAgentModel: async (cb: any) => ((handlers['model'] = cb), () => {}),
    onTeammatesChanged: async (cb: any) => ((handlers['teammates'] = cb), () => {}),
    agentActivity: vi.fn(async () => []),
    onSimulatorsChanged: async (cb: any) => ((handlers['sims'] = cb), () => {}),
    onSimulatorTouch: async () => () => {},
    onTerminalsChanged: async (cb: any) => ((handlers['terms'] = cb), () => {}),
    terminalUses: vi.fn(async () => []),
    onAgentHeat: async (cb: any) => ((handlers['heat'] = cb), () => {}),
    onSubagentsChanged: async (cb: any) => ((handlers['subagents'] = cb), () => {}),
    onAcpSubagents: async (cb: any) => ((handlers['acpSubs'] = cb), () => {}),
    subagentTranscript: vi.fn(async () => ({ rows: [{ kind: 'user', text: 'Do it' }], offset: 5 })),
    prefillLead: vi.fn(async () => {}),
    focusTeammate: vi.fn(async () => {}),
    onWorkspacesChanged: async (cb: any) => ((handlers['wsChanged'] = cb), () => {}),
    onWorkspaceRemoved: async (cb: any) => ((handlers['wsRemoved'] = cb), () => {}),
    onResync: async (cb: any) => {
      // The usage meter listens too.
      const earlier = handlers['resync'];
      handlers['resync'] = (e: unknown) => (earlier?.(e), cb(e));
      return () => {};
    },
    onRemoteBanner: async (cb: any) => ((handlers['remoteBanner'] = cb), () => {}),
    showBanner: vi.fn(async () => {}),
  };
  const linkStarted = vi.fn(() => ({ state: () => signal(null), online: () => signal(false), lastSeen: () => signal(null) }));
  const remotesStub = { init: async () => {}, remotes: signal<unknown[]>([]), status: signal<Record<string, unknown>>({}) };
  TestBed.configureTestingModule({
    providers: [
      { provide: HmuxApi, useValue: api },
      { provide: OpenQuestionsService, useValue: { open: signal([]), loaded: signal(new Set(['local'])), watch: () => () => {} } },
      { provide: OpenTicketsService, useValue: { tickets: signal([]), up: signal(['local']), loaded: signal(new Set(['local'])), watch: () => () => {}, refresh: () => {} } },
      { provide: ServerCalls, useValue: { lastActions: signal(new Map()), watchActions: () => () => {} } },
      { provide: RemotesService, useValue: remotesStub },
      { provide: LinkService, useFactory: linkStarted },
      // They work between the two machines on their own: their specs cover that.
      { provide: SharedSettingsService, useValue: {} },
      { provide: TicketMoveService, useValue: {} },
      { provide: PhoneAlertsService, useValue: { on: signal(true), phones: signal([]), start: () => {} } },
      { provide: AgentMenuService, useValue: menu },
      { provide: WorkspaceMenuService, useValue: wsMenu },
    ],
  });
  TestBed.overrideComponent(AppComponent, {
    remove: { imports: [BoardComponent, TicketPageComponent] },
    add: { imports: [StubBoard, StubTicketPage] },
  });
  TestBed.overrideComponent(AgentCellComponent, {
    remove: { imports: [TerminalPaneComponent] },
    add: { imports: [StubPane] },
  });
  return Object.assign(handlers, { api, remotes: remotesStub, linkStarted });
}

beforeAll(() => loadMessageEditor());

const twoAgents: StateDto = {
  workspaces: [
    { groups: [],
      id: 'w1',
      name: 'Scran',
      path: '/x',
      agents: [
        { id: 'a1', name: 'agent 1', status: 'running' },
        { id: 'a2', name: 'agent 2', status: 'needs_you' },
      ],
    },
  ],
};

/** `twoAgents` plus a second project `w2` holding agent `b1`; starts on `w1`. */
const twoProjects: StateDto = {
  workspaces: [
    ...twoAgents.workspaces,
    { groups: [], id: 'w2', name: 'Other', path: '/y', agents: [{ id: 'b1', name: 'agent b', status: 'running' }] },
  ],
  selectedWorkspaceId: 'w1',
};

/** The sidebar's tabs, in order. */
function rows(f: { nativeElement: HTMLElement }): HTMLElement[] {
  return Array.from(f.nativeElement.querySelectorAll('.agent-side .tab'));
}

function renameInput(f: { nativeElement: HTMLElement }): HTMLInputElement {
  const el = f.nativeElement.querySelector('input.rename') as HTMLInputElement | null;
  expect(el).toBeTruthy();
  return el!;
}

async function settle(f: { detectChanges(): void; whenStable(): Promise<unknown> }) {
  await new Promise((r) => setTimeout(r));
  f.detectChanges();
  await f.whenStable();
}

/** Right-click tab `i` and pick `action` from the (mocked) native menu. */
async function openMenu(f: any, i: number, action: AgentMenuAction) {
  rows(f)[i].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
  await settle(f);
  menu.pick!(action);
  await settle(f);
}

/** Open the title-bar project menu and click project row `i`. */
async function pickProject(f: any, i: number) {
  const el = f.nativeElement as HTMLElement;
  el.querySelector<HTMLButtonElement>('hmx-project-menu .trigger')!.click();
  await settle(f);
  el.querySelectorAll<HTMLElement>('hmx-project-menu .panel .row:not(.add)')[i].click();
  await settle(f);
}

/** The project rows in the open project menu. */
function projectRows(f: any): HTMLElement[] {
  return Array.from((f.nativeElement as HTMLElement).querySelectorAll('hmx-project-menu .panel .row:not(.add)'));
}

async function render() {
  const f = TestBed.createComponent(AppComponent);
  await f.whenStable();
  f.detectChanges();
  await f.whenStable();
  return f;
}

describe('tildePath', () => {
  it('shortens the home directory only', () => {
    expect(tildePath('/Users/sam/Development/remux')).toBe('~/Development/remux');
    expect(tildePath('/Users/sam')).toBe('~');
    expect(tildePath('/home/sam/x')).toBe('~/x');
    expect(tildePath('/Users/sammy-x/y')).toBe('~/y');
    expect(tildePath('/opt/Users/sam')).toBe('/opt/Users/sam');
    expect(tildePath('/x')).toBe('/x');
  });
});

describe('AppComponent', () => {
  // Ticket tabs are saved per workspace; one test's tab must not show up in the next.
  afterEach(() => {
    for (const k of Object.keys(localStorage)) if (k.startsWith('hmux.ticketTabs.')) localStorage.removeItem(k);
  });
  it('tab_title_mentions_creator', async () => {
    setup({
      workspaces: [
        { groups: [],
          id: 'w1',
          name: 'Scran',
          path: '/x',
          agents: [
            { id: 'a1', name: 'agent 1', status: 'running' },
            { id: 'a2', name: 'dev', status: 'idle', kind: 'shell', createdBy: 'agent 1' },
          ],
        },
      ],
    });
    const f = await render();
    // One tooltip for the whole tab: name, kind, shortcut and the creator.
    const tip = (i: number) => rows(f)[i].getAttribute('title');
    expect(tip(1)).toBe('dev — Terminal · ⌘2 · created by agent 1');
    expect(tip(0)).not.toContain('created by');
    expect(rows(f)[1].querySelector('.tab-btn')!.getAttribute('title')).toBeNull();
    f.destroy();
  });

  it('agent_model_event_patches_effort', async () => {
    const h = setup(twoAgents);
    const f = await render();
    const effort = () => (f.componentInstance as any).workspaces()[0].agents[0].effort;
    expect(effort()).toBeUndefined();
    h['model']({ agentId: 'a1', model: 'Opus 5.5', modelId: 'claude-opus-5-5', effort: 'high' });
    await settle(f);
    expect(effort()).toBe('high');
    // An older backend's event leaves the level alone.
    h['model']({ agentId: 'a1', model: 'Opus 5.5', modelId: 'claude-opus-5-5' });
    await settle(f);
    expect(effort()).toBe('high');
    f.destroy();
  });

  it('footer_shows_effort_pill_only_when_a_level_is_reported', async () => {
    const h = setup(twoAgents);
    const f = await render();
    const pill = () => (f.nativeElement as HTMLElement).querySelector<HTMLElement>('.pf-right hmx-effort-picker .effort-btn');
    const model = () => (f.nativeElement as HTMLElement).querySelector<HTMLElement>('.pf-right hmx-model-picker');
    expect(model()).not.toBeNull();
    expect(pill()).toBeNull();
    h['model']({ agentId: 'a1', model: 'Opus 5.5', modelId: 'claude-opus-5-5', effort: 'high' });
    await settle(f);
    expect(pill()!.textContent).toContain('High');
    // Right of the model pill.
    expect(model()!.nextElementSibling?.tagName.toLowerCase()).toBe('hmx-effort-picker');
    f.destroy();
  });

  it('footer_effort_pill_goes_when_the_model_has_no_effort', async () => {
    const h = setup(twoAgents);
    const f = await render();
    const pill = () => (f.nativeElement as HTMLElement).querySelector('.pf-right hmx-effort-picker');
    h['model']({ agentId: 'a1', model: 'Opus 5.5', modelId: 'claude-opus-5-5', effort: 'high' });
    await settle(f);
    expect(pill()).not.toBeNull();
    h['model']({ agentId: 'a1', model: 'Haiku 4.5', modelId: 'claude-haiku-4-5', effort: null });
    await settle(f);
    expect(pill()).toBeNull();
    f.destroy();
  });

  it('agent_model_event_patches_context', async () => {
    const h = setup(twoAgents);
    const f = await render();
    const ctx = () => (f.componentInstance as any).workspaces()[0].agents[0].contextPct;
    expect(ctx()).toBeUndefined();
    h['model']({ agentId: 'a1', model: 'Opus 5.5', modelId: 'claude-opus-5-5', contextPct: 42 });
    await settle(f);
    expect(ctx()).toBe(42);
    // An older backend's event leaves it alone.
    h['model']({ agentId: 'a1', model: 'Opus 5.5', modelId: 'claude-opus-5-5' });
    await settle(f);
    expect(ctx()).toBe(42);
    f.destroy();
  });

  it('footer_shows_ctx_left_of_the_model_pill_only_when_reported', async () => {
    const h = setup(twoAgents);
    const f = await render();
    const q = (sel: string) => (f.nativeElement as HTMLElement).querySelector<HTMLElement>(sel);
    expect(q('.pf-right hmx-ctx-meter')).toBeNull();
    h['model']({ agentId: 'a1', model: 'Opus 5.5', modelId: 'claude-opus-5-5', contextPct: 6 });
    await settle(f);
    expect(q('.pf-right hmx-ctx-meter .ctx')!.textContent).toContain('6%');
    expect(q('.pf-right hmx-ctx-meter .ctx')!.textContent).toContain('Context');
    const kids = Array.from(q('.pf-right')!.children).map((c) => c.tagName.toLowerCase());
    expect(kids.indexOf('hmx-ctx-meter')).toBeLessThan(kids.indexOf('hmx-model-picker'));
    f.destroy();
  });

  it('ctx_disappears_when_the_event_carries_null', async () => {
    const h = setup(twoAgents);
    const f = await render();
    const meter = () => (f.nativeElement as HTMLElement).querySelector('.pf-right hmx-ctx-meter');
    h['model']({ agentId: 'a1', model: 'Opus 5.5', modelId: 'claude-opus-5-5', contextPct: 55 });
    await settle(f);
    expect(meter()).not.toBeNull();
    h['model']({ agentId: 'a1', model: 'Opus 5.5', modelId: 'claude-opus-5-5', contextPct: null });
    await settle(f);
    expect(meter()).toBeNull();
    f.destroy();
  });

  describe('first load', () => {
    const create = (f: any) => (f.nativeElement as HTMLElement).querySelector('.create');

    it('first_run_card_is_not_shown_while_the_state_is_still_loading', async () => {
      let resolve!: (s: StateDto) => void;
      const pending = new Promise<StateDto>((r) => (resolve = r));
      setup(twoAgents, { getState: () => pending });
      const f = TestBed.createComponent(AppComponent);
      f.detectChanges();
      await new Promise((r) => setTimeout(r));
      f.detectChanges();
      expect(create(f), 'no card flash before the state arrives').toBeNull();
      resolve(twoAgents);
      await settle(f);
      expect(create(f)).toBeNull();
      expect((f.nativeElement as HTMLElement).querySelectorAll('.agent-side .tab').length).toBe(2);
      f.destroy();
    });

    it('first_run_card_appears_once_loaded_with_no_projects', async () => {
      let resolve!: (s: StateDto) => void;
      const pending = new Promise<StateDto>((r) => (resolve = r));
      setup({ workspaces: [] }, { getState: () => pending });
      const f = TestBed.createComponent(AppComponent);
      f.detectChanges();
      await new Promise((r) => setTimeout(r));
      f.detectChanges();
      expect(create(f)).toBeNull();
      resolve({ workspaces: [] });
      await settle(f);
      expect(create(f)?.textContent).toContain('Choose folder');
      f.destroy();
    });

    function serverStatus() {
      const phase = new BehaviorSubject<Phase>('quiet');
      return {
        phase$: phase,
        error$: new BehaviorSubject(null),
        away: true,
        retry: vi.fn(),
        giveUp: vi.fn(),
        openLoginItems: vi.fn(),
        showLog: vi.fn(),
        quit: vi.fn(),
        phase,
      };
    }

    it('the_first_run_card_waits_for_the_first_answer_of_the_server', async () => {
      const server = serverStatus();
      let calls = 0;
      setup({ workspaces: [] }, {
        getState: async () => {
          if (!calls++) throw new Error('not connected');
          return { workspaces: [] };
        },
      });
      TestBed.overrideProvider(SERVER_STATUS, { useValue: server });
      const f = await render();
      await settle(f);
      const el = f.nativeElement as HTMLElement;
      expect(create(f)).toBeNull();
      expect(el.textContent).not.toContain('Could not load workspaces');
      server.phase.next('starting');
      await vi.waitFor(() => {
        f.detectChanges();
        expect(el.querySelector('hmx-start-screen')?.textContent).toContain('Starting hmux…');
      });
      server.away = false;
      server.phase.next('ok');
      await settle(f);
      expect(el.querySelector('hmx-start-screen')).toBeNull();
      expect(create(f)?.textContent).toContain('Choose folder');
      f.destroy();
    });

    it('reconnecting_keeps_the_screen_and_adds_a_pill_and_the_card_gives_up_held_input', async () => {
      const server = serverStatus();
      server.away = false;
      server.phase.next('ok');
      let down = false;
      const h = setup(twoAgents, {
        getState: async () => {
          if (down) throw new Error('not connected');
          return twoAgents;
        },
      });
      TestBed.overrideProvider(SERVER_STATUS, { useValue: server });
      const f = await render();
      await settle(f);
      const el = f.nativeElement as HTMLElement;
      down = server.away = true;
      server.phase.next('reconnecting');
      (h as unknown as Record<string, (e: unknown) => void>)['wsChanged'](null);
      await settle(f);
      expect(el.querySelector('.chrome .reconnecting')?.textContent?.trim()).toBe('Reconnecting…');
      expect(el.querySelectorAll('.agent-side .tab').length).toBe(2);
      expect(el.textContent).not.toContain('Could not load workspaces');
      expect(server.giveUp).not.toHaveBeenCalled();
      server.phase.next('error');
      f.detectChanges();
      expect(server.giveUp).toHaveBeenCalled();
      await vi.waitFor(() => {
        f.detectChanges();
        expect(el.querySelector('hmx-start-screen h4')?.textContent).toBe('hmux didn’t start');
      });
      // The work stays mounted under the card, out of reach.
      expect(el.querySelector('.chrome')!.closest('[inert]')).not.toBeNull();
      expect(el.querySelector('hmx-start-screen')!.closest('[inert]')).toBeNull();
      expect(el.querySelectorAll('.agent-side .tab').length).toBe(2);
      el.querySelector<HTMLButtonElement>('hmx-start-screen .btns button')!.click();
      expect(server.retry).toHaveBeenCalled();
      server.phase.next('ok');
      f.detectChanges();
      expect(el.querySelector('.chrome')!.closest('[inert]')).toBeNull();
      f.destroy();
    });

    it('a_failed_load_shows_the_card_with_the_error_not_a_blank_window', async () => {
      setup(twoAgents, { getState: async () => { throw new Error('boom'); } });
      const f = await render();
      await settle(f);
      expect(create(f)?.textContent).toContain('Could not load workspaces');
      f.destroy();
    });
  });

  it('has_no_agent_sidebar', async () => {
    setup(twoAgents);
    const f = await render();
    const el = f.nativeElement as HTMLElement;
    expect(el.querySelector('aside')).toBeNull();
    expect(el.querySelector('.version')).toBeNull();
  });

  it('shows a Beta tag, not Dev, next to the project dropdown in a prod build', async () => {
    setup(twoAgents, { appFlavor: async () => 'prod' });
    const f = await render();
    await settle(f);
    const tags = Array.from((f.nativeElement as HTMLElement).querySelectorAll('.chrome .hmx-tag'));
    expect(tags.map((t) => t.textContent!.trim())).toEqual(['Beta']);
    const tag = (f.nativeElement as HTMLElement).querySelector('.chrome hmx-project-menu + .hmx-tag');
    expect(tag?.getAttribute('data-tone')).toBe('beta');
  });

  it('shows a QA tag, not DEV, in a qa build', async () => {
    setup(twoAgents, { appFlavor: async () => 'qa' });
    const f = await render();
    const tag = (f.nativeElement as HTMLElement).querySelector('.chrome hmx-project-menu + .hmx-tag');
    expect(tag?.textContent?.trim()).toBe('QA');
    expect(tag?.getAttribute('data-tone')).toBe('qa');
    expect(tag?.getAttribute('title')).toContain('hmux QA');
    f.destroy();
  });

  it('shows a DEV tag next to the project dropdown in a dev build', async () => {
    setup(twoAgents, { appFlavor: async () => 'dev' });
    const f = await render();
    await settle(f);
    const tag = (f.nativeElement as HTMLElement).querySelector('.chrome hmx-project-menu + .hmx-tag');
    expect(tag?.textContent?.trim()).toBe('Dev');
    expect(tag?.getAttribute('data-tone')).toBe('dev');
  });

  describe('update', () => {
    const pill = (f: any) => (f.nativeElement as HTMLElement).querySelector<HTMLButtonElement>('.chrome .update-btn');

    it('shows no Update pill when there is no update', async () => {
      setup(twoAgents);
      const f = await render();
      await settle(f);
      expect(pill(f)).toBeNull();
    });

    it('shows an Update pill when an update is pending on load', async () => {
      setup(twoAgents, { updateAvailable: vi.fn(async () => ({ version: '9.9.9' })) });
      const f = await render();
      await settle(f);
      expect(pill(f)?.textContent?.trim()).toBe('Update');
      expect(pill(f)?.title).toContain('9.9.9');
    });

    it('shows the pill when the background check finds an update', async () => {
      const h = setup(twoAgents);
      const f = await render();
      await settle(f);
      h['update']({ version: '9.9.9' });
      await settle(f);
      expect(pill(f)?.textContent?.trim()).toBe('Update');
    });

    it('goes into an Updating state on click and installs', async () => {
      let finish!: () => void;
      const installUpdate = vi.fn(() => new Promise<void>((r) => (finish = r)));
      const h = setup(twoAgents, { updateAvailable: vi.fn(async () => ({ version: '9.9.9' })), installUpdate });
      const f = await render();
      await settle(f);
      pill(f)!.click();
      await settle(f);
      expect(h.api.installUpdate).toHaveBeenCalledTimes(1);
      expect(pill(f)?.textContent?.trim()).toBe('Updating');
      expect(pill(f)?.disabled).toBe(true);
      pill(f)!.click();
      expect(h.api.installUpdate).toHaveBeenCalledTimes(1);
      finish();
    });

    describe('updated toast', () => {
      const toast = (f: any) => (f.nativeElement as HTMLElement).querySelector<HTMLElement>('.toast');

      it('shows no toast on a normal launch', async () => {
        setup(twoAgents);
        const f = await render();
        await settle(f);
        expect(toast(f)).toBeNull();
      });

      it('names the version after an update', async () => {
        setup(twoAgents, { updatedTo: vi.fn(async () => '0.3.8') });
        const f = await render();
        await settle(f);
        expect(toast(f)?.textContent).toContain('Updated to hmux 0.3.8');
        expect(toast(f)?.getAttribute('role')).toBe('status');
      });

      it('dismisses itself after a few seconds', async () => {
        setup(twoAgents, { updatedTo: vi.fn(async () => '0.3.8') });
        const f = await render();
        await settle(f);
        // Fake timers only now: settle() itself waits on a real timer.
        vi.useFakeTimers();
        try {
          (f.componentInstance as any).showToast('Updated to hmux 0.3.8');
          expect(f.componentInstance.toast()).toBe('Updated to hmux 0.3.8');
          vi.advanceTimersByTime(5900);
          expect(f.componentInstance.toast()).not.toBeNull();
          vi.advanceTimersByTime(200);
          expect(f.componentInstance.toast()).toBeNull();
        } finally {
          vi.useRealTimers();
        }
      });

      it('holds the disk full notice while the store is unsaved', async () => {
        const h = setup({ ...twoAgents, unsaved: true });
        const f = await render();
        await settle(f);
        expect(toast(f)?.textContent).toContain('Disk full, changes not saved');
        h['storeSaved'](true);
        await settle(f);
        expect(toast(f)).toBeNull();
        h['storeSaved'](false);
        await settle(f);
        expect(toast(f)?.textContent).toContain('Disk full, changes not saved');
      });

      it('closes when clicked', async () => {
        setup(twoAgents, { updatedTo: vi.fn(async () => '0.3.8') });
        const f = await render();
        await settle(f);
        toast(f)!.querySelector<HTMLButtonElement>('button')!.click();
        await settle(f);
        expect(toast(f)).toBeNull();
      });
    });

    describe('agent toasts', () => {
      const stack = (f: any) => Array.from((f.nativeElement as HTMLElement).querySelectorAll<HTMLElement>('.agent-toast'));
      const ev = (n: number, kind = 'done') => ({ agentId: 'a2', title: `T${n}`, body: `B${n}`, kind });

      it('shows_a_toast_with_title_and_body_for_an_agent_alert', async () => {
        const h = setup(twoAgents);
        const f = await render();
        h['toast'](ev(1));
        f.detectChanges();
        expect(stack(f).length).toBe(1);
        expect(stack(f)[0].textContent).toContain('T1');
        expect(stack(f)[0].textContent).toContain('B1');
        expect(stack(f)[0].hasAttribute('role')).toBe(false);
      });

      it('marks_a_failed_command_apart_from_a_finished_one', async () => {
        const h = setup(twoAgents);
        const f = await render();
        ['done', 'failed'].forEach((kind, n) => h['toast'](ev(n, kind)));
        f.detectChanges();
        expect(stack(f).map((t) => [t.classList.contains('done'), t.classList.contains('failed')])).toEqual([[true, false], [false, true]]);
      });

      it('puts_the_polite_live_region_on_the_always_rendered_stack', async () => {
        setup(twoAgents);
        const f = await render();
        const el = (f.nativeElement as HTMLElement).querySelector<HTMLElement>('.toast-stack');
        expect(el?.getAttribute('role')).toBe('status');
        expect(el?.getAttribute('aria-live')).toBe('polite');
      });

      it('keeps_only_the_three_newest', async () => {
        const h = setup(twoAgents);
        const f = await render();
        [1, 2, 3, 4].forEach((n) => h['toast'](ev(n)));
        f.detectChanges();
        expect(f.componentInstance.agentToasts().map((t) => t.title)).toEqual(['T2', 'T3', 'T4']);
        expect(stack(f).length).toBe(3);
      });

      it('auto_hides_after_six_seconds', async () => {
        const h = setup(twoAgents);
        const f = await render();
        vi.useFakeTimers();
        try {
          h['toast'](ev(1));
          vi.advanceTimersByTime(5999);
          expect(f.componentInstance.agentToasts().length).toBe(1);
          vi.advanceTimersByTime(1);
          expect(f.componentInstance.agentToasts().length).toBe(0);
        } finally {
          vi.useRealTimers();
        }
      });

      it('click_focuses_the_agent_and_removes_the_toast', async () => {
        const h = setup(twoAgents);
        const f = await render();
        h['toast'](ev(1));
        f.detectChanges();
        stack(f)[0].querySelector<HTMLElement>('.toast-body')!.click();
        f.detectChanges();
        expect(f.componentInstance.selectedId()).toBe('a2');
        expect(f.componentInstance.agentToasts().length).toBe(0);
      });

      describe('ticket toasts', () => {
        const ticketEv = (id: number) => ({ ...ev(1, 'needs-you'), ticket: { workspaceId: 'w2', ticketId: id } });
        const board = () => TestBed.inject(BoardService);
        const expectTicketOpen = (f: any, id: number) => {
          const c = f.componentInstance;
          expect(c.workspace()!.id).toBe('w2');
          expect(c.boardOpen()).toBe(false);
          expect(c.ticketTabOpen()).toBe(id);
          localStorage.removeItem('hmux.ticketTabs.w2');
        };

        it('notification_for_other_workspace_switches_then_opens_tab', async () => {
          const h = setup(twoProjects);
          const f = await render();
          h['toast'](ticketEv(4));
          f.detectChanges();
          stack(f)[0].querySelector<HTMLElement>('.toast-body')!.click();
          await settle(f);
          expectTicketOpen(f, 4);
          expect(f.componentInstance.agentToasts().length).toBe(0);
        });

        it('plain_toast_click_still_focuses_the_agent', async () => {
          const h = setup(twoProjects);
          const f = await render();
          h['toast'](ev(1, 'needs-you'));
          f.detectChanges();
          stack(f)[0].querySelector<HTMLElement>('.toast-body')!.click();
          await settle(f);
          expect(f.componentInstance.selectedId()).toBe('a2');
          expect(f.componentInstance.boardOpen()).toBe(false);
        });

        it('open_ticket_event_opens_the_ticket_tab', async () => {
          const h = setup(twoProjects);
          const f = await render();
          h['openTicket']({ workspaceId: 'w2', ticketId: 4 });
          await settle(f);
          expectTicketOpen(f, 4);
        });

        it('open_ticket_closes_settings', async () => {
          const h = setup(twoProjects);
          const f = await render();
          f.componentInstance.toggleSettings();
          await settle(f);
          h['openTicket']({ workspaceId: 'w2', ticketId: 4 });
          await settle(f);
          expect(f.componentInstance.settingsOpen()).toBe(false);
          expectTicketOpen(f, 4);
        });

        it('ticket_toast_before_state_load_opens_after_load', async () => {
          let resolve!: (s: StateDto) => void;
          const h = setup(twoProjects, { getState: () => new Promise<StateDto>((r) => (resolve = r)) });
          const f = TestBed.createComponent(AppComponent);
          f.detectChanges();
          await new Promise((r) => setTimeout(r));
          (f.componentInstance as any).openTicket('w2', 4);
          resolve(twoProjects);
          await settle(f);
          await settle(f);
          expectTicketOpen(f, 4);
          void h;
        });

      });

      describe('⌘J', () => {
        const press = (target: HTMLElement = document.body) => {
          const e = new KeyboardEvent('keydown', { code: 'KeyJ', key: 'j', metaKey: true, bubbles: true, cancelable: true });
          target.dispatchEvent(e);
          return e;
        };
        const center = () => TestBed.inject(NotificationCenter);

        it('opens_the_newest_toast_then_the_next', async () => {
          const h = setup(twoProjects);
          const f = await render();
          h['toast'](ev(1));
          h['toast']({ ...ev(2), agentId: 'b1' });
          h['toast']({ ...ev(3), agentId: 'b1' });
          expect(press().defaultPrevented).toBe(true);
          await settle(f);
          expect(f.componentInstance.selectedId()).toBe('b1');
          expect(f.componentInstance.agentToasts().map((t) => t.title)).toEqual(['T1']);
          press();
          await settle(f);
          expect(f.componentInstance.selectedId()).toBe('a2');
          expect(f.componentInstance.agentToasts()).toEqual([]);
          expect(center().unread()).toBe(0);
        });

        it('shows_the_key_on_the_newest_toast_only', async () => {
          const h = setup(twoAgents);
          const f = await render();
          h['toast'](ev(1));
          h['toast'](ev(2));
          f.detectChanges();
          expect(stack(f).map((t) => t.querySelector('.toast-key')?.textContent ?? null)).toEqual([null, '⌘J']);
          expect(stack(f).map((t) => t.querySelector('.toast-body')!.getAttribute('aria-keyshortcuts'))).toEqual([null, 'Meta+J']);
        });

        it('with_no_toast_opens_the_newest_unread_entry_that_has_a_link', async () => {
          const h = setup(twoAgents);
          const f = await render();
          h['toast']({ ...ev(1), toast: false });
          center().add({ kind: 'info', title: 'Updated', body: '' });
          press();
          await settle(f);
          expect(f.componentInstance.selectedId()).toBe('a2');
          expect(center().items().map((n) => [n.title, n.read])).toEqual([['Updated', false], ['T1', true]]);
        });

        it('opens_the_ticket_of_a_ticket_toast', async () => {
          const h = setup(twoProjects);
          const f = await render();
          h['toast']({ ...ev(1), ticket: { workspaceId: 'w2', ticketId: 4 } });
          press();
          await settle(f);
          expect(f.componentInstance.ticketTabOpen()).toBe(4);
          expect(f.componentInstance.agentToasts()).toEqual([]);
          localStorage.removeItem('hmux.ticketTabs.w2');
        });

        it('works_while_typing_in_a_field', async () => {
          const h = setup(twoAgents);
          const f = await render();
          const input = document.body.appendChild(document.createElement('input'));
          input.focus();
          h['toast'](ev(1));
          press(input);
          await settle(f);
          input.remove();
          expect(f.componentInstance.selectedId()).toBe('a2');
        });

        it('leaves_a_new_ticket_draft_alone', async () => {
          const h = setup(twoAgents);
          const f = await render();
          f.componentInstance.paletteCapture.set(true);
          const was = f.componentInstance.selectedId();
          h['toast'](ev(1));
          press();
          expect(f.componentInstance.selectedId()).toBe(was);
          expect(f.componentInstance.agentToasts().length).toBe(1);
        });

        it('does_nothing_when_nothing_is_unread', async () => {
          setup(twoAgents);
          const f = await render();
          const was = f.componentInstance.selectedId();
          press();
          await settle(f);
          expect(f.componentInstance.selectedId()).toBe(was);
        });
      });

      it('dismiss_button_removes_only_that_toast_and_does_not_focus', async () => {
        const h = setup(twoAgents);
        const f = await render();
        h['toast'](ev(1));
        h['toast'](ev(2));
        f.detectChanges();
        stack(f)[0].querySelector<HTMLButtonElement>('.toast-close')!.click();
        f.detectChanges();
        expect(f.componentInstance.agentToasts().map((t) => t.title)).toEqual(['T2']);
        expect(f.componentInstance.selectedId()).toBe('a1');
      });

      it('needs_you_toast_has_needs_class_and_done_toast_has_done_class', async () => {
        const h = setup(twoAgents);
        const f = await render();
        h['toast'](ev(1, 'needs-you'));
        h['toast'](ev(2, 'done'));
        f.detectChanges();
        expect(stack(f)[0].classList.contains('needs')).toBe(true);
        expect(stack(f)[1].classList.contains('done')).toBe(true);
        expect(stack(f)[1].classList.contains('needs')).toBe(false);
      });

      it('update_toast_and_agent_toast_coexist', async () => {
        const h = setup(twoAgents, { updatedTo: vi.fn(async () => '0.3.8') });
        const f = await render();
        await settle(f);
        h['toast'](ev(1));
        f.detectChanges();
        expect(f.componentInstance.toast()).toBe('Updated to hmux 0.3.8');
        stack(f)[0].querySelector<HTMLButtonElement>('.toast-close')!.click();
        f.detectChanges();
        expect(stack(f).length).toBe(0);
        expect(f.componentInstance.toast()).toBe('Updated to hmux 0.3.8');
      });

      it('toast_body_is_a_focusable_button_that_focuses_the_agent', async () => {
        const h = setup(twoAgents);
        const f = await render();
        h['toast'](ev(1));
        f.detectChanges();
        const body = stack(f)[0].querySelector<HTMLElement>('.toast-body')!;
        expect(body.tagName).toBe('BUTTON');
        expect(body.getAttribute('type')).toBe('button');
        expect(body.tabIndex).toBeGreaterThanOrEqual(0);
        body.click();
        expect(f.componentInstance.selectedId()).toBe('a2');
      });

      it('hover_pauses_auto_hide_and_leave_restarts_full_timer', async () => {
        const h = setup(twoAgents);
        const f = await render();
        vi.useFakeTimers();
        try {
          h['toast'](ev(1));
          f.detectChanges();
          const el = stack(f)[0];
          vi.advanceTimersByTime(5000);
          el.dispatchEvent(new MouseEvent('mouseenter'));
          vi.advanceTimersByTime(10000);
          expect(f.componentInstance.agentToasts().length).toBe(1);
          el.dispatchEvent(new MouseEvent('mouseleave'));
          vi.advanceTimersByTime(5999);
          expect(f.componentInstance.agentToasts().length).toBe(1);
          vi.advanceTimersByTime(1);
          expect(f.componentInstance.agentToasts().length).toBe(0);
        } finally {
          vi.useRealTimers();
        }
      });

      it('focus_inside_pauses_auto_hide_and_focusout_restarts_it', async () => {
        const h = setup(twoAgents);
        const f = await render();
        vi.useFakeTimers();
        try {
          h['toast'](ev(1));
          f.detectChanges();
          const el = stack(f)[0];
          el.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
          vi.advanceTimersByTime(20000);
          expect(f.componentInstance.agentToasts().length).toBe(1);
          el.dispatchEvent(new FocusEvent('focusout', { bubbles: true }));
          vi.advanceTimersByTime(5999);
          expect(f.componentInstance.agentToasts().length).toBe(1);
          vi.advanceTimersByTime(1);
          expect(f.componentInstance.agentToasts().length).toBe(0);
        } finally {
          vi.useRealTimers();
        }
      });

      it('destroying_the_component_leaves_no_toast_timers', async () => {
        const h = setup(twoAgents);
        const f = await render();
        vi.useFakeTimers();
        try {
          [1, 2, 3, 4].forEach((n) => h['toast'](ev(n)));
          // Angular/zone may hold a few unrelated timers; only the 3 kept toasts' timers are ours
          // (the dropped toast's timer is already cleared).
          const withToasts = vi.getTimerCount();
          f.destroy();
          expect(vi.getTimerCount()).toBe(withToasts - 3);
        } finally {
          vi.useRealTimers();
        }
      });

      it('click_on_a_deleted_agent_does_not_throw', async () => {
        const h = setup(twoAgents);
        const f = await render();
        h['toast']({ agentId: 'gone', title: 'T', body: 'B', kind: 'done' });
        f.detectChanges();
        expect(() => stack(f)[0].querySelector<HTMLElement>('.toast-body')!.click()).not.toThrow();
        expect(f.componentInstance.agentToasts().length).toBe(0);
      });

      describe('notification center', () => {
        const center = () => TestBed.inject(NotificationCenter);
        const badge = (f: any) => (f.nativeElement as HTMLElement).querySelector<HTMLElement>('hmx-notifications .badge');

        it('records_every_agent_alert_as_unread_and_shows_the_count_on_the_bell', async () => {
          const h = setup(twoAgents);
          const f = await render();
          h['toast'](ev(1, 'needs-you'));
          h['toast'](ev(2));
          f.detectChanges();
          expect(center().items().map((n) => [n.title, n.kind, n.agentId, n.read])).toEqual([
            ['T2', 'done', 'a2', false],
            ['T1', 'needs-you', 'a2', false],
          ]);
          expect(badge(f)!.textContent!.trim()).toBe('2');
        });

        it('a_toast_that_times_out_or_is_pushed_out_stays_unread', async () => {
          const h = setup(twoAgents);
          const f = await render();
          vi.useFakeTimers();
          try {
            [1, 2, 3, 4].forEach((n) => h['toast'](ev(n)));
            expect(f.componentInstance.agentToasts().length).toBe(3);
            vi.advanceTimersByTime(6000);
            expect(f.componentInstance.agentToasts().length).toBe(0);
            expect(center().unread()).toBe(4);
          } finally {
            vi.useRealTimers();
          }
        });

        it('clicking_the_toast_marks_its_entry_read', async () => {
          const h = setup(twoAgents);
          const f = await render();
          h['toast'](ev(1));
          h['toast'](ev(2));
          f.detectChanges();
          stack(f)[0].querySelector<HTMLElement>('.toast-body')!.click();
          expect(center().items().map((n) => [n.title, n.read])).toEqual([
            ['T2', false],
            ['T1', true],
          ]);
        });

        it('selecting_a_tab_reads_its_entries_but_keeps_them', async () => {
          const h = setup(twoAgents);
          const f = await render();
          h['toast']({ ...ev(1), toast: false });
          h['toast']({ ...ev(2), agentId: 'a1', toast: false });
          f.detectChanges();
          expect(center().unread()).toBe(2);
          f.componentInstance.focusAgent('a2');
          f.detectChanges();
          await f.whenStable();
          expect(center().items().map((n) => [n.agentId, n.read])).toEqual([['a1', false], ['a2', true]]);
          expect(center().unread()).toBe(1);
        });

        it('an_alert_on_the_viewed_tab_stays_unread_across_status_events', async () => {
          const h = setup(twoAgents);
          const f = await render();
          f.componentInstance.focusAgent('a2');
          f.detectChanges();
          await f.whenStable();
          h['toast']({ ...ev(1), toast: false });
          h['status']({ agentId: 'a1', status: 'needs_you' });
          h['status']({ agentId: 'a2', status: 'idle' });
          f.detectChanges();
          await f.whenStable();
          expect(center().items().map((n) => [n.agentId, n.read])).toEqual([['a2', false]]);
        });

        /** An alert for each tab, raised while `a2` is selected and hmux is behind another app. */
        const alertsWhileAway = async (f: any, h: any) => {
          f.componentInstance.focusAgent('a2');
          await settle(f);
          h['toast']({ ...ev(1), toast: false });
          h['toast']({ ...ev(2), agentId: 'a1', toast: false });
          await settle(f);
          expect(center().unread()).toBe(2);
        };
        const comeBack = async (f: any) => {
          window.dispatchEvent(new Event('focus'));
          await settle(f);
        };
        const readState = () => center().items().map((n) => [n.agentId, n.read]);

        it('coming_back_reads_the_open_agent_only', async () => {
          const h = setup(twoAgents);
          const f = await render();
          await alertsWhileAway(f, h);
          await comeBack(f);
          expect(readState()).toEqual([['a1', false], ['a2', true]]);
        });

        it('coming_back_to_settings_reads_nothing_until_they_close', async () => {
          const h = setup(twoAgents);
          const f = await render();
          await alertsWhileAway(f, h);
          f.componentInstance.settingsOpen.set(true);
          await settle(f);
          await comeBack(f);
          expect(center().unread()).toBe(2);
          f.componentInstance.settingsOpen.set(false);
          await settle(f);
          expect(readState()).toEqual([['a1', false], ['a2', true]]);
        });

        it('coming_back_to_a_ticket_tab_reads_that_ticket', async () => {
          const h = setup(twoAgents);
          const f = await render();
          f.componentInstance.openTicketTab(42);
          await settle(f);
          const ticket = { workspaceId: 'w1', ticketId: 42 };
          h['toast']({ title: 'T-42', body: '', kind: 'done', sound: false, toast: false, ticket });
          h['toast']({ title: 'T-43', body: '', kind: 'done', sound: false, toast: false, ticket: { ...ticket, ticketId: 43 } });
          await settle(f);
          expect(center().unread()).toBe(2);
          await comeBack(f);
          expect(center().items().map((n) => [n.title, n.read])).toEqual([['T-43', false], ['T-42', true]]);
        });

        it('a_banner_click_on_the_selected_tab_reads_it', async () => {
          const h = setup(twoAgents);
          const f = await render();
          await alertsWhileAway(f, h);
          h['focus']({ agentId: 'a2' });
          await settle(f);
          expect(readState()).toEqual([['a1', false], ['a2', true]]);
        });

        it('clicking_the_selected_tab_reads_it', async () => {
          const h = setup(twoAgents);
          const f = await render();
          await alertsWhileAway(f, h);
          rows(f)[1].querySelector<HTMLElement>('.tab-btn')!.click();
          await settle(f);
          expect(readState()).toEqual([['a1', false], ['a2', true]]);
        });

        it('a_banner_click_under_usage_history_reads_nothing', async () => {
          const h = setup(twoAgents, { getUsageHistory: vi.fn(async () => ({ recording: false })) });
          const f = await render();
          await alertsWhileAway(f, h);
          f.componentInstance.usageHistoryOpen.set(true);
          await settle(f);
          h['focus']({ agentId: 'a2' });
          await settle(f);
          expect(center().unread()).toBe(2);
        });

        it('the_toast_close_button_marks_its_entry_read', async () => {
          const h = setup(twoAgents);
          const f = await render();
          h['toast'](ev(1));
          f.detectChanges();
          stack(f)[0].querySelector<HTMLButtonElement>('.toast-close')!.click();
          expect(center().unread()).toBe(0);
          expect(center().items().length).toBe(1);
        });

        it('an_alert_with_toast_false_goes_only_to_the_center', async () => {
          const h = setup(twoAgents);
          const f = await render();
          h['toast']({ ...ev(1), toast: false });
          f.detectChanges();
          expect(stack(f).length).toBe(0);
          expect(center().unread()).toBe(1);
        });

        it('clicking_an_entry_in_the_panel_opens_the_agent', async () => {
          const h = setup(twoAgents);
          const f = await render();
          h['toast']({ ...ev(1), toast: false });
          f.detectChanges();
          const el = f.nativeElement as HTMLElement;
          el.querySelector<HTMLButtonElement>('hmx-notifications .bell')!.click();
          f.detectChanges();
          el.querySelector<HTMLButtonElement>('hmx-notifications .entry')!.click();
          f.detectChanges();
          expect(f.componentInstance.selectedId()).toBe('a2');
          expect(center().unread()).toBe(0);
        });

        it('escape_in_the_panel_closes_only_the_panel_not_the_board', async () => {
          setup(twoAgents);
          const f = await render();
          const el = f.nativeElement as HTMLElement;
          f.componentInstance.toggleBoard();
          f.detectChanges();
          el.querySelector<HTMLButtonElement>('hmx-notifications .bell')!.click();
          f.detectChanges();
          await f.whenStable();
          const panel = el.querySelector<HTMLElement>('hmx-notifications .panel')!;
          panel.focus();
          panel.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', code: 'Escape', bubbles: true, cancelable: true }));
          f.detectChanges();
          expect(el.querySelector('hmx-notifications .panel')).toBeNull();
          expect(f.componentInstance.boardOpen()).toBe(true);
        });

        it('records_app_toasts_too', async () => {
          setup(twoAgents, { updatedTo: vi.fn(async () => '0.3.8') });
          const f = await render();
          await settle(f);
          f.componentInstance.onBoardNotify('T-4 merge failed: conflict');
          expect(center().items().map((n) => [n.title, n.kind])).toEqual([
            ['T-4 merge failed: conflict', 'info'],
            ['Updated to hmux 0.3.8', 'info'],
          ]);
        });

        it('a_removed_agent_keeps_its_entries_without_a_link', async () => {
          const h = setup(twoAgents);
          const f = await render();
          h['toast'](ev(1));
          h['removed']({ agentId: 'a2' });
          f.detectChanges();
          expect(center().items().map((n) => [n.title, n.agentId])).toEqual([['T1', undefined]]);
        });

        it('a_removed_workspace_unlinks_its_agents_entries', async () => {
          const h = setup(twoAgents);
          const f = await render();
          h['toast'](ev(1));
          h['wsRemoved']({ workspaceId: 'w1' });
          f.detectChanges();
          expect(center().items().map((n) => [n.title, n.agentId])).toEqual([['T1', undefined]]);
        });

        it('an_alert_with_no_agent_goes_only_to_the_center_without_a_link', async () => {
          const h = setup(twoAgents);
          const f = await render();
          h['toast']({ title: 'T-7 needs you', body: 'Fix it', kind: 'needs-you', sound: false, toast: false });
          h['toast']({ title: 'T-8 is ready for review', body: 'X', kind: 'done', sound: false });
          f.detectChanges();
          expect(stack(f).length).toBe(0);
          expect(center().items().map((n) => [n.title, n.agentId, n.read])).toEqual([
            ['T-8 is ready for review', undefined, false],
            ['T-7 needs you', undefined, false],
          ]);
        });

        it('saved_entries_survive_a_restart_and_lose_links_to_tabs_that_are_gone', async () => {
          localStorage.setItem(
            NOTIFICATIONS_KEY,
            JSON.stringify([
              { id: 2, kind: 'needs-you', title: 'live', body: '', agentId: 'a2', at: 2, read: false },
              { id: 1, kind: 'done', title: 'gone', body: '', agentId: 'old', at: 1, read: true },
            ]),
          );
          setup(twoAgents);
          const f = await render();
          await settle(f);
          expect(center().items().map((n) => [n.title, n.agentId, n.read])).toEqual([
            ['live', 'a2', false],
            ['gone', undefined, true],
          ]);
          expect(badge(f)!.textContent!.trim()).toBe('1');
          // The pruned link is saved too.
          expect(JSON.parse(localStorage.getItem(NOTIFICATIONS_KEY)!)[1].agentId).toBeUndefined();
        });
      });
    });

    it('goes back to Update and shows the error when the install fails', async () => {
      setup(twoAgents, {
        updateAvailable: vi.fn(async () => ({ version: '9.9.9' })),
        installUpdate: vi.fn(async () => {
          throw 'Could not install the update: offline';
        }),
      });
      const f = await render();
      await settle(f);
      pill(f)!.click();
      await settle(f);
      expect(pill(f)?.textContent?.trim()).toBe('Update');
      expect(pill(f)?.disabled).toBe(false);
      expect((f.nativeElement as HTMLElement).querySelector('.error')?.textContent).toContain('offline');
    });
  });

  describe('ticket tabs', () => {
    const el = (f: any) => f.nativeElement as HTMLElement;
    const tabs = (f: any) => [...el(f).querySelectorAll<HTMLElement>('.tab[data-ticket]')];
    const openFromBoard = async (f: any, id: number) => {
      el(f).querySelector<HTMLButtonElement>('.chrome button.board-btn')!.click();
      await settle(f);
      (f.debugElement.query((d: any) => d.name === 'hmx-board').componentInstance as StubBoard).openTicketTab.emit({ workspaceId: 'w1', id });
      await settle(f);
    };
    const twoWs: StateDto = {
      workspaces: [
        { groups: [], id: 'w1', name: 'One', path: '/1', agents: [{ id: 'a1', name: 'agent 1', status: 'running' }] },
        { groups: [], id: 'w2', name: 'Two', path: '/2', agents: [{ id: 'b1', name: 'agent b', status: 'running' }] },
      ],
    };
    beforeEach(() => localStorage.clear());

    describe('⌘N counts ticket tabs in drawn order', () => {
      const withTerm: StateDto = {
        workspaces: [
          { groups: [], id: 'w1', name: 'One', path: '/1', agents: [
            { id: 'a1', name: 'agent 1', status: 'running' },
            { id: 't1', name: 'zsh', status: 'idle', kind: 'shell' },
            { id: 'a2', name: 'agent 2', status: 'running' },
          ] },
        ],
      };
      const key = async (f: any, n: number) => {
        document.body.dispatchEvent(new KeyboardEvent('keydown', { code: `Digit${n}`, metaKey: true, bubbles: true, cancelable: true }));
        await settle(f);
      };
      const withTickets = async () => {
        setup(withTerm);
        const f = await render();
        await settle(f);
        f.componentInstance.openTicketTab(7);
        f.componentInstance.openTicketTab(9);
        f.componentInstance.pickAgent('a1');
        await settle(f);
        return f;
      };
      const title = (f: any, id: string) => el(f).querySelector(`.tab[data-tab="${id}"]`)!.getAttribute('title')!;

      it('agents, ticket tabs, then terminals, and the hint says the same', async () => {
        const f = await withTickets();
        await key(f, 3);
        expect(f.componentInstance.ticketTabOpen()).toBe(7);
        await key(f, 5);
        expect(f.componentInstance.ticketTabOpen()).toBeNull();
        expect(f.componentInstance.selectedId()).toBe('t1');
        expect(title(f, 't1')).toContain('⌘5');
        expect(title(f, 'a2')).toContain('⌘2');
      });

      it('goes from a ticket tab back to an agent', async () => {
        const f = await withTickets();
        await key(f, 3);
        expect(f.componentInstance.ticketTabOpen()).toBe(7);
        await key(f, 2);
        expect(f.componentInstance.ticketTabOpen()).toBeNull();
        expect(f.componentInstance.selectedId()).toBe('a2');
      });

      it('a number past the last tab does nothing', async () => {
        const f = await withTickets();
        await key(f, 3);
        await key(f, 6);
        expect(f.componentInstance.ticketTabOpen()).toBe(7);
        expect(f.componentInstance.selectedId()).toBe('a1');
      });
    });

    it('focusAgent_on_planner_opens_its_ticket_tab', async () => {
      setup({ workspaces: [{ groups: [], id: 'w1', name: 'One', path: '/1', agents: [{ id: 'a1', name: 'agent 1', status: 'running' }, { id: 'pl', name: 'Plan T-9', status: 'needs_you', kind: 'acp', planOf: 'T-9' } as any] }] });
      const f = await render();
      f.componentInstance.focusAgent('pl');
      await settle(f);
      expect(f.componentInstance.ticketTabOpen()).toBe(9);
      expect(el(f).querySelector('hmx-board')).toBeNull();
      localStorage.removeItem('hmux.ticketTabs.w1');
      expect(el(f).querySelectorAll('.tab[data-tab="pl"]').length).toBe(0);
    });

    it('the title bar names the open ticket with its planner’s live status, not the chat underneath', async () => {
      const h = setup({ workspaces: [{ groups: [], id: 'w1', name: 'One', path: '/1', agents: [{ id: 'a1', name: 'agent 1', status: 'running' }, { id: 'pl', name: 'Plan T-9', status: 'idle', kind: 'acp', planOf: 'T-9' } as any] }] });
      const f = await render();
      const title = () => el(f).querySelector('.side-title')!;
      expect(title().textContent).toContain('agent 1');
      f.componentInstance.openTicketTab(9);
      await settle(f);
      const dots = () => [title(), el(f).querySelector('.tab[data-ticket="9"]')!].map((x) => x.querySelector('.dot')?.getAttribute('data-dot'));
      expect(title().textContent).toContain('T-9');
      expect(title().textContent).not.toContain('agent 1');
      expect(dots()).toEqual(['idle', 'idle']);
      h['status']({ agentId: 'pl', status: 'running' });
      await settle(f);
      expect(dots()).toEqual(['running', 'running']);
      localStorage.removeItem('hmux.ticketTabs.w1');
    });

    describe('a ticket’s planning chat is looked at like any agent', () => {
      async function open() {
        const h = setup({ workspaces: [{ groups: [], id: 'w1', name: 'One', path: '/1', agents: [{ id: 'a1', name: 'agent 1', status: 'running' }, { id: 'pl', name: 'Plan T-9', status: 'running', kind: 'acp', planOf: 'T-9' } as any] }] });
        const calls: string[] = [];
        h.api.setFocusedAgent.mockImplementation(async (id: string | null) => void calls.push(`focus ${id}`));
        h.api.setOverlayOpen.mockImplementation(async (o: boolean) => void calls.push(o ? 'covered' : 'uncovered'));
        const f = await render();
        await settle(f);
        clearPaneFocus(h.api);
        claimPaneFocus(h.api, 'a1');
        f.componentInstance.openTicketTab(9);
        await settle(f);
        const page = f.debugElement.query((d: any) => d.name === 'hmx-ticket-page').componentInstance as StubTicketPage;
        return { f, calls, page };
      }

      it('is on screen once it opens, and the pane underneath never counts as seen', async () => {
        const { f, calls, page } = await open();
        expect(calls.at(-1)).toBe('covered');
        calls.length = 0;
        page.chatAgentId.set('pl');
        await settle(f);
        expect(calls).toEqual(['focus null', 'focus pl', 'uncovered']);
      });

      it('closing the ticket gives the focus back to the pane underneath', async () => {
        const { f, calls, page } = await open();
        page.chatAgentId.set('pl');
        await settle(f);
        calls.length = 0;
        page.closed.emit();
        await settle(f);
        expect(calls).toEqual(['covered', 'focus a1', 'uncovered']);
      });

      it('Settings over it covers it', async () => {
        const { f, calls, page } = await open();
        page.chatAgentId.set('pl');
        await settle(f);
        calls.length = 0;
        f.componentInstance.toggleSettings();
        await settle(f);
        expect(calls).toEqual(['covered']);
      });

      it('reads its alerts, and the ticket’s', async () => {
        const { f, page } = await open();
        const center = TestBed.inject(NotificationCenter);
        const agent = vi.spyOn(center, 'markAgentRead');
        const ticket = vi.spyOn(center, 'markTicketRead');
        page.chatAgentId.set('pl');
        await settle(f);
        expect(agent.mock.calls).toEqual([['pl']]);
        expect(ticket).toHaveBeenCalledWith('w1', 9);
      });
    });

    it('the real ticket page says which planner it shows', async () => {
      @Component({ selector: 'hmx-chat-pane', template: '' })
      class StubChat {
        agent = input.required<AgentDto>();
        active = input(true);
        embedded = input(false);
        boxOnly = input(false);
        placeholder = input<string | null>(null);
        mock = input(false);
        openMock = output<void>();
        scrolledUp = output<boolean>();
        sent = output<void>();
        draftChange = output<boolean>();
      }
      const t = {
        id: 9, title: 'Fix it', description: '', acceptance: '', state: 'backlog', subStatus: null, position: 0, blockedKind: null, blockedDetail: null,
        createdByLabel: null, proposed: true, progress: null, behindBase: false, createdMs: 0, updatedMs: 1, agentId: null, branch: null, diffStat: null,
        checksFailing: false, retries: 0, design: '', plan: [], planApprovedMs: null, planChange: null, planStage: 'talk',
      };
      const h = setup(
        { workspaces: [{ groups: [], id: 'w1', name: 'One', path: '/1', agents: [{ id: 'a1', name: 'agent 1', status: 'running' }, { id: 'pl', name: 'Plan T-9', status: 'done', kind: 'acp', planOf: 'T-9' } as any] }] },
        {
          boardState: vi.fn(async () => ({ isGit: true, columns: [], tickets: [t], running: 0, maxConcurrent: 1 })),
          boardConfigGet: vi.fn(async () => ({ effective: {}, overridden: [] })),
          ticketDetail: vi.fn(async () => ({ ticket: t, run: null, checks: [], events: [], planAgent: 'pl' })),
        },
      );
      TestBed.overrideComponent(AppComponent, { remove: { imports: [StubTicketPage] }, add: { imports: [TicketPageComponent] } });
      TestBed.overrideComponent(BacklogPageComponent, { remove: { imports: [ChatPaneComponent] }, add: { imports: [StubChat] } });
      const f = await render();
      f.componentInstance.openTicketTab(9);
      await settle(f);
      await settle(f);
      expect(el(f).querySelector('hmx-ticket-page hmx-chat-pane')).toBeTruthy();
      expect(h.api.setFocusedAgent).toHaveBeenLastCalledWith('pl');
      expect(h.api.setOverlayOpen).toHaveBeenLastCalledWith(false);
    });

    it('a new agent or terminal made from a ticket tab is shown, and the ticket keeps its tab', async () => {
      for (const kind of ['claude', 'shell'] as const) {
        TestBed.resetTestingModule();
        localStorage.clear();
        setup(twoAgents, { createAgent: vi.fn(async () => ({ id: 'n1', name: 'new', status: 'idle', kind })) });
        const f = await render();
        f.componentInstance.openTicketTab(9);
        await settle(f);
        await f.componentInstance.newAgent(kind);
        await settle(f);
        expect(f.componentInstance.selectedId()).toBe('n1');
        expect(f.componentInstance.ticketTabOpen()).toBeNull();
        expect(el(f).querySelector('hmx-ticket-page')).toBeNull();
        expect(tabs(f).length).toBe(1);
      }
    });

    it('a sub-task’s ticket tab is titled T-<epic>.<n>', async () => {
      setup(twoAgents, {
        boardState: vi.fn(async () => ({ isGit: true, columns: [], running: 0, maxConcurrent: 1,
          tickets: [{ id: 42, title: 'Runner', state: 'backlog', parentId: 40, subtaskIndex: 2 }] })),
      });
      const f = await render();
      await openFromBoard(f, 42);
      // The stub ticket page doesn't load the board; the real one does.
      TestBed.inject(BoardService).open('w1');
      await settle(f);
      expect(tabs(f)[0].textContent).toContain('T-40.2');
      expect(tabs(f)[0].textContent).toContain('Runner');
      expect(tabs(f)[0].querySelector('button[aria-label="Close T-40.2"]')).toBeTruthy();
    });

    it('Open in tab from the board adds a selected T-n tab and shows the ticket page', async () => {
      setup(twoAgents);
      const f = await render();
      await openFromBoard(f, 42);
      expect(tabs(f).map((t) => t.textContent)).toEqual([expect.stringContaining('T-42')]);
      expect(tabs(f)[0].classList).toContain('selected');
      expect(el(f).querySelectorAll('.tab.selected').length).toBe(1);
      expect(el(f).querySelector('hmx-board')).toBeNull();
      expect(el(f).querySelector('hmx-ticket-page')).toBeTruthy();
    });

    it('ticket_tab_has_icon', async () => {
      // The icon sits outside .tab-btn, so the collapsed rail (which makes .tab-btn invisible) still shows it.
      setup(twoAgents);
      const f = await render();
      await openFromBoard(f, 42);
      expect(el(f).querySelector('.ticket-tab > hmx-tab-icon > hmx-ticket-tab-icon')).toBeTruthy();
    });

    it('clicking_the_ticket_tab_icon_shows_the_ticket_again', async () => {
      // In the collapsed rail the tab's button is invisible: the icon (and the tab around it) must still switch to it.
      setup(twoAgents);
      const f = await render();
      await openFromBoard(f, 42);
      el(f).querySelector<HTMLButtonElement>('.chrome button.board-btn')!.click();
      await settle(f);
      expect(f.componentInstance.ticketTabOpen()).toBeNull();
      el(f).querySelector<HTMLElement>('.ticket-tab hmx-ticket-tab-icon')!.click();
      await settle(f);
      expect(f.componentInstance.ticketTabOpen()).toBe(42);
    });

    it('opening the same ticket twice keeps one tab', async () => {
      setup(twoAgents);
      const f = await render();
      await openFromBoard(f, 42);
      await openFromBoard(f, 42);
      expect(tabs(f).length).toBe(1);
    });

    it('an agent tab hides the ticket page and keeps the ticket tab', async () => {
      setup(twoAgents);
      const f = await render();
      await openFromBoard(f, 42);
      el(f).querySelector<HTMLElement>('.tab[data-tab="a2"]')!.click();
      await settle(f);
      expect(el(f).querySelector('hmx-ticket-page')).toBeNull();
      expect(tabs(f).length).toBe(1);
      expect(tabs(f)[0].classList).not.toContain('selected');
      tabs(f)[0].querySelector<HTMLButtonElement>('.tab-btn')!.click();
      await settle(f);
      expect(el(f).querySelector('hmx-ticket-page')).toBeTruthy();
    });

    it('closing the open ticket tab removes it and shows the agent again', async () => {
      setup(twoAgents);
      const f = await render();
      await openFromBoard(f, 42);
      tabs(f)[0].querySelector<HTMLButtonElement>('button[aria-label="Close T-42"]')!.click();
      await settle(f);
      expect(tabs(f).length).toBe(0);
      expect(el(f).querySelector('hmx-ticket-page')).toBeNull();
      expect(el(f).querySelector('.tab.selected')).toBeTruthy();
    });

    it('a ticket gone from the board loses its tab', async () => {
      setup(twoAgents);
      const f = await render();
      await openFromBoard(f, 42);
      const svc = TestBed.inject(BoardService);
      svc.loadedFor.set('w1');
      svc.board.set({ isGit: true, columns: ['Backlog', 'In Progress', 'Review', 'Done'], tickets: [], running: 0, maxConcurrent: 1 });
      await settle(f);
      expect(tabs(f).length).toBe(0);
      expect(el(f).querySelector('hmx-ticket-page')).toBeNull();
    });

    it('cmd-w on a ticket tab closes the ticket tab, not the agent under it', async () => {
      const h = setup(twoAgents);
      const f = await render();
      await openFromBoard(f, 42);
      document.body.dispatchEvent(new KeyboardEvent('keydown', { code: 'KeyW', metaKey: true, bubbles: true, cancelable: true }));
      await settle(f);
      expect(tabs(f).length).toBe(0);
      expect(h.api.removeAgent).not.toHaveBeenCalled();
      expect(el(f).querySelectorAll('.tab[data-tab]').length).toBe(2);
    });

    it('ticket tabs belong to their workspace and come back active when switching back', async () => {
      setup(twoWs);
      const f = await render();
      await openFromBoard(f, 42);
      f.componentInstance.switchWorkspace('w2');
      await settle(f);
      expect(tabs(f).length).toBe(0);
      expect(el(f).querySelector('hmx-ticket-page')).toBeNull();
      f.componentInstance.switchWorkspace('w1');
      await settle(f);
      expect(tabs(f).length).toBe(1);
      expect(el(f).querySelector('hmx-ticket-page')).toBeTruthy();
      expect(TestBed.inject(TicketTabsService).active()).toEqual({ ws: 'w1', id: 42 });
    });
  });

  describe('board', () => {
    const el = (f: any) => f.nativeElement as HTMLElement;
    const btn = (f: any) => el(f).querySelector<HTMLButtonElement>('.chrome button.board-btn')!;
    const board = (f: any) => el(f).querySelector('main hmx-board');
    const tabsBtn = btn;
    const press = (init: KeyboardEventInit) => {
      const ev = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init });
      document.body.dispatchEvent(ev);
      return ev;
    };

    it('board icon shows the active ticket count: backlog, in progress, blocked, review; not done or drafts', async () => {
      const tk = (id: number, state: string, proposed = false) => ({ id, state, proposed, parentId: null });
      setup(twoAgents, {
        boardState: vi.fn(async () => ({ isGit: true, columns: [], running: 0, maxConcurrent: 1,
          tickets: [tk(1, 'backlog'), tk(2, 'in_progress'), tk(3, 'blocked'), tk(4, 'review'), tk(5, 'done'), tk(6, 'backlog', true)] })),
      });
      const f = await render();
      await settle(f);
      expect(btn(f).querySelector('.hmx-count-badge')!.textContent!.trim()).toBe('4');
      expect(btn(f).title).toBe('Board (⌘B) · 4 active tickets');
      expect(btn(f).getAttribute('aria-label')).toBe('Board, 4 active tickets');
    });

    it('no count badge when the board has no active tickets', async () => {
      setup(twoAgents);
      const f = await render();
      await settle(f);
      expect(btn(f).querySelector('.hmx-count-badge')).toBeNull();
      expect(btn(f).title).toBe('Board (⌘B)');
      expect(btn(f).getAttribute('aria-label')).toBe('Board');
    });

    it('board icon rests in the same colour as the settings and notifications icons', async () => {
      // Distinct tokens so a button on the wrong one shows up as a different colour.
      const root = document.documentElement.style;
      root.setProperty('--text-2', 'rgb(1, 2, 3)');
      root.setProperty('--text-3', 'rgb(4, 5, 6)');
      try {
        setup(twoAgents);
        const f = await render();
        const color = (sel: string) => getComputedStyle(el(f).querySelector(`.chrome ${sel}`)!).color;
        expect(color('button.board-btn')).toBe('rgb(4, 5, 6)');
        expect(color('button.settings')).toBe('rgb(4, 5, 6)');
        expect(color('hmx-notifications button.bell')).toBe('rgb(4, 5, 6)');
      } finally {
        root.removeProperty('--text-2');
        root.removeProperty('--text-3');
      }
    });

    it('title-bar icons share one larger size (board, settings, bell)', async () => {
      setup(twoAgents);
      const f = await render();
      const size = (sel: string) => {
        const svg = el(f).querySelector(`.chrome ${sel} svg`)!;
        return [svg.getAttribute('width'), svg.getAttribute('height')];
      };
      expect(size('button.board-btn')).toEqual(['17', '17']);
      expect(size('button.settings')).toEqual(['17', '17']);
      expect(size('hmx-notifications button.bell')).toEqual(['17', '17']);
      expect(size('button.palette-btn')).toEqual(['15', '15']);
    });

    it('project menu opens above the board page', () => {
      // The chrome (and the popovers inside it) must out-stack the full-bleed pages in <main>.
      const z = (cmp: any, sel: string) => {
        const css = (cmp.ɵcmp.styles as string[]).join('\n');
        const m = new RegExp(sel + '[^{]*\\{[^}]*?z-index:\\s*(\\d+)').exec(css);
        return m ? Number(m[1]) : NaN;
      };
      const chrome = z(AppComponent, '\\.chrome');
      expect(chrome).toBeGreaterThan(z(BoardComponent, '_nghost'));
    });

    it('reports_overlay_open_when_board_or_settings_shows', async () => {
      const setOverlayOpen = vi.fn(async () => {});
      setup(twoAgents, { setOverlayOpen });
      const f = await render();
      const c = f.componentInstance as any;
      setOverlayOpen.mockClear();
      c.toggleBoard();
      await settle(f);
      expect(setOverlayOpen).toHaveBeenLastCalledWith(true);
      c.toggleBoard();
      await settle(f);
      expect(setOverlayOpen).toHaveBeenLastCalledWith(false);
      c.toggleSettings();
      await settle(f);
      expect(setOverlayOpen).toHaveBeenLastCalledWith(true);
      f.destroy();
    });

    it('the usage meter follows the open tab', async () => {
      const h = setup({ ...twoAgents, workspaces: twoAgents.workspaces.map((w) => ({ ...w, agents: w.agents.map((a) => (a.id === 'a2' ? { ...a, kind: 'acp' as const, acpAgent: 'codex' as const } : a)) })) }, { acpState: async () => ({ type: 'ready' }), acpBlocks: async () => ({ blocks: [], next: 0 }), acpResume: async () => false, onAcpBlocks: async () => () => {}, onAcpState: async () => () => {}, onAcpCommands: async () => () => {}, acpCommands: async () => [], onAcpConfig: async () => () => {}, onAcpConfigError: async () => () => {}, acpConfig: async () => [], onAcpQueue: async () => () => {}, onAcpNotice: async () => () => {}, acpQueue: async () => [] });
      const f = await render();
      h['limits']([{ agent: 'codex', plan: 'Go', windows: [{ minutes: 43_200, pct: 2, resetsAt: null }], observedMs: Date.now() }]);
      f.componentInstance.focusAgent('a2');
      f.detectChanges();
      expect(el(f).querySelector('hmx-usage-meter .label')!.textContent).toBe('Month');
      f.componentInstance.focusAgent('a1');
      f.detectChanges();
      expect(el(f).querySelector('hmx-usage-meter .pill')).toBeNull();
    });

    describe('Overview', () => {
      const ov = (f: any) => el(f).querySelector('main hmx-overview');
      const toggle = () => press({ code: 'Digit0', key: '0', metaKey: true, altKey: true });
      const esc = () => press({ key: 'Escape', code: 'Escape' });
      beforeEach(() => localStorage.clear());

      it('⌥⌘0 opens and closes it, over a title bar of its own', async () => {
        const h = setup(twoAgents);
        const f = await render();
        await settle(f);
        expect(ov(f)).toBeNull();
        toggle();
        await settle(f);
        expect(ov(f)).toBeTruthy();
        // Whose agent is open.
        expect(el(f).querySelector('.trigger .current')!.textContent).toBe('Scran');
        for (const gone of ['.tab', '.files-btn', '.git-btn', '.board-btn', '.pane-btn', 'hmx-git-pill']) expect(el(f).querySelector(`.chrome ${gone}`)).toBeNull();
        for (const kept of ['.palette-btn', '.settings', 'hmx-notifications', 'hmx-usage-meter']) expect(el(f).querySelector(`.chrome ${kept}`)).toBeTruthy();
        toggle();
        await settle(f);
        expect(ov(f)).toBeNull();
        expect(h.api.setOverlayOpen).toHaveBeenLastCalledWith(false);
        expect(rows(f).length).toBe(2);
      });

      it('open when hmux quit, it is up again after a relaunch, on the same agent', async () => {
        localStorage.setItem('hmux.overview.open', 'true');
        localStorage.setItem('hmux.overview.last', '"a2"');
        setup(twoAgents);
        const f = await render();
        await settle(f);
        expect(ov(f)).toBeTruthy();
        expect(TestBed.inject(OverviewViewService).panel()).toBe('a2');
      });

      it('counts this Mac’s agents per account, only while it is open', async () => {
        const a = (id: string, over: object = {}) => ({ id, name: id, status: 'idle', kind: 'acp', ...over });
        setup({
          ...twoAgents,
          workspaces: [
            { ...twoAgents.workspaces[0], agents: [a('c1', { kind: 'claude' }), a('c2'), a('x', { acpAgent: 'codex' }), a('sh', { kind: 'shell' }), a('sub', { parentId: 'c2' })] },
            { ...twoAgents.workspaces[0], id: 'far', connectionId: 'r1', agents: [a('g', { acpAgent: 'grok' })] },
          ],
        } as any);
        const f = await render();
        await settle(f);
        const counts = () => (f.componentInstance as any).accountAgents();
        expect(counts()).toBeNull();
        toggle();
        await settle(f);
        expect(counts()).toEqual({ claude: 2, codex: 1 });
      });

      it('its rows, names and + act on their own workspace', async () => {
        const made = { id: 'n', name: 'new', status: 'idle', kind: 'shell' as const };
        const createAgent = vi.fn(async (_w: string, _n?: string, _k: AgentKind = 'claude') => made);
        setup(twoProjects, { createAgent });
        const f = await render();
        await settle(f);
        const c = f.componentInstance as any;
        const box = (name: string) => [...ov(f)!.querySelectorAll('.group')].find((g) => g.querySelector('.gn')!.textContent === name)!;
        const click = (name: string, sel: string) => box(name).querySelector<HTMLElement>(sel)!.click();
        toggle();
        await settle(f);
        if (box('Other').querySelector('.fold')!.getAttribute('aria-expanded') === 'false') click('Other', '.fold');
        await settle(f);
        box('Other').querySelector<HTMLElement>('.idle')?.click();
        await settle(f);
        expect(box('Other').textContent).toContain('agent b');
        box('Other').querySelector('.tab-btn')!.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, detail: 2 }));
        await settle(f);
        expect(ov(f)).toBeNull();
        expect(c.selectedId()).toBe('b1');
        c.pickWorkspace('w1');
        toggle();
        await settle(f);
        click('Other', 'hmx-new-agent-menu .new');
        await settle(f);
        document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', code: 'Escape', bubbles: true, cancelable: true }));
        await settle(f);
        expect(ov(f)).toBeTruthy();
        expect(box('Other').querySelector('hmx-agent-kind-list')).toBeNull();
        click('Other', 'hmx-new-agent-menu .new');
        await settle(f);
        [...box('Other').querySelectorAll<HTMLElement>('hmx-agent-kind-list *')].find((b) => b.textContent!.trim() === 'Terminal')!.click();
        await settle(f);
        expect(createAgent).toHaveBeenCalledWith('w2', undefined, 'shell');
        // It opens here, and is its workspace's tab too.
        expect(ov(f)).toBeTruthy();
        expect([c.overview.panel(), c.workspace().id, c.selectedId()]).toEqual(['n', 'w2', 'n']);
      });

      it('a tab dropped on the one shown splits it here and in its workspace; never across workspaces', async () => {
        const setGroups = vi.fn(async () => {});
        setup(twoProjects, { setGroups });
        const f = await render();
        await settle(f);
        const c = f.componentInstance as any;
        toggle();
        await settle(f);
        c.focusAgent('a1');
        await settle(f);
        expect(c.drag.accepts('b1', { kind: 'cell', agentId: 'a1', zone: 'right' })).toBe(false);
        c.drag.onDrop('b1', { kind: 'cell', agentId: 'a1', zone: 'right' });
        expect(setGroups).not.toHaveBeenCalled();
        c.drag.onDrop('a2', { kind: 'cell', agentId: 'a1', zone: 'right' });
        await settle(f);
        expect(setGroups).toHaveBeenCalledWith('w1', [expect.objectContaining({ tree: expect.objectContaining({ dir: 'row' }) })]);
        expect([...ov(f)!.querySelectorAll<HTMLElement>('[data-cell]')].map((x) => x.dataset['cell'])).toEqual(['a1', 'a2']);
        expect(ov(f)!.querySelectorAll('.cluster .tab').length).toBe(2);
      });

      it('an agent asked for from elsewhere opens here; its workspace follows', async () => {
        setup(twoProjects);
        const f = await render();
        await settle(f);
        const c = f.componentInstance as any;
        toggle();
        await settle(f);
        c.focusAgent('b1');
        await settle(f);
        expect(ov(f)).toBeTruthy();
        expect([c.overview.panel(), c.workspace().id, c.selectedId()]).toEqual(['b1', 'w2', 'b1']);
      });

      describe('side panel', () => {
        const pick = async (f: any, name: string) => {
          for (const sel of ['.fold[aria-expanded="false"]', '.idle[aria-expanded="false"]']) {
            ov(f)!.querySelectorAll<HTMLElement>(sel).forEach((b) => b.click());
            await settle(f);
          }
          const row = [...ov(f)!.querySelectorAll<HTMLElement>('.tab-btn')].find((b) => b.querySelector('.name')?.textContent!.trim() === name)!;
          row.click();
          await settle(f);
        };
        const panel = (f: any) => ov(f)!.querySelector<HTMLElement>('hmx-overview-panel');
        /** Everything the backend was told about what is on screen, in order. */
        const told = (h: any) => {
          const calls: string[] = [];
          h.api.setFocusedAgent.mockImplementation(async (id: string | null) => void calls.push(`focus ${id}`));
          h.api.setOverlayOpen.mockImplementation(async (o: boolean) => void calls.push(o ? 'covered' : 'uncovered'));
          return calls;
        };
        async function open() {
          const h = setup(twoProjects);
          const calls = told(h);
          const f = await render();
          await settle(f);
          const pf = { setFocusedAgent: h.api.setFocusedAgent };
          clearPaneFocus(pf);
          claimPaneFocus(pf, 'a1');
          toggle();
          await settle(f);
          calls.length = 0;
          return { h, f, calls };
        }

        it('opening marks only the panel’s agent', async () => {
          const { f, calls } = await open();
          await pick(f, 'agent b');
          expect(panel(f)!.getAttribute('aria-label')).toBe('agent b');
          expect(calls).not.toContain('covered');
          expect(calls.slice(-2)).toEqual(['focus null', 'focus b1']);
        });

        it('Esc never closes Overview', async () => {
          const { f, calls } = await open();
          await pick(f, 'agent b');
          calls.length = 0;
          esc();
          panel(f)!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', code: 'Escape', bubbles: true, cancelable: true }));
          await settle(f);
          expect(panel(f)!.getAttribute('aria-label')).toBe('agent b');
          expect(calls).toEqual([]);
        });

        it('swapping agents never covers, and ends on the last one', async () => {
          const { f, calls } = await open();
          await pick(f, 'agent b');
          calls.length = 0;
          await pick(f, 'agent 2');
          expect(calls).toEqual(['focus null', 'focus a2']);
        });

        it('closing Overview with it open ends on the pane underneath', async () => {
          const { f, calls } = await open();
          await pick(f, 'agent b');
          calls.length = 0;
          toggle();
          await settle(f);
          expect(calls).toEqual(['covered', 'focus a1', 'uncovered']);
        });

        it('Settings over it covers it', async () => {
          const { f, calls } = await open();
          await pick(f, 'agent b');
          calls.length = 0;
          f.componentInstance.toggleSettings();
          await settle(f);
          expect(calls[0]).toBe('covered');
        });

        it('reads the alerts of the panel’s agent, and of no other', async () => {
          const { f } = await open();
          const read = vi.spyOn(TestBed.inject(NotificationCenter), 'markAgentRead');
          await pick(f, 'agent b');
          expect(read.mock.calls.map((c) => c[0])).toEqual(['b1']);
        });

        it('its agent is removed: another one takes its place', async () => {
          const { f } = await open();
          await pick(f, 'agent b');
          f.componentInstance.workspaces.update((l) => l.map((w) => ({ ...w, agents: w.agents.filter((a) => a.id !== 'b1') })));
          await settle(f);
          expect(panel(f)!.getAttribute('aria-label')).toBe('agent 2');
        });

        it('Open in workspace goes there', async () => {
          const { f } = await open();
          await pick(f, 'agent b');
          el(f).querySelector<HTMLElement>('.chrome .ov-jump')!.click();
          await settle(f);
          expect(ov(f)).toBeNull();
          expect((f.componentInstance as any).selectedId()).toBe('b1');
        });

        it('a subagent picked in the burners’ list opens in the panel; Esc goes list, subagent, and stays', async () => {
          const { f } = await open();
          const c = f.componentInstance as any;
          const s = { id: 's1', agentType: 'Explore', label: 'find it', startedMs: 1, running: true };
          c.store.patchAgent('b1', { subagents: [s] });
          await settle(f);
          c.openWork(c.store.agentById('b1'), 's1');
          await settle(f);
          expect(ov(f)).toBeTruthy();
          expect(panel(f)!.querySelector('hmx-subagent-panel')).toBeTruthy();
          const dots = ov(f)!.querySelector<HTMLElement>('hmx-burner-row button')!;
          dots.click();
          await settle(f);
          expect(el(f).querySelector('hmx-burner-list')).toBeTruthy();
          document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
          await settle(f);
          expect(el(f).querySelector('hmx-burner-list')).toBeNull();
          expect(panel(f)!.querySelector('hmx-subagent-panel')).toBeTruthy();
          esc();
          await settle(f);
          expect(panel(f)!.querySelector('hmx-subagent-panel')).toBeNull();
          esc();
          await settle(f);
          expect(ov(f)).toBeTruthy();
        });

        it('a file dropped on it is typed into its own terminal, not the one underneath', async () => {
          const { h, f } = await open();
          await pick(f, 'agent b');
          (h as any)['drop']({ type: 'drop', paths: ['/x/a.png'] });
          await settle(f);
          expect(h.api.writePane.mock.calls.map((c: unknown[]) => c[0])).toEqual(['b1']);
        });

        it('one terminal at a time: the pane underneath lets go of the one shown here', async () => {
          const { f } = await open();
          await pick(f, 'agent 1');
          expect(el(f).querySelectorAll('hmx-terminal-pane').length).toBe(1);
          expect(panel(f)!.querySelector('hmx-terminal-pane')).toBeTruthy();
          toggle();
          await settle(f);
          expect(el(f).querySelectorAll('hmx-terminal-pane').length).toBe(1);
        });

        it('opens on the agent the workspace was on', async () => {
          const { f } = await open();
          expect(panel(f)!.getAttribute('aria-label')).toBe('agent 1');
          await pick(f, 'agent b');
          toggle();
          await settle(f);
          (f.componentInstance as any).pickAgent('a2');
          toggle();
          await settle(f);
          expect(panel(f)!.getAttribute('aria-label')).toBe('agent 2');
        });

        it('⌘R restarts the agent shown here, not the one underneath', async () => {
          const { h, f } = await open();
          const restartAgent = ((h.api as any).restartAgent = vi.fn(async (id: string) => (f.componentInstance as any).store.agentById(id)));
          await pick(f, 'agent b');
          press({ code: 'KeyR', key: 'r', metaKey: true });
          await settle(f);
          expect(restartAgent.mock.calls.map((c) => c[0])).toEqual(['b1']);
          expect(ov(f)).toBeTruthy();
        });

        it('⌥⌘→ goes to the next teammate of the agent shown here', async () => {
          const { h, f } = await open();
          const focusTeammate = ((h.api as any).focusTeammate = vi.fn(async () => {}));
          await pick(f, 'agent b');
          (f.componentInstance as any).store.patchAgent('b1', { teammates: [{ paneId: '%9', name: 'm', status: 'running', done: false }] });
          await settle(f);
          press({ code: 'ArrowRight', key: 'ArrowRight', metaKey: true, altKey: true });
          await settle(f);
          expect(focusTeammate).toHaveBeenCalledWith('b1', '%9');
        });

        it('⌘F searches the terminal that has the keyboard, elsewhere the agents', async () => {
          const { f } = await open();
          await pick(f, 'agent b');
          const box = document.createElement('textarea');
          box.className = 'xterm-helper-textarea';
          panel(f)!.querySelector('hmx-agent-cell')!.append(box);
          box.focus();
          press({ code: 'KeyF', key: 'f', metaKey: true });
          await settle(f);
          expect(panel(f)!.querySelector('hmx-find-bar')).toBeTruthy();
          box.remove();
          (document.activeElement as HTMLElement).blur();
          press({ code: 'KeyF', key: 'f', metaKey: true });
          await settle(f);
          await new Promise((r) => setTimeout(r, 5));
          expect(document.activeElement?.getAttribute('aria-label')).toBe('Search agents');
        });

        it('⌘T opens the tab in the workspace of the agent shown here', async () => {
          const { h, f } = await open();
          const createAgent = ((h.api as any).createAgent = vi.fn(async () => ({ id: 'n', name: 'zsh', status: 'idle', kind: 'shell' })));
          await pick(f, 'agent b');
          press({ code: 'KeyT', key: 't', metaKey: true, shiftKey: true });
          await settle(f);
          expect(createAgent).toHaveBeenCalledWith('w2', undefined, 'shell');
          expect(panel(f)!.getAttribute('aria-label')).toBe('zsh');
        });

        it('collapsed, a tab is the workspace’s own, with its subagents’ dots and their list', async () => {
          const { f } = await open();
          const c = f.componentInstance as any;
          c.store.patchAgent('b1', { subagents: [{ id: 's1', agentType: 'Explore', label: 'find it', startedMs: 1, running: true }] });
          await settle(f);
          if (!ov(f)!.querySelector('hmx-overview-rail')) press({ code: 'Backslash', key: '\\', metaKey: true });
          await settle(f);
          const tab = ov(f)!.querySelector('hmx-overview-rail [data-agent="b1"]')!.closest('hmx-side-tab')!;
          expect(tab.querySelectorAll('hmx-burner-row .hmx-heat').length).toBe(1);
          tab.querySelector<HTMLElement>('hmx-burner-row button')!.click();
          await settle(f);
          expect(el(f).querySelector('hmx-burner-list')).toBeTruthy();
          press({ code: 'Backslash', key: '\\', metaKey: true });
          await settle(f);
          expect(ov(f)!.querySelector('hmx-overview-sidebar [data-agent="b1"]')!.closest('hmx-side-tab')).toBeTruthy();
          toggle();
          await settle(f);
          expect(el(f).querySelectorAll('nav.agent-side hmx-side-tab').length).toBeGreaterThan(0);
        });

        it('⌘O opens it in its workspace; elsewhere it is nobody’s', async () => {
          const { f } = await open();
          await pick(f, 'agent b');
          press({ code: 'KeyO', key: 'o', metaKey: true });
          await settle(f);
          expect(ov(f)).toBeNull();
          expect((f.componentInstance as any).selectedId()).toBe('b1');
          press({ code: 'KeyO', key: 'o', metaKey: true });
          await settle(f);
          expect((f.componentInstance as any).selectedId()).toBe('b1');
        });

      });

      describe('closing, renaming and ⌘ numbers', () => {
        const key = (code: string, over: object = {}) => press({ code, key: '', metaKey: true, ...over });
        const label = (f: any) => ov(f)!.querySelector('hmx-overview-panel')!.getAttribute('aria-label');
        async function open(state: StateDto = twoProjects, confirm = true) {
          const h = setup(state, {}, confirm);
          const f = await render();
          await settle(f);
          toggle();
          await settle(f);
          return { h, f, c: f.componentInstance as any };
        }

        it('⌘W removes the open agent after a confirm, and stays in Overview', async () => {
          const { h, f, c } = await open();
          c.overview.show('a1');
          await settle(f);
          key('KeyW');
          await settle(f);
          expect(menu.confirmRemove).toHaveBeenCalledWith(expect.objectContaining({ id: 'a1' }));
          expect(h.api.removeAgent).toHaveBeenCalledWith('a1');
          expect(ov(f)).toBeTruthy();
          expect(label(f)).toBe('agent 2');
        });

        it('cancelled, nothing changes; under Settings ⌘W does nothing', async () => {
          const { h, f, c } = await open(twoProjects, false);
          c.overview.show('b1');
          await settle(f);
          key('KeyW');
          await settle(f);
          expect(h.api.removeAgent).not.toHaveBeenCalled();
          expect(label(f)).toBe('agent b');
          c.toggleSettings();
          await settle(f);
          key('KeyW');
          await settle(f);
          expect(menu.confirmRemove).toHaveBeenCalledTimes(1);
        });

        it('right-click offers the tab’s menu, without the ones for its neighbours', async () => {
          const { h, f } = await open();
          ov(f)!.querySelector('.tab')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
          await settle(f);
          const call = (menu as any).show.mock.calls[0];
          expect(call[0].id).toBe('a1');
          expect(call[3]).toBeUndefined();
          menu.pick!('rename');
          await settle(f);
          const box = ov(f)!.querySelector<HTMLInputElement>('.tab input')!;
          box.value = 'New name';
          box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
          await settle(f);
          expect(h.api.renameAgent).toHaveBeenCalledWith('a1', 'New name');
        });

        it('Esc while renaming only ends that', async () => {
          const { f, c } = await open();
          c.editingId.set('a1');
          await settle(f);
          const box = ov(f)!.querySelector<HTMLInputElement>('.tab input')!;
          box.value = '';
          box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', code: 'Escape', bubbles: true, cancelable: true }));
          await settle(f);
          expect(c.editingId()).toBeNull();
          expect(ov(f)).toBeTruthy();
        });

        it('closing a teammate’s tab stops it, shows its lead and stays', async () => {
          const { h, f, c } = await open({ ...twoAgents, workspaces: [{ ...twoAgents.workspaces[0], agents: [{ id: 'c1', name: 'Claude', status: 'idle', kind: 'claude' }, { id: 's1', name: 'tests', status: 'idle', kind: 'claude', parentId: 'c1' }] }] } as any);
          c.openSubTabIds.set(new Set(['s1']));
          c.store.select('s1');
          c.overview.show('s1');
          await settle(f);
          key('KeyW');
          await settle(f);
          expect(h.api.closeTeammate).toHaveBeenCalledWith('s1');
          expect(h.api.removeAgent).not.toHaveBeenCalled();
          expect(ov(f)).toBeTruthy();
          expect(label(f)).toBe('Claude');
        });

        it('⌘2 and ⌥⌘2 pick in Overview', async () => {
          const { f, c } = await open();
          c.overview.show('a1');
          await settle(f);
          key('Digit2');
          await settle(f);
          expect(label(f)).toBe('agent 2');
          key('Digit2', { altKey: true });
          await settle(f);
          expect(label(f)).toBe('agent b');
          expect(ov(f)).toBeTruthy();
        });
      });

      it('the title bar starts beside its sidebar, and says whose agent is open', async () => {
        setup(twoProjects);
        const f = await render();
        await settle(f);
        const bar = () => el(f).querySelector<HTMLElement>('.chrome')!;
        expect(bar().style.left).toBe('0px');
        toggle();
        await settle(f);
        expect(bar().style.left).toBe('320px');
        (f.componentInstance as any).overview.show('b1');
        await settle(f);
        expect(bar().querySelector('.trigger .current')!.textContent).toBe('Other');
        expect(bar().querySelector('.side-title-name')!.textContent).toBe('agent b');
        f.componentInstance.toggleSettings();
        await settle(f);
        expect(bar().style.left).toBe('0px');
        expect(ov(f)!.querySelector<HTMLElement>('hmx-overview-sidebar')!.style.display).toBe('none');
      });

      it('⌘\\ collapses its own sidebar, ⌘F searches it', async () => {
        setup(twoAgents);
        const f = await render();
        document.body.appendChild(f.nativeElement);
        toggle();
        await settle(f);
        press({ code: 'Backslash', key: '\\', metaKey: true });
        await settle(f);
        expect(ov(f)!.querySelector('hmx-overview-sidebar')).toBeNull();
        expect(el(f).querySelector<HTMLElement>('.chrome')!.style.left).toBe('0px');
        expect(localStorage.getItem('hmux.sideRail')).toBeNull();
        press({ code: 'KeyF', key: 'f', metaKey: true });
        await settle(f);
        await new Promise((r) => setTimeout(r, 5));
        expect(document.activeElement).toBe(ov(f)!.querySelector('.find input'));
      });

      it('hides the sidebar', async () => {
        setup(twoAgents);
        const f = await render();
        await settle(f);
        expect(el(f).querySelector('.agent-side')).toBeTruthy();
        toggle();
        await settle(f);
        expect(el(f).querySelector('.agent-side')).toBeNull();
      });

      it('goes back to the board it was opened over', async () => {
        setup(twoAgents);
        const f = await render();
        f.componentInstance.toggleBoard();
        await settle(f);
        toggle();
        await settle(f);
        toggle();
        await settle(f);
        expect(ov(f)).toBeNull();
        expect(board(f)).toBeTruthy();
        esc();
        await settle(f);
        expect(board(f)).toBeNull();
      });

      it('opening anything else closes it', async () => {
        setup(twoProjects);
        const f = await render();
        await settle(f);
        const c = f.componentInstance as any;
        const ways: [string, () => void][] = [
          ['agent, by ⌘O', () => c.openInWorkspace('b1')],
          ['tab', () => c.pickAgent('a1')],
          ['workspace', () => c.pickWorkspace('w1')],
          ['board', () => c.toggleBoard()],
          ['files', () => c.openFiles()],
          ['ticket', () => c.openTicket('w1', 3)],
          ['git', () => (c.gitRepo.set(true), c.openGit())],
          ['git pane', () => (c.gitRepo.set(true), c.gitPaneOpen.set(false), c.toggleGitPane())],
        ];
        for (const [name, go] of ways) {
          c.overview.open();
          await settle(f);
          expect(ov(f), name).toBeTruthy();
          go();
          await settle(f);
          expect(ov(f), name).toBeNull();
        }
      });

      it('⌘B over it shows the board, also one that lies underneath', async () => {
        setup(twoAgents);
        const f = await render();
        f.componentInstance.toggleBoard();
        await settle(f);
        toggle();
        await settle(f);
        press({ code: 'KeyB', key: 'b', metaKey: true });
        await settle(f);
        expect(ov(f)).toBeNull();
        expect(board(f)).toBeTruthy();
      });

      it('⌘W and ⌘R leave the tab underneath alone', async () => {
        const h = setup(twoAgents);
        const f = await render();
        toggle();
        await settle(f);
        (f.componentInstance as any).overview.show('a2');
        await settle(f);
        press({ code: 'KeyW', key: 'w', metaKey: true });
        press({ code: 'KeyR', key: 'r', metaKey: true });
        await settle(f);
        expect(h.api.removeAgent).not.toHaveBeenCalledWith('a1');
        expect(h.api.restartAgent).not.toHaveBeenCalledWith('a1');
      });

      it('Esc belongs to ⌘K, Settings and a typed filter first', async () => {
        setup(twoAgents);
        const f = await render();
        toggle();
        await settle(f);
        f.componentInstance.togglePalette();
        await settle(f);
        esc();
        await settle(f);
        expect(ov(f)).toBeTruthy();
        f.componentInstance.closePalette();
        f.componentInstance.toggleSettings();
        await settle(f);
        esc();
        await settle(f);
        expect(f.componentInstance.settingsOpen()).toBe(false);
        expect(ov(f)).toBeTruthy();
        const box = el(f).querySelector<HTMLInputElement>('hmx-overview input')!;
        document.body.appendChild(f.nativeElement);
        box.focus();
        box.value = 'x';
        box.dispatchEvent(new Event('input'));
        await settle(f);
        const key = () => box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
        key();
        await settle(f);
        expect(box.value).toBe('');
        expect(ov(f)).toBeTruthy();
        key();
        await settle(f);
        expect(ov(f)).toBeTruthy();
      });
    });

    describe('usage history', () => {
      const openCard = async (f: any, h: any) => {
        h['usage']({ fiveHour: { pct: 26, resetsAt: null }, sevenDay: { pct: 71, resetsAt: null }, observedMs: Date.now() });
        await settle(f);
        el(f).querySelector<HTMLButtonElement>('hmx-usage-meter .pill')!.click();
        await settle(f);
      };

      it('History link opens the overlay and Escape closes it', async () => {
        const h = setup(twoAgents, { getUsageHistory: vi.fn(async () => ({ nowMs: 1, recording: false, recordingSinceMs: null, thisWeek: null, lastWeek: null, verdict: { kind: 'notEnoughData' }, fiveHourPct: null })) });
        const f = await render();
        await openCard(f, h);
        el(f).querySelector<HTMLElement>('hmx-usage-meter .row[data-key="week"]')!.click();
        await settle(f);
        expect(el(f).querySelector('hmx-usage-history')).toBeTruthy();
        expect(el(f).querySelector('[data-under]')!.hasAttribute('inert')).toBe(true);
        const ev = press({ key: 'Escape', code: 'Escape' });
        await settle(f);
        expect(ev.defaultPrevented).toBe(true);
        expect(el(f).querySelector('hmx-usage-history')).toBeNull();
        expect(el(f).querySelector('[data-under]')!.hasAttribute('inert')).toBe(false);
        f.destroy();
      });

      it('reports overlay open while shown', async () => {
        const setOverlayOpen = vi.fn(async () => {});
        setup(twoAgents, { setOverlayOpen, getUsageHistory: vi.fn(async () => ({ recording: false })) });
        const f = await render();
        const c = f.componentInstance as any;
        setOverlayOpen.mockClear();
        c.openUsageHistory();
        await settle(f);
        expect(setOverlayOpen).toHaveBeenLastCalledWith(true);
        c.closeUsageHistory();
        await settle(f);
        expect(setOverlayOpen).toHaveBeenLastCalledWith(false);
        f.destroy();
      });

      it('command palette has a "Usage history" entry that opens it', async () => {
        setup(twoAgents, { getUsageHistory: vi.fn(async () => ({ recording: false })) });
        const f = await render();
        const item = f.componentInstance.paletteItems().find((i) => i.id === 'usage-history')!;
        expect(item.label).toBe('Usage history');
        item.run();
        await settle(f);
        expect(el(f).querySelector('hmx-usage-history')).toBeTruthy();
        f.destroy();
      });

      it('entry points are absent when the usage meter is off', async () => {
        const off = { claudeArgs: '', banners: true, sound: true, fontSize: 13, hmuxStatusline: false, usageMeter: false, usageBackground: true, usagePollMins: 1, theme: 'dark' };
        setup(twoAgents, { getSettings: async () => off });
        const f = await render();
        expect(f.componentInstance.paletteItems().some((i) => i.id === 'usage-history')).toBe(false);
        (f.componentInstance as any).openUsageHistory();
        await settle(f);
        expect(el(f).querySelector('hmx-usage-history')).toBeNull();
        expect(el(f).querySelector('hmx-usage-meter')).toBeNull();
        f.destroy();
      });

      it('turning the meter off closes an open history view', async () => {
        const h = setup(twoAgents, { getUsageHistory: vi.fn(async () => ({ recording: false })) });
        const f = await render();
        (f.componentInstance as any).openUsageHistory();
        await settle(f);
        expect(el(f).querySelector('hmx-usage-history')).toBeTruthy();
        f.componentInstance.settings.set({ ...f.componentInstance.settings(), usageMeter: false });
        await settle(f);
        expect(el(f).querySelector('hmx-usage-history')).toBeNull();
        void h;
        f.destroy();
      });
    });

    describe('home workspace', () => {
      const homeState: StateDto = { ...twoAgents, workspaces: twoAgents.workspaces.map((w) => ({ ...w, isHome: true })) };

      it('hides_the_board_button_and_palette_entry_on_home', async () => {
        setup(homeState);
        const f = await render();
        expect(btn(f)).toBeNull();
        expect(f.componentInstance.paletteItems().some((i) => i.id === 'board')).toBe(false);
      });

      it('cmd_b_does_nothing_on_home', async () => {
        setup(homeState);
        const f = await render();
        const ev = press({ code: 'KeyB', key: 'b', metaKey: true });
        await settle(f);
        expect(f.componentInstance.boardOpen()).toBe(false);
        expect(board(f)).toBeNull();
        expect(ev).toBeTruthy();
      });

      it('shows_the_board_button_on_a_normal_project', async () => {
        setup(twoAgents);
        const f = await render();
        expect(btn(f)).toBeTruthy();
        expect(f.componentInstance.paletteItems().some((i) => i.id === 'board')).toBe(true);
      });

      it('switching_to_home_closes_an_open_board', async () => {
        setup({ ...twoAgents, workspaces: [{ ...twoAgents.workspaces[0], isHome: true, id: 'h', agents: [] }, ...twoAgents.workspaces] });
        const f = await render();
        f.componentInstance.switchWorkspace(twoAgents.workspaces[0].id);
        await settle(f);
        btn(f).click();
        await settle(f);
        expect(f.componentInstance.boardOpen()).toBe(true);
        f.componentInstance.switchWorkspace('h');
        await settle(f);
        expect(f.componentInstance.boardOpen()).toBe(false);
        expect(btn(f)).toBeNull();
      });
    });

    it('board open keeps panes mounted', async () => {
      setup(twoAgents);
      const f = await render();
      const stub = () => f.debugElement.query((d) => d.name === 'hmx-terminal-pane')!.componentInstance as StubPane;
      const before = stub();
      btn(f).click();
      await settle(f);
      expect(board(f)).toBeTruthy();
      expect(stub()).toBe(before);
      tabsBtn(f).click();
      await settle(f);
      expect(stub()).toBe(before);
    });

    it('no sidebar tab shows as selected while the board is open', async () => {
      setup(twoAgents);
      const f = await render();
      expect(el(f).querySelector('.selected')).toBeTruthy();
      btn(f).click();
      await settle(f);
      expect(el(f).querySelector('.selected')).toBeNull();
      tabsBtn(f).click();
      await settle(f);
      expect(el(f).querySelector('.selected')).toBeTruthy();
    });

    it('opening board moves focus and makes panes inert', async () => {
      setup(twoAgents);
      const f = await render();
      const under = () => el(f).querySelector('main [data-under]')!;
      expect(under().hasAttribute('inert')).toBe(false);
      btn(f).click();
      await settle(f);
      expect(under().hasAttribute('inert')).toBe(true);
      expect(under().querySelector('hmx-terminal-pane')).toBeTruthy();
      tabsBtn(f).click();
      await settle(f);
      expect(under().hasAttribute('inert')).toBe(false);
    });

    it('file drop while board open only reaches the board', async () => {
      const h = setup(twoAgents);
      const f = await render();
      btn(f).click();
      await settle(f);
      h['drop']({ type: 'drop', paths: ['/x/a.png'] });
      await settle(f);
      expect(h.api.writePane).not.toHaveBeenCalled();
      tabsBtn(f).click();
      await settle(f);
      h['drop']({ type: 'drop', paths: ['/x/a.png'] });
      await settle(f);
      expect(h.api.writePane).toHaveBeenCalledTimes(1);
    });

    it('board_button_replaces_the_tab_area_and_toggles', async () => {
      setup(twoAgents);
      const f = await render();
      expect(board(f)).toBeNull();
      btn(f).click();
      await settle(f);
      expect(board(f)).toBeTruthy();
      expect(btn(f).classList).toContain('active');
      tabsBtn(f).click();
      await settle(f);
      expect(board(f)).toBeNull();
      expect(el(f).querySelector('main hmx-terminal-pane')).toBeTruthy();
    });

    it('board icon sits next to settings and toggles board', async () => {
      setup(twoAgents);
      const f = await render();
      expect(el(f).querySelector('.chrome .view-switch')).toBeNull();
      const gear = el(f).querySelector<HTMLButtonElement>('.chrome button.settings')!;
      expect(btn(f).classList).toContain('icon-btn');
      expect(btn(f).nextElementSibling).toBe(gear);
      expect(btn(f).title).toBe('Board (⌘B)');
      expect(btn(f).getAttribute('aria-pressed')).toBe('false');
      btn(f).click();
      await settle(f);
      expect(board(f)).toBeTruthy();
      expect(btn(f).getAttribute('aria-pressed')).toBe('true');
      btn(f).click();
      await settle(f);
      expect(board(f)).toBeNull();
      expect(btn(f).getAttribute('aria-pressed')).toBe('false');
    });

    it('the board passes its project name', async () => {
      setup(twoAgents);
      const f = await render();
      btn(f).click();
      await settle(f);
      const stub = f.debugElement.query((d) => d.name === 'hmx-board').componentInstance as StubBoard;
      expect(stub.workspaceName()).toBe(f.componentInstance.workspace()!.name);
    });

    it('the board gets each agent status-change time so ticket timers match the tabs', async () => {
      setup({
        workspaces: [{ groups: [],
          id: 'w1', name: 'Scran', path: '/x',
          agents: [
            { id: 'a1', name: 'agent 1', status: 'running', statusChangedMs: 1_000 },
            { id: 'a2', name: 'agent 2', status: 'needs_you' },
          ],
        }],
      });
      const f = await render();
      btn(f).click();
      await settle(f);
      const stub = f.debugElement.query((d) => d.name === 'hmx-board').componentInstance as StubBoard;
      expect(stub.agentSince()).toEqual({ a1: 1_000 });
    });

    it('cmd_f_finds_in_the_pane_but_not_under_the_board', async () => {
      setup(twoAgents);
      const f = await render();
      const bar = () => (f.nativeElement as HTMLElement).querySelector('hmx-find-bar');
      press({ code: 'KeyB', metaKey: true });
      await settle(f);
      expect(press({ code: 'KeyF', metaKey: true }).defaultPrevented).toBe(false);
      await settle(f);
      expect(bar()).toBeNull();
      press({ code: 'KeyB', metaKey: true });
      await settle(f);
      expect(press({ code: 'KeyF', metaKey: true }).defaultPrevented).toBe(true);
      await settle(f);
      expect(bar()).toBeTruthy();
      // The field leaves tab shortcuts to the app.
      document.body.appendChild(f.nativeElement);
      bar()!.querySelector('input')!.focus();
      press({ code: 'Digit2', metaKey: true });
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('a2');
      expect(bar()).toBeNull();
    });

    it('cmd_b_toggles_and_escape_closes', async () => {
      setup(twoAgents);
      const f = await render();
      press({ code: 'KeyB', metaKey: true });
      await settle(f);
      expect(board(f)).toBeTruthy();
      press({ code: 'KeyB', metaKey: true });
      await settle(f);
      expect(board(f)).toBeNull();
      press({ code: 'KeyB', metaKey: true });
      await settle(f);
      press({ key: 'Escape', code: 'Escape' });
      await settle(f);
      expect(board(f)).toBeNull();
    });

    it('picking_a_tab_returns_to_the_tabs', async () => {
      setup(twoAgents);
      const f = await render();
      btn(f).click();
      await settle(f);
      rows(f)[1].click();
      await settle(f);
      expect(board(f)).toBeNull();
    });

    it('plus_opens_the_blank_ticket', async () => {
      setup(twoAgents, {
        boardState: vi.fn(async () => ({ isGit: true, columns: ['Backlog', 'In Progress', 'Review', 'Done'], tickets: [], running: 0, maxConcurrent: 2 })),
        boardConfigGet: vi.fn(async () => ({ effective: {}, overridden: [] })),
        onBoardChanged: vi.fn(async () => () => {}),
      });
      TestBed.overrideComponent(AppComponent, { remove: { imports: [StubBoard] }, add: { imports: [BoardComponent] } });
      const f = await render();
      document.body.appendChild(f.nativeElement);
      btn(f).click();
      // The board is loaded when it is first opened.
      await vi.waitFor(async () => {
        await settle(f);
        expect(el(f).querySelector('.new-btn')).toBeTruthy();
      });
      el(f).querySelector<HTMLButtonElement>('.new-btn')!.click();
      await settle(f);
      expect(f.componentInstance.ticketTabOpen()).toBe(0);
      expect(el(f).querySelector('hmx-command-palette')).toBeNull();
    });

    it('esc_leaves_the_board_open_while_the_schedules_list_is', async () => {
      setup(twoAgents);
      const f = await render();
      document.body.appendChild(f.nativeElement);
      btn(f).click();
      await settle(f);
      const list = document.body.appendChild(document.createElement('hmx-schedules-menu'));
      const esc = () => document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
      esc();
      await settle(f);
      expect(board(f)).not.toBeNull();
      list.remove();
      esc();
      await settle(f);
      expect(board(f)).toBeNull();
    });

    it('esc_leaves_the_board_open_while_the_schedule_form_is', async () => {
      setup(twoAgents);
      const f = await render();
      document.body.appendChild(f.nativeElement);
      btn(f).click();
      await settle(f);
      const form = document.body.appendChild(document.createElement('hmx-schedule-dialog'));
      const esc = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
      document.body.dispatchEvent(esc);
      await settle(f);
      expect(board(f)).not.toBeNull();
      expect(esc.defaultPrevented).toBe(false);
      form.remove();
    });

    it('app_shortcuts_do_nothing_while_the_schedule_form_is_open', async () => {
      setup(twoAgents);
      const f = await render();
      document.body.appendChild(f.nativeElement);
      btn(f).click();
      await settle(f);
      const form = document.body.appendChild(document.createElement('hmx-schedule-dialog'));
      const c = f.componentInstance as any;
      const tabs = () => c.workspace().agents.length;
      const before = { ws: c.workspace().id, tabs: tabs() };
      const keys: KeyboardEventInit[] = [
        { code: 'KeyK' }, { code: 'KeyB' }, { code: 'KeyG' }, { code: 'Comma' },
        { code: 'Digit2', altKey: true }, { code: 'Digit2' }, { code: 'KeyT' }, { code: 'KeyW' },
      ];
      for (const key of keys) {
        // Taken, so the window's own ⌘W does not get it either.
        expect(press({ metaKey: true, ...key }).defaultPrevented).toBe(true);
        await settle(f);
      }
      expect(board(f)).not.toBeNull();
      expect(c.paletteOpen()).toBe(false);
      expect(c.settingsOpen()).toBe(false);
      expect({ ws: c.workspace().id, tabs: tabs() }).toEqual(before);
      // Copy, paste and the rest are not app shortcuts.
      expect(press({ metaKey: true, code: 'KeyV' }).defaultPrevented).toBe(false);
      form.remove();
      press({ metaKey: true, code: 'KeyB' });
      await settle(f);
      expect(board(f)).toBeNull();
    });

    it('board_errors_show_as_a_toast', async () => {
      setup(twoAgents);
      const f = await render();
      btn(f).click();
      await settle(f);
      const b = f.debugElement.query((d) => d.name === 'hmx-board').componentInstance as StubBoard;
      b.notify.emit('T-1 cannot move');
      await settle(f);
      expect(el(f).querySelector('.toast')?.textContent).toContain('T-1 cannot move');
    });
  });

  describe('settings', () => {
    const el = (f: any) => f.nativeElement as HTMLElement;
    const gear = (f: any) => el(f).querySelector<HTMLButtonElement>('.chrome button.settings')!;
    const panel = (f: any) => el(f).querySelector('hmx-settings-panel');
    const pane = (f: any) => el(f).querySelector('main hmx-terminal-pane');
    const press = (init: KeyboardEventInit, target: EventTarget = document.body) => {
      const ev = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init });
      target.dispatchEvent(ev);
      return ev;
    };

    it('gear_opens_settings_as_a_modal_over_the_pane_and_toggles', async () => {
      setup(twoAgents);
      const f = await render();
      const stub = () => f.debugElement.query((d) => d.name === 'hmx-terminal-pane')!.componentInstance as StubPane;
      const before = stub();
      gear(f).click();
      await settle(f);
      expect(panel(f)).toBeTruthy();
      expect(panel(f)!.querySelector('[role=dialog][aria-modal=true]')).toBeTruthy();
      expect(el(f).querySelector('main [data-under]')!.hasAttribute('inert')).toBe(true);
      // The pane stays mounted (same instance) behind it; the tab stays active.
      expect(stub()).toBe(before);
      expect(rows(f)[0].classList).toContain('selected');
      expect(el(f).querySelectorAll('[role="tab"][aria-selected="true"]').length).toBe(1);
      expect(gear(f).classList).toContain('active');
      gear(f).click();
      await settle(f);
      expect(panel(f)).toBeNull();
      expect(el(f).querySelector('main [data-under]')!.hasAttribute('inert')).toBe(false);
      expect(stub()).toBe(before);
      // Closing hands focus back to the terminal.
      expect(before.focus).toHaveBeenCalled();
    });

    it('escape_with_settings_over_the_board_closes_only_the_modal', async () => {
      setup(twoAgents);
      const f = await render();
      el(f).querySelector<HTMLButtonElement>('.chrome button.board-btn')!.click();
      await settle(f);
      gear(f).click();
      await settle(f);
      press({ key: 'Escape', code: 'Escape' });
      await settle(f);
      expect(panel(f)).toBeNull();
      expect(el(f).querySelector('main hmx-board')).toBeTruthy();
      f.destroy();
    });

    it('cmd_comma_toggles_settings_even_while_typing', async () => {
      setup(twoAgents);
      const f = await render();
      const ev = press({ code: 'Comma', metaKey: true });
      await settle(f);
      expect(ev.defaultPrevented).toBe(true);
      expect(panel(f)).toBeTruthy();
      Array.from(el(f).querySelectorAll<HTMLButtonElement>('.nav-item')).find((b) => b.textContent!.includes('Agents'))!.click();
      await settle(f);
      el(f).querySelector<HTMLButtonElement>('[data-agent="claude"] button.hmx-set-open')!.click();
      await settle(f);
      const flags = el(f).querySelector<HTMLInputElement>('input.flags')!;
      flags.focus();
      press({ code: 'Comma', metaKey: true }, flags);
      await settle(f);
      expect(panel(f)).toBeNull();
      f.destroy();
    });

    it('escape_closes_settings', async () => {
      setup(twoAgents);
      const f = await render();
      gear(f).click();
      await settle(f);
      Array.from(el(f).querySelectorAll<HTMLButtonElement>('.nav-item')).find((b) => b.textContent!.includes('Agents'))!.click();
      await settle(f);
      el(f).querySelector<HTMLButtonElement>('[data-agent="claude"] button.hmx-set-open')!.click();
      await settle(f);
      const flags = el(f).querySelector<HTMLInputElement>('input.flags')!;
      flags.focus();
      press({ key: 'Escape', code: 'Escape' }, flags);
      await settle(f);
      expect(panel(f)).toBeNull();
      // Esc with settings closed does nothing special.
      const ev = press({ key: 'Escape', code: 'Escape' });
      expect(ev.defaultPrevented).toBe(false);
      f.destroy();
    });

    it('selecting_an_agent_or_workspace_closes_settings', async () => {
      setup(twoAgents);
      const f = await render();
      gear(f).click();
      await settle(f);
      rows(f)[1].click();
      await settle(f);
      expect(panel(f)).toBeNull();
      expect(f.componentInstance.selectedId()).toBe('a2');
      gear(f).click();
      await settle(f);
      // Even the project already shown.
      await pickProject(f, 0);
      expect(panel(f)).toBeNull();
      gear(f).click();
      await settle(f);
      press({ code: 'Digit1', metaKey: true });
      await settle(f);
      expect(panel(f)).toBeNull();
      expect(f.componentInstance.selectedId()).toBe('a1');
      f.destroy();
    });

    it('usage_meter_hidden_without_data_then_follows_fetch_and_events', async () => {
      const h = setup(twoAgents);
      const f = await render();
      const meter = () => el(f).querySelector<HTMLElement>('hmx-usage-meter')!;
      expect(meter().classList).toContain('hidden');
      expect(meter().querySelector('.pill')).toBeNull();
      // Sits just left of the ⌘K button.
      expect(meter().nextElementSibling?.classList).toContain('palette-btn');
      const now = Date.now();
      h['usage']({ fiveHour: { pct: 26, resetsAt: null }, sevenDay: { pct: 71, resetsAt: null }, observedMs: now });
      await settle(f);
      expect(meter().classList).not.toContain('hidden');
      expect(Array.from(meter().querySelectorAll('.pct')).map((e) => e.textContent)).toEqual(['26%', '71%']);
      f.destroy();
    });

    it('usage_meter_is_removed_when_the_setting_is_off_and_back_when_on', async () => {
      const h = setup(twoAgents, {
        getUsage: async () => ({ fiveHour: { pct: 40, resetsAt: null }, sevenDay: null, observedMs: Date.now(), source: 'statusline' }),
      });
      const f = await render();
      expect(el(f).querySelector('hmx-usage-meter')).not.toBeNull();
      const base = { claudeArgs: '', banners: true, sound: true, fontSize: 13, hmuxStatusline: false, usageBackground: true, usagePollMins: 1 };
      h['settings']({ ...base, usageMeter: false });
      await settle(f);
      expect(el(f).querySelector('hmx-usage-meter')).toBeNull();
      h['settings']({ ...base, usageMeter: true });
      await settle(f);
      expect(el(f).querySelector('hmx-usage-meter')).not.toBeNull();
      f.destroy();
    });

    it('usage_meter_uses_fetched_usage_on_start', async () => {
      setup(twoAgents, {
        getUsage: async () => ({ fiveHour: { pct: 40, resetsAt: null }, sevenDay: null, observedMs: Date.now() }),
      });
      const f = await render();
      expect(Array.from(el(f).querySelectorAll('hmx-usage-meter .pct')).map((e) => e.textContent)).toEqual(['40%']);
      f.destroy();
    });

    it('font_size_sets_text_scale_on_the_document_root', async () => {
      const h = setup(twoAgents, {
        getSettings: async () => ({ claudeArgs: '', banners: true, sound: true, fontSize: 15, hmuxStatusline: false, usageMeter: true, usageBackground: true, usagePollMins: 1, theme: 'dark' }),
      });
      const f = await render();
      const scale = () => Number(document.documentElement.style.getPropertyValue('--text-scale'));
      expect(scale()).toBeCloseTo(15 / 12, 4);
      h['settings']({ claudeArgs: '', banners: true, sound: true, fontSize: 13, hmuxStatusline: false, usageMeter: true, usageBackground: true, usagePollMins: 1, theme: 'dark' });
      await settle(f);
      expect(scale()).toBeCloseTo(13 / 12, 4);
      f.destroy();
    });

    it('passes_font_size_to_the_pane_and_follows_saves_and_events', async () => {
      const h = setup(twoAgents, {
        getSettings: async () => ({ claudeArgs: '', banners: true, sound: true, fontSize: 15, hmuxStatusline: false, usageMeter: true, usageBackground: true, usagePollMins: 1, theme: 'dark' }),
      });
      const f = await render();
      const size = () => f.debugElement.query((d) => d.name === 'hmx-terminal-pane')!.componentInstance.fontSize();
      expect(size()).toBe(15);
      h['settings']({ claudeArgs: '', banners: true, sound: true, fontSize: 17, hmuxStatusline: false, usageMeter: true, usageBackground: true, usagePollMins: 1, theme: 'dark' });
      await settle(f);
      expect(size()).toBe(17);
      gear(f).click();
      await settle(f);
      Array.from(el(f).querySelectorAll<HTMLButtonElement>('.nav-item')).find((b) => b.textContent!.includes('Appearance'))!.click();
      await settle(f);
      el(f).querySelector<HTMLButtonElement>('button[aria-label="Increase font size"]')!.click();
      await settle(f);
      expect(h.api.updateSettings).toHaveBeenCalledWith({ claudeArgs: '', banners: true, sound: true, fontSize: 18, hmuxStatusline: false, usageMeter: true, usageBackground: true, usagePollMins: 1, theme: 'dark' });
      gear(f).click();
      await settle(f);
      expect(size()).toBe(18);
    });
  });

  describe('theme', () => {
    const S = (theme: string) => ({ claudeArgs: '', banners: true, sound: true, fontSize: 13, hmuxStatusline: false, usageMeter: true, usageBackground: true, usagePollMins: 1, theme });
    const el = (f: any) => f.nativeElement as HTMLElement;
    const gear = (f: any) => el(f).querySelector<HTMLButtonElement>('.chrome button.settings')!;
    const dataTheme = () => document.documentElement.dataset['theme'];
    const paneTheme = (f: any) => f.debugElement.query((d: any) => d.name === 'hmx-terminal-pane')!.componentInstance.theme();
    afterEach(() => {
      localStorage.removeItem('hmux.theme');
      localStorage.removeItem('hmux.themePair');
      delete document.documentElement.dataset['theme'];
      vi.unstubAllGlobals();
    });

    it('settings theme overrides the stored mirror, and a settings-changed event flips it', async () => {
      localStorage.setItem('hmux.theme', 'nord');
      const h = setup(twoAgents, { getSettings: async () => S('light') });
      const f = await render();
      expect(dataTheme()).toBe('light');
      expect(localStorage.getItem('hmux.theme')).toBe('light');
      expect(paneTheme(f)).toBe('light');
      h['settings'](S('dark'));
      await settle(f);
      expect(dataTheme()).toBe('dark');
      expect(localStorage.getItem('hmux.theme')).toBe('dark');
      expect(paneTheme(f)).toBe('dark');
      f.destroy();
    });

    it('system follows matchMedia live, keeps the saved value, and tells the backend', async () => {
      let on: ((e: { matches: boolean }) => void) | undefined;
      let dark = true;
      vi.stubGlobal('matchMedia', (q: string) => ({
        matches: dark, media: q,
        addEventListener: (_: string, cb: (e: { matches: boolean }) => void) => (on = cb),
        removeEventListener: () => {},
      }));
      const h = setup(twoAgents, { getSettings: async () => S('system') });
      const f = await render();
      expect(dataTheme()).toBe('dark');
      expect(localStorage.getItem('hmux.theme')).toBe('system');
      expect(h.api.setSystemDark).toHaveBeenLastCalledWith(true);
      dark = false;
      on!({ matches: false });
      await settle(f);
      expect(dataTheme()).toBe('light');
      expect(paneTheme(f)).toBe('light');
      expect(localStorage.getItem('hmux.theme')).toBe('system');
      expect(h.api.setSystemDark).toHaveBeenLastCalledWith(false);
      f.destroy();
    });

    it('system resolves through the saved dark/light pair and mirrors it', async () => {
      let dark = true;
      let on: ((e: { matches: boolean }) => void) | undefined;
      vi.stubGlobal('matchMedia', (q: string) => ({
        matches: dark, media: q,
        addEventListener: (_: string, cb: (e: { matches: boolean }) => void) => (on = cb),
        removeEventListener: () => {},
      }));
      setup(twoAgents, { getSettings: async () => ({ ...S('system'), themeDark: 'mocha', themeLight: 'latte' }) });
      const f = await render();
      expect(dataTheme()).toBe('mocha');
      expect(paneTheme(f)).toBe('mocha');
      expect(JSON.parse(localStorage.getItem('hmux.themePair')!)).toEqual({ dark: 'mocha', light: 'latte' });
      dark = false;
      on!({ matches: false });
      await settle(f);
      expect(dataTheme()).toBe('latte');
      f.destroy();
    });

    it('a hover preview does not survive closing Settings', async () => {
      setup(twoAgents, { getSettings: async () => S('dark') });
      const f = await render();
      const openAppearance = async () => {
        gear(f).click();
        await settle(f);
        Array.from(el(f).querySelectorAll<HTMLButtonElement>('.nav-item')).find((b) => b.textContent!.includes('Appearance'))!.click();
        await settle(f);
      };
      await openAppearance();
      el(f).querySelector<HTMLButtonElement>('hmx-theme-picker [role=radio][data-id="gruvbox"]')!.dispatchEvent(new MouseEvent('mouseenter'));
      await settle(f);
      expect(dataTheme()).toBe('gruvbox');
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
      await settle(f);
      expect(el(f).querySelector('hmx-settings-panel')).toBeNull();
      expect(dataTheme()).toBe('dark');
      gear(f).click();
      await settle(f);
      expect(dataTheme()).toBe('dark');
      f.destroy();
    });

    it('a previewed theme applies to the window and terminals without saving; closing restores the saved one', async () => {
      const h = setup(twoAgents, { getSettings: async () => S('dark') });
      const f = await render();
      gear(f).click();
      await settle(f);
      Array.from(el(f).querySelectorAll<HTMLButtonElement>('.nav-item')).find((b) => b.textContent!.includes('Appearance'))!.click();
      await settle(f);
      const card = (id: string) => el(f).querySelector<HTMLButtonElement>(`hmx-theme-picker [role=radio][data-id="${id}"]`)!;
      card('gruvbox').dispatchEvent(new MouseEvent('mouseenter'));
      await settle(f);
      expect(dataTheme()).toBe('gruvbox');
      expect(paneTheme(f)).toBe('gruvbox');
      expect(localStorage.getItem('hmux.theme')).toBe('dark');
      expect(h.api.updateSettings).not.toHaveBeenCalled();
      card('dark').focus();
      await settle(f);
      card('dark').dispatchEvent(new KeyboardEvent('keydown', { key: 'End', bubbles: true, cancelable: true }));
      await settle(f);
      expect(dataTheme()).toBe('solarized-light');
      (document.activeElement as HTMLElement).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
      await settle(f);
      expect(dataTheme()).toBe('dark');
      expect(el(f).querySelector('hmx-settings-panel')).not.toBeNull();
      f.destroy();
    });
  });

  it('lists_agents_as_tabs_with_status', async () => {
    setup(twoAgents);
    const f = await render();
    const el = f.nativeElement as HTMLElement;
    const tabs = rows(f);
    expect(tabs.length).toBe(2);
    expect(el.querySelector('.agent-side [role="tablist"]')).toBeTruthy();
    expect(tabs[0].textContent).toContain('Running');
    expect(tabs[1].textContent).toContain('Needs you');
    expect(tabs[0].title).toBe('agent 1 — Running · ⌘1');
    expect(tabs[1].title).toBe('agent 2 — Needs you · ⌘2');
    expect(tabs[0].querySelector('.dot')?.classList).toContain('throb');
    expect(tabs[1].querySelector('.dot')?.getAttribute('data-dot')).toBe('needs_you');
    expect(tabs[1].querySelector('.pill')?.textContent).toBe('!');
    // Tabs are not window-drag regions (clicks must reach them).
    expect(tabs[0].hasAttribute('data-tauri-drag-region')).toBe(false);
    expect(tabs[0].querySelector('[data-tauri-drag-region]')).toBeNull();
    expect(el.querySelector('.chrome')?.hasAttribute('data-tauri-drag-region')).toBe(true);
  });

  it('active_tab_follows_selection', async () => {
    setup(twoAgents);
    const f = await render();
    const btns = () => rows(f).map((t) => t.querySelector('[role="tab"]')!.getAttribute('aria-selected'));
    expect(rows(f)[0].classList).toContain('selected');
    expect(btns()).toEqual(['true', 'false']);
    rows(f)[1].click();
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('a2');
    expect(rows(f)[1].classList).toContain('selected');
    expect(rows(f)[0].classList).not.toContain('selected');
    expect(btns()).toEqual(['false', 'true']);
  });

  it('tab_button_click_selects_agent', async () => {
    setup(twoAgents);
    const f = await render();
    rows(f)[1].querySelector<HTMLButtonElement>('[role="tab"]')!.click();
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('a2');
    expect((f.nativeElement as HTMLElement).querySelector('.status-line')?.textContent).toContain('Needs you');
  });

  it('double_click_tab_renames_inline', async () => {
    const h = setup(twoAgents);
    const f = await render();
    rows(f)[1].dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    await settle(f);
    const input = renameInput(f);
    expect(rows(f)[1].contains(input)).toBe(true);
    expect(input.value).toBe('agent 2');
    expect(document.activeElement).toBe(input);
    input.value = 'reviewer';
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
    await settle(f);
    expect(h.api.renameAgent).toHaveBeenCalledWith('a2', 'reviewer');
    expect(rows(f)[1].textContent).toContain('reviewer');
    // Esc cancels.
    rows(f)[0].dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    await settle(f);
    renameInput(f).value = 'nope';
    renameInput(f).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await settle(f);
    expect(h.api.renameAgent).toHaveBeenCalledTimes(1);
    expect(rows(f)[0].textContent).toContain('agent 1');
  });

  it('close_button_removes_after_confirm', async () => {
    const h = setup(twoAgents);
    const f = await render();
    rows(f)[0].querySelector<HTMLButtonElement>('button.close')!.click();
    await settle(f);
    expect(menu.confirmRemove).toHaveBeenCalledWith(expect.objectContaining({ id: 'a1' }));
    expect(h.api.removeAgent).toHaveBeenCalledWith('a1');
    expect(rows(f).length).toBe(1);
    expect(f.componentInstance.selectedId()).toBe('a2');
  });

  it('close_button_cancelled_keeps_tab_and_selection', async () => {
    const h = setup(twoAgents, {}, false);
    const f = await render();
    rows(f)[1].querySelector<HTMLButtonElement>('button.close')!.click();
    await settle(f);
    expect(menu.confirmRemove).toHaveBeenCalled();
    expect(h.api.removeAgent).not.toHaveBeenCalled();
    expect(rows(f).length).toBe(2);
    // The × does not select the tab it sits on.
    expect(f.componentInstance.selectedId()).toBe('a1');
  });

  describe('agent kinds', () => {
    const mixed: StateDto = {
      workspaces: [
        { groups: [],
          id: 'w1',
          name: 'Remux',
          path: '/Users/me/Developer/Remux',
          agents: [
            { id: 'a1', name: 'agent 1', status: 'needs_you', kind: 'claude' },
            { id: 's1', name: 'zsh', status: 'idle', kind: 'shell' },
            { id: 's2', name: 'old shell', status: 'stopped', kind: 'shell' },
          ],
        },
      ],
    };
    const created = (kind: AgentKind) => ({ id: 'n1', name: kind === 'shell' ? 'zsh' : 'agent 9', status: 'idle', kind });
    const press = (init: KeyboardEventInit, target: EventTarget = document.body) => {
      const ev = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init });
      target.dispatchEvent(ev);
      return ev;
    };

    it('tabs_show_kind_icons_and_shells_drop_the_status_dot', async () => {
      setup(mixed);
      const f = await render();
      const [claude, shell, stopped] = rows(f);
      expect(claude.querySelector('.kind .ic-claude')).toBeTruthy();
      expect(claude.querySelector('.kind .dot[data-dot="needs_you"]')).toBeTruthy();
      expect(claude.title).toBe('agent 1 — Needs you · ⌘1');
      expect(shell.querySelector('.kind.shell .ic-shell')).toBeTruthy();
      expect(shell.querySelector('.ic-claude')).toBeNull();
      // A live shell shows a hollow ring, never a status colour.
      expect(shell.querySelector('.dot')?.getAttribute('data-dot')).toBe('shell');
      expect(shell.title).toBe('zsh — Terminal · ⌘2');
      expect(stopped.querySelector('.dot')?.getAttribute('data-dot')).toBe('stopped');
      expect(stopped.title).toBe('old shell — Stopped · ⌘3');
    });

    it('a_tab_waiting_for_the_usage_limit_shows_the_reset_time_instead_of_its_timer', async () => {
      const at = new Date(Date.now() + 3_600_000);
      setup({
        workspaces: [
          { groups: [], id: 'w1', name: 'Remux', path: '/Users/me/Developer/Remux',
            agents: [{ id: 'a1', name: 'agent 1', status: 'running', kind: 'claude', statusChangedMs: Date.now() - 65_000, limitedUntil: at.getTime() / 1000 }] },
        ],
      });
      const f = await render();
      const tab = rows(f)[0];
      const hm = `${String(at.getHours()).padStart(2, '0')}:${String(at.getMinutes()).padStart(2, '0')}`;
      expect(tab.querySelector('.dot')?.getAttribute('data-dot')).toBe('limited');
      expect(tab.querySelector('.elapsed')?.textContent?.trim()).toBe(hm);
      expect(tab.querySelector('.elapsed svg')).toBeTruthy();
      expect(tab.title).toBe('agent 1 — Waiting for limit · ⌘1');
    });

    it('a_tab_at_its_checks_never_reads_done_or_idle', async () => {
      const since = Date.now() - 130_000;
      const agent = (id: string, status: string, state?: 'waiting' | 'running') => ({ id, name: id, status, kind: 'claude' as const, statusChangedMs: since, ...(state ? { checks: { state, sinceMs: since } } : {}) });
      setup({ workspaces: [{ groups: [], id: 'w1', name: 'Remux', path: '/r', agents: [agent('a1', 'done', 'waiting'), agent('a2', 'idle', 'running'), agent('a3', 'done')] }] });
      const f = await render();
      const tab = (i: number) => rows(f)[i];
      const says = (i: number) => [tab(i).querySelector('.dot')?.getAttribute('data-dot'), tab(i).querySelector('.elapsed')?.textContent?.trim() ?? null, tab(i).title];
      expect(says(0)).toEqual(['limited', 'queued 2:10', 'a1 — Waiting to run checks · ⌘1']);
      expect(says(1)).toEqual(['checks', 'checks 2:10', 'a2 — Running checks · ⌘2']);
      expect(says(2)).toEqual(['done', null, 'a3 — Done · ⌘3']);
    });

    it('a_quiet_tab_says_for_how_long_instead_of_its_timer', async () => {
      const agent = (id: string, status: string) => ({ id, name: id, status, kind: 'claude' as const, statusChangedMs: Date.now() - 65_000 });
      const h = setup({
        workspaces: [{ groups: [], id: 'w1', name: 'Remux', path: '/r', agents: [agent('a1', 'running'), agent('a2', 'needs_you'), agent('a3', 'running')] }],
        heats: [{ agentId: 'a1', sub: null, heat: 'quiet', silentMs: 9 * 60_000 }, { agentId: 'a2', sub: null, heat: 'quiet', silentMs: 9 * 60_000 }],
      });
      const f = await render();
      const tab = (i: number) => rows(f)[i];
      expect(tab(0).querySelector('.elapsed')?.textContent?.trim()).toBe('quiet 9m');
      expect(tab(0).querySelector('.elapsed')?.classList.contains('quiet')).toBe(true);
      expect(tab(0).querySelector('.dot')?.getAttribute('data-heat')).toBe('quiet');
      expect(tab(0).querySelector('.sr')?.textContent).toBe('Running, quiet 9m');
      expect(tab(1).querySelector('.pill')?.textContent).toBe('!');
      expect(tab(1).querySelector('.elapsed')).toBeNull();
      expect(tab(2).querySelector('.elapsed')?.textContent).toBe('1:05');
      expect(tab(2).querySelector('.dot')?.hasAttribute('data-heat')).toBe(false);
      h['heat']({ agentId: 'a1', sub: null, heat: 'active', silentMs: 0 });
      await settle(f);
      expect(tab(0).querySelector('.elapsed')?.textContent).toBe('1:05');
    });

    it('a_terminal_running_claude_presents_as_claude', async () => {
      vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
      vi.setSystemTime(1_000_000 + 65_000);
      try {
        const h = setup({
          workspaces: [
            { groups: [],
              id: 'w1',
              name: 'Remux',
              path: '/Users/me/Developer/Remux',
              agents: [
                { id: 'a1', name: 'agent 1', status: 'idle', kind: 'claude' },
                { id: 's1', name: 'zsh', status: 'running', kind: 'shell', claudeActive: true, statusChangedMs: 1_000_000 },
              ],
            },
          ],
        });
        const f = await render();
        const shell = () => rows(f)[1];
        expect(shell().querySelector('.kind .ic-claude')).toBeTruthy();
        expect(shell().querySelector('.kind.shell')).toBeNull();
        expect(shell().querySelector('.dot')?.getAttribute('data-dot')).toBe('running');
        expect(shell().title).toBe('zsh — Running · ⌘2');
        expect(shell().querySelector('.elapsed')?.textContent).toBe('1:05');
        shell().click();
        await settle(f);
        const line = (f.nativeElement as HTMLElement).querySelector('.status-line')!;
        expect(line.querySelector('.st')?.textContent).toBe('Running');
        expect(line.querySelector('.st')?.getAttribute('data-status')).toBe('running');
        expect(line.querySelector('.st-time')?.textContent).toContain('1:05');
        // Needs you shows the pill.
        h['status']({ agentId: 's1', status: 'needs_you', claudeActive: true });
        await settle(f);
        expect(shell().querySelector('.pill')).toBeTruthy();
        expect(shell().querySelector('.dot')?.getAttribute('data-dot')).toBe('needs_you');
        // Claude exits: back to a plain Terminal.
        h['status']({ agentId: 's1', status: 'idle', claudeActive: false });
        await settle(f);
        expect(shell().querySelector('.kind.shell .ic-shell')).toBeTruthy();
        expect(shell().querySelector('.dot')?.getAttribute('data-dot')).toBe('shell');
        expect(shell().querySelector('.pill')).toBeNull();
        expect(shell().title).toBe('zsh — Terminal · ⌘2');
        expect(line.querySelector('.st')?.textContent).toBe('Terminal');
        expect(line.querySelector('.st')?.getAttribute('data-status')).toBe('shell');
        // And claude again.
        h['status']({ agentId: 's1', status: 'idle', claudeActive: true });
        await settle(f);
        expect(shell().querySelector('.ic-claude')).toBeTruthy();
        expect(shell().title).toBe('zsh — Idle · ⌘2');
        expect(f.componentInstance.workspaces()[0].agents[1].claudeActive).toBe(true);
      } finally {
        vi.useRealTimers();
      }
    });

    it('agents_without_kind_are_claude', async () => {
      setup(twoAgents);
      const f = await render();
      expect(rows(f)[0].querySelector('.ic-claude')).toBeTruthy();
    });

    it('status_line_shows_status_and_tilded_path', async () => {
      setup(mixed);
      const f = await render();
      rows(f)[1].click();
      await settle(f);
      const line = (f.nativeElement as HTMLElement).querySelector('.status-line')!;
      expect(line.querySelector('.st')?.textContent).toBe('Terminal');
      expect(line.querySelector('.ws-path')?.textContent).toBe('~/Developer/Remux');
      rows(f)[0].click();
      await settle(f);
      expect(line.querySelector('.st')?.textContent).toBe('Needs you');
      expect(line.querySelector('.st')?.getAttribute('data-status')).toBe('needs_you');
      rows(f)[2].click();
      await settle(f);
      expect(line.querySelector('.st')?.textContent).toBe('Stopped');
    });

    it('plus_menu_terminal_starts_a_shell', async () => {
      const createAgent = vi.fn(async (_w: string, _n?: string, kind: AgentKind = 'claude') => created(kind));
      setup(mixed, { createAgent });
      const f = await render();
      (f.nativeElement as HTMLElement).querySelector<HTMLButtonElement>('.agent-side button.new')!.click();
      await settle(f);
      // Rows: Claude, Codex, Grok Build, Terminal.
      (f.nativeElement as HTMLElement).querySelectorAll<HTMLElement>('.agent-side .panel .row')[3].click();
      await settle(f);
      expect(createAgent).toHaveBeenCalledWith('w1', undefined, 'shell');
      expect(rows(f).length).toBe(4);
      expect(rows(f)[3].querySelector('.ic-shell')).toBeTruthy();
      expect(f.componentInstance.selectedId()).toBe('n1');
    });

    it('cmd_t_and_shift_cmd_t_start_agents', async () => {
      // A shell tab comes back either way: the mock API has no chat (ACP) stream to render one.
      const createAgent = vi.fn(async (_w: string, _n?: string, _kind: AgentKind = 'claude') => created('shell'));
      setup(mixed, { createAgent });
      const f = await render();
      f.componentInstance.toggleSettings();
      await settle(f);
      const ev = press({ code: 'KeyT', metaKey: true });
      await settle(f);
      expect(ev.defaultPrevented).toBe(true);
      expect(createAgent).toHaveBeenLastCalledWith('w1', undefined, 'acp');
      expect(f.componentInstance.settingsOpen()).toBe(false);
      press({ code: 'KeyT', metaKey: true, shiftKey: true });
      await settle(f);
      expect(createAgent).toHaveBeenLastCalledWith('w1', undefined, 'shell');
      f.destroy();
    });

    it('shortcuts of an agent that is not added open Settings › Agents instead of a tab', async () => {
      const createAgent = vi.fn(async (_w: string, _n?: string, _kind: AgentKind = 'claude') => created('shell'));
      setup(mixed, { createAgent });
      const f = await render();
      const c = f.componentInstance;
      for (const [added, keys, opens] of [
        [['claude', 'codex'], { code: 'KeyG', altKey: true }, null],
        [['claude', 'grok'], { code: 'KeyC', altKey: true }, null],
        [['codex', 'grok'], { code: 'KeyT' }, null],
        [['grok'], { code: 'KeyG', altKey: true }, 'grok'],
        [[], { code: 'KeyT', shiftKey: true }, 'shell'],
      ] as const) {
        createAgent.mockClear();
        c.settingsOpen.set(false);
        c.settings.update((s) => ({ ...s, agents: [...added] }));
        press({ ...keys, metaKey: true });
        await settle(f);
        if (opens) expect(createAgent).toHaveBeenCalledExactlyOnceWith('w1', undefined, opens);
        else {
          expect(createAgent).not.toHaveBeenCalled();
          expect((f.nativeElement as HTMLElement).querySelector('hmx-settings-panel h2')!.textContent).toBe('Agents');
        }
        expect(c.settingsOpen()).toBe(!opens);
      }
      f.destroy();
    });

    it('a remote workspace offers every agent: what is added is about this Mac', async () => {
      const createAgent = vi.fn(async (_w: string, _n?: string, _kind: AgentKind = 'claude') => created('shell'));
      setup({ ...mixed, workspaces: [{ ...mixed.workspaces[0], connectionId: 'r1' }] }, { createAgent });
      const f = await render();
      const c = f.componentInstance as unknown as { offered(): string[]; paletteTicketRows(): unknown; settingsOpen(): boolean; settings: { update(fn: (s: SettingsDto) => SettingsDto): void } };
      c.settings.update((s) => ({ ...s, agents: [] }));
      await settle(f);
      expect(c.offered()).toEqual(['claude', 'codex', 'grok']);
      expect(c.paletteTicketRows()).not.toBeNull();
      (f.nativeElement as HTMLElement).querySelector<HTMLElement>('hmx-new-agent-menu .new')!.click();
      await settle(f);
      expect([...document.querySelectorAll('hmx-agent-kind-list .label')].map((x) => x.textContent)).toContain('Codex');
      document.querySelector<HTMLElement>('hmx-new-agent-menu .new')!.click();
      await settle(f);
      press({ code: 'KeyT', metaKey: true });
      await settle(f);
      expect(createAgent).toHaveBeenCalledExactlyOnceWith('w1', undefined, 'acp');
      expect(c.settingsOpen()).toBe(false);
      f.destroy();
    });

    it('a shortcut of an agent that is not added goes to Agents with Settings already open elsewhere', async () => {
      setup(mixed);
      const f = await render();
      const c = f.componentInstance;
      c.settings.update((s) => ({ ...s, agents: ['codex'] }));
      const title = () => (f.nativeElement as HTMLElement).querySelector('hmx-settings-panel h2')!.textContent;
      for (let i = 0; i < 2; i++) {
        if (!c.settingsOpen()) c.toggleSettings();
        await settle(f);
        [...(f.nativeElement as HTMLElement).querySelectorAll<HTMLElement>('hmx-settings-panel .nav-item')].find((b) => b.textContent!.includes('General'))!.click();
        await settle(f);
        expect(title()).toBe('General');
        press({ code: 'KeyT', metaKey: true });
        await settle(f);
        expect(title()).toBe('Agents');
      }
      f.destroy();
    });

    it('without Claude ⌘K has no rows that make a ticket', async () => {
      setup(mixed);
      const f = await render();
      const c = f.componentInstance as unknown as { paletteTicketRows(): unknown; settings: { update(fn: (s: SettingsDto) => SettingsDto): void } };
      expect(c.paletteTicketRows()).not.toBeNull();
      c.settings.update((s) => ({ ...s, agents: ['codex'] }));
      expect(c.paletteTicketRows()).toBeNull();
      f.destroy();
    });

    it('cmd_r_restarts_the_selected_agent_without_reloading_the_page', async () => {
      const h = setup(twoAgents);
      const f = await render();
      const id = f.componentInstance.selectedId();
      const ev = press({ code: 'KeyR', metaKey: true });
      await settle(f);
      expect(ev.defaultPrevented).toBe(true);
      expect(h.api.restartAgent).toHaveBeenCalledTimes(1);
      expect(h.api.restartAgent).toHaveBeenCalledWith(id);
      f.destroy();
    });

    it('cmd_w_asks_then_removes_the_selected_agent_and_blocks_the_window_close', async () => {
      const h = setup(twoAgents);
      const f = await render();
      const id = f.componentInstance.selectedId();
      const ev = press({ code: 'KeyW', metaKey: true });
      await settle(f);
      expect(ev.defaultPrevented).toBe(true);
      expect(menu.confirmRemove).toHaveBeenCalledWith(expect.objectContaining({ id }));
      expect(h.api.removeAgent).toHaveBeenCalledWith(id);
      f.destroy();
    });

    it('cmd_r_ignored_while_renaming', async () => {
      const h = setup(twoAgents);
      const f = await render();
      rows(f)[0].dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
      await settle(f);
      press({ code: 'KeyR', metaKey: true }, renameInput(f));
      await settle(f);
      expect(h.api.restartAgent).not.toHaveBeenCalled();
      f.destroy();
    });

    it('a_title_arriving_mid_rename_keeps_what_was_typed', async () => {
      const renameAgent = vi.fn(async (_id: string, name: string) => ({ ...twoAgents.workspaces[0].agents[0], name }));
      const h = setup(twoAgents, { renameAgent });
      const f = await render();
      const id = twoAgents.workspaces[0].agents[0].id;
      rows(f)[0].dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
      await settle(f);
      renameInput(f).value = 'billing';
      h['updated']({ agentId: id, name: 'Fix login' });
      await settle(f);
      expect(renameInput(f).value).toBe('billing');
      // The typed name wins even when it is the title that just arrived.
      renameInput(f).value = 'Fix login';
      renameInput(f).dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
      await settle(f);
      expect(renameAgent).toHaveBeenCalledWith(id, 'Fix login');
      f.destroy();
    });

    it('closing_an_untouched_rename_after_a_title_arrives_renames_nothing', async () => {
      const renameAgent = vi.fn();
      const h = setup(twoAgents, { renameAgent });
      const f = await render();
      rows(f)[0].dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
      await settle(f);
      h['updated']({ agentId: twoAgents.workspaces[0].agents[0].id, name: 'Fix login' });
      await settle(f);
      renameInput(f).dispatchEvent(new Event('blur'));
      await settle(f);
      expect(renameAgent).not.toHaveBeenCalled();
      f.destroy();
    });

    it('cmd_t_ignored_while_renaming', async () => {
      const createAgent = vi.fn(async (_w: string, _n?: string, kind: AgentKind = 'claude') => created(kind));
      setup(mixed, { createAgent });
      const f = await render();
      rows(f)[0].dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
      await settle(f);
      const ev = press({ code: 'KeyT', metaKey: true }, renameInput(f));
      await settle(f);
      expect(ev.defaultPrevented).toBe(false);
      expect(createAgent).not.toHaveBeenCalled();
      f.destroy();
    });

    const emptyRow = (f: ComponentFixture<AppComponent>, label: string) =>
      Array.from((f.nativeElement as HTMLElement).querySelectorAll<HTMLElement>('main .empty hmx-agent-kind-list .row')).find(
        (r) => r.querySelector('.label')?.textContent === label,
      )!;

    it('empty_state_offers_every_agent_kind', async () => {
      const createAgent = vi.fn(async (_w: string, _n?: string, kind: AgentKind = 'claude') => created(kind));
      setup({ workspaces: [{ groups: [], id: 'w1', name: 'Scran', path: '/x', agents: [] }] }, { createAgent });
      const f = await render();
      emptyRow(f, 'Terminal').click();
      await settle(f);
      expect(createAgent).toHaveBeenCalledWith('w1', undefined, 'shell');
    });

    it('empty_state_claude_row_starts_sdk_chat', async () => {
      // A shell tab comes back: the mock API has no chat (ACP) stream to render one.
      const createAgent = vi.fn(async (_w: string, _n?: string, _kind: AgentKind = 'claude') => created('shell'));
      setup({ workspaces: [{ groups: [], id: 'w1', name: 'Scran', path: '/x', agents: [] }] }, { createAgent });
      const f = await render();
      emptyRow(f, 'Claude').click();
      await settle(f);
      expect(createAgent).toHaveBeenCalledWith('w1', undefined, 'acp');
    });
  });

  it('scrolling the strip away from the selected tab is not undone (no snap back)', async () => {
    const siv = vi.fn();
    const proto = Element.prototype as unknown as { scrollIntoView?: () => void };
    const orig = proto.scrollIntoView;
    proto.scrollIntoView = siv;
    try {
      setup(twoAgents);
      const f = await render();
      const strip = (f.nativeElement as HTMLElement).querySelector<HTMLElement>('.tabs')!;
      Object.defineProperty(strip, 'scrollWidth', { value: 1000, configurable: true });
      Object.defineProperty(strip, 'clientWidth', { value: 250, configurable: true });
      strip.scrollLeft = 750;
      strip.dispatchEvent(new Event('scroll'));
      await settle(f);
      const before = siv.mock.calls.length;
      // The user scrolls back toward the start: a scroll must never re-run the keep-selected-in-view logic.
      strip.scrollLeft = 300;
      strip.dispatchEvent(new Event('scroll'));
      await settle(f);
      strip.scrollLeft = 0;
      strip.dispatchEvent(new Event('scroll'));
      await settle(f);
      expect(siv.mock.calls.length).toBe(before);
      expect(strip.scrollLeft).toBe(0);
    } finally {
      proto.scrollIntoView = orig;
    }
  });

  it('plus_menu_grok_row_starts_a_grok_build_tab', async () => {
    const createAgent = vi.fn(async () => ({ id: 'a9', name: 'Grok Build', status: 'idle', kind: 'shell' as const }));
    setup(twoAgents, { createAgent });
    const f = await render();
    (f.nativeElement as HTMLElement).querySelector<HTMLButtonElement>('.agent-side button.new')!.click();
    await settle(f);
    (f.nativeElement as HTMLElement).querySelectorAll<HTMLElement>('.agent-side .panel .row')[2].click();
    await settle(f);
    expect(createAgent).toHaveBeenCalledWith('w1', undefined, 'grok');
  });

  it('plus_button_starts_a_new_agent_tab', async () => {
    const createAgent = vi.fn(async () => ({ id: 'a9', name: 'agent 9', status: 'idle' }));
    setup(twoAgents, { createAgent });
    const f = await render();
    (f.nativeElement as HTMLElement).querySelector<HTMLButtonElement>('.agent-side button.new')!.click();
    await settle(f);
    // Rows: Claude, Codex, Grok Build, Terminal.
    (f.nativeElement as HTMLElement).querySelectorAll<HTMLElement>('.agent-side .panel .row')[1].click();
    await settle(f);
    expect(createAgent).toHaveBeenCalledWith('w1', undefined, 'codex');
    expect(rows(f).length).toBe(3);
    expect(rows(f)[2].classList).toContain('selected');
    expect(f.componentInstance.selectedId()).toBe('a9');
  });

  it('dropping files on a terminal tab types their escaped paths', async () => {
    const h = setup(twoAgents);
    const f = await render();
    h['drop']({ type: 'drop', paths: ['/x/My File.png'] });
    await settle(f);
    expect(h.api.writePane).toHaveBeenCalledWith(f.componentInstance.selectedId(), '/x/My\\ File.png ');
  });

  it('dropping files on a tab being dictated into stops the live rewriting first', async () => {
    const h = setup(twoAgents);
    const f = await render();
    const voice = TestBed.inject(VoiceService);
    const detach = vi.spyOn(voice, 'detach');
    h['drop']({ type: 'drop', paths: ['/x/a'] });
    expect(detach).not.toHaveBeenCalled();
    voice.ownerId.set(f.componentInstance.selectedId());
    h['drop']({ type: 'drop', paths: ['/x/a'] });
    expect(detach).toHaveBeenCalled();
  });

  describe('account check', () => {
    afterEach(() => vi.restoreAllMocks());

    it('window focus asks for the login status, at most once per 2 s', async () => {
      const h = setup(twoAgents);
      const f = await render();
      let now = 1_000_000;
      vi.spyOn(Date, 'now').mockImplementation(() => now);
      window.dispatchEvent(new Event('focus'));
      expect(h.api.authStatus).toHaveBeenCalledTimes(1);
      now += 500;
      window.dispatchEvent(new Event('focus'));
      expect(h.api.authStatus).toHaveBeenCalledTimes(1);
      now += 2000;
      window.dispatchEvent(new Event('focus'));
      expect(h.api.authStatus).toHaveBeenCalledTimes(2);
      f.destroy();
    });

    it('becoming visible asks too; a failure is ignored', async () => {
      const h = setup(twoAgents, { authStatus: vi.fn(async () => { throw new Error('nope'); }) });
      const f = await render();
      vi.spyOn(Date, 'now').mockReturnValue(5_000_000);
      document.dispatchEvent(new Event('visibilitychange'));
      expect(h.api.authStatus).toHaveBeenCalledTimes(1);
      await settle(f);
      f.destroy();
    });

    it('selecting a Claude tab asks', async () => {
      const withAcp = { ...twoAgents, workspaces: [{ ...twoAgents.workspaces[0], agents: [...twoAgents.workspaces[0].agents, { id: 'c1', name: 'Claude', status: 'idle', kind: 'acp' as const }] }] };
      const h = setup(withAcp, { acpState: async () => ({ type: 'ready' }), acpBlocks: async () => ({ blocks: [], next: 0 }), acpResume: async () => false, onAcpBlocks: async () => () => {}, onAcpState: async () => () => {}, onAcpCommands: async () => () => {}, acpCommands: async () => [], onAcpConfig: async () => () => {}, onAcpConfigError: async () => () => {}, acpConfig: async () => [], onAcpQueue: async () => () => {}, onAcpNotice: async () => () => {}, acpQueue: async () => [] });
      const f = await render();
      const before = h.api.authStatus.mock.calls.length;
      vi.spyOn(Date, 'now').mockReturnValue(Date.now() + 10_000);
      f.componentInstance.select('c1');
      await settle(f);
      expect(h.api.authStatus.mock.calls.length).toBeGreaterThan(before);
      f.destroy();
    });
  });

  it('command palette: a needs-you tab shows its latest reason, a finished one how long ago', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
    vi.setSystemTime(10_000_000);
    try {
      const st: StateDto = {
        selectedWorkspaceId: 'w1',
        workspaces: [{ groups: [], id: 'w1', name: 'Remux', path: '/r', agents: [
          { id: 'n1', name: 'notes', status: 'needs_you', statusChangedMs: 9_000_000 },
          { id: 'd1', name: 'e2e', status: 'done', statusChangedMs: 10_000_000 - 120_000 },
        ] }],
      };
      setup(st);
      TestBed.inject(NotificationCenter).add({ kind: 'needs-you', title: 'Remux · notes', body: 'Needs permission: Bash', agentId: 'n1' });
      const f = await render();
      const hint = (id: string) => f.componentInstance.paletteItems().find((i) => i.id === id)!.hint;
      expect(hint('agent:n1')).toBe('Needs permission: Bash');
      expect(hint('agent:d1')).toBe('Done · 2m ago');
      f.destroy();
    } finally {
      vi.useRealTimers();
    }
  });

  it('command palette: Model…, Effort… and Mode… ask the selected Claude tab to open its picker; absent for a terminal tab', async () => {
    const withAcp = { ...twoAgents, workspaces: [{ ...twoAgents.workspaces[0], agents: [...twoAgents.workspaces[0].agents, { id: 'c1', name: 'Claude', status: 'idle', kind: 'acp' as const }] }] };
    setup(withAcp, { acpState: async () => ({ type: 'ready' }), acpBlocks: async () => ({ blocks: [], next: 0 }), acpResume: async () => false, onAcpBlocks: async () => () => {}, onAcpState: async () => () => {}, onAcpCommands: async () => () => {}, acpCommands: async () => [], onAcpConfig: async () => () => {}, onAcpConfigError: async () => () => {}, acpConfig: async () => [], onAcpQueue: async () => () => {}, onAcpNotice: async () => () => {}, acpQueue: async () => [], authStatus: async () => ({ loggedIn: true, email: null, orgName: null, plan: null }) });
    const f = await render();
    const ids = () => f.componentInstance.paletteItems().map((i) => i.id);
    expect(ids()).not.toContain('picker:model');
    f.componentInstance.select('c1');
    await settle(f);
    const items = f.componentInstance.paletteItems().filter((i) => i.id.startsWith('picker:'));
    expect(items.map((i) => [i.label, i.hint])).toEqual([['Model…', '⌥P'], ['Effort…', '⌥E'], ['Mode…', '⌥M']]);
    const ask = vi.spyOn(TestBed.inject(PickerShortcuts), 'ask');
    items[2].run();
    expect(ask).toHaveBeenCalledWith('c1', 'mode');
    f.destroy();
  });

  it('no tab gets a Beta tag of its own', async () => {
    const withAcp = { ...twoAgents, workspaces: [{ ...twoAgents.workspaces[0], agents: [...twoAgents.workspaces[0].agents, { id: 'c1', name: 'Claude', status: 'idle', kind: 'acp' as const }] }] };
    setup(withAcp, { acpState: async () => ({ type: 'ready' }), acpBlocks: async () => ({ blocks: [], next: 0 }), acpResume: async () => false, onAcpBlocks: async () => () => {}, onAcpState: async () => () => {}, onAcpCommands: async () => () => {}, acpCommands: async () => [], onAcpConfig: async () => () => {}, onAcpConfigError: async () => () => {}, acpConfig: async () => [], onAcpQueue: async () => () => {}, onAcpNotice: async () => () => {}, acpQueue: async () => [], authStatus: async () => ({ loggedIn: true, email: null, orgName: null, plan: null }) });
    const f = await render();
    f.componentInstance.select('c1');
    await settle(f);
    expect((f.nativeElement as HTMLElement).querySelector('main .hmx-tag')).toBeNull();
    f.destroy();
  });

  it('status_event_updates_row', async () => {
    const h = setup(twoAgents);
    const f = await render();
    h['status']({ agentId: 'a1', status: 'done' });
    f.detectChanges();
    await f.whenStable();
    expect(rows(f)[0].textContent).toContain('Done');
    expect(rows(f)[0].title).toBe('agent 1 — Done · ⌘1');
  });

  it('focus_event_selects_agent', async () => {
    const h = setup(twoAgents);
    const f = await render();
    expect(f.componentInstance.selectedId()).toBe('a1');
    h['focus']({ agentId: 'a2' });
    expect(f.componentInstance.selectedId()).toBe('a2');
  });

  it('contextmenu_opens_agent_menu_for_that_agent', async () => {
    setup(twoAgents);
    const f = await render();
    const row = rows(f)[1];
    const ev = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
    row.dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(true);
    expect(menu.show).toHaveBeenCalledTimes(1);
    expect(menu.show.mock.calls[0][0]).toMatchObject({ id: 'a2', name: 'agent 2' });
  });

  describe('multiselect tabs', () => {
    const fourAgents: StateDto = {
      workspaces: [
        {
          groups: [],
          id: 'w1',
          name: 'Scran',
          path: '/x',
          agents: ['a1', 'a2', 'a3', 'a4'].map((id, i) => ({ id, name: `agent ${i + 1}`, status: 'running' })),
        },
      ],
    };
    const click = (f: any, i: number, init: MouseEventInit = {}) => {
      rows(f)[i].dispatchEvent(new MouseEvent('click', { bubbles: true, ...init }));
      return settle(f);
    };
    const marked = (f: any) => rows(f).flatMap((r, i) => (r.classList.contains('marked') ? [i] : []));

    it('cmd_click_toggles_marks_from_the_shown_tab_without_switching', async () => {
      setup(fourAgents);
      const f = await render();
      await click(f, 2, { metaKey: true });
      expect(marked(f)).toEqual([0, 2]);
      expect(f.componentInstance.selectedId()).toBe('a1');
      await click(f, 3, { ctrlKey: true });
      expect(marked(f)).toEqual([0, 2, 3]);
      await click(f, 2, { metaKey: true });
      expect(marked(f)).toEqual([0, 3]);
    });

    it('shift_click_marks_the_range_and_plain_click_clears', async () => {
      setup(fourAgents);
      const f = await render();
      await click(f, 2, { shiftKey: true });
      expect(marked(f)).toEqual([0, 1, 2]);
      await click(f, 1);
      expect(marked(f)).toEqual([]);
      expect(f.componentInstance.selectedId()).toBe('a2');
    });

    it('right_click_on_a_marked_tab_offers_the_multi_menu_and_removes_all_after_one_confirm', async () => {
      const h = setup(fourAgents);
      const f = await render();
      await click(f, 2, { shiftKey: true });
      rows(f)[1].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      expect(menu.show).not.toHaveBeenCalled();
      expect(menu.showMarked).toHaveBeenCalledWith(3, true, expect.any(Function));
      menu.pickMarked!('remove');
      await settle(f);
      expect(menu.confirmRemoveMany).toHaveBeenCalledTimes(1);
      expect(h.api.removeAgent.mock.calls.map((c: unknown[]) => c[0])).toEqual(['a1', 'a2', 'a3']);
      expect(rows(f).length).toBe(1);
    });

    it('multi_menu_remove_others_removes_the_unmarked', async () => {
      const h = setup(fourAgents);
      const f = await render();
      await click(f, 1, { shiftKey: true });
      rows(f)[0].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      menu.pickMarked!('close-others');
      await settle(f);
      expect(h.api.removeAgent.mock.calls.map((c: unknown[]) => c[0])).toEqual(['a3', 'a4']);
    });

    it('close_left_right_others_remove_the_right_tabs', async () => {
      const h = setup(fourAgents);
      const f = await render();
      await openMenu(f, 2, 'close-left');
      expect(h.api.removeAgent.mock.calls.map((c: unknown[]) => c[0])).toEqual(['a1', 'a2']);
      expect(rows(f).length).toBe(2);
      h.api.removeAgent.mockClear();
      await openMenu(f, 0, 'close-right');
      expect(h.api.removeAgent.mock.calls.map((c: unknown[]) => c[0])).toEqual(['a4']);
    });

    it('remove_all_agents_keeps_terminal_tabs', async () => {
      const mixed4: StateDto = structuredClone(fourAgents);
      mixed4.workspaces[0].agents[1].kind = 'shell';
      const h = setup(mixed4);
      const f = await render();
      await openMenu(f, 0, 'close-agents');
      expect(menu.confirmRemoveMany).toHaveBeenCalledTimes(1);
      expect(h.api.removeAgent.mock.calls.map((c: unknown[]) => c[0])).toEqual(['a1', 'a3', 'a4']);
      expect(rows(f).length).toBe(1);
    });

    it('menu_tells_which_close_entries_have_tabs', async () => {
      setup(fourAgents);
      const f = await render();
      rows(f)[0].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      expect(menu.show.mock.calls[0][3]).toEqual({ left: false, right: true, others: true, agents: true });
    });

    it('cancelling_the_confirm_removes_nothing', async () => {
      const h = setup(fourAgents, {}, false);
      const f = await render();
      await openMenu(f, 3, 'close-others');
      expect(h.api.removeAgent).not.toHaveBeenCalled();
      expect(rows(f).length).toBe(4);
    });
  });

  it('rename_enter_saves', async () => {
    const h = setup(twoAgents);
    const f = await render();
    await openMenu(f, 0, 'rename');
    const input = renameInput(f);
    expect(input.value).toBe('agent 1');
    input.value = '  builder ';
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
    await settle(f);
    expect(h.api.renameAgent).toHaveBeenCalledWith('a1', '  builder ');
    expect(f.nativeElement.querySelector('input.rename')).toBeNull();
    expect(rows(f)[0].textContent).toContain('builder');
  });

  it('rename_escape_cancels', async () => {
    const h = setup(twoAgents);
    const f = await render();
    await openMenu(f, 0, 'rename');
    const input = renameInput(f);
    input.value = 'other';
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    input.dispatchEvent(new FocusEvent('blur'));
    await settle(f);
    expect(h.api.renameAgent).not.toHaveBeenCalled();
    expect(f.nativeElement.querySelector('input.rename')).toBeNull();
    expect(rows(f)[0].textContent).toContain('agent 1');
  });

  it('rename_blur_saves_and_blank_is_ignored', async () => {
    const h = setup(twoAgents);
    const f = await render();
    await openMenu(f, 1, 'rename');
    renameInput(f).value = 'two';
    renameInput(f).dispatchEvent(new FocusEvent('blur'));
    await settle(f);
    expect(h.api.renameAgent).toHaveBeenCalledWith('a2', 'two');
    await openMenu(f, 1, 'rename');
    renameInput(f).value = '   ';
    renameInput(f).dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
    await settle(f);
    expect(h.api.renameAgent).toHaveBeenCalledTimes(1);
    expect(rows(f)[1].textContent).toContain('two');
  });

  it('agent_updated_event_renames_row', async () => {
    const h = setup(twoAgents);
    const f = await render();
    h['updated']({ agentId: 'a2', name: 'reviewer' });
    await settle(f);
    expect(rows(f)[1].textContent).toContain('reviewer');
  });

  it('remove_confirmed_drops_row_and_selects_next', async () => {
    const h = setup(twoAgents);
    const f = await render();
    expect(f.componentInstance.selectedId()).toBe('a1');
    await openMenu(f, 0, 'remove');
    expect(menu.confirmRemove).toHaveBeenCalledWith(expect.objectContaining({ id: 'a1' }));
    expect(h.api.removeAgent).toHaveBeenCalledWith('a1');
    expect(rows(f).length).toBe(1);
    expect(f.componentInstance.selectedId()).toBe('a2');
    // The backend event for the same agent is harmless.
    h['removed']({ agentId: 'a1' });
    await settle(f);
    expect(rows(f).length).toBe(1);
  });

  it('remove_cancelled_keeps_agent', async () => {
    const h = setup(twoAgents, {}, false);
    const f = await render();
    await openMenu(f, 0, 'remove');
    expect(h.api.removeAgent).not.toHaveBeenCalled();
    expect(rows(f).length).toBe(2);
  });

  it('removing_last_selected_agent_selects_previous_then_none', async () => {
    const h = setup(twoAgents);
    const f = await render();
    f.componentInstance.select('a2');
    h['removed']({ agentId: 'a2' });
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('a1');
    h['removed']({ agentId: 'a1' });
    await settle(f);
    expect(f.componentInstance.selectedId()).toBeNull();
    expect(rows(f).length).toBe(0);
  });

  it('removing_a_tab_never_selects_a_hidden_planner', async () => {
    // A ticket's planning chat has no tab; landing on it shows a chat with an empty strip.
    const h = setup({
      workspaces: [
        {
          groups: [],
          id: 'w1',
          name: 'One',
          path: '/1',
          agents: [
            { id: 'a1', name: 'agent 1', status: 'running' },
            { id: 'pl', name: 'Plan T-9', status: 'idle', planOf: 'T-9' } as any,
            { id: 'a2', name: 'agent 2', status: 'running' },
          ],
        },
      ],
    });
    const f = await render();
    f.componentInstance.select('a1');
    h['removed']({ agentId: 'a1' });
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('a2');
    h['removed']({ agentId: 'a2' });
    await settle(f);
    expect(f.componentInstance.selectedId()).toBeNull();
  });

  it('removing_unselected_agent_keeps_selection', async () => {
    const h = setup(twoAgents);
    const f = await render();
    h['removed']({ agentId: 'a2' });
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('a1');
  });

  describe('agent teams', () => {
    const mates = [
      { paneId: '%1', name: 'alpha', color: 'blue', status: 'running', done: false },
      { paneId: '%2', name: 'beta', color: 'green', status: 'idle', done: false },
    ];
    const teamState: StateDto = {
      workspaces: [
        { groups: [],
          id: 'w1',
          name: 'Scran',
          path: '/x',
          agents: [
            { id: 'a1', name: 'lead', status: 'running', teammates: mates },
            { id: 'a2', name: 'solo', status: 'idle' },
          ],
        },
      ],
      selectedWorkspaceId: 'w1',
    };
    const press = (init: KeyboardEventInit) => {
      const ev = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init });
      document.body.dispatchEvent(ev);
      return ev;
    };
    const mateTabs = (f: { nativeElement: HTMLElement }) =>
      Array.from(f.nativeElement.querySelectorAll<HTMLElement>('.agent-side .tab.mate'));
    beforeEach(() => localStorage.removeItem('hmux.teamCollapsed'));

    it('a lead with teammates is a tray: lead tab then one tab per teammate', async () => {
      setup(teamState);
      const f = await render();
      const el: HTMLElement = f.nativeElement;
      expect(el.querySelectorAll('.agent-side .tray').length).toBe(1);
      expect(mateTabs(f).map((t) => t.querySelector('.name')!.textContent)).toEqual(['alpha', 'beta']);
      expect(rows(f).length).toBe(4);
      expect(el.querySelector('.tray')!.contains(rows(f)[0])).toBe(true);
    });

    it('collapse hides the teammate tabs, and is remembered', async () => {
      setup(teamState);
      const f = await render();
      const el: HTMLElement = f.nativeElement;
      el.querySelector<HTMLButtonElement>('.agent-side .tray-toggle')!.click();
      await settle(f);
      expect(mateTabs(f).length).toBe(0);
      expect(JSON.parse(localStorage.getItem('hmux.teamCollapsed')!)).toEqual(['a1']);
      el.querySelector<HTMLButtonElement>('.agent-side .tray-toggle')!.click();
      await settle(f);
      expect(mateTabs(f).length).toBe(2);
    });

    it('clicking a teammate shows its pane; clicking the lead goes back', async () => {
      const h = setup(teamState);
      const f = await render();
      mateTabs(f)[1].click();
      await settle(f);
      expect(h.api.focusTeammate).toHaveBeenLastCalledWith('a1', '%2');
      expect(f.componentInstance.selectedId()).toBe('a1');
      expect(mateTabs(f)[1].classList).toContain('selected');
      expect(rows(f)[0].classList).not.toContain('selected');
      rows(f)[0].click();
      await settle(f);
      expect(h.api.focusTeammate).toHaveBeenLastCalledWith('a1', null);
      expect(mateTabs(f)[1].classList).not.toContain('selected');
    });

    it('alt_cmd_arrows_cycle_lead_and_teammates', async () => {
      const h = setup(teamState);
      const f = await render();
      rows(f)[0].click();
      await settle(f);
      const ev = press({ code: 'ArrowRight', metaKey: true, altKey: true });
      await settle(f);
      expect(ev.defaultPrevented).toBe(true);
      expect(h.api.focusTeammate).toHaveBeenLastCalledWith('a1', '%1');
      press({ code: 'ArrowRight', metaKey: true, altKey: true });
      await settle(f);
      expect(h.api.focusTeammate).toHaveBeenLastCalledWith('a1', '%2');
      press({ code: 'ArrowLeft', metaKey: true, altKey: true });
      await settle(f);
      expect(h.api.focusTeammate).toHaveBeenLastCalledWith('a1', '%1');
    });

    describe('subagent chips', () => {
      const subs = (n: number, running = n) =>
        Array.from({ length: n }, (_, i) => ({
          id: `s${i}`,
          agentType: 'general-purpose',
          label: `task ${i}`,
          startedMs: 1_000,
          running: i < running,
          lastTool: i === 0 ? 'Bash' : undefined,
        }));
      const withSubs = (n: number, running = n, extra: Record<string, unknown> = {}): StateDto => ({
        workspaces: [
          { groups: [],
            id: 'w1',
            name: 'Scran',
            path: '/x',
            agents: [{ id: 'a1', name: 'lead', status: 'idle', subagents: subs(n, running), ...extra }, { id: 'a2', name: 'solo', status: 'idle' }],
          },
        ],
        selectedWorkspaceId: 'w1',
      });
      /** Open subagent `s<i>`'s work from the lead's burners. */
      const openWork = async (f: any, i: number) => {
        rows(f)[0].querySelector<HTMLButtonElement>('hmx-burner-row button')!.click();
        await settle(f);
        (f.nativeElement as HTMLElement).querySelector<HTMLElement>(`hmx-burner-list [data-sub="s${i}"]`)!.click();
        await settle(f);
      };

      describe('burners in the sidebar', () => {
        const side = (f: { nativeElement: HTMLElement }) => Array.from(f.nativeElement.querySelectorAll<HTMLElement>('nav.agent-side .tab:not(.mate)'));
        const heats = (el: Element) => Array.from(el.querySelectorAll('hmx-burner-row .hmx-heat')).map((d) => d.getAttribute('data-heat'));
        const open = async (state: StateDto) => {
          const h = setup(state);
          const f = await render();
          return { f, h };
        };

        it('a lead has one per working subagent', async () => {
          const state = withSubs(3, 2, { status: 'running' });
          state.heats = [{ agentId: 'a1', sub: 's1', heat: 'quiet', silentMs: 6 * 60_000 }];
          const { f, h } = await open(state);
          const [lead, solo] = side(f);
          expect(heats(lead)).toEqual(['active', 'quiet']);
          expect(f.nativeElement.querySelector('.chip, .grp.tray')).toBeNull();
          expect(lead.querySelector('.sr')!.textContent).toBe('Running, 2 agents working, 1 quiet');
          expect(solo.querySelector('hmx-burner-row')).toBeNull();
          h['heat']({ agentId: 'a1', sub: 's1', heat: 'active', silentMs: 0 });
          await settle(f);
          expect(heats(side(f)[0])).toEqual(['active', 'active']);
        });

        it('resting on the burners lists them; a pick opens its work', async () => {
          const { f, h } = await open(withSubs(3, 2));
          const el = f.nativeElement as HTMLElement;
          expect(el.querySelector('hmx-burner-list')).toBeNull();
          side(f)[0].querySelector<HTMLButtonElement>('hmx-burner-row button')!.click();
          await settle(f);
          const list = el.querySelector('hmx-burner-list')!;
          expect(list.closest('nav')).toBeNull();
          expect(Array.from(list.querySelectorAll('.nm')).map((n) => n.textContent)).toEqual(['task 0', 'task 1', 'task 2']);
          list.querySelector<HTMLButtonElement>('[data-sub="s1"]')!.click();
          await settle(f);
          expect(el.querySelector('hmx-burner-list')).toBeNull();
          expect(el.querySelector('hmx-subagent-panel .title')!.textContent).toContain('task 1');
          expect(side(f)[0].classList).toContain('selected');
          // The last one going closes an open list.
          side(f)[0].querySelector<HTMLButtonElement>('hmx-burner-row button')!.click();
          await settle(f);
          h['subagents']({ agentId: 'a1', subagents: [] });
          await settle(f);
          expect(el.querySelector('hmx-burner-list')).toBeNull();
          expect(TestBed.inject(BurnerPopup).shown()).toBeNull();
        });

        it('finished ones leave the row, but can still be reached', async () => {
          const { f } = await open(withSubs(2, 0));
          expect(heats(side(f)[0])).toEqual([]);
          expect(side(f)[0].querySelector('hmx-burner-row .fin')!.textContent!.trim()).toBe('✓ 2');
        });
      });

      it('a silent subagent still counts as working', async () => {
        const state = withSubs(2, 1);
        Object.assign(state.workspaces[0].agents[0].subagents![1], { silent: true });
        setup(state);
        const f = await render();
        expect(rows(f)[0].querySelector('.sr')!.textContent).toContain('2 agents working');
      });

      it('picking a subagent opens the read-only panel in place of the terminal; the lead tab closes it', async () => {
        const h = setup(withSubs(2));
        const f = await render();
        await openWork(f, 0);
        const el: HTMLElement = f.nativeElement;
        expect(el.querySelector('hmx-subagent-panel')).not.toBeNull();
        expect(el.querySelector('hmx-terminal-pane')).toBeNull();
        expect(h.api.subagentTranscript).toHaveBeenCalledWith('a1', 's0', 0);
        rows(f)[0].click();
        await settle(f);
        expect(el.querySelector('hmx-subagent-panel')).toBeNull();
      });

      it('switching from one subagent to another restarts the transcript from the start', async () => {
        const h = setup(withSubs(2));
        const f = await render();
        await openWork(f, 0);
        // A fresh panel for s1 reads from offset 0.
        await openWork(f, 1);
        expect(h.api.subagentTranscript).toHaveBeenLastCalledWith('a1', 's1', 0);
      });

      it('Message via lead types a prefix into the lead prompt without Enter and returns to the lead', async () => {
        const h = setup(withSubs(2));
        const f = await render();
        await openWork(f, 1);
        const el: HTMLElement = f.nativeElement;
        el.querySelector<HTMLButtonElement>('button.msg-lead')!.click();
        await settle(f);
        expect(h.api.prefillLead).toHaveBeenCalledWith('a1', 'Tell the "task 1" agent: ');
        expect(h.api.writePane).not.toHaveBeenCalled();
        expect(el.querySelector('hmx-subagent-panel')).toBeNull();
      });

      it('a failed Message via lead shows an error that the next successful one clears', async () => {
        const h = setup(withSubs(2));
        h.api.prefillLead.mockRejectedValueOnce('tmux gone');
        const f = await render();
        const el: HTMLElement = f.nativeElement;
        await openWork(f, 1);
        el.querySelector<HTMLButtonElement>('button.msg-lead')!.click();
        await settle(f);
        expect(el.querySelector('.error')?.textContent).toContain('Could not type into the lead');
        await openWork(f, 1);
        el.querySelector<HTMLButtonElement>('button.msg-lead')!.click();
        await settle(f);
        expect(h.api.prefillLead).toHaveBeenCalledTimes(2);
        expect(el.querySelector('.error')).toBeNull();
      });
    });

    it('a focused teammate that disappears sends the view back to the lead', async () => {
      const h = setup(teamState);
      const f = await render();
      mateTabs(f)[0].click();
      await settle(f);
      h['teammates']({ agentId: 'a1', teammates: [mates[1]] });
      await settle(f);
      expect(h.api.focusTeammate).toHaveBeenLastCalledWith('a1', null);
      expect(mateTabs(f).length).toBe(1);
    });

    it('clicking the lead always asks for its pane, even if hmux thinks it is already showing (stale zoom)', async () => {
      const h = setup(teamState);
      const f = await render();
      rows(f)[0].click();
      await settle(f);
      expect(h.api.focusTeammate).toHaveBeenCalledWith('a1', null);
    });

    it('a new teammate pane re-asserts the current view (tmux unzooms on split)', async () => {
      const h = setup(teamState);
      const f = await render();
      h.api.focusTeammate.mockClear();
      h['teammates']({ agentId: 'a1', teammates: [...mates, { paneId: '%3', name: 'gamma', color: null, status: 'idle', done: false }] });
      await settle(f);
      expect(h.api.focusTeammate).toHaveBeenCalledWith('a1', null);
    });

    it('all teammates leaving resets locally without a failing focus call', async () => {
      const h = setup(teamState);
      const f = await render();
      mateTabs(f)[0].click();
      await settle(f);
      h.api.focusTeammate.mockClear();
      h['teammates']({ agentId: 'a1', teammates: [] });
      await settle(f);
      expect(h.api.focusTeammate).not.toHaveBeenCalled();
      expect(f.componentInstance['error']()).toBeNull();
      expect(rows(f)[0].classList).toContain('selected');
    });

    it('long and odd teammate names are truncated by the tab, not passed anywhere', async () => {
      const long = { paneId: '%3', name: '🚀 ' + 'x'.repeat(200), color: null, status: 'idle', done: false };
      setup({ ...teamState, workspaces: [{ ...teamState.workspaces[0], agents: [{ ...teamState.workspaces[0].agents[0], teammates: [long] }] }] });
      const f = await render();
      const name = mateTabs(f)[0].querySelector<HTMLElement>('.name')!;
      expect(name.textContent).toContain('🚀');
      expect(getComputedStyle(name).textOverflow).toBe('ellipsis');
    });
  });

  it('teammates_changed_updates_only_that_agents_teammates', async () => {
    const h = setup(twoAgents);
    const f = await render();
    const t = [{ paneId: '%1', name: 'alpha', color: 'blue', status: 'running', done: false }];
    h['teammates']({ agentId: 'a2', teammates: t });
    await settle(f);
    const agents = f.componentInstance.workspaces()[0].agents;
    expect(agents.find((a) => a.id === 'a2')!.teammates).toEqual(t);
    expect(agents.find((a) => a.id === 'a1')!.teammates).toBeUndefined();
    h['teammates']({ agentId: 'a2', teammates: [] });
    await settle(f);
    expect(f.componentInstance.workspaces()[0].agents.find((a) => a.id === 'a2')!.teammates ?? []).toEqual([]);
  });

  it('restart_and_stop_invoke_api', async () => {
    const h = setup(twoAgents);
    const f = await render();
    await openMenu(f, 1, 'restart');
    expect(h.api.restartAgent).toHaveBeenCalledWith('a2');
    await openMenu(f, 1, 'stop');
    expect(h.api.stopAgent).toHaveBeenCalledWith('a2');
  });

  it('pane_mounts_again_when_hmux_revived_its_session', async () => {
    const h = setup(twoAgents);
    const f = await render();
    const key = () => f.componentInstance.paneKey('a1');
    const [before, other] = [key(), f.componentInstance.paneKey('a2')];
    h['paneRestarted']({ agentId: 'a1' });
    await settle(f);
    expect(key()).not.toBe(before);
    expect(f.componentInstance.paneKey('a2')).toBe(other);
  });

  it('command_tab_shows_restart_and_it_restarts', async () => {
    const h = setup({
      workspaces: [{ groups: [], id: 'w1', name: 'Scran', path: '/x', agents: [{ id: 'a1', name: 'api', status: 'idle', kind: 'shell', runName: 'api' }] }],
    });
    const f = await render();
    const btn = rows(f)[0].querySelector('button.restart') as HTMLButtonElement;
    expect(btn).toBeTruthy();
    expect(btn.getAttribute('aria-label')).toBe('Restart api');
    btn.click();
    await settle(f);
    expect(h.api.restartAgent).toHaveBeenCalledWith('a1');
  });

  it('ended_command_tab_keeps_run_again_in_view', async () => {
    setup({
      workspaces: [{ groups: [], id: 'w1', name: 'Scran', path: '/x', agents: [{ id: 'a1', name: 'api', status: 'stopped', kind: 'shell', runName: 'api', runEnd: { code: 0, tookMs: 1000 } }] }],
    });
    const f = await render();
    const btn = rows(f)[0].querySelector('button.restart') as HTMLButtonElement;
    expect(btn.classList.contains('ended')).toBe(true);
    expect(btn.title).toBe('Run again');
    expect(rows(f)[0].querySelector('.sr')!.textContent).toContain('Done');
  });

  it('plain_terminal_tab_has_no_restart', async () => {
    setup({
      workspaces: [{ groups: [], id: 'w1', name: 'Scran', path: '/x', agents: [{ id: 'a1', name: 'zsh', status: 'idle', kind: 'shell' }] }],
    });
    const f = await render();
    expect(rows(f)[0].querySelector('button.restart')).toBeNull();
  });

  it('restart_keeps_status_events_from_the_backend', async () => {
    // The backend emits idle itself; a newer event (a hook saying running)
    // that lands before the invoke resolves must not be clobbered.
    let h: Record<string, (e: any) => void> = {};
    h = setup(twoAgents, {
      restartAgent: vi.fn(async (id: string) => {
        h['status']({ agentId: id, status: 'idle' });
        h['status']({ agentId: id, status: 'running' });
      }),
    });
    const f = await render();
    await openMenu(f, 1, 'restart');
    expect(rows(f)[1].textContent).toContain('Running');
  });

  it('remove_cancelled_makes_no_api_call', async () => {
    const h = setup(twoAgents, {}, false);
    const f = await render();
    await openMenu(f, 1, 'remove');
    for (const m of [h.api.removeAgent, h.api.stopAgent, h.api.restartAgent, h.api.renameAgent]) {
      expect(m).not.toHaveBeenCalled();
    }
    expect(f.componentInstance.error()).toBeNull();
  });

  it('rename_enter_then_blur_saves_once', async () => {
    const h = setup(twoAgents);
    const f = await render();
    await openMenu(f, 0, 'rename');
    const input = renameInput(f);
    input.value = 'builder';
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
    input.dispatchEvent(new FocusEvent('blur'));
    await settle(f);
    expect(h.api.renameAgent).toHaveBeenCalledTimes(1);
  });

  it('new_agent_from_the_board_closes_it_and_selects_the_new_tab', async () => {
    setup(twoAgents);
    const f = await render();
    f.componentInstance.showBoard();
    expect(f.componentInstance.boardOpen()).toBe(true);
    await f.componentInstance.newAgent();
    expect(f.componentInstance.boardOpen()).toBe(false);
    expect(f.componentInstance.selectedId()).not.toBeNull();
  });
  it('shows_error_when_new_agent_fails', async () => {
    setup(twoAgents, {
      createAgent: async () => {
        throw 'tmux new-session failed';
      },
    });
    const f = await render();
    await f.componentInstance.newAgent();
    f.detectChanges();
    expect((f.nativeElement as HTMLElement).textContent).toContain('tmux new-session failed');
  });
  it('status_line_and_project_button_follow_the_selection', async () => {
    const h = setup(twoAgents);
    const f = await render();
    const el = f.nativeElement as HTMLElement;
    const line = () => el.querySelector('.status-line');
    expect(line()?.querySelector('.st')?.textContent).toBe('Running');
    expect(line()?.querySelector('.ws-path')?.textContent).toBe('/x');
    expect(el.querySelector('hmx-project-menu .current')?.textContent).toBe('Scran');
    h['status']({ agentId: 'a1', status: 'needs_you' });
    f.detectChanges();
    await f.whenStable();
    expect(line()?.textContent).toContain('Needs you');
  });

  it('empty_workspace_offers_new_agent', async () => {
    const createAgent = vi.fn(async () => ({ id: 'a9', name: 'agent 9', status: 'idle' }));
    setup({ workspaces: [{ groups: [], id: 'w1', name: 'Scran', path: '/x', agents: [] }] }, { createAgent });
    const f = await render();
    const el = f.nativeElement as HTMLElement;
    const empty = el.querySelector('main .empty');
    expect(empty?.textContent).toContain('No open agents');
    // The title bar still names the project; the + tab button is there.
    expect(el.querySelector('hmx-project-menu .current')?.textContent).toBe('Scran');
    expect(el.querySelector('.status-line .st')).toBeNull();
    expect(el.querySelector('.agent-side button.new')).toBeTruthy();
    expect(rows(f).length).toBe(0);
    (empty!.querySelectorAll('hmx-agent-kind-list .row')[1] as HTMLElement).click();
    await settle(f);
    expect(createAgent).toHaveBeenCalledWith('w1', undefined, 'codex');
    expect(rows(f).length).toBe(1);
  });

  it('workspace_with_only_a_planner_offers_new_agent', async () => {
    setup({ workspaces: [{ groups: [], id: 'w1', name: 'Scran', path: '/x', agents: [{ id: 'pl', name: 'Plan T-9', status: 'idle', kind: 'acp', planOf: 'T-9' } as any] }] });
    const f = await render();
    const empty = (f.nativeElement as HTMLElement).querySelector('main .empty');
    expect(empty?.textContent).toContain('No open agents');
    expect(empty?.querySelector('hmx-agent-kind-list')).toBeTruthy();
  });

  it('no_selection_shows_hint', async () => {
    const h = setup(twoAgents);
    const f = await render();
    h['removed']({ agentId: 'a1' });
    h['removed']({ agentId: 'a2' });
    f.detectChanges();
    await f.whenStable();
    expect((f.nativeElement as HTMLElement).querySelector('main .empty')?.textContent).toContain(
      'No open agents',
    );
    f.componentInstance.workspaces.set(twoAgents.workspaces);
    f.componentInstance.selectedId.set(null);
    f.detectChanges();
    await f.whenStable();
    expect((f.nativeElement as HTMLElement).querySelector('main .empty')?.textContent).toContain(
      'No agent selected',
    );
  });

  describe('workspaces', () => {
    const three: StateDto = {
      selectedWorkspaceId: 'w2',
      workspaces: [
        { groups: [],
          id: 'w1',
          name: 'Remux',
          path: '/r',
          lastAgentId: 'a1',
          agents: [
            { id: 'a1', name: 'r one', status: 'needs_you' },
            { id: 'a2', name: 'r two', status: 'needs_you' },
          ],
        },
        { groups: [],
          id: 'w2',
          name: 'Scran',
          path: '/s',
          lastAgentId: 'b2',
          agents: [
            { id: 'b1', name: 's one', status: 'idle' },
            { id: 'b2', name: 's two', status: 'done' },
            { id: 'b3', name: 's three', status: 'idle' },
          ],
        },
        { groups: [], id: 'w3', name: 'Census', path: '/c', lastAgentId: null, agents: [] },
      ],
    };

    /** Project rows, opening the project menu first if needed. */
    const tiles = (f: any): HTMLElement[] => {
      const el = f.nativeElement as HTMLElement;
      if (!el.querySelector('hmx-project-menu .panel')) {
        el.querySelector<HTMLButtonElement>('hmx-project-menu .trigger')?.click();
        f.detectChanges();
      }
      return projectRows(f);
    };
    const nameOf = (t: HTMLElement) => t.querySelector('.name')!.textContent!.trim();
    const wsName = (f: any) =>
      (f.nativeElement as HTMLElement).querySelector('hmx-project-menu .current')?.textContent?.trim();
    const press = (code: string, mods: KeyboardEventInit) => {
      const ev = new KeyboardEvent('keydown', { code, bubbles: true, cancelable: true, ...mods });
      document.body.dispatchEvent(ev);
      return ev;
    };

    it('project_menu_lists_all_workspaces', async () => {
      setup(three);
      const f = await render();
      (f.nativeElement as HTMLElement).querySelector<HTMLButtonElement>('hmx-project-menu .trigger')!.click();
      await settle(f);
      expect(projectRows(f).length).toBe(3);
      expect(projectRows(f).map((t) => t.querySelector('.name')!.textContent!.trim())).toEqual(['Remux', 'Scran', 'Census']);
      // Initial selection and last agent come from the backend state.
      expect(f.componentInstance.selectedWorkspaceId()).toBe('w2');
      expect(projectRows(f)[1].classList).toContain('current');
      expect(wsName(f)).toBe('Scran');
      expect(f.componentInstance.selectedId()).toBe('b2');
    });

    it('stale_selection_falls_back_to_first', async () => {
      setup({ ...three, selectedWorkspaceId: 'gone' });
      const f = await render();
      expect(wsName(f)).toBe('Remux');
      expect(f.componentInstance.selectedId()).toBe('a1');
    });

    it('switching_workspace_shows_its_agents_and_last_agent', async () => {
      const h = setup(three);
      const f = await render();
      await pickProject(f, 0);
      await settle(f);
      expect(h.api.selectWorkspace).toHaveBeenCalledWith('w1');
      expect(wsName(f)).toBe('Remux');
      expect(rows(f).map((r) => r.querySelector('.name')?.textContent)).toEqual(['r one', 'r two']);
      expect(f.componentInstance.selectedId()).toBe('a1');
      // Pick another agent, go away and come back: it is remembered.
      rows(f)[1].click();
      await settle(f);
      await pickProject(f, 1);
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('b2');
      await pickProject(f, 0);
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('a2');
      // An empty workspace selects no agent and shows the empty state.
      await pickProject(f, 2);
      await settle(f);
      expect(f.componentInstance.selectedId()).toBeNull();
      expect(f.nativeElement.querySelector('main .empty')?.textContent).toContain('No open agents');
    });

    it('picking_the_current_project_does_nothing', async () => {
      const h = setup(three);
      const f = await render();
      await pickProject(f, 1);
      await settle(f);
      expect(h.api.selectWorkspace).not.toHaveBeenCalled();
    });

    it('focus_event_switches_workspace', async () => {
      const h = setup(three);
      const f = await render();
      h['focus']({ agentId: 'a2' });
      await settle(f);
      expect(f.componentInstance.selectedWorkspaceId()).toBe('w1');
      expect(h.api.selectWorkspace).toHaveBeenCalledWith('w1');
      expect(f.componentInstance.selectedId()).toBe('a2');
      expect(wsName(f)).toBe('Remux');
      expect(rows(f).find((r) => r.classList.contains('selected'))?.textContent).toContain('r two');
    });

    it('focus_event_in_current_workspace_does_not_switch', async () => {
      const h = setup(three);
      const f = await render();
      h['focus']({ agentId: 'b3' });
      await settle(f);
      expect(h.api.selectWorkspace).not.toHaveBeenCalled();
      expect(f.componentInstance.selectedId()).toBe('b3');
    });

    it('cmd_digit_selects_agent_in_current_workspace', async () => {
      const h = setup(three);
      const f = await render();
      const ev = press('Digit1', { metaKey: true });
      await settle(f);
      expect(ev.defaultPrevented).toBe(true);
      expect(f.componentInstance.selectedId()).toBe('b1');
      expect(wsName(f)).toBe('Scran');
      expect(h.api.selectWorkspace).not.toHaveBeenCalled();
      press('Digit3', { metaKey: true });
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('b3');
      // Out of range (Scran has three agents): nothing happens (still swallowed).
      const out = press('Digit9', { metaKey: true });
      await settle(f);
      expect(out.defaultPrevented).toBe(true);
      expect(f.componentInstance.selectedId()).toBe('b3');
      expect(wsName(f)).toBe('Scran');
      // No modifier: not a shortcut.
      const plain = press('Digit1', {});
      await settle(f);
      expect(plain.defaultPrevented).toBe(false);
      expect(f.componentInstance.selectedId()).toBe('b3');
      expect(h.api.selectWorkspace).not.toHaveBeenCalled();
      f.destroy();
    });

    it('alt_cmd_digit_switches_workspace', async () => {
      const h = setup(three);
      const f = await render();
      const ev = press('Digit1', { metaKey: true, altKey: true });
      await settle(f);
      expect(ev.defaultPrevented).toBe(true);
      expect(wsName(f)).toBe('Remux');
      expect(h.api.selectWorkspace).toHaveBeenCalledWith('w1');
      press('Digit3', { metaKey: true, altKey: true });
      await settle(f);
      expect(wsName(f)).toBe('Census');
      // Out of range: nothing happens (still swallowed).
      const out = press('Digit9', { metaKey: true, altKey: true });
      await settle(f);
      expect(out.defaultPrevented).toBe(true);
      expect(wsName(f)).toBe('Census');
      // No modifier: not a shortcut.
      const plain = press('Digit1', {});
      await settle(f);
      expect(plain.defaultPrevented).toBe(false);
      expect(wsName(f)).toBe('Census');
      f.destroy();
    });

    it('shortcuts_ignored_while_renaming', async () => {
      const h = setup(three);
      const f = await render();
      await openMenu(f, 0, 'rename');
      const input = renameInput(f);
      expect(document.activeElement).toBe(input);
      const ev = press('Digit1', { metaKey: true });
      await settle(f);
      expect(ev.defaultPrevented).toBe(false);
      expect(wsName(f)).toBe('Scran');
      expect(h.api.selectWorkspace).not.toHaveBeenCalled();
      // xterm's helper textarea does not count as typing in a field.
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
      await settle(f);
      const ta = document.createElement('textarea');
      ta.className = 'xterm-helper-textarea';
      document.body.appendChild(ta);
      ta.focus();
      press('Digit1', { metaKey: true, altKey: true });
      await settle(f);
      expect(wsName(f)).toBe('Remux');
      ta.remove();
      // Nor does a Claude tab's message box, which always has focus there.
      const box = document.createElement('textarea');
      box.dataset['appShortcuts'] = '';
      document.body.appendChild(box);
      box.focus();
      const ev2 = press('Digit2', { metaKey: true, altKey: true });
      await settle(f);
      expect(ev2.defaultPrevented).toBe(true);
      expect(wsName(f)).not.toBe('Remux');
      box.remove();
      f.destroy();
    });

    it('shortcut_listener_removed_on_destroy', async () => {
      const h = setup(three);
      const f = await render();
      f.destroy();
      press('Digit1', { metaKey: true });
      await new Promise((r) => setTimeout(r));
      expect(h.api.selectWorkspace).not.toHaveBeenCalled();
    });

    it('first_run_choose_folder_creates_and_selects', async () => {
      const created = { id: 'w9', name: 'proj', path: '/p/proj', agents: [], lastAgentId: null };
      const createWorkspace = vi.fn(async () => created);
      const h = setup({ workspaces: [], selectedWorkspaceId: null }, { createWorkspace });
      h.api.pickFolder.mockImplementation(async () => '/p/proj');
      const f = await render();
      const el = f.nativeElement as HTMLElement;
      expect(el.querySelector('.create input')).toBeNull();
      const btn = el.querySelector('.create button.primary') as HTMLButtonElement;
      expect(btn.textContent).toContain('Choose folder');
      btn.click();
      await settle(f);
      expect(h.api.pickFolder).toHaveBeenCalled();
      expect(createWorkspace).toHaveBeenCalledWith('', '/p/proj');
      expect(f.componentInstance.selectedWorkspaceId()).toBe('w9');
      expect(wsName(f)).toBe('proj');
      expect(tiles(f).length).toBe(1);
    });

    describe('a new project is not trusted yet', () => {
      const created = { id: 'w9', name: 'proj', path: '/p/proj', agents: [], lastAgentId: null, groups: [], isRepo: true, trusted: false };
      const button = (el: HTMLElement, text: string) =>
        [...el.querySelectorAll('button')].find((b) => b.textContent!.trim() === text) as HTMLButtonElement | undefined;
      const add = async () => {
        const gitStatus = vi.fn(async (_id: string) => null);
        const h = setup(three, { createWorkspace: vi.fn(async () => created), gitStatus });
        h.api.pickFolder.mockImplementation(async () => '/p/proj');
        const f = await render();
        await f.componentInstance.addWorkspace();
        await settle(f);
        return { h, f, el: f.nativeElement as HTMLElement, gitStatus };
      };

      it('asks, and Not now leaves git and the board off behind a pill', async () => {
        const { h, f, el, gitStatus } = await add();
        const dlg = el.querySelector('hmx-confirm-dialog')!;
        expect(dlg.textContent).toContain('Trust this folder?');
        expect(dlg.textContent).toContain('/p/proj');
        button(el, 'Not now')!.click();
        await settle(f);
        expect(el.querySelector('hmx-confirm-dialog')).toBeNull();
        expect(h.api.trustWorkspace).not.toHaveBeenCalled();
        expect(el.querySelector('hmx-git-pill')).toBeNull();
        expect(gitStatus.mock.calls.some(([id]) => id === 'w9')).toBe(false);
        expect(f.componentInstance.boardAvailable()).toBe(false);
        expect(f.componentInstance.gitAvailable()).toBe(false);
        expect(f.componentInstance.filesAvailable()).toBe(true);
        button(el, 'Not trusted')!.click();
        await settle(f);
        expect(el.querySelector('hmx-confirm-dialog')).not.toBeNull();
      });

      it('Trust folder turns them on', async () => {
        const { h, f, el, gitStatus } = await add();
        button(el, 'Trust folder')!.click();
        await settle(f);
        expect(h.api.trustWorkspace).toHaveBeenCalledWith('w9');
        expect(el.querySelector('hmx-confirm-dialog')).toBeNull();
        expect(button(el, 'Not trusted')).toBeUndefined();
        expect(gitStatus).toHaveBeenCalledWith('w9');
        expect(f.componentInstance.boardAvailable()).toBe(true);
      });
    });

    it('add_project_on_a_remote_browses_there_and_creates_on_that_connection', async () => {
      const created = { id: 'wr', name: 'api', path: '/home/dev/api', agents: [], lastAgentId: null };
      const createWorkspace = vi.fn(async () => created);
      const h = setup(three, { createWorkspace, fsList: vi.fn(async () => ({ path: '/home/dev', parent: '/home', entries: [] })) });
      h.remotes.remotes.set([{ id: 'r1', name: 'Box', sshHost: 'box', daemonPort: 7777 }]);
      const f = await render();
      await f.componentInstance.addWorkspace('r1');
      await settle(f); // the dialog loads on demand
      await settle(f); // and then lists the folder
      const el = f.nativeElement as HTMLElement;
      expect(h.api.pickFolder).not.toHaveBeenCalled();
      expect(el.querySelector('hmx-remote-folder-dialog')).not.toBeNull();
      const choose = Array.from(el.querySelectorAll('hmx-remote-folder-dialog button')).find((b) => b.textContent!.trim() === 'Choose this folder') as HTMLButtonElement;
      choose.click();
      await settle(f);
      expect(createWorkspace).toHaveBeenCalledWith('', '/home/dev', 'r1');
      expect(el.querySelector('hmx-remote-folder-dialog')).toBeNull();
      expect(f.componentInstance.selectedWorkspaceId()).toBe('wr');
      expect(f.componentInstance.workspaces().find((w) => w.id === 'wr')?.connectionId).toBe('r1');
    });

    it('choose_folder_cancel_does_nothing', async () => {
      const createWorkspace = vi.fn(async () => ({}));
      const h = setup({ workspaces: [], selectedWorkspaceId: null }, { createWorkspace });
      const f = await render();
      (f.nativeElement.querySelector('.create button.primary') as HTMLButtonElement).click();
      await settle(f);
      expect(h.api.pickFolder).toHaveBeenCalled();
      expect(createWorkspace).not.toHaveBeenCalled();
      expect(f.componentInstance.error()).toBeNull();
      expect(f.nativeElement.querySelector('.create')).toBeTruthy();
    });

    it('shows_error_when_create_workspace_fails', async () => {
      const h = setup(
        { workspaces: [] },
        {
          createWorkspace: async () => {
            throw '/nope is not an existing directory';
          },
        },
      );
      h.api.pickFolder.mockImplementation(async () => '/nope');
      const f = await render();
      (f.nativeElement.querySelector('.create button.primary') as HTMLButtonElement).click();
      await settle(f);
      expect((f.nativeElement as HTMLElement).textContent).toContain('/nope is not an existing directory');
    });

    it('add_project_picks_folder_and_switches_to_existing_on_dedupe', async () => {
      // The backend returns the existing workspace for a known folder.
      const createWorkspace = vi.fn(async () => three.workspaces[0]);
      const h = setup(three, { createWorkspace });
      h.api.pickFolder.mockImplementation(async () => '/r/');
      const f = await render();
      (f.nativeElement.querySelector('hmx-project-menu .trigger') as HTMLButtonElement).click();
      await settle(f);
      (f.nativeElement.querySelector('hmx-project-menu .row.add') as HTMLElement).click();
      await settle(f);
      expect(createWorkspace).toHaveBeenCalledWith('', '/r/');
      expect(tiles(f).length).toBe(3);
      expect(wsName(f)).toBe('Remux');
      expect(f.componentInstance.selectedId()).toBe('a1');
    });

    it('a reorder shows at once, survives a stale refetch, and is saved in turn', async () => {
      const saves: (() => void)[] = [];
      const reorderWorkspaces = vi.fn(() => new Promise<void>((r) => saves.push(r)));
      const h = setup(three, { reorderWorkspaces });
      const f = await render();
      const ids = () => f.componentInstance.workspaces().map((w) => w.id);
      f.componentInstance.reorderWorkspaces(['w3', 'w1', 'w2']);
      f.componentInstance.reorderWorkspaces(['w3', 'w2', 'w1']);
      await settle(f);
      expect(ids()).toEqual(['w3', 'w2', 'w1']);
      expect(reorderWorkspaces).toHaveBeenCalledTimes(1);
      await (f.componentInstance as any).refetch(); // the backend still has the old order
      expect(ids()).toEqual(['w3', 'w2', 'w1']);
      saves[0]();
      await settle(f);
      expect(reorderWorkspaces).toHaveBeenLastCalledWith(['w3', 'w2', 'w1']);
      saves[1]();
      expect(h).toBeTruthy();
    });

    it('a failed reorder says so and goes back to the saved order', async () => {
      setup(three, { reorderWorkspaces: vi.fn(async () => { throw 'nope'; }) });
      const f = await render();
      f.componentInstance.reorderWorkspaces(['w3', 'w2', 'w1']);
      await settle(f);
      expect(f.componentInstance.workspaces().map((w) => w.id)).toEqual(['w1', 'w2', 'w3']);
      expect(f.componentInstance.error()).toContain('Could not reorder workspaces: nope');
    });

    it('the workspace menu stars a workspace; a failed save says so and undoes it', async () => {
      const h = setup(three);
      const f = await render();
      const fav = () => !!f.componentInstance.workspaces()[0].favorite;
      tiles(f)[0].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      wsMenu.handlers!.favorite!();
      expect(fav()).toBe(true);
      expect(h.api.setFavorite).toHaveBeenCalledWith('w1', true);
      h.api.setFavorite.mockRejectedValueOnce('nope');
      await f.componentInstance.toggleFavorite(f.componentInstance.workspaces()[0]);
      expect(f.componentInstance.error()).toContain('Could not update favorites: nope');
    });

    it('the workspace menu moves a workspace one place', async () => {
      const h = setup(three);
      const f = await render();
      tiles(f)[0].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      expect(wsMenu.handlers!.move!.up).toBeNull();
      wsMenu.handlers!.move!.down!();
      await settle(f);
      expect(h.api.reorderWorkspaces).toHaveBeenCalledWith(['w2', 'w1', 'w3']);
    });

    it('removing_current_workspace_selects_next', async () => {
      const h = setup(three);
      const f = await render();
      tiles(f)[1].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      expect(wsMenu.open).toHaveBeenCalledWith(expect.objectContaining({ id: 'w2' }), expect.anything());
      wsMenu.handlers!.remove();
      await settle(f);
      expect(wsMenu.confirmRemove).toHaveBeenCalledWith(expect.objectContaining({ id: 'w2' }));
      expect(h.api.removeWorkspace).toHaveBeenCalledWith('w2');
      expect(tiles(f).map(nameOf)).toEqual(['Remux', 'Census']);
      expect(wsName(f)).toBe('Census');
      expect(f.componentInstance.selectedId()).toBeNull();
      // The backend's events for the same removal are harmless.
      for (const id of ['b1', 'b2', 'b3']) h['removed']({ agentId: id });
      h['wsRemoved']({ workspaceId: 'w2' });
      await settle(f);
      expect(wsName(f)).toBe('Census');
      // Removing the last one in the list selects the previous one.
      h['wsRemoved']({ workspaceId: 'w3' });
      await settle(f);
      expect(wsName(f)).toBe('Remux');
      expect(f.componentInstance.selectedId()).toBe('a1');
      // None left: the first-run card.
      h['wsRemoved']({ workspaceId: 'w1' });
      await settle(f);
      expect(f.nativeElement.querySelector('.create')).toBeTruthy();
    });

    it('removing_workspace_never_selects_a_removed_agent', async () => {
      let resolve!: () => void;
      const h = setup(three, {
        removeWorkspace: vi.fn(() => new Promise<void>((r) => (resolve = r))),
      });
      const f = await render();
      expect(f.componentInstance.selectedId()).toBe('b2');
      const seen: (string | null)[] = [];
      tiles(f)[1].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      wsMenu.handlers!.remove();
      await settle(f);
      expect(h.api.removeWorkspace).toHaveBeenCalledWith('w2');
      // The backend emits agent-removed for each agent before the invoke resolves.
      for (const id of ['b1', 'b2', 'b3']) {
        h['removed']({ agentId: id });
        await settle(f);
        seen.push(f.componentInstance.selectedAgent()?.id ?? null);
        expect(f.nativeElement.querySelector('hmx-terminal-pane')).toBeNull();
      }
      expect(seen.some((id) => id === 'b1' || id === 'b2' || id === 'b3')).toBe(false);
      h['wsRemoved']({ workspaceId: 'w2' });
      resolve();
      await settle(f);
      expect(wsName(f)).toBe('Census');
    });

    it('refetch_keeps_newer_agent_status', async () => {
      let calls = 0;
      let resolveLate!: (s: StateDto) => void;
      const h = setup(three, {
        getState: vi.fn(() => {
          calls++;
          if (calls === 1) return Promise.resolve(three);
          return new Promise<StateDto>((r) => (resolveLate = r));
        }),
      });
      const f = await render();
      h['wsChanged']({});
      await settle(f);
      h['status']({ agentId: 'b1', status: 'needs_you' });
      await settle(f);
      resolveLate(three); // older snapshot: b1 idle
      await settle(f);
      const b1 = f.componentInstance.workspaces()[1].agents.find((a) => a.id === 'b1');
      expect(b1?.status).toBe('needs_you');
      // A later refetch with no newer event takes the snapshot as-is.
      h['wsChanged']({});
      await settle(f);
      resolveLate(three);
      await settle(f);
      const b1b = f.componentInstance.workspaces()[1].agents.find((a) => a.id === 'b1');
      expect(b1b?.status).toBe('idle');
    });

    it('a_link_resync_refetches_the_state', async () => {
      const getState = vi.fn(async () => three);
      const h = setup(three, { getState });
      const f = await render();
      const before = getState.mock.calls.length;
      h['resync']({});
      await settle(f);
      expect(getState.mock.calls.length).toBe(before + 1);
    });

    const settings = (over: object = {}) => ({ claudeArgs: '', banners: true, sound: true, fontSize: 15, hmuxStatusline: false, usageMeter: true, usageBackground: true, usagePollMins: 1, theme: 'dark', ...over });
    const down = async () => {
      throw 'no server';
    };

    it('a_recovery_clears_the_load_error', async () => {
      const getState = vi.fn(async () => three);
      getState.mockRejectedValueOnce('no server');
      const h = setup(three, { getState });
      const f = await render();
      expect(f.componentInstance.error()).toBe('Could not load workspaces: no server');
      h['resync']({});
      await settle(f);
      expect(f.componentInstance.error()).toBeNull();
    });

    it('a_refetch_leaves_other_errors', async () => {
      const h = setup(three, {});
      const f = await render();
      f.componentInstance.error.set('Could not save layout: x');
      h['resync']({});
      await settle(f);
      expect(f.componentInstance.error()).toBe('Could not save layout: x');
    });

    it('a_resync_loads_what_never_loaded', async () => {
      const appVersion = vi.fn(async () => '0.2.0').mockImplementationOnce(down);
      const appFlavor = vi.fn(async () => 'qa').mockImplementationOnce(down);
      const getSettings = vi.fn(async () => settings()).mockImplementationOnce(down);
      const getUsage = vi.fn(async (): Promise<unknown> => ({ observedMs: 1 })).mockImplementationOnce(down);
      const getUsageStatus = vi.fn(async () => ({ nextCheckMs: 5, backingOff: false })).mockImplementationOnce(down);
      const updateAvailable = vi.fn(async (): Promise<unknown> => ({ version: '9.9.9' })).mockImplementationOnce(down);
      const h = setup(three, { appVersion, appFlavor, getSettings, getUsage, updateAvailable });
      h.api.getUsageStatus = getUsageStatus as never;
      const f = await render();
      const c = f.componentInstance as any;
      h['resync']({});
      await settle(f);
      expect(c.version()).toBe('0.2.0');
      expect(c.flavorTag()?.label).toBe('QA');
      expect(c.settings().fontSize).toBe(15);
      expect(c.usage()).toEqual({ observedMs: 1 });
      expect(c.usageStatus()).toEqual({ nextCheckMs: 5, backingOff: false });
      expect(c.update()).toEqual({ version: '9.9.9' });
    });

    it('a_resync_asks_for_the_model_list_once', async () => {
      const claudeModels = vi.fn(async () => [{ value: 'haiku', name: 'Haiku 5.5' }]).mockImplementationOnce(down);
      const h = setup(three, { claudeModels });
      const f = await render();
      expect(modelByValue('haiku')?.label).not.toBe('Haiku 5.5');
      h['resync']({});
      await settle(f);
      expect(claudeModels).toHaveBeenCalledTimes(2);
      expect(modelByValue('haiku')?.label).toBe('Haiku 5.5');
    });

    it('a_resync_reads_settings_again_and_nothing_else_already_loaded', async () => {
      const appVersion = vi.fn(async () => '0.1.0');
      const updateAvailable = vi.fn(async (): Promise<unknown> => null);
      const getSettings = vi.fn(async () => settings());
      const h = setup(three, { appVersion, updateAvailable, getSettings });
      const f = await render();
      const c = f.componentInstance;
      const before = c.settings();
      h['resync']({});
      await settle(f);
      expect(getSettings).toHaveBeenCalledTimes(2);
      expect(appVersion).toHaveBeenCalledTimes(1);
      expect(updateAvailable).toHaveBeenCalledTimes(1);
      expect(c.settings()).toBe(before); // unchanged: an open Settings keeps its edit
      getSettings.mockResolvedValueOnce(settings({ fontSize: 16 }));
      h['resync']({});
      await settle(f);
      expect(c.settings().fontSize).toBe(16);
    });

    it('a_settings_read_never_undoes_a_change_made_meanwhile', async () => {
      const getSettings = vi.fn(async () => settings());
      const h = setup(three, { getSettings });
      const f = await render();
      const c = f.componentInstance;
      let land!: (s: ReturnType<typeof settings>) => void;
      getSettings.mockImplementationOnce(() => new Promise((r) => (land = r)));
      h['resync']({});
      c.settings.update((s) => ({ ...s, fontSize: 18 }));
      land(settings());
      await settle(f);
      expect(c.settings().fontSize).toBe(18);
    });

    it('a_resync_repeats_what_is_on_screen', async () => {
      const h = setup(three, {});
      const f = await render();
      f.componentInstance.boardOpen.set(true);
      await settle(f);
      claimPaneFocus(h.api, 'a1');
      h.api.setOverlayOpen.mockClear();
      h.api.setFocusedAgent.mockClear();
      const dark = h.api.setSystemDark.mock.lastCall as unknown[];
      h.api.setSystemDark.mockClear();
      h['resync']({});
      expect(h.api.setSystemDark.mock.calls).toEqual([dark]);
      expect(h.api.setOverlayOpen).toHaveBeenCalledWith(true);
      expect(h.api.setFocusedAgent).toHaveBeenCalledWith('a1');
      expect(h.api.setOverlayOpen.mock.invocationCallOrder[0]).toBeLessThan(h.api.setFocusedAgent.mock.invocationCallOrder[0]);
    });

    it('a_remote_banner_is_shown_by_this_machine', async () => {
      const h = setup(three, {});
      await render();
      const b = { agentId: 'b1', title: 'Done', body: 'built', sound: true };
      h['remoteBanner'](b);
      expect(h.api.showBanner).toHaveBeenCalledWith(b);
    });

    it('remove_workspace_cancelled_keeps_it', async () => {
      const h = setup(three, {}, false);
      const f = await render();
      tiles(f)[0].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      wsMenu.handlers!.remove();
      await settle(f);
      expect(h.api.removeWorkspace).not.toHaveBeenCalled();
      expect(tiles(f).length).toBe(3);
    });

    it('removing_hidden_workspace_keeps_selection', async () => {
      const h = setup(three);
      const f = await render();
      h['removed']({ agentId: 'a1' });
      h['removed']({ agentId: 'a2' });
      h['wsRemoved']({ workspaceId: 'w1' });
      await settle(f);
      expect(wsName(f)).toBe('Scran');
      expect(f.componentInstance.selectedId()).toBe('b2');
    });

    it('agent_removal_selects_within_its_own_workspace', async () => {
      const h = setup(three);
      const f = await render();
      f.componentInstance.select('b3');
      h['removed']({ agentId: 'b3' });
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('b2');
    });

    it('reveal_calls_api', async () => {
      const h = setup(three);
      const f = await render();
      tiles(f)[2].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      wsMenu.handlers!.reveal();
      await settle(f);
      expect(h.api.revealWorkspace).toHaveBeenCalledWith('w3');
    });

    it('enable_board_asks_then_runs_git_init_and_refetches', async () => {
      const getState = vi.fn(async () => three);
      const boardGitInit = vi.fn(async () => {});
      setup(three, { getState, boardGitInit });
      const f = await render();
      tiles(f)[2].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      const before = getState.mock.calls.length;
      wsMenu.handlers!.enableBoard!();
      await settle(f);
      expect(wsMenu.confirmGitInit).toHaveBeenCalledWith(expect.objectContaining({ id: 'w3' }));
      expect(boardGitInit).toHaveBeenCalledWith('w3');
      expect(getState.mock.calls.length).toBe(before + 1);
    });

    it('enable_board_declined_does_nothing', async () => {
      const boardGitInit = vi.fn(async () => {});
      setup(three, { boardGitInit }, false);
      const f = await render();
      tiles(f)[2].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      wsMenu.handlers!.enableBoard!();
      await settle(f);
      expect(boardGitInit).not.toHaveBeenCalled();
    });

    it('rename_workspace_inline', async () => {
      const h = setup(three);
      const f = await render();
      tiles(f)[0].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      wsMenu.handlers!.rename();
      await settle(f);
      // Renaming a hidden workspace shows it first.
      expect(f.componentInstance.selectedWorkspaceId()).toBe('w1');
      const input = f.nativeElement.querySelector('input.ws-rename') as HTMLInputElement;
      expect(input).toBeTruthy();
      expect(input.value).toBe('Remux');
      expect(document.activeElement).toBe(input);
      input.value = '  Remux 2 ';
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
      input.dispatchEvent(new FocusEvent('blur'));
      await settle(f);
      expect(h.api.renameWorkspace).toHaveBeenCalledTimes(1);
      expect(h.api.renameWorkspace).toHaveBeenCalledWith('w1', '  Remux 2 ');
      expect(f.nativeElement.querySelector('input.ws-rename')).toBeNull();
      expect(wsName(f)).toBe('Remux 2');
      expect(nameOf(tiles(f)[0])).toBe('Remux 2');
      // Escape cancels.
      tiles(f)[0].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      wsMenu.handlers!.rename();
      await settle(f);
      const again = f.nativeElement.querySelector('input.ws-rename') as HTMLInputElement;
      again.value = 'nope';
      again.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
      again.dispatchEvent(new FocusEvent('blur'));
      await settle(f);
      expect(h.api.renameWorkspace).toHaveBeenCalledTimes(1);
      expect(wsName(f)).toBe('Remux 2');
    });

    it('rename_workspace_while_settings_open_shows_the_field', async () => {
      setup(three);
      const f = await render();
      f.componentInstance.toggleSettings();
      await settle(f);
      tiles(f)[1].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      wsMenu.handlers!.rename();
      await settle(f);
      expect(f.componentInstance.settingsOpen()).toBe(false);
      const input = f.nativeElement.querySelector('.chrome input.ws-rename') as HTMLInputElement;
      expect(input?.value).toBe('Scran');
    });

    it('empty_workspace_header_shows_project', async () => {
      setup(three);
      const f = await render();
      await pickProject(f, 2);
      await settle(f);
      expect(wsName(f)).toBe('Census');
      expect(rows(f).length).toBe(0);
      expect(f.nativeElement.querySelector('main .empty')?.textContent).toContain('No open agents');
    });

    it('workspaces_changed_refetches_and_keeps_selection', async () => {
      let state: StateDto = three;
      const h = setup(three, { getState: async () => structuredClone(state) });
      const f = await render();
      rows(f)[2].click();
      await settle(f);
      state = {
        selectedWorkspaceId: 'w1',
        workspaces: [
          ...three.workspaces,
          { groups: [], id: 'w4', name: 'Tandem', path: '/t', lastAgentId: null, agents: [] },
        ],
      };
      h['wsChanged']({});
      await settle(f);
      expect(tiles(f).length).toBe(4);
      expect(wsName(f)).toBe('Scran');
      expect(f.componentInstance.selectedId()).toBe('b3');
      // The selected workspace went away elsewhere: fall back to the backend's.
      state = { selectedWorkspaceId: 'w1', workspaces: [three.workspaces[0]] };
      h['wsChanged']({});
      await settle(f);
      expect(wsName(f)).toBe('Remux');
      expect(f.componentInstance.selectedId()).toBe('a1');
    });
  });

  describe('redesign', () => {
    const el = (f: any) => f.nativeElement as HTMLElement;
    const press = (init: KeyboardEventInit, target: EventTarget = document.body) => {
      const ev = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init });
      target.dispatchEvent(ev);
      return ev;
    };
    const multi: StateDto = {
      selectedWorkspaceId: 'w1',
      workspaces: [
        { groups: [],
          id: 'w1',
          name: 'Remux',
          path: '/Users/me/dev/remux',
          agents: [
            { id: 'a1', name: 'sync', status: 'running', statusChangedMs: 1_000_000 },
            { id: 'a2', name: 'notes', status: 'done', statusChangedMs: 1_000_000 },
          ],
        },
        { groups: [],
          id: 'w2',
          name: 'Scran',
          path: '/Users/me/dev/scran',
          agents: [
            { id: 'b1', name: 'pantry', status: 'needs_you' },
            { id: 'b2', name: 'garden', status: 'needs_you' },
          ],
        },
      ],
    };

    it('title_bar_has_no_rail_and_offers_palette_and_settings', async () => {
      setup(multi);
      const f = await render();
      expect(el(f).querySelector('hmx-workspace-rail')).toBeNull();
      const chrome = el(f).querySelector('.chrome')!;
      expect(chrome.querySelector('hmx-project-menu')).toBeTruthy();
      expect(chrome.querySelector('.divider')).toBeTruthy();
      const pal = chrome.querySelector<HTMLButtonElement>('button.palette-btn')!;
      expect(pal.textContent).toContain('⌘K');
      expect(pal.getAttribute('aria-label')).toBe('Command palette');
      pal.click();
      await settle(f);
      expect(el(f).querySelector('hmx-command-palette')).toBeTruthy();
      chrome.querySelector<HTMLButtonElement>('button.settings')!.click();
      await settle(f);
      // Settings and the palette are never both open.
      expect(el(f).querySelector('hmx-command-palette')).toBeNull();
      expect(el(f).querySelector('hmx-settings-panel')).toBeTruthy();
    });

    it('cmd_k_toggles_the_palette_and_its_items_cover_agents_projects_actions', async () => {
      // The done tab finished a minute ago, so it is still Active.
      vi.useFakeTimers({ toFake: ['Date'] });
      vi.setSystemTime(1_060_000);
      setup(multi);
      const f = await render();
      const ev = press({ code: 'KeyK', key: 'k', metaKey: true });
      await settle(f);
      expect(ev.defaultPrevented).toBe(true);
      const ids = f.componentInstance.paletteItems().map((i) => i.id);
      expect(ids).toEqual([
        // Active tabs from every project first: needs you, done, running.
        'agent:b1', 'agent:b2', 'agent:a2', 'agent:a1', 'ws:w1', 'ws:w2',
        'new:acp', 'new:codex', 'new:grok', 'new:shell', 'add-agent', 'add', 'edit-commands', 'add-command', 'overview', 'board', 'new:ticket', 'usage-history', 'settings', 'files',
      ]);
      expect(el(f).querySelector('hmx-command-palette input')).toBe(document.activeElement);
      press({ code: 'KeyK', key: 'k', metaKey: true }, document.activeElement!);
      await settle(f);
      expect(el(f).querySelector('hmx-command-palette')).toBeNull();
      vi.useRealTimers();
    });

    describe('new ticket', () => {
      afterEach(() => {
        TestBed.inject(BoardService).clearDraft('w1');
        localStorage.clear();
      });
      const ticketCreate = vi.fn(async () => ({ id: 9, updatedMs: 1 }));
      const start = async () => {
        localStorage.clear();
        ticketCreate.mockClear();
        setup(multi, { ticketCreate, ticketUpdate: vi.fn(async () => {}), onBoardChanged: vi.fn(async () => () => {}), onFileDrop: vi.fn(async () => () => {}) });
        const f = await render();
        document.body.appendChild(f.nativeElement);
        return { f, app: f.componentInstance, tabs: TestBed.inject(TicketTabsService), editor: TestBed.inject(TicketEditorService), drafts: TestBed.inject(ChatDrafts) };
      };
      const typeIn = async (f: any, text: string) => {
        press({ code: 'KeyK', key: 'k', metaKey: true });
        await settle(f);
        const input = el(f).querySelector<HTMLInputElement>('hmx-command-palette input')!;
        input.value = text;
        input.dispatchEvent(new Event('input'));
        await settle(f);
        return [...el(f).querySelectorAll<HTMLElement>('hmx-command-palette .item')].slice(-2);
      };
      const ticketTab = (f: any) => el(f).querySelector<HTMLElement>('.ticket-tab')!;

      it('⌘K New ticket opens the blank tab and creates nothing', async () => {
        const { f, app, tabs } = await start();
        press({ code: 'KeyK', key: 'k', metaKey: true });
        await settle(f);
        app.paletteItems().find((i) => i.id === 'new:ticket')!.run();
        await settle(f);
        expect(el(f).querySelector('hmx-command-palette')).toBeNull();
        expect(tabs.active()).toEqual({ ws: 'w1', id: 0 });
        expect(ticketTab(f).textContent!.trim()).toBe('New ticket');
        expect(ticketTab(f).title).toBe('New ticket');
        app.newTicket();
        await settle(f);
        expect(tabs.tabs('w1')).toEqual([0]);
        expect(ticketCreate).not.toHaveBeenCalled();
      });

      it('Write “…” puts the text in the title', async () => {
        const { f, editor, tabs } = await start();
        const [write] = await typeIn(f, 'snooze needs-you toast');
        expect(write.textContent).toContain('Write “snooze needs-you toast”');
        write.click();
        await settle(f);
        expect(tabs.active()).toEqual({ ws: 'w1', id: 0 });
        expect(editor.session('w1', 0).text().title).toBe('snooze needs-you toast');
        editor.session('w1', 0).drop();
      });

      it('Plan “…” with Claude opens it to plan', async () => {
        const { f, tabs, drafts } = await start();
        const [, plan] = await typeIn(f, 'snooze needs-you toast');
        expect(plan.textContent).toContain('Plan “snooze needs-you toast” with Claude');
        plan.click();
        await settle(f);
        expect(tabs.wantsPlan('w1', 0)).toBe(true);
        expect(drafts.get(tabs.keyOf('w1', 0))).toBe('snooze needs-you toast');
      });

      it('words already on the blank page become a ticket before new ones', async () => {
        const { f, app, editor, tabs } = await start();
        editor.session('w1', 0).set('title', 'First');
        tabs.openNew('w1');
        app.newTicket({ title: 'Second' });
        await settle(f);
        expect(ticketCreate).toHaveBeenCalledTimes(1);
        expect(tabs.tabs('w1')).toEqual([9, 0]);
        expect(editor.session('w1', 0).text().title).toBe('Second');
        editor.session('w1', 0).drop();
      });

      it('an unsent message on the blank page is kept when another is planned', async () => {
        const { f, app, tabs, drafts } = await start();
        drafts.set(tabs.keyOf('w1', 0), 'half an idea');
        app.newTicket({ plan: 'Second' });
        await settle(f);
        expect(ticketCreate).toHaveBeenCalledExactlyOnceWith('w1', 'half an idea', 'half an idea', '', [], true);
        expect(drafts.get(tabs.keyOf('w1', 0))).toBe('Second');
      });

      it('⌘K words wait in Claude\'s box when the old page cannot be saved', async () => {
        const { f, app, editor, tabs, drafts } = await start();
        editor.session('w1', 0).set('title', 'First');
        ticketCreate.mockRejectedValueOnce(new Error('disk full'));
        drafts.set(tabs.keyOf('w1', 0), 'half a thought');
        app.newTicket({ title: 'Second' });
        await settle(f);
        expect(editor.session('w1', 0).text().title).toBe('First');
        expect(drafts.get(tabs.keyOf('w1', 0))).toBe('half a thought\n\nSecond');
        editor.session('w1', 0).drop();
      });

      it('a restored tab closed unopened saves its words', async () => {
        const { f, app } = await start();
        TestBed.inject(BoardService).patchDraft('w1', { title: 'Left over' });
        TestBed.inject(TicketTabsService).restoreNew('w1');
        await settle(f);
        el(f).querySelector<HTMLButtonElement>('.ticket-tab .close')!.click();
        await settle(f);
        expect(ticketCreate).toHaveBeenCalledTimes(1);
        expect(app.ticketTabOpen()).toBeNull();
      });

      it('Esc in ⌘K gives the caret back to the ticket', async () => {
        const { f, app } = await start();
        app.newTicket();
        await settle(f);
        const field = el(f).querySelector('hmx-ticket-page')!.appendChild(document.createElement('textarea'));
        field.dataset['appShortcuts'] = '';
        field.focus();
        press({ code: 'KeyK', key: 'k', metaKey: true }, field);
        await settle(f);
        press({ key: 'Escape' }, document.activeElement!);
        await settle(f);
        expect(el(f).querySelector('hmx-command-palette')).toBeNull();
        expect(document.activeElement).toBe(field);
      });

      it('becoming a ticket keeps the page and the tab', async () => {
        const { f, app, tabs } = await start();
        app.newTicket();
        await settle(f);
        const page = el(f).querySelector('hmx-ticket-page');
        const tab = ticketTab(f);
        tabs.promote('w1', 42);
        await settle(f);
        expect(el(f).querySelector('hmx-ticket-page')).toBe(page);
        expect(ticketTab(f)).toBe(tab);
        expect(tab.textContent).toContain('T-42');
      });

      it('closing a blank tab leaves nothing; an unsent message is saved', async () => {
        const { f, app, tabs, drafts } = await start();
        app.newTicket();
        await settle(f);
        el(f).querySelector<HTMLButtonElement>('.ticket-tab .close')!.click();
        await settle(f);
        expect(tabs.tabs('w1')).toEqual([]);
        expect(ticketCreate).not.toHaveBeenCalled();
        app.newTicket();
        await settle(f);
        drafts.set(tabs.keyOf('w1', 0), 'half an idea');
        el(f).querySelector<HTMLButtonElement>('.ticket-tab .close')!.click();
        await settle(f);
        expect(ticketCreate).toHaveBeenCalledTimes(1);
        expect(tabs.tabs('w1')).toEqual([]);
      });

      it('a tab that cannot be saved stays, and is shown', async () => {
        const { f, app, tabs, editor } = await start();
        editor.session('w1', 0).set('title', 'Keep me');
        tabs.restoreNew('w1');
        ticketCreate.mockRejectedValueOnce(new Error('disk full'));
        await settle(f);
        el(f).querySelector<HTMLButtonElement>('.ticket-tab .close')!.click();
        await settle(f);
        expect(app.ticketTabOpen()).toBe(0);
        editor.session('w1', 0).drop();
      });

      it('words from before a relaunch get their blank tab back, without showing it', async () => {
        localStorage.clear();
        localStorage.setItem('hmux.boardDraft.w1', JSON.stringify({ title: 'Left over' }));
        setup(multi);
        const f = await render();
        await settle(f);
        expect(ticketTab(f).textContent).toContain('New ticket');
        expect(f.componentInstance.ticketTabOpen()).toBeNull();
        localStorage.clear();
      });
    });

    describe('git panel', () => {
      const repoStatus = {
        branch: 'master', detached: false, upstream: 'origin/master', base: 'origin/master', ahead: 18, behind: 0,
        files: [{ path: 'a.ts', dir: '', name: 'a.ts', status: 'modified', added: 1, removed: 0, tracked: true, origPath: null }],
      };
      const gitApi = (status: unknown) => ({
        gitMergeStatus: vi.fn(async () => null),
        gitStashList: vi.fn(async () => []),
        gitStatus: vi.fn(async () => status),
        gitLog: vi.fn(async () => ({ commits: [], total: 0 })),
        gitBranchLog: vi.fn(async () => ({ commits: [], total: 0 })),
        gitFileDiff: vi.fn(async () => ({ oldText: null, newText: null, binary: false, tooLarge: false })),
        gitGraph: vi.fn(async () =>
          status
            ? {
                defaultBranch: 'master',
                more: false,
                commits: [{ hash: 'a'.repeat(40), short: 'aaaaaaa', parents: [], subject: 'first', author: 'Sam Bailey', timeSecs: 1, refs: ['master'], tags: [], head: true }],
                branches: [{ name: 'master', hash: 'a'.repeat(40), remote: false, current: true, upstream: null, ahead: 0, behind: 0, timeSecs: 1 }],
                tags: [],
              }
            : null,
        ),
        gitCommitFiles: vi.fn(async () => []),
        boardState: vi.fn(async () => ({ isGit: true, columns: [], tickets: [], running: 0, maxConcurrent: 1 })),
      });
      const flush = async (f: Parameters<typeof settle>[0]) => {
        await new Promise((r) => setTimeout(r, 0));
        await settle(f);
      };

      const withFeature = () => {
        const api = gitApi(repoStatus);
        const g = { defaultBranch: 'master', more: false, tags: [], commits: [{ hash: 'a'.repeat(40), short: 'aaaaaaa', parents: [], subject: 'first', author: 'Sam Bailey', timeSecs: 1, refs: ['master', 'feature/x'], tags: [], head: true }], branches: [{ name: 'master', hash: 'a'.repeat(40), remote: false, current: true, upstream: null, ahead: 0, behind: 0, timeSecs: 1 }, { name: 'feature/x', hash: 'a'.repeat(40), remote: false, current: false, upstream: null, ahead: 1, behind: 0, timeSecs: 1 }] };
        return { ...api, gitGraph: vi.fn(async () => g), gitMergePreview: vi.fn(async (_w: string, source: string) => ({ source, target: 'master', commits: 1, fastForward: true })) };
      };
      const branchBtn = (f: Parameters<typeof settle>[0], name: string) => [...el(f).querySelectorAll<HTMLButtonElement>('hmx-git-view .br')].find((b) => b.querySelector('.bn')!.textContent === name)!;
      const esc = (target: EventTarget) => target.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));

      it('escape_closes_an_open_branch_menu_but_keeps_git_open', async () => {
        setup(multi, withFeature());
        const f = await render();
        await flush(f);
        f.componentInstance.openGit();
        await flush(f);
        const b = branchBtn(f, 'feature/x');
        b.focus();
        b.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 5, clientY: 5, button: 2 }));
        await flush(f);
        expect(el(f).querySelector('hmx-git-view .bmenu')).toBeTruthy();
        esc(b);
        await flush(f);
        expect(el(f).querySelector('hmx-git-view .bmenu')).toBeNull();
        expect(el(f).querySelector('hmx-git-view')).toBeTruthy();
        // Focus on the body (the menu was opened, then focus dropped): still only the menu closes.
        branchBtn(f, 'feature/x').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 5, clientY: 5, button: 2 }));
        await flush(f);
        (document.activeElement as HTMLElement | null)?.blur();
        esc(document.body);
        await flush(f);
        expect(el(f).querySelector('hmx-git-view .bmenu')).toBeNull();
        expect(el(f).querySelector('hmx-git-view')).toBeTruthy();
        // Nothing open: Esc closes Git.
        esc(document.body);
        await flush(f);
        expect(el(f).querySelector('hmx-git-view')).toBeNull();
      });

      it('escape_on_the_merge_confirm_cancels_it_and_keeps_git_open', async () => {
        setup(multi, withFeature());
        const f = await render();
        await flush(f);
        f.componentInstance.openGit();
        await flush(f);
        branchBtn(f, 'feature/x').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 5, clientY: 5, button: 2 }));
        await flush(f);
        [...el(f).querySelectorAll<HTMLButtonElement>('hmx-git-view .bmenu .mi')].find((x) => x.textContent!.includes('Merge into master'))!.click();
        await flush(f);
        const dlg = el(f).querySelector('hmx-git-view hmx-confirm-dialog')!;
        expect(dlg).toBeTruthy();
        esc(dlg.querySelector('button') ?? dlg);
        await flush(f);
        expect(el(f).querySelector('hmx-git-view hmx-confirm-dialog')).toBeNull();
        expect(el(f).querySelector('hmx-git-view')).toBeTruthy();
      });

      it('side_pane_icon_shows_the_changed_file_count_and_follows_agent_status', async () => {
        const api = gitApi(repoStatus);
        setup(multi, api);
        const f = await render();
        await flush(f);
        const btn = () => el(f).querySelector<HTMLButtonElement>('.chrome button.pane-btn')!;
        expect(btn().querySelector('.hmx-count-badge')!.textContent!.trim()).toBe('1');
        expect(btn().title).toBe('Git side pane (⇧⌘G) · 1 changed file');
        expect(btn().getAttribute('aria-label')).toBe('Git side pane, 1 changed file');
        // An agent changing status re-reads git at once; a clean tree drops the badge.
        api.gitStatus.mockImplementation(async () => ({ ...repoStatus, files: [] }));
        const store = TestBed.inject(WorkspaceStore) as any;
        store.liveStatus.set('a1', { status: 'done', statusChangedMs: 2_000_000, seq: store.seq + 1 });
        (f.componentInstance as any).applyState({ workspaces: f.componentInstance.workspaces() }, store.seq);
        await settle(f);
        await flush(f);
        f.detectChanges();
        expect(btn().querySelector('.hmx-count-badge')).toBeNull();
        expect(btn().title).toBe('Git side pane (⇧⌘G)');
      });

      it('pill_opens_the_git_view_and_escape_closes_it', async () => {
        setup(multi, gitApi(repoStatus));
        const f = await render();
        await flush(f);
        const pill = el(f).querySelector<HTMLButtonElement>('hmx-git-pill button')!;
        expect(pill.textContent).toContain('master ↑18');
        pill.click();
        await flush(f);
        expect(el(f).querySelector('hmx-git-view')).toBeNull(); // the card comes first
        [...el(f).querySelectorAll<HTMLButtonElement>('hmx-git-pill .act')].find((b) => b.textContent!.trim() === 'Open')!.click();
        await flush(f);
        expect(el(f).querySelector('hmx-git-view')).toBeTruthy();
        expect(el(f).querySelector('hmx-git-view .crow')).toBeTruthy();
        expect(el(f).querySelector('hmx-git-pill .pill')!.classList).toContain('active');
        expect(el(f).querySelector('[data-under]')?.getAttribute('inert')).toBe('');
        document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
        await flush(f);
        expect(el(f).querySelector('hmx-git-view')).toBeNull();
        expect(el(f).querySelector('[data-under]')?.getAttribute('inert')).toBeNull();
      });

      it('open_git_shows_one_screen_with_the_changes_pane', async () => {
        setup(multi, gitApi(repoStatus));
        const f = await render();
        await flush(f);
        f.componentInstance.openGit();
        await flush(f);
        expect(el(f).querySelector('hmx-git-view hmx-git-changes')).toBeTruthy();
        expect(el(f).querySelector('hmx-git-view [role="tablist"]')).toBeNull();
      });

      it('open_git_push_sets_auto_push', async () => {
        setup(multi, gitApi(repoStatus));
        const f = await render();
        await flush(f);
        f.componentInstance.openGit('push');
        await flush(f);
        expect(TestBed.inject(GitViewService).autoPush()).toBe(true);
        expect(el(f).querySelector('hmx-git-view')).toBeTruthy();
      });

      it('cmd_g_toggles_the_git_view_and_board_closes_it', async () => {
        setup(multi, gitApi(repoStatus));
        const f = await render();
        await flush(f);
        const cmdG = () => document.dispatchEvent(new KeyboardEvent('keydown', { code: 'KeyG', key: 'g', metaKey: true, bubbles: true }));
        cmdG();
        await flush(f);
        expect(el(f).querySelector('hmx-git-view')).toBeTruthy();
        cmdG();
        await flush(f);
        expect(el(f).querySelector('hmx-git-view')).toBeNull();
        cmdG();
        await flush(f);
        f.componentInstance.showBoard();
        await flush(f);
        expect(el(f).querySelector('hmx-git-view')).toBeNull();
      });

      it('cmd_e_toggles_the_files_view_and_git_replaces_it', async () => {
        setup(multi, gitApi(repoStatus));
        const f = await render();
        await flush(f);
        const key = (code: string) => document.dispatchEvent(new KeyboardEvent('keydown', { code, key: code.slice(3).toLowerCase(), metaKey: true, bubbles: true }));
        key('KeyE');
        await flush(f);
        expect(el(f).querySelector('hmx-files-view')).toBeTruthy();
        expect(el(f).querySelector('.files-btn')?.getAttribute('aria-pressed')).toBe('true');
        key('KeyG');
        await flush(f);
        expect(el(f).querySelector('hmx-files-view')).toBeNull();
        expect(el(f).querySelector('hmx-git-view')).toBeTruthy();
        key('KeyE');
        await flush(f);
        expect(el(f).querySelector('hmx-git-view')).toBeNull();
        key('KeyE');
        await flush(f);
        expect(el(f).querySelector('hmx-files-view')).toBeNull();
      });

      it('cmd_backslash_collapses_the_sidebar_to_a_rail', async () => {
        localStorage.removeItem('hmux.sideRail');
        setup(multi, gitApi(repoStatus));
        const f = await render();
        await flush(f);
        expect(el(f).querySelector('.chrome .tabs')).toBeNull();
        expect(el(f).querySelector('nav.agent-side:not(.rail) .tabs [data-tab]')).toBeTruthy();
        document.dispatchEvent(new KeyboardEvent('keydown', { code: 'Backslash', key: '\\', metaKey: true, bubbles: true }));
        await flush(f);
        expect(el(f).querySelector('nav.agent-side.rail')).toBeTruthy();
        localStorage.removeItem('hmux.sideRail');
      });

      it('palette_has_one_git_entry', async () => {
        setup(multi, gitApi(repoStatus));
        const f = await render();
        await flush(f);
        const items = f.componentInstance.paletteItems();
        expect(items.some((i) => i.id === 'git-history')).toBe(false);
        const item = items.find((i) => i.id === 'git')!;
        expect(item.label).toBe('Git');
        expect(item.hint).toBe('⌘G');
        item.run();
        await flush(f);
        expect(el(f).querySelector('hmx-git-view')).toBeTruthy();
      });

      it('switching_to_home_closes_the_git_view_and_cmd_g_does_nothing_there', async () => {
        setup({ ...multi, workspaces: [{ id: 'h', name: 'Home', path: '/Users/me', agents: [], isHome: true }, ...multi.workspaces] } as StateDto, gitApi(repoStatus));
        const f = await render();
        await flush(f);
        f.componentInstance.openGit();
        await flush(f);
        expect(el(f).querySelector('hmx-git-view')).toBeTruthy();
        f.componentInstance.switchWorkspace('h');
        await flush(f);
        expect(f.componentInstance.gitOpen()).toBe(false);
        expect(el(f).querySelector('hmx-git-view')).toBeNull();
        document.dispatchEvent(new KeyboardEvent('keydown', { code: 'KeyG', key: 'g', metaKey: true, bubbles: true }));
        await flush(f);
        expect(el(f).querySelector('hmx-git-view')).toBeNull();
        expect(f.componentInstance.paletteItems().some((i) => i.id.startsWith('git'))).toBe(false);
      });

      it('git_button_beside_board_toggles_the_view', async () => {
        setup(multi, gitApi(repoStatus));
        const f = await render();
        await flush(f);
        const b = () => el(f).querySelector<HTMLButtonElement>('.git-btn')!;
        expect(b().nextElementSibling?.classList).toContain('board-btn');
        b().click();
        await flush(f);
        expect(el(f).querySelector('hmx-git-view')).toBeTruthy();
        expect(b().getAttribute('aria-pressed')).toBe('true');
        b().click();
        await flush(f);
        expect(el(f).querySelector('hmx-git-view')).toBeNull();
      });

      it('pane_button_and_shift_cmd_g_toggle_the_git_side_pane', async () => {
        localStorage.removeItem('hmux.gitPane');
        setup(multi, gitApi(repoStatus));
        const f = await render();
        await flush(f);
        const b = () => el(f).querySelector<HTMLButtonElement>('.pane-btn')!;
        expect(el(f).querySelector('hmx-git-pane')).toBeNull();
        b().click();
        await flush(f);
        expect(el(f).querySelector('.body > hmx-git-pane')).toBeTruthy();
        expect(b().getAttribute('aria-pressed')).toBe('true');
        expect(localStorage.getItem('hmux.gitPane')).toBe('1');
        // The full Git view takes over: the pane steps aside, and comes back after.
        f.componentInstance.openGit();
        await flush(f);
        expect(el(f).querySelector('hmx-git-pane')).toBeNull();
        f.componentInstance.closeGit();
        await flush(f);
        expect(el(f).querySelector('hmx-git-pane')).toBeTruthy();
        document.dispatchEvent(new KeyboardEvent('keydown', { code: 'KeyG', key: 'G', metaKey: true, shiftKey: true, bubbles: true, cancelable: true }));
        await flush(f);
        expect(el(f).querySelector('hmx-git-pane')).toBeNull();
        expect(localStorage.getItem('hmux.gitPane')).toBe('0');
        localStorage.removeItem('hmux.gitPane');
      });

      it('a_file_click_in_the_git_pane_shows_its_diff_over_the_tabs', async () => {
        localStorage.setItem('hmux.gitPane', '1');
        setup(multi, gitApi(repoStatus));
        const f = await render();
        await flush(f);
        el(f).querySelector<HTMLButtonElement>('hmx-git-pane .fbtn')!.click();
        await flush(f);
        expect(el(f).querySelector('main hmx-git-file-diff .nm')!.textContent).toBe('a.ts');
        expect(el(f).querySelector('hmx-git-pane .file.sel')).toBeTruthy();
        expect(el(f).querySelector('main [data-under]')!.hasAttribute('inert')).toBe(true);
        document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
        await flush(f);
        expect(el(f).querySelector('hmx-git-file-diff')).toBeNull();
        expect(el(f).querySelector('hmx-git-pane')).toBeTruthy();
        localStorage.removeItem('hmux.gitPane');
      });

      it('a_history_commit_click_shows_the_commit_over_the_tabs', async () => {
        localStorage.setItem('hmux.gitPane', '1');
        const api = gitApi(repoStatus);
        const c = { hash: 'b'.repeat(40), short: 'bbbbbbb', subject: 'the commit', author: 'Sam Bailey', timeSecs: 1 };
        setup(multi, { ...api, gitBranchLog: vi.fn(async () => ({ commits: [c], total: 1 })), gitCommitFiles: vi.fn(async () => [{ path: 'a.ts', status: 'M', old: 'x\n', new: 'y\n' }]) });
        const f = await render();
        await flush(f);
        el(f).querySelectorAll<HTMLButtonElement>('hmx-git-pane [role=tab]')[1].click();
        await flush(f);
        el(f).querySelector<HTMLButtonElement>('hmx-git-pane .commit')!.click();
        await flush(f);
        expect(el(f).querySelector('main hmx-git-commit-view .subj')!.textContent).toContain('the commit');
        expect(el(f).querySelector('hmx-git-pane .commit.sel')).toBeTruthy();
        // A file from Changes replaces it.
        el(f).querySelectorAll<HTMLButtonElement>('hmx-git-pane [role=tab]')[0].click();
        await flush(f);
        el(f).querySelector<HTMLButtonElement>('hmx-git-pane .fbtn')!.click();
        await flush(f);
        expect(el(f).querySelector('hmx-git-commit-view')).toBeNull();
        expect(el(f).querySelector('hmx-git-file-diff')).toBeTruthy();
        localStorage.removeItem('hmux.gitPane');
      });

      it('narrow_title_bar_more_menu_opens_search_and_settings', async () => {
        setup(multi, gitApi(repoStatus));
        const f = await render();
        await flush(f);
        const more = el(f).querySelector<HTMLButtonElement>('.more-btn')!;
        expect(more).toBeTruthy();
        more.click();
        await flush(f);
        const items = [...el(f).querySelectorAll<HTMLButtonElement>('.tb-menu.more .tb-mi:not(.tb-linked)')];
        expect(items.map((i) => i.querySelector('.tb-mn')!.textContent)).toEqual(['Search', 'Settings']);
        items[1].click();
        await flush(f);
        expect(el(f).querySelector('.tb-menu.more')).toBeNull();
        expect(f.componentInstance.settingsOpen()).toBe(true);
      });

      it('entry_points_absent_when_not_a_repo', async () => {
        setup(multi, gitApi(null));
        const f = await render();
        await flush(f);
        expect(el(f).querySelector('hmx-git-pill button')).toBeNull();
        expect(el(f).querySelector('.git-btn')).toBeNull();
        expect(f.componentInstance.paletteItems().some((i) => i.id === 'git')).toBe(false);
      });
    });

    it('palette_shows_home_with_the_home_icon', async () => {
      setup({
        ...multi,
        workspaces: [
          { groups: [], id: 'h', name: 'Home', path: '/Users/me', agents: [], isHome: true },
          ...multi.workspaces,
        ],
      });
      const f = await render();
      const items = f.componentInstance.paletteItems();
      const home = items.find((i) => i.id === 'ws:h')!;
      expect(home.icon).toBe('home');
      expect(home.tile).toBeUndefined();
      expect(items.find((i) => i.id === 'ws:w1')!.tile).toBeTruthy();
    });

    it('palette_switches_to_an_agent_in_another_project', async () => {
      const h = setup(multi);
      const f = await render();
      f.componentInstance.togglePalette();
      await settle(f);
      const input = el(f).querySelector<HTMLInputElement>('hmx-command-palette input')!;
      input.value = 'garden';
      input.dispatchEvent(new Event('input'));
      await settle(f);
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
      await settle(f);
      expect(el(f).querySelector('hmx-command-palette')).toBeNull();
      expect(f.componentInstance.selectedWorkspaceId()).toBe('w2');
      expect(f.componentInstance.selectedId()).toBe('b2');
      expect(h.api.selectWorkspace).toHaveBeenCalledWith('w2');
    });

    it('palette_escape_closes_and_refocuses_the_terminal', async () => {
      setup(multi);
      const f = await render();
      const stub = f.debugElement.query((d) => d.name === 'hmx-terminal-pane')!.componentInstance as StubPane;
      f.componentInstance.togglePalette();
      await settle(f);
      const input = el(f).querySelector<HTMLInputElement>('hmx-command-palette input')!;
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
      await settle(f);
      expect(el(f).querySelector('hmx-command-palette')).toBeNull();
      expect(stub.focus).toHaveBeenCalled();
    });

    it('palette_shows_how_long_a_running_agent_has_been_running', async () => {
      vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
      vi.setSystemTime(1_000_000 + 252_000);
      try {
        setup(multi);
        const f = await render();
        const hints = Object.fromEntries(
          f.componentInstance.paletteItems().filter((i) => i.agent).map((i) => [i.agent!.id, i.hint]),
        );
        const running = f.componentInstance.workspaces().flatMap((w) => w.agents).filter((a) => a.status === 'running');
        expect(running.length).toBeGreaterThan(0);
        for (const a of running) expect(hints[a.id]).toBe('Running · 4:12');
        const others = f.componentInstance.workspaces().flatMap((w) => w.agents).filter((a) => a.status !== 'running' && a.status !== 'done');
        for (const a of others) expect(hints[a.id]).not.toContain('·');
        // A finished one says how long ago instead.
        expect(hints['a2']).toBe('Done · 4m ago');
      } finally {
        vi.useRealTimers();
      }
    });

    it('tabs_show_done_dot_and_elapsed_for_running', async () => {
      vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
      vi.setSystemTime(1_000_000 + 252_000);
      try {
        setup(multi);
        const f = await render();
        const [run, done] = rows(f);
        expect(run.querySelector('.elapsed')?.textContent).toBe('4:12');
        expect(el(f).querySelector('.status-line .st-time')?.textContent).toContain('4:12');
        expect(done.querySelector('.dot[data-dot="done"]')).toBeTruthy();
        expect(done.querySelector('.check')).toBeNull();
        expect(done.querySelector('.elapsed')).toBeNull();
        vi.advanceTimersByTime(3000);
        await settle(f);
        expect(run.querySelector('.elapsed')?.textContent).toBe('4:15');
      } finally {
        vi.useRealTimers();
      }
    });

    it('status_event_before_first_load_keeps_the_saved_timer', async () => {
      vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
      vi.setSystemTime(2_000_000);
      try {
        setup(multi);
        const f = await render();
        const c = f.componentInstance as any;
        const saved = f.componentInstance.workspaces()[0].agents[0];
        // A reconnecting tab reports the status it already has before the list is loaded.
        const store = TestBed.inject(WorkspaceStore) as any;
        store.liveStatus.set(saved.id, { status: saved.status, statusChangedMs: undefined, seq: store.seq + 1 });
        c.applyState({ workspaces: f.componentInstance.workspaces() }, store.seq);
        expect(f.componentInstance.workspaces()[0].agents[0].statusChangedMs).toBe(saved.statusChangedMs);
      } finally {
        vi.useRealTimers();
      }
    });

    it('status_event_restarts_the_timer', async () => {
      vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
      vi.setSystemTime(2_000_000);
      try {
        const h = setup(multi);
        const f = await render();
        h['status']({ agentId: 'a2', status: 'running' });
        await settle(f);
        expect(f.componentInstance.workspaces()[0].agents[1].statusChangedMs).toBe(2_000_000);
        vi.advanceTimersByTime(65_000);
        await settle(f);
        expect(rows(f)[1].querySelector('.elapsed')?.textContent).toBe('1:05');
        // The same status again keeps its start time.
        h['status']({ agentId: 'a2', status: 'running' });
        await settle(f);
        expect(f.componentInstance.workspaces()[0].agents[1].statusChangedMs).toBe(2_000_000);
      } finally {
        vi.useRealTimers();
      }
    });
  });

  describe('model', () => {
    const withModels: StateDto = {
      workspaces: [
        { groups: [],
          id: 'w1',
          name: 'Scran',
          path: '/x',
          agents: [
            { id: 'a1', name: 'agent 1', status: 'idle', model: 'Opus 5.5', modelId: 'claude-opus-5-5' },
            { id: 'a2', name: 'agent 2', status: 'running' },
            { id: 'a3', name: 'zsh', status: 'idle', kind: 'shell' },
          ],
        },
      ],
    };
    const modelBtn = (f: any) => f.nativeElement.querySelector('.pane-footer .model-btn') as HTMLButtonElement | null;

    it('footer_under_the_terminal_shows_the_model_and_follows_agent_model_events', async () => {
      const h = setup(withModels);
      const f = await render();
      expect(modelBtn(f)!.textContent).toContain('Opus 5.5');
      // Not in the status line any more: that keeps the status text and path.
      expect(f.nativeElement.querySelector('.status-line .model-btn')).toBeNull();
      expect(f.nativeElement.querySelector('.status-line .ws-path')).toBeTruthy();
      // The footer follows the terminal, inside main, after the pane body.
      const footer = f.nativeElement.querySelector('.pane-footer') as HTMLElement;
      expect(footer.previousElementSibling!.classList).toContain('pane-body');
      expect(footer.previousElementSibling!.classList).toContain('footed');
      expect(footer.querySelector('.pf-left')).toBeTruthy();
      h['model']({ agentId: 'a1', model: 'Sonnet 4.5', modelId: 'claude-sonnet-4-5' });
      f.detectChanges();
      expect(modelBtn(f)!.textContent).toContain('Sonnet 4.5');
      // The event carries the choice too: Default gets the muted prefix.
      expect(modelBtn(f)!.textContent).toContain('Default ·');
      h['model']({ agentId: 'a1', model: 'Sonnet 4.5', modelId: 'claude-sonnet-4-5', modelChoice: 'claude-sonnet-4-5' });
      f.detectChanges();
      expect(modelBtn(f)!.textContent).not.toContain('Default');
      // An older event without modelChoice leaves the choice alone.
      h['model']({ agentId: 'a1', model: 'Sonnet 4.5', modelId: 'claude-sonnet-4-5[1m]' });
      f.detectChanges();
      expect(modelBtn(f)!.textContent).not.toContain('Default');
    });

    it('unknown_default_model_reads_Default_and_plain_terminals_have_no_picker', async () => {
      setup(withModels);
      const f = await render();
      f.componentInstance.select('a2');
      f.detectChanges();
      expect(modelBtn(f)!.textContent!.trim()).toBe('Default');
      f.componentInstance.select('a3');
      f.detectChanges();
      expect(modelBtn(f)).toBeNull();
      expect(f.nativeElement.querySelector('.pane-footer')).toBeNull();
      expect(f.nativeElement.querySelector('.pane-body')!.classList).not.toContain('footed');
    });

    it('tab_menu_model_choice_types_slash_model_into_that_pane', async () => {
      const h = setup(withModels);
      const f = await render();
      rows(f)[0].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      expect(menu.pickModel).toBeTypeOf('function');
      await f.componentInstance.switchModel(withModels.workspaces[0].agents[0], MODELS()[4]);
      expect(h.api.writePane).toHaveBeenCalledWith('a1', '/model claude-haiku-5-5');
      expect(h.api.writePane).toHaveBeenCalledWith('a1', '\r');
      f.detectChanges();
      expect(modelBtn(f)!.textContent).toContain('Haiku 5.5');
      expect(modelBtn(f)!.classList).toContain('pending');
      expect(h.api.setModelChoice).toHaveBeenCalledWith('a1', 'claude-haiku-5-5');
    });
  });
});

@Component({ selector: 'hmx-chat-pane', template: '<i class="chat-stub"></i>' })
class StubChat {
  peek = input(false);
  agent = input.required<{ id: string }>();
  leadName = input<string | null>(null);
  hasTeammates = input(false);
  active = input(true);
  login = output<void>();
}

describe('Claude tab subagents', () => {
  const sub = (id: string, name: string, over: Record<string, unknown> = {}) => ({
    id,
    name,
    state: { type: 'running' },
    running: true,
    needsYou: false,
    agent: { id, name, status: 'running', kind: 'acp', parentId: 'c1' },
    ...over,
  });
  const member = (id: string, name: string, over: Record<string, unknown> = {}) => sub(id, name, { teammate: true, ended: false, worktreeBranch: null, ...over });
  const withSub: StateDto = {
    workspaces: [
      { groups: [],
        id: 'w1',
        name: 'Scran',
        path: '/x',
        agents: [
          { id: 'c1', name: 'Claude', status: 'running', kind: 'acp' },
          { id: 's1', name: 'tests', status: 'running', kind: 'acp', parentId: 'c1' },
          { id: 'a2', name: 'agent 2', status: 'idle' },
        ],
      },
    ],
  };
  const stubChat = () => TestBed.overrideComponent(AgentCellComponent, { remove: { imports: [ChatPaneComponent] }, add: { imports: [StubChat] } });
  const names = (f: { nativeElement: HTMLElement }) => rows(f).map((r) => r.querySelector('.name')!.textContent);

  async function open(state: StateDto = withSub, subs: unknown[] = [sub('s1', 'tests')]) {
    const h = setup(state, { acpSubagents: vi.fn(async (id: string) => (id === 'c1' ? subs : [])) });
    stubChat();
    const f = await render();
    await settle(f);
    return { f, h };
  }

  describe('a plain subagent', () => {
    const toast = (over: Record<string, unknown> = {}) => ({ agentId: 's1', title: 'Claude', body: 'tests needs permission', kind: 'needs-you', sound: false, ...over });
    const unread = () => TestBed.inject(NotificationCenter).items().filter((n) => !n.read);
    beforeEach(() => localStorage.removeItem(NOTIFICATIONS_KEY));

    it('a tab read or answered on another Mac is read in the bell here too', async () => {
      const { h } = await open();
      const say = (status: string) => h['status']({ agentId: 'a2', status, claudeActive: true });
      const alert = () => TestBed.inject(NotificationCenter).add({ kind: 'done', title: 'agent 2', body: 'Finished', agentId: 'a2' });
      say('running');
      say('done');
      alert();
      say('running');
      expect(unread().length).toBe(1); // started again by itself: not seen
      say('done');
      say('idle');
      expect(unread()).toEqual([]);
      say('needs_you');
      alert();
      say('running');
      expect(unread()).toEqual([]);
    });

    it('is a burner under its lead in the sidebar; a teammate is not', async () => {
      const two: StateDto = structuredClone(withSub);
      two.workspaces[0].agents.push({ id: 'm1', name: 'mate', status: 'running', kind: 'acp', parentId: 'c1' });
      const { f } = await open(two, [sub('s1', 'tests'), member('m1', 'mate')]);
      const nav = () => (f.nativeElement as HTMLElement).querySelector('nav.agent-side')!;
      expect(nav().querySelectorAll('hmx-burner-row .hmx-heat').length).toBe(1);
      expect(nav().querySelector('.tab.mate .name')!.textContent).toBe('mate');
      expect(nav().querySelector('.tab.mate hmx-burner-row')).toBeNull();
      const ask = vi.spyOn(TestBed.inject(SubagentNames), 'requestPin');
      nav().querySelector<HTMLButtonElement>('hmx-burner-row button')!.click();
      await settle(f);
      f.nativeElement.querySelector('hmx-burner-list [data-sub="s1"]').click();
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('c1');
      expect(ask.mock.calls).toEqual([['c1', 's1']]);
    });

    it('is not in the command palette; a teammate is', async () => {
      const two: StateDto = structuredClone(withSub);
      two.workspaces[0].agents.push({ id: 'm1', name: 'mate', status: 'running', kind: 'acp', parentId: 'c1' });
      const { f } = await open(two, [sub('s1', 'tests'), member('m1', 'mate')]);
      const ids = f.componentInstance.paletteItems().map((i) => i.id).filter((id) => id.startsWith('agent:'));
      expect(ids.sort()).toEqual(['agent:a2', 'agent:c1', 'agent:m1']);
    });

    it('has no tab and no chip, working or finished', async () => {
      for (const over of [{}, { running: false, ownerTouched: true, state: { type: 'ready' } }]) {
        TestBed.resetTestingModule();
        const { f } = await open(withSub, [sub('s1', 'tests', over)]);
        expect(names(f)).toEqual(['Claude', 'agent 2']);
        expect((f.nativeElement as HTMLElement).querySelector('.sub-chip, .grp.tray')).toBeNull();
        f.destroy();
      }
    });

    it('is counted for a screen reader while it works', async () => {
      const subs: unknown[] = [sub('s1', 'tests'), sub('s2', 'docs'), sub('m1', 'mate', { teammate: true, ended: false })];
      const h = setup(withSub, { acpSubagents: vi.fn(async (id: string) => (id === 'c1' ? [...subs] : [])) });
      stubChat();
      const f = await render();
      await settle(f);
      expect(rows(f)[0].querySelector('.sr')!.textContent).toMatch(/, 2 agents working$/);
      subs.shift();
      h['acpSubs']({ agentId: 'c1' });
      await settle(f);
      expect(rows(f)[0].querySelector('.sr')!.textContent).toMatch(/, 1 agent working$/);
      subs[0] = sub('s2', 'docs', { running: false, state: { type: 'ready' } });
      h['acpSubs']({ agentId: 'c1' });
      await settle(f);
      expect(rows(f)[0].querySelector('.sr')!.textContent).not.toContain('working');
    });

    it('a banner about it opens its lead', async () => {
      const { f, h } = await open();
      f.componentInstance.select('a2');
      await settle(f);
      h['focus']({ agentId: 's1' });
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('c1');
    });

    it('a remembered selection of it moves to its lead', async () => {
      const { f, h } = await open();
      f.componentInstance.select('s1');
      h['acpSubs']({ agentId: 'c1' });
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('c1');
    });

    it('coming back to a workspace that remembers it shows its lead', async () => {
      const { f } = await open({ ...withSub, workspaces: [...withSub.workspaces, { groups: [], id: 'w2', name: 'Other', path: '/y', agents: [{ id: 'b1', name: 'b', status: 'idle' }] }] } as StateDto);
      f.componentInstance.select('s1');
      f.componentInstance.switchWorkspace('w2');
      f.componentInstance.switchWorkspace('w1');
      expect(f.componentInstance.selectedId()).toBe('c1');
    });

    it('a teammate opened before the first listing is shown once it is known to be one', async () => {
      const f = await (async () => {
        setup(withSub, { acpSubagents: vi.fn(async (id: string) => (id === 'c1' ? [member('s1', 'mate')] : [])) });
        stubChat();
        return render();
      })();
      f.componentInstance['acpSubs'].set({});
      f.componentInstance.focusAgent('s1');
      expect(f.componentInstance.selectedId()).toBe('c1');
      f.componentInstance['refreshAllSubs']();
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('s1');
    });

    it('its alert is listed under the lead, and read once the lead is viewed', async () => {
      const { f, h } = await open();
      f.componentInstance.select('a2');
      await settle(f);
      h['toast'](toast());
      await settle(f);
      expect(unread().map((n) => n.agentId)).toEqual(['c1']);
      expect(f.componentInstance.agentToasts()).toHaveLength(1);
      f.componentInstance.pickAgent('c1');
      await settle(f);
      expect(unread()).toEqual([]);
    });

    it('no toast and nothing unread when the lead is already on screen', async () => {
      const { f, h } = await open();
      f.componentInstance.pickAgent('c1');
      await settle(f);
      h['toast'](toast());
      await settle(f);
      expect(f.componentInstance.agentToasts()).toEqual([]);
      expect(unread()).toEqual([]);
      expect(TestBed.inject(NotificationCenter).items()).toHaveLength(1);
    });

    it('an alert raised while you were away stays unread', async () => {
      const { f, h } = await open();
      f.componentInstance.pickAgent('c1');
      await settle(f);
      h['toast'](toast({ toast: false }));
      await settle(f);
      expect(unread()).toHaveLength(1);
    });

    it('a toast still shows when settings cover the lead', async () => {
      const { f, h } = await open();
      f.componentInstance.pickAgent('c1');
      f.componentInstance.settingsOpen.set(true);
      await settle(f);
      h['toast'](toast());
      await settle(f);
      expect(f.componentInstance.agentToasts()).toHaveLength(1);
    });
  });

  describe('ticket reviewer tab', () => {
    const withReviewer = (lead = true): StateDto => ({
      workspaces: [
        { groups: [],
          id: 'w1',
          name: 'Scran',
          path: '/x',
          agents: [
            ...(lead ? [{ id: 'c1', name: 'Claude', status: 'running' as const, kind: 'acp' as const }] : []),
            { id: 'r1', name: 'T-1 review', status: 'running', kind: 'acp', reviewOf: 'c1' },
            { id: 'a2', name: 'agent 2', status: 'idle' },
          ],
        },
      ],
    });

    it('is an always-open tab right after its lead, without a close button', async () => {
      const { f } = await open(withReviewer(), []);
      expect(names(f)).toEqual(['Claude', 'T-1 review', 'agent 2']);
      expect(rows(f)[1].classList.contains('sub')).toBe(true);
      expect(rows(f)[1].querySelector('.close')).toBeNull();
    });

    it('survives a subagent refresh that returns no subagents', async () => {
      const { f, h } = await open(withReviewer(), []);
      expect(h.api.removeAgent).not.toHaveBeenCalled();
      expect(names(f)).toContain('T-1 review');
    });

    it('shows elapsed time while reviewing', async () => {
      const st = withReviewer();
      const ags = st.workspaces![0].agents!;
      ags[1] = { ...ags[1], statusChangedMs: Date.now() - 65_000 };
      const { f } = await open(st, []);
      expect(rows(f)[1].querySelector('.review-elapsed')?.textContent).toMatch(/^\d+:\d\d$/);
      expect(rows(f)[0].querySelector('.review-elapsed')).toBeNull();
    });

    it('hides elapsed time once the reviewer stops running', async () => {
      const idle = withReviewer();
      idle.workspaces![0].agents![1] = { ...idle.workspaces![0].agents![1], status: 'done', statusChangedMs: Date.now() - 65_000 };
      const { f } = await open(idle, []);
      expect(rows(f)[1].querySelector('.review-elapsed')).toBeNull();
    });

    it('is a top-level tab once its lead is gone', async () => {
      const { f } = await open(withReviewer(false), []);
      expect(names(f)).toEqual(['T-1 review', 'agent 2']);
      expect(rows(f)[0].classList.contains('sub')).toBe(false);
    });
  });

  it('clicking a teammate selects it and shows its own chat pane', async () => {
    const { f } = await open(withSub, [member('s1', 'tests')]);
    rows(f)[1].click();
    await settle(f);
    expect(rows(f)[1].classList.contains('selected')).toBe(true);
  });

  it('a plain Claude tab shows no subagent tabs or chips', async () => {
    const { f } = await open(twoAgents, []);
    expect(names(f)).toEqual(['agent 1', 'agent 2']);
    expect(f.nativeElement.querySelector('.sub-chip')).toBeNull();
  });

  it("closing a teammate's tab closes it and leaves a chip; the chip reopens it", async () => {
    const { f, h } = await open(withSub, [member('s1', 'tests')]);
    rows(f)[1].querySelector<HTMLButtonElement>('.close')!.click();
    await settle(f);
    expect(h.api.closeTeammate).toHaveBeenCalledWith('s1');
    expect(h.api.stopAgent).not.toHaveBeenCalled();
    expect(h.api.removeAgent).not.toHaveBeenCalled();
    expect(names(f)).toEqual(['Claude', 'agent 2']);
    const chip = (f.nativeElement as HTMLElement).querySelector<HTMLButtonElement>('.sub-chip')!;
    expect(chip.textContent).toContain('tests');
    chip.click();
    await settle(f);
    expect(names(f)).toEqual(['Claude', 'tests', 'agent 2']);
    expect(rows(f)[1].classList.contains('selected')).toBe(true);
  });

  it('a teammate the lead adds while the app is open gets a tab', async () => {
    const lead: StateDto = { workspaces: [{ ...withSub.workspaces[0], agents: [withSub.workspaces[0].agents[0]] }] };
    const subs: unknown[] = [];
    const h = setup(lead, { acpSubagents: vi.fn(async (id: string) => (id === 'c1' ? subs : [])) });
    stubChat();
    const f = await render();
    await settle(f);
    expect(names(f)).toEqual(['Claude']);
    subs.push(member('s9', 'docs', { agent: { id: 's9', name: 'docs', status: 'running', kind: 'acp', parentId: 'c1' } }));
    h['acpSubs']({ agentId: 'c1' });
    await settle(f);
    expect(names(f)).toEqual(['Claude', 'docs']);
  });

  it('removing the lead takes its teammate tabs with it', async () => {
    const { f, h } = await open(withSub, [member('s1', 'tests')]);
    h['removed']({ agentId: 'c1' });
    await settle(f);
    expect(names(f)).toEqual(['agent 2']);
  });

  it('right-click → Remove on a teammate tab deletes just that teammate', async () => {
    const { f, h } = await open(withSub, [member('s1', 'tests')]);
    await openMenu(f, 1, 'remove');
    expect(h.api.removeAgent).toHaveBeenCalledWith('s1');
    expect(h.api.removeAgent).toHaveBeenCalledTimes(1);
  });

  it('a closed teammate (a chip) can be removed too, and the chip goes with it', async () => {
    const { f, h } = await open(withSub, [member('s1', 'tests')]);
    rows(f)[1].querySelector<HTMLButtonElement>('.close')!.click();
    await settle(f);
    const chip = (f.nativeElement as HTMLElement).querySelector<HTMLButtonElement>('.sub-chip')!;
    chip.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    await settle(f);
    menu.pick!('remove');
    await settle(f);
    expect(h.api.removeAgent).toHaveBeenCalledWith('s1');
    h['removed']({ agentId: 's1' });
    await settle(f);
    expect((f.nativeElement as HTMLElement).querySelector('.sub-chip')).toBeNull();
  });

  describe('teammates', () => {
    const mate = (over: Record<string, unknown> = {}) => sub('s1', 'tests', { teammate: true, ended: false, worktreeBranch: null, ...over });
    const idle = { running: false, state: { type: 'ready' } };

    it('finished teammate stays a tab', async () => {
      const subs: unknown[] = [mate()];
      const h = setup(withSub, { acpSubagents: vi.fn(async (id: string) => (id === 'c1' ? [...subs] : [])) });
      stubChat();
      const f = await render();
      await settle(f);
      subs[0] = mate(idle);
      h['acpSubs']({ agentId: 'c1' });
      await settle(f);
      expect(names(f)).toEqual(['Claude', 'tests', 'agent 2']);
      expect((f.nativeElement as HTMLElement).querySelector('.sub-chip')).toBeNull();
    });

    it('ended teammate becomes a chip and returns when restarted', async () => {
      const subs: unknown[] = [mate()];
      const h = setup(withSub, { acpSubagents: vi.fn(async (id: string) => (id === 'c1' ? [...subs] : [])) });
      stubChat();
      const f = await render();
      await settle(f);
      subs[0] = mate({ ...idle, ended: true });
      h['acpSubs']({ agentId: 'c1' });
      await settle(f);
      expect(names(f)).toEqual(['Claude', 'agent 2']);
      expect((f.nativeElement as HTMLElement).querySelector('.sub-chip')!.textContent).toContain('tests');
      subs[0] = mate({ ended: false });
      h['acpSubs']({ agentId: 'c1' });
      await settle(f);
      expect(names(f)).toEqual(['Claude', 'tests', 'agent 2']);
      expect((f.nativeElement as HTMLElement).querySelector('.sub-chip')).toBeNull();
    });

    it('an ended teammate opened from its chip stays open and selected across refreshes', async () => {
      const subs: unknown[] = [mate()];
      const h = setup(withSub, { acpSubagents: vi.fn(async (id: string) => (id === 'c1' ? [...subs] : [])) });
      stubChat();
      const f = await render();
      await settle(f);
      subs[0] = mate({ ...idle, ended: true });
      h['acpSubs']({ agentId: 'c1' });
      await settle(f);
      expect(names(f)).toEqual(['Claude', 'agent 2']);
      (f.nativeElement as HTMLElement).querySelector<HTMLButtonElement>('.sub-chip')!.click();
      await settle(f);
      expect(names(f)).toEqual(['Claude', 'tests', 'agent 2']);
      expect(f.componentInstance.selectedId()).toBe('s1');
      h['acpSubs']({ agentId: 'c1' });
      await settle(f);
      expect(names(f)).toEqual(['Claude', 'tests', 'agent 2']);
      expect(f.componentInstance.selectedId()).toBe('s1');
    });

    describe('the box round a lead and its team', () => {
      const boxes = (f: { nativeElement: HTMLElement }) => f.nativeElement.querySelectorAll('.agent-side .grp.tray').length;
      const collapse = async (f: Awaited<ReturnType<typeof render>>) => {
        document.dispatchEvent(new KeyboardEvent('keydown', { code: 'Backslash', key: '\\', metaKey: true, bubbles: true }));
        await settle(f);
        expect(f.nativeElement.querySelector('nav.agent-side.rail')).toBeTruthy();
      };
      beforeEach(() => localStorage.removeItem('hmux.sideRail'));
      afterEach(() => localStorage.removeItem('hmux.sideRail'));

      it('goes from the rail once every teammate is closed', async () => {
        const { f } = await open(withSub, [mate({ ...idle, ended: true })]);
        expect(boxes(f)).toBe(1);
        await collapse(f);
        expect(boxes(f)).toBe(0);
      });

      it('stays on the rail round an open teammate', async () => {
        const { f } = await open(withSub, [mate()]);
        await collapse(f);
        expect(boxes(f)).toBe(1);
      });

      it('goes from the open sidebar too when the closed ones are tidied away', async () => {
        const { f } = await open(withSub, [mate({ ...idle, ended: true, tidied: true })]);
        expect(boxes(f)).toBe(0);
      });
    });

    it('a teammate closed before a relaunch is a chip until it starts again', async () => {
      const subs: unknown[] = [mate({ ...idle, ended: true })];
      const h = setup(withSub, { acpSubagents: vi.fn(async (id: string) => (id === 'c1' ? [...subs] : [])) });
      stubChat();
      const f = await render();
      await settle(f);
      expect(names(f)).toEqual(['Claude', 'agent 2']);
      expect((f.nativeElement as HTMLElement).querySelector('.sub-chip')!.textContent).toContain('tests');
      subs[0] = mate({ ended: false });
      h['acpSubs']({ agentId: 'c1' });
      await settle(f);
      expect(names(f)).toEqual(['Claude', 'tests', 'agent 2']);
    });

    it('closing on an older remote, which cannot remember it, still stops it', async () => {
      const { f, h } = await open(withSub, [mate()]);
      h.api.closeTeammate.mockRejectedValueOnce(new Error('not_found'));
      rows(f)[1].querySelector<HTMLButtonElement>('.close')!.click();
      await settle(f);
      expect(h.api.stopAgent).toHaveBeenCalledWith('s1');
      expect(names(f)).toEqual(['Claude', 'agent 2']);
    });

    it('one picked in the party gets its tab selected', async () => {
      const { f } = await open(withSub, [mate(idle)]);
      TestBed.inject(SubagentNames).openMate('s1');
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('s1');
      expect(TestBed.inject(SubagentNames).mateToOpen()).toBeNull();
    });

    it('one picked in the party while Overview is open is shown there', async () => {
      // Overview draws the chat itself: it needs the conversation's calls.
      const off = async () => () => {};
      const h = setup(withSub, {
        acpSubagents: vi.fn(async (id: string) => (id === 'c1' ? [mate(idle)] : [])),
        acpState: async () => ({ type: 'ready' }), acpBlocks: async () => ({ blocks: [], next: 0 }), acpResume: async () => false, acpQueue: async () => [], acpConfig: async () => [], acpCommands: async () => [],
        onAcpBlocks: off, onAcpState: off, onAcpCommands: off, onAcpConfig: off, onAcpConfigError: off, onAcpQueue: off, onAcpNotice: off,
      });
      expect(h).toBeTruthy();
      stubChat();
      const f = await render();
      await settle(f);
      const c = f.componentInstance as any;
      c.overview.open('c1');
      c.overview.show('c1');
      await settle(f);
      TestBed.inject(SubagentNames).openMate('s1');
      await settle(f);
      expect(c.overview.visible()).toBeTruthy();
      expect(c.overview.panel()).toBe('s1');
    });

    it('teammate restored after restart opens as a tab', async () => {
      const { f } = await open(withSub, [mate(idle)]);
      expect(names(f)).toEqual(['Claude', 'tests', 'agent 2']);
    });

    it('its tab has its character and the branch in the tooltip', async () => {
      const { f } = await open(withSub, [mate({ worktreeBranch: 'hmux/tests' })]);
      const row = rows(f)[1];
      expect(row.title).toContain('hmux/tests');
      expect(row.querySelector('hmx-mate-icon')!.getAttribute('data-job')).toBe('tests');
    });

    it('its closed chip keeps the character, without a dot', async () => {
      const { f } = await open(withSub, [mate({ ...idle, ended: true })]);
      const chip = (f.nativeElement as HTMLElement).querySelector('.sub-chip')!;
      expect(chip.querySelector('hmx-mate-icon')!.getAttribute('data-job')).toBe('tests');
      expect(chip.querySelector('.dot, .chip-dot')).toBeNull();
    });

    it('New Character in its menu gives it another; a later listing may change it', async () => {
      const over = { id: 's1', name: 'tests', status: 'running', kind: 'acp', parentId: 'c1', teammate: true, look: 'cat' };
      const subs: unknown[] = [mate({ agent: over })];
      const h = setup(withSub, { acpSubagents: vi.fn(async (id: string) => (id === 'c1' ? [...subs] : [])) });
      stubChat();
      const f = await render();
      await settle(f);
      const look = () => rows(f)[1].querySelector('hmx-mate-icon')!.getAttribute('data-look');
      expect(look()).toBe('cat');
      rows(f)[1].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      menu.pickLook!();
      await settle(f);
      expect(h.api.newAgentLook).toHaveBeenCalledWith('s1');
      expect(look()).toBe('fox');
      subs[0] = mate({ agent: { ...over, look: 'owl' } });
      h['acpSubs']({ agentId: 'c1' });
      await settle(f);
      expect(look()).toBe('owl');
    });

    it('a job picked from its menu is saved and shown; a later listing may change it', async () => {
      const over = { id: 's1', name: 'tests', status: 'running', kind: 'acp', parentId: 'c1', teammate: true };
      const subs: unknown[] = [mate({ agent: over })];
      const h = setup(withSub, { acpSubagents: vi.fn(async (id: string) => (id === 'c1' ? [...subs] : [])) });
      stubChat();
      const f = await render();
      await settle(f);
      const job = () => rows(f)[1].querySelector('hmx-mate-icon')!.getAttribute('data-job');
      rows(f)[1].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      await settle(f);
      menu.pickJob!('docs');
      await settle(f);
      expect(h.api.setAgentJob).toHaveBeenCalledWith('s1', 'docs');
      expect(job()).toBe('docs');
      subs[0] = mate({ agent: { ...over, job: 'data' } });
      h['acpSubs']({ agentId: 'c1' });
      await settle(f);
      expect(job()).toBe('data');
    });
  });

  it('⌘2 skips teammate tabs: it is the second top-level tab', async () => {
    const { f } = await open(withSub, [member('s1', 'tests')]);
    document.body.dispatchEvent(new KeyboardEvent('keydown', { code: 'Digit2', metaKey: true, bubbles: true, cancelable: true }));
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('a2');
  });
});

describe('background tasks of a Claude tab', () => {
  const acpApi = {
    acpState: async () => ({ type: 'ready' }), acpBlocks: async () => ({ blocks: [], next: 0 }), acpResume: async () => false,
    onAcpBlocks: async () => () => {}, onAcpState: async () => () => {}, onAcpCommands: async () => () => {}, acpCommands: async () => [],
    onAcpConfig: async () => () => {}, onAcpConfigError: async () => () => {}, acpConfig: async () => [], onAcpQueue: async () => () => {},
    onAcpNotice: async () => () => {}, acpQueue: async () => [], authStatus: async () => ({ loggedIn: true, email: null, orgName: null, plan: null }),
    acpBgTaskOutput: vi.fn(async () => ({ text: 'ready\n', offset: 6, skipped: false })),
    acpBgTasks: vi.fn(async (id: string) =>
      id === 'c1'
        ? [{ id: 'k1', toolCallId: 't1', command: 'npm run dev', description: null, outputPath: '/t/k1.output', state: 'running', startedMs: Date.now(), endedMs: null, exitCode: null, endAt: null, stopping: false }]
        : [],
    ),
  };
  const withAcp = (): StateDto => ({ ...twoAgents, workspaces: [{ ...twoAgents.workspaces[0], agents: [...twoAgents.workspaces[0].agents, { id: 'c1', name: 'Claude', status: 'idle', kind: 'acp' as const }] }] });

  it('badges the tab, lists them in the status line, and opens one in a panel', async () => {
    setup(withAcp(), acpApi);
    const f = await render();
    f.componentInstance.select('c1');
    await settle(f);
    await settle(f);
    const el = f.nativeElement as HTMLElement;
    expect(rows(f)[2].querySelector('.bg-badge')!.textContent!.trim()).toBe('1');
    expect(rows(f)[0].querySelector('.bg-badge')).toBeNull();
    const pill = el.querySelector<HTMLElement>('.status-line hmx-bg-tasks-menu button')!;
    expect(pill.textContent).toContain('1 in background');
    pill.click();
    await settle(f);
    el.querySelector<HTMLElement>('hmx-bg-tasks-menu li')!.click();
    await settle(f);
    expect(el.querySelector('hmx-chat-pane')).toBeNull();
    expect(el.querySelector('hmx-bg-task-panel .cmd')!.textContent).toContain('npm run dev');
    // Picking the tab again goes back to the chat.
    f.componentInstance.pickAgent('c1');
    await settle(f);
    expect(el.querySelector('hmx-bg-task-panel')).toBeNull();
    f.destroy();
  });

  for (const [how, act] of [
    ['restart', (c: AppComponent, a: AgentDto) => c.onMenuAction('restart', a)],
    ['reload', (c: AppComponent, a: AgentDto) => c.onPaneAction('reload', a)],
  ] as const) {
    it(`${how} of a tab at work waits, and of an idle one is done at once`, async () => {
      const acpRestartWhenDone = vi.fn().mockResolvedValueOnce(true).mockResolvedValue(false);
      const acpReload = vi.fn(async () => {});
      const h = setup(withAcp(), { ...acpApi, acpRestartWhenDone, acpReload });
      const f = await render();
      const claude = { id: 'c1', name: 'Claude', status: 'running', kind: 'acp' } as AgentDto;
      await act(f.componentInstance, claude);
      expect(acpRestartWhenDone).toHaveBeenCalledWith('c1');
      expect(h.api.restartAgent).not.toHaveBeenCalled();
      expect(acpReload).not.toHaveBeenCalled();
      await act(f.componentInstance, claude);
      expect(how === 'restart' ? h.api.restartAgent : acpReload).toHaveBeenCalledWith('c1');
      f.destroy();
    });
  }

  it('keeps the working timer when the turn ends while a background task runs (T-75)', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
    vi.setSystemTime(1_000_000 + 252_000);
    try {
      const running = { id: 'c1', name: 'Claude', status: 'running', kind: 'acp' as const, statusChangedMs: 1_000_000 };
      const state = withAcp();
      state.workspaces[0].agents = [...twoAgents.workspaces[0].agents, running];
      const h = setup(state, acpApi);
      const f = await render();
      await settle(f);
      await settle(f);
      const tab = () => rows(f)[2];
      expect(tab().querySelector('.elapsed')?.textContent).toBe('4:12');
      // The turn ends to wait on the test run: status flips and its own clock restarts.
      h['status']({ agentId: 'c1', status: 'done', claudeActive: true, statusChangedMs: 1_000_000 + 250_000 });
      await settle(f);
      expect(tab().querySelector('.elapsed')?.textContent).toBe('4:12');
      vi.advanceTimersByTime(3000);
      await settle(f);
      expect(tab().querySelector('.elapsed')?.textContent).toBe('4:15');
    } finally {
      vi.useRealTimers();
    }
  });
});

describe('split groups', () => {
  const leaf = (agentId: string) => ({ type: 'leaf' as const, agentId });
  const grouped = (tree?: unknown): StateDto => ({
    workspaces: [
      {
        id: 'w1',
        name: 'Scran',
        path: '/x',
        agents: [
          { id: 'a1', name: 'agent 1', status: 'running' },
          { id: 'a2', name: 'agent 2', status: 'idle' },
          { id: 'a3', name: 'agent 3', status: 'idle' },
        ],
        groups: [{ id: 'g1', tree: (tree ?? { type: 'split', dir: 'row', ratio: 0.5, a: leaf('a1'), b: leaf('a2') }) as any }],
      },
    ],
    selectedWorkspaceId: 'w1',
  });
  const stubs = (f: any) => f.debugElement.queryAll((d: any) => d.name === 'hmx-terminal-pane').map((d: any) => d.componentInstance as StubPane);
  const cellEls = (f: any) => Array.from((f.nativeElement as HTMLElement).querySelectorAll('hmx-agent-cell')) as HTMLElement[];

  it('selecting a member shows the group, selecting a non-member shows one cell and leaves groups unchanged', async () => {
    const h = setup(grouped());
    const f = await render();
    const el = f.nativeElement as HTMLElement;
    f.componentInstance.pickAgent('a1');
    await settle(f);
    expect(el.querySelector('hmx-group-view')).toBeTruthy();
    expect(cellEls(f).length).toBe(2);
    f.componentInstance.pickAgent('a3');
    await settle(f);
    expect(el.querySelector('hmx-group-view')).toBeNull();
    expect(cellEls(f).length).toBe(1);
    expect(h.api.setGroups).not.toHaveBeenCalled();
    f.componentInstance.pickAgent('a2');
    await settle(f);
    expect(el.querySelector('hmx-group-view')).toBeTruthy();
    f.destroy();
  });

  it('switching straight between two groups remounts the group view', async () => {
    const st = grouped();
    st.workspaces[0].agents.push({ id: 'a4', name: 'agent 4', status: 'idle' } as any);
    st.workspaces[0].groups!.push({ id: 'g2', tree: { type: 'split', dir: 'row', ratio: 0.5, a: leaf('a3'), b: leaf('a4') } as any });
    setup(st);
    const f = await render();
    const el = f.nativeElement as HTMLElement;
    f.componentInstance.pickAgent('a1');
    await settle(f);
    const first = el.querySelector('hmx-group-view');
    expect(first).toBeTruthy();
    f.componentInstance.pickAgent('a3');
    await settle(f);
    const second = el.querySelector('hmx-group-view');
    expect(second).toBeTruthy();
    expect(second).not.toBe(first);
    f.destroy();
  });

  it('only the focused cell is an active pane', async () => {
    setup(grouped());
    const f = await render();
    f.componentInstance.pickAgent('a2');
    await settle(f);
    expect(stubs(f).map((s: StubPane) => [s.agentId(), s.active()])).toEqual([['a1', false], ['a2', true]]);
    f.destroy();
  });

  it('pointerdown on another cell focuses it, and repeated focus events are idempotent', async () => {
    const h = setup(grouped());
    const f = await render();
    f.componentInstance.pickAgent('a1');
    await settle(f);
    const second = cellEls(f)[1];
    second.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    second.dispatchEvent(new Event('focusin', { bubbles: true }));
    second.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('a2');
    expect(stubs(f).map((s: StubPane) => s.active())).toEqual([false, true]);
    // the app itself never reports focus; only the focused terminal pane does
    expect(h.api.setFocusedAgent).not.toHaveBeenCalled();
    f.destroy();
  });

  it('restarting one member remounts only that member', async () => {
    setup(grouped());
    const f = await render();
    f.componentInstance.pickAgent('a1');
    await settle(f);
    const [p1, p2] = stubs(f);
    await f.componentInstance.onMenuAction('restart', { id: 'a2', name: 'agent 2', status: 'idle' });
    await settle(f);
    const [q1, q2] = stubs(f);
    expect(q1).toBe(p1);
    expect(q2).not.toBe(p2);
    f.destroy();
  });

  it('removing the focused leaf focuses its neighbour before the group is pruned', async () => {
    const tree = { type: 'split', dir: 'row', ratio: 0.5, a: leaf('a1'), b: { type: 'split', dir: 'col', ratio: 0.5, a: leaf('a2'), b: leaf('a3') } };
    const h = setup(grouped(tree));
    const f = await render();
    f.componentInstance.pickAgent('a1');
    await settle(f);
    h['removed']({ agentId: 'a1' });
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('a2');
    expect((f.nativeElement as HTMLElement).querySelector('hmx-group-view')).toBeTruthy();
    expect(cellEls(f).length).toBe(2);
    // removing one of the last two dissolves the group: neighbour still takes focus
    h['removed']({ agentId: 'a2' });
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('a3');
    expect((f.nativeElement as HTMLElement).querySelector('hmx-group-view')).toBeNull();
    expect(cellEls(f).length).toBe(1);
    f.destroy();
  });

  it('a stale group member that no longer exists does not crash and shows no group', async () => {
    setup(grouped({ type: 'split', dir: 'row', ratio: 0.5, a: leaf('a1'), b: leaf('ghost') }));
    const f = await render();
    f.componentInstance.pickAgent('a1');
    await settle(f);
    expect(cellEls(f).length).toBe(1);
    f.destroy();
  });

  it('a ratio change is applied locally and saved with setGroups', async () => {
    const h = setup(grouped());
    const f = await render();
    f.componentInstance.pickAgent('a1');
    await settle(f);
    f.debugElement.query((d: any) => d.name === 'hmx-group-view').componentInstance.ratioChange.emit({ path: [], ratio: 0.3 });
    await settle(f);
    expect(h.api.setGroups).toHaveBeenCalledTimes(1);
    const [ws, groups] = h.api.setGroups.mock.calls[0] as unknown as [string, any[]];
    expect(ws).toBe('w1');
    expect(groups[0].tree.ratio).toBe(0.3);
    f.destroy();
  });

  describe('child tabs of a grouped lead', () => {
    const withKid = (): StateDto => {
      const s = grouped();
      s.workspaces[0].agents.push({ id: 'kid', name: 'kid', status: 'idle', parentId: 'a1' } as any);
      s.workspaces[0].agents.push({ id: 'rev', name: 'rev', status: 'idle', reviewOf: 'a2' } as any);
      return s;
    };

    it('selecting a teammate keeps the group, same cell count, child shown in its lead\'s cell', async () => {
      setup(withKid());
      const f = await render();
      const el = f.nativeElement as HTMLElement;
      f.componentInstance.pickAgent('a1');
      await settle(f);
      const before = cellEls(f).length;
      f.componentInstance['acpSubs'].set({ a1: [{ id: 'kid', name: 'kid', teammate: true } as any] });
      f.componentInstance.pickAgent('kid');
      await settle(f);
      expect(el.querySelector('hmx-group-view')).toBeTruthy();
      expect(cellEls(f).length).toBe(before);
      expect(f.debugElement.query((d: any) => d.name === 'hmx-group-view').componentInstance.focusedId()).toBe('a1');
      expect(cellEls(f)[0].getAttribute('data-cell')).toBe('a1');
      const cells = f.debugElement.queryAll((d: any) => d.name === 'hmx-agent-cell').map((c: any) => c.componentInstance.agent().id);
      expect(cells).toEqual(['kid', 'a2']);
      // the lead's tab is the way back
      f.componentInstance.pickAgent('a1');
      await settle(f);
      expect(f.debugElement.queryAll((d: any) => d.name === 'hmx-agent-cell').map((c: any) => c.componentInstance.agent().id)).toEqual(['a1', 'a2']);
      f.destroy();
    });

    it('a reviewer tab of a grouped lead shows in that lead\'s cell; focusing its cell keeps the child', async () => {
      setup(withKid());
      const f = await render();
      f.componentInstance.focusAgent('rev');
      await settle(f);
      expect(f.debugElement.queryAll((d: any) => d.name === 'hmx-agent-cell').map((c: any) => c.componentInstance.agent().id)).toEqual(['a1', 'rev']);
      cellEls(f)[1].dispatchEvent(new Event('focusin', { bubbles: true }));
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('rev');
      f.destroy();
    });
  });

  describe('saving groups', () => {
    const emitRatio = (f: any, ratio = 0.3) =>
      f.debugElement.query((d: any) => d.name === 'hmx-group-view').componentInstance.ratioChange.emit({ path: [], ratio });

    it('a failed ratio save refetches state so the UI matches the backend', async () => {
      const h = setup(grouped());
      const f = await render();
      f.componentInstance.pickAgent('a1');
      await settle(f);
      h.api.setGroups.mockRejectedValueOnce(new Error('nope'));
      const getState = vi.fn(async () => grouped());
      (h.api as any).getState = getState;
      emitRatio(f);
      await settle(f);
      expect(getState).toHaveBeenCalled();
      expect((f.componentInstance.workspace()!.groups[0].tree as any).ratio).toBe(0.5);
      expect((f.nativeElement as HTMLElement).textContent).toContain('Could not save layout');
      f.destroy();
    });

    it('a failed drop save refetches state', async () => {
      const h = setup(grouped());
      const f = await render();
      h.api.setGroups.mockRejectedValueOnce(new Error('nope'));
      const getState = vi.fn(async () => grouped());
      (h.api as any).getState = getState;
      TestBed.inject(TabDrag).onDrop('a3', { kind: 'tab', agentId: 'a1' });
      await settle(f);
      expect(getState).toHaveBeenCalled();
      f.destroy();
    });

    it('a refetch landing before the save resolves keeps the local groups', async () => {
      const h = setup(grouped());
      const f = await render();
      f.componentInstance.pickAgent('a1');
      await settle(f);
      let done!: () => void;
      h.api.setGroups.mockImplementationOnce(() => new Promise<void>((r) => (done = r)));
      emitRatio(f);
      await settle(f);
      await (f.componentInstance as any).refetch();
      await settle(f);
      expect((f.componentInstance.workspace()!.groups[0].tree as any).ratio).toBe(0.3);
      done();
      await settle(f);
      f.destroy();
    });

    it('a ratio or focus change within the same group keeps the same group view element', async () => {
      setup(grouped());
      const f = await render();
      f.componentInstance.pickAgent('a1');
      await settle(f);
      const el = f.nativeElement as HTMLElement;
      const first = el.querySelector('hmx-group-view');
      emitRatio(f);
      await settle(f);
      f.componentInstance.pickAgent('a2');
      await settle(f);
      expect(el.querySelector('hmx-group-view')).toBe(first);
      f.destroy();
    });

    it('an orphan subagent (lead gone) is not draggable into a group', async () => {
      const s = grouped();
      s.workspaces[0].agents.push({ id: 'orph', name: 'orph', status: 'idle', parentId: 'gone' } as any);
      const h = setup(s);
      const f = await render();
      TestBed.inject(TabDrag).onDrop('orph', { kind: 'tab', agentId: 'a3' });
      await settle(f);
      expect(h.api.setGroups).not.toHaveBeenCalled();
      f.destroy();
    });
  });

  describe('drag into groups', () => {
    const solo = (): StateDto => {
      const s = grouped();
      s.workspaces[0].groups = [];
      s.workspaces[0].agents.push({ id: 'sub1', name: 'sub', status: 'idle', parentId: 'a1' } as any);
      return s;
    };
    const dropper = () => TestBed.inject(TabDrag);

    it('renders no cluster for solo tabs', async () => {
      setup(solo());
      const f = await render();
      expect((f.nativeElement as HTMLElement).querySelectorAll('.cluster').length).toBe(0);
      expect((f.nativeElement as HTMLElement).querySelectorAll('[data-tab]').length).toBe(3);
      f.destroy();
    });

    it('renders one cluster around a group\'s members', async () => {
      setup(grouped());
      const f = await render();
      const el = f.nativeElement as HTMLElement;
      expect(el.querySelectorAll('.cluster').length).toBe(1);
      expect(el.querySelectorAll('.cluster [data-tab]').length).toBe(2);
      expect(el.querySelectorAll('.tabs[data-strip]').length).toBe(1);
      expect(el.querySelector('.cluster')?.getAttribute('aria-label')).toBe('Split group of 2');
      f.destroy();
    });

    it('dropping a tab on a solo tab saves a two-leaf group', async () => {
      const h = setup(solo());
      const f = await render();
      dropper().onDrop('a2', { kind: 'tab', agentId: 'a1' });
      await settle(f);
      expect(h.api.setGroups).toHaveBeenCalledTimes(1);
      const [ws, groups] = h.api.setGroups.mock.calls[0] as unknown as [string, any[]];
      expect(ws).toBe('w1');
      expect(groups.length).toBe(1);
      expect(groups[0].tree.type).toBe('split');
      f.destroy();
    });

    it('dropping on strip space removes the tab from its group', async () => {
      const h = setup(grouped({ type: 'split', dir: 'row', ratio: 0.5, a: leaf('a1'), b: { type: 'split', dir: 'col', ratio: 0.5, a: leaf('a2'), b: leaf('a3') } }));
      const f = await render();
      dropper().onDrop('a3', { kind: 'strip' });
      await settle(f);
      const groups = (h.api.setGroups.mock.calls[0] as unknown as [string, any[]])[1];
      expect(JSON.stringify(groups)).not.toContain('a3');
      f.destroy();
    });

    it('refused drops make no call: subagent tab, own cell, none, solo tab on strip', async () => {
      const h = setup(solo());
      const f = await render();
      dropper().onDrop('sub1', { kind: 'tab', agentId: 'a2' });
      dropper().onDrop('a2', { kind: 'cell', agentId: 'a2', zone: 'left' });
      dropper().onDrop('a2', { kind: 'none' });
      dropper().onDrop('a2', { kind: 'strip' });
      dropper().onDrop('nope', { kind: 'tab', agentId: 'a2' });
      await settle(f);
      expect(h.api.setGroups).not.toHaveBeenCalled();
      f.destroy();
    });

    describe('a terminal', () => {
      const withTerminal = (link?: object, groups: unknown[] = []): StateDto => {
        const s = solo();
        s.workspaces[0].agents.push({ id: 't1', name: 'Terminal', status: 'idle', kind: 'shell', ...(link ? { link } : {}) } as any);
        s.workspaces[0].groups = groups as any;
        return s;
      };
      const pair = (a: string, b: string) => ({ type: 'split', dir: 'row', ratio: 0.5, a: leaf(a), b: leaf(b) });
      const drop = async (s: StateDto, drag: string, target: any, save?: () => Promise<void>) => {
        const h = setup(s);
        const linkTerminal = vi.fn(async (_t: string, _a: string) => {});
        (h.api as any).linkTerminal = linkTerminal;
        if (save) h.api.setGroups.mockImplementation(save as any);
        const f = await render();
        dropper().onDrop(drag, target);
        await settle(f);
        f.destroy();
        return { h, linkTerminal };
      };

      it('dropped beside an agent is linked to it, once the split is saved', async () => {
        const { h, linkTerminal } = await drop(withTerminal(), 't1', { kind: 'cell', agentId: 'a1', zone: 'left' });
        expect(linkTerminal.mock.calls).toEqual([['t1', 'a1']]);
        expect(h.api.setGroups.mock.invocationCallOrder[0]).toBeLessThan(linkTerminal.mock.invocationCallOrder[0]);
      });

      it('is linked too when the agent is dropped on it', async () => {
        const { linkTerminal } = await drop(withTerminal(), 'a2', { kind: 'tab', agentId: 't1' });
        expect(linkTerminal.mock.calls).toEqual([['t1', 'a2']]);
      });

      it('keeps the agent it is linked to', async () => {
        const { linkTerminal } = await drop(withTerminal({ agentId: 'a2', name: 'agent 2', guide: false, opened: false }), 't1', { kind: 'cell', agentId: 'a1', zone: 'left' });
        expect(linkTerminal).not.toHaveBeenCalled();
      });

      it('unlinked by hand stays so when moved inside its split', async () => {
        const { h, linkTerminal } = await drop(withTerminal(undefined, [{ id: 'g1', tree: pair('a1', 't1') }]), 't1', { kind: 'cell', agentId: 'a1', zone: 'left' });
        expect(h.api.setGroups).toHaveBeenCalled();
        expect(linkTerminal).not.toHaveBeenCalled();
      });

      it('is not linked when the split could not be saved', async () => {
        const { linkTerminal } = await drop(withTerminal(), 't1', { kind: 'cell', agentId: 'a1', zone: 'left' }, async () => Promise.reject(new Error('no')));
        expect(linkTerminal).not.toHaveBeenCalled();
      });
    });

    it('dropping on a cell edge splits that side', async () => {
      const h = setup(solo());
      const f = await render();
      dropper().onDrop('a2', { kind: 'cell', agentId: 'a1', zone: 'bottom' });
      await settle(f);
      const groups = (h.api.setGroups.mock.calls[0] as unknown as [string, any[]])[1];
      expect(groups[0].tree.dir).toBe('col');
      f.destroy();
    });
  });
  describe('per-pane actions', () => {
    const press = (init: KeyboardEventInit) => {
      const ev = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init });
      document.body.dispatchEvent(ev);
      return ev;
    };
    // List order is a1 a2 a3 but group {a1,a3} sits together: the strip shows a1 a3 a2.
    const spread = (): StateDto => grouped({ type: 'split', dir: 'row', ratio: 0.5, a: leaf('a1'), b: leaf('a3') });

    it('a file drop writes to the focused cell\'s agent', async () => {
      const h = setup(grouped());
      const f = await render();
      f.componentInstance.pickAgent('a1');
      await settle(f);
      f.debugElement.query((d: any) => d.name === 'hmx-group-view').componentInstance.focusCell.emit('a2');
      await settle(f);
      h['drop']({ type: 'drop', paths: ['/x/a b.png'] });
      await settle(f);
      expect(h.api.writePane).toHaveBeenCalledTimes(1);
      expect(h.api.writePane).toHaveBeenCalledWith('a2', '/x/a\\ b.png ');
      f.destroy();
    });

    it('a picker in an unfocused cell focuses that cell first', async () => {
      const st = grouped();
      st.workspaces[0].agents[0] = { id: 'a1', name: 'agent 1', status: 'running', kind: 'claude' } as any;
      st.workspaces[0].agents[1] = { id: 'a2', name: 'agent 2', status: 'idle', kind: 'claude' } as any;
      setup(st);
      const f = await render();
      f.componentInstance.pickAgent('a1');
      await settle(f);
      const cells = f.debugElement.queryAll((d: any) => d.name === 'hmx-agent-cell');
      const second = cells.find((c: any) => c.componentInstance.agent().id === 'a2')!;
      const spy = vi.spyOn(second.componentInstance, 'focus');
      second.componentInstance.pickerDone();
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('a2');
      expect(spy).toHaveBeenCalled();
      f.destroy();
    });

    it('⌘N follows the displayed strip order (group members pulled together)', async () => {
      // list order a1 a2 a3, group {a1,a3}: strip shows a1 a3 a2
      setup(spread());
      const f = await render();
      press({ code: 'Digit2', metaKey: true });
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('a3');
      press({ code: 'Digit3', metaKey: true });
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('a2');
      f.destroy();
    });

    it('⌘2 on a grouped tab shows its group focused on that tab', async () => {
      setup(grouped());
      const f = await render();
      f.componentInstance.pickAgent('a3');
      await settle(f);
      press({ code: 'Digit2', metaKey: true });
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('a2');
      expect((f.nativeElement as HTMLElement).querySelector('hmx-group-view')).toBeTruthy();
      expect(f.debugElement.query((d: any) => d.name === 'hmx-group-view').componentInstance.focusedId()).toBe('a2');
      f.destroy();
    });

    it('focusAgent (Board openTab) on a grouped tab shows its group focused on it', async () => {
      setup(grouped());
      const f = await render();
      f.componentInstance.pickAgent('a3');
      await settle(f);
      f.componentInstance.focusAgent('a2');
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('a2');
      expect(f.debugElement.query((d: any) => d.name === 'hmx-group-view').componentInstance.focusedId()).toBe('a2');
      f.destroy();
    });

    it('⌘W closes the focused cell\'s agent and the pair dissolves onto its neighbour', async () => {
      const h = setup(grouped());
      const f = await render();
      f.componentInstance.pickAgent('a1');
      await settle(f);
      f.debugElement.query((d: any) => d.name === 'hmx-group-view').componentInstance.focusCell.emit('a2');
      await settle(f);
      const spy = vi.spyOn(f.componentInstance, 'closeTab');
      press({ code: 'KeyW', metaKey: true });
      await settle(f);
      expect(spy).toHaveBeenCalledWith(expect.objectContaining({ id: 'a2' }));
      h['removed']({ agentId: 'a2' });
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('a1');
      expect((f.nativeElement as HTMLElement).querySelector('hmx-group-view')).toBeNull();
      f.destroy();
    });

    it('opening Board then switching project and back restores the group with the same focus', async () => {
      const st = grouped();
      st.workspaces.push({ id: 'w2', name: 'Other', path: '/y', agents: [{ id: 'b1', name: 'b', status: 'idle' }], groups: [] } as any);
      setup(st);
      const f = await render();
      f.componentInstance.pickAgent('a1');
      await settle(f);
      f.debugElement.query((d: any) => d.name === 'hmx-group-view').componentInstance.focusCell.emit('a2');
      await settle(f);
      f.componentInstance.toggleBoard();
      await settle(f);
      f.componentInstance.toggleBoard();
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('a2');
      f.componentInstance.pickWorkspace('w2');
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('b1');
      f.componentInstance.pickWorkspace('w1');
      await settle(f);
      expect(f.componentInstance.selectedId()).toBe('a2');
      const gv = f.debugElement.query((d: any) => d.name === 'hmx-group-view');
      expect(gv.componentInstance.focusedId()).toBe('a2');
      f.destroy();
    });
  });
});

describe('sidebar groups', () => {
  /** A terminal opened before the agent. */
  const mixed: StateDto = {
    workspaces: [
      { groups: [], id: 'w1', name: 'Scran', path: '/x', agents: [
        { id: 't1', name: 'cargo test', status: 'stopped', kind: 'shell' },
        { id: 'a', name: 'qa notes', status: 'idle', kind: 'claude' },
      ] },
    ],
  };
  const digit = (n: number) => document.dispatchEvent(new KeyboardEvent('keydown', { code: `Digit${n}`, key: `${n}`, metaKey: true, bubbles: true }));

  beforeEach(() => localStorage.removeItem('hmux.sideRail'));
  afterEach(() => localStorage.removeItem('hmux.sideRail'));

  it('sidebar_numbers_agents_first', async () => {
    setup(mixed);
    const f = await render();
    digit(2);
    await settle(f);
    digit(1);
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('a');
    digit(2);
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('t1');
    f.destroy();
  });

  const only = (kind: 'shell' | 'claude'): StateDto => {
    const s = structuredClone(mixed);
    s.workspaces[0].agents = s.workspaces[0].agents.filter((a) => a.kind === kind);
    return s;
  };
  async function sidebar(state: StateDto, o: { rail?: boolean; over?: Record<string, unknown> } = {}) {
    const h = setup(state, o.over);
    const f = await render();
    if (o.rail) f.componentInstance.toggleSideRail();
    await settle(f);
    return { f, h, nav: (f.nativeElement as HTMLElement).querySelector<HTMLElement>('nav.agent-side')! };
  }
  const tabIds = (root: Element) => Array.from(root.querySelectorAll<HTMLElement>('[data-tab]')).map((t) => t.dataset['tab']);
  const inOrder = (...els: (Element | null)[]) =>
    els.every((e, i) => !!e && (i === 0 || !!(els[i - 1]!.compareDocumentPosition(e) & Node.DOCUMENT_POSITION_FOLLOWING)));

  it('sidebar_groups', async () => {
    const { f, nav } = await sidebar(mixed, { rail: true });
    expect(nav.getAttribute('aria-label')).toBe('Agents and terminals');
    expect(tabIds(nav.querySelector('.side-terms')!)).toEqual(['t1']);
    expect(inOrder(nav.querySelector('[data-tab="a"]'), nav.querySelector('hmx-new-agent-menu'), nav.querySelector('.side-terms'), nav.querySelector('.side-collapse'))).toBe(true);
    f.destroy();
  });

  it('new_terminal_button', async () => {
    const createAgent = vi.fn(async () => ({ id: 'n', name: 'zsh', status: 'idle', kind: 'shell' }));
    const { f, nav } = await sidebar(mixed, { over: { createAgent } });
    nav.querySelector<HTMLButtonElement>('.new-term')!.click();
    await settle(f);
    expect(createAgent).toHaveBeenCalledWith('w1', undefined, 'shell');
    f.destroy();
  });

  it('no_terminals', async () => {
    const { f, nav } = await sidebar(only('claude'));
    expect(nav.querySelector('.side-terms, .new-term')).toBeNull();
    expect(nav.querySelector('hmx-new-agent-menu')).toBeTruthy();
    f.destroy();
  });

  describe('saved servers', () => {
    const web = { id: 'web-1', name: 'web-1', host: 'web-1.example.com', stayConnected: 'always', state: { kind: 'connected' }, openTabs: 0 };
    const having = (dto: { servers?: unknown[]; available?: string[] }, more: Record<string, unknown> = {}) => ({
      servers: vi.fn(async () => ({ servers: [], available: [], ...dto })), onServersChanged: async () => () => {}, ...more,
    });
    const arrow = (nav: HTMLElement) => nav.querySelector<HTMLButtonElement>('hmx-server-menu .new-term');

    it('without one, and no host in the ssh config, there is no arrow', async () => {
      const { f, nav } = await sidebar(mixed, { over: having({}) });
      expect(arrow(nav)).toBeNull();
      f.destroy();
    });

    it('the heading and arrow show with no terminal open', async () => {
      for (const dto of [{ servers: [web] }, { available: ['nas'] }]) {
        const { f, nav } = await sidebar(only('claude'), { over: having(dto) });
        expect(nav.querySelector('.side-terms .side-head')!.textContent).toContain('Terminals');
        expect(arrow(nav)).toBeTruthy();
        f.destroy();
        TestBed.resetTestingModule();
      }
    });

    it('collapsed, the arrow is under the +', async () => {
      const { f, nav } = await sidebar(mixed, { rail: true, over: having({ servers: [web] }) });
      expect(inOrder(nav.querySelector('[data-tab="t1"]'), nav.querySelector('.side-terms > .new-term'), arrow(nav))).toBe(true);
      f.destroy();
    });

    it('a remote workspace has none', async () => {
      const far = structuredClone(mixed);
      far.workspaces[0].connectionId = 'r1';
      const { f, nav } = await sidebar(far, { over: having({ servers: [web] }) });
      expect(arrow(nav)).toBeNull();
      f.destroy();
    });

    it('a pick opens a shell there and selects its tab', async () => {
      const serversOpen = vi.fn(async () => ({ id: 'n1', name: 'web-1', status: 'idle', kind: 'shell', server: { id: 'web-1' } }));
      const { f, nav } = await sidebar(mixed, { over: having({ servers: [web] }, { serversOpen }) });
      arrow(nav)!.click();
      await settle(f);
      nav.querySelector<HTMLButtonElement>('[data-server="web-1"]')!.click();
      await settle(f);
      expect(serversOpen).toHaveBeenCalledWith('w1', 'web-1');
      expect(f.componentInstance.selectedId()).toBe('n1');
      f.destroy();
    });

    it('how its shell ended comes with its status', async () => {
      const s = structuredClone(mixed);
      Object.assign(s.workspaces[0].agents.find((a) => a.id === 't1')!, { server: { id: 'web-1' } });
      const { f, h } = await sidebar(s, { over: having({ servers: [web] }) });
      const tab = () => f.componentInstance.workspaces()[0].agents.find((a) => a.id === 't1')!;
      h['status']({ agentId: 't1', status: 'stopped', claudeActive: false, serverExit: 255 });
      expect(tab().server).toEqual({ id: 'web-1', exit: 255 });
      h['status']({ agentId: 't1', status: 'idle', claudeActive: false });
      expect(tab().server!.exit).toBeUndefined();
      f.destroy();
    });
  });

  it('only_terminals', async () => {
    const { f, nav } = await sidebar(only('shell'), { rail: true });
    expect(inOrder(nav.querySelector('hmx-new-agent-menu'), nav.querySelector('.side-terms'))).toBe(true);
    f.destroy();
  });

  it('headings', async () => {
    const { f, nav } = await sidebar(mixed);
    expect(Array.from(nav.querySelectorAll('.side-head')).map((h) => h.textContent!.trim())).toEqual(['Chats', 'Terminals']);
    expect(nav.querySelector('.side-head hmx-new-agent-menu')).toBeTruthy();
    f.componentInstance.toggleSideRail();
    await settle(f);
    expect(nav.querySelector('.side-head')).toBeNull();
    f.destroy();
  });

  it('ticket_agents_have_their_own_group', async () => {
    const s = structuredClone(mixed);
    s.workspaces[0].agents.unshift({ id: 'k', name: 'T-4 Fix it', status: 'running', kind: 'claude', ticketOf: 'T-4' });
    const { f, nav } = await sidebar(s);
    expect(Array.from(nav.querySelectorAll('.side-head')).map((h) => h.textContent!.trim())).toEqual(['Chats', 'Tickets', 'Terminals']);
    expect(tabIds(nav)).toEqual(['a', 'k', 't1']);
    expect(tabIds(nav.querySelector('.side-tickets')!)).toEqual(['k']);
    const tab = nav.querySelector('[data-tab="k"]')!;
    expect([tab.querySelector('.tid')!.textContent, tab.querySelector('.name')!.textContent]).toEqual(['T-4', 'Fix it']);
    digit(2);
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('k');
    f.destroy();
  });

  it('title_bar_has_no_tabs', async () => {
    setup(mixed);
    const f = await render();
    const bar = (f.nativeElement as HTMLElement).querySelector('.chrome')!;
    expect(bar.querySelector('.tab, .side-terms, .side-head, hmx-new-agent-menu')).toBeNull();
    f.destroy();
  });

  it('closing_a_tab_selects_the_next_one_on_screen', async () => {
    const s = structuredClone(mixed);
    s.workspaces[0].agents = [
      { id: 'a1', name: 'a1', status: 'idle', kind: 'claude' },
      { id: 't1', name: 't1', status: 'idle', kind: 'shell' },
      { id: 'a2', name: 'a2', status: 'idle', kind: 'claude' },
    ];
    const h = setup(s);
    const f = await render();
    f.componentInstance.select('a1');
    await settle(f);
    h['removed']({ agentId: 'a1' });
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('a2');
    f.destroy();
  });

  describe('name label on the rail', () => {
    const over = (el: Element) => el.dispatchEvent(new Event('pointerover', { bubbles: true }));
    const label = (f: { nativeElement: HTMLElement }) => f.nativeElement.querySelector<HTMLElement>('hmx-rail-label');
    async function hovered(state: StateDto = mixed, id = 't1') {
      const r = await sidebar(state, { rail: true });
      const tab = r.nav.querySelector<HTMLElement>(`[data-tab="${id}"]`)!;
      over(tab);
      r.f.detectChanges();
      return { ...r, tab };
    }

    it('rail_label_shows_name_state_and_number', async () => {
      const { f, tab } = await hovered();
      expect(label(f)!.textContent).toContain('cargo test');
      expect(label(f)!.querySelector('.state.stopped')!.textContent).toBe('Stopped');
      expect(label(f)!.textContent).toContain('⌘2');
      expect(label(f)!.closest('.tabs')).toBeNull();
      tab.dispatchEvent(new Event('pointerleave'));
      f.detectChanges();
      expect(label(f)).toBeNull();
      f.destroy();
    });

    it('says_who_created_a_tab', async () => {
      const s = structuredClone(mixed);
      s.workspaces[0].agents[1].createdBy = 'lead';
      const { f } = await hovered(s, 'a');
      expect(label(f)!.textContent).toContain('⌘1 · created by lead');
      f.destroy();
    });

    it('label_on_keyboard_focus', async () => {
      const { f, nav } = await sidebar(mixed, { rail: true });
      const btn = nav.querySelector<HTMLElement>('[data-tab="t1"] .tab-btn')!;
      document.body.appendChild(f.nativeElement);
      btn.focus();
      f.detectChanges();
      expect(label(f)!.textContent).toContain('cargo test');
      btn.blur();
      f.detectChanges();
      expect(label(f)).toBeNull();
      f.destroy();
    });

    it('label_goes_with_its_tab', async () => {
      const { f, h } = await hovered();
      h['removed']({ agentId: 't1' });
      await settle(f);
      expect(label(f)).toBeNull();
      f.destroy();
    });

    it('label_goes_when_its_tab_is_redrawn', async () => {
      // A split that dissolves draws its last tab anew: the old element is gone, and never says the pointer left.
      const s = structuredClone(mixed);
      s.workspaces[0].agents.push({ id: 't2', name: 'zsh', status: 'idle', kind: 'shell' });
      s.workspaces[0].groups = [{ id: 'g', tree: { type: 'split', dir: 'row', ratio: 0.5, a: { type: 'leaf', agentId: 't1' }, b: { type: 'leaf', agentId: 't2' } } }];
      const { f, h, tab } = await hovered(s, 't2');
      expect(label(f)).toBeTruthy();
      h['removed']({ agentId: 't1' });
      await settle(f);
      f.detectChanges();
      expect(tab.isConnected).toBe(false);
      expect(label(f)).toBeNull();
      f.destroy();
    });

    it('a_split_has_no_system_tooltip_on_the_rail', async () => {
      const s = structuredClone(mixed);
      s.workspaces[0].groups = [{ id: 'g', tree: { type: 'split', dir: 'row', ratio: 0.5, a: { type: 'leaf', agentId: 't1' }, b: { type: 'leaf', agentId: 'a' } } }];
      const { f, nav } = await sidebar(s, { rail: true });
      expect(nav.querySelector('.cluster')!.getAttribute('title')).toBeNull();
      f.componentInstance.toggleSideRail();
      await settle(f);
      expect(nav.querySelector('.cluster')!.getAttribute('title')).toBe('Split: 2 tabs side by side');
      f.destroy();
    });

    it('label_follows_a_scroll_until_its_tab_is_out_of_view', async () => {
      // Tabbing to a tab out of view scrolls it in: that scroll must not take its label away.
      const { f, nav, tab } = await hovered();
      const list = nav.querySelector<HTMLElement>('.tabs')!;
      list.getBoundingClientRect = () => ({ top: 50, bottom: 500 }) as DOMRect;
      const scrollTo = (top: number) => {
        tab.getBoundingClientRect = () => ({ top, bottom: top + 36, height: 36, right: 46 }) as DOMRect;
        list.dispatchEvent(new Event('scroll'));
        f.detectChanges();
      };
      scrollTo(200);
      await settle(f);
      expect(label(f)!.style.top).toBe('218px');
      scrollTo(10);
      expect(label(f)).toBeNull();
      f.destroy();
    });

    it('label_hides_on_press', async () => {
      const { f, tab } = await hovered();
      tab.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true, button: 2 }));
      f.detectChanges();
      expect(label(f)).toBeNull();
      f.destroy();
    });

    it('no_label_while_renaming', async () => {
      const { f } = await hovered();
      f.componentInstance.editingId.set('t1');
      f.detectChanges();
      expect(label(f)).toBeNull();
      f.destroy();
    });

    it('no_label_while_dragging', async () => {
      const { f } = await hovered();
      (TestBed.inject(TabDrag).state as any).set({ agentId: 'a', x: 0, y: 0 });
      f.detectChanges();
      expect(label(f)).toBeNull();
      f.destroy();
    });

    it('burners_hide_the_label', async () => {
      const s = structuredClone(mixed);
      s.workspaces[0].agents[1] = { ...s.workspaces[0].agents[1], status: 'running', subagents: [{ id: 's1', agentType: 'Explore', label: 'tests', running: true, startedMs: 1 }] as any };
      const { f, tab } = await hovered(s, 'a');
      const row = tab.querySelector('hmx-burner-row')!;
      over(row);
      f.detectChanges();
      expect(label(f)).toBeNull();
      over(tab);
      f.detectChanges();
      expect(label(f)).toBeTruthy();
      TestBed.inject(BurnerPopup).shown.set({ leadId: 'a', tab, keyboard: false });
      f.detectChanges();
      expect(label(f)).toBeNull();
      f.destroy();
    });

    it('system_tooltip_only_off_the_rail', async () => {
      const { f, nav } = await sidebar(mixed, { rail: true });
      const title = (root: Element) => root.querySelector('[data-tab="t1"]')!.getAttribute('title');
      expect(title(nav)).toBeNull();
      f.componentInstance.toggleSideRail();
      await settle(f);
      expect(title(nav)).toBe('cargo test — Stopped · ⌘2');
      over(nav.querySelector('[data-tab="t1"]')!);
      f.detectChanges();
      expect(label(f)).toBeNull();
      f.destroy();
    });
  });

  it('escape_in_a_rule_edit_keeps_settings_open', async () => {
    const about = { available: true, writable: true, enabled: true, max: 30, rules: ['Be brief'], suggestions: [] };
    setup(
      { workspaces: [{ id: 'w1', name: 'Scran', path: '/x', agents: [], groups: [] }], currentWorkspaceId: 'w1' } as unknown as StateDto,
      { aboutYou: vi.fn(async () => about), onAboutYouChanged: vi.fn(async () => () => {}) },
    );
    const f = TestBed.createComponent(AppComponent);
    const settle = async () => {
      for (let i = 0; i < 4; i++) {
        await new Promise((r) => setTimeout(r));
        f.detectChanges();
      }
    };
    await settle();
    f.componentInstance.toggleSettings();
    await settle();
    const root = f.nativeElement as HTMLElement;
    Array.from(root.querySelectorAll<HTMLButtonElement>('.nav-item')).find((b) => b.textContent!.trim() === 'Agents')!.click();
    await settle();
    root.querySelector<HTMLButtonElement>('[data-agent="claude"] button.hmx-set-open')!.click();
    await settle();
    root.querySelector<HTMLButtonElement>('hmx-about-you-settings [aria-label=Edit]')!.click();
    await settle();
    const input = root.querySelector<HTMLInputElement>('hmx-about-you-settings input')!;
    input.focus();
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    await settle();
    expect(f.componentInstance.settingsOpen()).toBe(true);
    expect(root.querySelector('hmx-about-you-settings input')).toBeNull();
    f.destroy();
  });

  describe('find rules', () => {
    const agent = { id: 'f1', name: 'Find rules', status: 'running' as const, kind: 'acp' as const };
    const local = { id: 'w1', name: 'Scran', path: '/x', agents: [], groups: [] };
    const remote = { id: 'w2', name: 'Box', path: '/y', agents: [], groups: [], connectionId: 'r1' };

    async function open(over: Record<string, unknown> = {}, current = 'w1', workspaces: unknown[] = [local, remote]) {
      const api = {
        createAgent: vi.fn(async () => agent),
        aboutYouFind: vi.fn(async () => 'the prompt'),
        acpPrompt: vi.fn(async () => {}),
        removeAgent: vi.fn(async () => {}),
        ...over,
      };
      setup({ workspaces, currentWorkspaceId: current } as unknown as StateDto, api);
      TestBed.overrideComponent(AgentCellComponent, { remove: { imports: [ChatPaneComponent] }, add: { imports: [StubChat] } });
      const f = TestBed.createComponent(AppComponent);
      const settle = async () => {
        for (let i = 0; i < 4; i++) {
          await new Promise((r) => setTimeout(r));
          f.detectChanges();
        }
      };
      await settle();
      const c = f.componentInstance;
      c.toggleSettings();
      await c.findRules();
      await settle();
      return { f, c, api };
    }

    it('find_rules_opens_a_claude_tab_and_sends_the_prompt', async () => {
      const { f, c, api } = await open();
      expect(api.createAgent).toHaveBeenCalledWith('w1', 'Find rules', 'acp');
      expect(api.aboutYouFind).toHaveBeenCalledWith('f1');
      expect(api.acpPrompt).toHaveBeenCalledWith('f1', 'the prompt');
      expect(c.settingsOpen()).toBe(false);
      expect(c.workspace()!.agents.map((a) => a.id)).toEqual(['f1']);
      expect(c.selectedId()).toBe('f1');
      f.destroy();
    });

    it('find_rules_uses_a_local_workspace_when_a_remote_one_is_open', async () => {
      const { f, c, api } = await open({}, 'w2', [remote, local]);
      expect(api.createAgent).toHaveBeenCalledWith('w1', 'Find rules', 'acp');
      expect(c.workspace()!.id).toBe('w1');
      f.destroy();
    });

    it('find_rules_without_a_local_workspace_says_so', async () => {
      const { f, c, api } = await open({}, 'w2', [remote]);
      expect(api.createAgent).not.toHaveBeenCalled();
      expect(c.error()).toBe('Add a workspace on this Mac first.');
      f.destroy();
    });

    it('find_rules_failure_removes_the_tab_and_shows_why', async () => {
      const { f, c, api } = await open({ aboutYouFind: vi.fn(async () => Promise.reject('No project notes to read yet.')) });
      expect(api.removeAgent).toHaveBeenCalledWith('f1');
      expect(api.acpPrompt).not.toHaveBeenCalled();
      expect(c.workspace()!.agents).toEqual([]);
      expect(c.error()).toBe('No project notes to read yet.');
      f.destroy();
    });

    it("a tab whose Claude runs here opens its login on this Mac, though its workspace is a remote's", async () => {
      const acpLogin = vi.fn(async () => ({ ...agent, id: 'l1', kind: 'shell' as const }));
      const { f, c } = await open({ acpLogin, aboutYouFind: vi.fn(async () => Promise.reject('no')) }, 'w2', [remote, local]);
      TestBed.inject(ClaudeHere).install.set({ id: 'app-1', name: 'Studio' });
      c.switchWorkspace('w2');
      await c.agentLogin({ ...agent, id: 'c1', kind: 'acp', runOn: { appId: 'app-1', name: 'Studio' } });
      expect(acpLogin).toHaveBeenCalledExactlyOnceWith('w1', undefined);
      expect(c.workspace()!.id).toBe('w1');
      f.destroy();
    });

    it('signing in from Settings opens the login on this Mac, also with a remote workspace open', async () => {
      const acpLogin = vi.fn(async () => ({ ...agent, id: 'l1', kind: 'shell' as const }));
      const { f, c } = await open({ acpLogin, aboutYouFind: vi.fn(async () => Promise.reject('no')) }, 'w2', [remote, local]);
      c.switchWorkspace('w2');
      c.toggleSettings();
      await c.signInAgent('grok');
      expect(acpLogin).toHaveBeenCalledExactlyOnceWith('w1', 'grok');
      expect(c.settingsOpen()).toBe(false);
      expect(c.workspace()!.id).toBe('w1');
      expect(c.selectedId()).toBe('l1');
      f.destroy();
    });
  });
});

describe('Edit commands…', () => {
  const FILE = '.hmux/commands.json';
  // The view keeps each project's tabs for the life of the module: fresh ids per test.
  let n = 0;
  let w1 = '';
  let w2 = '';
  let home = '';

  function files(over: Record<string, ReturnType<typeof vi.fn>> = {}, onHome = false) {
    [w1, w2, home] = ['w1', 'w2', 'h'].map((id) => `${id}-edit${n}`);
    n++;
    const m: Record<string, ReturnType<typeof vi.fn>> = {
      commandsFile: vi.fn(async () => `/x/${FILE}`),
      editCommandsFile: vi.fn(async () => {}),
      filesList: vi.fn(async () => []),
      fileRead: vi.fn(async (_ws: string, path: string) => ({ text: `text of ${path}`, version: '1', size: 1, tooLarge: false })),
      fileVersion: vi.fn(async () => '1'),
      gitStatus: vi.fn(async () => null),
      ...over,
    };
    setup(
      {
        workspaces: [
          { ...twoProjects.workspaces[0], id: w1 },
          { ...twoProjects.workspaces[1], id: w2 },
          { groups: [], id: home, name: 'Home', path: '/Users/me', isHome: true, agents: [] },
        ],
        selectedWorkspaceId: onHome ? home : w1,
      },
      m,
    );
    return m;
  }

  async function flush(f: ComponentFixture<AppComponent>) {
    for (let i = 0; i < 4; i++) await settle(f);
  }

  async function run(f: ComponentFixture<AppComponent>) {
    f.componentInstance.paletteItems().find((e) => e.id === 'edit-commands')!.run();
    await flush(f);
  }

  const q = (f: ComponentFixture<AppComponent>, sel: string) => (f.nativeElement as HTMLElement).querySelector<HTMLElement>(sel);
  const activeTab = (f: ComponentFixture<AppComponent>) => q(f, 'hmx-files-view .ftab.sel')?.getAttribute('title');
  const editorText = (f: ComponentFixture<AppComponent>) => q(f, 'hmx-files-view .cm-content')?.textContent;
  const view = (f: ComponentFixture<AppComponent>) =>
    f.debugElement.query((d) => d.name === 'hmx-files-view').componentInstance as FilesViewComponent;

  beforeEach(() => {
    TestBed.resetTestingModule();
    Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList;
  });

  it('shows the file in the Files view, with the keyboard in the editor', async () => {
    const m = files();
    const f = await render();
    document.body.appendChild(f.nativeElement);
    await run(f);
    expect(m['commandsFile']).toHaveBeenCalledWith(w1);
    expect(activeTab(f)).toBe(FILE);
    expect(editorText(f)).toBe(`text of ${FILE}`);
    expect(document.activeElement?.closest('.cm-editor')).toBeTruthy();
    expect(m['editCommandsFile']).not.toHaveBeenCalled();
    f.nativeElement.remove();
  });

  it('brings it to the front when another file is open, keeping unsaved edits', async () => {
    const m = files();
    const f = await render();
    await run(f);
    EditorView.findFromDOM(q(f, 'hmx-files-view .cm-editor')!)!.dispatch({ changes: { from: 0, insert: 'edited ' } });
    await view(f).openFile('other.txt');
    await flush(f);
    expect(activeTab(f)).toBe('other.txt');
    await run(f);
    expect(activeTab(f)).toBe(FILE);
    expect(editorText(f)).toBe(`edited text of ${FILE}`);
    // Already in front: nothing is read again.
    await run(f);
    expect(editorText(f)).toBe(`edited text of ${FILE}`);
    expect(m['fileRead'].mock.calls.filter((c) => c[1] === FILE).length).toBe(1);
  });

  it('shows the error and opens nothing when the file cannot be made', async () => {
    const m = files({ commandsFile: vi.fn(async () => Promise.reject('no access')) });
    const f = await render();
    await run(f);
    expect(f.componentInstance.error()).toBe('Could not open commands file: no access');
    expect(q(f, 'hmx-files-view')).toBeNull();
    expect(m['editCommandsFile']).not.toHaveBeenCalled();
  });

  it('opens nothing when the workspace changed before the answer', async () => {
    let answer!: (p: string) => void;
    const m = files({ commandsFile: vi.fn(() => new Promise<string>((r) => (answer = r))) });
    const f = await render();
    await run(f);
    await pickProject(f, 1);
    expect(f.componentInstance.workspace()?.id).toBe(w2);
    answer(`/x/${FILE}`);
    await flush(f);
    expect(q(f, 'hmx-files-view')).toBeNull();
    f.componentInstance.openFiles();
    await flush(f);
    expect(activeTab(f)).toBeUndefined();
    expect(m['fileRead']).not.toHaveBeenCalled();
  });

  it('on the home workspace keeps the default app', async () => {
    const m = files({}, true);
    const f = await render();
    await run(f);
    expect(m['editCommandsFile']).toHaveBeenCalledWith(home);
    expect(m['commandsFile']).not.toHaveBeenCalled();
    expect(q(f, 'hmx-files-view')).toBeNull();
  });
});

describe('simulator tabs', () => {
  const leaf = (agentId: string) => ({ type: 'leaf' as const, agentId });
  const device = (over: Record<string, unknown> = {}) => ({ udid: 'U1', name: 'iPhone 17', os: 'iOS 26.5', tablet: false, state: 'on', touch: 'works', bootError: null, ...over });
  const listed = (...devices: unknown[]) => ({ available: true, reason: null, devices });
  const withSim = (split = false): StateDto => ({
    workspaces: [
      {
        id: 'w1',
        name: 'Scran',
        path: '/x',
        agents: [
          { id: 'a1', name: 'agent 1', status: 'idle', kind: 'claude' },
          { id: 'a2', name: 'agent 2', status: 'idle', kind: 'claude' },
        ],
        sims: [{ id: 'sim-1', udid: 'U1', name: 'iPhone 17' }],
        groups: split ? [{ id: 'g1', tree: { type: 'split', dir: 'row', ratio: 0.66, a: leaf('a1'), b: leaf('sim-1') } }] : [],
      },
    ],
    selectedWorkspaceId: 'w1',
  });
  async function start(o: { split?: boolean; devices?: unknown[]; over?: Record<string, unknown> } = {}) {
    const h = setup(withSim(o.split), { listSimulators: vi.fn(async () => listed(...(o.devices ?? [device()]))), ...o.over });
    const f = TestBed.createComponent(AppComponent);
    f.detectChanges();
    await settle(f);
    await settle(f);
    const el = f.nativeElement as HTMLElement;
    const tab = () => el.querySelector<HTMLElement>('[data-tab="sim-1"]');
    return { h, f, el, tab };
  }
  const press = (init: KeyboardEventInit) => document.body.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init }));

  it('a_click_shows_its_pane_and_a_state_fetch_keeps_it', async () => {
    const { h, f, el, tab } = await start();
    h.api.setFocusedAgent.mockClear();
    tab()!.click();
    await settle(f);
    expect(tab()!.classList).toContain('selected');
    expect(el.querySelector('hmx-sim-pane')).toBeTruthy();
    expect(el.querySelector('hmx-agent-cell')).toBeNull();
    expect(h.api.setFocusedAgent).toHaveBeenLastCalledWith(null);
    h['wsChanged']({});
    await settle(f);
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('sim-1');
    f.destroy();
  });

  it('beside_an_agent_both_cells_show_and_focus_moves_between_them', async () => {
    const { h, f, el } = await start({ split: true });
    expect(el.querySelectorAll('hmx-group-view [data-cell]').length).toBe(2);
    h.api.setFocusedAgent.mockClear();
    el.querySelector('hmx-sim-pane')!.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('sim-1');
    expect(h.api.setFocusedAgent).toHaveBeenLastCalledWith(null);
    expect(el.querySelectorAll('hmx-group-view [data-cell]').length).toBe(2);
    f.destroy();
  });

  describe('one an agent opens', () => {
    const acp = { acpState: async () => ({ type: 'ready' }), acpBlocks: async () => ({ blocks: [], next: 0 }), acpResume: async () => false, onAcpBlocks: async () => () => {}, onAcpState: async () => () => {}, onAcpCommands: async () => () => {}, acpCommands: async () => [], onAcpConfig: async () => () => {}, onAcpConfigError: async () => () => {}, acpConfig: async () => [], onAcpQueue: async () => () => {}, onAcpNotice: async () => () => {}, acpQueue: async () => [] };
    const chats = (split: boolean): StateDto => {
      const s = withSim(split);
      const w = s.workspaces[0];
      return { ...s, workspaces: [{ ...w, sims: split ? w.sims : [], agents: w.agents.map((a) => ({ ...a, kind: 'acp' as const })) }] };
    };
    /** `id`'s chat, before a1 opens a simulator; `opens` lets the news in. */
    async function chatting(id: string) {
      let state = chats(false);
      const r = await start({ over: { ...acp, getState: async () => state } });
      document.body.appendChild(r.el);
      r.f.componentInstance.pickAgent(id);
      await settle(r.f);
      const opens = async () => {
        state = chats(true);
        r.h['wsChanged']({});
        for (let i = 0; i < 3; i++) await settle(r.f);
        expect(r.tab()).toBeTruthy();
      };
      const box = () => boxField(r.el.querySelector<HTMLElement>('hmx-chat-pane')!);
      return { ...r, opens, box };
    }

    it('does_not_take_the_selection_or_the_keyboard_from_another_tab', async () => {
      const { f, el, opens, box } = await chatting('a2');
      const typing = box().el;
      typing.focus();
      await opens();
      expect(f.componentInstance.selectedId()).toBe('a2');
      expect(document.activeElement).toBe(typing);
      expect(el.querySelector('hmx-group-view')).toBeNull();
      f.destroy();
    });

    it('beside_the_tab_in_view_leaves_what_is_being_typed_there', async () => {
      const { f, el, opens, box } = await chatting('a1');
      box().el.focus();
      box().type('and then');
      await opens();
      expect(f.componentInstance.selectedId()).toBe('a1');
      expect(el.querySelector('hmx-group-view hmx-sim-pane')).toBeTruthy();
      expect(box().value).toBe('and then');
      expect(document.activeElement).toBe(box().el);
      f.destroy();
    });

    it('leaves_the_keyboard_on_a_dialogs_button', async () => {
      const { f, el, opens } = await chatting('a1');
      const dialog = el.appendChild(document.createElement('div'));
      dialog.setAttribute('aria-modal', 'true');
      const cancel = dialog.appendChild(document.createElement('button'));
      cancel.focus();
      await opens();
      expect(document.activeElement).toBe(cancel);
      f.destroy();
    });

    it('another_tab_picked_from_a_field_still_gets_the_keyboard', async () => {
      const { f, el, box } = await chatting('a1');
      const field = el.appendChild(document.createElement('textarea'));
      field.focus();
      f.componentInstance.pickAgent('a2');
      await settle(f);
      await settle(f);
      expect(document.activeElement).toBe(box().el);
      f.destroy();
    });

    it('leaves_the_keyboard_in_the_command_palette', async () => {
      const { f, opens } = await chatting('a1');
      press({ code: 'KeyK', key: 'k', metaKey: true });
      await settle(f);
      const field = document.querySelector<HTMLInputElement>('hmx-command-palette input')!;
      field.focus();
      await opens();
      expect(document.activeElement).toBe(field);
      f.destroy();
    });
  });

  it('command_w_closes_the_tab_and_leaves_the_device_running', async () => {
    const { h, f, tab } = await start({ split: true });
    f.componentInstance.pickAgent('sim-1');
    await settle(f);
    press({ code: 'KeyW', key: 'w', metaKey: true });
    await settle(f);
    expect(h.api.closeSimulator).toHaveBeenCalledWith('sim-1');
    expect(h.api.shutdownSimulator).not.toHaveBeenCalled();
    expect(h.api.removeAgent).not.toHaveBeenCalled();
    expect(tab()).toBeNull();
    // Its neighbour in the split takes over.
    expect(f.componentInstance.selectedId()).toBe('a1');
    f.destroy();
  });

  it('a_tab_that_could_not_be_closed_comes_back', async () => {
    const { f, tab } = await start({ over: { closeSimulator: vi.fn(async () => Promise.reject(new Error('disk full'))) } });
    tab()!.querySelector<HTMLElement>('.close')!.click();
    await settle(f);
    await settle(f);
    expect(tab()).toBeTruthy();
    expect(f.componentInstance.error()).toContain('disk full');
    f.destroy();
  });

  it('without_simulators_the_tab_is_hidden_and_its_split_is_kept', async () => {
    const { h, f, el, tab } = await start({ split: true });
    f.componentInstance.pickAgent('sim-1');
    await settle(f);
    h['sims']({ available: false, reason: 'Xcode is not installed', devices: [] });
    await settle(f);
    await settle(f);
    expect(tab()).toBeNull();
    expect(f.componentInstance.selectedId()).toBe('a1');
    expect(el.querySelector('hmx-group-view')).toBeNull();
    expect(el.querySelectorAll('hmx-agent-cell').length).toBe(1);
    expect(h.api.setGroups).not.toHaveBeenCalled();
    h['sims'](listed(device()));
    await settle(f);
    expect(tab()).toBeTruthy();
    expect(el.querySelector('hmx-group-view')).toBeTruthy();
    f.destroy();
  });

  it('the_setting_hides_it_too', async () => {
    const { h, f, tab } = await start();
    h['settings']({ ...DEFAULT_SETTINGS, showSimulators: false });
    await settle(f);
    expect(tab()).toBeNull();
    f.destroy();
  });

  it('off_says_so_and_an_ipad_has_a_tablet', async () => {
    const { h, f, tab } = await start({ devices: [device({ state: 'off', tablet: true })] });
    expect(tab()!.classList).toContain('off');
    expect(tab()!.textContent).toContain('off');
    expect(tab()!.querySelector('hmx-sim-icon')!.getAttribute('data-kind')).toBe('tablet');
    h['sims'](listed(device()));
    await settle(f);
    expect(tab()!.classList).not.toContain('off');
    expect(tab()!.textContent).not.toContain('off');
    expect(tab()!.querySelector('hmx-sim-icon')!.getAttribute('data-kind')).toBe('phone');
    f.destroy();
  });

  it('its_menu_closes_the_tab_or_shuts_the_device_down', async () => {
    const { h, f, tab } = await start();
    tab()!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    await settle(f);
    expect(menu.showSim.mock.calls[0][0]).toBe(true);
    expect(menu.show).not.toHaveBeenCalled();
    menu.pickSim!('shutdown');
    await settle(f);
    expect(h.api.shutdownSimulator).toHaveBeenCalledWith('U1');
    expect(tab()).toBeTruthy();
    menu.pickSim!('close');
    await settle(f);
    expect(h.api.closeSimulator).toHaveBeenCalledWith('sim-1');
    f.destroy();
  });

  it('an agent using a linked terminal marks its tab, open and collapsed', async () => {
    localStorage.removeItem('hmux.sideRail');
    const link = { agentId: 'a1', name: 'Fix login', guide: false, opened: false };
    const { h, f, el } = await start();
    h['terms']([{ termId: 'lt', by: 'agent', agentId: 'a1', name: 'Fix login', secret: false }]);
    const store = TestBed.inject(WorkspaceStore);
    store.workspaces.update((l) => l.map((w, i) => (i ? w : { ...w, agents: [...w.agents, { id: 'lt', name: 'Sporerack', status: 'idle', kind: 'shell', link }] })));
    await settle(f);
    const tab = () => el.querySelector<HTMLElement>('.tab-btn[data-agent=lt]')!.closest<HTMLElement>('hmx-side-tab')!;
    expect(tab().title).toContain('Fix login is using it');
    f.componentInstance.toggleSideRail();
    await settle(f);
    tab().dispatchEvent(new Event('pointerover', { bubbles: true }));
    f.detectChanges();
    expect(el.querySelector('hmx-rail-label .state')!.textContent).toBe('Fix login is using it');
    localStorage.removeItem('hmux.sideRail');
    f.destroy();
  });

  it('command_n_counts_it_and_the_rail_names_it', async () => {
    localStorage.removeItem('hmux.sideRail');
    const { f, el, tab } = await start({ devices: [device({ state: 'off' })] });
    f.componentInstance.toggleSideRail();
    await settle(f);
    press({ code: 'Digit3', key: '3', metaKey: true });
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('sim-1');
    expect(tab()!.closest('.side-terms')).toBeTruthy();
    tab()!.dispatchEvent(new Event('pointerover', { bubbles: true }));
    f.detectChanges();
    const label = el.querySelector('hmx-rail-label')!.textContent!;
    expect(label).toContain('iPhone 17');
    expect(label).toContain('off');
    expect(label).toContain('⌘3');
    localStorage.removeItem('hmux.sideRail');
    f.destroy();
  });

  it('an agent using a simulator marks its tab', async () => {
    localStorage.removeItem('hmux.sideRail');
    const user = { by: 'agent', agentId: 'a1', name: 'Fix login' };
    const { h, f, el, tab } = await start({ devices: [device({ user })] });
    const mark = () => tab()!.querySelector('.by hmx-claude-mark');
    const marked = async (rail = false) => {
      await settle(f);
      expect(mark()).toBeTruthy();
      // The rail has its own label in place of the system tooltip.
      if (rail) expect(tab()!.getAttribute('title')).toBeNull();
      else expect(tab()!.title).toContain('Fix login is using it');
      expect(tab()!.querySelector('.tab-btn')!.textContent).toContain('Fix login is using it');
    };
    await marked();
    f.componentInstance.toggleSideRail();
    await marked(true);
    tab()!.dispatchEvent(new Event('pointerover', { bubbles: true }));
    f.detectChanges();
    expect(el.querySelector('hmx-rail-label .state')!.textContent).toBe('Fix login is using it');
    h['sims'](listed(device({ user: { ...user, by: 'owner' } })));
    await settle(f);
    expect(mark()).toBeNull();
    expect(tab()!.textContent).not.toContain('is using it');
    expect(el.querySelector('hmx-rail-label')!.textContent).not.toContain('is using it');
    localStorage.removeItem('hmux.sideRail');
    f.destroy();
  });

  const opened = (id: string, udid: string) => {
    const s = withSim();
    s.workspaces[0].sims!.push({ id, udid, name: 'iPhone SE' });
    return s;
  };

  it('opening_one_asks_for_it_beside_the_focused_tab_and_selects_it', async () => {
    let state = withSim();
    const openSimulator = vi.fn(async () => ((state = opened('sim-2', 'U2')), { id: 'sim-2', udid: 'U2', name: 'iPhone SE' }));
    const { f, el } = await start({ over: { openSimulator, getState: async () => state } });
    f.componentInstance.pickAgent('a2');
    f.componentInstance.boardOpen.set(true);
    await settle(f);
    await f.componentInstance.openSimulator('U2');
    await settle(f);
    expect(openSimulator).toHaveBeenCalledWith('w1', { udid: 'U2', besideId: 'a2' });
    expect(f.componentInstance.selectedId()).toBe('sim-2');
    expect(f.componentInstance.boardOpen()).toBe(false);
    // On its own here: the split was full.
    expect(el.querySelector('hmx-group-view')).toBeNull();
    expect(el.querySelector('hmx-sim-pane')).toBeTruthy();
    f.destroy();
  });

  it('opening_one_that_has_a_tab_selects_that', async () => {
    const { f } = await start({ over: { openSimulator: vi.fn(async () => ({ id: 'sim-1', udid: 'U1', name: 'iPhone 17' })) } });
    await f.componentInstance.openSimulator('U1');
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('sim-1');
    f.destroy();
  });

  it('one_that_cannot_open_says_why', async () => {
    const { f } = await start({ over: { openSimulator: vi.fn(async () => Promise.reject('no such simulator')) } });
    await f.componentInstance.openSimulator();
    expect(f.componentInstance.error()).toBe('Could not open simulator: no such simulator');
    expect(f.componentInstance.selectedId()).toBe('a1');
    f.destroy();
  });

  it('one_opened_in_a_workspace_since_left_does_not_pull_you_back', async () => {
    let answer!: (t: unknown) => void;
    const s = withSim();
    s.workspaces.push({ id: 'w2', name: 'Other', path: '/y', agents: [{ id: 'b1', name: 'b', status: 'idle' }], groups: [] });
    const { f } = await start({ over: { getState: async () => s, openSimulator: vi.fn(() => new Promise((r) => (answer = r))) } });
    const asked = f.componentInstance.openSimulator('U1');
    f.componentInstance.pickWorkspace('w2');
    answer({ id: 'sim-1', udid: 'U1', name: 'iPhone 17' });
    await asked;
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('b1');
    f.destroy();
  });

  it('the_plus_menus_and_command_k_offer_it_only_where_there_are_simulators', async () => {
    const openSimulator = vi.fn(async () => ({ id: 'sim-1', udid: 'U1', name: 'iPhone 17' }));
    const { h, f, el } = await start({ over: { openSimulator } });
    const rows = async () => {
      el.querySelector<HTMLElement>('hmx-new-agent-menu button.new')!.click();
      await settle(f);
      return Array.from(el.querySelectorAll<HTMLElement>('hmx-new-agent-menu .row'));
    };
    const inPalette = () => f.componentInstance.paletteItems().some((e) => e.id.startsWith('sim'));
    const last = (await rows()).find((r) => r.textContent!.includes('Simulator'))!;
    expect(inPalette()).toBe(true);
    last.click();
    await settle(f);
    expect(openSimulator).toHaveBeenCalledWith('w1', { udid: undefined, besideId: 'a1' });
    h['sims']({ available: false, reason: 'Xcode is not installed', devices: [] });
    await settle(f);
    expect((await rows()).some((r) => r.textContent!.includes('Simulator'))).toBe(false);
    expect(inPalette()).toBe(false);
    f.destroy();
  });

  it('one_added_or_deleted_elsewhere_is_seen_on_coming_back_in_command_k_and_in_the_picker', async () => {
    const lists = [listed(device())];
    const { f, el, tab } = await start({ over: { listSimulators: vi.fn(async () => lists.at(-1)) } });
    const names = () => TestBed.inject(SimStore).devices().map((d) => d.name);
    lists.push(listed(device(), device({ udid: 'U2', name: 'From Xcode' })));
    window.dispatchEvent(new Event('focus'));
    await settle(f);
    expect(names()).toEqual(['iPhone 17', 'From Xcode']);
    lists.push(listed(device(), device({ udid: 'U3', name: 'From an agent' })));
    f.componentInstance.togglePalette();
    await settle(f);
    expect(f.componentInstance.paletteItems().map((e) => e.id)).toContain('sim:U3');
    f.componentInstance.closePalette();
    tab()!.click();
    await settle(f);
    lists.push(listed(device(), device({ udid: 'U4', name: 'One more' })));
    el.querySelector<HTMLElement>('hmx-sim-picker .dev')!.click();
    await settle(f);
    expect(el.querySelector('hmx-sim-picker .hmx-pop')!.textContent).toContain('One more');
    f.destroy();
  });

  it('simulator_settings_opens_that_section', async () => {
    const { f, el } = await start();
    TestBed.inject(SimStore).settings$.next();
    await settle(f);
    expect(el.querySelector('hmx-settings-panel .nav-item.active')!.textContent!.trim()).toBe('Simulators');
    f.destroy();
  });

  it('dropping_it_on_an_agent_saves_a_split', async () => {
    const { h, f } = await start();
    TestBed.inject(TabDrag).onDrop('sim-1', { kind: 'cell', agentId: 'a1', zone: 'right' });
    await settle(f);
    expect(JSON.stringify(h.api.setGroups.mock.calls[0])).toContain('sim-1');
    f.destroy();
  });

  it('the ⋯ menu lists what a narrow bar with a linked workspace hides', async () => {
    setup(twoAgents);
    const f = TestBed.createComponent(AppComponent);
    f.detectChanges();
    await settle(f);
    const el = f.nativeElement as HTMLElement;
    el.querySelector<HTMLButtonElement>('.more-btn')!.click();
    await settle(f);
    expect(el.querySelector('.tb-files')?.textContent).toContain('Files');
    el.querySelector<HTMLButtonElement>('.tb-files')!.click();
    await settle(f);
    expect(el.querySelector('.files-btn')?.getAttribute('aria-pressed')).toBe('true');
  });

  it('linked workspaces are looked after even with a remote workspace on screen', async () => {
    const h = setup({ workspaces: [{ ...twoAgents.workspaces[0], id: 'far', connectionId: 'r1' }] });
    const f = TestBed.createComponent(AppComponent);
    f.detectChanges();
    await settle(f);
    expect(h.linkStarted).toHaveBeenCalled();
  });
});

describe('AppComponent with a linked workspace', () => {
  const link = { remoteId: 'r1', remoteName: 'devbox', remoteWorkspaceId: 'far', remotePath: '/code/a', autoBringIn: false, pushAfter: false };
  const agent = (id: string, kind = 'claude', status = 'idle') => ({ id, name: id, kind, status });
  const mac = { id: 'w1', name: 'tally', path: '/a', link, groups: [], agents: [agent('m1'), agent('mt', 'shell')] };
  const far = { id: 'far', name: 'tally', path: '/code/a', connectionId: 'r1', groups: [], agents: [agent('d1'), agent('dt', 'shell', 'running')] };
  const linkedState = { workspaces: [mac, far], selectedWorkspaceId: 'w1' } as unknown as StateDto;

  beforeEach(() => ['hmux.linked.offline', 'hmux.overview.folds', 'hmux.sideRail', 'hmux.ticketTabs.w1', 'hmux.ticketTabs.far'].forEach((k) => localStorage.removeItem(k)));

  async function open(state: StateDto = linkedState, up = true, over: Record<string, unknown> = {}) {
    const getState = vi.fn(async () => state);
    const h = setup(state, { getState, ...over });
    h.remotes.remotes.set([{ id: 'r1', name: 'devbox' }]);
    h.remotes.status.set({ r1: { state: up ? 'connected' : 'offline' } });
    const f = TestBed.createComponent(AppComponent);
    f.detectChanges();
    await settle(f);
    return { h, f, el: f.nativeElement as HTMLElement, getState };
  }
  const tabs = (el: HTMLElement) => [...el.querySelectorAll('nav.agent-side hmx-side-tab')].map((t) => t.getAttribute('data-tab'));
  const press = (f: any, key: string) => {
    window.dispatchEvent(new KeyboardEvent('keydown', { key, code: `Digit${key}`, metaKey: true }));
    return settle(f);
  };

  it('lists the pair once, with the remote’s tabs in a section under the Mac’s', async () => {
    const { el, f } = await open();
    expect(el.querySelector('.side-remote .name')?.textContent).toBe('devbox');
    expect(tabs(el)).toEqual(['m1', 'mt', 'd1', 'dt']);
    expect(f.componentInstance.workspaces().length).toBe(2);
    expect((f.componentInstance as any).menuWorkspaces().map((w: any) => [w.id, w.agents.length])).toEqual([['w1', 4]]);
  });

  it('⌘1–9 count the Mac’s tabs first, then the remote’s, and Files and Git go with the tab', async () => {
    const { f, el } = await open();
    await press(f, '3');
    expect(f.componentInstance.selectedId()).toBe('d1');
    expect((f.componentInstance as any).workspace().id).toBe('far');
    // The sidebar stays where it was, and the pane says which machine it is.
    expect(tabs(el)).toEqual(['m1', 'mt', 'd1', 'dt']);
    expect(el.querySelector('.status-line hmx-machine-name')?.textContent?.trim()).toBe('devbox');
    await press(f, '1');
    expect(f.componentInstance.selectedId()).toBe('m1');
    expect(el.querySelector('.status-line hmx-machine-name')?.textContent?.trim()).toBe('');
  });

  it('collapsed, the remote is a tray below the scrolling list, its name beside the icon', async () => {
    localStorage.setItem('hmux.sideRail', '1');
    const { el, f } = await open();
    expect(f.componentInstance.sideRail()).toBe(true);
    const tray = el.querySelector('.side-remote')!;
    expect(tray.closest('.tabs')).toBeNull();
    expect(tray.previousElementSibling!.classList.contains('tabs')).toBe(true);
    expect(tabs(el)).toEqual(['m1', 'mt', 'd1', 'dt']);
    expect(tray.querySelector('hmx-machine-head .name')).toBeNull();
    const head = tray.querySelector('hmx-machine-head .head')!;
    head.dispatchEvent(new Event('pointerenter'));
    await settle(f);
    expect(tray.querySelector('hmx-rail-label')?.textContent).toContain('devbox');
    head.dispatchEvent(new Event('pointerleave'));
    await settle(f);
    expect(tray.querySelector('hmx-rail-label')).toBeNull();
  });

  it('collapsed, a + last in the tray opens a tab on the remote; none while folded or offline', async () => {
    localStorage.setItem('hmux.sideRail', '1');
    const { h, el, f } = await open();
    const newAgent = vi.spyOn(f.componentInstance as any, 'newAgent').mockResolvedValue(undefined);
    const plus = () => el.querySelector('.side-remote > hmx-new-agent-menu');
    expect(el.querySelector('.side-remote')!.lastElementChild).toBe(plus());
    plus()!.querySelector<HTMLButtonElement>('button.new')!.click();
    await settle(f);
    plus()!.querySelector<HTMLElement>('.row')!.click();
    await settle(f);
    expect(newAgent).toHaveBeenCalledWith('acp', 'far');

    const head = el.querySelector<HTMLButtonElement>('.side-remote hmx-machine-head .head')!;
    head.click();
    await settle(f);
    expect(plus()).toBeNull();
    head.click();
    await settle(f);
    expect(plus()).not.toBeNull();
    h.remotes.status.set({ r1: { state: 'reconnecting' } });
    await settle(f);
    expect(plus()).toBeNull();
  });

  it('folds the section, and remembers it', async () => {
    const { el, f } = await open();
    el.querySelector<HTMLButtonElement>('.side-remote hmx-machine-head .head')!.click();
    await settle(f);
    expect(tabs(el)).toEqual(['m1', 'mt']);
    expect(JSON.parse(localStorage.getItem('hmux.overview.folds')!)).toEqual({ far: true });
  });

  it.each([
    ['its agent’s tab', (c: AppComponent) => c.focusAgent('d1')],
    ['its ticket', (c: AppComponent) => c.openTicket('far', 4)],
  ])('opening %s unfolds the remote’s section', async (_, go) => {
    localStorage.setItem('hmux.overview.folds', JSON.stringify({ far: true }));
    localStorage.setItem('hmux.sideRail', '1');
    const { el, f } = await open();
    f.componentInstance.focusAgent('m1');
    await settle(f);
    expect(tabs(el)).toEqual(['m1', 'mt']);
    go(f.componentInstance);
    await settle(f);
    expect(tabs(el)).toContain('d1');
    expect(el.querySelectorAll('.side-remote hmx-side-tab.selected').length).toBe(1);
  });

  it('keeps the remote’s tabs while it is away, and says it can’t be reached', async () => {
    const { h, el, f, getState } = await open();
    await press(f, '3');
    getState.mockResolvedValue({ workspaces: [mac], selectedWorkspaceId: 'w1' } as unknown as StateDto);
    h.remotes.status.set({ r1: { state: 'reconnecting' } });
    h['resync'](undefined);
    await settle(f);
    expect(tabs(el)).toEqual(['m1', 'mt', 'd1', 'dt']);
    expect(el.querySelector('.side-remote')!.classList.contains('off')).toBe(true);
    expect(el.querySelector('.side-remote .count')?.textContent).toBe('offline');
    expect(el.querySelector('.side-remote hmx-new-agent-menu')).toBeNull();
    expect(el.querySelector('main')!.textContent).toContain('Can’t reach devbox. This tab carries on there and comes back when it reconnects.');
    expect(el.querySelector('[data-cell="d1"]')).toBeNull();

    getState.mockResolvedValue(linkedState);
    h.remotes.status.set({ r1: { state: 'connected' } });
    h['resync'](undefined);
    await settle(f);
    expect(el.querySelector('.side-remote')!.classList.contains('off')).toBe(false);
    expect(el.querySelector('[data-cell="d1"]')).not.toBeNull();
  });

  it('after a restart with the remote away, shows it from what was last seen', async () => {
    (await open()).f.destroy();
    TestBed.resetTestingModule();
    const { el } = await open({ workspaces: [mac], selectedWorkspaceId: 'w1' } as unknown as StateDto, false);
    expect(tabs(el)).toEqual(['m1', 'mt', 'd1', 'dt']);
    expect(el.querySelector('.side-remote .count')?.textContent).toBe('offline');
  });

  it('unlinking gives back two workspaces', async () => {
    const { el, f, getState } = await open();
    getState.mockResolvedValue({ workspaces: [{ ...mac, link: undefined }, far], selectedWorkspaceId: 'w1' } as unknown as StateDto);
    await (f.componentInstance as any).refetch();
    await settle(f);
    expect(el.querySelector('.side-remote')).toBeNull();
    expect((f.componentInstance as any).menuWorkspaces().map((w: any) => w.id)).toEqual(['w1', 'far']);
  });

  /** Each machine's board: the Mac has T-4 to do, the remote T-7 and T-8. */
  const boards = () => {
    const t = (id: number, title: string) => ({ id, title, state: 'backlog', position: id, updatedMs: 0, plan: [], planStage: 'talk' });
    return vi.fn(async (ws: string) => ({
      isGit: true, columns: ['Backlog', 'In Progress', 'Review', 'Done'], running: 0, maxConcurrent: 1,
      tickets: ws === 'w1' ? [t(4, 'mine')] : [t(7, 'theirs'), t(8, 'more')],
    }));
  };
  const board = (f: any) => f.debugElement.query((d: any) => d.componentInstance instanceof StubBoard)?.componentInstance as StubBoard | undefined;

  for (const up of [true, false]) {
    it(`⌘B on a remote tab opens the pair’s one board, ${up ? 'connected' : 'away'}`, async () => {
      const { f } = await open({ ...linkedState, selectedWorkspaceId: 'far' }, up, { boardState: boards() });
      const app = f.componentInstance as any;
      app.toggleBoard();
      await settle(f);
      expect(board(f)!.workspaceId()).toBe('w1');
    });
  }

  it('a remote card opens its ticket in the remote workspace, named while the Mac’s board is loaded', async () => {
    const { f, el } = await open(linkedState, true, { boardState: boards() });
    const app = f.componentInstance as any;
    app.toggleBoard();
    await settle(f);
    board(f)!.openTicketTab.emit({ workspaceId: 'far', id: 7 });
    await settle(f);
    expect(app.workspace().id).toBe('far');
    expect(app.ticketTabOpen()).toBe(7);
    await app.boardSvc.open('w1');
    await settle(f);
    expect(app.ticketTabName(7, 'far')).toBe('T-7 theirs');
    expect(el.querySelector('[data-ticket="7"]')?.textContent).toContain('theirs');
  });

  it('the board icon counts both machines’ tickets', async () => {
    const { f } = await open(linkedState, true, { boardState: boards() });
    expect((f.componentInstance as any).boardCount()).toBe(3);
  });

  it('an unlinked remote workspace opens its own board', async () => {
    const alone = { workspaces: [{ ...mac, link: undefined }, far], selectedWorkspaceId: 'far' } as unknown as StateDto;
    const { f } = await open(alone, true, { boardState: boards() });
    (f.componentInstance as any).toggleBoard();
    await settle(f);
    expect(board(f)!.workspaceId()).toBe('far');
  });

  it('a ticket moved to the other machine opens there, its old tab closed', async () => {
    const { f, el } = await open(linkedState, true, { boardState: boards() });
    const app = f.componentInstance as any;
    app.openTicket('w1', 4);
    await settle(f);
    app.ticketEditor.moved.set({ from: { ws: 'w1', id: 4 }, to: { ws: 'far', id: 7 } });
    await settle(f);
    expect([app.workspace().id, app.ticketTabOpen()]).toEqual(['far', 7]);
    expect(app.ticketTabs.tabs('w1')).toEqual([]);
    app.ticketEditor.moved.set({ from: { ws: 'far', id: 7 }, to: { ws: 'w1', id: 0 } });
    await settle(f);
    expect([app.workspace().id, app.ticketTabOpen()]).toEqual(['w1', 0]);
  });

  const ways = [
    ['+', (app: any) => app.newTicket()],
    ['⌘K', (app: any) => app.newTicket({ title: 'x' })],
    ['⌘K with a plan', (app: any) => app.newTicket({ plan: 'x' })],
  ] as const;
  const onRemote = { ...linkedState, workspaces: [{ ...mac, link: { ...link, newOnRemote: true } }, far] };
  for (const [name, make] of ways) {
    for (const [case_, state, up, from, to] of [
      ['by default on this Mac, from the remote’s tab too', linkedState, true, 'far', 'w1'],
      ['on the remote when set so', onRemote, true, 'w1', 'far'],
      ['on this Mac while the remote is away', onRemote, false, 'w1', 'w1'],
    ] as const) {
      it(`a new ticket from ${name} is made ${case_}`, async () => {
        localStorage.clear(); // An earlier case's blank page would come back.
        const ticketCreate = vi.fn(async () => ({ id: 9, updatedMs: 1 }));
        const { f } = await open({ ...state, selectedWorkspaceId: from } as unknown as StateDto, up, { ticketCreate, ticketPlanOpen: vi.fn(async () => 'p1') });
        const app = f.componentInstance as any;
        make(app);
        await settle(f);
        // What counts is the machine: the page is there, and anything saved went there.
        expect([app.workspace().id, app.ticketTabs.tabs(to).length > 0]).toEqual([to, true]);
        expect(ticketCreate.mock.calls.map((c: unknown[]) => c[0])).toEqual(ticketCreate.mock.calls.map(() => to));
        // The planning flow and the page's autosave run on after this: end them
        // here, not in the next test. Leaving the window saves every page at once.
        window.dispatchEvent(new Event('pagehide'));
        for (let i = 0; i < 5; i++) await settle(f);
        f.destroy();
        localStorage.clear();
      });
    }
  }

  it('a twin kept from memory is not asked for anything until it is fetched again', async () => {
    const { h, el, f, getState } = await open();
    await press(f, '3');
    getState.mockResolvedValue({ workspaces: [mac], selectedWorkspaceId: 'w1' } as unknown as StateDto);
    h.remotes.status.set({ r1: { state: 'reconnecting' } });
    h['resync'](undefined);
    await settle(f);
    // Connected, but not listed yet: its pane would be asked of this Mac.
    h.remotes.status.set({ r1: { state: 'connected' } });
    await settle(f);
    expect(el.querySelector('[data-cell="d1"]')).toBeNull();
  });

  it('removing the Mac workspace while the remote is away leaves neither', async () => {
    const { f } = await open(linkedState, false);
    const app = f.componentInstance as any;
    app.dropWorkspace('w1');
    expect(app.workspaces().map((w: any) => w.id)).toEqual([]);
  });

  it('marks tabs across both machines, and closes others on one only', async () => {
    const { f } = await open();
    const app = f.componentInstance as any;
    const click = (id: string) => app.onTabClick(new MouseEvent('click', { metaKey: true }), { id });
    click('d1');
    expect(app.markedIds()).toEqual(['m1', 'd1']);
    expect(app.stripOrder('d1')).toEqual(['d1', 'dt']);
  });

  it('Git and Files from the remote’s board are the Mac’s', async () => {
    const { f } = await open();
    const app = f.componentInstance as any;
    app.switchWorkspace('far');
    app.toggleBoard();
    await settle(f);
    app.openFiles();
    await settle(f);
    expect(app.workspace().id).toBe('w1');
    expect(app.filesOpen()).toBe(true);
  });

  it('signing in from the remote’s tab uses the linked Mac workspace, not the first one', async () => {
    const other = { id: 'w0', name: 'other', path: '/o', groups: [], agents: [] };
    const { f } = await open({ workspaces: [other, mac, far], selectedWorkspaceId: 'w1' } as unknown as StateDto);
    await press(f, '3');
    expect((f.componentInstance as any).toLocalWorkspace().id).toBe('w1');
  });

  it('See changes from the remote’s tab opens the Mac’s Git view once its repo is read', async () => {
    const { f } = await open();
    const app = f.componentInstance as any;
    await press(f, '3');
    app.gitRepo.set(true);
    app.openHomeGit();
    expect([app.workspace().id, app.gitOpen()]).toEqual(['w1', false]);
    app.onRepo(true);
    expect(app.gitOpen()).toBe(true);
  });

  it('the Git pane opens and closes beside the remote’s board without leaving it, showing the Mac’s', async () => {
    const { f } = await open();
    const app = f.componentInstance as any;
    app.switchWorkspace('far');
    app.toggleBoard();
    await settle(f);
    app.gitRepo.set(true);
    for (const shown of [!app.gitPaneShown(), app.gitPaneShown()]) {
      app.toggleGitPane();
      expect([app.gitPaneShown(), app.workspace().id, app.boardOpen(), app.paneWs().id]).toEqual([shown, 'far', true, 'w1']);
    }
    localStorage.removeItem('hmux.gitPane');
  });

  it('removing the Mac workspace while the remote is away selects one that remains', async () => {
    const other = { id: 'w0', name: 'other', path: '/o', groups: [], agents: [agent('o1')] };
    const { f } = await open({ workspaces: [other, mac, far], selectedWorkspaceId: 'w1' } as unknown as StateDto, false);
    const app = f.componentInstance as any;
    app.dropWorkspace('w1');
    expect([app.workspaces().map((w: any) => w.id), app.workspace().id, app.selectedId()]).toEqual([['w0'], 'w0', 'o1']);
  });

  it('removing the Mac workspace while the offline remote’s tab is on screen selects one that remains', async () => {
    const other = { id: 'w0', name: 'other', path: '/o', groups: [], agents: [agent('o1')] };
    const { f } = await open({ workspaces: [other, mac, far], selectedWorkspaceId: 'far' } as unknown as StateDto, false);
    const app = f.componentInstance as any;
    app.selectedId.set('d1');
    expect([app.workspace().id, app.selectedId()]).toEqual(['far', 'd1']);
    app.dropWorkspace('w1');
    expect([app.workspaces().map((w: any) => w.id), app.workspace().id, app.selectedId()]).toEqual([['w0'], 'w0', 'o1']);
  });

  it('removing the Mac workspace leaves the remote’s tab on screen while the remote is up', async () => {
    const { f } = await open();
    const app = f.componentInstance as any;
    await press(f, '3');
    app.dropWorkspace('w1');
    expect([app.workspace().id, app.selectedId()]).toEqual(['far', 'd1']);
  });
});
