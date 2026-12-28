import { ChangeDetectionStrategy, Component, computed, DestroyRef, effect, ElementRef, inject, input, output, signal, untracked, viewChild } from '@angular/core';
import { AgentIconComponent } from '../agent-icon.component';
import { AgentDto, NewAgentKind, SubagentDto, WorkspaceDto } from '../api.service';
import { BurnerAnchorDirective } from '../burner-popup';
import { BurnerRowComponent } from '../burner-row.component';
import { Burner } from '../burners';
import { HeatService } from '../heat.service';
import { NewAgentMenuComponent } from '../new-agent-menu.component';
import { OverviewPanelComponent } from './overview-panel.component';
import { OverviewViewService } from './overview-view.service';
import { ServerCalls } from './server-calls.service';
import { columnsFor, deal, matches, wallBoxes, WallContext, wallCounts, WallFilter } from './wall';

/** What the app knows of an agent that its state does not say. */
export interface OverviewHost extends Pick<WallContext, 'elapsed' | 'reason' | 'tabOpen'> {
  /** Its working subagents that have no tab. */
  burners(a: AgentDto): Burner[];
  /** Its finished ones that are still listed. */
  finished(a: AgentDto): number;
  /** The machine a workspace is on; null for this Mac. */
  machine(ws: WorkspaceDto): string | null;
  leadName(a: AgentDto): string | null;
  hasTeammates(a: AgentDto): boolean;
}

const FILTERS: [WallFilter, string][] = [
  ['all', 'All'],
  ['needs_you', 'Need you'],
  ['quiet', 'Quiet'],
  ['working', 'Working'],
  ['done', 'Done'],
];

