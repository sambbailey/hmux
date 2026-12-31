export { MOCK_LINK_REMOTE, MOCK_LINK_SCENES } from './link/mock-link';
import { unlinked } from './mentions';
import type { Job } from './mate/job';
import { LOOKS } from './mate/looks';
import { MOCK_LINK, MOCK_LINK_CHANGES, MOCK_LINK_TICKETS, MockLinkScene, mockLinkState } from './link/mock-link';
import type { LinkState } from './link/link.service';
/*
 * Dev-only stand-in for HmuxApi so the UI can run in a plain browser with
 * canned data (`ng serve`, then open `/?mock=1`). Selected by api.provider.ts;
 * never active inside Tauri.
 */
import { applyDrop, removeFromGroups } from './group-layout';
import { baseName } from './at-mention';
import { HARNESSES } from './harness';
import { AGENT_IDS, addedAgents } from './agent-setup.service';
import { NEVER, of } from 'rxjs';
import type { ServerStatus } from './server-state';
import type { StartError } from './transport-server';
import type { Attached, ConnState, PtyHandle, SimHandle, Transport } from './transport';
import type { SimMsg } from './sim/sim-wire';
import { MOCK_SIM_USERS, mockSim, mockTouches } from './sim/mock-sim';
import type { OpenTicket } from './overview/open-tickets.service';
import type { OpenQuestion } from './open-question';
import type { VoiceEvent } from './voice';
import type {
  TermUse,
  MergeViewDto, StopDto,
  AboutYouDto,
  OpenAskDto,
  SavedServer,
  ServerDto,
  ServerInput,
  ServersDto,
  QuestionField,
  AcpBlocksEvent,
  CommandsDto,
  GroupDto,
  BoardChangedEvent,
  BoardConfigChangedEvent,
  RemoteBannerEvent,
  FsListingDto,
  FileEntryDto, FoundFileDto,
  FileTextDto,
  FileWriteDto,
  BoardConfirmDto,
  BoardConfirmsEvent,
  BoardConfigDto,
  BoardDto,
  FileChangeDto, TicketCommitsDto,
  ModelPickDto, PlanStepDto,
  TicketDetailDto,
  TicketDto,
  TicketState,
  AcpBlocksPage,
  AcpCommand,
  AcpCommandsEvent,
  AcpConfigErrorEvent,
  AcpQueued,
  AcpQueueEvent,
  AcpSubagentDto,
  SubagentDto,
  BgOutputDto,
  BgTaskDto,
  TeamTaskDto,
  AcpSubagentsEvent,
  AcpConfigEvent,
  AcpConfigOption,
  AcpStateEvent,
  AuthStatus,
  LoginOutcome,
  AcpTabState,
  ChatBlock,
  AgentDto,
  AgentId,
  AgentSetupDto,
  AgentIdEvent,
  AgentKind,
  NewAgentKind,
  AgentModelEvent,
  TeammatesEvent,
  SubagentsEvent,
  TranscriptChunk,
  ActivityRow,
  AgentStatusEvent,
  Heat,
  HeatDto,
  AgentUpdatedEvent,
  HmuxApi,
  HooksStatus,
  AppFlavor,
  SettingsDto,
  SimChoice,
  SimDeviceDto,
  SimListDto, SimTouchDto,
  SimTab,
  ClaudeModelDto,
  HarnessModelDto,
  LocalModelDto,
  StateDto,
  GitFileDiffDto,
  GitLogDto,
  GitPushResult,
  GitStatusDto,
  GraphCommitDto,
  LastCommitDto,
  UndoDto,
  GraphDto,
  AgentLimitsDto,
  UsageDto,
  UsageHistoryDto,
  UsageWeekDto,
  UpdateDto,
  UsageStatusDto,
  MachineStatsDto,
  WorkspaceDto,
  WorkspaceIdEvent,
  AgentToastEvent,
  OpenTicketEvent,
  QuestionContent,
  BranchDeleteResult,
  MergePreviewDto,
  MergeResultDto,
  StashDto,
  ScheduleDto,
  TriggerDto,
  TriggerInput,
  TriggerLastDto,
  TriggersDto,
  BrowserStateDto,
  ProofCheckDto,
  ProofCriterionDto,
  ProofViewDto,
  FullRunsDto,
} from './api.service';
import type { AgentMenuAction, AgentMenuService } from './agent-menu.service';
import { removeMessage, type WorkspaceMenuHandlers, type WorkspaceMenuService } from './workspace-menu.service';
import { DEFAULT_SETTINGS, validateSettings } from './settings';
import { DEFAULT_MODEL, modelByValue, type ModelChoice } from './model';

/** A sample: the real line is built by the server from its must-ask list. */
const MUST_ASK_NOTE = 'Must-ask questions always come to you.';

type Unlisten = () => void;
type Api = Pick<HmuxApi, keyof HmuxApi>;

const MOCK_AUTH: AuthStatus = { loggedIn: true, email: 'you@example.com', orgName: 'Example Team', plan: 'team' };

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

/** `?mock=1&scenario=empty` (no agents), `new` (no workspace), `limit` (the usage limit is hit), `crowd` (leads with many subagents) `terminals` (agents and terminals mixed) `simulators`, `team` (a lead with four teammates), or `overview` (the scene of its mock), `overview-many` (20 workspaces, 30 agents) `overview-idle`, `linked` (a terminal linked to an agent) and `disk` (the disk is full: the scene of the T-49 mock). */
export type MockScenario = 'full' | 'empty' | 'new' | 'limit' | 'crowd' | 'terminals' | 'simulators' | 'team' | 'overview' | 'overview-many' | 'overview-idle' | 'checks' | 'linked' | 'disk';

/** The `limit` scenario: the Claude tab waits, and the limit lifts in 40 minutes. */
const MOCK_LIMIT_S = Math.floor(Date.now() / 1000) + 2_400;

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

/** What the fake Claude Code's `/model` offers (`claude_models`). */
export const MOCK_CLAUDE_MODELS: ClaudeModelDto[] = [
  { value: 'claude-opus-5-5', name: 'Opus 5.5' },
  { value: 'claude-fable-5-2', name: 'Fable 5.2' },
  { value: 'claude-sonnet-5-5', name: 'Sonnet 5.5' },
  { value: 'claude-haiku-5-5', name: 'Haiku 5.5' },
  { value: 'claude-fable-5-1', name: 'Fable 5.1' },
  { value: 'claude-haiku-4-5', name: 'Haiku 4.5' },
  { value: 'claude-sonnet-5', name: 'Sonnet 5' },
  { value: 'claude-opus-5', name: 'Opus 5' },
  { value: 'claude-fable-5', name: 'Fable 5' },
];

/** What the fake statusline reports for `/model <value>` (`default` → Opus 5.5). */
export function mockModelFor(value: string | null | undefined): { model: string; modelId: string } {
  // Its own list: the picker's is still empty when the demo starts.
  const m = MOCK_CLAUDE_MODELS.find((x) => x.value === value) ?? MOCK_CLAUDE_MODELS[0];
  return { model: m.name, modelId: m.value };
}
/** How long the fake Claude takes to act on `/model` and report it. */
export const MOCK_MODEL_MS = 900;

/** The built-in Home workspace, as the backend reports it. */
const MOCK_HOME = (): WorkspaceDto => ({
  id: 'home',
  name: 'Home',
  path: '/Users/you',
  agents: [],
  lastAgentId: null,
  isHome: true,
  groups: [],
});

/** The scene of docs/design/agent-heat-mock.html, a lead with 25 subagents, and one whose subagents all finished. */
const CROWD: [string, Heat, string][] = [
  ['Read the auth flow', 'active', 'Read session.rs'], ['Reproduce the flake', 'active', 'Bash npm test login'], ['Map token refresh', 'slow', 'Thinking'],
  ['Audit middleware', 'active', 'Grep verify_token'], ['Port session store', 'quiet', 'Bash cargo build'], ['Update login tests', 'active', 'Edit login.spec.ts'],
  ['Check CI history', 'slow', 'Bash gh run list'], ['Trim old helpers', 'active', 'Edit helpers.ts'], ['Write migration', 'active', 'Write 014_tokens.sql'],
  ['Review error copy', 'slow', 'Thinking'], ['Fix logout race', 'active', 'Edit logout.rs'], ['Scan for secrets', 'slow', 'Bash rg'], ['Doc the new flow', 'active', 'Write auth.md'],
];
const MOCK_SILENT_MS: Record<Heat, number> = { active: 2_000, slow: 40_000, quiet: 360_000 };

/** The saved servers of `?mock=1`: one per state. */
function mockServers(): ServersDto {
  const s = (id: string, user: string, host: string, state: ServerDto['state'], more: Partial<ServerDto> = {}): ServerDto => ({ id, name: id, user, host, stayConnected: 'always', state, openTabs: 0, ...more });
  return {
    servers: [
      s('web-1', 'deploy', 'web-1.example.com', { kind: 'connected' }, { folder: '/srv/shop' }),
      s('db-1', 'postgres', 'db-1.example.com', { kind: 'connecting' }),
      s('staging', 'deploy', 'staging.example.com', { kind: 'signIn' }),
      s('old-box', 'root', '192.0.2.14', { kind: 'offline', message: 'ssh: connect to host 192.0.2.14 port 22: Operation timed out' }),
      s('build', 'ci', 'build.example.com', {
        kind: 'hostKeyChanged',
        message: 'WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\nThe fingerprint for the ED25519 key sent by the remote host is\nSHA256:mVtR0c2vXyqk1mZ0exampleexampleexample.\nHost key verification failed.',
      }),
      s('lab', 'sam', 'lab.example.com', { kind: 'idle' }, { stayConnected: 'afterFirstUse' }),
    ],
    available: ['bastion', 'nas'],
  };
}

/** The `terminals` scenario: three agents and five terminals, opened in turns. */
function terminalsState(): StateDto {
  const shell = (id: string, name: string, status: AgentDto['status'] = 'idle'): AgentDto => ({ id, name, status, kind: 'shell' });
  const agents: AgentDto[] = [
    shell('t1', 'dev server'),
    { id: 'c1', name: 'scheduled tickets', status: 'running', statusChangedMs: Date.now() - 252_000 },
    { ...shell('t2', 'cargo test', 'stopped'), runName: 'cargo test', runEnd: { code: 0, tookMs: 42_000 } },
    { ...shell('t6', 'migrate', 'stopped'), runName: 'migrate', runEnd: { code: 1, tookMs: 3_000 } },
    { ...shell('t7', 'api'), runName: 'api' },
    shell('t3', 'zsh'),
    { ...shell('v1', 'web-1'), server: { id: 'web-1' } },
    { ...shell('v2', 'web-1 2', 'stopped'), server: { id: 'web-1', exit: 255 } },
    { ...shell('v3', 'staging'), server: { id: 'staging' } },
    { ...shell('v4', 'old-box', 'stopped'), server: { id: 'old-box', exit: 255 } },
    { ...shell('v5', 'lab', 'stopped'), server: { id: 'lab', exit: 0 } },
    { id: 'c2', name: 'resize history', status: 'needs_you' },
    shell('t4', 'tauri dev'),
    { id: 'c3', name: 'qa notes', status: 'done' },
    shell('t5', 'daemon logs'),
  ];
  return {
    selectedWorkspaceId: 'w1',
    workspaces: [MOCK_HOME(), { id: 'w1', name: 'hmux', path: '/Users/you/Development/hmux', agents, lastAgentId: 'c1', groups: [] }],
  };
}

/** The scene of docs/design/teammate-lead-chat-mock.html. */
function teamState(): StateDto {
  return {
    selectedWorkspaceId: 'w1',
    workspaces: [
      MOCK_HOME(),
      {
        id: 'w1', name: 'hmux', path: '/Users/you/Development/hmux', lastAgentId: 'c1', groups: [],
        agents: [
          { id: 'c1', name: 'Account screens', status: 'needs_you', kind: 'acp' },
          { id: 'c2', name: 'Release notes', status: 'done', kind: 'acp' },
        ],
      },
    ],
  };
}

/** Name, job (none: a plain character), what it was asked and how it stands. */
const MOCK_TEAM: [string, AgentDto['job'], string, 'running' | 'done' | 'needs_you', string?][] = [
  ['ui', 'frontend', 'Build the settings and profile screens.', 'running', 'fox'],
  ['api', 'backend', 'Add the profile endpoints.', 'done', 'unicorn'],
  ['tester', 'tests', 'Cover sign-in and profile editing.', 'needs_you', 'onigiri'],
  ['helper', undefined, 'Keep the changelog up to date.', 'running'],
];

/** The scene of docs/design/simulator-pane-mock.html. */
function simulatorsState(): StateDto {
  const beside = (id: string, a: string, b: string): GroupDto => ({
    id, tree: { type: 'split', dir: 'row', ratio: 0.66, a: { type: 'leaf', agentId: a }, b: { type: 'leaf', agentId: b } },
  });
  return {
    selectedWorkspaceId: 'w1',
    workspaces: [
      MOCK_HOME(),
      {
        id: 'w1', name: 'today-app', path: '/Users/you/Development/today-app', lastAgentId: 'c1',
        agents: [
          { id: 'c1', name: 'Fix login', status: 'running', statusChangedMs: Date.now() - 42_000 },
          { id: 'c2', name: 'Write tests', status: 'idle' },
          { id: 't1', name: 'Terminal', status: 'idle', kind: 'shell' },
        ],
        sims: [
          { id: 'sim-1', udid: 'MOCK-17', name: 'iPhone 17' },
          { id: 'sim-2', udid: 'MOCK-PAD', name: 'iPad Pro' },
          { id: 'sim-3', udid: 'MOCK-SE', name: 'iPhone SE' },
        ],
        groups: [beside('g1', 'c1', 'sim-1'), beside('g2', 't1', 'sim-2')],
      },
    ],
  };
}

const MOCK_SIMS = (): SimDeviceDto[] => {
  const d = (udid: string, name: string, os: string, state: SimDeviceDto['state'], tablet = false): SimDeviceDto => ({ udid, name, os, tablet, state, touch: state === 'on' ? 'works' : null, bootError: null, user: MOCK_SIM_USERS[udid] });
  return [
    d('MOCK-17', 'iPhone 17', 'iOS 26.5', 'on'), d('MOCK-17P', 'iPhone 17 Pro', 'iOS 26.5', 'off'), d('MOCK-SE', 'iPhone SE', 'iOS 26.5', 'off'),
    d('MOCK-PAD', 'iPad Pro', 'iOS 26.5', 'on', true), d('MOCK-16', 'iPhone 16', 'iOS 18.6', 'off'),
  ];
};

const mockParam = (name: string) => new URLSearchParams(window.location.search).get(name);

/** The scene of docs/design/linked-terminal-mock.html; `&as=` says how the terminal stands: `using`, `taken`, `guide` or `secret`. */
const MOCK_LINKED = (as: string | null): StateDto => ({
  selectedWorkspaceId: 'w1',
  workspaces: [
    MOCK_HOME(),
    {
      id: 'w1', name: 'today-app', path: '/Users/you/Development/today-app', lastAgentId: 't1',
      agents: [
        { id: 'c1', name: 'Fix login', status: 'running', kind: 'acp', acpAgent: 'claude', statusChangedMs: Date.now() - 72_000 },
        { id: 'c2', name: 'Remote CPU power usage', status: 'idle', kind: 'acp', acpAgent: 'claude' },
        { id: 't1', name: 'Sporerack', status: 'idle', kind: 'shell', link: { agentId: 'c1', name: 'Fix login', guide: as === 'guide', opened: false } },
        { id: 't2', name: 'zsh', status: 'idle', kind: 'shell' },
      ],
      groups: [],
    },
  ],
});
const MOCK_TERM_USES = (as: string | null): TermUse[] =>
  as === 'using' || as === 'taken' || as === 'secret' ? [{ termId: 't1', by: as === 'taken' ? 'owner' : 'agent', agentId: 'c1', name: 'Fix login', secret: as === 'secret' }] : [];

/** The scene of docs/design/overview-mock.html. */
function overviewState(scenario: MockScenario): StateDto {
  const now = Date.now();
  const at = (id: string, name: string, status: AgentDto['status'], min: number, over: Partial<AgentDto> = {}): AgentDto => ({ id, name, status, kind: 'acp', statusChangedMs: now - min * 60_000, ...over });
  const on = (id: string, ticket: number, title: string, status: AgentDto['status'], min: number) => at(id, `T-${ticket} ${title}`, status, min, { ticketOf: `T-${ticket}` });
  const ws = (id: string, name: string, agents: AgentDto[]): WorkspaceDto => ({ id, name, path: `/Users/you/Development/${name}`, agents, lastAgentId: agents[0]?.id ?? null, groups: [], isRepo: true });
  const workspaces = [
    { ...MOCK_HOME(), agents: [] },
    ws('w1', 'hmux', [
      on('h1', 90, 'Scheduled tickets', 'running', 48), on('h2', 98, 'Keep split sizes after a restart', 'running', 13), on('h3', 96, 'Show the branch in the pane footer', 'running', 2), at('h3r', 'T-96 review', 'running', 2, { reviewOf: 'h3' }),
      on('h4', 93, 'Close finished subagent tabs', 'done', 31), on('h5', 95, 'Terminal keeps its history on resize', 'idle', 21), on('h6', 97, 'Drag files into a chat', 'needs_you', 3), at('h7', 'notes', 'idle', 90), at('h8', 'zsh', 'idle', 200, { kind: 'shell' }),
    ]),
    ws('w2', 'storefront', [at('s1', 'Checkout copy', 'running', 5), at('s2', 'Price import', 'running', 1, { acpAgent: 'codex' }), at('s3', 'Fix login redirect', 'needs_you', 8), at('s4', 'Empty states', 'done', 6)]),
    ws('w3', 'docs-site', [at('d1', 'Search index', 'running', 25, { acpAgent: 'codex' }), at('d2', 'Broken links', 'done', 48, { acpAgent: 'codex' })]),
    ws('w4', 'reports', [at('r1', 'Weekly numbers', 'running', 62, { limitedUntil: Math.floor(now / 1000) + 2_400 })]),
    ws('w5', 'blog', []),
  ];
  const heats: HeatDto[] = [{ agentId: 'd1', sub: null, heat: 'quiet', silentMs: 540_000 }];
  if (scenario === 'overview-idle') for (const w of workspaces) w.agents = w.agents.filter((a) => !a.reviewOf).map((a) => ({ ...a, status: 'idle' }));
  if (scenario === 'overview-many')
    for (let i = 6; i <= 20; i++) workspaces.push(ws(`w${i}`, `project ${i} with a rather long name`, [at(`m${i}`, `A long agent name that has to be cut somewhere, number ${i}`, i % 3 ? 'running' : 'done', i)]));
  return { selectedWorkspaceId: 'w1', heats, workspaces };
}

const PROOF_TITLE = 'Keep Push reachable in a narrow Git view';

