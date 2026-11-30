/*
 * Dev-only stand-in for HmuxApi so the UI can run in a plain browser with
 * canned data (`ng serve`, then open `/?mock=1`). Selected by api.provider.ts;
 * never active inside Tauri.
 */
import type {
  AgentDto,
  AgentIdEvent,
  AgentKind,
  AgentModelEvent,
  TeammatesEvent,
  SubagentsEvent,
  TranscriptChunk,
  AgentStatusEvent,
  AgentUpdatedEvent,
  HmuxApi,
  HooksStatus,
  AppFlavor,
  SettingsDto,
  StateDto,
  UsageDto,
  UsageStatusDto,
  WorkspaceDto,
  WorkspaceIdEvent,
} from './api.service';
import type { AgentMenuAction, AgentMenuService } from './agent-menu.service';
import { removeMessage, type WorkspaceMenuHandlers, type WorkspaceMenuService } from './workspace-menu.service';
import { DEFAULT_SETTINGS, validateSettings } from './settings';
import { DEFAULT_MODEL, modelByValue, type ModelChoice } from './model';

type Unlisten = () => void;
type Api = Pick<HmuxApi, keyof HmuxApi>;

const ESC = '\x1b[';
const rgb = (r: number, g: number, b: number) => `${ESC}38;2;${r};${g};${b}m`;
const bg = (r: number, g: number, b: number) => `${ESC}48;2;${r};${g};${b}m`;
const R = `${ESC}0m`;
const DIM = `${ESC}2m`;
const BOLD = `${ESC}1m`;
const CLAUDE = rgb(215, 119, 87);
const GREY = rgb(136, 136, 136);
const GREEN = rgb(78, 186, 101);
const RED = rgb(255, 107, 128);
const BLUE = rgb(87, 105, 247);
const ADD = bg(34, 92, 43);
const DEL = bg(122, 41, 54);

function box(lines: string[], width: number, colour = GREY): string[] {
  const visible = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, '').length;
  const pad = (s: string) => s + ' '.repeat(Math.max(0, width - 4 - visible(s)));
  return [
    `${colour}╭${'─'.repeat(width - 2)}╮${R}`,
    ...lines.map((l) => `${colour}│${R} ${pad(l)} ${colour}│${R}`),
    `${colour}╰${'─'.repeat(width - 2)}╯${R}`,
  ];
}

function diff(lines: [string, '+' | '-', string][]): string[] {
  const w = Math.max(...lines.map(([, , t]) => t.length)) + 2;
  return lines.map(
    ([n, sign, t]) =>
      `       ${GREY}${n}${R}  ${sign === '+' ? ADD : DEL}${sign}${t.padEnd(w)}${R}`,
  );
}

