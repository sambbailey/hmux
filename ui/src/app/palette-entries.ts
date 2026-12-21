import { AgentDto, CommandsDto, NewAgentKind, WorkspaceDto } from './api.service';
import { PaletteEntry } from './command-palette.component';
import { tildePath } from './paths';
import { initials, tileColour } from './rail';

/** What the palette lists, as the window has it now. */
export interface PaletteState {
  /** The project on screen: its agents come first. */
  current: WorkspaceDto | null;
  workspaces: WorkspaceDto[];
  /** An agent's status in words (with its running time). */
  status: (a: AgentDto) => string;
  /** The selected Claude tab's picker rows (Model…, Effort…, Mode…); none for other tabs. */
  pickers: PaletteEntry[];
  board: boolean;
  usageHistory: boolean;
  git: boolean;
  /** Agent tabs are in the sidebar now (the entry offers the other place). */
  sideTabs?: boolean;
  /** The current project's saved commands, once fetched. */
  commands: CommandsDto | null;
}

/** What a palette row does when run. */
export interface PaletteActions {
  focusAgent(id: string): void;
  pickWorkspace(id: string): void;
  newAgent(kind: NewAgentKind): void;
  addWorkspace(): void;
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
}

/** Everything ⌘K can do: switch agent (any project), switch project, actions. */
export function paletteEntries(s: PaletteState, run: PaletteActions): PaletteEntry[] {
  const cur = s.current;
  const list = s.workspaces;
  const ordered = [...list.filter((w) => w.id === cur?.id), ...list.filter((w) => w.id !== cur?.id)];
  const agents: PaletteEntry[] = ordered.flatMap((w) =>
    // A ticket's planning chat is reached through its ticket, not as an agent.
    w.agents.filter((a) => !a.planOf).map((a) => ({
      id: `agent:${a.id}`,
      group: 'Agents' as const,
      label: a.name,
      detail: w.name,
      hint: s.status(a),
      agent: a,
      run: () => run.focusAgent(a.id),
    })),
  );
  const projects: PaletteEntry[] = list.map((w, i) => ({
    id: `ws:${w.id}`,
    group: 'Projects' as const,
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
          icon: 'terminal' as const,
          run: () => run.runCommand(c.name),
        })),
        // A file that fails to parse shows as a row; running it does nothing.
        ...(s.commands?.errors ?? []).map((e, i) => ({ id: `cmderr:${i}`, group: 'Commands' as const, label: e, run: () => {} })),
      ]
    : [];
  const actions: PaletteEntry[] = [
    { id: 'new:acp', group: 'Actions', label: 'New Claude tab', icon: 'claude', hint: '⌘T', run: () => run.newAgent('acp') },
    { id: 'new:cursor', group: 'Actions', label: 'New Cursor tab', icon: 'plus', run: () => run.newAgent('cursor') },
    { id: 'new:claude', group: 'Actions', label: 'New Claude Code agent', icon: 'claude', hint: '⌥⌘T', run: () => run.newAgent('claude') },
    { id: 'new:shell', group: 'Actions', label: 'New Terminal', icon: 'terminal', hint: '⇧⌘T', run: () => run.newAgent('shell') },
    { id: 'add', group: 'Actions', label: 'Add project…', icon: 'folder', run: () => run.addWorkspace() },
    ...s.pickers,
    // The file is opened on this machine: not for a remote project.
    ...(cur && !cur.connectionId ? [{ id: 'edit-commands', group: 'Actions' as const, label: 'Edit commands…', icon: 'terminal' as const, run: () => run.editCommands() }] : []),
    ...(cur ? [{ id: 'add-command', group: 'Actions' as const, label: 'Add command…', icon: 'plus' as const, run: () => run.addCommand() }] : []),
    ...(s.board ? [{ id: 'board', group: 'Actions' as const, label: 'Board', hint: '⌘B', run: () => run.toggleBoard() }] : []),
    ...(s.board && cur ? [{ id: 'new:ticket', group: 'Actions' as const, label: 'New ticket', icon: 'plus' as const, run: () => run.newTicket() }] : []),
    ...(s.usageHistory ? [{ id: 'usage-history', group: 'Actions' as const, label: 'Usage history', run: () => run.openUsageHistory() }] : []),
    { id: 'side-tabs', group: 'Actions', label: s.sideTabs ? 'Agents in title bar' : 'Agents in sidebar', run: () => run.toggleSideTabs() },
    { id: 'settings', group: 'Actions', label: 'Settings', icon: 'gear', hint: '⌘,', run: () => run.openSettings() },
    ...(s.board && cur ? [{ id: 'files', group: 'Actions' as const, label: 'Files', hint: '⌘E', run: () => run.openFiles() }] : []),
    ...(s.git && cur
      ? [
          { id: 'git', group: 'Actions' as const, label: 'Git', hint: '⌘G', run: () => run.openGit() },
          { id: 'git-pane', group: 'Actions' as const, label: 'Git side pane', hint: '⇧⌘G', run: () => run.toggleGitPane() },
        ]
      : []),
  ];
  return [...commands, ...agents, ...projects, ...actions];
}
