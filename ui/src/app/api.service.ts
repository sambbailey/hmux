import type { Job } from './mate/job';
import type { VoiceEvent } from './voice';
import { Injectable } from '@angular/core';
import { invoke } from '@tauri-apps/api/core';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import type { FilePlace } from './attach-images';
import type { FileDropEvent } from './drop';
import type { ResolvedTheme, ThemeId } from './theme';
import { ask, open } from '@tauri-apps/plugin-dialog';
import { Attached, PtyHandle, Transport, SimHandle } from './transport';
import { SimMsg } from './sim/sim-wire';
import { TauriTransport } from './transport-tauri';

/**
 * `claude` runs Claude Code in a terminal; `shell` is a plain login shell
 * (Terminal); `acp` is hmux's own "Claude" tab (chat view, no terminal).
 */
export type AgentKind = 'claude' | 'shell' | 'acp';
/** What the + menu can create: `codex`, `grok` and `local` are `acp` tabs running that agent. */
export type NewAgentKind = AgentKind | 'codex' | 'grok' | 'local';

/** A saved project command (`.hmux/commands.json`, Zed's `.zed/tasks.json` or VS Code's `.vscode/tasks.json`). */
export interface ProjectCommandDto {
  name: string;
  line: string;
  cwd?: string;
  env: [string, string][];
  source: 'hmux' | 'zed' | 'vscode';
}
/** A project's commands and the files that failed to parse (`<file>: <error>`). */
export interface CommandsDto {
  commands: ProjectCommandDto[];
  errors: string[];
}

/** The end of a saved command's run. `code` is 128 + the signal's number when a signal ended it. */
export interface RunEnd {
  code: number;
  tookMs: number;
}

/** An app's Mac: its install id and computer name. */
export interface RunOn {
  appId: string;
  name: string;
}
/** A ticket's checks while they wait for a turn or run. An older remote sends none. */
export interface ChecksDto {
  /** `disk`: waiting for disk space, before taking a turn. */
  state: 'waiting' | 'running' | 'disk';
  /** Who has the turn a waiting check waits for, when known. */
  holder?: string;
  /** When the wait, or the run, began (Unix ms). */
  sinceMs: number;
}

export interface AgentDto {
  checks?: ChecksDto;
  id: string;
  name: string;
  status: string;
  /** Absent (older state) means `claude`. */
  kind?: AgentKind;
  /** The saved project command this Terminal tab runs; it gets a Restart button. */
  runName?: string;
  /** How that command's latest run ended; absent while it runs or when it was stopped from hmux. */
  runEnd?: RunEnd;
  /** The saved server this Terminal tab is on, and ssh's exit code once its shell ended (255: the connection was lost). */
  server?: { id: string; exit?: number };
  /** Unix ms of the last status change; drives the running timer. */
  statusChangedMs?: number;
  /** A Terminal agent is running Claude Code right now (see `effectiveKind`). */
  claudeActive?: boolean;
  /** Last model the agent's Claude Code reported ("Opus 5.5"); absent when unknown. */
  model?: string | null;
  /** Its full id (`claude-opus-5-5`). */
  modelId?: string | null;
  /**
   * The model the user chose (alias or id, as sent to `/model`); absent or
   * null = Claude Code's default. The reported `model` can't tell.
   */
  modelChoice?: string | null;
  /** Name of the agent that opened this tab with `hmux term new`. */
  createdBy?: string | null;
  /** The agent this terminal is linked to. */
  link?: TermLinkDto;
  /** Last effort level Claude Code reported (`low` … `max`); absent = none yet. */
  effort?: string | null;
  /** Context window used, whole percent, as last reported; absent = unknown. */
  contextPct?: number | null;
  /** Agent-team teammates of this (lead) agent; absent when no team runs. */
  teammates?: TeammateDto[];
  /** Background subagents of this agent (running first); absent when none. */
  subagents?: SubagentDto[];
  /** A remote's Claude tab whose Claude runs on the Mac of the app that made it. */
  runOn?: RunOn;
  /** Which ACP agent a chat tab runs; absent for terminal tabs. */
  acpAgent?: 'claude' | 'codex' | 'grok' | 'local';
  /** A Local tab's Ollama model and mode (`ask` or `full`). */
  acpModel?: string | null;
  acpMode?: string | null;
  /** A chat tab's conversation is stored, so opening it loads one; absent from an older runtime. */
  stored?: boolean;
  /** The Claude tab this agent is an hmux-owned subagent of. */
  parentId?: string;
  /** The ticket agent's tab this ticket reviewer is attached to (not a subagent). */
  reviewOf?: string;
  /** The ticket (`T-12`, `T-12.1`) this tab was made to work on; absent for the owner's own chats and from an older runtime. */
  ticketOf?: string;
  /** The ticket (`T-12`) this tab is the planning chat of; never a tab in the strip. */
  planOf?: string;
  /** Mid-turn, waiting for the plan's usage limit to lift then (Unix seconds). */
  limitedUntil?: number;
  /** An agent-team teammate of a Claude tab. */
  teammate?: boolean;
  /** The job the lead or the owner gave it; else its name tells. */
  job?: Job;
  /** The teammate's character (`mate/looks.ts`); without one its name tells. */
  look?: string;
}
/** A background subagent, shown as a quiet chip in its lead's tray. */
export interface SubagentDto {
  id: string;
  agentType: string;
  /** Claude's short description of the job. */
  label?: string | null;
  startedMs: number;
  running: boolean;
  /** Not running only because it went silent: it may still be at work. */
  silent?: boolean;
  /** Its permission prompt is the one its lead last waited on. */
  needsYou?: boolean;
  lastTool?: string | null;
  lastMessage?: string | null;
}
/** One piece of a subagent transcript; a call and its result are separate blocks. */
export type TranscriptBlock =
  | { kind: 'prompt'; text: string }
  | { kind: 'thinking'; text: string }
  | { kind: 'text'; text: string }
  /** What the lead of a Claude tab was told about its subagents (muted line). */
  | { kind: 'note'; text: string }
  | { kind: 'tool_use'; id: string; name: string; arg: string; ts_ms: number | null }
  | { kind: 'tool_result'; tool_use_id: string; is_error: boolean; summary: string; text: string; ts_ms: number | null };
/** A block of a Claude (ACP) tab's conversation; `parent` is set inside a subagent's work. */
/** What a Write or Edit did to a file; `old_text` null = a new file. */
export interface FileDiffDto {
  path: string;
  old_text: string | null;
  new_text: string;
}
export type ChatBlock = TranscriptBlock & { parent?: string; diff?: FileDiffDto };
/** One option on a Claude tab's permission card. */
export interface PermissionOption {
  id: string;
  label: string;
  /** `allow_once`, `allow_always`, `reject_once`, `reject_always`. */
  kind: string;
}
/** One choice of a question card's single- or multi-select field. */
export interface QuestionOption {
  value: string;
  title: string;
  description?: string | null;
  /** Shown in a monospace block when the option is focused or picked. */
  preview?: string | null;
}
/** One field of a question card (Claude's AskUserQuestion, or a simple MCP form). */
export type QuestionField = { key: string; title?: string | null; description?: string | null } & (
  | { kind: 'single'; options: QuestionOption[] }
  | { kind: 'multi'; options: QuestionOption[] }
  | { kind: 'text' }
);
/** What a question card answers with: only the fields the owner filled. */
export type QuestionContent = Record<string, string | string[]>;
/** Where a Claude (ACP) tab is. */
export type AcpTabState =
  | { type: 'not_started' }
  | { type: 'starting' }
  | { type: 'ready' }
  | { type: 'running' }
  | { type: 'permission'; request_id: string; title: string; options: PermissionOption[] }
  | { type: 'question'; request_id: string; message: string; fields: QuestionField[] }
  | { type: 'not_logged_in' }
  | { type: 'claude_not_installed' }
  | { type: 'codex_not_installed' }
  | { type: 'grok_not_installed' }
  | { type: 'open_code_not_installed' }
  | { type: 'crashed'; stderr_tail: string }
  /** A remote's tab whose Mac is not connected; the next message starts it again. */
  | { type: 'waiting_for_app'; name: string };
export interface AcpBlocksPage {
  blocks: ChatBlock[];
  /** Ask from here next time. */
  next: number;
}
export interface AcpBlocksEvent {
  agentId: string;
  /** Blocks from this index on were added or changed. */
  from: number;
}
export interface AcpStateEvent {
  agentId: string;
  state: AcpTabState;
}
/** A slash command a Claude tab's adapter advertises. */
export interface AcpCommand {
  name: string;
  description: string;
  /** What the command takes after its name, if anything. */
  hint: string | null;
}
export interface AcpCommandsEvent {
  agentId: string;
  commands: AcpCommand[];
}
/** One choice of a session config option. */
export interface AcpConfigChoice {
  value: string;
  name: string;
}
/** A session config option of a Claude tab (model: category "model", effort: "thought_level", permission mode: "mode"). */
export interface AcpConfigOption {
  id: string;
  name: string;
  category: string | null;
  current: string;
  options: AcpConfigChoice[];
}
export interface AcpConfigEvent {
  agentId: string;
  options: AcpConfigOption[];
}
export interface AcpConfigErrorEvent {
  agentId: string;
  message: string;
}
/** A message typed while Claude was busy; sent when the turn ends. */
export interface AcpQueued {
  id: number;
  text: string;
  /** Attached files (absolute paths). */
  files: string[];
  /** Already in Claude Code's queue: Claude takes it in at its next step; can't be edited or removed. */
  sent?: boolean;
  /** Why another agent's message has not gone in yet. */
  why?: string;
}
export interface AcpQueueEvent {
  agentId: string;
  queue: AcpQueued[];
}
/** One of a Claude tab's hmux-owned subagents, with the agent the tab strip draws. */
export interface AcpSubagentDto {
  id: string;
  name: string;
  state: AcpTabState;
  /** Starting or working on a turn. */
  running: boolean;
  /** A permission card is open. */
  needsYou: boolean;
  /** You typed to it, so it stays open when it finishes. */
  ownerTouched: boolean;
  /** A long-lived team member rather than a one-task subagent. */
  teammate: boolean;
  /** A teammate that has ended: a chip until it starts again. */
  ended: boolean;
  /** Finished and stopped by hmux: kept (the lead can resume it) but not shown as a chip. */
  tidied: boolean;
  /** The branch of its own worktree, when it has one. */
  worktreeBranch: string | null;
  agent: AgentDto;
}
/** One task on a Claude team's shared list. */
export interface TeamTaskDto {
  id: number;
  title: string;
  detail: string | null;
  status: 'open' | 'claimed' | 'done';
  owner: string | null;
  note: string | null;
}
/** A Claude tab's set or state of subagents changed; ask again with `acpSubagents`. */
export interface AcpSubagentsEvent {
  agentId: string;
}
/** A shell command Claude left running in the background of a Claude tab. */
export interface BgTaskDto {
  id: string;
  /** The Bash call that started it. */
  toolCallId: string;
  command: string;
  description: string | null;
  outputPath: string;
  /** `done`: it ended by itself (or Claude ended it); `failed`: it ended with a
   * non-zero exit code; `stopped`: you stopped it. */
  state: 'running' | 'done' | 'failed' | 'stopped';
  startedMs: number;
  endedMs: number | null;
  /** Its exit code, when Claude Code wrote one at the end of its output. */
  exitCode: number | null;
  /** Transcript length when it ended: its end row goes before that block. */
  endAt: number | null;
  /** You asked hmux to stop it. */
  stopping: boolean;
}
/** Output of a background task from a byte offset. */
export interface BgOutputDto {
  text: string;
  offset: number;
  /** Earlier output was left out (a long log is read from its end). */
  skipped: boolean;
}
/** The Claude Code login the app sees (from `claude auth status`). */
export interface AuthStatus {
  loggedIn: boolean;
  email: string | null;
  orgName: string | null;
  plan: string | null;
}
/** `done` = logged in from the app; `needs_terminal` = finish the login in a terminal tab. */
export type LoginOutcome = { type: 'done' } | { type: 'needs_terminal' };
/** What one read of a transcript saw (the panel sums them). */
export interface TranscriptStats {
  first_ts_ms: number | null;
  last_ts_ms: number | null;
  out_tokens: number;
  tool_count: number;
}
/** A slice of a subagent's transcript (read-only). */
export interface TranscriptChunk {
  blocks: TranscriptBlock[];
  stats: TranscriptStats;
  /** Byte offset to pass to the next call. */
  offset: number;
}
export interface SubagentsEvent {
  agentId: string;
  subagents: SubagentDto[];
}
/** A teammate: another pane of the lead's tmux session. */
export interface TeammateDto {
  /** tmux pane id (`%1`). */
  paneId: string;
  name: string;
  /** Claude's member colour ("blue", "green", …). */
  color?: string | null;
  /** `running` or `idle`. */
  status: string;
  /** Finished its work and not active since. */
  done: boolean;
}
export interface TeammatesEvent {
  agentId: string;
  teammates: TeammateDto[];
}
/** A split group's layout: leaves are agents; a split divides its area between `a` and `b` (`ratio` is `a`'s share). */
export type LayoutNode =
  | { type: 'leaf'; agentId: string }
  | { type: 'split'; dir: 'row' | 'col'; ratio: number; a: LayoutNode; b: LayoutNode };
