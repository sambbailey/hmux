import { ChangeDetectionStrategy, Component, computed, DestroyRef, effect, ElementRef, inject, input, output, signal, untracked, viewChild } from '@angular/core';
import { AGENT_IDS } from '../agent-setup.service';
import { AgentDto, GroupDto, SimTabDto, AgentId, HmuxApi, NewAgentKind, SubagentDto, WorkspaceDto } from '../api.service';
import { Burner } from '../burners';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import type { Reply } from '../open-question';
import { LOCAL } from '../transport-routing';
import { OpenQuestionsService } from './open-questions.service';
import { OpenTicketsService, TicketAt } from './open-tickets.service';
import { OverviewEmptyComponent } from './overview-empty.component';
import { OverviewPanelComponent } from './overview-panel.component';
import { OverviewRailComponent } from './overview-rail.component';
import type { TabHost } from '../side-tab.component';
import { OverviewSidebarComponent } from './overview-sidebar.component';
import type { ResolvedTheme } from '../theme';
import { OverviewViewService } from './overview-view.service';
import { allRows, buildSidebar, NeedCard, numbered, SidebarContext, SidebarModel, WorkRow } from './sidebar-model';

/** What the app knows of an agent that its state does not say. */
export interface OverviewHost extends TabHost, Pick<SidebarContext, 'reason' | 'tabOpen' | 'sims' | 'ticketTabs' | 'twinOf'> {
  /** Tickets finished on a linked remote that are not on this Mac yet. */
  toBring?(ws: WorkspaceDto): number;
  /** The machine a workspace is on; null for this Mac. */
  machine(ws: WorkspaceDto): string | null;
  /** Changes when its terminal has to attach afresh. */
  paneKey(a: AgentDto): string;
  fontSize(): number;
  theme(): ResolvedTheme;
  waitingOnBg(a: AgentDto): boolean;
  leadName(a: AgentDto): string | null;
  hasTeammates(a: AgentDto): boolean;
}

/** What the title bar says of the open agent. */
export interface OverviewTitle {
  ws: WorkspaceDto;
  branch: string | null;
  agent: AgentDto | null;
  name: string;
  ticket: TicketAt | null;
}

/** What came of an answer. */
interface Note {
  key: string;
  text: string;
  /** Its card is gone: shown by itself for a while. */
  gone: NeedCard | null;
}

/** How long "Already answered" shows. */
const GONE_MS = 4_000;
/** After a card goes no answer goes anywhere for this long: a double click cannot reach the one that takes its place. */
const SETTLE_MS = 400;
/** How long to wait for the lists before an agent is picked without them. */
const READY_MS = 600;

/** What to show once `gone` is closed: the next agent in its workspace, else the one before. */
function nextTo(gone: string, before: WorkRow[], rows: WorkRow[]): string | null {
  const i = before.findIndex((r) => r.agent?.id === gone);
  if (i < 0) return null;
  const left = new Set(rows.flatMap((r) => (r.agent?.id ? [r.agent.id] : [])));
  const ids = (l: WorkRow[]) => l.filter((r) => r.ws.id === before[i].ws.id && r.agent && left.has(r.agent.id)).map((r) => r.agent!.id);
  return ids(before.slice(i + 1))[0] ?? ids(before.slice(0, i)).at(-1) ?? null;
}

const same = (a: TicketAt, b: TicketAt) => a.connection === b.connection && a.t.workspaceId === b.t.workspaceId && a.t.id === b.t.id;

