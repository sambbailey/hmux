import {
  Component,
  ElementRef,
  OnDestroy,
  OnInit,
  computed,
  effect,
  inject,
  signal,
  viewChild,
} from '@angular/core';
import { AgentDto, AgmenApi, SettingsDto, StateDto, WorkspaceDto } from './api.service';
import { TerminalPaneComponent } from './terminal-pane.component';
import { statusLabel } from './status';
import { AgentMenuAction, AgentMenuService } from './agent-menu.service';
import { WorkspaceMenuService } from './workspace-menu.service';
import { WorkspaceRailComponent } from './workspace-rail.component';
import { matchShortcut } from './shortcuts';
import { SettingsPanelComponent } from './settings-panel.component';
import { DEFAULT_SETTINGS } from './settings';

/** Matches the backend limit (agmen-core `MAX_AGENT_NAME`). */
const MAX_NAME = 40;

const COLORS: Record<string, string> = {
  running: 'var(--st-running)',
  needs_you: 'var(--st-needs-you)',
  done: 'var(--st-done)',
  idle: 'var(--st-idle)',
  stopped: 'var(--st-stopped)',
};

/** macOS gets an overlay title bar (see tauri.conf.json): reserve room for it. */
const IS_MAC = typeof navigator !== 'undefined' && /Mac/.test(navigator.platform || navigator.userAgent);

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** "/Users/me/Dev/x" -> "~/Dev/x" (also /home/me). Other paths unchanged. */
export function tildePath(path: string): string {
  return path.replace(/^\/(?:Users|home)\/[^/]+(?=\/|$)/, '~');
}

/** Typing in a real text field (inline rename) owns the keyboard; xterm's helper textarea does not. */
function typingInField(el: Element | null): boolean {
  if (el instanceof HTMLInputElement) return true;
  return el instanceof HTMLTextAreaElement && !el.classList.contains('xterm-helper-textarea');
}