/** A Claude Code-like session, one entry per line. */
export function mockTranscript(agent: AgentDto, cwd: string, cols = 100): string[] {
  const fit = (w: number) => Math.max(24, Math.min(w, cols - 1));
  const out = [
    ...box(
      [
        `${CLAUDE}✻${R} Welcome to ${BOLD}Claude Code${R}!`,
        '',
        `  ${GREY}/help for help, /status for your current setup${R}`,
        '',
        `  ${GREY}cwd: ${cwd}${R}`,
      ],
      fit(58),
      CLAUDE,
    ),
    '',
    `${GREY}>${R} Add retry with backoff to the sync client and cover it with tests`,
    '',
    `${R}⏺ I'll start by reading the sync client to see how requests are made.`,
    '',
    `${GREEN}⏺${R} ${BOLD}Read${R}(src/sync/client.ts)`,
    `  ${GREY}⎿  Read ${BOLD}84${R}${GREY} lines${R}`,
    '',
    `${GREEN}⏺${R} ${BOLD}Update${R}(src/sync/client.ts)`,
    `  ${GREY}⎿  Updated ${R}${BOLD}src/sync/client.ts${R}${GREY} with ${BOLD}4${R}${GREY} additions and ${BOLD}1${R}${GREY} removal${R}`,
    `       ${GREY}40${R}    async fetchPage(cursor: string) {`,
    ...diff([
      ['41', '-', '    return this.http.get(pageUrl(cursor));'],
      ['41', '+', '    return retry(() => this.http.get(pageUrl(cursor)), {'],
      ['42', '+', '      attempts: 3,'],
      ['43', '+', '      backoffMs: (n) => 250 * 2 ** n,'],
      ['44', '+', '    });'],
    ]),
    `       ${GREY}45${R}    }`,
    '',
    `${GREEN}⏺${R} ${BOLD}Bash${R}(npm test -- sync)`,
    `  ${GREY}⎿${R}  ${GREEN}✓${R} sync/client.spec.ts ${GREY}(14 tests)${R} ${GREY}212ms${R}`,
    `     ${GREEN}Test Files  1 passed${R} ${GREY}(1)${R}`,
    '',
    `${R}⏺ fetchPage now retries up to 3 times with exponential backoff`,
    `  (250 ms, 500 ms, 1 s). All 14 sync tests pass.`,
    '',
  ];
  if (agent.status === 'needs_you') {
    out.push(
      ...box(
        [
          `${BOLD}Bash command${R}`,
          '',
          `  git push origin feat/sync-retry`,
          '',
          `Do you want to proceed?`,
          `${BLUE}❯ 1. Yes${R}`,
          `  2. Yes, and don't ask again for ${BOLD}git push${R} commands`,
          `  3. No, and tell Claude what to do differently ${GREY}(esc)${R}`,
        ],
        fit(72),
        BLUE,
      ),
    );
  } else {
    const w = fit(96);
    const left = '? for shortcuts';
    const right = '◯ Opus · 38% context left';
    const gap = Math.max(2, w - 4 - left.length - right.length);
    out.push(...box([`${GREY}>${R} `], w));
    out.push(`  ${GREY}${left}${' '.repeat(gap)}${DIM}${right}${R}`);
  }
  if (agent.status === 'stopped') out.push('', `${RED}[process exited]${R}`);
  return out;
}

/** A login zsh in the project folder. */
export function mockShell(cwd: string): string[] {
  const dir = cwd.split('/').pop() ?? cwd;
  const prompt = `${GREEN}you@mac${R} ${BLUE}${dir}${R} %`;
  return [
    `Last login: Sun Nov 29 18:02:11 on ttys004`,
    `${prompt} git status --short`,
    ` M src/sync/client.ts`,
    `?? src/sync/retry.ts`,
    `${prompt} npm run dev`,
    '',
    `  ${GREEN}VITE v7.1.3${R}  ready in ${BOLD}412${R} ms`,
    '',
    `  ${GREEN}➜${R}  ${BOLD}Local${R}:   ${BLUE}http://localhost:5173/${R}`,
    `  ${GREY}➜  Network: use --host to expose${R}`,
  ];
}

/** `?mock=1&scenario=empty` (no agents) or `scenario=new` (no workspace). */
export type MockScenario = 'full' | 'empty' | 'new';

/** Stamp each agent's statusChangedMs a little in the past (a1 at 4:12). */
function stamp(state: StateDto): StateDto {
  const now = Date.now();
  state.workspaces.forEach((w, wi) =>
    w.agents.forEach((a, ai) => {
      a.statusChangedMs = a.id === 'a1' ? now - 252_000 : now - (wi * 7 + ai + 1) * 47_000;
    }),
  );
  return state;
}

/** What the fake statusline reports for `/model <value>` (`default` → Opus 5.5). */
export function mockModelFor(value: string | null | undefined): { model: string; modelId: string } {
  const m = modelByValue(!value || value === DEFAULT_MODEL ? 'claude-opus-5-5' : value) ?? modelByValue('claude-opus-5-5')!;
  return { model: m.label, modelId: m.value };
}
/** How long the fake Claude takes to act on `/model` and report it. */
export const MOCK_MODEL_MS = 900;