/** Every agent in a sidebar, and one of them beside it (docs/design/overview-mock.html). */
@Component({
  selector: 'hmx-overview',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ConfirmDialogComponent, OverviewEmptyComponent, OverviewPanelComponent, OverviewRailComponent, OverviewSidebarComponent],
  host: { '[style.padding-left.px]': 'view.barStart()', '[class.asking]': '!!confirming()' },
  template: `
    @if (view.narrow() || !view.rail()) {
      <hmx-overview-sidebar
        [style.display]="covered() || (view.narrow() && open()) ? 'none' : null"
        [model]="model()" [host]="host()" [now]="now()" [agents]="agents()" [simulators]="simulators()"
        [held]="held() > 0" [busy]="busy()" [notes]="noteTexts()"
        (open)="show($event)" (jump)="openAgent.emit($event)" (reply)="answer($event.card, $event.reply)" (approve)="confirming.set($event)" (openTicket)="toTicket($event)" (closeTab)="closeTab.emit($event)" (restart)="runAgain.emit($event)" (tabMenu)="tabMenu.emit($event)" (tabDown)="tabDown.emit($event)"
        (openWorkspace)="openWorkspace.emit($event)" (create)="create.emit($event)" (createSim)="createSim.emit($event)" (addAgent)="addAgent.emit()" (menuOpened)="menuOpened.emit()"
      />
    } @else {
      <hmx-overview-rail [model]="model()" [host]="host()" (open)="show($event)" (jump)="openAgent.emit($event)" (closeTab)="closeTab.emit($event)" (restart)="runAgain.emit($event)" (tabMenu)="tabMenu.emit($event)" (tabDown)="tabDown.emit($event)" />
    }
    @if (open(); as o) {
      @if (o.away) {
        <p class="away" role="status">Can’t reach {{ o.away }}. This tab carries on there and comes back when it reconnects.</p>
      } @else {
      <hmx-overview-panel
        [agent]="o.agent" [where]="o.where" [path]="o.ws.path" [head]="view.narrow()"
        [paneKey]="host().paneKey(o.agent)" [fontSize]="host().fontSize()" [theme]="host().theme()" [elapsed]="host().elapsed(o.agent)" [waitingOnBg]="host().waitingOnBg(o.agent)" [host]="host()" [covered]="covered()" (runAgain)="runAgain.emit($event)" (ratioChange)="ratioChange.emit({ workspaceId: o.ws.id, change: $event })"
        [leadName]="host().leadName(o.agent)" [hasTeammates]="host().hasTeammates(o.agent)"
        (leave)="leave()" (jump)="openAgent.emit(o.agent.id)" (login)="login.emit($event)" (messageLead)="messageLead.emit($event)"
      />
      }
    } @else if (!view.narrow() && nobody()) {
      <hmx-overview-empty [workspaces]="listedWorkspaces()" [selected]="listedSelected()" [agents]="agents()" (create)="create.emit($event)" />
    }
    @if (confirming(); as c) {
      <hmx-confirm-dialog [title]="mergeTitle(c)" [body]="c.title" confirmLabel="Merge" (confirmed)="merge(c)" (cancelled)="confirming.set(null)" />
    }
  `,
  styles: `
    :host { position: absolute; inset: 0; z-index: 22; box-sizing: border-box; display: flex; background: var(--pane-bg); outline: none; }
    .away { margin: auto; max-width: 46ch; padding: 0 16px; text-align: center; color: var(--text-2); }
    /* Its question lies over the title bar too. */
    :host(.asking) { z-index: 31; }
  `,
})
export class OverviewComponent {
  readonly workspaces = input<WorkspaceDto[]>([]);
  readonly now = input.required<number>();
  readonly host = input.required<OverviewHost>();
  /** The workspace underneath. */
  readonly selected = input<string | null>(null);
  /** Settings or the usage history lies over it. */
  readonly covered = input(false);
  /** The added agents. */
  readonly agents = input<readonly AgentId[]>(AGENT_IDS);
  readonly addAgent = output<void>();
  /** A + menu opened. */
  readonly menuOpened = output<void>();
  /** Simulators can be opened here. */
  readonly simulators = input(false);
  readonly openWorkspace = output<string>();
  /** A ticket's or a simulator's tab: only its workspace shows it. */
  readonly openTab = output<WorkRow>();
  readonly closeTab = output<WorkRow>();
  readonly tabMenu = output<{ ev: MouseEvent; row: WorkRow }>();
  /** Pressed on a tab that can go into a split. */
  readonly tabDown = output<{ ev: PointerEvent; row: WorkRow }>();
  readonly ratioChange = output<{ workspaceId: string; change: { group: GroupDto; path: ('a' | 'b')[]; ratio: number } }>();
  readonly openAgent = output<string>();
  readonly openTicket = output<{ workspaceId: string; ticketId: number }>();
  readonly create = output<{ workspaceId: string; kind: NewAgentKind }>();
  readonly createSim = output<string>();
  readonly login = output<AgentDto>();
  readonly runAgain = output<AgentDto>();
  readonly messageLead = output<{ lead: AgentDto; sub: SubagentDto }>();

  protected readonly view = inject(OverviewViewService);
  private readonly api = inject(HmuxApi);
  private readonly questions = inject(OpenQuestionsService);
  private readonly tickets = inject(OpenTicketsService);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  private readonly panel = viewChild(OverviewPanelComponent);
  private readonly sidebar = viewChild(OverviewSidebarComponent);