@Component({
  selector: 'app-root',
  imports: [TerminalPaneComponent, WorkspaceRailComponent, SettingsPanelComponent],
  host: { '[class.mac]': 'mac' },
  template: `
    @if (mac) {
      <!-- Full-width title bar: window controls live here, everything else sits below. -->
      <div class="chrome" data-tauri-drag-region>
        @if (workspace(); as w) {
          <svg class="chrome-folder" width="16" height="14" viewBox="0 0 16 14" aria-hidden="true">
            <path d="M1 2.5A1.5 1.5 0 0 1 2.5 1h3.6l1.6 1.8h5.8A1.5 1.5 0 0 1 15 4.3v7.2a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 1 11.5z" fill="#5aa9f0"/>
            <path d="M1 4.6h14v6.9a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 1 11.5z" fill="#7cc0fb"/>
          </svg>
          <span class="chrome-name" data-tauri-drag-region>{{ w.name }}</span>
          <span class="chrome-path" data-tauri-drag-region [title]="w.path">{{ tilde(w.path) }}</span>
        }
      </div>
    }
    @if (!workspace()) {
      <div class="titlebar-strip" data-tauri-drag-region></div>
      <div class="create">
        <img class="brand" src="icon.png" width="48" height="48" alt="" />
        <h1>Agmen</h1>
        <p class="lede">Choose a project folder to start running Claude Code agents in it.</p>
        <button type="button" class="primary" (click)="addWorkspace()">Choose folder…</button>
        @if (error(); as e) {
          <div class="error">{{ e }}</div>
        }
      </div>
    } @else {
      <div class="layout">
        <agm-workspace-rail
          data-tauri-drag-region
          [workspaces]="workspaces()"
          [selectedId]="workspace()!.id"
          [settingsOpen]="settingsOpen()"
          (select)="pickWorkspace($event)"
          (add)="addWorkspace()"
          (openSettings)="toggleSettings()"
          (reorder)="reorder($event)"
          (contextMenu)="openWorkspaceMenu($event)"
        />
        <aside>
          <div class="titlebar" data-tauri-drag-region></div>
          <div class="ws" data-tauri-drag-region [class.in-chrome]="mac && editingWsId() !== workspace()!.id">
            @if (editingWsId() === workspace()!.id) {
              <input
                #wsRename
                class="ws-rename"
                aria-label="Project name"
                [value]="workspace()!.name"
                [attr.maxlength]="maxName"
                (keydown.enter)="commitWsRename(workspace()!, wsRename.value)"
                (keydown.escape)="cancelWsRename()"
                (blur)="commitWsRename(workspace()!, wsRename.value)"
              />
            } @else {
              <div class="ws-name" data-tauri-drag-region>{{ workspace()!.name }}</div>
            }
            <div class="ws-path" data-tauri-drag-region [title]="workspace()!.path">{{ tilde(workspace()!.path) }}</div>
          </div>
          <div class="section">
            <span class="section-title">Agents</span>
            <button type="button" class="icon-btn new" title="New agent" aria-label="New agent" (click)="newAgent()">
              <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M6 1.5v9M1.5 6h9" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>
            </button>
          </div>
          @if (error(); as e) {
            <div class="error">{{ e }}</div>
          }
          <ul>
            @for (a of workspace()!.agents; track a.id) {
              <li
                class="row"
                [class.selected]="a.id === selectedId()"
                (click)="pickAgent(a.id)"
                (contextmenu)="openMenu($event, a)"
              >
                <span class="dot" [class.pulse]="a.status === 'needs_you'" [style.background]="color(a.status)"></span>
                @if (editingId() === a.id) {
                  <input
                    #rename
                    class="rename"
                    aria-label="Agent name"
                    [value]="a.name"
                    [attr.maxlength]="maxName"
                    (click)="$event.stopPropagation()"
                    (keydown.enter)="commitRename(a, rename.value)"
                    (keydown.escape)="cancelRename()"
                    (blur)="commitRename(a, rename.value)"
                  />
                } @else {
                  <span class="name">{{ a.name }}</span>
                }
                <span class="status" [class.attn]="a.status === 'needs_you'">{{ label(a.status) }}</span>
              </li>
            }
          </ul>
        </aside>
        <main>
          @if (settingsOpen()) {
            <agm-settings-panel
              [settings]="settings()"
              [version]="version()"
              (saved)="settings.set($event)"
              (close)="settingsOpen.set(false)"
            />
          } @else if (selectedAgent(); as a) {
            <header class="pane-head" data-tauri-drag-region>
              <span class="dot" [class.pulse]="a.status === 'needs_you'" [style.background]="color(a.status)"></span>
              <span class="pane-name" data-tauri-drag-region>{{ a.name }}</span>
              <span class="pane-status" data-tauri-drag-region [class.attn]="a.status === 'needs_you'">{{ label(a.status) }}</span>
            </header>
            <div class="pane-body">
              @for (k of [paneKey(a.id)]; track k) {
                <agm-terminal-pane [agentId]="a.id" [fontSize]="settings().fontSize" />
              }
            </div>
          } @else {
            <div class="titlebar-strip" data-tauri-drag-region></div>
            <div class="empty">
              <svg class="glyph" width="40" height="40" viewBox="0 0 40 40" aria-hidden="true">
                <rect x="4.75" y="8.75" width="30.5" height="22.5" rx="5" fill="none" stroke="currentColor" stroke-width="1.5"/>
                <path d="M11 16l4 3.5-4 3.5M18 23h9" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
              </svg>
              @if (workspace()!.agents.length === 0) {
                <h2>No agents yet</h2>
                <p>Start a Claude Code agent in {{ workspace()!.name }}.</p>
                <button type="button" class="primary" (click)="newAgent()">New Agent</button>
              } @else {
                <h2>No agent selected</h2>
                <p>Choose an agent in the sidebar.</p>
              }
            </div>
          }
        </main>
      </div>
    }
  `,
  styles: [
    `
      :host { display: block; position: relative; box-sizing: border-box; height: 100%; color: var(--text); background: var(--pane-bg); }
      /* macOS: a 44px title bar across the whole window holds the traffic
         lights (centred via trafficLightPosition); the app sits below it. */
      :host(.mac) { padding-top: 52px; }
      .chrome {
        position: absolute; inset: 0 0 auto 0; height: 52px; box-sizing: border-box;
        background: var(--sidebar-bg); border-bottom: 1px solid rgba(0, 0, 0, 0.55);
        /* Clear of the traffic lights (x 20 + ~60pt); vertically centred on
           them (trafficLightPosition y 28.5 → centre 26 = half of 52). */
        display: flex; align-items: center; gap: 8px; padding: 0 16px 0 96px;
        user-select: none; -webkit-user-select: none; white-space: nowrap; overflow: hidden;
      }
      .chrome-folder { flex: none; }
      .chrome-name { flex: none; font-size: 13px; font-weight: 600; color: var(--text); }
      .chrome-path { min-width: 0; font-size: 12px; color: var(--text-3); overflow: hidden; text-overflow: ellipsis; }
      /* The title bar shows name and path on macOS (sidebar header returns
         only while renaming). */
      .ws.in-chrome { display: none; }
      :host(.mac) .ws-path { display: none; }
      .ws.in-chrome + .section { padding-top: 14px; }
      .layout { display: flex; height: 100%; }
      agm-workspace-rail { flex: none; }
      button { font: inherit; color: inherit; cursor: default; }

      /* Sidebar */
      aside {
        width: 232px; flex: none; box-sizing: border-box; overflow: hidden auto;
        display: flex; flex-direction: column; background: var(--sidebar-bg);
        /* macOS dark split-view edge: dark line plus a faint inner highlight. */
        border-right: 1px solid rgba(0, 0, 0, 0.55); box-shadow: inset -1px 0 0 rgba(255, 255, 255, 0.04);
        user-select: none; -webkit-user-select: none;
      }
      .titlebar { flex: none; height: var(--titlebar-h); }
      .ws { padding: 12px 16px 8px; }
      .ws-name { font-size: 13px; font-weight: 600; color: var(--text); }
      .ws-rename {
        display: block; box-sizing: border-box; width: calc(100% + 8px); margin: -3px -4px -2px;
        padding: 2px 4px; font-size: 13px; font-weight: 600; border-radius: 4px;
        user-select: text; -webkit-user-select: text;
      }
      .ws-path {
        margin-top: 2px; font-size: 11px; color: var(--text-3);
        overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
      }
      .section { display: flex; align-items: center; justify-content: space-between; padding: 12px 10px 4px 16px; }
      .section-title { font-size: 11px; font-weight: 600; color: var(--text-3); }
      .icon-btn {
        display: grid; place-items: center; width: 22px; height: 22px; padding: 0;
        border: none; border-radius: 5px; background: transparent; color: var(--text-2);
        transition: background-color 120ms var(--ease), color 120ms var(--ease);
      }
      .icon-btn:hover { background: var(--hover); color: var(--text); }
      .icon-btn:active { background: var(--selected); }
      ul { list-style: none; padding: 0 8px; margin: 0; display: flex; flex-direction: column; gap: 1px; }
      li {
        display: flex; align-items: center; gap: 8px; height: 28px; padding: 0 8px; border-radius: 6px;
        color: var(--text-2); transition: background-color 120ms var(--ease), color 120ms var(--ease);
      }
      li:hover { background: var(--hover); color: var(--text); }
      li.selected { background: var(--selected); color: var(--text); }
      /* No colour transition: the dot must change with its label, not after it. */
      .dot { width: 8px; height: 8px; border-radius: 50%; flex: none; }
      .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
      li.selected .name { font-weight: 500; }
      .rename {
        flex: 1; min-width: 0; padding: 2px 4px; margin: 0 -4px; font-size: inherit;
        border-radius: 4px; user-select: text; -webkit-user-select: text;
      }
      .status { color: var(--text-3); font-size: 11px; flex: none; }
      li.selected .status:not(.attn) { color: var(--text-2); }
      .pulse { animation: pulse 1.6s ease-in-out infinite; }
      @keyframes pulse { 0%, 100% { opacity: 1; } 50% { opacity: 0.35; } }

      /* Pane */
      main { flex: 1; min-width: 0; min-height: 0; height: 100%; display: flex; flex-direction: column; background: var(--pane-bg); }
      .pane-head {
        flex: none; display: flex; align-items: center; gap: 8px; box-sizing: border-box;
        height: max(var(--titlebar-h), 36px); padding: 0 16px; border-bottom: 1px solid var(--hairline);
        user-select: none; -webkit-user-select: none; white-space: nowrap; overflow: hidden;
      }
      /* No path here: the sidebar shows it under the workspace name. */
      .pane-name { flex: 0 1 auto; min-width: 48px; font-weight: 600; color: var(--text); overflow: hidden; text-overflow: ellipsis; }
      .pane-status { flex: none; color: var(--text-3); font-size: 12px; }
      /* After both base rules so it wins: the one state that needs the user. */
      .status.attn, .pane-status.attn { color: var(--st-needs-you); }
      .pane-status.attn { font-weight: 500; }
      .pane-body { flex: 1; min-height: 0; padding: 8px 12px 8px 16px; animation: fade-in 160ms var(--ease); }
      @keyframes fade-in { from { opacity: 0; } to { opacity: 1; } }
      .titlebar-strip { flex: none; height: var(--titlebar-h); position: absolute; inset: 0 0 auto 0; }
      main .titlebar-strip { position: static; }

      /* Empty states */
      .empty {
        flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center;
        gap: 8px; padding: 24px; text-align: center; user-select: none; -webkit-user-select: none;
      }
      .glyph { color: var(--text-3); margin-bottom: 4px; }
      .empty h2 { margin: 0; font-size: 15px; font-weight: 600; color: var(--text); }
      .empty p { margin: 0 0 8px; color: var(--text-2); }

      /* Create workspace */
      .create {
        display: flex; flex-direction: column; gap: 12px; box-sizing: border-box;
        width: 380px; max-width: calc(100vw - 32px); padding: 24px; border-radius: 12px;
        background: var(--sidebar-bg); border: 1px solid var(--hairline);
        box-shadow: 0 12px 40px rgba(0, 0, 0, 0.35);
        position: absolute; top: 50%; left: 50%; transform: translate(-50%, -50%);
      }
      .create h1 { margin: 0; font-size: 20px; font-weight: 600; letter-spacing: -0.01em; }
      .brand { display: block; margin-bottom: 4px; }
      .lede { margin: -4px 0 4px; color: var(--text-2); text-wrap: pretty; }
      input {
        font: inherit; font-size: 13px; color: var(--text); background: #1a1a1c;
        border: 1px solid var(--field-border); border-radius: 6px; padding: 6px 8px; outline: none;
        transition: border-color 120ms var(--ease), box-shadow 120ms var(--ease);
      }
      input:focus { border-color: var(--accent); box-shadow: 0 0 0 3px rgba(76, 141, 255, 0.25); }
      .primary {
        padding: 6px 12px; border-radius: 6px; border: none; background: var(--accent-fill); color: #fff;
        font-weight: 500; transition: background-color 120ms var(--ease);
      }
      .create .primary { margin-top: 4px; padding: 8px 12px; align-self: stretch; }
      .primary:hover { background: #3a78e8; }
      .primary:active { background: #2860c4; }
      .icon-btn:focus-visible, .primary:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
      .error { color: var(--danger); white-space: pre-wrap; padding: 4px 16px; font-size: 12px; }
      .create .error { padding: 0; }
      @media (prefers-reduced-motion: reduce) {
        .pulse, .pane-body { animation: none; }
        * { transition: none !important; }
      }
    `,
  ],
})
export class AppComponent implements OnInit, OnDestroy {
  private readonly api = inject(AgmenApi);
  private readonly menu = inject(AgentMenuService);
  private readonly wsMenu = inject(WorkspaceMenuService);
  readonly maxName = MAX_NAME;
  /** Agent whose name is being edited inline. */
  readonly editingId = signal<string | null>(null);
  /** Workspace whose name is being edited inline (sidebar header). */
  readonly editingWsId = signal<string | null>(null);
  /** Bumped per agent on restart so its pane remounts and re-attaches. */
  private readonly paneGen = signal<Record<string, number>>({});
  private readonly renameRef = viewChild<ElementRef<HTMLInputElement>>('rename');
  private readonly wsRenameRef = viewChild<ElementRef<HTMLInputElement>>('wsRename');
  readonly workspaces = signal<WorkspaceDto[]>([]);
  readonly selectedWorkspaceId = signal<string | null>(null);
  /** Selected agent of the selected workspace. */
  readonly selectedId = signal<string | null>(null);
  readonly error = signal<string | null>(null);
  readonly version = signal<string | null>(null);
  /** Settings replaces the pane while open (the pane unmounts; tmux keeps running). */
  readonly settingsOpen = signal(false);
  readonly settings = signal<SettingsDto>({ ...DEFAULT_SETTINGS });
  /** The workspace on screen: the selected one, else the first (never a stale id). */
  readonly workspace = computed(() => {
    const list = this.workspaces();
    const id = this.selectedWorkspaceId();
    return list.find((w) => w.id === id) ?? list[0] ?? null;
  });
  readonly selectedAgent = computed(() => {
    const id = this.selectedId();
    return this.workspace()?.agents.find((a) => a.id === id) ?? null;
  });
  readonly mac = IS_MAC;
  /** Last-selected agent per workspace (seeded from the backend's lastAgentId). */
  private lastAgent: Record<string, string> = {};
  /** A focus-agent event that arrived before the state did. */
  private pendingFocus: string | null = null;
  /** Orders getState refetches: only the newest one is applied. */
  private stateSeq = 0;
  /** Workspace whose removal is in flight (its agent-removed events must not select a sibling). */
  private removingWs: string | null = null;
  /** Latest agent-status per agent, tagged with the refetch seq current when it arrived. */
  private readonly liveStatus = new Map<string, { status: string; seq: number }>();
  private unlisteners: (() => void)[] = [];
  private destroyed = false;

