import { AGENT_IDS, agentOfKind } from './agent-setup.service';
import { AgentDto, AgentId, CommandsDto, NewAgentKind, SimDeviceDto, WorkspaceDto } from './api.service';
import { PaletteEntry } from './command-palette.component';
import { tildePath } from './paths';
import { initials, isBusy, isRunning, tileColour } from './rail';

/** What the palette lists, as the window has it now. */
export interface PaletteState {
  /** The added agents (defaults to all). */
  agents?: readonly AgentId[];
  /** The project on screen: its agents come first. */
  current: WorkspaceDto | null;
  workspaces: WorkspaceDto[];
  /** Clock for "finished long ago" (defaults to now). */
  now?: number;
  /** An agent's status in words (with its running time). */
  status: (a: AgentDto) => string;
  /** Why a needs-you agent is waiting ("Needs permission: Bash"), when known. */
  reason?: (a: AgentDto) => string | null;
  /** A subagent with no tab of its own (not a teammate): reached through its lead. */
  plainSub?: (a: AgentDto) => boolean;
  /** The selected Claude tab's picker rows (Model…, Effort…, Mode…); none for other tabs. */
  pickers: PaletteEntry[];
  board: boolean;
  /** Files can open (a project folder); defaults to `board`. */
  files?: boolean;
  usageHistory: boolean;
  git: boolean;
  /** Agent tabs are in the sidebar now (the entry offers the other place). */
  sideTabs?: boolean;
  /** The current project's saved commands, once fetched. */
  commands: CommandsDto | null;
  /** This Mac's simulators; none where they cannot be opened. */
  simulators?: SimDeviceDto[] | null;
}

/** What a palette row does when run. */
export interface PaletteActions {
  focusAgent(id: string): void;
  pickWorkspace(id: string): void;
  newAgent(kind: NewAgentKind): void;
  /** Settings › Agents. */
  addAgent(): void;
  addWorkspace(): void;
  openOverview(): void;
  toggleBoard(): void;
  newTicket(): void;
  openUsageHistory(): void;
  openSettings(): void;
  openGit(): void;
  openFiles(): void;
  toggleSideTabs(): void;
  toggleGitPane(): void;
  runCommand(name: string): void;
  editCommands(): void;
  addCommand(): void;
  /** No `udid`: the one this workspace opens first. */
  openSimulator(udid?: string): void;
}

/** Active tabs, most urgent first: needs you, then just finished, then running. */
const ACTIVE_RANK: Record<string, number> = { needs_you: 0, done: 1, running: 2 };