  /** Cards whose answer is on its way. */
  protected readonly busy = signal<ReadonlySet<string>>(new Set());
  /** Cards just answered, or gone from the list. */
  protected readonly held = signal(0);
  private readonly notes = signal<Note[]>([]);
  protected readonly noteTexts = computed<ReadonlyMap<string, string>>(() => new Map(this.notes().map((n) => [n.key, n.text])));
  private readonly timers = new Set<ReturnType<typeof setTimeout>>();
  private readonly waited = signal(false);
  private readonly ready = computed(() => this.waited() || (this.questions.loaded().has(LOCAL) && this.tickets.loaded().has(LOCAL)));

  protected readonly model = computed<SidebarModel>(() => {
    const now = this.now();
    const { elapsed, quiet, reason, tabOpen, sims, ticketTabs, twinOf } = this.host();
    const m = buildSidebar(this.workspaces(), this.tickets.tickets(), this.questions.open(), { now, elapsed, reason, tabOpen, sims, ticketTabs, quiet, twinOf });
    const gone = this.notes().flatMap((n) => (n.gone && !m.needs.some((c) => c.key === n.key) ? [n.gone] : []));
    return gone.length ? { ...m, needs: [...gone, ...m.needs].sort((a, b) => (a.sinceMs ?? Infinity) - (b.sinceMs ?? Infinity) || 0) } : m;
  });

  protected readonly open = computed(() => {
    const id = this.view.panel();
    for (const ws of id ? this.workspaces() : []) {
      const agent = ws.agents.find((a) => a.id === id);
      if (!agent) continue;
      const machine = this.host().machine(ws);
      const offline = this.model().groups.some((g) => g.twin?.offline && g.twin.ws.id === ws.id);
      return { ws, agent, where: machine ? `${ws.name} · ${machine}` : ws.name, away: offline ? machine : null };
    }
    return null;
  });
  private readonly rows = computed(() => this.model().groups.flatMap(allRows));

  protected readonly nobody = computed(() => this.ready() && !this.rows().some((r) => r.agent) && !this.model().needs.some((c) => c.agent));

  readonly title = computed<OverviewTitle | null>(() => {
    const o = this.open();
    if (o) {
      const its = this.tickets.tickets().filter((x) => x.connection === (o.ws.connectionId ?? LOCAL) && x.t.workspaceId === o.ws.id && [x.t.agentId, x.t.reviewerId].includes(o.agent.id));
      const ticket = its.find((x) => x.t.state !== 'done') ?? its[0] ?? null;
      return { ws: o.ws, agent: o.agent, ticket, name: ticket?.t.title ?? o.agent.name, branch: ticket?.t.branch ?? null };
    }
    return null;
  });

  /** The agent it was opened on, until its row is there. */
  private start: string | null = null;
  /** The agent looked at last in each workspace, since Overview opened. */
  private readonly lastIn = new Map<string, string>();
  /** The selected workspace as listed: a twin's is its Mac workspace. */
  protected readonly listedSelected = computed(() => {
    const id = this.selected();
    return this.workspaces().find((ws) => this.host().twinOf?.(ws)?.ws.id === id)?.id ?? id;
  });
  /** A linked pair is listed once, as its Mac workspace. */
  protected readonly listedWorkspaces = computed(() => {
    const twins = new Set(this.workspaces().flatMap((ws) => this.host().twinOf?.(ws)?.ws.id ?? []));
    return this.workspaces().filter((ws) => !twins.has(ws.id));
  });

  /** The merge that is asked about once more. */
  protected readonly confirming = signal<NeedCard | null>(null);

