import { Component, OnDestroy, OnInit, computed, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { AgentDto, AgmenApi, WorkspaceDto } from './api.service';
import { TerminalPaneComponent } from './terminal-pane.component';

const COLORS: Record<string, string> = {
  running: 'blue',
  needs_you: 'orange',
  done: 'green',
  idle: 'grey',
  stopped: 'red',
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
        <label>Name <input name="name" [(ngModel)]="formName" /></label>
        <label>Folder path <input name="path" [(ngModel)]="formPath" /></label>
        <button type="submit">Create</button>
        @if (error(); as e) {
          <div class="error">{{ e }}</div>
        }
      </form>
    } @else {
      <div class="layout">
        <aside>
          <div class="ws">{{ workspace()!.name }}</div>
          <button type="button" (click)="newAgent()">New agent</button>
          @if (error(); as e) {
            <div class="error">{{ e }}</div>
          }
          <ul>
            @for (a of workspace()!.agents; track a.id) {
              <li class="row" [class.selected]="a.id === selectedId()" (click)="select(a.id)">
                <span class="dot" [style.color]="color(a.status)">●</span>
                {{ a.name }} — {{ a.status }}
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
      :host { display: block; height: 100vh; }
      .layout { display: flex; height: 100vh; }
      aside { width: 220px; flex: none; padding: 8px; box-sizing: border-box; overflow: auto; display: flex; flex-direction: column; }
      .version { margin-top: auto; color: #888; font-size: 11px; }
      main { flex: 1; min-width: 0; height: 100vh; box-sizing: border-box; padding: 6px; background: #000; }
      ul { list-style: none; padding: 0; margin: 8px 0; }
      li { cursor: pointer; padding: 2px 0; }
      li.selected { font-weight: bold; }
      .error { color: #c00; white-space: pre-wrap; }
      .create { display: flex; flex-direction: column; gap: 8px; padding: 16px; max-width: 400px; }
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
    return COLORS[status] ?? 'grey';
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