/** A set of agent tabs shown side by side in one workspace. */
export interface GroupDto {
  id: string;
  tree: LayoutNode;
}
/** A simulator tab as the store keeps it. */
export interface SimTab {
  id: string;
  udid: string;
  name: string;
}
/** A simulator tab in the strip. */
export interface SimTabDto extends SimTab {
  kind: 'simulator';
}
/** Anything with a tab of its own in the strip that can be split with another. */
export type TabDto = AgentDto | SimTabDto;
export function isSim(t: TabDto): t is SimTabDto {
  return t.kind === 'simulator';
}

/** The agent a terminal is linked to: it can see it and type in it. */
export interface TermLinkDto {
  agentId: string;
  /** The agent's present name. */
  name: string;
  /** The owner types, the agent only watches. */
  guide: boolean;
  /** The agent opened it. */
  opened: boolean;
}

/** A linked terminal that somebody holds, or that asks for a password. */
export interface TermUse {
  termId: string;
  by: 'agent' | 'owner' | null;
  /** The linked agent. */
  agentId: string;
  name: string;
  /** It asks for a password, which only the owner may type. */
  secret: boolean;
}

/** Who holds a simulator. */
export interface SimUser {
  by: 'agent' | 'owner';
  agentId: string;
  name: string;
}

/** An agent's tap or swipe: 0 to 1 of the picture as shown. */
export interface SimTouchDto {
  udid: string;
  from: { x: number; y: number };
  to: { x: number; y: number } | null;
}

/** One installed simulator. */
export interface SimDeviceDto {
  udid: string;
  name: string;
  /** "iOS 26.5" */
  os: string;
  tablet: boolean;
  state: 'off' | 'starting' | 'on' | 'stopping';
  /** Whether it answers taps; null until known. */
  touch: 'works' | 'dead' | null;
  bootError: string | null;
  /** Who holds it; for the owner, the agent it was taken from. Absent from an older runtime. */
  user?: SimUser | null;
}
export interface SimListDto {
  available: boolean;
  /** Why there are none. */
  reason: string | null;
  devices: SimDeviceDto[];
}
export interface SimRef {
  udid: string;
  name: string;
}
/** Which simulators a workspace offers, and which opens first. */
export interface SimChoice {
  /** Empty: all of them. */
  allowed: SimRef[];
  /** Null: the one used last. */
  first: string | null;
  lastUsed: string | null;
}
/** A Mac workspace's link to the same project on a remote. */
export interface WorkspaceLinkDto {
  remoteId: string;
  remoteName: string;
  remoteWorkspaceId: string;
  remotePath: string;
  autoBringIn: boolean;
  pushAfter: boolean;
  /** Tickets the owner makes are made on the remote. */
  newOnRemote?: boolean;
  /** This Mac's board settings are copied to the remote. */
  shareSettings?: boolean;
  /** The remote's ticket counter has made its jump. */
  numbered?: boolean;
  /** A tip the owner undid: not brought in by itself again. */
  skipTip?: string | null;
}
/** A remote this Mac workspace was unlinked from, kept until the Mac has finished the
 *  ticket moves the unlink cut off. */
export interface UnlinkedPairDto {
  remoteId: string;
  remoteName: string;
  remoteWorkspaceId: string;
}
export interface WorkspaceDto {
  id: string;
  name: string;
  path: string;
  agents: AgentDto[];
  /** The agent to show: remembered, else first, else none. Never stale. */
  lastAgentId?: string | null;
  /** The built-in Home workspace at ~: always first, can't be renamed or removed. */
  isHome?: boolean;
  /** Split groups: agent tabs shown side by side. */
  groups: GroupDto[];
  /** The remote this workspace lives on; absent for this machine. */
  connectionId?: string;
  /** Inside a git repo: gets the board and git panel. A plain folder runs agents only. */
  isRepo?: boolean;
  /** False: the owner has not trusted the folder, so hmux runs no git there and the board and
   *  git are off. Absent (an older remote): trusted. */
  trusted?: boolean;
  /** Kept at the top of the workspace menu. */
  favorite?: boolean;
  /** Simulator tabs; absent from an older runtime. */
  sims?: SimTab[];
  simChoice?: SimChoice;
  link?: WorkspaceLinkDto;
  /** Remotes unlinked while a ticket move may be cut off there. */
  unlinked?: UnlinkedPairDto[];
}
export interface FsEntryDto {
  name: string;
  isRepo: boolean;
}
export interface FsListingDto {
  path: string;
  parent: string | null;
  entries: FsEntryDto[];
}
/** A banner a remote's daemon raised; this machine shows it. */
export interface RemoteBannerEvent {
  agentId: string;
  title: string;
  body: string;
  sound: boolean;
  /** Which sound; absent: the one for agents. */
  tone?: 'command';
  ticket?: { workspaceId: string; ticketId: number } | null;
}
export interface StateDto {
  workspaces: WorkspaceDto[];
  /** An existing workspace, or none only when there are no workspaces. */
  selectedWorkspaceId?: string | null;
  /** Every working agent's heat; absent from an older runtime. */
  heats?: HeatDto[];
  /** The last save met a full disk: changes are only in memory. Absent when saved. */
  unsaved?: boolean;
}
/** Heard from just now; silent a while (thinking, a long command); silent for minutes. */
export type Heat = 'active' | 'slow' | 'quiet';
export interface HeatDto {
  agentId: string;
  /** A terminal tab's subagent; null is the agent itself. */
  sub: string | null;
  /** Null: no longer working. */
  heat: Heat | null;
  silentMs: number;
}
/** The connection hmux keeps to a saved server. */
export type ServerState =
  | { kind: 'idle' | 'connecting' | 'connected' | 'signIn' }
  | { kind: 'hostKeyChanged' | 'offline'; message: string };
/** `afterFirstUse`: only once a shell was opened there. */
export type StayConnected = 'always' | 'afterFirstUse';
export interface SavedServer {
  id: string;
  name: string;
  host: string;
  user?: string;
  /** Where its shells start; absent: the home folder. */
  folder?: string;
  stayConnected: StayConnected;
}
export interface ServerDto extends SavedServer {
  state: ServerState;
  /** Shells running there, in every workspace. */
  openTabs: number;
}
export interface ServersDto {
  servers: ServerDto[];
  /** Hosts of the ssh config that are not saved yet. */
  available: string[];
}
export interface ServerInput {
  name: string;
  /** `user@host`, `host` or an ssh alias. */
  address: string;
  folder?: string;
  stayConnected: StayConnected;
}
/** What a working subagent did last, for the list its lead's burners open. */
export interface ActivityRow {
  id: string;
  silentMs: number;
  lastAction: string | null;
}
export interface WorkspaceIdEvent {
  workspaceId: string;
}
export interface AgentStatusEvent {
  agentId: string;
  status: string;
  /** Absent (older backend) leaves the agent's flag unchanged. */
  claudeActive?: boolean;
  /** How the tab's saved command ended, once it has. */
  runEnd?: RunEnd;
  /** How its shell on a saved server ended, once it has. */
  serverExit?: number;
}
/** An in-app alert for an agent that finished or needs you, or a command that ended (`agent-toast`). */
export interface AgentToastEvent {
  /**
   * The tab it is about. Absent: nothing to open (a ticket with no agent run);
   * recorded in the notification center only.
   */
  agentId?: string;
  title: string;
  body: string;
  /** `failed`: a command that ended with an error. */
  kind: 'needs-you' | 'done' | 'failed';
  /** hmux plays the alert sound with it (Settings → Play sound). */
  sound: boolean;
  /**
   * false: only record it in the notification center (a macOS banner showed
   * instead, or banners are off). Absent (older backend) shows a toast.
   */
  toast?: boolean;
  /** A ticket alert: a click opens this ticket's drawer on its project's board. */
  ticket?: TicketRef;
}
/** A board ticket in a project. */
export interface TicketRef {
  workspaceId: string;
  ticketId: number;
}
/** `open-ticket`: a ticket banner was clicked. */
export type OpenTicketEvent = TicketRef;
export interface AgentIdEvent {
  agentId: string;
}
/** The agent's Claude Code reported a different model (`agent-model`). */
export interface AgentModelEvent {
  agentId: string;
  model: string | null;
  modelId: string | null;
  /** Absent (older backend) leaves the agent's choice unchanged. */
  modelChoice?: string | null;
  /** Absent (older backend) leaves the agent's level unchanged. */
  effort?: string | null;
  /** Absent (older backend) leaves the readout unchanged; null clears it. */
  contextPct?: number | null;
}
export interface AgentUpdatedEvent {
  agentId: string;
  name: string;
}

/** An agent Settings › Agents lists; `claude` covers the Claude and Claude Code tabs. */
export type AgentId = 'claude' | 'codex' | 'grok' | 'local';
/** What Settings › Agents shows for one agent (`agents_setup`, `agents-setup-changed`). */
export interface AgentSetupDto {
  id: AgentId;
  /** Offered for new tabs. */
  added: boolean;
  /** `found`: on this Mac but not added. */
  state: 'not_found' | 'found' | 'too_old' | 'signed_out' | 'ready' | 'installing' | 'failed' | 'needs_ollama' | 'ollama_stopped' | 'no_model';
  /** Local works, but Ollama gave its model only this many tokens. */
  lowContext?: number;
  /** `too_old`: where the old one is. */
  path?: string;
  /** `failed`: why, and the installer's last lines. */
  message?: string;
  output?: string;
}

export type AlertSound = 'pop' | 'knock' | 'system';

/** This machine's number of full test runs at once (`HMUX_FULL_RUNS` in machine.conf). */
export interface FullRunsDto {
  runs: number;
  max: number;
  /** Set by `HMUX_FULL_RUNS` in hmux's environment, which wins over the file. */
  fromEnv: boolean;
  /** Why the number in use is not the one asked for. */
  note: string | null;
}