/** Every workspace and its agents on one screen (docs/design/overview-mock.html). */
@Component({
  selector: 'hmx-overview',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [AgentIconComponent, BurnerAnchorDirective, BurnerRowComponent, NewAgentMenuComponent, OverviewPanelComponent],
  host: { '(window:resize)': 'width.set(windowWidth())' },
  template: `
    <div class="wall">
      <div class="bar">
        <div class="hmx-seg" role="group" aria-label="Show">
          @for (k of filters; track k[0]) {
            <button type="button" [attr.aria-pressed]="filter() === k[0]" (click)="filter.set(k[0])">
              {{ k[1] }} <span class="n mono" [class.needs]="k[0] === 'needs_you' && counts().needs_you">{{ counts()[k[0]] }}</span>
            </button>
          }
        </div>
        <label class="find">
          <svg aria-hidden="true" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>
          <input #box type="text" aria-label="Filter agents and workspaces" placeholder="Filter…" autocomplete="off" autocapitalize="off" autocorrect="off" spellcheck="false" [value]="text()" (input)="text.set(box.value)" (keydown.escape)="clear($event)" />
        </label>
      </div>
      <div class="cols">
        @for (col of columns(); track $index) {
          <div class="col">
            @for (b of col; track b.ws.id) {
              <section [attr.aria-label]="b.ws.name">
                <header>
                  <button type="button" class="ws" [title]="'Open ' + b.ws.name" (click)="openWorkspace.emit(b.ws.id)">{{ b.ws.name }}</button>
                  @if (host().machine(b.ws); as m) { <span class="mach mono">{{ m }}</span> }
                  <span class="sp"></span>
                  <hmx-new-agent-menu floating [simulators]="simulators()" (pick)="create.emit({ workspaceId: b.ws.id, kind: $event })" (simulator)="createSim.emit(b.ws.id)" />
                </header>
                @for (r of b.shown; track r.agent.id) {
                  <div class="row" [class.under]="r.under" [class.ask]="r.state === 'needs_you'" [class.dim]="r.state === 'idle' || r.state === 'done'" [class.on]="view.panel() === r.agent.id">
                    <button type="button" class="pick" [attr.data-agent]="r.agent.id" [attr.aria-pressed]="view.panel() === r.agent.id" (click)="toggle(r.agent.id)" (dblclick)="openAgent.emit(r.agent.id)">
                      <hmx-agent-icon [agent]="r.agent" [connecting]="false" [heat]="heats.tabHeat(r.agent)" />
                      <span class="txt">
                        <span class="nm" [title]="r.agent.name">{{ r.agent.name }}</span>
                        <span class="line" [class.mono]="r.state !== 'needs_you'">{{ r.line }}</span>
                      </span>
                    </button>
                    @let subs = host().burners(r.agent);
                    @let over = host().finished(r.agent);
                    @if (subs.length || over) {
                      <hmx-burner-row [burners]="subs" [finished]="over" [hmxBurnerAnchor]="r.agent.id" />
                    }
                    <span class="time mono" [class.warn]="r.state === 'needs_you' || r.state === 'quiet'">{{ r.time }}</span>
                  </div>
                } @empty {
                  @if (narrowed()) { <p class="none">None here</p> }
                }
              </section>
            }
          </div>
        }
      </div>
    </div>
    @if (open(); as o) {
      <hmx-overview-panel
        [agent]="o.agent"
        [where]="o.where"
        [machine]="o.machine"
        [leadName]="host().leadName(o.agent)"
        [hasTeammates]="host().hasTeammates(o.agent)"
        (jump)="openAgent.emit(o.agent.id)"
        (login)="login.emit(o.agent)"
        (messageLead)="messageLead.emit({ lead: o.agent, sub: $event })"
      />
    }
  `,
  styles: `
    :host { position: absolute; inset: 0; z-index: 22; display: flex; background: var(--pane-bg); outline: none; user-select: none; -webkit-user-select: none; }
    button { font: inherit; color: inherit; cursor: default; }
    .wall { flex: 1 1 0; min-width: 0; overflow-y: auto; box-sizing: border-box; padding: 16px 20px 24px; display: flex; flex-direction: column; gap: 16px; }
    .bar { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 12px; }
    .bar .hmx-seg > button { min-width: 0; padding: 0 9px; }
    .n { margin-left: 3px; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .n.needs { color: var(--st-needs-you); }
    .find { display: flex; align-items: center; gap: 8px; box-sizing: border-box; width: 180px; height: 30px; padding: 0 10px; border: 1px solid var(--border); border-radius: 8px; color: var(--text-3); }
    .find:focus-within { border-color: var(--accent); }
    .find svg { flex: none; }
    .find input { flex: 1; min-width: 0; padding: 0; border: 0; outline: 0; background: transparent; font: inherit; font-size: calc(12.5px * var(--text-scale, 1)); color: var(--text); }
    .find input::placeholder { color: var(--text-3); opacity: 1; }
    .cols { display: flex; align-items: flex-start; gap: 12px; }
    .col { flex: 1 1 0; min-width: 0; display: flex; flex-direction: column; gap: 12px; }
    section { min-width: 0; display: flex; flex-direction: column; gap: 2px; padding: 8px; background: var(--sidebar-bg); border: 1px solid var(--hairline); border-radius: 10px; --icon-cut: var(--sidebar-bg); }
    header { display: flex; align-items: center; gap: 2px; height: 30px; padding-left: 4px; margin-bottom: 4px; }
    .ws { min-width: 0; height: 26px; padding: 0 8px; border: 0; border-radius: 6px; background: transparent; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .ws:hover { background: var(--button-hover); }
    .mach { flex: none; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .sp { flex: 1 1 0; }
    .row { display: flex; align-items: center; gap: 10px; padding-right: 12px; border-radius: 8px; }
    .row:hover { background: var(--hover); --icon-cut: var(--hover); }
    .row.under { padding-left: 16px; }
    .row.ask { background: var(--needs-you-bg); box-shadow: inset 0 0 0 1px var(--needs-you-line); --icon-cut: var(--needs-you-bg); }
    .row.on { background: var(--selected); --icon-cut: var(--selected); }
    .pick { flex: 1; min-width: 0; min-height: 32px; padding: 5px 0 5px 12px; display: flex; align-items: center; gap: 12px; border: 0; border-radius: 8px; background: transparent; text-align: left; }
    :is(.pick, .ws):focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .txt { flex: 1; min-width: 0; display: flex; flex-direction: column; }
    .nm, .line { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .nm { font-size: calc(13px * var(--text-scale, 1)); color: var(--text); }
    .dim .nm { color: var(--text-2); }
    .line { font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); }
    .line.mono { font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .time { flex: none; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); font-variant-numeric: tabular-nums; }
    .time.warn { color: var(--st-needs-you); }
    .none { margin: 0; padding: 2px 12px 6px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
  `,
})
export class OverviewComponent {
  readonly workspaces = input.required<WorkspaceDto[]>();
  readonly now = input.required<number>();
  readonly host = input.required<OverviewHost>();
  /** Simulators can be opened here. */
  readonly simulators = input(false);
  readonly openWorkspace = output<string>();
  readonly openAgent = output<string>();
  readonly create = output<{ workspaceId: string; kind: NewAgentKind }>();
  readonly createSim = output<string>();
  readonly login = output<AgentDto>();
  readonly messageLead = output<{ lead: AgentDto; sub: SubagentDto }>();