/** Everything ⌘K can do: switch agent (any project), switch project, actions. */
export function paletteEntries(s: PaletteState, run: PaletteActions): PaletteEntry[] {
  const cur = s.current;
  const list = s.workspaces;
  const ordered = [...list.filter((w) => w.id === cur?.id), ...list.filter((w) => w.id !== cur?.id)];
  // A ticket's planning chat is reached through its ticket, and a plain subagent through its lead, unless it waits on you.
  const listed = (a: AgentDto) => !a.planOf && (!s.plainSub?.(a) || a.status === 'needs_you');
  const all = ordered.flatMap((w) => w.agents.filter(listed).map((a) => ({ w, a })));
  const row = ({ w, a }: { w: WorkspaceDto; a: AgentDto }, group: 'Active' | 'Agents'): PaletteEntry => {
    const why = a.status === 'needs_you' ? s.reason?.(a) : null;
    return {
      id: `agent:${a.id}`,
      group,
      label: a.name,
      detail: w.name,
      hint: why || s.status(a),
      ...(a.status === 'needs_you' ? { tone: 'needs' as const } : {}),
      agent: a,
      run: () => run.focusAgent(a.id),
    };
  };
  const now = s.now ?? Date.now();
  const activeAs = (a: AgentDto) => (isRunning(a) ? 'running' : a.status);
  const isActive = (a: AgentDto) => activeAs(a) in ACTIVE_RANK && isBusy(a, now);
  // Every project's tabs that need you, just finished or are running; newest change first within each.
  const active: PaletteEntry[] = all
    .filter(({ a }) => isActive(a))
    .sort((x, y) => ACTIVE_RANK[activeAs(x.a)] - ACTIVE_RANK[activeAs(y.a)] || (y.a.statusChangedMs ?? 0) - (x.a.statusChangedMs ?? 0))
    .map((r) => row(r, 'Active'));
  const agents: PaletteEntry[] = all.filter(({ a }) => !isActive(a)).map((r) => row(r, 'Agents'));
  const projects: PaletteEntry[] = list.map((w, i) => ({
    id: `ws:${w.id}`,
    group: 'Workspaces' as const,
    label: w.name,
    detail: tildePath(w.path),
    hint: i < 9 ? `⌥⌘${i + 1}` : undefined,
    ...(w.isHome ? { icon: 'home' as const } : { tile: { initials: initials(w.name), colour: tileColour(w.id) } }),
    run: () => run.pickWorkspace(w.id),
  }));
  const commands: PaletteEntry[] = cur
    ? [
        ...(s.commands?.commands ?? []).map((c) => ({
          id: `cmd:${c.name}`,
          group: 'Commands' as const,
          label: c.name,
          detail: c.line,
          hint: c.source,
          icon: 'command' as const,
          run: () => run.runCommand(c.name),
        })),
        // A file that fails to parse shows as a row; running it does nothing.
        ...(s.commands?.errors ?? []).map((e, i) => ({ id: `cmderr:${i}`, group: 'Commands' as const, label: e, run: () => {} })),
      ]
    : [];
  const simulators: PaletteEntry[] =
    cur && s.simulators
      ? [
          { id: 'sim', group: 'Actions', label: 'Open simulator', icon: 'phone', run: () => run.openSimulator() },
          ...[...s.simulators]
            .sort((a, b) => Number(b.state === 'on') - Number(a.state === 'on'))
            .map((d) => ({
              id: `sim:${d.udid}`,
              group: 'Actions' as const,
              label: `Open ${d.name}`,
              detail: `Simulator · ${d.os}`,
              hint: d.state === 'on' ? 'Running' : undefined,
              icon: d.tablet ? ('tablet' as const) : ('phone' as const),
              run: () => run.openSimulator(d.udid),
            })),
        ]
      : [];
  const added = s.agents ?? AGENT_IDS;
  const tab = (kind: NewAgentKind, label: string, icon: PaletteEntry['icon'], hint: string): PaletteEntry[] => {
    const agent = agentOfKind(kind);
    return agent && !added.includes(agent) ? [] : [{ id: `new:${kind}`, group: 'Actions', label, icon, hint, run: () => run.newAgent(kind) }];
  };
  const actions: PaletteEntry[] = [
    ...tab('acp', 'New Claude tab', 'claude', '⌘T'),
    ...tab('codex', 'New Codex tab', 'plus', '⌥⌘C'),
    ...tab('grok', 'New Grok Build tab', 'plus', '⌥⌘G'),
    ...tab('claude', 'New Claude Code agent', 'claude', '⌥⌘T'),
    ...tab('shell', 'New Terminal', 'terminal', '⇧⌘T'),
    ...(AGENT_IDS.some((id) => !added.includes(id)) ? [{ id: 'add-agent', group: 'Actions' as const, label: 'Add agent…', icon: 'plus' as const, run: () => run.addAgent() }] : []),
    ...simulators,
    { id: 'add', group: 'Actions', label: 'Add workspace…', icon: 'folder', run: () => run.addWorkspace() },
    ...s.pickers,
    // The file is opened on this machine: not for a remote project.
    ...(cur && !cur.connectionId ? [{ id: 'edit-commands', group: 'Actions' as const, label: 'Edit commands…', icon: 'terminal' as const, run: () => run.editCommands() }] : []),
    ...(cur ? [{ id: 'add-command', group: 'Actions' as const, label: 'Add command…', icon: 'plus' as const, run: () => run.addCommand() }] : []),
    { id: 'overview', group: 'Actions', label: 'Open Overview', hint: '⌥⌘0', run: () => run.openOverview() },
    ...(s.board ? [{ id: 'board', group: 'Actions' as const, label: 'Board', hint: '⌘B', run: () => run.toggleBoard() }] : []),
    // A ticket runs on Claude.
    ...(s.board && cur && added.includes('claude') ? [{ id: 'new:ticket', group: 'Actions' as const, label: 'New ticket', icon: 'ticket' as const, run: () => run.newTicket() }] : []),
    ...(s.usageHistory ? [{ id: 'usage-history', group: 'Actions' as const, label: 'Usage history', run: () => run.openUsageHistory() }] : []),
    { id: 'side-tabs', group: 'Actions', label: s.sideTabs ? 'Agents in title bar' : 'Agents in sidebar', run: () => run.toggleSideTabs() },
    { id: 'settings', group: 'Actions', label: 'Settings', icon: 'gear', hint: '⌘,', run: () => run.openSettings() },
    ...((s.files ?? s.board) && cur ? [{ id: 'files', group: 'Actions' as const, label: 'Files', hint: '⌘E', run: () => run.openFiles() }] : []),
    ...(s.git && cur
      ? [
          { id: 'git', group: 'Actions' as const, label: 'Git', hint: '⌘G', run: () => run.openGit() },
          { id: 'git-pane', group: 'Actions' as const, label: 'Git side pane', hint: '⇧⌘G', run: () => run.toggleGitPane() },
        ]
      : []),
  ];
  return [...active, ...commands, ...agents, ...projects, ...actions];
}

/** ⌘K's rows for a ticket out of the typed text. */
export function ticketRows(text: string, open: (t: { title?: string; plan?: string }) => void): PaletteEntry[] {
  return [
    { id: 'ticket:write', group: 'New ticket', label: `Write “${text}”`, icon: 'ticket', run: () => open({ title: text }) },
    { id: 'ticket:plan', group: 'New ticket', label: `Plan “${text}” with Claude`, icon: 'claude', hint: '⌘↵', cmdEnter: true, run: () => open({ plan: text }) },
  ];
}