export interface SettingsDto {
  /** Extra flags appended to `claude` for new and restarted agents. */
  claudeArgs: string;
  banners: boolean;
  sound: boolean;
  /** Which sound alerts play: hmux's own Pop or Knock, or the macOS ones. Absent (an older remote): Pop. */
  alertSound?: AlertSound;
  fontSize: number;
  /** hmux's own Claude Code statusline is installed (prod only; off by default). */
  hmuxStatusline: boolean;
  /** Install the Claude skill that teaches `hmux term …` (prod only). */
  hmuxSkill: boolean;
  /** `opus` / `sonnet` / `haiku` for new agents (`--model`); absent or null = Claude Code's default. */
  defaultModel?: string | null;
  /** Show the plan-usage meter in the title bar; off also stops usage polling. */
  usageMeter: boolean;
  /** Keep checking plan usage while hmux is in the background (every 5 min). */
  usageBackground: boolean;
  /** Foreground usage check interval in minutes: 1, 2 or 5. */
  usagePollMins: number;
  /** Show agent-team teammates as tabs (launches Claude in tmux teammate mode). */
  agentTeams: boolean;
  /** Where subagents and teammates work: the project folder, the lead's choice, or each its own worktree. */
  agentFolders: 'same' | 'lead' | 'always';
  /** Permission mode Claude tabs start in (the last one picked in a tab's footer); `default` = Manual. */
  claudeMode?: string;
  /** Model new Codex tabs start on; absent or null = Auto (what Codex's own config says). */
  codexModel?: string | null;
  /** Mode new Codex tabs start in: `read-only`, `workspace-write`, `agent` or `agent-full-access`. */
  codexMode?: string;
  /** Model new Grok Build tabs start on; absent or null = Auto (what Grok's own config says). */
  grokModel?: string | null;
  /** What Grok Build tabs run without asking: `manual`, `auto` or `always-approve`. */
  grokMode?: string;
  /** Model new Local tabs start on; absent or null = the first one Ollama lists. */
  localModel?: string | null;
  /** Mode new Local tabs start in: `ask` or `full`. */
  localMode?: string;
  /** The agents offered for new tabs. Absent (an older build, or not filled yet) = all. Saving settings never changes it. */
  agents?: string[];
  /** The effort last picked in a Claude tab. */
  claudeEffort?: string;
  /** Compact a Claude tab's conversation by itself when its context reaches the threshold. */
  autoCompact?: boolean;
  /** Percent of the context window, 50–95. */
  autoCompactThreshold?: number;
  /** Tokens Claude tabs measure context against: 200k, 400k or 1M; absent or null = Auto (the window Claude Code compacts in). */
  contextWindow?: number | null;
  /** Claude tabs load your Claude Code settings, plugins, skills, hooks and CLAUDE.md, and start with its model, effort and mode. */
  useDefaultSettings?: boolean;
  /** Hold off the Mac's sleep while agents work; absent = on. */
  keepAwake?: boolean;
  /** With `keepAwake`: as long as hmux is open, agents working or not. */
  keepAwakeAlways?: boolean;
  /** Offer iOS simulators and show their tabs; absent = on. */
  showSimulators?: boolean;
  /** With `showSimulators`: Claude may open them too; absent = on. */
  agentSimulators?: boolean;
  /** New chats are told to queue whole test suites with `hmux full-run`; absent = on. */
  queueFullRuns?: boolean;
  /** Agents may use the terminals linked to them; absent = on. */
  agentTerminals?: boolean;
  /** UI theme; `system` follows macOS between `themeDark` and `themeLight`. */
  theme: ThemeId;
  /** The dark theme System uses (default `dark`). */
  themeDark?: ResolvedTheme;
  /** The light theme System uses (default `light`). */
  themeLight?: ResolvedTheme;
}
/** A model the user's Claude Code offers (its `/model` list). */
export interface ClaudeModelDto {
  /** What `/model` / `--model` get: an alias (`opus`) or a full id. */
  value: string;
  name: string;
  description?: string;
}
/** A model on this Mac that chats and uses tools (`local_models`). */
export interface LocalModelDto {
  id: string;
  name: string;
  /** Bytes on disk. */
  size: number;
  vision: boolean;
  thinking: boolean;
}
/** A model a new Codex or Grok Build tab offers. */
export interface HarnessModelDto {
  id: string;
  name: string;
}
/** One Claude plan rate-limit window. */
export interface UsageWindowDto {
  /** Percent used, 0–100. */
  pct: number;
  /** Unix seconds when the window resets, if known. */
  resetsAt: number | null;
}
/** Where a usage observation came from. */
export type UsageSource = 'statusline' | 'claude_code' | 'claude_tab' | 'desktop';
/** Usage poll state for the card (`get_usage_status`, `usage-status`). */
export interface UsageStatusDto {
  /** Unix ms of the next check if nothing changes. */
  nextCheckMs: number | null;
  /** The last check failed; waiting before retrying. */
  backingOff: boolean;
}
/** CPU share of the whole machine (null until there are two readings) and memory. */
export interface MachineLoadDto {
  cpuPct: number | null;
  memBytes: number;
}
/** A running simulator with all that runs in it. */
export interface MachineSimDto extends MachineLoadDto {
  udid: string;
  name: string;
}
/** How busy this machine is (`machine_stats`). Optional: an older server does not send it. */
export interface MachineStatsDto {
  cpuPct: number | null;
  cores: number;
  memUsedBytes: number;
  memTotalBytes: number;
  /** What macOS says about memory; high use alone is normal. */
  pressure: 'normal' | 'warn' | 'critical';
  /** The lists are by CPU, busiest first, instead of by memory. */
  byCpu?: boolean;
  /** Each with its simulators counted in. */
  tabs: (MachineLoadDto & { agentId: string; name: string; sims?: MachineSimDto[] })[];
  /** Simulators no tab is known to run. */
  sims?: MachineSimDto[];
  /** What draws the simulators' screens, for all of them. */
  simRendering?: MachineLoadDto | null;
  hmux: MachineLoadDto;
  other: MachineLoadDto;
  /** The biggest programs in `other`. */
  top?: (MachineLoadDto & { name: string })[];
}
/** A newer hmux ready to install (`update_available`, `update-available`). */
export interface UpdateDto {
  version: string;
}
export type GitFileStatus = 'modified' | 'added' | 'deleted' | 'renamed' | 'untracked' | 'conflicted';
export interface GitFileDto {
  path: string;
  dir: string;
  name: string;
  status: GitFileStatus;
  /** Lines added/removed; null for untracked and binary files. */
  added: number | null;
  removed: number | null;
  tracked: boolean;
  origPath: string | null;
}
/** Main-checkout git state (`git_status`); null when not a repo. */
export interface GitStatusDto {
  branch: string;
  detached: boolean;
  upstream: string | null;
  /** What ahead/behind were measured against (upstream, else default branch). */
  base: string | null;
  ahead: number;
  behind: number;
  files: GitFileDto[];
}
/** A commit in the Git view's all-branches graph (`git_graph`). */
export interface GraphCommitDto {
  hash: string;
  short: string;
  parents: string[];
  subject: string;
  author: string;
  timeSecs: number;
  /** Branch names (`master`, `origin/master`) pointing here. */
  refs: string[];
  tags: string[];
  /** HEAD points here. */
  head: boolean;
}
/** One branch's outcome in a batch delete. */
export interface BranchDeleteResult {
  name: string;
  hash: string | null;
  error: string | null;
}

/** What merging `source` into the checked-out branch would do. */
export interface MergePreviewDto {
  source: string;
  target: string;
  commits: number;
  fastForward: boolean;
}
export interface MergeResultDto {
  /** Conflicted files; empty when the merge completed. */
  conflicts: string[];
}

export interface BranchDto {
  name: string;
  hash: string;
  remote: boolean;
  current: boolean;
  upstream: string | null;
  /** Local: against the default branch (the default branch: against its upstream). */
  ahead: number;
  behind: number;
  timeSecs: number;
}
export interface TagDto {
  name: string;
  hash: string;
  timeSecs: number;
}
export interface StashDto {
  /** `stash@{n}`. */
  name: string;
  /** The stash commit; `gitCommitFiles` shows its diff. */
  hash: string;
  message: string;
  branch: string;
  timeSecs: number;
}

export interface GraphDto {
  defaultBranch: string | null;
  /** Newest first, children before parents. */
  commits: GraphCommitDto[];
  /** More history exists past the limit. */
  more: boolean;
  branches: BranchDto[];
  tags: TagDto[];
}
/** The branch's newest commit (`git_last_commit`), for Undo. */
export interface LastCommitDto {
  hash: string;
  short: string;
  subject: string;
  message: string;
  timeSecs: number;
  pushed: boolean;
  /** Sent to a linked remote: can't be undone or amended. */
  sent?: boolean;
  merge: boolean;
  undoable: boolean;
}
export interface UndoDto {
  message: string;
  paths: string[];
}
export interface GitCommitDto {
  hash: string;
  short: string;
  subject: string;
  author: string;
  timeSecs: number;
}
export interface GitLogDto {
  commits: GitCommitDto[];
  total: number;
}
export interface GitFileDiffDto {
  oldText: string | null;
  newText: string | null;
  binary: boolean;
  tooLarge: boolean;
}
/** One entry of a project folder (`files_list`). */
export interface FileEntryDto {
  name: string;
  dir: boolean;
  /** Matched by .gitignore (shown dimmed). */
  ignored: boolean;
}
/** A row of a chat tab's `@` list (`files_search`). */
export interface FoundFileDto {
  /** Absolute; a folder's ends in `/`. */
  path: string;
  /** Its last part; a folder's ends in `/`. */
  name: string;
  dir: boolean;
  /** The folder it is in, as typed after `@` ('' at the top). */
  detail: string;
}
/** A project file (`file_read`): text is null for binary or too-large files. */
export interface FileTextDto {
  text: string | null;
  binary: boolean;
  tooLarge: boolean;
  /** Bytes on disk. */
  size: number;
  /** Changes whenever the file on disk does. */
  version: string;
}
/** `file_write`: conflict means the file changed on disk since the edit began; nothing was written. */
export interface FileWriteDto {
  conflict: boolean;
  version: string | null;
}
export interface GitPushResult {
  pushed: number;
  upstream: string;
}

/** Claude plan usage (`get_usage`, `usage-changed`). */
export interface UsageDto {
  fiveHour: UsageWindowDto | null;
  sevenDay: UsageWindowDto | null;
  /** Unix ms when it was observed. */
  observedMs: number;
  source: UsageSource;
}
/** One limit of a Codex or Grok Build account. */
export interface LimitWindowDto extends UsageWindowDto {
  /** How long the window is; null when the agent doesn't say. */
  minutes: number | null;
}
/** What a Codex or Grok Build account has left (`get_agent_limits`, `agent-limits-changed`). */
export interface AgentLimitsDto {
  agent: 'codex' | 'grok';
  plan: string | null;
  /** Shortest first; never empty. */
  windows: LimitWindowDto[];
  /** Unix ms when it was observed. */
  observedMs: number;
}
/** One reading on a week's curve. */
export interface UsagePointDto {
  tMs: number;
  pct: number;
}
/** One local day of a week (clipped to it); `burn: null` = no data. */
export interface DayBurnDto {
  startMs: number;
  endMs: number;
  burn: number | null;
}
/** One 7-day usage window. */
export interface UsageWeekDto {
  startMs: number;
  endMs: number;
  points: UsagePointDto[];
  days: DayBurnDto[];
}
export type UsageVerdictDto =
  | { kind: 'notEnoughData' }
  | { kind: 'onPace'; projectedPct: number; resetsAtMs: number }
  /** Early in the 5-hour window: where past windows would take it. */
  | { kind: 'usual'; projectedPct: number; resetsAtMs: number }
  | { kind: 'hitsLimit'; atMs: number; resetsAtMs: number }
  | { kind: 'reached'; resetsAtMs: number };
/** Usage history view model (`get_usage_history`). */
export interface UsageHistoryDto {
  nowMs: number;
  /** False when history is off (meter off or db unavailable). */
  recording: boolean;
  recordingSinceMs: number | null;
  thisWeek: UsageWeekDto | null;
  lastWeek: UsageWeekDto | null;
  verdict: UsageVerdictDto;
  /** The same for the 5-hour window, at the pace of the last hour (absent from an older runtime). */
  sessionVerdict?: UsageVerdictDto;
  fiveHourPct: number | null;
}
export interface HooksStatus {
  installed: boolean;
  settingsPath: string | null;
  /** Dev build: uses prod's installed hooks and never reinstalls them. */
  devBuild?: boolean;
}
/** Ticket board (backend `tickets/commands.rs`). `state` is `backlog|in_progress|blocked|review|done`. */
export type TicketState = 'backlog' | 'in_progress' | 'blocked' | 'review' | 'done';
/** One step of a ticket's plan (backend `tickets::PlanStep`). */
export interface PlanStepDto {
  /** 1-based, numbered across the whole plan. */
  n: number;
  title: string;
  /** Project-relative paths the step touches. */
  files: string[];
  /** Subset of `files` the step creates. */
  newFiles: string[];
  change: string;
  check: string;
  /** Epics: the sub-task id this step belongs to. */
  sub: number | null;
  status: 'todo' | 'done' | 'changed';
  /** The agent's note on done / change. */
  note: string;
}
/** A building agent's open request to change step `n`, awaiting the owner. */
export interface PlanChangeDto {
  n: number;
  reason: string;
  after: PlanStepDto;
}
export type PlanStage = 'talk' | 'design' | 'plan' | 'approve' | 'approved';
export type AutoPlanState = 'queued' | 'planning' | 'asking' | 'ready' | 'failed';

/** The model a ticket starts on, sent while the owner can still change it. */
export interface ModelPickDto {
  tier: 'base' | 'stronger';
  /** Null when nobody has picked: it starts on the base model. */
  by: 'planner' | 'owner' | null;
  /** The planner's one line. */
  reason: string;
  /** The Advisor's base and escalation model ids. */
  base: string;
  stronger: string;
}

/** One thing a ticket starts after. */
export interface WaitDto {
  /** `T-5`, `T-18.1` or a branch's name. */
  label: string;
  /** Null for a branch. */
  ticketId: number | null;
  status: string;
  done: boolean;
  /** Why the owner is needed. */
  problem: string | null;
}

