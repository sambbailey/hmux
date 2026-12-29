import { ChangeDetectionStrategy, Component, computed, DestroyRef, effect, ElementRef, inject, input, linkedSignal, output, signal, untracked, viewChild } from '@angular/core';
import { AGENT_IDS } from '../agent-setup.service';
import { AgentDto, AgentId, HmuxApi, NewAgentKind, SubagentDto, WorkspaceDto } from '../api.service';
import { Burner } from '../burners';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import { HeatService } from '../heat.service';
import type { Reply } from '../open-question';
import { LOCAL } from '../transport-routing';
import { MergedSummaryComponent } from './merged-summary.component';
import { OpenQuestionsService } from './open-questions.service';
import { OpenTicketsService, TicketAt } from './open-tickets.service';
import { OverviewEmptyComponent } from './overview-empty.component';
import { OverviewPanelComponent } from './overview-panel.component';
import { OverviewRailComponent } from './overview-rail.component';
import { OverviewSidebarComponent } from './overview-sidebar.component';
import { OverviewViewService } from './overview-view.service';
import { ServerCalls } from './server-calls.service';
import { buildSidebar, finishKey, Group, keepFinished, NeedCard, SidebarContext, SidebarModel, takeOff, WorkRow } from './sidebar-model';

/** What the app knows of an agent that its state does not say. */
export interface OverviewHost extends Pick<SidebarContext, 'elapsed' | 'reason' | 'tabOpen'> {
  /** Its working subagents that have no tab. */
  burners(a: AgentDto): Burner[];
  /** Its finished ones that are still listed. */
  finished(a: AgentDto): number;
  /** The machine a workspace is on; null for this Mac. */
  machine(ws: WorkspaceDto): string | null;
  leadName(a: AgentDto): string | null;
  hasTeammates(a: AgentDto): boolean;
}

/** What the title bar says of the agent, or the merged ticket, that is open. */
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

const same = (a: TicketAt, b: TicketAt) => a.connection === b.connection && a.t.workspaceId === b.t.workspaceId && a.t.id === b.t.id;

/** Every agent in a sidebar, and one of them beside it (docs/design/overview-mock.html). */
@Component({
  selector: 'hmx-overview',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ConfirmDialogComponent, MergedSummaryComponent, OverviewEmptyComponent, OverviewPanelComponent, OverviewRailComponent, OverviewSidebarComponent],
  host: { '[style.padding-left.px]': 'view.barStart()', '[class.asking]': '!!confirming()' },
  template: `
    @if (view.narrow() || !view.rail()) {
      <hmx-overview-sidebar
        [style.display]="covered() || (view.narrow() && (open() || mergedRow())) ? 'none' : null"
        [model]="model()" [host]="host()" [now]="now()" [agents]="agents()" [simulators]="simulators()"
        [held]="held() > 0" [busy]="busy()" [notes]="noteTexts()"
        (open)="show($event)" (jump)="openAgent.emit($event)" (reply)="answer($event.card, $event.reply)" (approve)="confirming.set($event)" (openTicket)="toTicket($event)"
        (openWorkspace)="openWorkspace.emit($event)" (create)="create.emit($event)" (createSim)="createSim.emit($event)" (addAgent)="addAgent.emit()" (menuOpened)="menuOpened.emit()" (clearDone)="clearDone($event)"
      />
    } @else {
      <hmx-overview-rail [model]="model()" (open)="show($event)" />
    }
    @if (open(); as o) {
      <hmx-overview-panel
        [agent]="o.agent" [where]="o.where" [machine]="o.machine" [head]="view.narrow()" [name]="title()?.name ?? null"
        [leadName]="host().leadName(o.agent)" [hasTeammates]="host().hasTeammates(o.agent)"
        (leave)="leave()" (jump)="openAgent.emit(o.agent.id)" (login)="login.emit(o.agent)" (messageLead)="messageLead.emit({ lead: o.agent, sub: $event })"
      />
    } @else if (mergedRow(); as r) {
      <div class="merged">
        @if (view.narrow()) {
          <button type="button" class="hmx-gbtn" (click)="view.merged.set(null)">All agents</button>
        }
        <hmx-merged-summary [ticket]="r.ticket!" [now]="now()" (openTicket)="toTicket(r)" />
      </div>
    }
    @else if (!view.narrow() && nobody()) {
      <hmx-overview-empty [workspaces]="workspaces()" [selected]="selected()" [agents]="agents()" (create)="create.emit($event)" />
    }
    @if (confirming(); as c) {
      <hmx-confirm-dialog [title]="mergeTitle(c)" [body]="c.title" confirmLabel="Merge" (confirmed)="merge(c)" (cancelled)="confirming.set(null)" />
    }
  `,
  styles: `
    :host { position: absolute; inset: 0; z-index: 22; box-sizing: border-box; display: flex; background: var(--pane-bg); outline: none; user-select: none; -webkit-user-select: none; }
    /* Its question lies over the title bar too. */
    :host(.asking) { z-index: 31; }
    .merged { flex: 1; min-width: 0; display: flex; flex-direction: column; }
    .merged > button { align-self: flex-start; margin: 12px; }
  `,
})
export class OverviewComponent {
  readonly workspaces = input.required<WorkspaceDto[]>();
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
  readonly openAgent = output<string>();
  readonly openTicket = output<{ workspaceId: string; ticketId: number }>();
  readonly create = output<{ workspaceId: string; kind: NewAgentKind }>();
  readonly createSim = output<string>();
  readonly login = output<AgentDto>();
  readonly messageLead = output<{ lead: AgentDto; sub: SubagentDto }>();
  /** Esc in the agent's chat: Overview is done with. */
  readonly closed = output<void>();