function initialState(scenario: MockScenario): StateDto {
  if (scenario === 'new') return { workspaces: [], selectedWorkspaceId: null };
  if (scenario === 'empty') {
    return {
      selectedWorkspaceId: 'w1',
      workspaces: [
        { id: 'w1', name: 'Remux', path: '/Users/you/Development/remux', agents: [], lastAgentId: null },
      ],
    };
  }
  return {
    selectedWorkspaceId: 'w1',
    workspaces: [
      {
        id: 'w1',
        name: 'Remux',
        path: '/Users/you/Development/remux',
        lastAgentId: 'a1',
        agents: [
          { id: 'a1', name: 'sync-retry', status: 'running', ...mockModelFor('claude-opus-5-5') },
          { id: 'a2', name: 'release notes', status: 'needs_you', ...mockModelFor('claude-opus-5-5') },
          { id: 'a3', name: 'flaky e2e', status: 'done', ...mockModelFor('claude-sonnet-5-5') },
          { id: 'a4', name: 'api review', status: 'needs_you', ...mockModelFor('claude-opus-5-5') },
          { id: 'a5', name: 'db migration', status: 'stopped' },
          { id: 'a6', name: 'agent 6', status: 'idle', ...mockModelFor('claude-haiku-4-5') },
          { id: 'a9', name: 'zsh', status: 'idle', kind: 'shell' },
          { id: 'a10', name: 'dev server', status: 'idle', kind: 'shell' },
          // A Terminal where the user ran `claude`: presented as Claude.
          { id: 'a12', name: 'scratch', status: 'running', kind: 'shell', claudeActive: true },
        ],
      },
      {
        id: 'w2',
        name: 'Scran',
        path: '/Users/you/Development/scran',
        lastAgentId: 'a7',
        agents: [
          { id: 'a7', name: 'garden club', status: 'done', ...mockModelFor('claude-sonnet-5-5') },
          { id: 'a11', name: 'pantry import', status: 'needs_you', ...mockModelFor('claude-opus-5-5') },
        ],
      },
      {
        id: 'w3',
        name: 'Census',
        path: '/Users/you/Development/census',
        lastAgentId: 'a8',
        agents: [{ id: 'a8', name: 'sp-api sync', status: 'running', ...mockModelFor('claude-opus-5-5') }],
      },
    ],
  };
}

/** `?usage=` variants for the browser mock. */
export type MockUsage = 'normal' | 'hot' | 'stale' | 'none';

/** Sample plan usage: session resets in 1h 12m, week in 3 days at 09:00. */
export function mockUsage(kind: MockUsage, now = Date.now()): UsageDto | null {
  if (kind === 'none') return null;
  const weekReset = new Date(now);
  weekReset.setDate(weekReset.getDate() + 3);
  weekReset.setHours(9, 0, 0, 0);
  const session = Math.floor((now + 72 * 60_000) / 1000);
  const week = Math.floor(weekReset.getTime() / 1000);
  const [s, w] = kind === 'hot' ? [96, 82] : [26, 71];
  return {
    fiveHour: { pct: s, resetsAt: session },
    sevenDay: { pct: w, resetsAt: week },
    observedMs: kind === 'stale' ? now - 7 * 60 * 60_000 : now - 40_000,
    source: 'claude_code',
  };
}

/** Status sequence the first agent loops through, one step per tick. */
const CYCLE = ['running', 'needs_you', 'running', 'done', 'idle'];
const TICK_MS = 4000;
const LINE_MS = 35;

export class MockHmuxApi implements Api {
  private state: StateDto;
  private listeners = new Map<string, Set<(e: unknown) => void>>();
  private streams = new Map<string, ReturnType<typeof setTimeout>[]>();
  /** Current attach generation per agent (mirrors the backend). */
  private gens = new Map<string, number>();
  private nextGen = 1;
  private ticker?: ReturnType<typeof setInterval>;
  private step = 0;
  private nextId = 12;
  private nextWs = 4;
  private settings: SettingsDto = { ...DEFAULT_SETTINGS };

  /** `still`: no status cycling (stable screenshots). */
  constructor(
    scenario: MockScenario = 'full',
    private readonly still = false,
    private readonly usageKind: MockUsage = 'normal',
  ) {
    this.state = stamp(initialState(scenario));
  }

