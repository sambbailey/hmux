import { Component, OnDestroy, OnInit, computed, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { AgentDto, AgmenApi, WorkspaceDto } from './api.service';
import { TerminalPaneComponent } from './terminal-pane.component';
import { statusLabel } from './status';

const COLORS: Record<string, string> = {
  running: '#4c8dff',
  needs_you: '#f5a623',
  done: '#3ecf6e',
  idle: '#6b6f76',
  stopped: '#e5484d',
};

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

@Component({
  selector: 'app-root',
  imports: [FormsModule, TerminalPaneComponent],
  template: `
    @if (!workspace()) {
      <form class="create" (submit)="create($event)">
        <h1>Agmen</h1>
        <label><span>Name</span><input name="name" [(ngModel)]="formName" /></label>
        <label><span>Folder path</span><input name="path" [(ngModel)]="formPath" /></label>
        <button type="submit" class="primary">Create</button>
        @if (error(); as e) {
          <div class="error">{{ e }}</div>
        }
      </form>
    } @else {
      <div class="layout">
        <aside>
          <div class="ws">{{ workspace()!.name }}</div>
          <button type="button" class="new" (click)="newAgent()">+ New agent</button>
          @if (error(); as e) {
            <div class="error">{{ e }}</div>
          }
          <ul>
            @for (a of workspace()!.agents; track a.id) {
              <li class="row" [class.selected]="a.id === selectedId()" (click)="select(a.id)">
                <span class="dot" [class.pulse]="a.status === 'needs_you'" [style.background]="color(a.status)"></span>
                <span class="name">{{ a.name }}</span>
                <span class="status">{{ label(a.status) }}</span>
              </li>
            }
          </ul>
          @if (version(); as v) {
            <div class="version">v{{ v }}</div>
          }
        </aside>
        <main>
          @if (selectedId(); as id) {
            @for (k of [id]; track k) {
              <agm-terminal-pane [agentId]="k" />
            }
          }
        </main>
      </div>
    }
  `,
  styles: [
    `
      :host { display: block; height: 100%; color: #d8d9dc; background: #1b1c1f; }
      .layout { display: flex; height: 100%; }
      aside {
        width: 220px; flex: none; padding: 10px 8px; box-sizing: border-box; overflow: auto;
        display: flex; flex-direction: column; background: #1b1c1f; border-right: 1px solid #2c2d31;
        user-select: none; -webkit-user-select: none; cursor: default;
      }
      .ws { font-size: 11px; font-weight: 600; letter-spacing: 0.06em; text-transform: uppercase; color: #8a8d93; padding: 4px 8px 8px; }
      button { font: inherit; color: inherit; cursor: default; }
      .new {
        width: 100%; padding: 6px 8px; border-radius: 6px; border: 1px solid #2c2d31;
        background: #232428; text-align: left; color: #b9bbc0;
      }
      .new:hover { background: #2a2b30; color: #d8d9dc; }
      .new:active { background: #303136; }
      ul { list-style: none; padding: 0; margin: 8px 0; display: flex; flex-direction: column; gap: 2px; }
      li { display: flex; align-items: center; gap: 8px; padding: 6px 8px; border-radius: 6px; cursor: default; }
      li:hover { background: #25262a; }
      li.selected { background: rgba(76, 141, 255, 0.16); }
      .dot { width: 8px; height: 8px; border-radius: 50%; flex: none; }
      .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
      .status { color: #8a8d93; font-size: 11px; flex: none; }
      .pulse { animation: pulse 1.6s ease-in-out infinite; }
      @keyframes pulse { 0%, 100% { opacity: 1; } 50% { opacity: 0.35; } }
      @media (prefers-reduced-motion: reduce) { .pulse { animation: none; } }
      .version { margin-top: auto; padding: 0 8px; color: #8a8d93; font-size: 11px; }
      main { flex: 1; min-width: 0; min-height: 0; height: 100%; box-sizing: border-box; padding: 6px; background: var(--pane-bg, #1e1e1e); }
      .error { color: #e5484d; white-space: pre-wrap; padding: 4px 8px; font-size: 12px; }
      .create {
        display: flex; flex-direction: column; gap: 12px; box-sizing: border-box;
        width: 360px; max-width: calc(100vw - 32px); padding: 24px; border-radius: 10px;
        background: #232428; border: 1px solid #2c2d31; position: absolute; top: 50%; left: 50%;
        transform: translate(-50%, -50%);
      }
      .create h1 { margin: 0 0 4px; font-size: 18px; font-weight: 600; }
      label { display: flex; flex-direction: column; gap: 4px; font-size: 12px; color: #8a8d93; }
      input {
        font: inherit; font-size: 13px; color: #d8d9dc; background: #1b1c1f; border: 1px solid #34353a;
        border-radius: 6px; padding: 6px 8px; outline: none;
      }
      input:focus { border-color: #4c8dff; }
      .primary { padding: 7px 10px; border-radius: 6px; border: none; background: #4c8dff; color: #fff; font-weight: 500; }
      .primary:hover { background: #6199ff; }
      .new:focus-visible, .primary:focus-visible { outline: 2px solid #4c8dff; outline-offset: 1px; }
    `,
  ],
})
export class AppComponent implements OnInit, OnDestroy {
  private readonly api = inject(AgmenApi);
  readonly workspaces = signal<WorkspaceDto[]>([]);
  readonly selectedId = signal<string | null>(null);
  readonly error = signal<string | null>(null);
  readonly version = signal<string | null>(null);
  readonly workspace = computed(() => this.workspaces()[0] ?? null);
  formName = '';
  formPath = '';
  private unlisteners: (() => void)[] = [];
  private destroyed = false;

  async ngOnInit(): Promise<void> {
    const subs = await Promise.all([
      this.api.onAgentStatus((e) => this.setStatus(e.agentId, e.status)),
      this.api.onFocusAgent((e) => this.selectedId.set(e.agentId)),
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
    return COLORS[status] ?? '#6b6f76';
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

  private setStatus(agentId: string, status: string): void {
    this.workspaces.update((l) =>
      l.map((w) => ({
        ...w,
        agents: w.agents.map((a) => (a.id === agentId ? { ...a, status } : a)),
      })),
    );
  }
}