  protected readonly view = inject(OverviewViewService);
  private readonly api = inject(HmuxApi);
  private readonly heats = inject(HeatService);
  private readonly calls = inject(ServerCalls);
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

  private readonly live = computed(() => {
    const now = this.now();
    const { elapsed, reason, tabOpen } = this.host();
    const ctx: SidebarContext = { now, lastActions: this.calls.lastActions(), elapsed, reason, tabOpen, quiet: (a) => this.heats.tabQuiet(a, now) };
    return buildSidebar(this.workspaces(), this.tickets.tickets(), this.questions.open(), this.view.cleared(), ctx);
  });
  /** The open agent's row as it was while listed: having been looked at, a finished one is idle. */
  private readonly listed = linkedSignal<{ id: string | null; m: SidebarModel }, WorkRow | null>({
    source: () => ({ id: this.view.panel(), m: this.live() }),
    computation: ({ id, m }, prev) => {
      if (!id) return null;
      const row = m.groups.flatMap((g) => g.rows).find((r) => r.agent?.id === id);
      return row ?? (prev?.value?.agent?.id === id ? prev.value : null);
    },
  });
  /** Cleared in this window: an older remote cannot be told. */
  private readonly off = signal<ReadonlySet<string>>(new Set());
  protected readonly model = computed<SidebarModel>(() => {
    const m = takeOff(keepFinished(this.live(), this.listed(), this.now()), this.off());
    const gone = this.notes().flatMap((n) => (n.gone && !m.needs.some((c) => c.key === n.key) ? [n.gone] : []));
    return gone.length ? { ...m, needs: [...gone, ...m.needs].sort((a, b) => (a.sinceMs ?? Infinity) - (b.sinceMs ?? Infinity) || 0) } : m;
  });

  protected readonly open = computed(() => {
    const id = this.view.panel();
    for (const ws of id ? this.workspaces() : []) {
      const agent = ws.agents.find((a) => a.id === id);
      if (!agent) continue;
      const machine = this.host().machine(ws);
      return { ws, agent, machine, where: machine ? `${ws.name} · ${machine}` : ws.name };
    }
    return null;
  });
  protected readonly mergedRow = computed(() => {
    const key = this.view.merged();
    return key ? (this.rows().find((r) => r.key === key && r.ticket) ?? null) : null;
  });
  private readonly rows = computed(() => this.model().groups.flatMap((g) => g.rows));

  protected readonly nobody = computed(() => this.ready() && !this.rows().length && !this.model().needs.some((c) => c.agent));