/** The two Proof results of docs' approved mock: merged, or sent back with Push cut off. */
function mockProof(sentBack: boolean): ProofViewDto {
  const now = Date.now();
  const criterion = (text: string, saw: string, shots: string[], over: Partial<ProofCriterionDto> = {}): ProofCriterionDto => ({
    text, ownReading: false, result: 'proved', saw, expected: null, script: "expect(await page.getByText('Push').isVisible(), 'Push is in view');",
    keeps: false, shots, output: 'ok  Push is in view', lookedMs: null, ...over,
  });
  const first = sentBack
    ? criterion('Push and Pull stay in view at 700 px', 'it is cut off by the toolbar, 26 px past its right edge.', ['a-1440.png', 'a-1000.png', 'a-700.png'], { result: 'failed', expected: 'Push can be clicked at 700 px.', output: 'FAIL Push is in view' })
    : criterion('Push and Pull stay in view at 700 px', 'Clicked Push at 700 px. The commit reached the test remote, and the count was still 0 after a reload.', ['a-1440.png', 'a-1000.png', 'a-700.png']);
  return {
    proofId: sentBack ? 2 : 1,
    sha: '94b0d74c1f2e8a9b3d5c6e7f8091a2b3c4d5e6f7',
    startedMs: now - 11 * 60_000,
    endedMs: now,
    round: sentBack ? 1 : 0,
    maxRounds: 2,
    outcome: sentBack ? 'failed' : 'partly',
    reason: null,
    criteria: [
      first,
      criterion('A long branch name shortens first', 'A 60-character branch name ends in an ellipsis. No button moved.', ['b-700.png']),
      criterion('Push with nothing to push says so', 'Clicked Push on an even branch. “Nothing to push” showed, and no request was sent.', ['c-1000.png']),
      criterion('Resizing the window feels smooth', 'A judgement. Nothing errored while the window was resized 20 times.', [], { result: 'needs_you', script: null, output: '' }),
    ],
    findings: sentBack ? [{ rule: 'layout', what: 'overflow at 700 px: button “Push”', screen: 'Git view', shot: 'a-700.png', old: false }] : [],
    notes: [],
  };
}

function mockTickets(): OpenTicket[] {
  const now = Date.now();
  const t = (id: number, title: string, min: number, over: Partial<OpenTicket>): OpenTicket => ({
    workspaceId: 'w1', id, label: `T-${id}`, title, kind: 'task', parentId: null, state: 'in_progress', subStatus: null, progress: null, reviewVerdict: null, lastError: null,
    waitsForOwner: false, nothingToDo: false, agentId: null, reviewerId: null, branch: null, baseBranch: 'master', diffStat: null, subtasks: 0, subtasksMerged: 0, sinceMs: now - min * 60_000, activeMs: null, ...over,
  });
  return [
    t(90, 'Scheduled tickets', 48, { kind: 'epic', agentId: 'h1', branch: 'scheduled', subtasks: 5, subtasksMerged: 3 }),
    t(98, 'Keep split sizes after a restart', 13, { agentId: 'h2', branch: 'split-sizes' }),
    t(96, 'Show the branch in the pane footer', 2, { state: 'review', subStatus: 'reviewing', agentId: 'h3', reviewerId: 'h3r', branch: 'pane-branch' }),
    t(95, 'Terminal keeps its history on resize', 21, { state: 'review', reviewVerdict: 'pass', waitsForOwner: true, agentId: 'h5', branch: 'resize-history', diffStat: [7, 214, 38] }),
    t(97, 'Drag files into a chat', 3, { state: 'blocked', agentId: 'h6', branch: 'chat-drop' }),
    t(94, 'Log why the tmux server stopped', 2, { state: 'done', agentId: 'gone', activeMs: 4_320_000 }),
    t(93, 'Close finished subagent tabs', 31, { state: 'done', agentId: 'h4', activeMs: 1_500_000 }),
  ];
}

function overviewQuestions(): OpenQuestion[] {
  const ago = (min: number) => Date.now() - min * 60_000;
  return [
    { key: 'p1', agentId: 's3', askedMs: ago(8), workspaceId: 'w2', workspaceName: 'storefront', from: 'Fix login redirect', kind: 'permission', title: 'npx prisma migrate deploy', options: [{ id: 'y', label: 'Allow', kind: 'allow_once' }, { id: 'a', label: 'Always allow', kind: 'allow_always' }, { id: 'n', label: 'Deny', kind: 'reject_once' }] },
    { key: 't97', agentId: 'h6', askedMs: ago(3), workspaceId: 'w1', workspaceName: 'hmux', from: 'T-97', kind: 'ticket', ticketId: 97, ticketTitle: 'Drag files into a chat', question: 'Copy the file into the worktree, or link to the original?', detail: null, file: null, approval: false, planChange: false },
  ];
}

function crowdState(): StateDto {
  const subs = (n: number, heat: (i: number) => Heat) =>
    Array.from({ length: n }, (_, i): SubagentDto => {
      const quiet = heat(i) === 'quiet';
      return { id: `s${i}`, agentType: 'general-purpose', label: CROWD[i % CROWD.length][0], startedMs: Date.now() - 600_000 + i, running: !quiet, silent: quiet };
    });
  const scene = (i: number) => CROWD[i][1];
  const last = (i: number): Heat => (i === 24 ? 'quiet' : i % 3 ? 'active' : 'slow');
  const over = subs(2, () => 'active').map((s) => ({ ...s, running: false, lastMessage: 'All done' }));
  const heats: HeatDto[] = [
    ...['c1', 'c2', 'c8'].map((agentId): HeatDto => ({ agentId, sub: null, heat: 'active', silentMs: 1_000 })),
    { agentId: 'c3', sub: null, heat: 'slow', silentMs: 40_000 },
    { agentId: 'c4', sub: null, heat: 'quiet', silentMs: 540_000 },
    ...CROWD.map((_, i): HeatDto => ({ agentId: 'c1', sub: `s${i}`, heat: scene(i), silentMs: MOCK_SILENT_MS[scene(i)] })),
    ...Array.from({ length: 25 }, (_, i): HeatDto => ({ agentId: 'c8', sub: `s${i}`, heat: last(i), silentMs: MOCK_SILENT_MS[last(i)] })),
  ];
  const agents: AgentDto[] = [
    { id: 'c1', name: 'Refactor auth flow', status: 'running', subagents: subs(13, scene) },
    { id: 'c2', name: 'Fix login tests', status: 'running' },
    { id: 'c3', name: 'Nightly test run', status: 'running' },
    { id: 'c4', name: 'Migrate settings', status: 'running' },
    { id: 'c5', name: 'Release notes', status: 'needs_you' },
    { id: 'c6', name: 'Theme lint', status: 'done', subagents: over },
    { id: 'c7', name: 'dev server', status: 'idle', kind: 'shell' },
    { id: 'c8', name: 'Rename everything', status: 'running', subagents: subs(25, last) },
  ];
  return { selectedWorkspaceId: 'w1', heats, workspaces: [{ id: 'w1', name: 'hmux', path: '/Users/you/Development/hmux', lastAgentId: 'c1', groups: [], agents }] };
}

/**
 * T-55 waits for its turn while T-54 runs its checks, both agents' turns over; T-56 is at work (docs/design/checks-state-mock.html).
 * T-57 is checked and reviewed at once, T-58 passed its review and is still checked (docs/design/checks-and-review-mock.html).
 */
function checksScene() {
  const now = Date.now();
  return [
    { id: 'k55', ticket: 55, title: 'Say when checks wait', status: 'done', checks: { state: 'waiting' as const, holder: 'T-54', sinceMs: now - 130_000 } },
    { id: 'k54', ticket: 54, title: 'Remote files', status: 'idle', checks: { state: 'running' as const, sinceMs: now - 185_000 } },
    { id: 'k56', ticket: 56, title: 'Schedules', status: 'running', checks: undefined },
    { id: 'k57', ticket: 57, title: 'Both at once', status: 'done', checks: { state: 'running' as const, sinceMs: now - 65_000 }, review: 'checking and reviewing' },
    { id: 'k58', ticket: 58, title: 'Review passed first', status: 'done', checks: { state: 'waiting' as const, holder: 'T-54', sinceMs: now - 400_000 }, review: 'running checks' },
  ];
}

function checksState(): StateDto {
  const agents = checksScene().map(({ id, ticket, title, status, checks }): AgentDto => ({
    id, name: `T-${ticket} ${title}`, status, kind: 'acp', ticketOf: `T-${ticket}`, statusChangedMs: Date.now() - 761_000, ...(checks ? { checks } : {}),
  }));
  return { selectedWorkspaceId: 'w1', workspaces: [MOCK_HOME(), { id: 'w1', name: 'hmux', path: '/Users/you/Development/hmux', agents, lastAgentId: 'k55', groups: [], isRepo: true }] };
}

/** The `disk` scenario's board (the T-49 mock): tickets held and checks waiting for disk space. */
function diskScene(base: Omit<TicketDto, 'id' | 'title' | 'state' | 'position' | 'agentId'>): TicketDto[] {
  const now = Date.now();
  const t = (id: number, title: string, state: TicketDto['state'], position: number, over: Partial<TicketDto> = {}): TicketDto => ({
    ...base, id, title, state, position, agentId: null, ...over,
  });
  return [
    t(43, 'Mentions show inline in the message box', 'backlog', 0, { waitingForDisk: true }),
    t(42, 'Start after takes several tickets', 'backlog', 1, { waitingForDisk: true }),
    t(51, 'Import old settings', 'backlog', 2, { blockedKind: 'start', blockedDetail: 'setup failed: npm ci' }),
    t(44, 'Which design for the waiting line', 'in_progress', 0, { agentId: 'd44', branch: 'hmux/t-44', subStatus: 'waiting for slot' }),
    t(54, 'Setting: chats can message agents', 'in_progress', 1, { agentId: 'd54', branch: 'hmux/t-54' }),
    t(33, 'Flood tests can fail', 'review', 0, { agentId: 'd33', branch: 'hmux/t-33', subStatus: 'merging', checks: { state: 'disk', sinceMs: now - 130_000 } }),
  ];
}

function diskState(): StateDto {
  const agents: AgentDto[] = [
    { id: 'd44', name: 'T-44 Which design for the waiting line', status: 'idle', kind: 'acp', ticketOf: 'T-44' },
    { id: 'd54', name: 'T-54 Setting: chats can message agents', status: 'running', kind: 'acp', ticketOf: 'T-54' },
    { id: 'd33', name: 'T-33 Flood tests can fail', status: 'done', kind: 'acp', ticketOf: 'T-33', checks: { state: 'disk', sinceMs: Date.now() - 130_000 } },
  ];
  return { selectedWorkspaceId: 'w1', unsaved: true, workspaces: [MOCK_HOME(), { id: 'w1', name: 'hmux', path: '/Users/you/Development/hmux', agents, lastAgentId: 'd54', groups: [], isRepo: true }] };
}

function initialState(scenario: MockScenario): StateDto {
  if (scenario === 'disk') return diskState();
  if (scenario === 'checks') return checksState();
  if (scenario === 'linked') return MOCK_LINKED(mockParam('as'));
  if (scenario === 'crowd') return crowdState();
  if (scenario.startsWith('overview')) return overviewState(scenario);
  if (scenario === 'terminals') return terminalsState();
  if (scenario === 'simulators') return simulatorsState();
  if (scenario === 'team') return teamState();
  if (scenario === 'new') return { workspaces: [], selectedWorkspaceId: null };
  if (scenario === 'empty') {
    return {
      selectedWorkspaceId: 'w1',
      workspaces: [
        MOCK_HOME(),
        { id: 'w1', name: 'Remux', path: '/Users/you/Development/remux', agents: [], lastAgentId: null, groups: [] },
      ],
    };
  }
  return {
    selectedWorkspaceId: 'w1',
    workspaces: [
      MOCK_HOME(),
      { groups: [],
        id: 'w1',
        name: 'Remux',
        path: '/Users/you/Development/remux',
        lastAgentId: 'a1',
        agents: [
          { id: 'a1', name: 'sync-retry', status: 'running', contextPct: 26, ...mockModelFor('claude-opus-5-5') },
          { id: 'a2', name: 'release notes', status: 'needs_you', ...mockModelFor('claude-opus-5-5') },
          { id: 'a3', name: 'flaky e2e', status: 'done', ...mockModelFor('claude-sonnet-5-5') },
          { id: 'a4', name: 'api review', status: 'needs_you', ...mockModelFor('claude-opus-5-5') },
          { id: 'a5', name: 'db migration', status: 'stopped' },
          { id: 'a6', name: 'agent 6', status: 'idle', ...mockModelFor('claude-haiku-4-5') },
          { id: 'a9', name: 'zsh', status: 'idle', kind: 'shell' },
          { id: 'a10', name: 'dev server', status: 'idle', kind: 'shell' },
          // A Terminal where the user ran `claude`: presented as Claude.
          { id: 'a12', name: 'scratch', status: 'running', kind: 'shell', claudeActive: true },
          // hmux's own Claude tab (ACP), with a short conversation.
          { id: 'a13', name: 'Claude', status: 'done', kind: 'acp' },
        ],
      },
      { groups: [],
        id: 'w2',
        name: 'Scran',
        path: '/Users/you/Development/scran',
        lastAgentId: 'a7',
        agents: [
          { id: 'a7', name: 'garden club', status: 'done', ...mockModelFor('claude-sonnet-5-5') },
          { id: 'a11', name: 'pantry import', status: 'needs_you', ...mockModelFor('claude-opus-5-5') },
        ],
      },
      { groups: [],
        id: 'w3',
        name: 'Census',
        path: '/Users/you/Development/census',
        lastAgentId: 'a8',
        agents: [{ id: 'a8', name: 'sp-api sync', status: 'running', ...mockModelFor('claude-opus-5-5') }],
      },
    ],
  };
}

/** `?usage=` variants for the browser mock (`fast`: the session runs out early). */
export type MockUsage = 'normal' | 'hot' | 'fast' | 'stale' | 'none';

/** Sample plan usage: session resets in 1h 12m, week in 3 days at 09:00. */
export function mockUsage(kind: MockUsage, now = Date.now()): UsageDto | null {
  if (kind === 'none') return null;
  const weekReset = new Date(now);
  weekReset.setDate(weekReset.getDate() + 3);
  weekReset.setHours(9, 0, 0, 0);
  const session = Math.floor((now + 72 * 60_000) / 1000);
  const week = Math.floor(weekReset.getTime() / 1000);
  const [s, w] = kind === 'hot' ? [96, 82] : kind === 'fast' ? [64, 22] : [26, 71];
  return {
    fiveHour: { pct: s, resetsAt: session },
    sevenDay: { pct: w, resetsAt: week },
    observedMs: kind === 'stale' ? now - 7 * 60 * 60_000 : now - 40_000,
    source: 'claude_code',
  };
}

/** `?usage=hot` also has a busy CPU and little memory left. */
export function mockMachine(kind: MockUsage, agents: { id: string; name: string }[]): MachineStatsDto {
  const GB = 1024 ** 3;
  const low = kind === 'hot';
  const phone = { udid: 'mock-iphone', name: 'iPhone 17 Pro', cpuPct: 21, memBytes: 3.1 * GB };
  const tabs = agents.slice(0, 8).map((a, i) => {
    const sims = low && i === 0 ? [phone] : [];
    const sum = (k: 'cpuPct' | 'memBytes') => sims.reduce((n, d) => n + d[k], 0);
    return { agentId: a.id, name: a.name, cpuPct: 12 / (i + 1) + sum('cpuPct'), memBytes: (1.9 * GB) / (i + 1) + sum('memBytes'), sims };
  });
  const sims = low ? [{ udid: 'mock-ipad', name: 'iPad Air', cpuPct: 14, memBytes: 2.4 * GB }] : [];
  const simRendering = low ? { cpuPct: 6, memBytes: 0.4 * GB } : null;
  const hmux = { cpuPct: 3, memBytes: 0.4 * GB };
  const used = (low ? 29.8 : 22.7) * GB;
  const cpuPct = low ? 98 : 58;
  const named = [hmux, ...tabs, ...sims, ...(simRendering ? [simRendering] : [])];
  return {
    cpuPct, cores: 10, memUsedBytes: used, memTotalBytes: 32 * GB, pressure: low ? 'warn' : 'normal', byCpu: low, tabs, sims, simRendering, hmux,
    other: { cpuPct: named.reduce((n, l) => n - l.cpuPct, cpuPct), memBytes: named.reduce((n, l) => n - l.memBytes, used) },
    top: [{ name: 'Virtual machine', cpuPct: 11, memBytes: 1.1 * GB }, { name: 'Google Chrome', cpuPct: 4, memBytes: 0.9 * GB }, { name: 'usernoted', cpuPct: 2, memBytes: 0.06 * GB }],
  };
}

/** Sample Codex and Grok Build limits: a month, and a week that resets in two days. */
export function mockAgentLimits(kind: MockUsage, now = Date.now()): AgentLimitsDto[] {
  if (kind === 'none') return [];
  const at = (days: number) => Math.floor(now / 1000) + days * 86_400;
  const observedMs = kind === 'stale' ? now - 7 * 60 * 60_000 : now - 40_000;
  return [
    { agent: 'codex', plan: 'Go', windows: [{ minutes: 43_200, pct: 2, resetsAt: at(30) }], observedMs },
    { agent: 'grok', plan: 'Premium', windows: [{ minutes: 10_080, pct: kind === 'hot' ? 93 : 16.8, resetsAt: at(2) }], observedMs },
  ];
}

const DAY = 86_400_000;

/** The next time a schedule is due after `now`, on this machine's clock. */
function mockNextRun(s: ScheduleDto, now: number): number {
  if (s.every === 'hours') return now + s.n * 3_600_000;
  const [h, m] = s.at.split(':').map(Number);
  const d = new Date(now);
  d.setHours(h, m, 0, 0);
  while (d.getTime() <= now || !s.days.includes(d.getDay() || 7)) d.setDate(d.getDate() + 1);
  return d.getTime();
}

function mockSchedules(now: number): TriggerDto[] {
  const today = new Date(now);
  today.setHours(2, 14, 0, 0);
  const make = (id: number, name: string, days: number[], at: string, enabled: boolean, last: TriggerLastDto): TriggerDto => {
    const schedule: ScheduleDto = { every: 'days', days, at };
    return { id, name, schedule, description: '', acceptance: '', enabled, nextRunMs: enabled ? mockNextRun(schedule, now) : null, skippedMs: null, last };
  };
  return [
    make(1, 'Nightly QA', [1, 2, 3, 4, 5, 6, 7], '02:00', true, { ticketId: 94, label: 'T-94', result: 'nothing_to_do', ms: today.getTime(), reason: 'All tests pass' }),
    make(2, 'Update dependencies', [1], '06:00', true, { ticketId: 93, label: 'T-93', result: 'needs_you', ms: now - DAY, reason: 'A major version needs your go-ahead' }),
    make(3, 'Security pass', [7], '03:00', false, { ticketId: 88, label: 'T-88', result: 'merged', ms: now - 7 * DAY, reason: null }),
  ];
}

/** A week's curve ending at `endPct` at `upTo`, plus its local-day burn. */
function mockWeek(start: number, upTo: number, endPct: number, bounds: number[]): UsageWeekDto {
  const end = start + 7 * DAY;
  const points: UsageWeekDto['points'] = [];
  for (let t = start + 3_600_000; t <= upTo; t += 3 * 3_600_000) {
    const x = (t - start) / (upTo - start);
    // Monotonic, with a daily rhythm.
    const f = x + (0.15 * Math.sin(2 * Math.PI * 7 * x)) / (2 * Math.PI * 7);
    points.push({ tMs: t, pct: Math.round(endPct * f * 10) / 10 });
  }
  const edges = [start, ...bounds.filter((b) => b > start && b < end), end];
  const days: UsageWeekDto['days'] = [];
  for (let i = 0; i + 1 < edges.length; i++) {
    const [a, b] = [edges[i], edges[i + 1]];
    if (a >= upTo) {
      days.push({ startMs: a, endMs: b, burn: null });
      continue;
    }
    let burn = 0;
    let prev = 0;
    for (const p of points) {
      if (p.tMs >= a && p.tMs < b) burn += Math.max(0, p.pct - prev);
      prev = p.pct;
    }
    days.push({ startMs: a, endMs: b, burn: Math.round(burn * 10) / 10 });
  }
  return { startMs: start, endMs: end, points, days };
}