  constructor() {
    // Focus and select an inline rename field when it appears.
    effect(() => {
      const el = this.renameRef()?.nativeElement ?? this.wsRenameRef()?.nativeElement;
      if (el) {
        el.focus();
        el.select();
      }
    });
  }

  async ngOnInit(): Promise<void> {
    // Capture phase: runs before xterm's textarea handlers see the key.
    window.addEventListener('keydown', this.onKeydown, true);
    const subs = await Promise.all([
      this.api.onAgentStatus((e) => this.setStatus(e.agentId, e.status)),
      this.api.onFocusAgent((e) => this.focusAgent(e.agentId)),
      this.api.onAgentRemoved((e) => this.dropAgent(e.agentId)),
      this.api.onAgentUpdated((e) => this.patchAgent(e.agentId, { name: e.name })),
      this.api.onWorkspacesChanged(() => void this.refetch()),
      this.api.onWorkspaceRemoved((e) => this.dropWorkspace(e.workspaceId)),
      this.api.onSettingsChanged((s) => this.settings.set(s)),
    ]);
    if (this.destroyed) subs.forEach((u) => u());
    else this.unlisteners.push(...subs);
    this.api.appVersion().then((v) => this.version.set(v), () => {});
    // Defaults until (or if never) loaded: a missing settings file is not an error.
    this.api.getSettings().then((s) => this.settings.set(s), () => {});
    await this.refetch();
  }

