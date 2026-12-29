import { ChangeDetectionStrategy, Component, computed, DestroyRef, effect, ElementRef, inject, input, output, signal, untracked, viewChild } from '@angular/core';
import { AgentIconComponent } from '../agent-icon.component';
import { AgentDto, AgentId, NewAgentKind, SubagentDto, WorkspaceDto } from '../api.service';
import { BurnerAnchorDirective } from '../burner-popup';
import { BurnerRowComponent } from '../burner-row.component';
import { Burner } from '../burners';
import { HeatService } from '../heat.service';
import { ago } from '../notifications.service';
import { AGENT_IDS } from '../agent-setup.service';
import { NewAgentMenuComponent } from '../new-agent-menu.component';
import { OverviewPanelComponent } from './overview-panel.component';
import { OverviewViewService } from './overview-view.service';
import { ServerCalls } from './server-calls.service';
import { Reply } from '../open-question';
import { LOCAL } from '../transport-routing';
import { OpenQuestionsService } from './open-questions.service';
import { columnsFor, deal, matches, ticketMatches, wallBoxes, WallContext, wallCounts, WallFilter, WallRow } from './wall';
import { WallAskComponent } from './wall-ask.component';
import { Asked, atWorkOnTickets, withQuestions } from './wall-questions';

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

/** An answer given in a row. */
interface Note {
  row: string;
  key: string;
  text: string;
  /** Shown by itself for a while; else only while its question is. */
  gone: Asked | null;
}