function mockSessionVerdict(kind: MockUsage, resetsAtMs: number, now: number): UsageHistoryDto['verdict'] {
  if (kind === 'fast' || kind === 'hot') return { kind: 'hitsLimit', atMs: now + (kind === 'hot' ? 9 : 31) * 60_000, resetsAtMs };
  return { kind: 'usual', projectedPct: 38, resetsAtMs };
}

/** Sample usage history per `?usage=` kind (matches `mockUsage`'s reset time). */
export function mockUsageHistory(kind: MockUsage, bounds: number[], now = Date.now()): UsageHistoryDto {
  const u = mockUsage(kind, now);
  if (!u?.sevenDay?.resetsAt) {
    return { nowMs: now, recording: false, recordingSinceMs: null, thisWeek: null, lastWeek: null, verdict: { kind: 'notEnoughData' }, fiveHourPct: null };
  }
  const resetsAtMs = u.sevenDay.resetsAt * 1000;
  const start = resetsAtMs - 7 * DAY;
  const upTo = u.observedMs;
  const hot = kind === 'hot';
  const endPct = hot ? 82 : kind === 'fast' ? 22 : 48;
  const thisWeek = mockWeek(start, upTo, endPct, bounds);
  const lastWeek = mockWeek(start - 7 * DAY, start - 1, 88, bounds);
  const elapsed = upTo - start;
  const projected = endPct + (endPct / elapsed) * (resetsAtMs - upTo);
  return {
    nowMs: now,
    recording: true,
    recordingSinceMs: start - 7 * DAY + 3_600_000,
    thisWeek,
    lastWeek,
    verdict:
      projected >= 100
        ? { kind: 'hitsLimit', atMs: upTo + ((100 - endPct) / endPct) * elapsed, resetsAtMs }
        : { kind: 'onPace', projectedPct: Math.round(projected * 10) / 10, resetsAtMs },
    sessionVerdict: mockSessionVerdict(kind, u.fiveHour!.resetsAt! * 1000, now),
    fiveHourPct: u.fiveHour?.pct ?? null,
  };
}

/** `?git=` variants for the browser mock. */
export type MockGit = 'clean' | 'dirty-ahead' | 'behind' | 'no-upstream' | 'not-a-repo';
export const MOCK_GIT_KINDS: MockGit[] = ['clean', 'dirty-ahead', 'behind', 'no-upstream', 'not-a-repo'];

function gitFile(path: string, status: GitStatusDto['files'][number]['status'], added: number | null, removed: number | null): GitStatusDto['files'][number] {
  const i = path.lastIndexOf('/');
  return {
    path,
    dir: i < 0 ? '' : path.slice(0, i),
    name: path.slice(i + 1),
    status,
    added,
    removed,
    tracked: status !== 'untracked',
    origPath: null,
  };
}

const MOCK_COMMIT_SUBJECTS = [
  'feat(ui): git pill in the title bar',
  'fix(board): keep the card selected after a merge',
  'docs: usage history spec',
  'refactor(rail): split the agent row',
  'test: cover the palette ordering',
  'chore: bump tauri',
];

/** Mock repo for a `?git=` kind; `null` = not a repo. */
export function mockGitStatus(kind: MockGit): GitStatusDto | null {
  if (kind === 'not-a-repo') return null;
  const base = { branch: 'master', detached: false, upstream: 'origin/master' as string | null, base: 'origin/master' as string | null, ahead: 0, behind: 0, files: [] as GitStatusDto['files'] };
  switch (kind) {
    case 'dirty-ahead':
      return {
        ...base,
        ahead: 18,
        files: [
          gitFile('ui/src/app/app.component.ts', 'modified', 12, 3),
          gitFile('src-tauri/src/lib.rs', 'modified', 2, 0),
          gitFile('docs/old-notes.md', 'deleted', 0, 24),
          gitFile('ui/src/app/git-pill.component.ts', 'untracked', null, null),
          gitFile('scratch.txt', 'untracked', null, null),
        ],
      };
    case 'behind':
      return { ...base, ahead: 2, behind: 4 };
    case 'no-upstream':
      return { ...base, branch: 'feature/git-panel', upstream: null, base: 'master', ahead: 3 };
    default:
      return base;
  }
}

/** Status sequence the first agent loops through, one step per tick. */
const CYCLE = ['running', 'needs_you', 'running', 'done', 'idle'];
const TICK_MS = 4000;
const LINE_MS = 35;

const MOCK_LOCAL_MODELS: LocalModelDto[] = [
  { id: 'gemma4:26b-a4b-it-qat', name: 'gemma4:26b-a4b-it-qat', size: 16_000_000_000, vision: true, thinking: true },
  { id: 'qwen3:14b', name: 'qwen3:14b', size: 10_000_000_000, vision: false, thinking: false },
];

export class MockHmuxApi implements Api {
  /** `?link=…`: the first project is linked to devbox. */
  linkWorkspace(): void {
    const w = this.state.workspaces.find((x) => x.id === 'w1');
    if (w) w.link = { ...MOCK_LINK };
    this.state.workspaces.push({
      id: MOCK_LINK.remoteWorkspaceId,
      name: 'tallycsv',
      path: MOCK_LINK.remotePath,
      connectionId: MOCK_LINK.remoteId,
      isRepo: true,
      agents: [
        { id: 'r1a', name: 'parse speed', status: 'running', contextPct: 41, ...mockModelFor('claude-opus-5-5') },
        { id: 'r1b', name: 'date formats', status: 'needs_you', ...mockModelFor('claude-sonnet-5-5') },
        { id: 'r1c', name: 'bench', status: 'idle', kind: 'shell' },
        { id: 'r1d', name: 'error list', status: 'done', ...mockModelFor('claude-sonnet-5-5') },
        { id: 'r1e', name: 'server', status: 'idle', kind: 'shell' },
      ],
      groups: [{ id: 'r1g', tree: { type: 'split', dir: 'row', ratio: 0.5, a: { type: 'leaf', agentId: 'r1d' }, b: { type: 'leaf', agentId: 'r1e' } } }],
    } as WorkspaceDto);
  }

  private state: StateDto;
  private listeners = new Map<string, Set<(e: unknown) => void>>();
  private streams = new Map<string, ReturnType<typeof setTimeout>[]>();
  /** Current attach generation per agent (mirrors the backend). */
  private gens = new Map<string, number>();
  private nextGen = 1;
  private ticker?: ReturnType<typeof setInterval>;
  private step = 0;
  private nextId = 100; // past every seeded agent id (a1–a13)
  private nextWs = 4;
  private settings: SettingsDto = { ...DEFAULT_SETTINGS };

  private readonly limited: boolean;
  private readonly atChecks: boolean;
  private readonly diskFull: boolean;
  /** `still`: no status cycling (stable screenshots). */
  constructor(
    scenario: MockScenario = 'full',
    private readonly still = false,
    private readonly usageKind: MockUsage = 'normal',
    gitKind: MockGit = 'dirty-ahead',
  ) {
    this.state = stamp(initialState(scenario));
    this.limited = scenario === 'limit';
    this.atChecks = scenario === 'checks';
    this.diskFull = scenario === 'disk';
    this.simsOn = scenario === 'simulators';
    if (this.limited) {
      const a = this.state.workspaces.flatMap((w) => w.agents).find((x) => x.id === 'a13');
      if (a) Object.assign(a, { status: 'running', limitedUntil: MOCK_LIMIT_S });
      this.acp.set('a13', { blocks: MOCK_CHAT, state: { type: 'running' } });
    }
    this.git = mockGitStatus(gitKind);
    if (this.agentsKind) this.settings.agents = this.agentsKind === 'none' ? [] : ['claude'];
    if (scenario === 'team') this.seedTeam('c1');
  }

  private seedTeam(lead: string): void {
    const now = Date.now();
    const blocks: ChatBlock[] = [{ kind: 'prompt', text: 'Build the account screens. Use a team.' }, { kind: 'text', text: 'I will split this into four parts.' }];
    const call = (id: string, name: string, arg: string, text: string) => {
      blocks.push({ kind: 'tool_use', id, name: `mcp__hmux__${name}`, arg, ts_ms: now });
      blocks.push({ kind: 'tool_result', tool_use_id: id, is_error: false, summary: text, text, ts_ms: now });
    };
    const subs = MOCK_TEAM.map(([name, job, prompt, status, look], i): AgentDto => {
      const id = `${lead}-sub${i + 1}`;
      call(`spawn${i + 1}`, 'spawn_agent', `teammate\n${name}\n${job ?? ''}\n${prompt}`, `Started teammate "${name}" (id ${id})`);
      const state: AcpTabState = status === 'needs_you'
        ? { type: 'permission', request_id: 'team-ask', title: 'npm test -- account', options: [{ id: 'allow-once', label: 'Yes', kind: 'allow_once' }, { id: 'reject', label: 'No', kind: 'reject_once' }] }
        : { type: status === 'running' ? 'running' : 'ready' };
      this.acp.set(id, { blocks: [{ kind: 'prompt', text: prompt }], state });
      return { id, name, job, look, teammate: true, status, kind: 'acp', parentId: lead, statusChangedMs: now };
    });
    call('tell1', 'message_agent', 'ui\nThe profile endpoint returns `avatarUrl`, not `avatar`.', 'Sent.');
    blocks.push({ kind: 'note', text: '[Teammate "api" says: The endpoints are in. `GET /profile` and `PATCH /profile` pass their tests.]' });
    blocks.push({ kind: 'text', text: 'The API is done. The screens and tests are still under way.' });
    this.acpSubs.set(lead, subs);
    this.acp.set(lead, { blocks, state: { type: 'ready' } });
  }

  private git: GitStatusDto | null;

  private readonly simsOn: boolean;
  private sims = MOCK_SIMS();
  private simList(): SimListDto {
    return this.simsOn ? { available: true, reason: null, devices: structuredClone(this.sims) } : { available: false, reason: 'Xcode is not installed', devices: [] };
  }
  private setSim(udid: string, patch: Partial<SimDeviceDto>): void {
    this.sims = this.sims.map((d) => (d.udid === udid ? { ...d, ...patch } : d));
    this.emit('simulators-changed', this.simList());
  }
  async listSimulators(): Promise<SimListDto> {
    return this.simList();
  }
  onSimulatorsChanged(cb: (l: SimListDto) => void): Promise<Unlisten> {
    return this.on('simulators-changed', cb);
  }
  async openSimulator(workspaceId: string, o: { udid?: string; besideId?: string } = {}): Promise<SimTab> {
    const ws = this.workspace(workspaceId);
    const c = ws.simChoice;
    const device = this.sims.find((d) => d.udid === (o.udid ?? c?.first ?? c?.lastUsed ?? c?.allowed[0]?.udid ?? this.sims[0].udid));
    if (!device) throw new Error('no such simulator');
    let tab = ws.sims?.find((s) => s.udid === device.udid);
    if (!tab) {
      tab = { id: `sim-${this.nextId++}`, udid: device.udid, name: device.name };
      ws.sims = [...(ws.sims ?? []), tab];
      if (o.besideId) ws.groups = applyDrop(ws.groups, tab.id, { agentId: o.besideId, zone: 'right' }, () => true) ?? ws.groups;
    }
    this.emit('workspaces-changed', {});
    void this.bootSimulator(device.udid);
    return { ...tab };
  }
  async switchSimulator(tabId: string, udid: string): Promise<void> {
    const device = this.sims.find((d) => d.udid === udid);
    const tab = this.state.workspaces.flatMap((w) => w.sims ?? []).find((s) => s.id === tabId);
    if (!device || !tab) throw new Error('no such simulator');
    Object.assign(tab, { udid, name: device.name });
    this.emit('workspaces-changed', {});
    void this.bootSimulator(udid);
  }
  async closeSimulator(tabId: string): Promise<void> {
    for (const w of this.state.workspaces) {
      if (!w.sims?.some((s) => s.id === tabId)) continue;
      w.sims = w.sims.filter((s) => s.id !== tabId);
      w.groups = removeFromGroups(w.groups, tabId);
    }
    this.emit('workspaces-changed', {});
  }
  async bootSimulator(udid: string): Promise<void> {
    if (this.sims.find((d) => d.udid === udid)?.state !== 'off') return;
    this.setSim(udid, { state: 'starting', touch: null });
    setTimeout(() => this.setSim(udid, { state: 'on', touch: 'works' }), 2000);
  }
  async shutdownSimulator(udid: string): Promise<void> {
    this.setSim(udid, { state: 'off', touch: null });
  }
  async repairSimulator(udid: string): Promise<void> {
    this.setSim(udid, { touch: 'works' });
  }
  async takeOverSimulator(udid: string): Promise<void> {
    const user = this.sims.find((d) => d.udid === udid)?.user;
    if (user) this.setSim(udid, { user: { ...user, by: 'owner' } });
  }
  async handBackSimulator(udid: string): Promise<void> {
    this.setSim(udid, { user: null });
  }
  /** The linked terminals somebody holds, or that ask for a password. */
  protected termUses: TermUse[] = MOCK_TERM_USES(mockParam('as'));
  protected setTermUses(uses: TermUse[]): void {
    this.termUses = uses;
    this.emit('terminals-changed', structuredClone(uses));
  }
  private agentTab(id: string): AgentDto {
    const tab = this.state.workspaces.flatMap((w) => w.agents).find((a) => a.id === id);
    if (!tab) throw new Error(`unknown agent ${id}`);
    return tab;
  }
  async linkTerminal(terminalId: string, agentId: string): Promise<void> {
    const [tab, agent] = [this.agentTab(terminalId), this.agentTab(agentId)];
    if (tab.kind !== 'shell') throw new Error('only a plain terminal can be linked');
    tab.link = { agentId, name: agent.name, guide: false, opened: false };
    const ws = this.state.workspaces.find((w) => w.agents.includes(tab))!;
    ws.groups = applyDrop(ws.groups, terminalId, { agentId, zone: 'right' }, () => true) ?? ws.groups;
    this.setTermUses(this.termUses.filter((u) => u.termId !== terminalId));
    this.emit('workspaces-changed', {});
  }
  async unlinkTerminal(terminalId: string): Promise<void> {
    delete this.agentTab(terminalId).link;
    this.setTermUses(this.termUses.filter((u) => u.termId !== terminalId));
    this.emit('workspaces-changed', {});
  }
  async setTerminalGuide(terminalId: string, guide: boolean): Promise<void> {
    const tab = this.agentTab(terminalId);
    if (!tab.link) throw new Error('this terminal is not linked');
    tab.link = { ...tab.link, guide };
    this.setTermUses(this.termUses.filter((u) => u.termId !== terminalId || u.secret).map((u) => (u.termId === terminalId ? { ...u, by: null } : u)));
    this.emit('workspaces-changed', {});
  }
  async takeOverTerminal(terminalId: string): Promise<void> {
    this.setTermUses(this.termUses.map((u) => (u.termId === terminalId && u.by === 'agent' ? { ...u, by: 'owner' } : u)));
  }
  async handBackTerminal(terminalId: string): Promise<void> {
    this.setTermUses(this.termUses.filter((u) => u.termId !== terminalId));
  }
  async terminalNotAPassword(terminalId: string): Promise<void> {
    this.setTermUses(this.termUses.map((u) => (u.termId === terminalId ? { ...u, secret: false } : u)).filter((u) => u.by));
  }
  async terminalUses(): Promise<TermUse[]> {
    return structuredClone(this.termUses);
  }
  onTerminalsChanged(cb: (l: TermUse[]) => void): Promise<Unlisten> {
    return this.on('terminals-changed', cb);
  }
  async onSimulatorTouch(cb: (t: SimTouchDto) => void): Promise<Unlisten> {
    return mockTouches(() => this.sims.find((d) => d.udid === 'MOCK-17')?.user?.by === 'agent', cb);
  }
  async simulatorScreenshot(): Promise<string> {
    return '/Users/you/Desktop/iPhone 17.png';
  }
  openSim(udid: string, maxHeight: number, onMsg: (m: SimMsg) => void): SimHandle {
    return mockSim(!!this.sims.find((d) => d.udid === udid)?.tablet, maxHeight, onMsg);
  }
  async setSimulatorChoice(workspaceId: string, choice: SimChoice): Promise<void> {
    this.workspace(workspaceId).simChoice = structuredClone(choice);
    this.emit('workspaces-changed', {});
  }