export interface TicketDto {
  /** Held while it moves between the two machines of a linked workspace. */
  moving?: { machine: string; out: boolean } | null;
  id: number;
  title: string;
  description: string;
  acceptance: string;
  state: TicketState;
  subStatus: string | null;
  position: number;
  blockedKind: string | null;
  blockedDetail: string | null;
  /** `T-n` when an agent working on ticket n created it; `review of T-n` when its reviewer raised it. */
  createdByLabel: string | null;
  proposed: boolean;
  /** The first ticket this one starts after. An older server sends only this. */
  startsAfter?: number | null;
  /** Something it starts after is unfinished; it is not auto-started meanwhile. */
  waiting?: boolean;
  /** Backlog only: everything it starts after. Absent from an older server. */
  waitsFor?: WaitDto[];
  progress: string | null;
  /** Branch lacks the base tip. Quiet: the board merges the base in on approve. */
  behindBase: boolean;
  /** Paths that conflict with the base branch; only these need the agent. */
  baseConflicts?: string[];
  /** Whether the agent was told to rebase: `queued` (not delivered yet) or `sent`. */
  rebaseStatus?: 'queued' | 'sent' | null;
  /** The run's base branch, set when there are conflicts. */
  baseBranch?: string | null;
  createdMs: number;
  updatedMs: number;
  agentId: string | null;
  branch: string | null;
  /** [files, additions, deletions]. */
  diffStat: [number, number, number] | null;
  checksFailing: boolean;
  /** Its checks wait for another ticket's to finish. */
  checksQueued?: boolean;
  checks?: ChecksDto;
  retries: number;
  /** Review only: why the last approve's merge failed. */
  lastError?: string | null;
  /** Done only: total ms spent in progress across all rounds; absent/null when none recorded. */
  activeMs?: number | null;
  /** Absolute paths of the owner's screenshots (at most 5), sent to the agent as images. */
  screenshots?: string[];
  /** Times the reviewer sent this run back to its agent. */
  reviewRound?: number;
  /** Send-backs the reviewer may make before the ticket waits for the owner. */
  reviewMaxRounds?: number;
  /** Review only: how the reviewer ended its last review. Absent while reviewing or when none ran. */
  reviewVerdict?: 'pass' | 'gave_up' | 'failed' | null;
  /** Where Proof stands; while Review or Done, how its last run ended. */
  proof?: ProofState | null;
  /** While proving: criteria shown so far, of how many the ticket lists. */
  proofProgress?: [number, number] | null;
  /** Review only: 1-based place in the reviewer queue while waiting for a free reviewer. */
  reviewQueuePosition?: number | null;
  /** Backlog only: held by the plan's usage limit until then (Unix seconds). */
  limitedUntil?: number | null;
  /** Backlog only: it would start by itself but for a low disk. */
  waitingForDisk?: boolean;
  /** `epic` tickets are split into sub-tasks and run by a lead; absent means `task`. */
  kind?: 'task' | 'epic';
  /** Sub-task only: the epic it belongs to. */
  parentId?: number | null;
  /** Epic only: its sub-tasks' ids, in order. */
  subtaskIds?: number[];
  /** Epic only: how many sub-tasks have merged into the epic branch. */
  subtasksMerged?: number;
  /** Sub-task only: 1-based place in its epic (`T-90.1`). */
  subtaskIndex?: number | null;
  /** The planner's design (markdown); empty before planning. */
  design: string;
  /** The planner's saved UI mock (an absolute path); null when there is none. */
  mockPath?: string | null;
  plan: PlanStepDto[];
  /** When the owner approved the plan; null until then. */
  planApprovedMs: number | null;
  /** The building agent's open request to change a step. */
  planChange: PlanChangeDto | null;
  planStage: PlanStage;
  /** Made by Plan it with Claude and not renamed yet: the title is a stopgap, shown as "Naming…". */
  naming?: boolean;
  /** Backlog only: where hmux's own planning stands; null or absent otherwise. */
  autoPlan?: AutoPlanState | null;
  /** Why the plan waits for the owner, while `autoPlan` is `ready`. */
  autoPlanWhy?: string | null;
  /** What the planner asked, while `autoPlan` is `asking`. */
  autoPlanQuestion?: string | null;
  /** Absent from an older remote; null once the ticket can't be changed. */
  modelPick?: ModelPickDto | null;
}
export interface BoardDto {
  isGit: boolean;
  columns: string[];
  tickets: TicketDto[];
  running: number;
  maxConcurrent: number;
}
export interface TicketRunDto {
  agentId: string;
  branch: string;
  worktreePath: string;
  baseSha: string;
  startedMs: number;
  endedMs: number | null;
  outcome: string | null;
  nudges: number;
  checkFailures: number;
  reviewedSha: string | null;
}
export interface TicketCheckDto {
  command: string;
  exitCode: number | null;
  timedOut: boolean;
  outputTail: string;
  startedMs: number;
  endedMs: number;
}
export interface TicketEventDto {
  id: number;
  ms: number;
  kind: string;
  payload: unknown;
}
/** One design a question offers. */
export interface AskOptionDto {
  name: string;
  line: string;
  /** A path inside the ticket's worktree. */
  picture: string;
}
/** The `ticket_ask` an agent is waiting on. */
export interface OpenAskDto {
  workspaceId: string;
  id: number;
  question: string;
  detail: string | null;
  file: string | null;
  approval: boolean;
  /** Absent from a server that predates options. */
  options?: AskOptionDto[];
  /** The label of why it must reach the owner. Absent from an older server. */
  mustAsk?: string | null;
  /** A planner's questions, for its card. Empty for a building agent's; absent from an older server. */
  plan?: PlanQuestionDto[];
}
/** One question of a planner's, with the answers to pick from (none: in the owner's own words). */
export interface PlanQuestionDto {
  question: string;
  detail: string;
  choices: { name: string; line: string }[];
}
export type StopKind =
  | 'question'
  | 'permission'
  | 'stopped'
  | 'tab_exited'
  | 'checks'
  | 'review_rounds'
  | 'reviewer_failed'
  | 'proof_rounds'
  | 'proof_failed'
  | 'proof_held'
  | 'merge_waiting'
  | 'merge_failed'
  | 'merger_result';
/** How a Proof run ended. */
export type ProofOutcome = 'proved' | 'partly' | 'nothing_to_run' | 'held' | 'failed';
/** Where Proof stands on a ticket. */
export type ProofState = 'queued' | 'proving' | 'gave_up' | ProofOutcome;
export type ProofResult = 'proved' | 'failed' | 'needs_mac' | 'needs_you';
export interface ProofCriterionDto {
  text: string;
  /** Read from the description: the ticket lists no criteria. */
  ownReading: boolean;
  result: ProofResult;
  saw: string;
  expected: string | null;
  /** The script's text. */
  script: string | null;
  keeps: boolean;
  shots: string[];
  output: string;
  lookedMs: number | null;
}
export interface ProofFindingDto {
  rule: 'layout' | 'styles' | 'tests' | 'functions';
  what: string;
  screen: string | null;
  shot: string | null;
  /** The base version has it too. */
  old: boolean;
}
export interface ProofViewDto {
  proofId: number;
  sha: string;
  startedMs: number;
  endedMs: number;
  round: number;
  maxRounds: number;
  outcome: ProofOutcome;
  reason: string | null;
  criteria: ProofCriterionDto[];
  findings: ProofFindingDto[];
  notes: string[];
}
/** Something only the owner or a Mac can tell, not yet looked at. */
export interface ProofCheckDto {
  proofId: number;
  index: number;
  ticketId: number;
  title: string;
  text: string;
  result: ProofResult;
  saw: string;
  endedMs: number;
  /** The ticket was deleted; what to check stays. */
  deleted: boolean;
}
export type BrowserStateDto =
  | { state: 'missing' | 'installing' | 'ready' }
  | { state: 'failed'; detail: string; command: string | null };
/** A merger agent's result on a ticket's conflict. */
export interface MergeViewDto {
  id: number;
  with: 'base' | 'local_edits';
  status: 'waiting_owner' | 'applied' | 'undone';
  level: number | null;
  report: string;
  files: { path: string; diff: string }[];
  waiting: boolean;
  canUndo: boolean;
  endedMs: number | null;
}
/** One time a ticket stopped. `closedMs` is null while it is still stopped. */
export interface StopDto {
  id: number;
  projectId: string;
  ticketId: number;
  title: string;
  /** The ticket was deleted; its history stays. */
  deleted: boolean;
  runId: number | null;
  kind: StopKind;
  level: number | null;
  reason: string;
  tries: number;
  agentId: string | null;
  chatMark: string | null;
  openedMs: number;
  closedMs: number | null;
  endedBy: 'owner' | 'agent' | 'hmux' | null;
  outcome: string | null;
}
export interface TicketDetailDto {
  ticket: TicketDto;
  run: TicketRunDto | null;
  checks: TicketCheckDto[];
  events: TicketEventDto[];
  /** The ticket's planning chat (agent id), if it was ever planned with Claude. */
  planAgent?: string | null;
}
export interface FileChangeDto {
  path: string;
  /** `A`, `M`, `D` or `R`. */
  status: string;
  old: string | null;
  new: string | null;
}
/** One commit on a ticket's branch (`ticket_commits`), newest first. */
export interface TicketCommitDto {
  hash: string;
  short: string;
  subject: string;
  timeSecs: number;
  files: number;
  additions: number;
  deletions: number;
}
export interface TicketCommitsDto {
  /** Short sha the run branched from; null when the ticket has no run. */
  baseShort: string | null;
  commits: TicketCommitDto[];
  /** [files, additions, deletions] not yet committed in the worktree; null when clean. */
  uncommitted: [number, number, number] | null;
}
export interface BoardConfigDto {
  /** Merged config, keyed by the config's own snake_case names. */
  effective: Record<string, unknown>;
  /** Keys set at this level (the rest are inherited). */
  overridden: string[];
  /** Which questions always come to the owner. Absent from an older server. */
  mustAskNote?: string;
}
/** Rejection payload of `board_config_set`. */
export interface BoardConfigErrors {
  errors: { key: string; message: string }[];
}
/** When a schedule runs: every n hours, or at a time on some days (1 = Monday). */
export type ScheduleDto = { every: 'hours'; n: number } | { every: 'days'; days: number[]; at: string };
/** What the user sets on a schedule. */
export interface TriggerInput {
  name: string;
  schedule: ScheduleDto;
  description: string;
  acceptance: string;
  enabled: boolean;
}
/** The last ticket a schedule made and where it stands. */
export interface TriggerLastDto {
  ticketId: number;
  label: string;
  result: 'waiting' | 'running' | 'needs_you' | 'review' | 'your_review' | 'merge_failed' | 'merged' | 'nothing_to_do';
  ms: number;
  reason: string | null;
}
export interface TriggerDto extends TriggerInput {
  id: number;
  nextRunMs: number | null;
  skippedMs: number | null;
  last: TriggerLastDto | null;
}
export interface TriggersDto {
  triggers: TriggerDto[];
  /** The host's IANA zone, or null when it can't name it. */
  timeZone: string | null;
  unattended: boolean;
  autoStart: boolean;
}
export interface BoardChangedEvent {
  workspaceId: string;
}
/** A null workspace: the global defaults changed. */
export interface BoardConfigChangedEvent {
  workspaceId: string | null;
}
export type BoardConfirmAction = 'start' | 'resume' | 'move' | 'send_back' | 'approve' | 'reset' | 'delete' | 'create' | 'update' | 'run';
/** A Claude chat tab's board action waiting for the owner's Allow. */
export interface BoardConfirmDto {
  id: number;
  agentId: string;
  workspaceId: string;
  /** 0 for a schedule, which `ticketLabel` then names. */
  ticketId: number;
  /** `T-18.1` for a sub-task; absent from an older remote. */
  ticketLabel?: string;
  ticketTitle: string;
  action: BoardConfirmAction;
  /** Move only: the target state. */
  to?: TicketState | null;
  /** Send back: the notes; resume: the note, if any; a schedule: what changes. */
  notes?: string | null;
  expiresMs: number;
}
export interface BoardConfirmsEvent {
  confirms: BoardConfirmDto[];
}
/** Compile-time build flavour (`hmux` vs `hmux Dev`). */
export type AppFlavor = 'prod' | 'dev' | 'qa';

/** A rule an agent suggested, waiting on a card. */
export interface RuleSuggestionDto {
  id: number;
  agentId: string;
  text: string;
}

/** The rules about the owner; `available: false` on a machine without the feature. */
export interface AboutYouDto {
  available: boolean;
  writable: boolean;
  enabled: boolean;
  max: number;
  rules: string[];
  suggestions: RuleSuggestionDto[];
}

type Unlisten = () => void;

@Injectable({ providedIn: 'root' })
export class HmuxApi {
  private readonly ptys = new Map<string, PtyHandle>();
  private readonly latestPty = new Map<string, PtyHandle>();

  /** The runtime this API talks to: the app's own unless made `over` a remote's. */
  protected t: Transport = new TauriTransport();

  static over(t: Transport): HmuxApi {
    const api = new HmuxApi();
    api.t = t;
    return api;
  }