  async appVersion(): Promise<string> {
    return '0.2.0 · mock';
  }
  async appFlavor(): Promise<AppFlavor> {
    return 'prod';
  }
  async getState(): Promise<StateDto> {
    return structuredClone(this.state);
  }
  /** Like the backend: empty name -> folder base name; a known folder is reused; selects it. */
  async createWorkspace(name: string, path: string): Promise<WorkspaceDto> {
    const clean = path.replace(/\/+$/, '') || '/';
    let ws = this.state.workspaces.find((w) => w.path === clean);
    if (!ws) {
      const base = clean.split('/').filter(Boolean).pop() ?? clean;
      ws = { id: `w${this.nextWs++}`, name: (name.trim() || base).slice(0, 40), path: clean, agents: [], lastAgentId: null };
      this.state.workspaces.push(ws);
    }
    this.state.selectedWorkspaceId = ws.id;
    this.emit('workspaces-changed', {});
    return structuredClone(ws);
  }
  async selectWorkspace(workspaceId: string): Promise<void> {
    this.workspace(workspaceId);
    this.state.selectedWorkspaceId = workspaceId;
    this.emit('workspaces-changed', {});
  }
  async renameWorkspace(workspaceId: string, name: string): Promise<WorkspaceDto> {
    const ws = this.workspace(workspaceId);
    const n = name.trim();
    if (n.length < 1 || n.length > 40) throw new Error('name must be 1–40 characters');
    ws.name = n;
    this.emit('workspaces-changed', {});
    return structuredClone(ws);
  }
  async reorderWorkspaces(ids: string[]): Promise<void> {
    const byId = new Map(this.state.workspaces.map((w) => [w.id, w]));
    if (ids.length !== byId.size || !ids.every((id) => byId.has(id))) {
      throw new Error('ids must list every workspace once');
    }
    this.state.workspaces = ids.map((id) => byId.get(id)!);
    this.emit('workspaces-changed', {});
  }
  async removeWorkspace(workspaceId: string): Promise<void> {
    const list = this.state.workspaces;
    const i = list.findIndex((w) => w.id === workspaceId);
    if (i < 0) throw new Error(`unknown workspace ${workspaceId}`);
    const [ws] = list.splice(i, 1);
    if (this.state.selectedWorkspaceId === workspaceId) {
      this.state.selectedWorkspaceId = (list[i] ?? list[i - 1])?.id ?? null;
    }
    for (const a of ws.agents) {
      this.clearStream(a.id);
      this.emit('agent-removed', { agentId: a.id });
    }
    this.emit('workspace-removed', { workspaceId });
    this.emit('workspaces-changed', {});
  }
  async revealWorkspace(): Promise<void> {}
  /** No native picker in the browser: a new folder each time. */
  async pickFolder(): Promise<string | null> {
    return `/Users/you/Development/project-${this.nextWs}`;
  }
  /** Like the backend: a shell is named after itself (zsh). */
  async createAgent(workspaceId: string, name?: string, kind: AgentKind = 'claude'): Promise<AgentDto> {
    const n = this.nextId++;
    const fallback = kind === 'shell' ? 'zsh' : `agent ${n}`;
    const agent: AgentDto = { id: `a${n}`, name: name ?? fallback, status: 'idle', kind, statusChangedMs: Date.now() };
    if (kind === 'claude') Object.assign(agent, mockModelFor(this.settings.defaultModel));
    this.state.workspaces.find((w) => w.id === workspaceId)?.agents.push(agent);
    return { ...agent };
  }
  async attachPane(
    agentId: string,
    cols: number,
    _rows: number,
    onData: (bytes: Uint8Array) => void,
  ): Promise<number> {
    this.clearStream(agentId);
    const ws = this.state.workspaces.find((w) => w.agents.some((a) => a.id === agentId));
    const agent = ws?.agents.find((a) => a.id === agentId);
    if (!ws || !agent) throw new Error(`no such agent: ${agentId}`);
    const enc = new TextEncoder();
    const lines = agent.kind === 'shell' ? mockShell(ws.path) : mockTranscript(agent, ws.path, cols);
    const timers = lines.map((line, i) =>
      setTimeout(
        () => onData(enc.encode(line + (i < lines.length - 1 ? '\r\n' : ''))),
        i * LINE_MS,
      ),
    );
    this.streams.set(agentId, timers);
    const gen = this.nextGen++;
    this.gens.set(agentId, gen);
    return gen;
  }
  /** Input typed since the last Enter, per agent: `/model <value>` + Enter switches its model. */
  private typed = new Map<string, string>();
  async writePane(agentId: string, data: string): Promise<void> {
    const buf = (this.typed.get(agentId) ?? '') + data;
    const enter = buf.search(/[\r\n]/);
    if (enter < 0) {
      this.typed.set(agentId, buf.slice(-200));
      return;
    }
    this.typed.set(agentId, buf.slice(enter + 1));
    const m = /^\/model (\S+)$/.exec(buf.slice(0, enter).trim());
    const a = this.agent(agentId);
    if (!m || !a || !modelByValue(m[1])) return;
    const next = mockModelFor(m[1]);
    setTimeout(() => {
      if (a.model === next.model) return;
      Object.assign(a, next);
      this.emit('agent-model', { agentId, ...next, modelChoice: a.modelChoice ?? null });
    }, MOCK_MODEL_MS);
  }
  async resizePane(): Promise<void> {}
  async detachPane(agentId: string, gen: number): Promise<void> {
    if (this.gens.get(agentId) !== gen) return;
    this.gens.delete(agentId);
    this.clearStream(agentId);
  }
  async setFocusedAgent(agentId: string | null): Promise<void> {
    const ws = this.state.workspaces.find((w) => w.agents.some((a) => a.id === agentId));
    if (ws && agentId) ws.lastAgentId = agentId;
  }
  async stopAgent(agentId: string): Promise<void> {
    this.setStatus(agentId, 'stopped', false);
  }
  async removeAgent(agentId: string): Promise<void> {
    this.state.workspaces.forEach((w) => {
      w.agents = w.agents.filter((a) => a.id !== agentId);
      if (w.lastAgentId === agentId) w.lastAgentId = w.agents[0]?.id ?? null;
    });
  }
  async setModelChoice(agentId: string, choice: string | null): Promise<void> {
    const a = this.agent(agentId);
    if (!a) throw new Error(`no such agent: ${agentId}`);
    a.modelChoice = choice === DEFAULT_MODEL ? null : choice;
    this.emit('agent-model', { agentId, model: a.model ?? null, modelId: a.modelId ?? null, modelChoice: a.modelChoice });
  }
  async renameAgent(agentId: string, name: string): Promise<AgentDto> {
    const a = this.agent(agentId);
    if (!a) throw new Error(`no such agent: ${agentId}`);
    a.name = name.trim();
    return { ...a };
  }
  async focusTeammate(_agentId: string, _paneId: string | null): Promise<void> {}
  async prefillLead(_agentId: string, _text: string): Promise<void> {}
  async subagentTranscript(_a: string, _s: string, _o: number): Promise<TranscriptChunk> {
    return { blocks: [], stats: { first_ts_ms: null, last_ts_ms: null, out_tokens: 0, tool_count: 0 }, offset: 0 };
  }
  onSubagentsChanged(cb: (e: SubagentsEvent) => void): Promise<Unlisten> {
    return this.on('subagents-changed', cb);
  }
  onTeammatesChanged(cb: (e: TeammatesEvent) => void): Promise<Unlisten> {
    return this.on('teammates-changed', cb);
  }
  async restartAgent(agentId: string): Promise<void> {
    this.setStatus(agentId, 'idle', false);
  }
  async getSettings(): Promise<SettingsDto> {
    return { ...this.settings };
  }
  /** Like the backend: rejects with a string, saves, then emits settings-changed. */
  async updateSettings(settings: SettingsDto): Promise<SettingsDto> {
    const err = validateSettings(settings);
    if (err) throw err;
    this.settings = { ...settings };
    this.emit('settings-changed', { ...this.settings });
    return { ...this.settings };
  }
  async getUsage(): Promise<UsageDto | null> {
    return mockUsage(this.usageKind);
  }
  onUsageChanged(cb: (e: UsageDto) => void): Promise<Unlisten> {
    return this.on('usage-changed', cb);
  }
  async refreshUsage(): Promise<void> {}
  async setUsageCardOpen(_open: boolean): Promise<void> {}
  async getUsageStatus(): Promise<UsageStatusDto> {
    return { nextCheckMs: Date.now() + 60_000, backingOff: false };
  }
  onUsageStatus(cb: (e: UsageStatusDto) => void): Promise<Unlisten> {
    return this.on('usage-status', cb);
  }
  async hooksStatus(): Promise<HooksStatus> {
    return { installed: true, settingsPath: '/Users/you/.claude/settings.json' };
  }
  async reinstallHooks(): Promise<HooksStatus> {
    return this.hooksStatus();
  }
  onSettingsChanged(cb: (e: SettingsDto) => void): Promise<Unlisten> {
    return this.on('settings-changed', cb);
  }
  onAgentRemoved(cb: (e: AgentIdEvent) => void): Promise<Unlisten> {
    return this.on('agent-removed', cb);
  }
  onAgentUpdated(cb: (e: AgentUpdatedEvent) => void): Promise<Unlisten> {
    return this.on('agent-updated', cb);
  }
  onAgentStatus(cb: (e: AgentStatusEvent) => void): Promise<Unlisten> {
    this.startTicker();
    return this.on('agent-status', cb);
  }
  onAgentModel(cb: (e: AgentModelEvent) => void): Promise<Unlisten> {
    return this.on('agent-model', cb);
  }
  onFocusAgent(cb: (e: AgentIdEvent) => void): Promise<Unlisten> {
    return this.on('focus-agent', cb);
  }
  onPaneExited(cb: (e: AgentIdEvent) => void): Promise<Unlisten> {
    return this.on('pane-exited', cb);
  }
  onWorkspacesChanged(cb: () => void): Promise<Unlisten> {
    return this.on('workspaces-changed', () => cb());
  }
  onWorkspaceRemoved(cb: (e: WorkspaceIdEvent) => void): Promise<Unlisten> {
    return this.on('workspace-removed', cb);
  }

