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
import { FormsModule } from '@angular/forms';
import { AgentDto, AgmenApi, WorkspaceDto } from './api.service';
import { TerminalPaneComponent } from './terminal-pane.component';
import { statusLabel } from './status';
import { AgentMenuAction, AgentMenuService } from './agent-menu.service';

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

@Component({
  selector: 'app-root',
  imports: [FormsModule, TerminalPaneComponent],
  host: { '[class.mac]': 'mac' },
  template: `
    @if (!workspace()) {
      <div class="titlebar-strip" data-tauri-drag-region></div>
      <form class="create" (submit)="create($event)">
        <h1>Agmen</h1>
        <p class="lede">Add a project folder to start running Claude Code agents in it.</p>
        <label><span>Workspace name</span><input name="name" placeholder="My project" [(ngModel)]="formName" /></label>
        <label><span>Folder path</span><input name="path" placeholder="~/Development/my-project" [(ngModel)]="formPath" /></label>
        <button type="submit" class="primary">Create Workspace</button>
        @if (error(); as e) {
          <div class="error">{{ e }}</div>
        }
      </form>
    } @else {
      <div class="layout">
        <aside>
          <div class="titlebar" data-tauri-drag-region></div>
          <div class="ws" data-tauri-drag-region>
            <div class="ws-name" data-tauri-drag-region>{{ workspace()!.name }}</div>
            <div class="ws-path" data-tauri-drag-region [title]="workspace()!.path">{{ workspace()!.path }}</div>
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
          @if (workspace()!.agents.length === 0) {
            <p class="side-empty">No agents yet</p>
          }
          <ul>
            @for (a of workspace()!.agents; track a.id) {
              <li
                class="row"
                [class.selected]="a.id === selectedId()"
                (click)="select(a.id)"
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
          @if (version(); as v) {
            <div class="version">Agmen v{{ v }}</div>
          }
        </aside>
        <main>
          @if (selectedAgent(); as a) {
            <header class="pane-head" data-tauri-drag-region>
              <span class="dot" [class.pulse]="a.status === 'needs_you'" [style.background]="color(a.status)"></span>
              <span class="pane-name" data-tauri-drag-region>{{ a.name }}</span>
              <span class="pane-status" data-tauri-drag-region [class.attn]="a.status === 'needs_you'">{{ label(a.status) }}</span>
              <span class="pane-path" data-tauri-drag-region [title]="workspace()!.path">{{ workspace()!.path }}</span>
            </header>
            <div class="pane-body">
              @for (k of [paneKey(a.id)]; track k) {
                <agm-terminal-pane [agentId]="a.id" />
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
      :host { display: block; position: relative; height: 100%; color: var(--text); background: var(--pane-bg); }
      :host(.mac) { --titlebar-h: 32px; }
      .layout { display: flex; height: 100%; }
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
      :host(.mac) .ws { padding-top: 4px; }
      .ws-name { font-size: 13px; font-weight: 600; color: var(--text); }
      .ws-path {
        margin-top: 2px; font-size: 11px; color: var(--text-3);
        overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
      }
      .section { display: flex; align-items: center; justify-content: space-between; padding: 12px 8px 4px 16px; }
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
      .dot { width: 8px; height: 8px; border-radius: 50%; flex: none; transition: background-color 200ms var(--ease); }
      .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
      li.selected .name { font-weight: 500; }
      .rename {
        flex: 1; min-width: 0; padding: 2px 4px; margin: 0 -4px; font-size: inherit;
        border-radius: 4px; user-select: text; -webkit-user-select: text;
      }
      .status { color: var(--text-3); font-size: 11px; flex: none; }
      li.selected .status:not(.attn) { color: var(--text-2); }
      .side-empty { margin: 4px 16px; font-size: 12px; color: var(--text-3); }
      .pulse { animation: pulse 1.6s ease-in-out infinite; }
      @keyframes pulse { 0%, 100% { opacity: 1; } 50% { opacity: 0.35; } }
      .version { margin-top: auto; padding: 12px 16px; color: var(--text-3); font-size: 11px; }

      /* Pane */
      main { flex: 1; min-width: 0; min-height: 0; height: 100%; display: flex; flex-direction: column; background: var(--pane-bg); }
      .pane-head {
        flex: none; display: flex; align-items: center; gap: 8px; box-sizing: border-box;
        height: max(var(--titlebar-h), 32px); padding: 0 16px; border-bottom: 1px solid var(--hairline);
        user-select: none; -webkit-user-select: none; white-space: nowrap; overflow: hidden;
      }
      .pane-name { font-weight: 600; color: var(--text); overflow: hidden; text-overflow: ellipsis; }
      .pane-status { color: var(--text-3); font-size: 12px; }
      /* After both base rules so it wins: the one state that needs the user. */
      .status.attn, .pane-status.attn { color: var(--st-needs-you); }
      .pane-status.attn { font-weight: 500; }
      .pane-path {
        margin-left: auto; padding-left: 16px; color: var(--text-3); font-size: 11px;
        overflow: hidden; text-overflow: ellipsis;
      }
      .pane-body { flex: 1; min-height: 0; padding: 8px 8px 4px 16px; animation: fade-in 160ms var(--ease); }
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
      .lede { margin: -4px 0 4px; color: var(--text-2); }
      label { display: flex; flex-direction: column; gap: 4px; font-size: 12px; color: var(--text-2); }
      input {
        font: inherit; font-size: 13px; color: var(--text); background: #1a1a1c;
        border: 1px solid var(--field-border); border-radius: 6px; padding: 6px 8px; outline: none;
        transition: border-color 120ms var(--ease), box-shadow 120ms var(--ease);
      }
      input::placeholder { color: var(--text-3); }
      input:focus { border-color: var(--accent); box-shadow: 0 0 0 3px rgba(76, 141, 255, 0.25); }
      .primary {
        padding: 6px 12px; border-radius: 6px; border: none; background: var(--accent-fill); color: #fff;
        font-weight: 500; transition: background-color 120ms var(--ease);
      }
      .create .primary { margin-top: 4px; padding: 8px 12px; }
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
  readonly maxName = MAX_NAME;
  /** Agent whose name is being edited inline. */
  readonly editingId = signal<string | null>(null);
  /** Bumped per agent on restart so its pane remounts and re-attaches. */
  private readonly paneGen = signal<Record<string, number>>({});
  private readonly renameRef = viewChild<ElementRef<HTMLInputElement>>('rename');
  readonly workspaces = signal<WorkspaceDto[]>([]);
  readonly selectedId = signal<string | null>(null);
  readonly error = signal<string | null>(null);
  readonly version = signal<string | null>(null);
  readonly workspace = computed(() => this.workspaces()[0] ?? null);
  readonly selectedAgent = computed(() => {
    const id = this.selectedId();
    return this.workspace()?.agents.find((a) => a.id === id) ?? null;
  });
  readonly mac = IS_MAC;
  formName = '';
  formPath = '';
  private unlisteners: (() => void)[] = [];
  private destroyed = false;

  constructor() {
    // Focus and select the inline rename field when it appears.
    effect(() => {
      const el = this.renameRef()?.nativeElement;
      if (el) {
        el.focus();
        el.select();
      }
    });
  }

  async ngOnInit(): Promise<void> {
    const subs = await Promise.all([
      this.api.onAgentStatus((e) => this.setStatus(e.agentId, e.status)),
      this.api.onFocusAgent((e) => this.selectedId.set(e.agentId)),
      this.api.onAgentRemoved((e) => this.dropAgent(e.agentId)),
      this.api.onAgentUpdated((e) => this.patchAgent(e.agentId, { name: e.name })),
    ]);
    if (this.destroyed) subs.forEach((u) => u());
    else this.unlisteners.push(...subs);
    this.api.appVersion().then((v) => this.version.set(v), () => {});
    const state = await this.api.getState();
    this.workspaces.set(state.workspaces);
    const first = this.workspace()?.agents[0];
    if (first && this.selectedId() === null) this.selectedId.set(first.id);
  }

  ngOnDestroy(): void {
    this.destroyed = true;
    this.unlisteners.forEach((u) => u());
  }

  color(status: string): string {
    return COLORS[status] ?? 'var(--st-idle)';
  }

  label(status: string): string {
    return statusLabel(status);
  }

  select(id: string): void {
    this.selectedId.set(id);
  }

  async create(ev: Event): Promise<void> {
    ev.preventDefault();
    if (!this.formName.trim() || !this.formPath.trim()) return;
    let ws: WorkspaceDto;
    try {
      ws = await this.api.createWorkspace(this.formName.trim(), this.formPath.trim());
    } catch (e) {
      this.error.set(`Could not create workspace: ${errText(e)}`);
      return;
    }
    this.error.set(null);
    this.workspaces.update((l) => [...l, { ...ws, agents: ws.agents ?? [] }]);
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
    this.workspaces.update((l) =>
      l.map((w) => (w.id === ws.id ? { ...w, agents: [...w.agents, agent] } : w)),
    );
    this.selectedId.set(agent.id);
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
          await this.api.restartAgent(agent.id);
          this.patchAgent(agent.id, { status: 'idle' });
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

  private async run(what: string, f: () => Promise<unknown>): Promise<void> {
    try {
      await f();
      this.error.set(null);
    } catch (e) {
      this.error.set(`Could not ${what} agent: ${errText(e)}`);
    }
  }

  /** Remove an agent row; if it was selected, select the next (else previous, else none). */
  private dropAgent(agentId: string): void {
    const agents = this.workspaces().flatMap((w) => w.agents);
    const i = agents.findIndex((a) => a.id === agentId);
    if (i < 0) return;
    if (this.selectedId() === agentId) {
      const next = agents[i + 1] ?? agents[i - 1] ?? null;
      this.selectedId.set(next?.id ?? null);
    }
    if (this.editingId() === agentId) this.editingId.set(null);
    this.workspaces.update((l) =>
      l.map((w) => ({ ...w, agents: w.agents.filter((a) => a.id !== agentId) })),
    );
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
    this.patchAgent(agentId, { status });
  }
}