  constructor() {
    const destroy = inject(DestroyRef);
    destroy.onDestroy(this.questions.watch());
    destroy.onDestroy(this.tickets.watch());
    destroy.onDestroy(() => this.timers.forEach(clearTimeout));
    this.later(READY_MS, () => this.waited.set(true));

    // Opened on the agent the workspace was on: its row is in view and it has the keyboard, as there.
    // After a relaunch it may be on a remote that is not up yet: then only if nothing else was picked or typed in meanwhile.
    this.start = this.view.panel();
    effect(() => {
      const row = this.rows().find((r) => r.agent && r.agent.id === this.start);
      if (!row) return;
      this.start = null;
      if (!document.activeElement?.closest('hmx-overview-panel')) untracked(() => this.go(row));
    });

    // A new tab, or an agent asked for from elsewhere (a notification, ⌘K).
    effect(() => {
      const id = this.view.wanted();
      const row = id && this.rows().find((r) => r.agent?.id === id);
      if (!row) return;
      untracked(() => {
        this.view.wanted.set(null);
        this.confirming.set(null);
        this.go(row);
      });
    });

    // Never without an agent beside it, except in a narrow window.
    let before: WorkRow[] = [];
    effect(() => {
      const gone = this.view.panel();
      const [rows, needs, narrow] = [this.rows(), this.model().needs, this.view.narrow()];
      if (this.open() || !this.ready()) {
        before = rows;
        return;
      }
      const beside = gone && !narrow ? nextTo(gone, before, rows) : null;
      untracked(() => {
        if (beside) {
          this.view.show(beside);
          this.later(0, () => document.activeElement === document.body && this.panel()?.focus());
        } else if (gone) this.view.panel.set(null);
        else if (!narrow) this.pickFirst(needs, rows);
      });
    });

    effect(() => {
      const o = this.open();
      if (!o) return;
      const g = untracked(this.model).groups.find((g) => g.ws.id === o.ws.id || g.twin?.ws.id === o.ws.id);
      this.lastIn.set(g?.ws.id ?? o.ws.id, o.agent.id);
    });

    // Cards came or went: what is under the pointer now may be another one.
    let cards: string | null = null;
    effect(() => {
      const now = this.model().needs.map((c) => c.key).join('\n');
      const moved = cards !== null && cards !== now;
      cards = now;
      if (moved) untracked(() => this.hold());
    });

    effect(() => {
      const c = this.confirming();
      if (!c || this.stillWaits(c)) return;
      const up = this.tickets.up().includes(c.ticket!.connection);
      untracked(() => {
        this.confirming.set(null);
        if (up) this.saysFor(GONE_MS, c, `${c.ticket!.t.label} has moved on`);
      });
    });

    // Back from an agent with the keyboard in it: on to the row it was opened from.
    let was: string | null = null;
    effect(() => {
      const id = this.view.panel();
      const from = was;
      was = id;
      if (id || !from || !this.el.querySelector('hmx-overview-panel')?.contains(document.activeElement)) return;
      this.later(0, () => this.el.querySelector<HTMLElement>(`[data-agent="${from}"]`)?.focus());
    });
  }

  /** ⌘W. */
  closeOpen(): void {
    const id = this.view.sim() ?? this.open()?.agent.id;
    const row = this.confirming() ? null : this.rows().find((r) => (r.agent ?? r.sim)?.id === id);
    if (id && row) this.closeTab.emit(row);
  }

  /** ⌘N: a tab of the workspace whose agent is open, counted as in that workspace. */
  pickTab(index: number): void {
    const ws = this.open()?.ws.id ?? this.selected();
    const g = this.model().groups.find((g) => g.ws.id === ws || g.twin?.ws.id === ws);
    const row = numbered(g ? allRows(g) : [])[index];
    if (row) this.go(row);
  }

  /** ⌥⌘N: the agent looked at last in that workspace, else its first. */
  pickGroup(index: number): void {
    const g = this.model().groups[index];
    if (!g || this.confirming()) return;
    const agents = allRows(g).filter((r) => r.agent);
    const row = agents.find((r) => r.agent!.id === this.lastIn.get(g.ws.id)) ?? agents[0];
    if (row) this.go(row);
    else this.openWorkspace.emit(g.ws.id);
  }

  /** The keyboard to the agent shown. */
  focusPanel(): void {
    this.panel()?.focus();
  }

  /** By keyboard: its row comes into view, and the keyboard goes to its message box. */
  private go(row: WorkRow): void {
    if (this.confirming()) return;
    const home = this.model().groups.find((g) => g.twin?.ws.id === row.ws.id)?.ws.id;
    for (const id of [row.ws.id, home]) if (id && this.view.isFolded(id)) this.view.setFold(id, false);
    this.show(row);
    const id = row.agent?.id;
    if (!id) return;
    this.later(0, () => this.el.querySelector(`hmx-side-tab [data-agent="${id}"]`)?.scrollIntoView?.({ block: 'nearest' }));
  }

  private pickFirst(needs: NeedCard[], rows: WorkRow[]): void {
    const asks = needs.find((c) => c.agent)?.agent;
    if (asks) return this.view.show(asks.id);
    const last = this.view.last();
    if (last && this.workspaces().some((w) => w.agents.some((a) => a.id === last))) return this.view.show(last);
    const first = rows.find((r) => r.agent)?.agent;
    if (first) this.view.show(first.id);
  }