  ngOnDestroy(): void {
    this.destroyed = true;
    window.removeEventListener('keydown', this.onKeydown, true);
    this.unlisteners.forEach((u) => u());
  }

  color(status: string): string {
    return COLORS[status] ?? 'var(--st-idle)';
  }

  label(status: string): string {
    return statusLabel(status);
  }

  tilde(path: string): string {
    return tildePath(path);
  }

  /** Select an agent and remember it as its workspace's last agent. */
  select(id: string | null): void {
    this.selectedId.set(id);
    const ws = id ? this.workspaceOf(id) : null;
    if (ws && id) this.lastAgent[ws.id] = id;
  }

  /** Agent row click: show it (closing settings). */
  pickAgent(id: string): void {
    this.settingsOpen.set(false);
    this.select(id);
  }

  /** Rail tile click: show it (closing settings, even for the tile already shown). */
  pickWorkspace(id: string): void {
    this.settingsOpen.set(false);
    this.switchWorkspace(id);
  }

  toggleSettings(): void {
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.settingsOpen.update((o) => !o);
  }

  /** Show another workspace. Its agents keep running; only the pane re-attaches. */
  switchWorkspace(id: string): void {
    if (id === this.workspace()?.id || !this.workspaces().some((w) => w.id === id)) return;
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.error.set(null);
    this.selectedWorkspaceId.set(id);
    this.selectedId.set(this.agentFor(id));
    this.api
      .selectWorkspace(id)
      .catch((e: unknown) => this.error.set(`Could not switch project: ${errText(e)}`));
  }