/** How long "Already answered" shows. */
const GONE_MS = 4_000;
/** An answered row makes way for the next one: no answer goes anywhere for this long, so a double click cannot reach that. */
const SETTLE_MS = 400;
/** The side panel's least width, and what it leaves the wall. */
const PANEL_MIN = 360;
const WALL_MIN = 420;
/** A second click this soon, this near, belongs to the first. */
const DOUBLE_MS = 500;
const DOUBLE_PX = 5;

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
  imports: [AgentIconComponent, BurnerAnchorDirective, BurnerRowComponent, NewAgentMenuComponent, OverviewPanelComponent, WallAskComponent],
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
                  <hmx-new-agent-menu floating [agents]="b.ws.connectionId ? every : agents()" (addAgent)="addAgent.emit()" (opened)="menuOpened.emit()" [simulators]="simulators()" (pick)="create.emit({ workspaceId: b.ws.id, kind: $event })" (simulator)="createSim.emit(b.ws.id)" />
                </header>
                @for (t of b.tickets; track t.q.key) {
                  <div class="row ticket ask">
                    <div class="top">
                      <button type="button" class="pick" (click)="toTicket(t)">
                        <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true"><rect x="2" y="3" width="12" height="10" rx="2" stroke="currentColor" stroke-width="1.6"/><path d="M5 7h6M5 10h3.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/></svg>
                        <span class="nm"><span class="mono id">{{ t.q.from }}</span> {{ titleOfTicket(t) }}</span>
                      </button>
                      <span class="time mono warn">{{ since(t) }}</span>
                    </div>
                    <hmx-wall-ask [asks]="[t]" [note]="noteOf(t.q.key, t)" [busy]="held() > 0 || busy().has(t.q.key)" (reply)="answer(t.q.key, $event.asked, $event.reply)" (ticket)="toTicket(t)" />
                  </div>
                }
                @for (r of b.shown; track r.agent.id) {
                  <div class="row" [class.under]="r.under" [class.ask]="r.state === 'needs_you'" [class.dim]="r.state === 'idle' || r.state === 'done'" [class.on]="view.panel() === r.agent.id">
                    <div class="top">
                    <button type="button" class="pick" [attr.data-agent]="r.agent.id" [attr.aria-pressed]="view.panel() === r.agent.id" (click)="pick($event, r.agent.id)">
                      <hmx-agent-icon [agent]="r.agent" [connecting]="false" [heat]="heats.tabHeat(r.agent)" />
                      <span class="txt">
                        <span class="nm" [title]="r.agent.name">{{ r.agent.name }}</span>
                        @if (!r.asks) { <span class="line" [class.mono]="r.state !== 'needs_you'">{{ r.line }}</span> }
                      </span>
                    </button>
                    @let subs = host().burners(r.agent);
                    @let over = host().finished(r.agent);
                    @if (subs.length || over) {
                      <hmx-burner-row [burners]="subs" [finished]="over" [hmxBurnerAnchor]="r.agent.id" />
                    }
                    <span class="time mono" [class.warn]="r.state === 'needs_you' || r.state === 'quiet'">{{ r.time }}</span>
                    </div>
                    @let note = noteOf(r.agent.id, r.asks?.[0]);
                    @let opens = toOpen(r, b.ws);
                    @if (r.asks || note || opens) {
                      <hmx-wall-ask [asks]="r.asks ?? []" [who]="whoAsks(r, b.ws)" [note]="note" [busy]="held() > 0 || busy().has(r.agent.id)" [inPanel]="view.panel() === r.agent.id" [opens]="opens"
                        (reply)="answer(r.agent.id, $event.asked, $event.reply)" (panel)="view.show(r.agent.id)" (jump)="openAgent.emit(r.agent.id)" />
                    }
                  </div>
                }
                @if (narrowed() && !b.shown.length && !b.tickets.length) { <p class="none">None here</p> }
              </section>
            }
          </div>
        }
      </div>
    </div>
    @if (open(); as o) {
      @if (beside()) {
        <div
          class="split"
          [class.dragging]="dragging()"
          [style.right.px]="panelWidth() - 3"
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize side panel"
          tabindex="0"
          [attr.aria-valuenow]="panelWidth()"
          [attr.aria-valuemin]="PANEL_MIN"
          [attr.aria-valuemax]="panelMax()"
          title="Drag to resize · double-click to reset"
          (pointerdown)="startResize($event)"
          (dblclick)="view.setShare(null)"
          (keydown.arrowleft)="$event.preventDefault(); resizeTo(panelWidth() + 16)"
          (keydown.arrowright)="$event.preventDefault(); resizeTo(panelWidth() - 16)"
        ></div>
      }
      <hmx-overview-panel
        [style.flex-basis.px]="panelWidth()"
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
    .split { position: absolute; top: 0; bottom: 0; width: 6px; z-index: 5; cursor: col-resize; touch-action: none; outline: none; }
    .split::after { content: ''; position: absolute; inset: 0 2.5px; transition: background 120ms var(--ease); }
    .split:is(:hover, .dragging, :focus-visible)::after { background: var(--accent); }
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
    .row { border-radius: 8px; }
    .top { display: flex; align-items: center; gap: 10px; padding-right: 12px; }
    .ticket svg { flex: none; color: var(--text-2); }
    .ticket .nm { flex: 1; min-width: 0; }
    .id { font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); }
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
  /** The added agents. */
  readonly agents = input<readonly AgentId[]>(AGENT_IDS);
  /** A remote box offers them all: `agents` is about this Mac. */
  protected readonly every = AGENT_IDS;
  readonly addAgent = output<void>();
  /** A + menu opened. */
  readonly menuOpened = output<void>();
  /** Simulators can be opened here. */
  readonly simulators = input(false);
  readonly openWorkspace = output<string>();
  readonly openAgent = output<string>();
  readonly openTicket = output<{ workspaceId: string; ticketId: number }>();
  readonly create = output<{ workspaceId: string; kind: NewAgentKind }>();
  readonly createSim = output<string>();
  readonly login = output<AgentDto>();
  readonly messageLead = output<{ lead: AgentDto; sub: SubagentDto }>();

  protected readonly heats = inject(HeatService);
  protected readonly view = inject(OverviewViewService);
  private readonly calls = inject(ServerCalls);
  private readonly questions = inject(OpenQuestionsService);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  private readonly panel = viewChild(OverviewPanelComponent);
  protected readonly filters = FILTERS;
  protected readonly filter = signal<WallFilter>('all');
  protected readonly text = signal('');
  protected readonly width = signal(window.innerWidth);
  /** The panel is next to the wall; in a narrow window it covers it. */
  protected readonly beside = computed(() => this.width() >= 900);
  protected readonly PANEL_MIN = PANEL_MIN;
  protected readonly panelMax = computed(() => this.width() - WALL_MIN);
  protected readonly panelWidth = computed(() => {
    const share = this.view.share();
    return this.clamped(share === null ? Math.max(440, this.width() * 0.4) : this.width() * share);
  });
  protected readonly dragging = signal(false);

  /** A filter is on: a box says so when nothing in it matches. */
  protected readonly narrowed = computed(() => this.filter() !== 'all' || !!this.text().trim());
  private readonly boxes = computed(() => {
    const now = this.now();
    const { elapsed, reason, tabOpen } = this.host();
    const open = this.questions.open();
    const boxes = wallBoxes(atWorkOnTickets(this.workspaces(), open), { now, lastActions: this.calls.lastActions(), elapsed, reason, tabOpen, quiet: (a) => this.heats.tabQuiet(a, now) });
    return withQuestions(boxes, open, now);
  });
  protected readonly counts = computed(() => wallCounts(this.boxes()));
  protected readonly columns = computed(() => {
    const [filter, text] = [this.filter(), this.text()];
    const notes = this.notes();
    const boxes = this.boxes().map((b) => ({
      ws: b.ws,
      tickets: [...notes.flatMap((n) => (n.gone?.q.kind === 'ticket' && n.gone.q.workspaceId === b.ws.id ? [n.gone] : [])), ...(b.tickets ?? []).filter((t) => ticketMatches(t, b, filter, text))],
      shown: b.rows.filter((r) => matches(r, b, filter, text) || notes.some((n) => n.gone && n.row === r.agent.id)),
    }));
    return deal(boxes, columnsFor(this.open() && this.beside() ? this.width() - this.panelWidth() : this.width()));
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
    const destroy = inject(DestroyRef);
    destroy.onDestroy(this.calls.watchActions());
    destroy.onDestroy(this.questions.watch());
    destroy.onDestroy(() => this.stopDrag?.());
    // The panel opens on the first click and the wall moves: the second lands on whatever is there now.
    const second = (e: MouseEvent) => {
      const first = this.picked;
      this.picked = null;
      if (!first || !e.detail || Math.abs(e.clientX - first.x) > DOUBLE_PX || Math.abs(e.clientY - first.y) > DOUBLE_PX) return;
      if (e.detail < 2 && performance.now() - first.at > DOUBLE_MS) return;
      e.preventDefault();
      e.stopPropagation();
      this.openAgent.emit(first.id);
    };
    this.el.addEventListener('click', second, true);
    destroy.onDestroy(() => this.el.removeEventListener('click', second, true));
    destroy.onDestroy(() => this.timers.forEach(clearTimeout));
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

  private clamped(px: number): number {
    return Math.round(Math.min(this.panelMax(), Math.max(PANEL_MIN, px)));
  }

  protected resizeTo(px: number): void {
    this.view.setShare(this.clamped(px) / this.width());
  }

  protected startResize(e: PointerEvent): void {
    if (e.button !== 0) return;
    e.preventDefault();
    this.stopDrag?.();
    const [x0, w0] = [e.clientX, this.panelWidth()];
    const move = (ev: PointerEvent) => this.resizeTo(w0 + x0 - ev.clientX);
    const ends = ['pointerup', 'pointercancel'];
    this.stopDrag = () => {
      window.removeEventListener('pointermove', move);
      for (const end of ends) window.removeEventListener(end, this.stopDrag!);
      this.dragging.set(false);
      this.stopDrag = undefined;
    };
    this.dragging.set(true);
    window.addEventListener('pointermove', move);
    for (const end of ends) window.addEventListener(end, this.stopDrag);
  }
  private stopDrag: (() => void) | undefined;

  /** The last click on a row. */
  private picked: { id: string; at: number; x: number; y: number } | null = null;

  /** Open it in the panel; the open one closes it. */
  protected pick(e: MouseEvent, id: string): void {
    this.picked = e.detail ? { id, at: performance.now(), x: e.clientX, y: e.clientY } : null;
    if (this.view.panel() === id) this.view.panel.set(null);
    else this.view.show(id);
  }

  /** Rows whose answer is on its way. */
  protected readonly busy = signal<ReadonlySet<string>>(new Set());
  /** Answers just given anywhere on the wall. */
  protected readonly held = signal(0);
  private readonly notes = signal<Note[]>([]);
  private readonly timers = new Set<ReturnType<typeof setTimeout>>();

  protected noteOf(row: string, asked: Asked | undefined): string | null {
    return this.notes().find((n) => n.row === row && (n.gone || n.key === asked?.q.key))?.text ?? null;
  }

  /** `row` is the agent's id, or a ticket question's key. The answer goes to the question that was on screen. */
  protected async answer(row: string, asked: Asked, reply: Reply): Promise<void> {
    if (this.held() || this.busy().has(row)) return;
    const key = asked.q.key;
    this.hold();
    this.busy.update((b) => new Set(b).add(row));
    this.notes.update((l) => l.filter((n) => n.row !== row));
    const last = document.activeElement?.closest('.row');
    const inRow = !!last && this.el.contains(last);
    const free = () => this.busy.update((b) => new Set([...b].filter((id) => id !== row)));
    try {
      if ((await this.questions.answer(asked.connection, key, reply)) === 'gone') {
        const note: Note = { row, key, text: 'Already answered', gone: asked };
        this.notes.update((l) => [...l, note]);
        this.later(GONE_MS, () => this.notes.update((l) => l.filter((n) => n !== note)));
      }
      this.hold();
      this.later(SETTLE_MS, () => {
        free();
        // Its button went with the question.
        if (inRow && last.isConnected && (!document.activeElement || document.activeElement === document.body)) last.querySelector<HTMLElement>('.pick')?.focus();
      });
    } catch (e) {
      this.notes.update((l) => [...l, { row, key, text: String(e), gone: null }]);
      free();
    }
  }

  private hold(): void {
    this.held.update((n) => n + 1);
    this.later(SETTLE_MS, () => this.held.update((n) => n - 1));
  }

  private later(ms: number, run: () => void): void {
    const t = setTimeout(() => (this.timers.delete(t), run()), ms);
    this.timers.add(t);
  }

  /** It needs you and nothing of it can be answered here: a terminal's own prompt, or a chat on an older hmux. */
  protected toOpen(r: WallRow, ws: WorkspaceDto): boolean {
    return r.state === 'needs_you' && !r.asks && (r.agent.kind !== 'acp' || !this.questions.heard().has(ws.connectionId ?? LOCAL));
  }

  /** The subagent's name, when it is not the row's agent that asks. */
  protected whoAsks(r: WallRow, ws: WorkspaceDto): string | null {
    const id = r.asks?.[0].q.agentId;
    return !id || id === r.agent.id ? null : (ws.agents.find((a) => a.id === id)?.name ?? null);
  }

  protected toTicket(a: Asked): void {
    if (a.q.kind !== 'ticket') return;
    const { workspaceId, ticketId } = a.q;
    if (ticketId === undefined) this.openWorkspace.emit(workspaceId);
    else this.openTicket.emit({ workspaceId, ticketId });
  }

  protected titleOfTicket(a: Asked): string {
    return a.q.kind === 'ticket' ? (a.q.ticketTitle ?? '') : '';
  }

  protected since(a: Asked): string {
    return ago(a.q.askedMs, this.now());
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