  readonly title = computed<OverviewTitle | null>(() => {
    const o = this.open();
    if (o) {
      const its = this.tickets.tickets().filter((x) => x.connection === (o.ws.connectionId ?? LOCAL) && x.t.workspaceId === o.ws.id && [x.t.agentId, x.t.reviewerId].includes(o.agent.id));
      const ticket = its.find((x) => x.t.state !== 'done') ?? its[0] ?? null;
      return { ws: o.ws, agent: o.agent, ticket, name: ticket?.t.title ?? o.agent.name, branch: ticket?.t.branch ?? null };
    }
    const r = this.mergedRow();
    return r && { ws: r.ws, agent: null, ticket: r.ticket, name: r.title, branch: null };
  });

  /** The merge that is asked about once more. */
  protected readonly confirming = signal<NeedCard | null>(null);

  constructor() {
    const destroy = inject(DestroyRef);
    destroy.onDestroy(this.calls.watchActions());
    destroy.onDestroy(this.questions.watch());
    destroy.onDestroy(this.tickets.watch());
    destroy.onDestroy(() => this.timers.forEach(clearTimeout));
    this.later(READY_MS, () => this.waited.set(true));

    // Never without an agent beside it, except in a narrow window.
    effect(() => {
      const gone = this.view.panel();
      if (this.open() || this.mergedRow() || !this.ready()) return;
      const [rows, needs, narrow] = [this.rows(), this.model().needs, this.view.narrow()];
      untracked(() => {
        // A project can close a ticket's tab when it merges.
        const done = gone && rows.find((r) => r.ticket?.t.agentId === gone && r.state === 'done');
        if (done) this.view.showMerged(done.key);
        else if (gone) this.view.panel.set(null);
        else if (this.view.merged()) this.view.merged.set(null);
        else if (!narrow) this.pickFirst(needs, rows);
      });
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

  private pickFirst(needs: NeedCard[], rows: WorkRow[]): void {
    const asks = needs.find((c) => c.agent)?.agent;
    if (asks) return this.view.show(asks.id);
    if (!rows.length) return;
    const last = this.view.last();
    if (last && this.workspaces().some((w) => w.agents.some((a) => a.id === last))) return this.view.show(last);
    this.show(rows[0]);
  }

  protected show(r: WorkRow | NeedCard): void {
    if (r.agent) this.view.show(r.agent.id);
    else if ('ask' in r) this.toTicket(r);
    else this.view.showMerged(r.key);
  }

  protected clearDone({ ws, rows }: Group): void {
    const done = rows.filter((r) => r.state === 'done');
    const connection = ws.connectionId ?? LOCAL;
    const agents = done.flatMap((r) => (r.agent?.status === 'done' ? [{ connection, id: r.agent.id }] : []));
    if (agents.length) void this.tickets.markViewed(agents);
    this.view.clear(done.flatMap((r) => (r.ticket ? [r.ticket] : [])));
    this.off.update((o) => new Set([...o, ...done.map(finishKey)]));
  }

  /** ⌘F. */
  find(): void {
    if (this.confirming()) return;
    if (this.view.rail() && !this.view.narrow()) this.view.toggleRail();
    this.later(0, () => this.sidebar()?.find());
  }

  /** Esc: one step back. False when there is none. */
  back(): boolean {
    if (this.panel()?.back()) return true;
    if (!this.view.narrow() || !(this.view.panel() || this.view.merged())) return false;
    this.view.panel.set(null);
    this.view.merged.set(null);
    return true;
  }

  protected leave(): void {
    if (this.view.narrow()) this.view.panel.set(null);
    else this.closed.emit();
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

  protected toTicket(r: NeedCard | WorkRow): void {
    const asked = 'ask' in r && r.ask.kind === 'question' && r.ask.asked.q.kind === 'ticket' ? r.ask.asked.q.ticketId : undefined;
    const ticketId = r.ticket?.t.id ?? asked;
    if (ticketId === undefined) this.openWorkspace.emit(r.ws.id);
    else this.openTicket.emit({ workspaceId: r.ws.id, ticketId });
  }
}