  /** Rail ＋ and the first-run card: pick a folder, add it (or find it) and show it. */
  async addWorkspace(): Promise<void> {
    let path: string | null;
    let ws: WorkspaceDto;
    try {
      path = await this.api.pickFolder();
      if (!path) return;
      ws = await this.api.createWorkspace('', path);
    } catch (e) {
      this.error.set(`Could not add project: ${errText(e)}`);
      return;
    }
    this.error.set(null);
    this.settingsOpen.set(false);
    const added = { ...ws, agents: ws.agents ?? [] };
    this.workspaces.update((l) => (l.some((w) => w.id === added.id) ? l : [...l, added]));
    if (added.lastAgentId && !this.lastAgent[added.id]) this.lastAgent[added.id] = added.lastAgentId;
    // The backend already selected it (create selects, dedupe included).
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.selectedWorkspaceId.set(added.id);
    this.selectedId.set(this.agentFor(added.id));
  }

  /** Drag-reorder from the rail: apply now, persist in the background. */
  async reorder(ids: string[]): Promise<void> {
    const byId = new Map(this.workspaces().map((w) => [w.id, w]));
    const next = ids.map((id) => byId.get(id)).filter((w): w is WorkspaceDto => !!w);
    if (next.length !== byId.size) return;
    this.workspaces.set(next);
    try {
      await this.api.reorderWorkspaces(ids);
    } catch (e) {
      this.error.set(`Could not reorder projects: ${errText(e)}`);
      await this.refetch();
    }
  }