  appVersion(): Promise<string> {
    return invoke<string>('app_version');
  }
  appFlavor(): Promise<AppFlavor> {
    return invoke<AppFlavor>('app_flavor');
  }
  getState(): Promise<StateDto> {
    return this.t.call<StateDto>('get_state');
  }
  /** The app's own runtime, plus remotes: refetch when a link comes back. */
  onResync(cb: () => void): Promise<Unlisten> {
    const sub = this.t.resync$.subscribe(() => cb());
    return Promise.resolve(() => sub.unsubscribe());
  }
  /** `connectionId` picks a remote to create it on; none is this machine. */
  createWorkspace(name: string, path: string, connectionId?: string): Promise<WorkspaceDto> {
    return this.t.call<WorkspaceDto>('create_workspace', connectionId ? { name, path, connectionId } : { name, path });
  }
  /** Select a workspace (persisted); the backend focuses its last agent. */
  selectWorkspace(workspaceId: string): Promise<void> {
    return this.t.call('select_workspace', { workspaceId });
  }
  renameWorkspace(workspaceId: string, name: string): Promise<WorkspaceDto> {
    return this.t.call<WorkspaceDto>('rename_workspace', { workspaceId, name });
  }
  /** Trust the workspace's folder: turns on git, the board and the project's own Claude settings. */
  trustWorkspace(workspaceId: string): Promise<WorkspaceDto> {
    return this.t.call<WorkspaceDto>('trust_workspace', { workspaceId });
  }
  setFavorite(workspaceId: string, favorite: boolean): Promise<void> {
    return this.t.call('set_favorite', { workspaceId, favorite });
  }
  reorderWorkspaces(ids: string[]): Promise<void> {
    return this.t.call('reorder_workspaces', { ids });
  }
  /** Replaces the workspace's split groups; the backend validates them. */
  setGroups(workspaceId: string, groups: GroupDto[]): Promise<void> {
    return this.t.call('set_groups', { workspaceId, groups });
  }
  listSimulators(): Promise<SimListDto> {
    return this.t.call('list_simulators');
  }
  onSimulatorsChanged(cb: (l: SimListDto) => void): Promise<Unlisten> {
    return this.on<SimListDto>('simulators-changed', cb);
  }
  /** Opens the device's tab, or finds it, and starts the device; without `udid`, the workspace's first. `besideId`: the tab it opens at the right of. */
  openSimulator(workspaceId: string, o: { udid?: string; besideId?: string } = {}): Promise<SimTab> {
    return this.t.call('open_simulator', { workspaceId, ...o });
  }
  switchSimulator(tabId: string, udid: string): Promise<void> {
    return this.t.call('switch_simulator', { tabId, udid });
  }
  /** Closes the tab; the device keeps running. */
  closeSimulator(tabId: string): Promise<void> {
    return this.t.call('close_simulator', { tabId });
  }
  bootSimulator(udid: string): Promise<void> {
    return this.t.call('boot_simulator', { udid });
  }
  shutdownSimulator(udid: string): Promise<void> {
    return this.t.call('shutdown_simulator', { udid });
  }
  takeOverSimulator(udid: string): Promise<void> {
    return this.t.call('take_over_simulator', { udid });
  }
  handBackSimulator(udid: string): Promise<void> {
    return this.t.call('hand_back_simulator', { udid });
  }
  /** Links the terminal, in Drive, and puts it beside the agent if it is in no split. */
  linkTerminal(terminalId: string, agentId: string): Promise<void> {
    return this.t.call('link_terminal', { terminalId, agentId });
  }
  unlinkTerminal(terminalId: string): Promise<void> {
    return this.t.call('unlink_terminal', { terminalId });
  }
  setTerminalGuide(terminalId: string, guide: boolean): Promise<void> {
    return this.t.call('set_terminal_guide', { terminalId, guide });
  }
  takeOverTerminal(terminalId: string): Promise<void> {
    return this.t.call('take_over_terminal', { terminalId });
  }
  handBackTerminal(terminalId: string): Promise<void> {
    return this.t.call('hand_back_terminal', { terminalId });
  }
  /** The question on its screen is not for a password. */
  terminalNotAPassword(terminalId: string): Promise<void> {
    return this.t.call('terminal_not_a_password', { terminalId });
  }
  /** Every machine's, or one remote's; fails on one from before linked terminals. */
  terminalUses(connectionId?: string): Promise<TermUse[]> {
    return this.t.call('terminal_uses', connectionId ? { connectionId } : undefined);
  }
  onTerminalsChanged(cb: (l: TermUse[]) => void): Promise<Unlisten> {
    return this.on<TermUse[]>('terminals-changed', cb);
  }
  onSimulatorTouch(cb: (t: SimTouchDto) => void): Promise<Unlisten> {
    return this.on<SimTouchDto>('simulator-touch', cb);
  }
  /** Makes a device that ignores taps listen again. */
  repairSimulator(udid: string): Promise<void> {
    return this.t.call('repair_simulator', { udid });
  }
  /** The picture's path on this Mac. */
  simulatorScreenshot(udid: string): Promise<string> {
    return this.t.call('simulator_screenshot', { udid });
  }
  /** Its pictures (see `Transport.openSim`). */
  openSim(udid: string, maxHeight: number, onMsg: (m: SimMsg) => void): SimHandle {
    return this.t.openSim(udid, maxHeight, onMsg);
  }
  setSimulatorChoice(workspaceId: string, choice: SimChoice): Promise<void> {
    return this.t.call('set_simulator_choice', { workspaceId, choice });
  }
  /** Stops and kills its agents; files on disk are untouched. */
  removeWorkspace(workspaceId: string): Promise<void> {
    return this.t.call('remove_workspace', { workspaceId });
  }
  /** The folders inside `path` on a remote (empty path: its home), for the folder browser. */
  fsList(path: string, connectionId: string): Promise<FsListingDto> {
    return this.t.call<FsListingDto>('fs_list', { path, connectionId });
  }
  /** Settings › Sound: play a sound now, on this machine (a preview of the pick). */
  previewAlertSound(sound: AlertSound): Promise<void> {
    return invoke('preview_alert_sound', { sound });
  }
  /** Show a remote's banner in this machine's notification center. */
  showBanner(e: RemoteBannerEvent): Promise<void> {
    return invoke('show_banner', { agentId: e.agentId, title: e.title, body: e.body, sound: e.sound, tone: e.tone ?? null, ticket: e.ticket ?? null });
  }
  onRemoteBanner(cb: (e: RemoteBannerEvent) => void): Promise<Unlisten> {
    return this.on<RemoteBannerEvent>('remote-banner', cb);
  }
  revealWorkspace(workspaceId: string): Promise<void> {
    return invoke('reveal_workspace', { workspaceId });
  }
  /** Save a pasted image (base64) on `at`'s machine; resolves to its file path there. */
  savePastedImage(data: string, mime: string, at: FilePlace): Promise<string> {
    return this.t.call('save_pasted_image', { data, mime, ...at });
  }
  /** A data: URL of a png/jpeg/gif/webp on `at`'s machine (absent: this one), for its thumbnail. */
  imagePreview(path: string, at?: FilePlace): Promise<string> {
    return this.t.call('image_preview', { path, ...at });
  }
  /** Opens an http(s) or mailto link in the default browser. */
  openUrl(url: string): Promise<void> {
    return invoke('open_url', { url });
  }
  /** Native image picker (several at once); empty when cancelled. */
  async pickImages(): Promise<string[]> {
    const picked = await open({ multiple: true, filters: [{ name: 'Images', extensions: ['png', 'jpg', 'jpeg', 'gif', 'webp'] }] });
    return Array.isArray(picked) ? picked : typeof picked === 'string' ? [picked] : [];
  }
  /** Native folder picker; null when cancelled. */
  async pickFolder(): Promise<string | null> {
    const picked = await open({ directory: true, multiple: false });
    return typeof picked === 'string' ? picked : null;
  }
  createAgent(workspaceId: string, name?: string, kind: NewAgentKind = 'claude'): Promise<AgentDto> {
    return kind === 'codex' || kind === 'grok' || kind === 'local'
      ? this.t.call<AgentDto>('create_agent', { workspaceId, name, kind: 'acp', acpAgent: kind })
      : this.t.call<AgentDto>('create_agent', { workspaceId, name, kind });
  }
  async attachPane(
    agentId: string,
    cols: number,
    rows: number,
    onData: (bytes: Uint8Array) => void,
    wanted?: () => boolean,
  ): Promise<Attached> {
    const handle = await this.t.openPty(agentId, cols, rows, onData, wanted);
    this.ptys.set(`${agentId}:${handle.gen}`, handle);
    this.latestPty.set(agentId, handle);
    // Pass `gen` back to detachPane.
    return { gen: handle.gen, native: handle.native };
  }
  /** The terminal's text and background (`#rrggbb`), for programs that ask. */
  paneColors(agentId: string, fg: string, bg: string): Promise<void> {
    return this.t.call('pane_colors', { agentId, fg, bg });
  }
  /** `binary`: `data` is raw bytes, one per character. */
  writePane(agentId: string, data: string, binary = false): Promise<void> {
    const h = this.latestPty.get(agentId);
    if (h) return binary ? h.write(data, true) : h.write(data);
    return this.t.call('write_pane', binary ? { agentId, data, binary } : { agentId, data });
  }
  resizePane(agentId: string, cols: number, rows: number): Promise<void> {
    const h = this.latestPty.get(agentId);
    return h ? h.resize(cols, rows) : this.t.call('resize_pane', { agentId, cols, rows });
  }
  /** Detach attach `gen` only; a stale generation is ignored by the backend. */
  detachPane(agentId: string, gen: number): Promise<void> {
    const key = `${agentId}:${gen}`;
    const h = this.ptys.get(key);
    this.ptys.delete(key);
    if (this.latestPty.get(agentId) === h) this.latestPty.delete(agentId);
    return h ? h.close() : this.t.call('detach_pane', { agentId, gen });
  }
  setFocusedAgent(agentId: string | null): Promise<void> {
    return this.t.call('set_focused_agent', { agentId });
  }
  /** The board or Settings covers the tabs: alerts treat the pane under it as unfocused. */
  setOverlayOpen(open: boolean): Promise<void> {
    return this.t.call('set_overlay_open', { open });
  }
  stopAgent(agentId: string): Promise<void> {
    return this.t.call('stop_agent', { agentId });
  }
  /** Close a teammate's tab: stopped, and remembered as ended. */
  closeTeammate(agentId: string): Promise<void> {
    return this.t.call('close_teammate', { agentId });
  }
  removeAgent(agentId: string): Promise<void> {
    return this.t.call('remove_agent', { agentId });
  }
  /** Record the user's model choice (`null` = Claude Code's default); emits `agent-model`. */
  setModelChoice(agentId: string, choice: string | null): Promise<void> {
    return this.t.call<void>('set_model_choice', { agentId, choice });
  }
  /** The owner's choice of a teammate's job; `null` clears it. */
  setAgentJob(agentId: string, job: Job | null): Promise<AgentDto> {
    return this.t.call<AgentDto>('set_agent_job', { agentId, job });
  }
  /** Another random character for a teammate. */
  newAgentLook(agentId: string): Promise<AgentDto> {
    return this.t.call<AgentDto>('new_agent_look', { agentId });
  }
  renameAgent(agentId: string, name: string): Promise<AgentDto> {
    return this.t.call<AgentDto>('rename_agent', { agentId, name });
  }
  restartAgent(agentId: string): Promise<void> {
    return this.t.call('restart_agent', { agentId });
  }
  /** The project's saved commands (both files merged) and the files that failed to parse. */
  listCommands(workspaceId: string): Promise<CommandsDto> {
    return this.t.call<CommandsDto>('list_commands', { workspaceId });
  }
  /** Runs a saved command in a Terminal tab named after it; `created` is false when its tab was already open. */
  runCommand(workspaceId: string, name: string): Promise<{ agent: AgentDto; created: boolean; restarted?: boolean }> {
    return this.t.call('run_command', { workspaceId, name });
  }
  /** Appends a command to the project's `.hmux/commands.json`. Rejects with the reason (duplicate name, …). */
  addCommand(workspaceId: string, name: string, command: string, cwd?: string, env: [string, string][] = []): Promise<void> {
    return this.t.call('add_command', { workspaceId, name, command, cwd, env });
  }
  /** The project's `.hmux/commands.json`, created with an example when missing. */
  commandsFile(workspaceId: string): Promise<string> {
    return this.t.call('commands_file', { workspaceId });
  }
  /** Home only: opens its `.hmux/commands.json` in the default editor. */
  editCommandsFile(workspaceId: string): Promise<void> {
    return invoke('edit_commands_file', { workspaceId });
  }
  /** Type `text` into the agent's lead pane without pressing Enter. */
  prefillLead(agentId: string, text: string): Promise<void> {
    return this.t.call('prefill_lead', { agentId, text });
  }
  /** Send a prompt to a Claude (ACP) tab, starting its adapter if needed.
      `mentions`: agents named with `@`, which a Claude tab may then message;
      `linkedMentions`: those on the linked workspace's other machine. */
  acpPrompt(agentId: string, text: string, files: string[] = [], mentions: string[] = [], linkedMentions: { id: string; name: string }[] = []): Promise<void> {
    return this.t.call('acp_prompt', { agentId, text, files, ...(mentions.length ? { mentions } : {}), ...(linkedMentions.length ? { linkedMentions } : {}) });
  }
  /** Cancel a Claude tab's running turn (answers an open permission card as cancelled). */
  /** Stops the turn; queued messages stay queued. */
  acpCancel(agentId: string): Promise<void> {
    return this.t.call('acp_cancel', { agentId });
  }
  acpQueue(agentId: string): Promise<AcpQueued[]> {
    return this.t.call('acp_queue', { agentId });
  }
  /** Takes a queued message out (to edit or drop it); null if it already went. */
  acpUnqueue(agentId: string, id: number): Promise<AcpQueued | null> {
    return this.t.call('acp_unqueue', { agentId, id });
  }
  /** Starts editing a queued message in place: it keeps its place and won't go until the edit ends. False if it already went. */
  acpBeginEdit(agentId: string, id: number): Promise<boolean> {
    return this.t.call('acp_begin_edit', { agentId, id });
  }
  /** Ends an in-place edit: `text` replaces the message (empty removes it), null cancels. False if it already went. */
  acpEndEdit(agentId: string, id: number, text: string | null): Promise<boolean> {
    return this.t.call('acp_end_edit', { agentId, id, text });
  }
  /** Stops the running turn and sends this queued message next. */
  acpSendNow(agentId: string, id: number): Promise<void> {
    return this.t.call('acp_send_now', { agentId, id });
  }
  acpPermission(agentId: string, requestId: string, optionId: string): Promise<void> {
    return this.t.call('acp_permission', { agentId, requestId, optionId });
  }
  /** Answer a Claude tab's open question card: Submit (`accept`) or Skip (`decline`). */
  acpAnswerQuestion(agentId: string, requestId: string, action: 'accept' | 'decline', content?: QuestionContent): Promise<void> {
    return this.t.call('acp_answer_question', { agentId, requestId, action, content: content ?? null });
  }
  /** A Claude tab's conversation from block `from`. */
  acpBlocks(agentId: string, from: number): Promise<AcpBlocksPage> {
    return this.t.call<AcpBlocksPage>('acp_blocks', { agentId, from });
  }
  /** Load a Claude tab's stored conversation (after a relaunch) without a prompt; false = nothing to resume. */
  acpResume(agentId: string): Promise<boolean> {
    return this.t.call<boolean>('acp_resume', { agentId });
  }
  /** The hmux-owned subagents of a Claude tab, oldest first. */
  acpSubagents(agentId: string): Promise<AcpSubagentDto[]> {
    return this.t.call<AcpSubagentDto[]>('acp_subagents', { agentId });
  }
  /** A Claude tab's background tasks, oldest first. */
  acpBgTasks(agentId: string): Promise<BgTaskDto[]> {
    return this.t.call<BgTaskDto[]>('acp_bg_tasks', { agentId });
  }
  /** Output of a background task from byte `fromOffset`. */
  acpBgTaskOutput(agentId: string, taskId: string, fromOffset: number): Promise<BgOutputDto> {
    return this.t.call<BgOutputDto>('acp_bg_task_output', { agentId, taskId, fromOffset });
  }
  /** Stop a running background task (ends its shell). */
  acpBgTaskStop(agentId: string, taskId: string): Promise<void> {
    return this.t.call<void>('acp_bg_task_stop', { agentId, taskId });
  }
  /** The shared task list of the team a Claude tab leads. */
  acpTeamTasks(agentId: string): Promise<TeamTaskDto[]> {
    return this.t.call<TeamTaskDto[]>('acp_team_tasks', { agentId });
  }
  /** Delete a subagent (by id or name). */
  acpRemoveSubagent(leadId: string, who: string): Promise<void> {
    return this.t.call<void>('acp_remove_subagent', { leadId, who });
  }
  acpState(agentId: string): Promise<AcpTabState> {
    return this.t.call<AcpTabState>('acp_state', { agentId });
  }
  /** Open a Terminal tab running the user's Claude Code, to log in. */
  acpLogin(workspaceId: string, acpAgent?: 'claude' | 'codex' | 'grok'): Promise<AgentDto> {
    return this.t.call<AgentDto>('acp_login', { workspaceId, acpAgent });
  }
  /** Claude, Codex and Grok Build: whether each is here, signed in and added. Takes a second or two. */
  agentsSetup(): Promise<AgentSetupDto[]> {
    return this.t.call<AgentSetupDto[]>('agents_setup');
  }
  /** Offer an agent that is on this Mac, as soon as it is signed in. */
  agentAdd(id: AgentId): Promise<AgentSetupDto[]> {
    return this.t.call<AgentSetupDto[]>('agent_add', { id });
  }
  /** Start the vendor's installer; `onAgentsSetup` tells how it goes. */
  agentInstall(id: AgentId): Promise<void> {
    return this.t.call<void>('agent_install', { id });
  }
  agentInstallCancel(id: AgentId): Promise<void> {
    return this.t.call<void>('agent_install_cancel', { id });
  }
  /** Stop offering an agent; its program, login and settings stay. */
  agentRemove(id: AgentId): Promise<AgentSetupDto[]> {
    return this.t.call<AgentSetupDto[]>('agent_remove', { id });
  }
  onAgentsSetup(cb: (e: AgentSetupDto[]) => void): Promise<Unlisten> {
    return this.on<AgentSetupDto[]>('agents-setup-changed', cb);
  }
  /** Whether that agent is logged in (rejects when it isn't installed). */
  harnessAuthStatus(id: 'codex' | 'grok'): Promise<boolean> {
    const cmd = { codex: 'codex_auth_status', grok: 'grok_auth_status' }[id];
    return this.t.call<boolean>(cmd);
  }
  /** The models the user's Claude Code offers; rejects with `not_installed`, `not_logged_in` or `failed`. */
  claudeModels(): Promise<ClaudeModelDto[]> {
    return this.t.call<ClaudeModelDto[]>('claude_models');
  }
  /** The models a new tab of that agent offers; rejects with `not_installed`, `not_logged_in` or `failed`. */
  harnessModels(id: 'codex' | 'grok'): Promise<HarnessModelDto[]> {
    const cmd = { codex: 'codex_models', grok: 'grok_models' }[id];
    return this.t.call<HarnessModelDto[]>(cmd);
  }
  /** This Mac's models for Local; rejects with `not_installed`, `not_running` or `failed`. */
  localModels(): Promise<LocalModelDto[]> {
    return this.t.call<LocalModelDto[]>('local_models');
  }
  /** Start the Ollama app. */
  openOllama(): Promise<void> {
    return this.t.call<void>('open_ollama');
  }
  /** Commands Claude Code advertises for this tab (empty until its adapter starts). */
  acpCommands(agentId: string): Promise<AcpCommand[]> {
    return this.t.call<AcpCommand[]>('acp_commands', { agentId });
  }
  /** Session config options (model, effort) the adapter reported; empty until it starts. */
  acpConfig(agentId: string): Promise<AcpConfigOption[]> {
    return this.t.call<AcpConfigOption[]>('acp_config', { agentId });
  }
  /** Set a config option (model, effort); rejects while the tab is busy. `remember`: an accepted mode/effort also becomes the saved default (false for a keyboard cycle). */
  acpSetConfig(agentId: string, configId: string, value: string, remember = true): Promise<void> {
    return this.t.call<void>('acp_set_config', { agentId, configId, value, remember });
  }
  /** Pick a not-yet-started Claude tab's model, effort or mode (`model` / `thought_level` / `mode`). */
  acpSetStartPick(agentId: string, category: string, value: string): Promise<void> {
    return this.t.call<void>('acp_set_start_pick', { agentId, category, value });
  }
  /** Restart a Claude tab's adapter so it picks up a changed login or settings. */
  /** The text of the tab's newest assistant message, or null. */
  acpLastReply(agentId: string): Promise<string | null> {
    return this.t.call<string | null>('acp_last_reply', { agentId });
  }
  /** Replace the tab's session with a fresh one seeded with `brief`. */
  acpRollover(agentId: string, brief: string): Promise<void> {
    return this.t.call<void>('acp_rollover', { agentId, brief });
  }
  /** Skip the auto-compact after this tab's next turn (a handoff brief). */
  acpHoldAutoCompact(agentId: string): Promise<void> {
    return this.t.call<void>('acp_hold_auto_compact', { agentId });
  }
  acpReload(agentId: string): Promise<void> {
    return this.t.call<void>('acp_reload', { agentId });
  }
  /** Restart a chat tab once its turn and background tasks are over; false when it has none (nothing happens then). */
  acpRestartWhenDone(agentId: string): Promise<boolean> {
    return this.t.call<boolean>('acp_restart_when_done', { agentId });
  }
  acpCancelRestart(agentId: string): Promise<void> {
    return this.t.call<void>('acp_cancel_restart', { agentId });
  }
  acpRestartWaits(agentId: string): Promise<boolean> {
    return this.t.call<boolean>('acp_restart_waits', { agentId });
  }
  /** Whether Claude Code is logged in, and as whom. Rust reloads the Claude tabs if the account changed since the last call. */
  authStatus(): Promise<AuthStatus> {
    return this.t.call<AuthStatus>('acp_auth_status');
  }
  /** Log Claude Code in; `needs_terminal` means a Terminal tab was opened to finish it. */
  authLogin(): Promise<LoginOutcome> {
    return this.t.call<LoginOutcome>('acp_auth_login');
  }
  authLogout(): Promise<void> {
    return this.t.call<void>('acp_auth_logout');
  }
  /** Files dragged over / dropped on the window (paths; Tauri takes the drop from the page). */
  onFileDrop(cb: (e: FileDropEvent) => void): Promise<Unlisten> {
    return getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      cb({ type: p.type, paths: 'paths' in p ? p.paths : [] });
    });
  }
  onAcpBlocks(cb: (e: AcpBlocksEvent) => void): Promise<Unlisten> {
    return this.on('acp-blocks', cb);
  }
  onAcpState(cb: (e: AcpStateEvent) => void): Promise<Unlisten> {
    return this.on('acp-state', cb);
  }
  /** A Claude tab's advertised slash commands changed. */
  onAcpCommands(cb: (e: AcpCommandsEvent) => void): Promise<Unlisten> {
    return this.on('acp-commands', cb);
  }
  /** A Claude tab's config options (model, effort) changed. */
  onAcpConfig(cb: (e: AcpConfigEvent) => void): Promise<Unlisten> {
    return this.on('acp-config', cb);
  }
  /** The adapter refused a config change (e.g. an unavailable model). */
  onAcpConfigError(cb: (e: AcpConfigErrorEvent) => void): Promise<Unlisten> {
    return this.on('acp-config-error', cb);
  }
  /** A one-line note for a Claude tab's notice line (e.g. a question hmux can't show). */
  onAcpNotice(cb: (e: AcpConfigErrorEvent) => void): Promise<Unlisten> {
    return this.on('acp-notice', cb);
  }
  onAcpQueue(cb: (e: AcpQueueEvent) => void): Promise<Unlisten> {
    return this.on('acp-queue', cb);
  }
  /** A Claude tab's background tasks changed; ask again with `acpBgTasks`. */
  onAcpBgTasks(cb: (e: AcpSubagentsEvent) => void): Promise<Unlisten> {
    return this.on('acp-bg-tasks', cb);
  }
  /** A chat tab began or stopped waiting to restart; ask again with `acpRestartWaits`. */
  onAcpRestartWait(cb: (e: AcpSubagentsEvent) => void): Promise<Unlisten> {
    return this.on('acp-restart-wait', cb);
  }
  /** A Claude tab's subagents changed (spawned, removed, or changed state). */
  onAcpSubagents(cb: (e: AcpSubagentsEvent) => void): Promise<Unlisten> {
    return this.on('acp-subagents', cb);
  }
  /** The working subagents of a lead: how long each has been silent, and what it did last. */
  agentActivity(agentId: string): Promise<ActivityRow[]> {
    return this.t.call<ActivityRow[]>('agent_activity', { agentId });
  }
  onAgentHeat(cb: (e: HeatDto) => void): Promise<Unlisten> {
    return this.on<HeatDto>('agent-heat', cb);
  }
  /** Rows of a background subagent's transcript from byte `fromOffset`. */
  subagentTranscript(agentId: string, subId: string, fromOffset: number): Promise<TranscriptChunk> {
    return this.t.call<TranscriptChunk>('subagent_transcript', { agentId, subId, fromOffset });
  }
  /** Show a teammate (`paneId`) in the lead's terminal; `null` returns to the lead. */
  focusTeammate(agentId: string, paneId: string | null): Promise<void> {
    return this.t.call('focus_teammate', { agentId, paneId });
  }
  /** Tell the backend whether macOS is dark (new Claude Code tabs launch with a matching theme). */
  setSystemDark(dark: boolean): Promise<void> {
    return this.t.call<void>('set_system_dark', { dark });
  }
  /** Why settings are still unread, once one has been asked for. */
  private settingsUnread: unknown = null;
  private settingsRead = false;
  getSettings(): Promise<SettingsDto> {
    if (!this.settingsRead) this.settingsUnread ??= 'not connected';
    return this.t.call<SettingsDto>('get_settings').then(
      (s) => {
        this.settingsRead = true;
        return s;
      },
      (e: unknown) => {
        this.settingsUnread = e;
        throw e;
      },
    );
  }
  /** Validates and saves; rejects with a string error when invalid. */
  updateSettings(settings: SettingsDto): Promise<SettingsDto> {
    // What would be saved over them is only defaults.
    if (!this.settingsRead && this.settingsUnread !== null) return Promise.reject(this.settingsUnread);
    return this.t.call<SettingsDto>('update_settings', { settings });
  }
  /** Git state of the workspace's main checkout; null when not a repo. */
  gitStatus(workspaceId: string): Promise<GitStatusDto | null> {
    return this.t.call<GitStatusDto | null>('git_status', { workspaceId });
  }
  /** Unpushed commits, newest first (at most `limit`) and the total. */
  gitLog(workspaceId: string, limit: number): Promise<GitLogDto> {
    return this.t.call<GitLogDto>('git_log', { workspaceId, limit });
  }
  /** The checked-out branch's whole history, newest first (at most `limit`) and the total. */
  gitBranchLog(workspaceId: string, limit: number): Promise<GitLogDto> {
    return this.t.call<GitLogDto>('git_log', { workspaceId, limit, all: true });
  }
  /** All branches, tags and the newest `limit` commits; null when not a repo. */
  gitGraph(workspaceId: string, limit: number): Promise<GraphDto | null> {
    return this.t.call<GraphDto | null>('git_graph', { workspaceId, limit });
  }
  /** Files one commit changed (against its first parent). */
  gitCommitFiles(workspaceId: string, hash: string): Promise<FileChangeDto[]> {
    return this.t.call<FileChangeDto[]>('git_commit_files', { workspaceId, hash });
  }
  gitLastCommit(workspaceId: string): Promise<LastCommitDto | null> {
    return this.t.call<LastCommitDto | null>('git_last_commit', { workspaceId });
  }
  /** Undo the last commit (still `hash`, unpushed); its changes stay in the files. */
  gitUndoCommit(workspaceId: string, hash: string): Promise<UndoDto> {
    return this.t.call<UndoDto>('git_undo_commit', { workspaceId, hash });
  }
  gitRedoCommit(workspaceId: string, hash: string): Promise<void> {
    return this.t.call<void>('git_redo_commit', { workspaceId, hash });
  }
  /** Fold `paths` (may be none) and `message` into the last, unpushed commit. */
  gitAmend(workspaceId: string, paths: string[], message: string): Promise<void> {
    return this.t.call<void>('git_amend', { workspaceId, paths, message });
  }
  gitFetch(workspaceId: string): Promise<void> {
    return this.t.call<void>('git_fetch', { workspaceId });
  }
  /** Fast-forward only; resolves to how many commits came in. */
  gitPull(workspaceId: string): Promise<number> {
    return this.t.call<number>('git_pull', { workspaceId });
  }
  /** Delete a local branch; resolves to its tip, for Undo. */
  gitDeleteBranch(workspaceId: string, name: string): Promise<string> {
    return this.t.call('git_delete_branch', { workspaceId, name });
  }
  /** Delete several local branches; each result is its tip (for Undo) or an error. */
  gitDeleteBranches(workspaceId: string, names: string[]): Promise<BranchDeleteResult[]> {
    return this.t.call('git_delete_branches', { workspaceId, names });
  }
  gitStashList(workspaceId: string): Promise<StashDto[]> {
    return this.t.call<StashDto[]>('git_stash_list', { workspaceId });
  }
  /** Apply (keeps the stash) or pop; conflicts are a result and the stash is kept. */
  gitStashApply(workspaceId: string, hash: string, pop: boolean): Promise<MergeResultDto> {
    return this.t.call<MergeResultDto>('git_stash_apply', { workspaceId, hash, pop });
  }
  gitStashDrop(workspaceId: string, hash: string): Promise<void> {
    return this.t.call<void>('git_stash_drop', { workspaceId, hash });
  }
  gitMergePreview(workspaceId: string, source: string): Promise<MergePreviewDto> {
    return this.t.call<MergePreviewDto>('git_merge_preview', { workspaceId, source });
  }
  /** Conflicts are a result, not an error; git's refusals reject. */
  gitMergeBranch(workspaceId: string, source: string): Promise<MergeResultDto> {
    return this.t.call<MergeResultDto>('git_merge_branch', { workspaceId, source });
  }
  /** Conflicted files of a merge still in progress; null when none. */
  gitMergeStatus(workspaceId: string): Promise<string[] | null> {
    return this.t.call<string[] | null>('git_merge_status', { workspaceId });
  }
  gitMergeAbort(workspaceId: string): Promise<void> {
    return this.t.call<void>('git_merge_abort', { workspaceId });
  }
  gitRenameBranch(workspaceId: string, old: string, name: string): Promise<void> {
    return this.t.call<void>('git_rename_branch', { workspaceId, old, new: name });
  }
  /** `git push <remote> --delete`; `name` is the remote-tracking name (`origin/feat/x`). */
  gitDeleteRemoteBranch(workspaceId: string, name: string): Promise<void> {
    return this.t.call<void>('git_delete_remote_branch', { workspaceId, name });
  }
  gitRestoreBranch(workspaceId: string, name: string, hash: string): Promise<void> {
    return this.t.call('git_restore_branch', { workspaceId, name, hash });
  }
  gitSwitchBranch(
    workspaceId: string,
    name: string,
    create: boolean,
    start?: string | null,
  ): Promise<void> {
    return this.t.call<void>('git_switch_branch', { workspaceId, name, create, start: start ?? null });
  }
  /** Claude writes a commit message for `paths`; `context` names the ticket. */
  gitSuggestMessage(workspaceId: string, paths: string[], context: string | null): Promise<string> {
    return this.t.call<string>('git_suggest_message', { workspaceId, paths, context });
  }
  gitFileDiff(workspaceId: string, path: string): Promise<GitFileDiffDto> {
    return this.t.call<GitFileDiffDto>('git_file_diff', { workspaceId, path });
  }
  /** One folder of the project (relative; '' for the top), folders first. */
  filesList(workspaceId: string, dir: string): Promise<FileEntryDto[]> {
    return this.t.call<FileEntryDto[]>('files_list', { workspaceId, dir });
  }
  /** Folders and files under the folder the agent works in, or the workspace's, best match first (what follows an `@`). */
  filesSearch(from: { agentId: string } | { workspaceId: string }, query: string): Promise<FoundFileDto[]> {
    return this.t.call<FoundFileDto[]>('files_search', { ...from, query });
  }
  /** Save a copy of agent `of`'s chat as a file called `name`, for a message to an agent, or to one that isn't open yet in a workspace; its path. */
  chatCopy(to: { agentId: string } | { workspaceId: string }, of: string, name: string): Promise<string> {
    return this.t.call<string>('chat_copy', { ...to, of, name });
  }
  fileRead(workspaceId: string, path: string): Promise<FileTextDto> {
    return this.t.call<FileTextDto>('file_read', { workspaceId, path });
  }
  /** The file's version now; null when it is gone. */
  fileVersion(workspaceId: string, path: string): Promise<string | null> {
    return this.t.call<string | null>('file_version', { workspaceId, path });
  }
  /** Save unless the file changed on disk since `baseVersion` (null: save anyway). */
  fileWrite(workspaceId: string, path: string, text: string, baseVersion: string | null): Promise<FileWriteDto> {
    return this.t.call<FileWriteDto>('file_write', { workspaceId, path, text, baseVersion });
  }
  /** Commit exactly `paths`; rejects with git's message (hook, identity). */
  gitCommit(workspaceId: string, paths: string[], message: string): Promise<void> {
    return this.t.call<void>('git_commit', { workspaceId, paths, message });
  }
  /** Push the current branch (never forced); rejects with git's message. */
  gitPush(workspaceId: string): Promise<GitPushResult> {
    return this.t.call<GitPushResult>('git_push', { workspaceId });
  }
  /** Latest plan usage; null when none was ever observed. */
  getUsage(): Promise<UsageDto | null> {
    return this.t.call<UsageDto | null>('get_usage');
  }
  /** Weeks, burn per local day and the verdict; `dayBoundsMs` = local midnights. */
  getUsageHistory(dayBoundsMs: number[]): Promise<UsageHistoryDto> {
    return this.t.call<UsageHistoryDto>('get_usage_history', { dayBoundsMs });
  }
  onUsageChanged(cb: (e: UsageDto) => void): Promise<Unlisten> {
    return this.on<UsageDto>('usage-changed', cb);
  }
  /** ↻ Refresh. Rejects with "next check in Ns" inside the 30 s floor or while backing off. */
  refreshUsage(): Promise<void> {
    return this.t.call<void>('refresh_usage');
  }
  /** What the Codex and Grok Build accounts have left; an agent without limits is not in it. */
  getAgentLimits(): Promise<AgentLimitsDto[]> {
    return this.t.call<AgentLimitsDto[]>('get_agent_limits');
  }
  onAgentLimits(cb: (e: AgentLimitsDto[]) => void): Promise<Unlisten> {
    return this.on<AgentLimitsDto[]>('agent-limits-changed', cb);
  }
  /** ↻ Refresh in a Codex or Grok Build tab; rejects like `refreshUsage`. */
  refreshAgentLimits(agent: AgentLimitsDto['agent']): Promise<void> {
    return this.t.call<void>('refresh_agent_limits', { agent });
  }
  /** The usage card opened/closed; open counts as foreground for polling. */
  setUsageCardOpen(open: boolean): Promise<void> {
    return this.t.call<void>('set_usage_card_open', { open });
  }
  /** Context windows (tokens) terminal Claude tabs reported, by model id: what Auto uses. */
  getContextWindows(): Promise<Record<string, number>> {
    return this.t.call<Record<string, number>>('get_context_windows');
  }
  /** This machine's number of full test runs at once. */
  getFullRuns(): Promise<FullRunsDto> {
    return this.t.call<FullRunsDto>('get_full_runs');
  }
  /** Save the number of full test runs at once in machine.conf; the setting as read again. */
  setFullRuns(runs: number): Promise<FullRunsDto> {
    return this.t.call<FullRunsDto>('set_full_runs', { runs });
  }
  /** This machine's CPU and memory; null where they cannot be read. */
  machineStats(): Promise<MachineStatsDto | null> {
    return this.t.call<MachineStatsDto | null>('machine_stats');
  }
  getUsageStatus(): Promise<UsageStatusDto> {
    return this.t.call<UsageStatusDto>('get_usage_status');
  }
  onUsageStatus(cb: (e: UsageStatusDto) => void): Promise<Unlisten> {
    return this.on<UsageStatusDto>('usage-status', cb);
  }
  /** A newer hmux found by the background check (prod release builds only). */
  updateAvailable(): Promise<UpdateDto | null> {
    return invoke<UpdateDto | null>('update_available');
  }
  /** Downloads and installs the pending update, then the app relaunches. Rejects on failure. */
  installUpdate(): Promise<void> {
    return invoke('install_update');
  }
  onUpdateAvailable(cb: (e: UpdateDto) => void): Promise<Unlisten> {
    return this.on<UpdateDto>('update-available', cb);
  }
  /** The version this launch was updated to (once), or null when it wasn't an update. */
  updatedTo(): Promise<string | null> {
    return invoke<string | null>('updated_to_version');
  }
  hooksStatus(): Promise<HooksStatus> {
    return this.t.call<HooksStatus>('hooks_status');
  }
  reinstallHooks(): Promise<HooksStatus> {
    return this.t.call<HooksStatus>('reinstall_hooks');
  }
  onSettingsChanged(cb: (e: SettingsDto) => void): Promise<Unlisten> {
    return this.on<SettingsDto>('settings-changed', (s) => {
      this.settingsRead = true;
      cb(s);
    });
  }
  /** Whether this machine can dictate (macOS with the hmux-voice sidecar). */
  voiceStatus(): Promise<{ supported: boolean }> {
    return this.t.call('voice_status', {});
  }
  /** Start dictation on this machine's mic; text arrives as `voice:event`. */
  voiceStart(lang?: string): Promise<void> {
    return this.t.call('voice_start', { lang });
  }
  voiceStop(): Promise<void> {
    return this.t.call('voice_stop', {});
  }
  voiceCancel(): Promise<void> {
    return this.t.call('voice_cancel', {});
  }
  onVoiceEvent(cb: (e: VoiceEvent) => void): Promise<Unlisten> {
    return this.on<VoiceEvent>('voice:event', cb);
  }
  onAgentRemoved(cb: (e: AgentIdEvent) => void): Promise<Unlisten> {
    return this.on<AgentIdEvent>('agent-removed', cb);
  }
  // Saved servers.
  servers(): Promise<ServersDto> {
    return this.t.call<ServersDto>('servers_list');
  }
  /** Rejects with the reason (a taken name, a bad address). */
  serversAdd(input: ServerInput): Promise<SavedServer> {
    return this.t.call<SavedServer>('servers_add', { input });
  }
  /** With another address, the shells there end. */
  serversEdit(id: string, input: ServerInput): Promise<SavedServer> {
    return this.t.call<SavedServer>('servers_edit', { id, input });
  }
  /** Closes its tabs too. */
  serversRemove(id: string): Promise<void> {
    return this.t.call('servers_remove', { id });
  }
  serversTryAgain(id: string): Promise<void> {
    return this.t.call('servers_try_again', { id });
  }
  /** A new Terminal tab with a shell on the server. */
  serversOpen(workspaceId: string, id: string): Promise<AgentDto> {
    return this.t.call<AgentDto>('servers_open', { workspaceId, id });
  }
  /** The list or a connection changed: fetch again. */
  onServersChanged(cb: () => void): Promise<Unlisten> {
    return this.on<unknown>('servers-changed', () => cb());
  }
  /** This Mac's store could not be saved (disk full), or saved again. */
  onStoreSaved(cb: (saved: boolean) => void): Promise<Unlisten> {
    return this.on<{ saved: boolean }>('store-saved', (e) => cb(e.saved));
  }
  // About you.
  aboutYou(): Promise<AboutYouDto> {
    return this.t.call<AboutYouDto>('about_you_get');
  }
  aboutYouSetEnabled(on: boolean): Promise<void> {
    return this.t.call('about_you_set_enabled', { on });
  }
  /** Use a suggestion everywhere (saving `text`) or just here. */
  aboutYouAnswer(id: number, everywhere: boolean, text: string): Promise<void> {
    return this.t.call('about_you_answer', { id, everywhere, text });
  }
  /** Edit a saved rule, or remove it (`next: null`). */
  aboutYouUpdateRule(old: string, next: string | null): Promise<void> {
    return this.t.call('about_you_update_rule', { old, new: next });
  }
  /** The first message of a "Find rules" tab. */
  aboutYouFind(agentId: string): Promise<string> {
    return this.t.call<string>('about_you_find', { agentId });
  }
  onAboutYouChanged(cb: (e: AboutYouDto) => void): Promise<Unlisten> {
    return this.on<AboutYouDto>('about-you-changed', cb);
  }
  onAgentUpdated(cb: (e: AgentUpdatedEvent) => void): Promise<Unlisten> {
    return this.on<AgentUpdatedEvent>('agent-updated', cb);
  }
  onAgentStatus(cb: (e: AgentStatusEvent) => void): Promise<Unlisten> {
    return this.on<AgentStatusEvent>('agent-status', cb);
  }
  onAgentModel(cb: (e: AgentModelEvent) => void): Promise<Unlisten> {
    return this.on<AgentModelEvent>('agent-model', cb);
  }
  onSubagentsChanged(cb: (e: SubagentsEvent) => void): Promise<Unlisten> {
    return this.on<SubagentsEvent>('subagents-changed', cb);
  }
  onTeammatesChanged(cb: (e: TeammatesEvent) => void): Promise<Unlisten> {
    return this.on<TeammatesEvent>('teammates-changed', cb);
  }
  onFocusAgent(cb: (e: AgentIdEvent) => void): Promise<Unlisten> {
    return this.on<AgentIdEvent>('focus-agent', cb);
  }
  onAgentToast(cb: (e: AgentToastEvent) => void): Promise<Unlisten> {
    return this.on<AgentToastEvent>('agent-toast', cb);
  }
  onOpenTicket(cb: (e: OpenTicketEvent) => void): Promise<Unlisten> {
    return this.on<OpenTicketEvent>('open-ticket', cb);
  }
  /** `message`: a remote refused to attach the terminal again. */
  onPaneExited(cb: (e: AgentIdEvent & { message?: string }) => void): Promise<Unlisten> {
    return this.on<AgentIdEvent & { message?: string }>('pane-exited', cb);
  }
  /** hmux started a tab's session again itself (its tmux server had died): attach anew. */
  onPaneRestarted(cb: (e: AgentIdEvent) => void): Promise<Unlisten> {
    return this.on<AgentIdEvent>('pane-restarted', cb);
  }
  /** Workspaces were added, removed, renamed, reordered or selected: refetch state. */
  onWorkspacesChanged(cb: () => void): Promise<Unlisten> {
    return this.on<unknown>('workspaces-changed', () => cb());
  }
  onWorkspaceRemoved(cb: (e: WorkspaceIdEvent) => void): Promise<Unlisten> {
    return this.on<WorkspaceIdEvent>('workspace-removed', cb);
  }
  /** Native warning dialog for a destructive board action; true when the user confirms. */
  confirmAction(message: string, okLabel: string): Promise<boolean> {
    return ask(message, { title: 'Ticket Board', kind: 'warning', okLabel, cancelLabel: 'Cancel' });
  }
  // Ticket board.
  boardState(workspaceId: string): Promise<BoardDto> {
    return this.t.call<BoardDto>('board_state', { workspaceId });
  }
  boardGitInit(workspaceId: string): Promise<void> {
    return this.t.call<void>('board_git_init', { workspaceId });
  }
  /** `screenshots`: image paths (at most 5); the backend keeps its own copies. `draft`: park it until marked ready. */
  ticketCreate(
    workspaceId: string, title: string, description: string, acceptance: string, screenshots: string[] = [], draft = false,
    kind: 'task' | 'epic' = 'task', parentId: number | null = null, naming = false,
  ): Promise<TicketDto> {
    return this.t.call<TicketDto>('ticket_create', { workspaceId, title, description, acceptance, screenshots, draft, kind, parentId, naming });
  }
  /** Mark a draft ready: it joins the queue without being started. */
  ticketReady(workspaceId: string, id: number): Promise<void> {
    return this.t.call<void>('ticket_ready', { workspaceId, id });
  }
  /** Take a queued ticket out of the queue; it waits until marked ready or started. */
  ticketPark(workspaceId: string, id: number): Promise<void> {
    return this.t.call<void>('ticket_park', { workspaceId, id });
  }
  /** `screenshots` is the whole new list: stored paths to keep plus newly picked files. */
  ticketUpdate(workspaceId: string, id: number, fields: { title?: string; description?: string; acceptance?: string; screenshots?: string[] }): Promise<void> {
    return this.t.call<void>('ticket_update', { workspaceId, id, ...fields });
  }
  /** Open (or reuse) a Backlog ticket's planning chat; resolves to its agent id. `first`: the model and effort of a planner this opens, and what its first turn gets besides the ticket. */
  ticketPlanOpen(workspaceId: string, id: number, first: { model?: string; effort?: string; files?: string[] } = {}): Promise<string> {
    return this.t.call<string>('ticket_plan_open', { workspaceId, id, ...first });
  }
  /** Undo one change the planning chat made (a `plan_edit` or `plan_subtask` event). */
  ticketPickModel(workspaceId: string, id: number, tier: 'base' | 'stronger'): Promise<void> {
    return this.t.call<void>('ticket_pick_model', { workspaceId, id, tier });
  }
  ticketPlanUndo(workspaceId: string, id: number, event: number): Promise<void> {
    return this.t.call<void>('ticket_plan_undo', { workspaceId, id, event });
  }
  /** Approve the plan and start the ticket; resolves to the queue message when the board is full, else null. */
  ticketPlanApprove(workspaceId: string, id: number): Promise<string | null> {
    return this.t.call<string | null>('ticket_plan_approve', { workspaceId, id });
  }
  ticketReorder(workspaceId: string, ids: number[]): Promise<void> {
    return this.t.call<void>('ticket_reorder', { workspaceId, ids });
  }
  /** Resolves to a "Waiting for a free slot (n of m running)" message when the board is full and the ticket was queued, else null. */
  ticketStart(workspaceId: string, id: number): Promise<string | null> {
    return this.t.call<string | null>('ticket_start', { workspaceId, id });
  }
  ticketMove(workspaceId: string, id: number, to: TicketState): Promise<void> {
    return this.t.call<void>('ticket_move', { workspaceId, id, to });
  }
  /** Approve the building agent's open plan change; it carries on with the changed step. */
  ticketPlanChangeApprove(workspaceId: string, id: number): Promise<void> {
    return this.t.call<void>('ticket_plan_change_approve', { workspaceId, id });
  }
  ticketAnswer(workspaceId: string, id: number, text: string): Promise<void> {
    return this.t.call<void>('ticket_answer', { workspaceId, id, text });
  }
  ticketOpenAsk(agentId: string): Promise<OpenAskDto | null> {
    return this.t.call<OpenAskDto | null>('ticket_open_ask', { agentId });
  }
  ticketAskPicture(workspaceId: string, id: number, file: string): Promise<string> {
    return this.t.call<string>('ticket_ask_picture', { workspaceId, id, file });
  }
  ticketOpenFile(workspaceId: string, id: number, file: string): Promise<void> {
    return this.t.call<void>('ticket_open_file', { workspaceId, id, file });
  }
  openTicketMock(workspaceId: string, id: number): Promise<void> {
    return this.t.call<void>('ticket_open_mock', { workspaceId, id });
  }
  ticketResume(workspaceId: string, id: number, note?: string): Promise<void> {
    return this.t.call<void>('ticket_resume', { workspaceId, id, note: note ?? null });
  }
  ticketSendBack(workspaceId: string, id: number, notes: string): Promise<void> {
    return this.t.call<void>('ticket_send_back', { workspaceId, id, notes });
  }
  ticketApprove(workspaceId: string, id: number): Promise<void> {
    return this.t.call<void>('ticket_approve', { workspaceId, id });
  }
  ticketReset(workspaceId: string, id: number): Promise<void> {
    return this.t.call<void>('ticket_reset', { workspaceId, id });
  }
  ticketDelete(workspaceId: string, id: number): Promise<void> {
    return this.t.call<void>('ticket_delete', { workspaceId, id });
  }
  /** Hide every Done ticket from the board; resolves to how many were archived. */
  ticketArchiveDone(workspaceId: string): Promise<number> {
    return this.t.call<number>('ticket_archive_done', { workspaceId });
  }
  triggerList(workspaceId: string): Promise<TriggersDto> {
    return this.t.call<TriggersDto>('trigger_list', { workspaceId });
  }
  triggerCreate(workspaceId: string, input: TriggerInput): Promise<TriggerDto> {
    return this.t.call<TriggerDto>('trigger_create', { workspaceId, input });
  }
  triggerUpdate(workspaceId: string, id: number, input: TriggerInput): Promise<TriggerDto> {
    return this.t.call<TriggerDto>('trigger_update', { workspaceId, id, input });
  }
  triggerDelete(workspaceId: string, id: number): Promise<void> {
    return this.t.call<void>('trigger_delete', { workspaceId, id });
  }
  /** Make a schedule's ticket now; rejects while its last one is not done. */
  triggerRunNow(workspaceId: string, id: number): Promise<void> {
    return this.t.call<void>('trigger_run_now', { workspaceId, id });
  }
  /** When a schedule would first run (ms). */
  triggerPreview(workspaceId: string, schedule: ScheduleDto): Promise<number> {
    return this.t.call<number>('trigger_preview', { workspaceId, schedule });
  }
  /** The workspace's stops, open first. */
  ticketStops(workspaceId: string): Promise<StopDto[]> {
    return this.t.call<StopDto[]>('ticket_stops', { workspaceId });
  }
  /** The ticket's last Proof run. */
  ticketProofGet(workspaceId: string, id: number): Promise<ProofViewDto | null> {
    return this.t.call<ProofViewDto | null>('ticket_proof_get', { workspaceId, id });
  }
  ticketProofPicture(workspaceId: string, id: number, file: string): Promise<string> {
    return this.t.call<string>('ticket_proof_picture', { workspaceId, id, file });
  }
  ticketProofChecks(workspaceId: string): Promise<ProofCheckDto[]> {
    return this.t.call<ProofCheckDto[]>('ticket_proof_checks', { workspaceId });
  }
  /** The owner says the criterion looks right. */
  ticketProofLooked(workspaceId: string, proofId: number, index: number): Promise<void> {
    return this.t.call<void>('ticket_proof_looked', { workspaceId, proofId, index });
  }
  proofBrowserState(workspaceId: string): Promise<BrowserStateDto> {
    return this.t.call<BrowserStateDto>('proof_browser_state', { workspaceId });
  }
  /** Starts the download and returns. */
  proofBrowserInstall(workspaceId: string): Promise<void> {
    return this.t.call<void>('proof_browser_install', { workspaceId });
  }
  /** One ticket's whole history as text. */
  ticketDebugReport(workspaceId: string, id: number): Promise<string> {
    return this.t.call<string>('ticket_debug_report', { workspaceId, id });
  }
  ticketMergeGet(workspaceId: string, id: number): Promise<MergeViewDto | null> {
    return this.t.call<MergeViewDto | null>('ticket_merge_get', { workspaceId, id });
  }
  ticketMergeAccept(workspaceId: string, id: number): Promise<void> {
    return this.t.call<void>('ticket_merge_accept', { workspaceId, id });
  }
  ticketMergeSendBack(workspaceId: string, id: number, notes: string): Promise<void> {
    return this.t.call<void>('ticket_merge_send_back', { workspaceId, id, notes });
  }
  ticketMergeUndo(workspaceId: string, mergeId: number): Promise<void> {
    return this.t.call<void>('ticket_merge_undo', { workspaceId, mergeId });
  }
  ticketDetail(workspaceId: string, id: number): Promise<TicketDetailDto> {
    return this.t.call<TicketDetailDto>('ticket_detail', { workspaceId, id });
  }
  ticketChanges(workspaceId: string, id: number, sinceReview: boolean): Promise<FileChangeDto[]> {
    return this.t.call<FileChangeDto[]>('ticket_changes', { workspaceId, id, sinceReview });
  }
  /** Commits on the ticket's branch since it started, newest first. */
  ticketCommits(workspaceId: string, id: number): Promise<TicketCommitsDto> {
    return this.t.call<TicketCommitsDto>('ticket_commits', { workspaceId, id });
  }
  /** Files one of the ticket's commits changed, with their old and new text. */
  ticketCommitChanges(workspaceId: string, id: number, hash: string): Promise<FileChangeDto[]> {
    return this.t.call<FileChangeDto[]>('ticket_commit_changes', { workspaceId, id, hash });
  }
  /** Effective board config; global when `workspaceId` is omitted. */
  boardConfigGet(workspaceId?: string): Promise<BoardConfigDto> {
    return this.t.call<BoardConfigDto>('board_config_get', { workspaceId: workspaceId ?? null });
  }
  /** Rejects with `BoardConfigErrors` when a value is invalid. */
  boardConfigSet(workspaceId: string | undefined, partial: Record<string, unknown>): Promise<BoardConfigDto> {
    return this.t.call<BoardConfigDto>('board_config_set', { workspaceId: workspaceId ?? null, partial });
  }
  /** Pending chat confirms, oldest first. */
  boardConfirms(): Promise<BoardConfirmDto[]> {
    return this.t.call<BoardConfirmDto[]>('board_confirms');
  }
  /** Rejects with "That request is no longer open." when it already ended. */
  boardConfirmRespond(id: number, allow: boolean): Promise<void> {
    return this.t.call<void>('board_confirm_respond', { id, allow });
  }
  /** The full pending confirm list, whenever it changes. */
  onBoardConfirms(cb: (e: BoardConfirmsEvent) => void): Promise<Unlisten> {
    return this.on<BoardConfirmsEvent>('board-confirms', cb);
  }
  /** A project's board changed: refetch its state. */
  onBoardChanged(cb: (e: BoardChangedEvent) => void): Promise<Unlisten> {
    return this.on<BoardChangedEvent>('board-changed', cb);
  }
  onBoardConfigChanged(cb: (e: BoardConfigChangedEvent) => void): Promise<Unlisten> {
    return this.on<BoardConfigChangedEvent>('board-config-changed', cb);
  }
  private on<T>(event: string, cb: (e: T) => void): Promise<Unlisten> {
    return this.t.on<T>(event, cb);
  }
}
