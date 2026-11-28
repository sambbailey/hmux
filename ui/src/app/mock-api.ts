/*
 * Dev-only stand-in for AgmenApi so the UI can run in a plain browser with
 * canned data (`ng serve`, then open `/?mock=1`). Selected by api.provider.ts;
 * never active inside Tauri.
 */
import type {
  AgentDto,
  AgentIdEvent,
  AgentStatusEvent,
  AgentUpdatedEvent,
  AgmenApi,
  StateDto,
  WorkspaceDto,
} from './api.service';
import type { AgentMenuAction, AgentMenuService } from './agent-menu.service';

type Unlisten = () => void;
type Api = Pick<AgmenApi, keyof AgmenApi>;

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

/** A Claude Code-like session, one entry per line. */
export function mockTranscript(agent: AgentDto, cwd: string): string[] {
  const out = [
    ...box(
      [
        `${CLAUDE}✻${R} Welcome to ${BOLD}Claude Code${R}!`,
        '',
        `  ${GREY}/help for help, /status for your current setup${R}`,
        '',
        `  ${GREY}cwd: ${cwd}${R}`,
      ],
      58,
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
    `       ${GREY}41${R}  ${DEL}-   return this.http.get(pageUrl(cursor));                 ${R}`,
    `       ${GREY}41${R}  ${ADD}+   return retry(() => this.http.get(pageUrl(cursor)), {   ${R}`,
    `       ${GREY}42${R}  ${ADD}+     attempts: 3,                                          ${R}`,
    `       ${GREY}43${R}  ${ADD}+     backoffMs: (n) => 250 * 2 ** n,                       ${R}`,
    `       ${GREY}44${R}  ${ADD}+   });                                                     ${R}`,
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
        72,
        BLUE,
      ),
    );
  } else {
    out.push(...box([`${GREY}>${R} `], 96));
    out.push(
      `  ${GREY}? for shortcuts${R}${' '.repeat(52)}${GREY}${DIM}◯${R}${GREY} Opus · 38% context left${R}`,
    );
  }
  if (agent.status === 'stopped') out.push('', `${RED}[process exited]${R}`);
  return out;
}

function initialState(): StateDto {
  return {
    workspaces: [
      {
        id: 'w1',
        name: 'Remux',
        path: '~/Development/remux',
        agents: [
          { id: 'a1', name: 'sync-retry', status: 'running' },
          { id: 'a2', name: 'release notes', status: 'needs_you' },
          { id: 'a3', name: 'flaky e2e', status: 'done' },
          { id: 'a4', name: 'agent 4', status: 'idle' },
          { id: 'a5', name: 'db migration', status: 'stopped' },
        ],
      },
    ],
  };
}

/** Status sequence the first agent loops through, one step per tick. */
const CYCLE = ['running', 'needs_you', 'running', 'done', 'idle'];
const TICK_MS = 4000;
const LINE_MS = 35;

export class MockAgmenApi implements Api {
  private state = initialState();
  private listeners = new Map<string, Set<(e: unknown) => void>>();
  private streams = new Map<string, ReturnType<typeof setTimeout>[]>();
  private ticker?: ReturnType<typeof setInterval>;
  private step = 0;
  private nextId = 6;

  async appVersion(): Promise<string> {
    return '0.1.0 · mock';
  }
  async getState(): Promise<StateDto> {
    return structuredClone(this.state);
  }
  async createWorkspace(name: string, path: string): Promise<WorkspaceDto> {
    const ws = { id: `w${this.state.workspaces.length + 1}`, name, path, agents: [] };
    this.state.workspaces.push(ws);
    return structuredClone(ws);
  }
  async createAgent(workspaceId: string, name?: string): Promise<AgentDto> {
    const n = this.nextId++;
    const agent = { id: `a${n}`, name: name ?? `agent ${n}`, status: 'idle' };
    this.state.workspaces.find((w) => w.id === workspaceId)?.agents.push(agent);
    return { ...agent };
  }
  async attachPane(
    agentId: string,
    _cols: number,
    _rows: number,
    onData: (bytes: Uint8Array) => void,
  ): Promise<void> {
    this.clearStream(agentId);
    const ws = this.state.workspaces.find((w) => w.agents.some((a) => a.id === agentId));
    const agent = ws?.agents.find((a) => a.id === agentId);
    if (!ws || !agent) throw new Error(`no such agent: ${agentId}`);
    const enc = new TextEncoder();
    const lines = mockTranscript(agent, ws.path);
    const timers = lines.map((line, i) =>
      setTimeout(() => onData(enc.encode(line + (i < lines.length - 1 ? '\r\n' : ''))), i * LINE_MS),
    );
    this.streams.set(agentId, timers);
  }
  async writePane(): Promise<void> {}
  async resizePane(): Promise<void> {}
  async detachPane(agentId: string): Promise<void> {
    this.clearStream(agentId);
  }
  async setFocusedAgent(): Promise<void> {}
  async stopAgent(agentId: string): Promise<void> {
    this.setStatus(agentId, 'stopped');
  }
  async removeAgent(agentId: string): Promise<void> {
    this.state.workspaces.forEach((w) => (w.agents = w.agents.filter((a) => a.id !== agentId)));
  }
  async renameAgent(agentId: string, name: string): Promise<AgentDto> {
    const a = this.agent(agentId);
    if (!a) throw new Error(`no such agent: ${agentId}`);
    a.name = name.trim();
    return { ...a };
  }
  async restartAgent(agentId: string): Promise<void> {
    this.setStatus(agentId, 'idle');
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
  onFocusAgent(cb: (e: AgentIdEvent) => void): Promise<Unlisten> {
    return this.on('focus-agent', cb);
  }
  onPaneExited(cb: (e: AgentIdEvent) => void): Promise<Unlisten> {
    return this.on('pane-exited', cb);
  }

  private agent(id: string): AgentDto | undefined {
    return this.state.workspaces.flatMap((w) => w.agents).find((a) => a.id === id);
  }
  private setStatus(agentId: string, status: string): void {
    const a = this.agent(agentId);
    if (a) a.status = status;
    this.emit('agent-status', { agentId, status });
  }
  private startTicker(): void {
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
  async show(_agent: AgentDto, _onAction: (a: AgentMenuAction) => void): Promise<void> {}
  async confirmRemove(agent: AgentDto): Promise<boolean> {
    return window.confirm(`Remove ${agent.name}?`);
  }
}