  openWorkspaceMenu(ws: WorkspaceDto): void {
    this.wsMenu
      .open(ws, {
        rename: () => this.startWsRename(ws.id),
        reveal: () =>
          void this.api
            .revealWorkspace(ws.id)
            .catch((e: unknown) => this.error.set(`Could not reveal project: ${errText(e)}`)),
        remove: () => void this.removeWorkspace(ws.id),
      })
      .catch((e: unknown) => this.error.set(`Could not open menu: ${errText(e)}`));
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
      this.error.set(`Could not remove project: ${errText(e)}`);
      await this.refetch();
      return;
    } finally {
      this.removingWs = null;
    }
    this.error.set(null);
    this.dropWorkspace(id);
  }

  /** Rename edits the sidebar header, so a hidden workspace is shown first. */
  private startWsRename(id: string): void {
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
      this.error.set(`Could not rename project: ${errText(e)}`);
    }
  }

  cancelWsRename(): void {
    this.editingWsId.set(null);
  }

  async newAgent(): Promise<void> {
    const ws = this.workspace();
    if (!ws) return;
    let agent: AgentDto;
    try {
      agent = await this.api.createAgent(ws.id);
    } catch (e) {
      this.error.set(`Could not start agent: ${errText(e)}`);
      return;
    }
    this.error.set(null);
    this.settingsOpen.set(false);
    this.workspaces.update((l) =>
      l.map((w) => (w.id === ws.id ? { ...w, agents: [...w.agents, agent] } : w)),
    );
    this.select(agent.id);
  }

  paneKey(id: string): string {
    return `${id}:${this.paneGen()[id] ?? 0}`;
  }

  openMenu(ev: MouseEvent, agent: AgentDto): void {
    ev.preventDefault();
    this.menu
      .show(agent, (action) => void this.onMenuAction(action, agent))
      .catch((e: unknown) => this.error.set(`Could not open menu: ${errText(e)}`));
  }

  async onMenuAction(action: AgentMenuAction, agent: AgentDto): Promise<void> {
    switch (action) {
      case 'rename':
        this.editingId.set(agent.id);
        return;
      case 'restart':
        return this.run('restart', async () => {
          // Status comes from the backend's agent-status events only: a
          // local patch here could clobber a newer one.
          await this.api.restartAgent(agent.id);
          this.paneGen.update((g) => ({ ...g, [agent.id]: (g[agent.id] ?? 0) + 1 }));
        });
      case 'stop':
        return this.run('stop', () => this.api.stopAgent(agent.id));
      case 'remove': {
        if (!(await this.menu.confirmRemove(agent))) return;
        return this.run('remove', async () => {
          await this.api.removeAgent(agent.id);
          this.dropAgent(agent.id);
        });
      }
    }
  }

  async commitRename(agent: AgentDto, value: string): Promise<void> {
    // Enter then blur (or Esc then blur) must act only once.
    if (this.editingId() !== agent.id) return;
    this.editingId.set(null);
    if (!value.trim() || value.trim() === agent.name) return;
    await this.run('rename', async () => {
      const a = await this.api.renameAgent(agent.id, value);
      this.patchAgent(agent.id, { name: a.name });
    });
  }

  cancelRename(): void {
    this.editingId.set(null);
  }

  /**
   * ⌘1-9 -> workspace N, ⌥⌘1-9 -> agent N (not while typing in a field);
   * ⌘, toggles settings anywhere; Esc closes settings unless a sidebar
   * rename field has it.
   */
  private readonly onKeydown = (e: KeyboardEvent): void => {
    const active = document.activeElement;
    if (e.key === 'Escape' && this.settingsOpen()) {
      if (typingInField(active) && !active?.closest('agm-settings-panel')) return;
      e.preventDefault();
      this.settingsOpen.set(false);
      return;
    }
    const s = matchShortcut(e);
    if (!s) return;
    if (s.kind === 'settings') {
      e.preventDefault();
      if (this.workspace()) this.toggleSettings();
      return;
    }
    if (typingInField(active)) return;
    e.preventDefault();
    if (s.kind === 'workspace') {
      const ws = this.workspaces()[s.index];
      if (ws) this.pickWorkspace(ws.id);
    } else {
      const agent = this.workspace()?.agents[s.index];
      if (agent) this.pickAgent(agent.id);
    }
  };

  /** Banner click or tray: show the agent, switching workspace if needed. */
  private focusAgent(agentId: string): void {
    const ws = this.workspaceOf(agentId);
    if (!ws) {
      this.pendingFocus = agentId;
      return;
    }
    this.settingsOpen.set(false);
    this.switchWorkspace(ws.id);
    this.select(agentId);
  }

  /** Fetch the state; keep the selection if it still exists, else the backend's. */
  private async refetch(): Promise<void> {
    const seq = ++this.stateSeq;
    let state: StateDto;
    try {
      state = await this.api.getState();
    } catch (e) {
      this.error.set(`Could not load projects: ${errText(e)}`);
      return;
    }
    if (seq !== this.stateSeq || this.destroyed) return;
    this.applyState(state, seq);
  }

  private applyState(state: StateDto, appliedSeq: number): void {
    const list = state.workspaces.map((w) => ({ ...w, agents: w.agents ?? [] }));
    // agent-status events that arrived while this getState was in flight are
    // newer than its snapshot (events and invoke replies use separate channels).
    for (const w of list) {
      w.agents = w.agents.map((a) => {
        const s = this.liveStatus.get(a.id);
        return s && s.seq >= appliedSeq ? { ...a, status: s.status } : a;
      });
    }
    this.liveStatus.clear();
    for (const w of list) {
      const mine = this.lastAgent[w.id];
      if (mine && w.agents.some((a) => a.id === mine)) continue;
      if (w.lastAgentId) this.lastAgent[w.id] = w.lastAgentId;
      else delete this.lastAgent[w.id];
    }
    this.workspaces.set(list);
    const cur = this.selectedWorkspaceId();
    const keep = list.find((w) => w.id === cur);
    const ws = keep ?? list.find((w) => w.id === state.selectedWorkspaceId) ?? list[0] ?? null;
    if (!keep) {
      this.editingWsId.set(null);
      this.selectedWorkspaceId.set(ws?.id ?? null);
    }
    const sel = this.selectedId();
    if (!ws) this.selectedId.set(null);
    else if (!keep || !ws.agents.some((a) => a.id === sel)) this.selectedId.set(this.agentFor(ws.id));
    const pending = this.pendingFocus;
    this.pendingFocus = null;
    if (pending && this.workspaceOf(pending)) this.focusAgent(pending);
  }

  /** The agent to show for a workspace: its last agent if still there, else the first. */
  private agentFor(wsId: string | null): string | null {
    const ws = this.workspaces().find((w) => w.id === wsId);
    if (!ws) return null;
    const last = this.lastAgent[ws.id];
    return (ws.agents.find((a) => a.id === last) ?? ws.agents[0])?.id ?? null;
  }

  private workspaceOf(agentId: string): WorkspaceDto | null {
    return this.workspaces().find((w) => w.agents.some((a) => a.id === agentId)) ?? null;
  }

  private async run(what: string, f: () => Promise<unknown>): Promise<void> {
    try {
      await f();
      this.error.set(null);
    } catch (e) {
      this.error.set(`Could not ${what} agent: ${errText(e)}`);
    }
  }

  /** Remove a workspace; if it was on screen, show the next (else previous, else first-run). */
  private dropWorkspace(id: string): void {
    const list = this.workspaces();
    const i = list.findIndex((w) => w.id === id);
    if (i < 0) return;
    const shown = this.workspace()?.id === id;
    const next = list[i + 1] ?? list[i - 1] ?? null;
    delete this.lastAgent[id];
    if (this.editingWsId() === id) this.editingWsId.set(null);
    if (list[i].agents.some((a) => a.id === this.editingId())) this.editingId.set(null);
    this.workspaces.set(list.filter((w) => w.id !== id));
    if (!shown) return;
    // The backend selected the same neighbour when it removed the workspace.
    this.selectedWorkspaceId.set(next?.id ?? null);
    this.selectedId.set(this.agentFor(next?.id ?? null));
  }

  /** Remove an agent row; if it was selected, select the next (else previous, else none) in its workspace. */
  private dropAgent(agentId: string): void {
    const ws = this.workspaceOf(agentId);
    if (!ws) return;
    const i = ws.agents.findIndex((a) => a.id === agentId);
    const next = ws.agents[i + 1] ?? ws.agents[i - 1] ?? null;
    if (this.lastAgent[ws.id] === agentId) delete this.lastAgent[ws.id];
    if (this.editingId() === agentId) this.editingId.set(null);
    this.workspaces.update((l) =>
      l.map((w) => (w.id === ws.id ? { ...w, agents: w.agents.filter((a) => a.id !== agentId) } : w)),
    );
    if (this.selectedId() === agentId) this.select(ws.id === this.removingWs ? null : (next?.id ?? null));
  }

  private patchAgent(agentId: string, patch: Partial<AgentDto>): void {
    this.workspaces.update((l) =>
      l.map((w) => ({
        ...w,
        agents: w.agents.map((a) => (a.id === agentId ? { ...a, ...patch } : a)),
      })),
    );
  }

  private setStatus(agentId: string, status: string): void {
    this.liveStatus.set(agentId, { status, seq: this.stateSeq });
    this.patchAgent(agentId, { status });
  }
}