  private workspace(id: string): WorkspaceDto {
    const ws = this.state.workspaces.find((w) => w.id === id);
    if (!ws) throw new Error(`unknown workspace ${id}`);
    return ws;
  }
  private agent(id: string): AgentDto | undefined {
    return this.state.workspaces.flatMap((w) => w.agents).find((a) => a.id === id);
  }
  private setStatus(agentId: string, status: string, claudeActive?: boolean): void {
    const a = this.agent(agentId);
    if (a && a.status !== status) {
      a.status = status;
      a.statusChangedMs = Date.now();
    }
    if (a && claudeActive !== undefined) a.claudeActive = claudeActive;
    this.emit('agent-status', { agentId, status, claudeActive: a?.claudeActive ?? false });
  }
  private startTicker(): void {
    if (this.still) return;
    this.ticker ??= setInterval(() => {
      this.step = (this.step + 1) % CYCLE.length;
      this.setStatus('a1', CYCLE[this.step]);
    }, TICK_MS);
  }
  private clearStream(agentId: string): void {
    this.streams.get(agentId)?.forEach(clearTimeout);
    this.streams.delete(agentId);
  }
  private emit(event: string, payload: unknown): void {
    this.listeners.get(event)?.forEach((cb) => cb(payload));
  }
  private async on<T>(event: string, cb: (e: T) => void): Promise<Unlisten> {
    const set = this.listeners.get(event) ?? new Set();
    this.listeners.set(event, set);
    const f = cb as (e: unknown) => void;
    set.add(f);
    return () => {
      set.delete(f);
      if (event === 'agent-status' && set.size === 0 && this.ticker) {
        clearInterval(this.ticker);
        this.ticker = undefined;
      }
    };
  }
}

/** Browser stand-in for the native agent menu: no native menu exists there. */
export class MockAgentMenuService implements Pick<AgentMenuService, keyof AgentMenuService> {
  async show(
    _agent: AgentDto,
    _onAction: (a: AgentMenuAction) => void,
    _onModel?: (c: ModelChoice) => void,
  ): Promise<void> {}
  /** No native menu in the browser: + starts a Claude Code agent (⇧⌘T still makes a Terminal). */
  async showNew(onPick: (kind: AgentKind) => void): Promise<void> {
    onPick('claude');
  }
  async confirmRemove(agent: AgentDto): Promise<boolean> {
    return window.confirm(`Remove ${agent.name}?`);
  }
}

/** Browser stand-in for the native tile menu: no native menu exists there. */
export class MockWorkspaceMenuService implements Pick<WorkspaceMenuService, keyof WorkspaceMenuService> {
  async open(_ws: WorkspaceDto, _handlers: WorkspaceMenuHandlers): Promise<void> {}
  async confirmRemove(ws: WorkspaceDto, agents: AgentDto[] = ws.agents): Promise<boolean> {
    return window.confirm(removeMessage(ws, agents));
  }
}