  async gitGraph(_workspaceId: string, _limit: number): Promise<GraphDto | null> {
    if (!this.git) return null;
    const now = Math.floor(Date.now() / 1000);
    const h = (n: number) => n.toString(16).padStart(7, '0') + '0'.repeat(33);
    const c = (n: number, parents: number[], subject: string, refs: string[] = [], extra: Partial<GraphCommitDto> = {}): GraphCommitDto => ({
      hash: h(n), short: h(n).slice(0, 7), parents: parents.map(h), subject, author: 'Sam Bailey', timeSecs: now - n * 600, refs, tags: [], head: false, ...extra,
    });
    return {
      defaultBranch: 'master',
      more: false,
      commits: [
        c(1, [3], 'Refresh cached log on branch change', ['hmux/t-35']),
        c(2, [4], 'T-39: notification opens the ticket', ['master', 'origin/master'], { head: true }),
        c(3, [5, 4], "Merge branch 'master' into hmux/t-35"),
        c(4, [6], 'T-38: Board hidden for home', [], { tags: ['v0.4.5'] }),
        c(5, [6], 'Extract log fetch into GitService', ['fix/log-scroll']),
        c(6, [], 'Initial commit', [], { tags: ['v0.4.4'] }),
      ],
      branches: [
        { name: 'master', hash: h(2), remote: false, current: true, upstream: 'origin/master', ahead: 0, behind: 0, timeSecs: now },
        { name: 'hmux/t-35', hash: h(1), remote: false, current: false, upstream: null, ahead: 3, behind: 1, timeSecs: now },
        { name: 'fix/log-scroll', hash: h(5), remote: false, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: now - 3000 },
        { name: 'feat/long-branch-name-for-overflow-checks', hash: h(3), remote: false, current: false, upstream: null, ahead: 2, behind: 0, timeSecs: now - 4000 },
        { name: 'origin/master', hash: h(2), remote: true, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: now },
        { name: 'origin/hmux/t-35', hash: h(1), remote: true, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: now },
        { name: 'origin/HEAD', hash: h(2), remote: true, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: now },
      ],
      tags: [
        { name: 'v0.4.5', hash: h(4), timeSecs: now - 2400 },
        { name: 'v0.4.4', hash: h(6), timeSecs: now - 3600 },
      ],
    };
  }
  async gitCommitFiles(_workspaceId: string, _hash: string): Promise<FileChangeDto[]> {
    const base = Array.from({ length: 40 }, (_, i) => `  line ${i + 1}`).join('\n') + '\n';
    return [
      { path: 'ui/src/app/git/git-view.component.ts', status: 'M', old: base, new: base.replace('  line 12\n', '  line twelve\n  line 12b\n').replace('  line 30\n', '') },
      { path: 'ui/src/app/git/git-files.component.ts', status: 'A', old: null, new: 'export const files = [];\nexport const more = 1;\n' },
      { path: 'ui/src/app/board/file-diffs.component.ts', status: 'D', old: 'old one\nold two\n', new: null },
      { path: 'README.md', status: 'M', old: '# hmux\n', new: '# hmux\n\nRun agents side by side.\n' },
    ];
  }
  async gitLastCommit(_w: string): Promise<LastCommitDto | null> {
    if (!this.git) return null;
    return { hash: 'abc1230'.padEnd(40, '0'), short: 'abc1230', subject: 'Refresh cached log on branch change', message: 'Refresh cached log on branch change', timeSecs: Math.floor(Date.now() / 1000) - 180, pushed: false, merge: false, undoable: true };
  }
  async gitUndoCommit(_w: string, _hash: string): Promise<UndoDto> {
    return { message: 'Refresh cached log on branch change', paths: [] };
  }
  async gitRedoCommit(_w: string, _hash: string): Promise<void> {}
  async gitAmend(_w: string, _paths: string[], _message: string): Promise<void> {}
  async gitFetch(_w: string): Promise<void> {}
  async gitPull(_w: string): Promise<number> {
    return 0;
  }
  async gitDeleteBranch(_w: string, _name: string): Promise<string> {
    return '0000000000000000000000000000000000000000';
  }
  async gitDeleteBranches(_w: string, names: string[]): Promise<BranchDeleteResult[]> {
    return names.map((name) => ({ name, hash: '0000000000000000000000000000000000000000', error: null }));
  }
  async gitStashList(_w: string): Promise<StashDto[]> {
    const now = Math.floor(Date.now() / 1000);
    return [
      { name: 'stash@{0}', hash: 'a1b2c3d4e5f60718293a4b5c6d7e8f9012345678', message: 'WIP on login form', branch: 'master', timeSecs: now - 2 * 3600 },
      { name: 'stash@{1}', hash: 'b2c3d4e5f60718293a4b5c6d7e8f901234567890', message: 'spike: retry loop with backoff', branch: 'hmux/t-35-prefetch', timeSecs: now - 3 * 86400 },
    ];
  }
  async gitStashApply(_w: string, _hash: string, _pop: boolean): Promise<MergeResultDto> {
    return { conflicts: [] };
  }
  async gitStashDrop(_w: string, _hash: string): Promise<void> {}
  async gitMergePreview(_w: string, source: string): Promise<MergePreviewDto> {
    return { source, target: this.git?.branch ?? 'master', commits: 1, fastForward: true };
  }
  async gitMergeBranch(_w: string, _source: string): Promise<MergeResultDto> {
    return { conflicts: [] };
  }
  async gitMergeStatus(_w: string): Promise<string[] | null> {
    return null;
  }
  async gitMergeAbort(_w: string): Promise<void> {}
  async gitRenameBranch(_w: string, _old: string, _name: string): Promise<void> {}
  async gitDeleteRemoteBranch(_w: string, _name: string): Promise<void> {}
  async gitRestoreBranch(_w: string, _name: string, _hash: string): Promise<void> {}
  async gitSwitchBranch(_w: string, name: string, _create: boolean, _start?: string | null): Promise<void> {
    if (this.git) this.git.branch = name;
  }
  async gitSuggestMessage(_w: string, _paths: string[], _context: string | null): Promise<string> {
    return 'Refresh cached log when the branch changes';
  }
  async gitStatus(_workspaceId: string): Promise<GitStatusDto | null> {
    return this.git ? structuredClone(this.git) : null;
  }
  async gitBranchLog(workspaceId: string, limit: number): Promise<GitLogDto> {
    return this.gitLog(workspaceId, limit);
  }
  async gitLog(_workspaceId: string, limit: number): Promise<GitLogDto> {
    const ahead = this.git?.ahead ?? 0;
    const commits = Array.from({ length: Math.min(ahead, limit) }, (_, i) => ({
      hash: `${(0xabc1230 + i).toString(16)}0000000000000000000000000000000`.slice(0, 40),
      short: (0xabc1230 + i).toString(16),
      subject: MOCK_COMMIT_SUBJECTS[i % MOCK_COMMIT_SUBJECTS.length],
      author: 'Sam Bailey',
      timeSecs: Math.floor(Date.now() / 1000) - (i + 1) * 5400,
    }));
    return { commits, total: ahead };
  }
  async gitFileDiff(_workspaceId: string, path: string): Promise<GitFileDiffDto> {
    const f = this.git?.files.find((x) => x.path === path);
    if (!f) throw 'no changes in ' + path;
    const oldText = 'line one\nline two\nline three\n';
    if (f.status === 'untracked') return { oldText: null, newText: 'brand new file\nsecond line\n', binary: false, tooLarge: false };
    if (f.status === 'deleted') return { oldText, newText: null, binary: false, tooLarge: false };
    return { oldText, newText: 'line one\nline 2\nline three\nline four\n', binary: false, tooLarge: false };
  }
  /** A small project tree for the Files view: path -> text (folders implied). */
  private readonly mockFiles = new Map<string, { text: string; v: number }>([
    ['README.md', { text: '# demo\n', v: 1 }],
    // Real text in a few languages, so the editor's colours can be looked at.
    ['src/main.ts', { text: "import { signal } from '@angular/core';\n\n// Tabs kept while the app runs.\nexport interface OpenFile {\n  path: string;\n  dirty: boolean;\n}\n\nexport function restore(id: string) {\n  const files = signal<OpenFile[]>([]);\n  if (!id) return files;\n  files.set(load(id, { limit: 20 }));\n  return files;\n}\n", v: 1 }],
    ['settings.json', { text: '{\n  "detector": {\n    "enabled": true,\n    "maxFiles": 250,\n    "ignoreFiles": [],\n    "rule": "side-tab",\n    "expires": null\n  }\n}\n', v: 1 }],
    ['Cargo.toml', { text: '# The workspace\n[package]\nname = "hmux"\nversion = "0.5.0"\npublish = false\n\n[dependencies]\ntokio = { version = "1", features = ["full"] }\n', v: 1 }],
    ['crates/core/lib.rs', { text: 'use std::time::Duration;\n\n/// One terminal and its size.\n#[derive(Debug)]\npub struct Pty {\n    rows: u16,\n    title: String,\n}\n\nimpl Pty {\n    pub fn resize(&mut self, rows: u16) {\n        self.rows = rows.max(1);\n        println!("{} rows", self.rows);\n        self.wait(Duration::from_millis(50));\n    }\n}\n', v: 1 }],
    ['phone/App.swift', { text: 'import SwiftUI\n\n@main\nstruct PhoneApp: App {\n    let limit = 3 // at most\n    var body: some Scene {\n        WindowGroup { Text("hmux") }\n    }\n}\n', v: 1 }],
    ['scripts/build.sh', { text: '#!/bin/bash\nset -euo pipefail\n# Build it\nfor f in "$@"; do\n  echo "building $f"\n  cargo build --release\ndone\n', v: 1 }],
    ['docs/plan.md', { text: '# Plan\n\nSome **bold** text and `code`, with a [link](https://example.com).\n\n- first\n\n```rust\nfn main() { let n = 1; }\n```\n', v: 1 }],
    ['ui/styles.css', { text: '/* Card */\n.card:hover {\n  color: var(--text);\n  padding: 12px 1.5em;\n  background: #fff;\n}\n', v: 1 }],
    ['ui/index.html', { text: '<!doctype html>\n<html lang="en">\n  <body class="app"><p>Hi &amp; bye</p></body>\n</html>\n', v: 1 }],
    // One of each common kind, so the icons can be looked at.
    ...['.github/ci.yml', 'design/board.png', 'tests/demo.spec.ts', '.gitignore', 'Cargo.lock', 'CLAUDE.md', 'hook.c', 'LICENSE', 'notes', 'package.json', 'ping.wav', 'setup.py']
      .map((p): [string, { text: string; v: number }] => [p, { text: `${p}\n`, v: 1 }]),
  ]);
  async filesList(_workspaceId: string, dir: string): Promise<FileEntryDto[]> {
    const pre = dir ? dir + '/' : '';
    const seen = new Map<string, boolean>();
    for (const p of this.mockFiles.keys()) {
      if (!p.startsWith(pre)) continue;
      const [head, ...rest] = p.slice(pre.length).split('/');
      seen.set(head, seen.get(head) || rest.length > 0);
    }
    return [...seen]
      .map(([name, isDir]) => ({ name, dir: isDir, ignored: false }))
      .sort((a, b) => Number(b.dir) - Number(a.dir) || a.name.localeCompare(b.name));
  }
  async filesSearch(_from: { agentId: string } | { workspaceId: string }, query: string): Promise<FoundFileDto[]> {
    const found = (path: string): FoundFileDto => {
      const parts = path.split('/').filter(Boolean);
      const dir = path.endsWith('/');
      return { path: '/home/dev/demo/' + path, name: parts.at(-1)! + (dir ? '/' : ''), dir, detail: parts.slice(0, -1).join('/') };
    };
    const all = ['src/', 'src/app/', 'src/app/board/', 'docs/', 'docs/board/', 'src/app/board/board.component.ts', 'src/app/board/board.service.ts', 'docs/ticket-board.md', 'README.md', 'src/main.ts'].map(found);
    const cut = query.lastIndexOf('/') + 1;
    const inside = query.slice(0, cut).replace(/\/$/, '');
    const part = query.slice(cut).toLowerCase();
    return all.filter((f) => (part ? `${f.detail}/`.startsWith(inside) && f.name.toLowerCase().includes(part) : f.detail === inside));
  }
  async chatCopy(_to: { agentId: string } | { workspaceId: string }, _of: string, name: string): Promise<string> {
    return `/tmp/hmux-mock/chats/1760000000000000000/${name}`;
  }
  async fileRead(_workspaceId: string, path: string): Promise<FileTextDto> {
    const f = this.mockFiles.get(path);
    if (!f) throw path + ': not found';
    return { text: f.text, binary: false, tooLarge: false, size: 0, version: '' + f.v };
  }
  async fileVersion(_workspaceId: string, path: string): Promise<string | null> {
    const f = this.mockFiles.get(path);
    return f ? String(f.v) : null;
  }
  async fileWrite(_workspaceId: string, path: string, text: string, baseVersion: string | null): Promise<FileWriteDto> {
    const f = this.mockFiles.get(path);
    if (baseVersion !== null && String(f?.v ?? '') !== baseVersion) return { conflict: true, version: f ? String(f.v) : null };
    const v = (f?.v ?? 0) + 1;
    this.mockFiles.set(path, { text, v });
    return { conflict: false, version: String(v) };
  }
  async gitCommit(_workspaceId: string, paths: string[], message: string): Promise<void> {
    if (!this.git) throw 'not a git repository';
    if (message.includes('hook-fail')) throw 'pre-commit hook failed: lint says no';
    this.git.files = this.git.files.filter((f) => !paths.includes(f.path));
    this.git.ahead += 1;
  }
  async gitPush(_workspaceId: string): Promise<GitPushResult> {
    if (!this.git) throw 'not a git repository';
    const pushed = this.git.ahead;
    const upstream = this.git.upstream ?? `origin/${this.git.branch}`;
    this.git.upstream = upstream;
    this.git.base = upstream;
    this.git.ahead = 0;
    return { pushed, upstream };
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
      ws = { id: `w${this.nextWs++}`, name: (name.trim() || base).slice(0, 40), path: clean, agents: [], lastAgentId: null, groups: [], isRepo: true, trusted: false };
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
    if (ws.isHome) throw new Error("the Home workspace can't be renamed");
    const n = name.trim();
    if (n.length < 1 || n.length > 40) throw new Error('name must be 1–40 characters');
    ws.name = n;
    this.emit('workspaces-changed', {});
    return structuredClone(ws);
  }
  async trustWorkspace(workspaceId: string): Promise<WorkspaceDto> {
    const ws = this.workspace(workspaceId);
    ws.trusted = true;
    this.emit('workspaces-changed', {});
    return structuredClone(ws);
  }
  async setFavorite(workspaceId: string, favorite: boolean): Promise<void> {
    this.workspace(workspaceId).favorite = favorite;
    this.emit('workspaces-changed', {});
  }
  async reorderWorkspaces(ids: string[]): Promise<void> {
    const byId = new Map(this.state.workspaces.map((w) => [w.id, w]));
    if (ids.length !== byId.size || !ids.every((id) => byId.has(id))) {
      throw new Error('ids must list every workspace once');
    }
    const ordered = ids.map((id) => byId.get(id)!);
    this.state.workspaces = [...ordered.filter((w) => w.isHome), ...ordered.filter((w) => !w.isHome)];
    this.emit('workspaces-changed', {});
  }
  async setGroups(workspaceId: string, groups: GroupDto[]): Promise<void> {
    this.workspace(workspaceId).groups = structuredClone(groups);
    this.emit('workspaces-changed', {});
  }
  async removeWorkspace(workspaceId: string): Promise<void> {
    const list = this.state.workspaces;
    const i = list.findIndex((w) => w.id === workspaceId);
    if (i < 0) throw new Error(`unknown workspace ${workspaceId}`);
    if (list[i].isHome) throw new Error("the Home workspace can't be removed");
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
  async savePastedImage(_data: string, mime: string): Promise<string> {
    return `/tmp/hmux-mock/pasted-${Date.now()}.${mime.split('/')[1] ?? 'png'}`;
  }
  async imagePreview(_path: string): Promise<string> {
    return 'data:image/gif;base64,R0lGODlhAQABAAAAACw=';
  }
  async openUrl(url: string): Promise<void> {
    window.open(url, '_blank', 'noopener');
  }
  /** No native picker in the browser: a new folder each time. */
  async pickFolder(): Promise<string | null> {
    return `/Users/you/Development/project-${this.nextWs}`;
  }
  /** Like the backend: a shell is named after itself (zsh). */
  async createAgent(workspaceId: string, name?: string, newKind: NewAgentKind = 'claude'): Promise<AgentDto> {
    const n = this.nextId++;
    const harness = newKind === 'codex' || newKind === 'grok' || newKind === 'local' ? newKind : null;
    const kind: AgentKind = harness ? 'acp' : (newKind as AgentKind);
    const fallback = newKind === 'shell' ? 'zsh' : harness ? HARNESSES[harness].label : kind === 'acp' ? 'Claude' : `agent ${n}`;
    const agent: AgentDto = { id: `a${n}`, name: name ?? fallback, status: 'idle', kind, statusChangedMs: Date.now() };
    if (kind === 'acp') agent.acpAgent = harness ?? 'claude';
    if (harness === 'local') Object.assign(agent, { acpModel: this.settings.localModel ?? MOCK_LOCAL_MODELS[0].id, acpMode: this.settings.localMode ?? 'ask' });
    if (kind === 'claude') Object.assign(agent, mockModelFor(this.settings.defaultModel));
    this.state.workspaces.find((w) => w.id === workspaceId)?.agents.push(agent);
    return { ...agent };
  }
  async attachPane(
    agentId: string,
    cols: number,
    _rows: number,
    onData: (bytes: Uint8Array) => void,
  ): Promise<Attached> {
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
    return { gen, native: true };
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
  async paneColors(): Promise<void> {}
  async detachPane(agentId: string, gen: number): Promise<void> {
    if (this.gens.get(agentId) !== gen) return;
    this.gens.delete(agentId);
    this.clearStream(agentId);
  }
  async setFocusedAgent(agentId: string | null): Promise<void> {
    const ws = this.state.workspaces.find((w) => w.agents.some((a) => a.id === agentId));
    if (ws && agentId) ws.lastAgentId = agentId;
  }
  /** Last value from `setOverlayOpen` (the board or Settings covers the tabs). */
  overlayOpen = false;
  async setOverlayOpen(open: boolean): Promise<void> {
    this.overlayOpen = open;
  }
  async stopAgent(agentId: string): Promise<void> {
    this.setStatus(agentId, 'stopped', false);
  }
  async closeTeammate(agentId: string): Promise<void> {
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
  async setAgentJob(agentId: string, job: Job | null): Promise<AgentDto> {
    const a = this.agent(agentId);
    if (!a?.teammate) throw new Error(`${agentId} is not a teammate`);
    a.job = job ?? undefined;
    this.emit('acp-subagents', { agentId: a.parentId });
    return { ...a };
  }
  async newAgentLook(agentId: string): Promise<AgentDto> {
    const a = this.agent(agentId);
    if (!a?.teammate) throw new Error(`${agentId} is not a teammate`);
    const free = LOOKS.filter((l) => l !== a.look);
    a.look = free[Math.floor(Math.random() * free.length)];
    this.emit('acp-subagents', { agentId: a.parentId });
    return { ...a };
  }
  async renameAgent(agentId: string, name: string): Promise<AgentDto> {
    const a = this.agent(agentId);
    if (!a) throw new Error(`no such agent: ${agentId}`);
    a.name = name.trim();
    return { ...a };
  }
  async focusTeammate(_agentId: string, _paneId: string | null): Promise<void> {}
  // --- Claude (ACP) tabs: a scripted conversation ---------------------------
  private acp = new Map<string, { blocks: ChatBlock[]; state: AcpTabState }>([
    ['a13', { blocks: MOCK_CHAT, state: { type: 'ready' } }],
  ]);
  private acpTab(id: string) {
    let t = this.acp.get(id);
    if (!t) {
      t = { blocks: [], state: { type: 'not_started' } };
      this.acp.set(id, t);
    }
    return t;
  }
  private acpSet(id: string, state: AcpTabState): void {
    this.acpTab(id).state = state;
    this.emit('acp-state', { agentId: id, state } satisfies AcpStateEvent);
    for (const [lead, subs] of this.acpSubs) {
      if (!subs.some((x) => x.id === id)) continue;
      this.emit('acp-subagents', { agentId: lead });
      // Like the backend: a subagent that asks makes its lead need you.
      this.setStatus(lead, this.acpSubAsks(lead) ? 'needs_you' : this.acpTab(lead).state.type === 'running' ? 'running' : 'done');
    }
  }
  private acpSubAsks(lead: string): boolean {
    return (this.acpSubs.get(lead) ?? []).some((x) => ['permission', 'question'].includes(this.acpTab(x.id).state.type));
  }
  /** Subagents a scripted Claude tab started: send it a message with the word "agents". */
  private acpSubs = new Map<string, AgentDto[]>();
  private acpSpawn(lead: string, name: string, blocks: ChatBlock[], then?: AcpTabState): void {
    const list = this.acpSubs.get(lead) ?? [];
    const agent: AgentDto = { id: `${lead}-sub${list.length + 1}`, name, status: 'running', kind: 'acp', parentId: lead, statusChangedMs: Date.now() };
    this.acpSubs.set(lead, [...list, agent]);
    this.acp.set(agent.id, { blocks, state: { type: 'running' } });
    this.emit('acp-subagents', { agentId: lead });
    if (then) setTimeout(() => this.acpSet(agent.id, then), 2500);
  }
  private acpPush(id: string, b: ChatBlock): void {
    const t = this.acpTab(id);
    t.blocks.push(b);
    this.emit('acp-blocks', { agentId: id, from: t.blocks.length - 1 } satisfies AcpBlocksEvent);
  }
  /** Stream `text` into a new text block, a few words at a time. */
  private acpStream(id: string, text: string, done: () => void): void {
    const t = this.acpTab(id);
    const words = text.split(/(?<= )/);
    t.blocks.push({ kind: 'text', text: '' });
    const at = t.blocks.length - 1;
    let i = 0;
    const step = () => {
      if (t.state.type !== 'running') return;
      const b = t.blocks[at] as { kind: 'text'; text: string };
      b.text += words.slice(i, i + 3).join('');
      i += 3;
      this.emit('acp-blocks', { agentId: id, from: at });
      if (i < words.length) setTimeout(step, 60);
      else done();
    };
    setTimeout(step, 300);
  }
  private acpFinish(id: string): void {
    this.acpSet(id, { type: 'ready' });
    const next = this.queueOf(id).shift();
    if (next) {
      this.emit('acp-queue', { agentId: id, queue: [...this.queueOf(id)] } satisfies AcpQueueEvent);
      void this.acpPrompt(id, next.text, next.files);
      return;
    }
    this.setStatus(id, this.acpSubAsks(id) ? 'needs_you' : 'done');
  }
  private acpQueues = new Map<string, AcpQueued[]>();
  private queueSeq = 0;
  private queueOf(id: string): AcpQueued[] {
    let q = this.acpQueues.get(id);
    if (!q) this.acpQueues.set(id, (q = []));
    return q;
  }
  async acpQueue(agentId: string): Promise<AcpQueued[]> {
    return [...this.queueOf(agentId)];
  }
  async acpUnqueue(agentId: string, id: number): Promise<AcpQueued | null> {
    const q = this.queueOf(agentId);
    const at = q.findIndex((x) => x.id === id);
    if (at < 0) return null;
    const [item] = q.splice(at, 1);
    this.emit('acp-queue', { agentId, queue: [...q] } satisfies AcpQueueEvent);
    return item;
  }
  async acpBeginEdit(agentId: string, id: number): Promise<boolean> {
    return this.queueOf(agentId).some((x) => x.id === id);
  }
  async acpEndEdit(agentId: string, id: number, text: string | null): Promise<boolean> {
    const q = this.queueOf(agentId);
    const at = q.findIndex((x) => x.id === id);
    if (at < 0) return false;
    if (text !== null) {
      if (!text.trim() && !q[at].files.length) q.splice(at, 1);
      else q[at] = { ...q[at], text };
      this.emit('acp-queue', { agentId, queue: [...q] } satisfies AcpQueueEvent);
    }
    return true;
  }
  async acpSendNow(agentId: string, id: number): Promise<void> {
    const q = this.queueOf(agentId);
    const at = q.findIndex((x) => x.id === id);
    if (at < 0) throw 'that message is no longer queued';
    q.unshift(...q.splice(at, 1));
    this.emit('acp-queue', { agentId, queue: [...q] } satisfies AcpQueueEvent);
    const t = this.acpTab(agentId);
    if (['running', 'permission', 'question'].includes(t.state.type)) this.acpFinish(agentId);
  }
  async acpPrompt(agentId: string, text: string, files: string[] = []): Promise<void> {
    const t = this.acpTab(agentId);
    if (['starting', 'running', 'permission', 'question'].includes(t.state.type)) {
      this.queueOf(agentId).push({ id: ++this.queueSeq, text, files });
      this.emit('acp-queue', { agentId, queue: [...this.queueOf(agentId)] } satisfies AcpQueueEvent);
      return;
    }
    const named = unlinked(text, files);
    if (named.length) text = [text, named.map((f) => `@${baseName(f)}`).join(' ')].filter(Boolean).join('\n\n');
    const fresh = t.state.type === 'not_started';
    this.acpSet(agentId, { type: fresh ? 'starting' : 'running' });
    setTimeout(() => {
      this.acpSet(agentId, { type: 'running' });
      this.setStatus(agentId, 'running');
      this.acpPush(agentId, { kind: 'prompt', text });
      const now = Date.now();
      setTimeout(() => this.acpPush(agentId, { kind: 'tool_use', id: `r${now}`, name: 'Grep', arg: '"retry"', ts_ms: now }), 500);
      setTimeout(() => this.acpPush(agentId, { kind: 'tool_result', tool_use_id: `r${now}`, is_error: false, summary: 'Found 4 files', text: 'src/sync.rs\nsrc/net/retry.rs\nsrc/net/mod.rs\ntests/retry_it.rs', ts_ms: now + 900 }), 1300);
      setTimeout(() => this.acpPush(agentId, { kind: 'tool_use', id: `s${now}`, name: 'Read', arg: 'src/net/retry.rs', ts_ms: now + 1400 }), 1500);
      setTimeout(() => this.acpPush(agentId, { kind: 'tool_result', tool_use_id: `s${now}`, is_error: false, summary: 'Read 88 lines', text: 'pub fn backoff(attempt: u32) -> Duration { … }', ts_ms: now + 2000 }), 2100);
      if (/\bagents\b/i.test(text)) {
        // "agents": three subagents, one soon finished. "+permission": a fourth asks. "+many": enough for "+N". "+background": the lead ends its turn.
        const call = (id: string, name: string, arg: string, summary?: string): ChatBlock[] => [
          { kind: 'tool_use', id, name, arg, ts_ms: now },
          ...(summary ? [{ kind: 'tool_result', tool_use_id: id, is_error: false, summary, text: summary, ts_ms: now + 900 } as ChatBlock] : []),
        ];
        this.acpSpawn(agentId, 'Read the auth flow', [{ kind: 'prompt', text: 'Read the login code and explain how a session is refreshed.' }, ...call('m1', 'Read', 'src/auth/session.ts', 'Read 214 lines'), { kind: 'text', text: 'The token is refreshed 30 s before it expires, using the wall clock.' }, ...call('m2', 'Grep', '"refreshAt"')]);
        this.acpSpawn(agentId, 'Reproduce the flake', [{ kind: 'prompt', text: 'Run the login tests until one fails.' }, ...call('m3', 'Bash', 'npm test -- login --repeat 20')]);
        this.acpSpawn(agentId, 'Check CI history', [{ kind: 'prompt', text: 'How often did the login tests fail this month?' }, ...call('m4', 'Bash', 'gh run list --limit 50', '50 lines'), { kind: 'text', text: 'Fails about 1 run in 9, only on the slow runners.' }], { type: 'ready' });
        if (/permission/i.test(text)) {
          this.acpSpawn(agentId, 'Update the docs', [{ kind: 'prompt', text: 'Note the fix in the docs.' }], {
            type: 'permission', request_id: `sp${now}`, title: 'Edit docs/testing.md',
            options: [{ id: 'allow-once', label: 'Yes', kind: 'allow_once' }, { id: 'reject', label: 'No', kind: 'reject_once' }],
          });
        }
        if (/many/i.test(text)) for (const n of ['Look at the clock helper', 'Compare the test runners', 'Find other timers', 'Check the session store']) this.acpSpawn(agentId, n, []);
        if (/background/i.test(text)) setTimeout(() => this.acpStream(agentId, 'Three agents are on it. I will report back when they finish.', () => this.acpFinish(agentId)), 2300);
      } else if (/\bask one\b/i.test(text)) {
        // One single-choice question: rows in a ticket's box.
        setTimeout(() => {
          if (t.state.type !== 'running') return;
          this.acpSet(agentId, {
            type: 'question', request_id: `q${now}`, message: 'Please answer the following question.',
            fields: [
              { key: 'question_0', title: 'Scope', description: 'Should snoozing one toast also quiet the others from the same agent?', kind: 'single', options: [
                { value: 'One', title: 'Only that toast (recommended)', description: 'Others still show' },
                { value: 'Agent', title: 'Every toast from that agent', description: 'Until it asks again' },
                { value: 'All', title: 'Everything for ten minutes', description: 'Like Do Not Disturb' },
              ] },
              { key: 'question_0_custom', title: 'Other', description: 'Type your own answer, or add a note to the option you chose above (optional).', kind: 'text' },
            ],
          });
          this.setStatus(agentId, 'needs_you');
        }, 1200);
      } else if (/\b(ask|question)\b/i.test(text)) {
        setTimeout(() => {
          if (t.state.type !== 'running') return;
          this.acpSet(agentId, {
            type: 'question',
            request_id: `q${now}`,
            message: 'Please answer the following questions.',
            fields: [
              { key: 'question_0', title: 'Approach', description: 'Which retry strategy should I use?', kind: 'single', options: [
                { value: 'Exponential', title: 'Exponential', description: 'Doubling delay, capped', preview: 'Duration::from_millis(100 << attempt.min(6))' },
                { value: 'Linear', title: 'Linear', description: 'Fixed step per attempt', preview: 'Duration::from_millis(100 * attempt)' },
              ] },
              { key: 'question_0_custom', title: 'Other', description: 'Type your own answer, or add a note to the option you chose above (optional).', kind: 'text' },
              { key: 'question_1', title: 'Tests', description: 'Which tests should I add?', kind: 'multi', options: [
                { value: 'Unit', title: 'Unit' },
                { value: 'Integration', title: 'Integration' },
              ] },
              { key: 'question_1_custom', title: 'Other', description: 'Type your own answer to add to your selection above (optional).', kind: 'text' },
            ],
          });
          this.setStatus(agentId, 'needs_you');
        }, 1200);
      } else if (/write|edit|fix|change/i.test(text)) {
        setTimeout(() => {
          if (t.state.type !== 'running') return;
          this.acpPush(agentId, {
            kind: 'tool_use', id: `e${now}`, name: 'Edit', arg: 'src/net/retry.rs', ts_ms: now + 2600,
            diff: {
              path: 'src/net/retry.rs',
              old_text: 'use std::time::Duration;\n\n/// Delay before retry `attempt`.\npub fn backoff(attempt: u32) -> Duration {\n    Duration::from_millis(100 * attempt as u64)\n}',
              new_text: 'use std::time::Duration;\n\n/// Delay before retry `attempt`: exponential, capped, with jitter.\npub fn backoff(attempt: u32) -> Duration {\n    let base = 100u64.saturating_mul(1 << attempt.min(6));\n    let jitter = rand::random::<u64>() % (base / 4 + 1);\n    Duration::from_millis(base + jitter)\n}',
            },
          });
          this.acpSet(agentId, {
            type: 'permission',
            request_id: `p${now}`,
            title: 'Edit src/net/retry.rs',
            options: [
              { id: 'allow-once', label: 'Yes', kind: 'allow_once' },
              { id: 'allow-with-updates', label: 'Yes, allow all edits during this session', kind: 'allow_always' },
              { id: 'reject', label: 'No', kind: 'reject_once' },
            ],
          });
          this.setStatus(agentId, 'needs_you');
        }, 2700);
      } else {
        setTimeout(() => this.acpStream(agentId, MOCK_REPLY, () => this.acpFinish(agentId)), 2300);
      }
    }, fresh ? 1200 : 0);
  }
  async acpCancel(agentId: string): Promise<void> {
    const t = this.acpTab(agentId);
    if (!['running', 'permission', 'question'].includes(t.state.type)) return;
    this.acpSet(agentId, { type: 'ready' });
    this.setStatus(agentId, 'idle');
  }
  async acpAnswerQuestion(agentId: string, requestId: string, action: 'accept' | 'decline', content?: QuestionContent): Promise<void> {
    const t = this.acpTab(agentId);
    if (t.state.type !== 'question' || t.state.request_id !== requestId) throw 'that permission request is no longer open';
    this.acpSet(agentId, { type: 'running' });
    this.setStatus(agentId, 'running');
    const picked = action === 'accept' ? Object.values(content ?? {}).flat().join(', ') : '';
    setTimeout(() => this.acpStream(agentId, picked ? `Going with: ${picked}.` : 'Skipped — I will pick sensible defaults.', () => this.acpFinish(agentId)), 400);
  }
  async acpPermission(agentId: string, requestId: string, optionId: string): Promise<void> {
    const t = this.acpTab(agentId);
    if (t.state.type !== 'permission' || t.state.request_id !== requestId) throw 'that permission request is no longer open';
    const use = [...t.blocks].reverse().find((b) => b.kind === 'tool_use');
    const id = use && use.kind === 'tool_use' ? use.id : 'x';
    this.acpSet(agentId, { type: 'running' });
    this.setStatus(agentId, 'running');
    if (optionId === 'reject') {
      this.acpPush(agentId, { kind: 'tool_result', tool_use_id: id, is_error: true, summary: 'Error: User refused permission to run tool', text: 'User refused permission to run tool', ts_ms: Date.now() });
      this.acpStream(agentId, "Okay, I won't change the file. Tell me if you want a different approach.", () => this.acpFinish(agentId));
      return;
    }
    this.acpPush(agentId, { kind: 'tool_result', tool_use_id: id, is_error: false, summary: 'Updated src/net/retry.rs with 3 additions and 1 removal', text: '-    Duration::from_millis(100 * attempt)\n+    let base = 100u64.saturating_mul(1 << attempt.min(6));\n+    let jitter = rand::random::<u64>() % (base / 4 + 1);\n+    Duration::from_millis(base + jitter)', ts_ms: Date.now() });
    this.acpStream(agentId, 'Done. The backoff is now exponential with up to 25% jitter, capped at 6.4 s. The existing retry tests still describe the old linear delays; want me to update them?', () => this.acpFinish(agentId));
  }
  async acpBlocks(agentId: string, from: number): Promise<AcpBlocksPage> {
    const t = this.acpTab(agentId);
    return { blocks: t.blocks.slice(from).map((b) => ({ ...b })), next: t.blocks.length };
  }
  async acpResume(_agentId: string): Promise<boolean> {
    return false;
  }
  async acpState(agentId: string): Promise<AcpTabState> {
    return this.acpTab(agentId).state;
  }
  async acpLogin(workspaceId: string, acpAgent?: 'claude' | 'codex' | 'grok'): Promise<AgentDto> {
    // The mock signs in by itself.
    if (acpAgent && this.agentStates[acpAgent] === 'signed_out') this.setAgent(acpAgent, 'ready', true);
    return this.createAgent(workspaceId, `${acpAgent && acpAgent !== 'claude' ? HARNESSES[acpAgent].label : 'Claude'} login`, 'shell');
  }
  async localModels(): Promise<LocalModelDto[]> {
    return MOCK_LOCAL_MODELS;
  }
  async openOllama(): Promise<void> {
    if (this.agentStates.local === 'ollama_stopped') this.emit('agents-setup-changed', this.setAgent('local', 'found'));
  }
  async harnessAuthStatus(): Promise<boolean> {
    return true;
  }

  /** `?agents=`: `some` (only Claude added), `none`, or `broken` (installs fail, Codex is too old). Without it all three are added. */
  private readonly agentsKind = new URLSearchParams(window.location.search).get('agents');
  private agentStates: Record<AgentId, AgentSetupDto['state']> = {
    claude: this.agentsKind === 'none' ? 'found' : 'ready',
    codex: !this.agentsKind ? 'ready' : this.agentsKind === 'broken' ? 'too_old' : 'found',
    grok: this.agentsKind ? 'not_found' : 'ready',
    local: this.agentsKind === 'broken' ? 'ollama_stopped' : this.agentsKind ? 'not_found' : 'found',
  };
  private agentInstalls = new Map<AgentId, ReturnType<typeof setTimeout>>();
  private agentList(): AgentSetupDto[] {
    const about: Partial<Record<AgentSetupDto['state'], Partial<AgentSetupDto>>> = {
      too_old: { path: '/opt/homebrew/bin/codex' },
      failed: { message: 'The installer stopped with an error.', output: '==> Downloading\ncurl: (6) Could not resolve host: releases.example.com' },
    };
    return AGENT_IDS.map((id) => ({ id, added: addedAgents(this.settings).includes(id), state: this.agentStates[id], ...about[this.agentStates[id]] }));
  }
  private setAgent(id: AgentId, state: AgentSetupDto['state'], added = addedAgents(this.settings).includes(id)): AgentSetupDto[] {
    this.agentStates[id] = state;
    const before = addedAgents(this.settings);
    const agents = AGENT_IDS.filter((x) => (x === id ? added : before.includes(x)));
    if (agents.join() !== before.join()) {
      this.settings = { ...this.settings, agents };
      this.emit('settings-changed', { ...this.settings });
    }
    return this.agentList();
  }
  async agentsSetup(): Promise<AgentSetupDto[]> {
    return this.agentList();
  }
  async agentAdd(id: AgentId): Promise<AgentSetupDto[]> {
    return this.setAgent(id, 'ready', true);
  }
  async agentInstall(id: AgentId): Promise<void> {
    this.emit('agents-setup-changed', this.setAgent(id, 'installing'));
    const end = this.agentsKind === 'broken' ? 'failed' : 'signed_out';
    this.agentInstalls.set(id, setTimeout(() => this.emit('agents-setup-changed', this.setAgent(id, end)), 2000));
  }
  async agentInstallCancel(id: AgentId): Promise<void> {
    clearTimeout(this.agentInstalls.get(id));
    this.emit('agents-setup-changed', this.setAgent(id, 'not_found'));
  }
  async agentRemove(id: AgentId): Promise<AgentSetupDto[]> {
    return this.setAgent(id, 'found', false);
  }
  onAgentsSetup(cb: (e: AgentSetupDto[]) => void): Promise<Unlisten> {
    return this.on('agents-setup-changed', cb);
  }
  async claudeModels(): Promise<ClaudeModelDto[]> {
    return MOCK_CLAUDE_MODELS;
  }
  async harnessModels(id: 'codex' | 'grok'): Promise<HarnessModelDto[]> {
    if (id === 'grok') return [{ id: 'grok-4.7', name: 'Grok 4.7' }];
    return [
      { id: 'gpt-6-luna', name: '6 Luna' },
      { id: 'gpt-5.6-luna', name: '5.6 Luna' },
    ];
  }
  async acpCommands(_agentId: string): Promise<AcpCommand[]> {
    return [
      { name: 'review', description: 'Review the current diff', hint: 'target' },
      { name: 'compact', description: 'Compact the conversation', hint: null },
    ];
  }
  private acpCfg = new Map<string, AcpConfigOption[]>();
  private cfg(id: string): AcpConfigOption[] {
    let c = this.acpCfg.get(id);
    if (!c) {
      c = [
        { id: 'model', name: 'Model', category: 'model', current: 'default', options: [
          { value: 'default', name: 'Default' }, { value: 'opus', name: 'Opus' }, { value: 'sonnet', name: 'Sonnet' }, { value: 'haiku', name: 'Haiku' },
        ] },
        { id: 'effort', name: 'Effort', category: 'thought_level', current: 'medium', options: [
          { value: 'low', name: 'Low' }, { value: 'medium', name: 'Medium' }, { value: 'high', name: 'High' },
        ] },
        { id: 'mode', name: 'Mode', category: 'mode', current: 'default', options: [
          { value: 'default', name: 'Manual' }, { value: 'acceptEdits', name: 'Accept edits' }, { value: 'plan', name: 'Plan' },
          { value: 'auto', name: 'Auto' }, { value: 'bypassPermissions', name: 'Bypass permissions' },
        ] },
      ];
      this.acpCfg.set(id, c);
    }
    return c;
  }
  async acpConfig(agentId: string): Promise<AcpConfigOption[]> {
    return this.cfg(agentId).map((o) => ({ ...o }));
  }
  async acpSetConfig(agentId: string, configId: string, value: string, _remember = true): Promise<void> {
    const local = this.state.workspaces.flatMap((w) => w.agents).find((a) => a.id === agentId && a.acpAgent === 'local');
    if (local) {
      if (configId === 'model') local.acpModel = value.replace(/^ollama\//, '');
      else local.acpMode = value;
      this.emit('workspaces-changed', {});
      return;
    }
    const c = this.cfg(agentId).map((o) => (o.id === configId ? { ...o, current: value } : o));
    this.acpCfg.set(agentId, c);
    this.emit('acp-config', { agentId, options: c } satisfies AcpConfigEvent);
  }
  startPicks: { agentId: string; category: string; value: string }[] = [];
  async acpSetStartPick(agentId: string, category: string, value: string): Promise<void> {
    this.startPicks.push({ agentId, category, value });
  }
  lastReply: string | null = null;
  rollovers: { agentId: string; brief: string }[] = [];
  async acpLastReply(_agentId: string): Promise<string | null> {
    return this.lastReply;
  }
  async acpRollover(agentId: string, brief: string): Promise<void> {
    this.rollovers.push({ agentId, brief });
  }
  async acpHoldAutoCompact(_agentId: string): Promise<void> {}
  async acpReload(_agentId: string): Promise<void> {}
  async acpRestartWhenDone(_agentId: string): Promise<boolean> {
    return false;
  }
  async acpCancelRestart(_agentId: string): Promise<void> {}
  async acpRestartWaits(_agentId: string): Promise<boolean> {
    return false;
  }
  async onAcpRestartWait(_cb: (e: AcpSubagentsEvent) => void): Promise<Unlisten> {
    return () => {};
  }
  private auth: AuthStatus = { ...MOCK_AUTH };
  async authStatus(): Promise<AuthStatus> {
    return { ...this.auth };
  }
  async authLogin(): Promise<LoginOutcome> {
    this.auth = { ...MOCK_AUTH };
    return { type: 'done' };
  }
  async authLogout(): Promise<void> {
    this.auth = { loggedIn: false, email: null, orgName: null, plan: null };
  }
  /** No native drops in the browser: `window.hmuxMockDrop(paths)` fakes one. */
  onFileDrop(cb: (e: import('./drop').FileDropEvent) => void): Promise<Unlisten> {
    (globalThis as { hmuxMockDrop?: (p: string[]) => void }).hmuxMockDrop = (paths) =>
      this.emit('file-drop', { type: 'drop', paths });
    return this.on('file-drop', cb);
  }
  onAcpBlocks(cb: (e: AcpBlocksEvent) => void): Promise<Unlisten> {
    return this.on('acp-blocks', cb);
  }
  onAcpState(cb: (e: AcpStateEvent) => void): Promise<Unlisten> {
    return this.on('acp-state', cb);
  }
  onAcpCommands(cb: (e: AcpCommandsEvent) => void): Promise<Unlisten> {
    return this.on('acp-commands', cb);
  }
  onAcpConfig(cb: (e: AcpConfigEvent) => void): Promise<Unlisten> {
    return this.on('acp-config', cb);
  }
  onAcpConfigError(cb: (e: AcpConfigErrorEvent) => void): Promise<Unlisten> {
    return this.on('acp-config-error', cb);
  }
  onAcpNotice(cb: (e: AcpConfigErrorEvent) => void): Promise<Unlisten> {
    return this.on('acp-notice', cb);
  }
  onAcpQueue(cb: (e: AcpQueueEvent) => void): Promise<Unlisten> {
    return this.on('acp-queue', cb);
  }
  onAcpBgTasks(_cb: (e: AcpSubagentsEvent) => void): Promise<Unlisten> {
    return Promise.resolve(() => {});
  }
  onAcpSubagents(cb: (e: AcpSubagentsEvent) => void): Promise<Unlisten> {
    return this.on('acp-subagents', cb);
  }
  // Ticket board: in memory, one board per workspace.
  private boards = new Map<string, TicketDto[]>();
  private nextTicket = 1;
  private boardOf(ws: string): TicketDto[] {
    let b = this.boards.get(ws);
    if (!b) this.boards.set(ws, (b = ws === MOCK_LINK.remoteWorkspaceId ? this.seedRemoteBoard() : this.seedBoard()));
    return b;
  }
  /** devbox's side of the linked board: new numbers past the jump, two from before it, and two done. */
  private seedRemoteBoard(): TicketDto[] {
    const now = Date.now();
    const ticket = (id: number, title: string, over: Partial<TicketDto> = {}): TicketDto => ({
      id, title, description: '', acceptance: '', state: 'backlog', subStatus: null, position: id, blockedKind: null, blockedDetail: null,
      createdByLabel: null, proposed: false, progress: null, behindBase: false, createdMs: now, updatedMs: now, agentId: null, branch: null,
      diffStat: null, checksFailing: false, retries: 0, screenshots: [], design: '', plan: [], planApprovedMs: null, planChange: null, planStage: 'talk', ...over,
    });
    return [
      ticket(1000, 'Read big files in parts', { state: 'in_progress', agentId: 'r1a', branch: 'hmux/t-1000' }),
      ticket(1001, 'Accept day-first dates', { state: 'blocked', agentId: 'r1b', blockedKind: 'question', blockedDetail: 'Which wins when a date could be either?' }),
      ticket(1002, 'Remember the last folder'),
      ticket(42, 'Skip blank rows on import', { state: 'review', diffStat: [3, 38, 6] }),
      ticket(44, 'Faster parse for big files', { state: 'done', updatedMs: now - 60_000 }),
      ticket(45, 'Name the export after the month', { state: 'done', updatedMs: now - 3_600_000 }),
    ];
  }
  /** A running ticket and a follow-up that waits for it, so the "after T-N" tag and Start now can be tried. */
  private seedBoard(): TicketDto[] {
    const now = Date.now();
    const base = {
      description: '', acceptance: '', subStatus: null, blockedKind: null, blockedDetail: null, createdByLabel: null,
      proposed: false, progress: null, behindBase: false, createdMs: now, updatedMs: now, branch: null,
      diffStat: null, checksFailing: false, retries: 0, screenshots: [],
      design: '', plan: [] as PlanStepDto[], planApprovedMs: null, planChange: null, planStage: 'talk' as const,
    };
    if (this.diskFull) return diskScene(base);
    if (this.atChecks) {
      return checksScene().map(({ id, ticket, title, checks, review }): TicketDto => ({
        ...base, id: ticket, title, state: review ? 'review' : 'in_progress', position: ticket, agentId: id, branch: `hmux/t-${ticket}`,
        subStatus: review ?? (checks ? 'running checks' : null), ...(checks ? { checks, checksQueued: checks.state === 'waiting' } : {}),
      }));
    }
    const parent: TicketDto = { ...base, id: this.nextTicket++, title: 'Add the export button', state: 'in_progress', position: 0, agentId: null };
    const child: TicketDto = {
      ...base, id: this.nextTicket++, title: 'Document the export button', state: 'backlog', position: 0, agentId: null,
      createdByLabel: `T-${parent.id}`, startsAfter: parent.id, waiting: true,
      waitsFor: [
        { label: `T-${parent.id}`, ticketId: parent.id, status: 'In progress', done: false, problem: null },
        { label: 'export-docs', ticketId: null, status: 'Not merged yet', done: false, problem: null },
        { label: 'T-3', ticketId: 3, status: 'Done', done: true, problem: null },
      ],
    };
    const gone: TicketDto = {
      ...base, id: this.nextTicket++, title: 'Translate the export button', state: 'backlog', position: 1, agentId: null, waiting: true,
      waitsFor: [{ label: 'translations', ticketId: null, status: 'Needs you', done: false, problem: 'translations was deleted without being merged into master.' }],
    };
    const proved: TicketDto = { ...base, id: 41, title: PROOF_TITLE, state: 'done', position: 0, agentId: null, proof: 'partly' };
    const sentBack: TicketDto = { ...base, id: 42, title: PROOF_TITLE, state: 'in_progress', position: 1, agentId: null };
    const tickets = [parent, child, gone, ...this.seedPlanTickets(base), proved, sentBack];
    if (this.limited) {
      parent.agentId = 'a13';
      for (const t of tickets) if (t.state === 'backlog' && t.kind !== 'epic' && !t.waiting) t.limitedUntil = MOCK_LIMIT_S;
    }
    return tickets;
  }
  /** One Backlog ticket per planning stage and a building ticket with an open plan change (mirrors docs/design/plan-first-ticket-mock.html). */
  private seedPlanTickets(base: Omit<TicketDto, 'id' | 'title' | 'state' | 'position' | 'agentId'>): TicketDto[] {
    const step = (n: number, title: string, files: string[], newFiles: string[], sub: number | null, done = false): PlanStepDto => ({
      n, title, files, newFiles, change: '', check: '', sub, status: done ? 'done' : 'todo', note: '',
    });
    const make = (title: string, extra: Partial<TicketDto>): TicketDto => ({
      ...base, title, state: 'backlog', position: 0, agentId: null, ...extra, id: extra.id ?? this.nextTicket++,
    });
    const talk = make('Run project commands in the background', {});
    const design = make('Show command output in a terminal tab', {
      planStage: 'design',
      design: 'Commands run in hidden PTYs; a tab attaches to the PTY, so output is the real terminal.',
    });
    const epic = make('Project commands: run web, api and more in the background', {
      kind: 'epic', planStage: 'approve',
      design: 'Commands in `.hmux/commands.json`, run in hidden PTYs, once or service. Dead services show stopped. ⌘K runs them; agents use MCP tools.',
    });
    const [runner, palette] = [this.nextTicket++, this.nextTicket++];
    epic.subtaskIds = [runner, palette];
    epic.plan = [
      step(1, 'Load and validate commands.json', ['commands/config.rs'], ['commands/config.rs'], runner),
      step(2, 'Start and stop commands in hidden PTYs', ['pty.rs', 'commands/run.rs'], ['commands/run.rs'], runner),
      step(3, "Open a command's PTY as a terminal tab", ['tabs.rs'], [], runner),
      step(4, 'Run, stop, restart rows in ⌘K', ['command-palette.component.ts'], [], palette),
      step(5, 'MCP list / run / logs / stop', ['mcp.rs'], [], palette),
    ];
    const building = make('Runner', {
      id: runner, parentId: epic.id, state: 'blocked', blockedKind: 'ask', blockedDetail: 'Plan change for step 3: terminal tabs are created in workspace.rs, not tabs.rs. Approve it, or reply.', planStage: 'approved', planApprovedMs: Date.now() - 3_600_000,
      design: epic.design,
      plan: [
        step(1, 'Load and validate commands.json', ['commands/config.rs'], ['commands/config.rs'], null, true),
        step(2, 'Start and stop commands in hidden PTYs', ['pty.rs', 'commands/run.rs'], ['commands/run.rs'], null, true),
        step(3, "Open a command's PTY as a terminal tab", ['tabs.rs'], [], null),
      ],
      planChange: {
        n: 3,
        reason: 'Terminal tabs are created in workspace.rs, not tabs.rs; tabs.rs only renders them.',
        after: step(3, "Open a command's PTY as a terminal tab", ['workspace.rs', 'tabs.rs'], [], null),
      },
    });
    // Where hmux's own planning can stand, to see each card and page.
    const byChat = (title: string, extra: Partial<TicketDto>) => make(title, { createdByLabel: 'chat', ...extra });
    const asking = byChat('Keep a log of every command run', {
      autoPlan: 'asking', autoPlanQuestion: 'Where should the log be kept?',
    });
    const unchecked = byChat('Stop dead services from the palette', {
      autoPlan: 'ready', planStage: 'approve', design: 'A Stop row in ⌘K for each dead service.',
      plan: [step(1, 'Add the Stop row', ['command-palette.component.ts'], [], null)],
      autoPlanWhy: 'hmux could not check this plan: the check failed twice. Read it before you approve.',
    });
    const held = byChat('Show a command\u2019s uptime', { autoPlan: 'queued', startsAfter: talk.id, waiting: true });
    const queued = byChat('Sort commands by name', { autoPlan: 'queued' });
    return [talk, design, epic, building, asking, unchecked, held, queued, ...this.seedModelPicks(make, step)];
  }
  /** Every state of the model line in T-57's mock. */
  private seedModelPicks(
    make: (title: string, extra: Partial<TicketDto>) => TicketDto,
    step: (n: number, title: string, files: string[], newFiles: string[], sub: number | null) => PlanStepDto,
  ): TicketDto[] {
    const pick = (tier: 'base' | 'stronger', by: ModelPickDto['by'], reason = ''): ModelPickDto => ({
      tier, by, reason, base: 'claude-sonnet-5-5', stronger: 'claude-opus-5-5',
    });
    const planned = (id: number, title: string, modelPick: ModelPickDto, extra: Partial<TicketDto> = {}) => make(title, {
      id, planStage: 'approve', design: 'A merge cut off by a restart is picked up again.',
      plan: [step(1, 'Test a merge cut off by a restart', ['tickets/reconcile.rs'], [], null), step(2, 'Pick the merge up again', ['tickets/merge.rs'], [], null)],
      modelPick, ...extra,
    });
    const why = 'Changes merging and what happens after a restart.';
    const split = make('Save drafts on the server', {
      id: 70, kind: 'epic', planStage: 'approve', design: 'Drafts are saved as they are typed.', subtaskIds: [71, 72],
      plan: [step(1, 'Add the drafts table', ['db.rs'], [], 71), step(2, 'Show the time under the title', ['draft.component.ts'], [], 72)],
    });
    const part = (id: number, n: number, title: string, modelPick: ModelPickDto) =>
      make(title, { id, parentId: 70, subtaskIndex: n, modelPick });
    return [
      planned(64, 'Retry a merge after a restart', pick('stronger', 'planner', why)),
      planned(65, 'Rename the export button', pick('stronger', 'owner')),
      planned(66, 'Tidy the settings copy', pick('base', null)),
      planned(67, 'Resume merges when hmux reopens', pick('stronger', 'planner', why), {
        planStage: 'approved', planApprovedMs: Date.now() - 600_000,
      }),
      split,
      part(71, 1, 'Save the draft on the server', pick('stronger', 'planner', 'Adds a migration to saved data.')),
      part(72, 2, 'Show when it was saved', pick('base', 'planner', 'One line of text in one place.')),
    ];
  }
  private ticketOf(ws: string, id: number): TicketDto {
    const t = this.boardOf(ws).find((x) => x.id === id);
    if (!t) throw 'no such ticket';
    return t;
  }
  private boardChanged(ws: string): void {
    this.emit('board-changed', { workspaceId: ws } satisfies BoardChangedEvent);
  }
  async boardState(workspaceId: string): Promise<BoardDto> {
    const tickets = this.boardOf(workspaceId).map((t) => ({ ...t }));
    return {
      isGit: true,
      columns: ['Backlog', 'In Progress', 'Review', 'Done'],
      tickets,
      running: tickets.filter((t) => t.state === 'in_progress').length,
      maxConcurrent: 2,
    };
  }
  async pickImages(): Promise<string[]> {
    return [`/tmp/hmux-mock/picked-${Date.now()}.png`];
  }
  async ticketReady(workspaceId: string, id: number): Promise<void> {
    const t = this.ticketOf(workspaceId, id);
    if (t.state !== 'backlog' || !t.proposed) throw `T-${id} is not a draft`;
    t.proposed = false;
    this.boardChanged(workspaceId);
  }
  async ticketPark(workspaceId: string, id: number): Promise<void> {
    const t = this.ticketOf(workspaceId, id);
    if (t.state !== 'backlog') throw `T-${id} has already started`;
    t.proposed = true;
    this.boardChanged(workspaceId);
  }
  async ticketCreate(workspaceId: string, title: string, description: string, acceptance: string, screenshots: string[] = [], draft = false, _kind: 'task' | 'epic' = 'task', _parentId: number | null = null, naming = false): Promise<TicketDto> {
    if (!title.trim()) throw 'a ticket needs a title';
    if (screenshots.length > 5) throw 'a ticket can have at most 5 screenshots';
    const b = this.boardOf(workspaceId);
    const now = Date.now();
    const t: TicketDto = {
      id: this.nextTicket++, title: title.trim(), description, acceptance, state: 'backlog', subStatus: null,
      position: b.length, blockedKind: null, blockedDetail: null, createdByLabel: null, proposed: draft,
      progress: null, behindBase: false, createdMs: now, updatedMs: now, agentId: null, branch: null,
      diffStat: null, checksFailing: false, retries: 0, screenshots: [...screenshots],
      design: '', plan: [], planApprovedMs: null, planChange: null, planStage: 'talk', naming,
    };
    b.push(t);
    this.boardChanged(workspaceId);
    return { ...t };
  }
  /** Planning chats by `ws:id`: a hidden Claude agent with a brief and a first reply. */
  private planners = new Map<string, string>();
  async ticketPlanOpen(workspaceId: string, id: number): Promise<string> {
    const key = `${workspaceId}:${id}`;
    const had = this.planners.get(key);
    if (had) return had;
    const t = this.ticketOf(workspaceId, id);
    // A ticket that says "signed out" shows what planning looks like when Claude can't start.
    if (/signed out/i.test(`${t.title} ${t.description}`)) throw 'Claude is signed out on this Mac';
    const agent = await this.createAgent(workspaceId, `Plan T-${id}`);
    const ws = this.state.workspaces.find((w) => w.id === workspaceId);
    const a = ws?.agents.find((x) => x.id === agent.id);
    if (a) a.planOf = `T-${id}`;
    this.planners.set(key, agent.id);
    // The real backend announces a planner with its planOf; tell the app now it has one.
    this.emit('workspaces-changed', {});
    const tab = this.acpTab(agent.id);
    tab.blocks.push({ kind: 'prompt', text: `You are planning ticket T-${id} ("${t.title}") with the owner before any agent starts on it. You are read-only.` });
    tab.blocks.push({ kind: 'tool_use', id: 'p1', name: 'mcp__hmux__plan_ticket_get', arg: '', ts_ms: Date.now() } as never);
    tab.blocks.push({ kind: 'tool_result', tool_use_id: 'p1', is_error: false, summary: 'Read the ticket', text: '', ts_ms: Date.now() } as never);
    tab.blocks.push({
      kind: 'text',
      text: `**Understood:** ${t.title}. The ticket has no acceptance criteria yet, so a few answers first.\n\n**Blocking questions:**\n1. What does "improve" mean here: send and store messages, or better validation and UX, or both?\n2. Which site is in scope?\n3. Should there be spam protection?`,
    });
    this.acpSet(agent.id, { type: 'ready' });
    return agent.id;
  }
  async ticketPickModel(workspaceId: string, id: number, tier: 'base' | 'stronger'): Promise<void> {
    const t = this.ticketOf(workspaceId, id);
    if (t.state !== 'backlog' || !t.modelPick) throw `T-${id} has already started`;
    t.modelPick = { ...t.modelPick, tier, by: 'owner', reason: '' };
    this.boardChanged(workspaceId);
  }
  async ticketPlanUndo(_workspaceId: string, _id: number, _event: number): Promise<void> {}
  async ticketPlanApprove(workspaceId: string, id: number): Promise<string | null> {
    return this.ticketStart(workspaceId, id);
  }
  async ticketPlanChangeApprove(_workspaceId: string, _id: number): Promise<void> {}
  async ticketUpdate(workspaceId: string, id: number, fields: { title?: string; description?: string; acceptance?: string; screenshots?: string[] }): Promise<void> {
    const t = this.ticketOf(workspaceId, id);
    if (t.state !== 'backlog') throw `T-${id} is ${t.state}; only backlog tickets can be edited`;
    if ((fields.screenshots?.length ?? 0) > 5) throw 'a ticket can have at most 5 screenshots';
    Object.assign(t, fields, { updatedMs: Math.max(t.updatedMs + 1, Date.now()) });
    this.boardChanged(workspaceId);
  }
  async boardGitInit(workspaceId: string): Promise<void> {
    this.boardChanged(workspaceId);
  }
  async ticketReorder(workspaceId: string, ids: number[]): Promise<void> {
    const b = this.boardOf(workspaceId);
    ids.forEach((id, i) => (this.ticketOf(workspaceId, id).position = i));
    b.sort((x, y) => x.position - y.position);
    this.boardChanged(workspaceId);
  }
  async ticketStart(workspaceId: string, id: number): Promise<string | null> {
    const t = this.ticketOf(workspaceId, id);
    t.state = 'in_progress';
    t.startsAfter = null;
    t.waitsFor = [];
    t.waiting = false;
    this.boardChanged(workspaceId);
    return null;
  }
  async ticketMove(workspaceId: string, id: number, to: TicketState): Promise<void> {
    const t = this.ticketOf(workspaceId, id);
    if (t.state === 'done' || to === 'blocked') throw `T-${id} cannot move from ${t.state} to ${to}`;
    t.state = to;
    this.boardChanged(workspaceId);
  }
  async ticketAnswer(_w: string, _id: number, _text: string): Promise<void> {}
  /** The planner of a ticket that is asking has one question, so its card shows Open mock. */
  async ticketOpenAsk(agentId: string): Promise<OpenAskDto | null> {
    for (const [key, a] of this.planners) {
      if (a !== agentId) continue;
      const [ws, id] = [key.slice(0, key.lastIndexOf(':')), Number(key.slice(key.lastIndexOf(':') + 1))];
      if (this.ticketOf(ws, id).autoPlan !== 'asking') return null;
      const question = 'Where should the log be kept?';
      const plan = [{ question, detail: '', choices: [{ name: 'In the workspace (Recommended)', line: 'Beside the commands file' }, { name: 'In hmux’s own folder', line: 'Out of the repo' }] }];
      return { workspaceId: ws, id, question, detail: null, file: null, approval: false, plan };
    }
    return null;
  }
  async openTicketMock(_w: string, _id: number): Promise<void> {}
  async ticketOpenFile(_w: string, _id: number, _file: string): Promise<void> {}
  async ticketAskPicture(_w: string, _id: number, _file: string): Promise<string> {
    return 'data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg" width="160" height="100"/>';
  }
  async confirmAction(message: string, _okLabel: string): Promise<boolean> {
    return window.confirm(message);
  }
  async ticketResume(workspaceId: string, id: number, _note?: string): Promise<void> {
    this.ticketOf(workspaceId, id).state = 'in_progress';
    this.boardChanged(workspaceId);
  }
  async ticketSendBack(workspaceId: string, id: number, _notes: string): Promise<void> {
    this.ticketOf(workspaceId, id).state = 'in_progress';
    this.boardChanged(workspaceId);
  }
  async ticketApprove(workspaceId: string, id: number): Promise<void> {
    this.ticketOf(workspaceId, id).state = 'done';
    this.boardChanged(workspaceId);
  }
  async ticketReset(workspaceId: string, id: number): Promise<void> {
    this.ticketOf(workspaceId, id).state = 'backlog';
    this.boardChanged(workspaceId);
  }
  async ticketDelete(workspaceId: string, id: number): Promise<void> {
    const b = this.boardOf(workspaceId);
    this.boards.set(workspaceId, b.filter((t) => t.id !== id));
    this.boardChanged(workspaceId);
  }
  async ticketArchiveDone(workspaceId: string): Promise<number> {
    const b = this.boardOf(workspaceId);
    const rest = b.filter((t) => t.state !== 'done');
    this.boards.set(workspaceId, rest);
    this.boardChanged(workspaceId);
    return b.length - rest.length;
  }
  async ticketStops(workspaceId: string): Promise<StopDto[]> {
    const now = Date.now();
    const stop = (id: number, ticketId: number, title: string, kind: StopDto['kind'], reason: string, over: Partial<StopDto> = {}): StopDto => ({
      id, projectId: workspaceId, ticketId, title, deleted: false, runId: id, kind, level: null, reason, tries: 1,
      agentId: 'h6', chatMark: null, openedMs: now - 3_600_000 * id, closedMs: now - 3_600_000 * id + 60_000,
      endedBy: 'owner', outcome: 'resumed', ...over,
    });
    return [
      stop(1, 97, 'Drag files into a chat', 'question', 'Copy the file into the worktree, or link to the original?', { level: 11, closedMs: null, endedBy: null, outcome: null }),
      stop(2, 9, 'Local chat', 'merge_waiting', 'ui/src/styles.css has uncommitted changes', { tries: 41, closedMs: null, endedBy: null, outcome: null }),
      stop(3, 13, 'Find bar', 'stopped', 'agent stopped without finishing', { endedBy: 'hmux', outcome: 'resumed' }),
      stop(4, 4, 'Old spike', 'tab_exited', 'agent tab exited', { deleted: true, agentId: null, outcome: 'deleted' }),
    ];
  }
  /** What the owner has marked "Looks right", as `proofId:index`. */
  private looked = new Set<string>();
  async ticketProofGet(_workspaceId: string, id: number): Promise<ProofViewDto | null> {
    if (id !== 41 && id !== 42) return null;
    const proof = mockProof(id === 42);
    proof.criteria.forEach((c, i) => (c.lookedMs = this.looked.has(`${proof.proofId}:${i}`) ? Date.now() : null));
    return proof;
  }
  async ticketProofPicture(_w: string, _id: number, file: string): Promise<string> {
    const width = Number(/(\d+)\.png$/.exec(file)?.[1] ?? 1000);
    return `data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg" width="${width / 5}" height="120"><rect width="100%" height="100%" fill="gray" opacity="0.2"/></svg>`;
  }
  async ticketProofChecks(_workspaceId: string): Promise<ProofCheckDto[]> {
    const proof = mockProof(false);
    return proof.criteria.flatMap((c, index) =>
      c.result === 'needs_you' && !this.looked.has(`${proof.proofId}:${index}`)
        ? [{ proofId: proof.proofId, index, ticketId: 41, title: PROOF_TITLE, text: c.text, result: c.result, saw: c.saw, endedMs: proof.endedMs, deleted: false }]
        : [],
    );
  }
  async ticketProofLooked(workspaceId: string, proofId: number, index: number): Promise<void> {
    this.looked.add(`${proofId}:${index}`);
    this.boardChanged(workspaceId);
  }
  async proofBrowserState(_workspaceId: string): Promise<BrowserStateDto> {
    return this.browser;
  }
  private browser: BrowserStateDto = { state: 'missing' };
  async proofBrowserInstall(_workspaceId: string): Promise<void> {
    this.browser = { state: 'ready' };
  }
  async ticketDebugReport(_workspaceId: string, id: number): Promise<string> {
    return `T-${id} debug report (mock)`;
  }
  async ticketMergeGet(_workspaceId: string, _id: number): Promise<MergeViewDto | null> {
    return null;
  }
  async ticketMergeAccept(_workspaceId: string, _id: number): Promise<void> {}
  async ticketMergeSendBack(_workspaceId: string, _id: number, _notes: string): Promise<void> {}
  async ticketMergeUndo(_workspaceId: string, _mergeId: number): Promise<void> {}
  async ticketDetail(workspaceId: string, id: number): Promise<TicketDetailDto> {
    // T-42, sent back once, shows the history of the models it ran on.
    const events = id !== 42 ? [] : [
      { id: 1, ms: Date.now() - 900_000, kind: 'model_picked', payload: { tier: 'base', by: 'planner', reason: 'One settings label, with a clear cause.' } },
      { id: 2, ms: Date.now() - 800_000, kind: 'model_started', payload: { model: 'claude-sonnet-5-5', tier: 'base', by: 'planner', reason: 'One settings label, with a clear cause.' } },
      { id: 3, ms: Date.now() - 700_000, kind: 'advisor_escalated', payload: { from: 'claude-sonnet-5-5', to: 'claude-opus-5-5', reason: 'reviewer sent it back' } },
    ];
    const t = this.ticketOf(workspaceId, id);
    const mockPath = t.autoPlan === 'asking' ? `/mocks/${workspaceId}/T-${id}.html` : null;
    return { ticket: { ...t, mockPath }, run: null, checks: [], events, planAgent: this.planners.get(`${workspaceId}:${id}`) ?? null };
  }
  async ticketChanges(_w: string, _id: number, _sinceReview: boolean): Promise<FileChangeDto[]> {
    return [];
  }
  async ticketCommits(_w: string, _id: number): Promise<TicketCommitsDto> {
    return { baseShort: null, commits: [], uncommitted: null };
  }
  async ticketCommitChanges(_w: string, _id: number, _hash: string): Promise<FileChangeDto[]> {
    return [];
  }
  // Schedules: in memory, one list per workspace (the three of docs/design/scheduled-tickets-mock.html).
  private schedules = new Map<string, TriggerDto[]>();
  private nextSchedule = 4;
  private schedulesOf(ws: string): TriggerDto[] {
    let list = this.schedules.get(ws);
    if (!list) this.schedules.set(ws, (list = mockSchedules(Date.now())));
    return list;
  }
  async triggerList(workspaceId: string): Promise<TriggersDto> {
    return { triggers: this.schedulesOf(workspaceId).map((t) => ({ ...t })), timeZone: null, unattended: false, autoStart: true };
  }
  async triggerCreate(workspaceId: string, input: TriggerInput): Promise<TriggerDto> {
    const t: TriggerDto = { ...input, id: this.nextSchedule++, nextRunMs: input.enabled ? await this.triggerPreview(workspaceId, input.schedule) : null, skippedMs: null, last: null };
    this.schedulesOf(workspaceId).push(t);
    this.boardChanged(workspaceId);
    return { ...t };
  }
  async triggerUpdate(workspaceId: string, id: number, input: TriggerInput): Promise<TriggerDto> {
    const t = this.schedulesOf(workspaceId).find((x) => x.id === id);
    if (!t) throw 'no such schedule';
    Object.assign(t, input, { nextRunMs: input.enabled ? await this.triggerPreview(workspaceId, input.schedule) : null });
    this.boardChanged(workspaceId);
    return { ...t };
  }
  async triggerDelete(workspaceId: string, id: number): Promise<void> {
    this.schedules.set(workspaceId, this.schedulesOf(workspaceId).filter((t) => t.id !== id));
    this.boardChanged(workspaceId);
  }
  async triggerRunNow(workspaceId: string, _id: number): Promise<void> {
    this.boardChanged(workspaceId);
  }
  async triggerPreview(_workspaceId: string, schedule: ScheduleDto): Promise<number> {
    return mockNextRun(schedule, Date.now());
  }
  private boardConfig: Record<string, unknown> = { auto_start: true, max_concurrent: 2, agents_decide_up_to: 6, columns: ['Backlog', 'In Progress', 'Review', 'Done'],
    advisor_enabled: true, advisor_base_model: 'claude-sonnet-5-5', advisor_model: 'claude-opus-5-5', advisor_planner_picks: true,
    advisor_escalate_after_check_failures: 2, advisor_escalate_on_send_back: true, advisor_escalate_on_ask: false,
  };
  async boardConfigGet(workspaceId?: string): Promise<BoardConfigDto> {
    // devbox has no check command yet: Settings › Board warns about it.
    const own = workspaceId === MOCK_LINK.remoteWorkspaceId ? { check_command: '' } : {};
    return { effective: { ...this.boardConfig, ...own }, overridden: [], mustAskNote: MUST_ASK_NOTE };
  }
  async boardConfigSet(workspaceId: string | undefined, partial: Record<string, unknown>): Promise<BoardConfigDto> {
    Object.assign(this.boardConfig, partial);
    this.emit('board-config-changed', { workspaceId: workspaceId ?? null } satisfies BoardConfigChangedEvent);
    return { effective: { ...this.boardConfig }, overridden: Object.keys(partial), mustAskNote: MUST_ASK_NOTE };
  }
  onBoardChanged(cb: (e: BoardChangedEvent) => void): Promise<Unlisten> {
    return this.on('board-changed', cb);
  }
  onBoardConfigChanged(cb: (e: BoardConfigChangedEvent) => void): Promise<Unlisten> {
    return this.on('board-config-changed', cb);
  }
  /** Saved servers; tests set them with `setServers`. */
  private saved = mockServers();
  setServers(d: ServersDto): void {
    this.saved = d;
    this.emit('servers-changed', {});
  }
  private shellsOn(id: string): AgentDto[] {
    return this.state.workspaces.flatMap((w) => w.agents).filter((a) => a.server?.id === id);
  }
  private saveServer(id: string, i: ServerInput, state: ServerDto['state']): ServerDto {
    const at = i.address.trim().split('@');
    if (at.length > 2 || at.some((p) => !p || /\s/.test(p) || p.startsWith('-'))) throw 'Use user@host, a host or an ssh alias.';
    if (this.saved.servers.some((s) => s.id !== id && s.name === i.name)) throw `There is already a server named ${i.name}.`;
    return { id, name: i.name, host: at.at(-1)!, ...(at[1] ? { user: at[0] } : {}), folder: i.folder, stayConnected: i.stayConnected, state, openTabs: 0 };
  }
  private setServerState(id: string, state: ServerDto['state']): void {
    this.setServers({ ...this.saved, servers: this.saved.servers.map((s) => (s.id === id ? { ...s, state } : s)) });
  }
  async servers(): Promise<ServersDto> {
    const servers = this.saved.servers.map((s) => ({ ...s, openTabs: this.shellsOn(s.id).filter((a) => a.status !== 'stopped').length }));
    return { servers, available: this.saved.available.filter((h) => !servers.some((s) => s.host === h)) };
  }
  async serversAdd(input: ServerInput): Promise<SavedServer> {
    const s = this.saveServer(`s${this.nextId++}`, input, { kind: 'connecting' });
    this.setServers({ ...this.saved, servers: [...this.saved.servers, s] });
    setTimeout(() => this.setServerState(s.id, { kind: 'connected' }), 1200);
    return s;
  }
  async serversEdit(id: string, input: ServerInput): Promise<SavedServer> {
    const was = this.saved.servers.find((s) => s.id === id);
    if (!was) throw 'This server is not saved any more.';
    const s = this.saveServer(id, input, was.state);
    if (s.host !== was.host || s.user !== was.user) for (const a of this.shellsOn(id)) this.setStatus(a.id, 'stopped', false);
    this.setServers({ ...this.saved, servers: this.saved.servers.map((x) => (x.id === id ? s : x)) });
    return s;
  }
  async serversRemove(id: string): Promise<void> {
    for (const a of this.shellsOn(id)) {
      await this.removeAgent(a.id);
      this.emit('agent-removed', { agentId: a.id });
    }
    this.setServers({ ...this.saved, servers: this.saved.servers.filter((s) => s.id !== id) });
  }
  async serversTryAgain(id: string): Promise<void> {
    this.setServerState(id, { kind: 'connecting' });
    setTimeout(() => this.setServerState(id, { kind: 'connected' }), 1200);
  }
  async serversOpen(workspaceId: string, id: string): Promise<AgentDto> {
    const base = this.saved.servers.find((s) => s.id === id)?.name;
    if (!base) throw 'This server is not saved any more.';
    const names = this.state.workspaces.find((w) => w.id === workspaceId)?.agents.map((a) => a.name) ?? [];
    let name = base;
    for (let n = 2; names.includes(name); n++) name = `${base} ${n}`;
    const { id: tab } = await this.createAgent(workspaceId, name, 'shell');
    const stored = this.agent(tab)!;
    stored.server = { id };
    return { ...stored };
  }
  onServersChanged(cb: () => void): Promise<Unlisten> {
    return this.on('servers-changed', cb);
  }
  onStoreSaved(cb: (saved: boolean) => void): Promise<Unlisten> {
    return this.on<{ saved: boolean }>('store-saved', (e) => cb(e.saved));
  }
  /** About you; tests set it with `setAboutYou`. */
  private about: AboutYouDto = { available: true, writable: true, enabled: true, max: 30, rules: [], suggestions: [] };
  setAboutYou(d: AboutYouDto): void {
    this.about = d;
    this.emit('about-you-changed', d);
  }
  async aboutYou(): Promise<AboutYouDto> {
    return this.about;
  }
  async aboutYouSetEnabled(on: boolean): Promise<void> {
    this.setAboutYou({ ...this.about, enabled: on });
  }
  async aboutYouAnswer(id: number, everywhere: boolean, text: string): Promise<void> {
    if (!this.about.suggestions.some((s) => s.id === id)) throw 'That suggestion is no longer open.';
    const suggestions = this.about.suggestions.filter((s) => s.id !== id);
    this.setAboutYou({ ...this.about, suggestions, rules: everywhere ? [...this.about.rules, text] : this.about.rules });
  }
  async aboutYouUpdateRule(old: string, next: string | null): Promise<void> {
    if (!this.about.rules.includes(old)) throw 'That rule is no longer there.';
    const rules = this.about.rules.flatMap((r) => (r !== old ? [r] : next === null ? [] : [next]));
    this.setAboutYou({ ...this.about, rules });
  }
  async aboutYouFind(_agentId: string): Promise<string> {
    return 'Suggest rules from these notes.';
  }
  onAboutYouChanged(cb: (e: AboutYouDto) => void): Promise<Unlisten> {
    return this.on('about-you-changed', cb);
  }
  /** Pending chat confirms; tests set them with `setBoardConfirms`. */
  private confirms: BoardConfirmDto[] = [];
  setBoardConfirms(confirms: BoardConfirmDto[]): void {
    this.confirms = [...confirms];
    this.emit('board-confirms', { confirms: [...this.confirms] } satisfies BoardConfirmsEvent);
  }
  async boardConfirms(): Promise<BoardConfirmDto[]> {
    return [...this.confirms];
  }
  async boardConfirmRespond(id: number, _allow: boolean): Promise<void> {
    if (!this.confirms.some((c) => c.id === id)) throw 'That request is no longer open.';
    this.setBoardConfirms(this.confirms.filter((c) => c.id !== id));
  }
  onBoardConfirms(cb: (e: BoardConfirmsEvent) => void): Promise<Unlisten> {
    return this.on('board-confirms', cb);
  }
  async acpSubagents(agentId: string): Promise<AcpSubagentDto[]> {
    return (this.acpSubs.get(agentId) ?? []).map((agent) => {
      const { state } = this.acpTab(agent.id);
      return {
        id: agent.id, name: agent.name, state, running: state.type === 'running', needsYou: state.type === 'permission' || state.type === 'question',
        ownerTouched: false, teammate: !!agent.teammate, ended: false, tidied: false, worktreeBranch: null, agent,
      };
    });
  }
  async acpBgTasks(_agentId: string): Promise<BgTaskDto[]> {
    return [];
  }
  async acpBgTaskOutput(_agentId: string, _taskId: string, fromOffset: number): Promise<BgOutputDto> {
    return { text: '', offset: fromOffset, skipped: false };
  }
  async acpBgTaskStop(_agentId: string, _taskId: string): Promise<void> {}
  async acpTeamTasks(_agentId: string): Promise<TeamTaskDto[]> {
    return [];
  }
  async acpRemoveSubagent(_leadId: string, _who: string): Promise<void> {}
  async prefillLead(_agentId: string, _text: string): Promise<void> {}
  async agentActivity(agentId: string): Promise<ActivityRow[]> {
    return (this.state.heats ?? [])
      .filter((h) => h.agentId === agentId && h.sub)
      .map((h) => ({ id: h.sub!, silentMs: h.silentMs, lastAction: CROWD[Number(h.sub!.slice(1)) % CROWD.length][2] }));
  }
  onAgentHeat(cb: (e: HeatDto) => void): Promise<Unlisten> {
    return this.on('agent-heat', cb);
  }
  async subagentTranscript(_a: string, _s: string, _o: number): Promise<TranscriptChunk> {
    return { blocks: [], stats: { first_ts_ms: null, last_ts_ms: null, out_tokens: 0, tool_count: 0 }, offset: 0 };
  }
  onSubagentsChanged(cb: (e: SubagentsEvent) => void): Promise<Unlisten> {
    return this.on('subagents-changed', cb);
  }
  onTeammatesChanged(cb: (e: TeammatesEvent) => void): Promise<Unlisten> {
    return this.on('teammates-changed', cb);
  }
  async listCommands(_workspaceId: string): Promise<CommandsDto> {
    return {
      commands: [
        { name: 'api', line: 'cargo run', cwd: 'server', env: [['PORT', '8080']], source: 'hmux' },
        { name: 'migrate database and seed fixtures', line: 'diesel migration run && cargo run --bin seed', env: [], source: 'hmux' },
        { name: 'web', line: "npm 'run' 'dev'", cwd: 'web', env: [], source: 'zed' },
        { name: 'test', line: "npm 'test'", env: [], source: 'zed' },
      ],
      errors: [],
    };
  }
  async runCommand(workspaceId: string, name: string): Promise<{ agent: AgentDto; created: boolean; restarted?: boolean }> {
    const open = this.state.workspaces.find((w) => w.id === workspaceId)?.agents.find((a) => a.runName === name);
    if (open) {
      const restarted = open.status === 'stopped';
      if (restarted) await this.restartAgent(open.id);
      return { agent: { ...open }, created: false, restarted };
    }
    const agent = await this.createAgent(workspaceId, name, 'shell');
    const stored = this.state.workspaces.find((w) => w.id === workspaceId)?.agents.find((a) => a.id === agent.id);
    if (stored) stored.runName = name;
    return { agent: { ...agent, runName: name }, created: true };
  }
  /** Like the backend: a name already in the file is refused. */
  async addCommand(workspaceId: string, name: string): Promise<void> {
    const taken = (await this.listCommands(workspaceId)).commands.some((c) => c.source === 'hmux' && c.name === name.trim());
    if (taken) throw `a command named ${name.trim()} already exists`;
  }
  async editCommandsFile(): Promise<void> {}
  async commandsFile(): Promise<string> {
    if (!this.mockFiles.has('.hmux/commands.json')) this.mockFiles.set('.hmux/commands.json', { text: '[]\n', v: 1 });
    return '/mock/.hmux/commands.json';
  }
  async restartAgent(agentId: string): Promise<void> {
    const a = this.agent(agentId);
    if (a) delete a.runEnd;
    if (a?.server) a.server = { id: a.server.id };
    this.setStatus(agentId, 'idle', false);
  }
  async setSystemDark(_dark: boolean): Promise<void> {}
  async getSettings(): Promise<SettingsDto> {
    return { ...this.settings };
  }
  /** Like the backend: rejects with a string, saves, then emits settings-changed. */
  async updateSettings(settings: SettingsDto): Promise<SettingsDto> {
    const err = validateSettings(settings);
    if (err) throw err;
    this.settings = { ...settings, agents: this.settings.agents };
    this.emit('settings-changed', { ...this.settings });
    return { ...this.settings };
  }
  async getUsage(): Promise<UsageDto | null> {
    return mockUsage(this.usageKind);
  }
  async getUsageHistory(dayBoundsMs: number[]): Promise<UsageHistoryDto> {
    return mockUsageHistory(this.usageKind, dayBoundsMs);
  }
  onUsageChanged(cb: (e: UsageDto) => void): Promise<Unlisten> {
    return this.on('usage-changed', cb);
  }
  async refreshUsage(): Promise<void> {}
  async getAgentLimits(): Promise<AgentLimitsDto[]> {
    return mockAgentLimits(this.usageKind);
  }
  onAgentLimits(cb: (e: AgentLimitsDto[]) => void): Promise<Unlisten> {
    return this.on('agent-limits-changed', cb);
  }
  async refreshAgentLimits(_agent: AgentLimitsDto['agent']): Promise<void> {}
  async setUsageCardOpen(_open: boolean): Promise<void> {}
  async getContextWindows(): Promise<Record<string, number>> {
    return { 'claude-opus-5-5': 400_000 };
  }
  private fullRuns = 2;
  async getFullRuns(): Promise<FullRunsDto> {
    return { runs: this.fullRuns, max: 8, fromEnv: false, note: null };
  }
  async setFullRuns(runs: number): Promise<FullRunsDto> {
    if (runs < 1 || runs > 8) throw new Error('full runs at once must be 1 to 8');
    this.fullRuns = runs;
    return this.getFullRuns();
  }
  async machineStats(): Promise<MachineStatsDto | null> {
    return mockMachine(this.usageKind, this.state.workspaces.flatMap((w) => w.agents));
  }
  async getUsageStatus(): Promise<UsageStatusDto> {
    return { nextCheckMs: Date.now() + 60_000, backingOff: false };
  }
  onUsageStatus(cb: (e: UsageStatusDto) => void): Promise<Unlisten> {
    return this.on('usage-status', cb);
  }
  async updateAvailable(): Promise<UpdateDto | null> {
    return null;
  }
  async installUpdate(): Promise<void> {
    throw new Error('No update in the browser mock.');
  }
  async updatedTo(): Promise<string | null> {
    return new URLSearchParams(window.location.search).get('updated');
  }
  onUpdateAvailable(cb: (e: UpdateDto) => void): Promise<Unlisten> {
    return this.on('update-available', cb);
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
  /** Dictation: a scripted engine that "hears" a fixed sentence word by word. */
  private voiceTimer: ReturnType<typeof setInterval> | null = null;
  private voiceWords = 0;
  async voiceStatus(): Promise<{ supported: boolean }> {
    return { supported: true };
  }
  async voiceStart(): Promise<void> {
    const words = 'add a test for the retry path that mocks the network failure'.split(' ');
    this.voiceWords = 0;
    this.voiceTimer = setInterval(() => {
      this.voiceWords = Math.min(words.length, this.voiceWords + 1);
      const n = this.voiceWords;
      this.emit('voice:event', { t: 'level', rms: 0.2 + 0.6 * Math.random() });
      this.emit('voice:event', { t: 'text', settled: words.slice(0, Math.max(0, n - 2)).join(' '), volatile: words.slice(Math.max(0, n - 2), n).join(' ') });
    }, 250);
  }
  async voiceStop(): Promise<void> {
    this.endVoice(true);
  }
  async voiceCancel(): Promise<void> {
    this.endVoice(false);
  }
  private endVoice(keep: boolean): void {
    if (this.voiceTimer) clearInterval(this.voiceTimer);
    this.voiceTimer = null;
    const words = 'add a test for the retry path that mocks the network failure'.split(' ');
    if (keep) this.emit('voice:event', { t: 'text', settled: words.slice(0, this.voiceWords).join(' '), volatile: '' });
    this.emit('voice:event', { t: 'ended' });
  }
  onVoiceEvent(cb: (e: VoiceEvent) => void): Promise<Unlisten> {
    return this.on('voice:event', cb);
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
  onAgentToast(cb: (e: AgentToastEvent) => void): Promise<Unlisten> {
    return this.on('agent-toast', cb);
  }
  /** No native banners in the browser: `window.hmuxMockOpenTicket(ws, id)` fakes a click. */
  onOpenTicket(cb: (e: OpenTicketEvent) => void): Promise<Unlisten> {
    (globalThis as { hmuxMockOpenTicket?: (ws: string, id: number) => void }).hmuxMockOpenTicket = (workspaceId, ticketId) =>
      this.emit('open-ticket', { workspaceId, ticketId });
    return this.on('open-ticket', cb);
  }
  onPaneExited(cb: (e: AgentIdEvent) => void): Promise<Unlisten> {
    return this.on('pane-exited', cb);
  }
  onPaneRestarted(cb: (e: AgentIdEvent) => void): Promise<Unlisten> {
    return this.on('pane-restarted', cb);
  }
  async fsList(path: string, _connectionId: string): Promise<FsListingDto> {
    const at = path || '/home/dev';
    return { path: at, parent: at === '/' ? null : at.replace(/\/[^/]*$/, '') || '/', entries: [{ name: 'projects', isRepo: false }, { name: 'api', isRepo: true }] };
  }
  async showBanner(_e: RemoteBannerEvent): Promise<void> {}
  async previewAlertSound(_s: string): Promise<void> {}
  onRemoteBanner(_cb: (e: RemoteBannerEvent) => void): Promise<Unlisten> {
    return Promise.resolve(() => {});
  }
  onResync(_cb: () => void): Promise<Unlisten> {
    return Promise.resolve(() => {});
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
    this.emit('agent-status', { agentId, status, claudeActive: a?.claudeActive ?? false, runEnd: a?.runEnd, serverExit: a?.server?.exit });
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
    _close?: unknown,
  ): Promise<void> {}
  async showMarked(_count: number, _othersAvail: boolean, _onAction: (a: AgentMenuAction) => void): Promise<void> {}
  async showSim(_canShutDown: boolean, _onAction: (a: 'close' | 'shutdown') => void): Promise<void> {}
  async confirmRemoveMany(agents: AgentDto[]): Promise<boolean> {
    return window.confirm(`Remove ${agents.length} tabs?`);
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
  async confirmGitInit(ws: WorkspaceDto): Promise<boolean> {
    return window.confirm(`Run git init in ${ws.name}?`);
  }
}

/** The mock Claude tab's conversation so far. */
const MOCK_CHAT: ChatBlock[] = [
  { kind: 'prompt', text: 'Why do the sync retries hammer the server after a network blip?' },
  { kind: 'tool_use', id: 'm1', name: 'Grep', arg: '"retry"', ts_ms: null },
  { kind: 'tool_result', tool_use_id: 'm1', is_error: false, summary: 'Found 4 files', text: 'src/sync.rs\nsrc/net/retry.rs\nsrc/net/mod.rs\ntests/retry_it.rs', ts_ms: null },
  { kind: 'tool_use', id: 'm2', name: 'Read', arg: 'src/net/retry.rs', ts_ms: null },
  { kind: 'tool_result', tool_use_id: 'm2', is_error: false, summary: 'Read 88 lines', text: 'pub fn backoff(attempt: u32) -> Duration {\n    Duration::from_millis(100 * attempt as u64)\n}', ts_ms: null },
  { kind: 'tool_use', id: 'm3', name: 'Bash', arg: 'cargo test -p sync retry', ts_ms: null },
  { kind: 'tool_result', tool_use_id: 'm3', is_error: false, summary: 'test result: ok. 6 passed', text: 'running 6 tests\n......\ntest result: ok. 6 passed; 0 failed', ts_ms: null },
  {
    kind: 'text',
    text: 'The backoff is **linear and has no jitter**: `backoff(attempt)` waits 100 ms × attempt, so every client that lost the connection at the same moment retries in lockstep (100 ms, 200 ms, 300 ms…).\n\n## Fix\n\nTwo changes would fix it:\n1. **Exponential.** Make the delay exponential and cap it.\n2. **Jitter.** Add random jitter so clients spread out.\n   - Full jitter is simplest: `rand(0..cap)`.\n\n```rust\nlet cap = Duration::from_secs(30).min(base * 2u32.pow(attempt));\nlet delay = rng.gen_range(Duration::ZERO..cap);\n```\n\n| Attempt | Now | After |\n|---|---|---|\n| 1 | 100 ms | 0–200 ms |\n| 5 | 500 ms | 0–3.2 s |\n\nSee [AWS on backoff](https://aws.amazon.com/blogs/architecture/exponential-backoff-and-jitter/). Want me to make the change?',
  },
];

const MOCK_REPLY =
  'Retries go through `backoff()` in src/net/retry.rs. It grows linearly with no jitter, so a burst of clients retries together. Ask me to fix it and I will make the delay exponential with jitter.';

/** `?mock=1&server=starting|slow|reconnecting|none|off|port|newer|older`: that screen, held still. */
export function mockServerStatus(which: string | null): ServerStatus | null {
  const codes = ['none', 'off', 'port', 'newer', 'older'] as const;
  const code = codes.find((c) => c === which);
  const phase = code ? 'error' : (['starting', 'slow', 'reconnecting'] as const).find((p) => p === which);
  if (!phase) return null;
  const log = [
    '14:02:11  hmux 0.4.20 starting',
    '14:02:11  opening ~/Library/Application Support/hmux',
    '14:02:11  can’t read store.json: permission denied',
    '14:02:11  stopped',
    '14:02:21  hmux 0.4.20 starting',
    '14:02:21  can’t read store.json: permission denied',
    '14:02:21  stopped',
  ];
  const error: StartError | null = code
    ? {
        code,
        message: 'no answer',
        app: code === 'newer' ? '0.4.20' : '0.4.21',
        server: code === 'newer' ? '0.4.21' : '0.4.20',
        port: 47600,
        program: 'node',
        log,
      }
    : null;
  return {
    phase$: of(phase),
    error$: of(error),
    away: phase !== 'reconnecting',
    retry: () => {},
    giveUp: () => {},
    openLoginItems: () => {},
    showLog: () => {},
    quit: () => {},
  };
}

/** One of each kind, for the `crowd` scenario. */
function mockQuestions(): OpenQuestion[] {
  const base = (key: string, min: number, agentId: string) => ({ key, agentId, askedMs: Date.now() - min * 60_000, workspaceId: 'w1', workspaceName: 'hmux', from: key });
  const which = (n: number): QuestionField => ({ key: `q${n}`, title: 'Which backoff?', kind: 'single', options: [{ value: 'a', title: 'Full jitter' }, { value: 'b', title: 'Equal jitter, because the server drops clients that come back sooner than a second after they left' }] });
  const other: QuestionField = { key: 'o', title: 'Other', kind: 'text' };
  return [
    { ...base('T-87', 22, 'c4'), kind: 'ticket', ticketId: 87, ticketTitle: 'Find bar in the transcript', question: 'The find bar is ready. Ship it?', detail: null, file: null, approval: true, planChange: false },
    { ...base('T-92', 3, 'gone'), kind: 'ticket', ticketId: 92, ticketTitle: 'Offline mode', question: 'Split the sync step in two?', detail: 'Step 3', file: null, approval: true, planChange: true },
    { ...base('p1', 4, 'c5'), kind: 'permission', title: 'Bash gh release create v0.42.0 --notes-file /Users/you/Development/hmux/target/release-notes/v0.42.0.md --verify-tag', options: [{ id: 'y', label: 'Allow', kind: 'allow_once' }, { id: 'a', label: 'Always allow', kind: 'allow_always' }, { id: 'n', label: 'Reject', kind: 'reject_once' }] },
    { ...base('q1', 6, 'c2'), kind: 'question', message: 'Which backoff should the retries use?', fields: [which(0), other] },
    { ...base('q2', 1, 'c2'), kind: 'question', message: 'And the cap?', fields: [which(0)] },
    { ...base('q3', 9, 'c3'), kind: 'question', message: 'Two things before I go on.', fields: [which(0), which(1)] },
  ];
}

/** What Overview and the phone alerts ask each machine for themselves. */
export class MockTransport implements Transport {
  readonly state$ = of<ConnState>('connected');
  readonly resync$ = NEVER;
  private questions: OpenQuestion[];
  private tickets: OpenTicket[];

  private readonly handlers = new Map<string, Set<(d: unknown) => void>>();
  private link: LinkState;

  constructor(
    scenario: string | null = null,
    private readonly linkScene: MockLinkScene = 'ready',
  ) {
    this.link = mockLinkState(linkScene);
    const scene = scenario === 'overview' || scenario === 'overview-many';
    this.questions = scene ? overviewQuestions() : scenario === 'overview-idle' ? [] : mockQuestions();
    this.tickets = scene ? mockTickets() : [];
  }

  async call<T>(method: string, args?: object): Promise<T> {
    if (method === 'answer_open_question') {
      await new Promise((r) => setTimeout(r, 600));
      const { key } = args as { key: string };
      this.questions = this.questions.filter((q) => q.key !== key);
      return { answered: true } as T;
    }
    if (method.startsWith('link_')) return this.linkCall(method) as T;
    if (method === 'ticket_move_out') throw { code: 'refused', message: 'Not in the browser mock.' };
    const answers: Record<string, unknown> = {
      last_actions: [
        { agentId: 'c1', action: 'Edit session.rs' },
        { agentId: 'a13', action: 'Bash cargo test -p sync backoff' },
      ],
      open_tickets: this.tickets,
      open_questions: this.questions,
      // This Mac's part of the router's merged state: the page's own comes from MockHmuxApi.
      get_state: { workspaces: [] },
      ticket_moves: [],
      board_numbers: 1000,
    };
    if (!(method in answers)) throw { code: 'not_found', message: `no such method: ${method}` };
    return answers[method] as T;
  }
  async on(event: string, cb: (d: never) => void): Promise<() => void> {
    const set = this.handlers.get(event) ?? new Set();
    this.handlers.set(event, set);
    set.add(cb as (d: unknown) => void);
    return () => void set.delete(cb as (d: unknown) => void);
  }

  /** The linked workspace's calls, both machines' at once. */
  private linkCall(method: string): unknown {
    const changed = (next: LinkState) => {
      this.link = next;
      for (const cb of this.handlers.get('link-changed') ?? []) cb({ workspaceId: 'w1' });
    };
    const done = mockLinkState('done');
    switch (method) {
      case 'link_info':
        return { path: MOCK_LINK.remotePath, base: 'master', isRepo: true, trusted: true };
      case 'link_tickets':
        return MOCK_LINK_TICKETS;
      case 'link_state':
        return this.link;
      case 'link_changes':
        return MOCK_LINK_CHANGES;
      case 'link_send':
        return { sha: 'abc' };
      case 'link_receive':
        return { kind: 'upToDate' };
      case 'link_bring_in':
        changed({ ...this.link, phase: 'bringingIn', outcome: null });
        setTimeout(() => changed(done), 1200);
        return null;
      case 'link_push':
        changed({ ...this.link, phase: 'pushing' });
        setTimeout(() => changed(mockLinkState('pushed')), 1200);
        return null;
      case 'link_undo':
        changed(mockLinkState('ready'));
        return null;
      case 'link_dismiss':
        changed({ ...this.link, outcome: null, undo: null });
        return null;
      case 'link_fix':
        return { ticketId: 49 };
      default:
        return null;
    }
  }
  openPty(): Promise<PtyHandle> {
    return Promise.reject('no terminal in the mock');
  }
  openSim(): SimHandle {
    throw new Error('no simulator in the mock');
  }
}

/** The mock's devbox, as the router reaches it: its own workspace and the three tickets running there. */
export class MockRemoteTransport extends MockTransport {
  override async call<T>(method: string, args?: object): Promise<T> {
    const theirs: Record<string, unknown> = {
      get_state: { workspaces: [{ id: MOCK_LINK.remoteWorkspaceId, name: 'tallycsv', path: MOCK_LINK.remotePath, agents: [], groups: [], isRepo: true, connectionId: MOCK_LINK.remoteId }] },
      open_tickets: [1, 2, 3].map(() => ({ workspaceId: MOCK_LINK.remoteWorkspaceId, state: 'in_progress' })),
      open_questions: [],
      last_actions: [],
      board_confirms: [],
    };
    return method in theirs ? (theirs[method] as T) : super.call<T>(method, args);
  }
}