  protected readonly heats = inject(HeatService);
  protected readonly view = inject(OverviewViewService);
  private readonly calls = inject(ServerCalls);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  private readonly panel = viewChild(OverviewPanelComponent);
  protected readonly filters = FILTERS;
  protected readonly filter = signal<WallFilter>('all');
  protected readonly text = signal('');
  protected readonly width = signal(window.innerWidth);

  /** A filter is on: a box says so when nothing in it matches. */
  protected readonly narrowed = computed(() => this.filter() !== 'all' || !!this.text().trim());
  private readonly boxes = computed(() => {
    const now = this.now();
    const { elapsed, reason, tabOpen } = this.host();
    return wallBoxes(this.workspaces(), { now, lastActions: this.calls.lastActions(), elapsed, reason, tabOpen, quiet: (a) => this.heats.tabQuiet(a, now) });
  });
  protected readonly counts = computed(() => wallCounts(this.boxes()));
  protected readonly columns = computed(() => {
    const [filter, text] = [this.filter(), this.text()];
    const boxes = this.boxes().map((b) => ({ ws: b.ws, shown: b.rows.filter((r) => matches(r, b, filter, text)) }));
    return deal(boxes, columnsFor(this.width()));
  });

  /** The agent in the side panel. */
  protected readonly open = computed(() => {
    const id = this.view.panel();
    for (const ws of id ? this.workspaces() : []) {
      const agent = ws.agents.find((a) => a.id === id);
      if (!agent) continue;
      const machine = this.host().machine(ws);
      return { agent, machine, where: machine ? `${ws.name} · ${machine}` : ws.name };
    }
    return null;
  });

  constructor() {
    inject(DestroyRef).onDestroy(this.calls.watchActions());
    // Its agent was removed.
    effect(() => {
      if (this.view.panel() && !this.open()) untracked(() => this.view.panel.set(null));
    });
    // The panel went away with the keyboard in it: back to the row it was opened from.
    let was: string | null = null;
    effect(() => {
      const id = this.view.panel();
      const from = was;
      was = id;
      if (id || !from || !this.el.querySelector('hmx-overview-panel')?.contains(document.activeElement)) return;
      this.el.querySelector<HTMLElement>(`[data-agent="${from}"]`)?.focus();
    });
  }

  /** A row's click: open it in the panel; the open one closes it. */
  protected toggle(id: string): void {
    if (this.view.panel() === id) this.view.panel.set(null);
    else this.view.show(id);
  }

  /** Esc: one step back in the panel. False when it is not open. */
  back(): boolean {
    this.panel()?.back();
    return !!this.panel();
  }

  protected windowWidth(): number {
    return window.innerWidth;
  }

  /** With text in it the filter takes Esc; empty, Esc closes Overview. */
  protected clear(e: Event): void {
    if (!this.text()) return;
    e.preventDefault();
    this.text.set('');
  }
}