  protected show(r: WorkRow | NeedCard): void {
    this.start = null;
    if (r.agent) {
      this.view.show(r.agent.id);
      this.later(0, () => this.panel()?.focus());
    } else if ('ask' in r) this.toTicket(r);
    else this.openTab.emit(r);
  }

  /** ⌘F: in the terminal that has the keyboard, else among the agents. */
  find(from: Element | null = null): void {
    if (this.confirming() || this.panel()?.find(from)) return;
    if (this.view.rail() && !this.view.narrow()) this.view.toggleRail();
    this.later(0, () => this.sidebar()?.find());
  }

  /** Esc: one step back. False when there is none. */
  back(): boolean {
    if (this.panel()?.back()) return true;
    if (!this.view.narrow() || !this.view.panel()) return false;
    this.view.panel.set(null);
    return true;
  }

  /** Esc with nothing left to go back from: to the list in a narrow window, nowhere beside it. */
  protected leave(): void {
    if (this.view.narrow()) this.view.panel.set(null);
  }

  /** The answer goes to the question that was on screen. */
  protected async answer(card: NeedCard, reply: Reply): Promise<void> {
    const { ask } = card;
    if (ask.kind !== 'question') return;
    await this.send(card, async () => {
      if ((await this.questions.answer(ask.asked.connection, ask.asked.q.key, reply)) === 'gone') this.saysFor(GONE_MS, card, 'Already answered');
    });
  }

  protected mergeTitle(c: NeedCard): string {
    const { label, baseBranch } = c.ticket!.t;
    return baseBranch ? `Merge ${label} into ${baseBranch}?` : `Merge ${label}?`;
  }

  /** The same wait, not one after more changes. */
  private stillWaits(c: NeedCard): boolean {
    const x = c.ticket!;
    return this.tickets.tickets().some((y) => same(x, y) && y.t.waitsForOwner && y.t.sinceMs === x.t.sinceMs);
  }

  protected async merge(c: NeedCard): Promise<void> {
    if (!this.stillWaits(c)) return;
    this.confirming.set(null);
    await this.send(c, async () => {
      await this.api.ticketApprove(c.ws.id, c.ticket!.t.id);
      this.tickets.refresh();
    }, true);
  }

  /** `sure`: confirmed in a dialog, which no card moves under. */
  private async send(card: NeedCard, run: () => Promise<void>, sure = false): Promise<void> {
    const { key } = card;
    if ((this.held() && !sure) || this.busy().has(key)) return;
    this.hold();
    this.busy.update((b) => new Set(b).add(key));
    this.notes.update((l) => l.filter((n) => n.key !== key));
    const free = () => this.busy.update((b) => new Set([...b].filter((k) => k !== key)));
    const here = !!document.activeElement?.closest('hmx-need-card');
    try {
      await run();
      this.hold();
      this.later(SETTLE_MS, () => {
        free();
        // Its button went with the question.
        if (here && (!document.activeElement || document.activeElement === document.body)) this.focusNext(card);
      });
    } catch (e) {
      this.notes.update((l) => [...l, { key, text: e instanceof Error ? e.message : String(e), gone: null }]);
      free();
    }
  }

  private focusNext(card: NeedCard): void {
    const next = this.el.querySelector<HTMLElement>('hmx-need-card .pick') ?? this.el.querySelector<HTMLElement>(`[data-agent="${card.agent?.id}"]`);
    if (next) next.focus();
    else this.sidebar()?.find();
  }

  private saysFor(ms: number, card: NeedCard, text: string): void {
    const note: Note = { key: card.key, text, gone: card };
    this.notes.update((l) => [...l, note]);
    this.later(ms, () => this.notes.update((l) => l.filter((n) => n !== note)));
  }

  private hold(): void {
    this.held.update((n) => n + 1);
    this.later(SETTLE_MS, () => this.held.update((n) => n - 1));
  }

  private later(ms: number, run: () => void): void {
    const t = setTimeout(() => (this.timers.delete(t), run()), ms);
    this.timers.add(t);
  }

  protected toTicket(r: NeedCard): void {
    const asked = r.ask.kind === 'question' && r.ask.asked.q.kind === 'ticket' ? r.ask.asked.q.ticketId : undefined;
    const ticketId = r.ticket?.t.id ?? asked;
    if (ticketId === undefined) this.openWorkspace.emit(r.ws.id);
    else this.openTicket.emit({ workspaceId: r.ws.id, ticketId });
  }
}
