import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, OnInit, afterNextRender, computed, effect, inject, input, output, signal, untracked, viewChild } from '@angular/core';
import { NeedsClaudeComponent } from '../needs-claude.component';
import { HmuxApi, TicketDto, StopDto, ProofCheckDto, TicketState, TriggerDto } from '../api.service';
import { WorkspaceStore } from '../workspace-store';
import { isPlanning, plannerOf } from './planning';
import { BoardService } from './board.service';
import { TicketCardComponent, ticketDot, ticketLabel } from './ticket-card.component';
import { ScheduleDialogComponent } from './schedule-dialog.component';
import { SchedulesMenuComponent } from './schedules-menu.component';
import { SchedulesService } from './schedules.service';
import { Card, cardKey, cardsOf, countOf, Far } from './joined';
import { FarBoardService } from './far-board.service';

/** Done tickets shown before "Show more"; each click reveals this many more. */
const DONE_PAGE = 10;

/** Pixels the pointer must travel before a press becomes a drag. */
const DRAG_THRESHOLD = 4;

/** The state a drop on each column asks for (Blocked cards live in In Progress). */
const COLUMN_STATE: TicketState[] = ['backlog', 'in_progress', 'review', 'done'];

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * A project's ticket board: four columns, cards you drag between them (or
 * within Backlog to reorder). A page: replaces the tab area while open. The board
 * only changes when the backend does, so a refused drop leaves the card in
 * place and says why through `notify`.
 */
import { ChatJump } from '../chat-jump.service';
import { ChatPlace, StopsViewComponent } from './stops-view.component';
import { ProofChecksViewComponent } from './proof-checks-view.component';

@Component({
  selector: 'hmx-board',
  imports: [ProofChecksViewComponent, StopsViewComponent, NeedsClaudeComponent, TicketCardComponent, SchedulesMenuComponent, ScheduleDialogComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { tabindex: '-1', '[class.modal]': 'form()' },
  template: `
    <header class="head">
      <h1 class="name">{{ workspaceName() }}</h1>
      @if (board(); as b) {
        @if (b.isGit) {
          <span class="count">@if (count().running) {<span class="live" aria-hidden="true"></span>}{{ count().running }} of {{ count().max }} running</span>
        }
      }
      <span class="spacer"></span>
      @if (board()?.isGit) {
        <div class="hmx-seg view-seg" role="group" aria-label="View">
          <button type="button" [attr.aria-pressed]="view() === 'board'" (click)="view.set('board')">Board</button>
          <button type="button" [attr.aria-pressed]="view() === 'stops'" (click)="view.set('stops')">Stops@if (openStops()) { · {{ openStops() }}}</button>
          @if (proofOn() || openChecks()) {
            <button type="button" [attr.aria-pressed]="view() === 'checks'" (click)="view.set('checks')">To check@if (openChecks()) { · {{ openChecks() }}}</button>
          }
        </div>
      }
      @if (hasEpics()) {
        <label class="show-sub"><input type="checkbox" [checked]="svc.showSubtasks()" (change)="svc.setShowSubtasks($any($event.target).checked)" />Show sub-tasks</label>
      }
      @if (board()?.isGit && (schedules.data() || switching())) {
        <button #schedBtn type="button" class="hmx-pill sched" [class.open]="schedulesOpen()" [class.stuck]="schedules.stuck()" aria-haspopup="dialog" [attr.aria-expanded]="schedulesOpen()" (click)="toggleSchedules()"><svg width="12" height="12" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg>Schedules</button>
        @if (schedulesOpen()) {
          <hmx-schedules-menu [anchor]="schedBtn" [machines]="scheduleMachines()" [at]="scheduleWs()" (pick)="pickSchedules($event)" (edit)="openForm($event)" (add)="openForm(null)" (closed)="schedulesOpen.set(false); $event && schedBtn.focus()" />
        }
      }
      @if (board()?.isGit && !claude()) {
        <hmx-needs-claude what="Tickets run on Claude." (add)="addClaude.emit()" />
      } @else if (board()?.isGit) {
        <button type="button" class="new-btn" (click)="newTicket.emit()"><svg width="11" height="11" viewBox="0 0 12 12" aria-hidden="true"><path d="M6 1.5v9M1.5 6h9" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>New ticket</button>
      }
    </header>
    <div class="page">
      @if (board(); as b) {
        @if (!b.isGit) {
          <div class="empty">
            <h2>This workspace needs a git repo for the board</h2>
            <p>Tickets run in their own git worktrees.</p>
            <button type="button" class="init-btn" [disabled]="initing()" (click)="initRepo()">Initialise git repo</button>
            @if (initError()) {
              <p class="err" role="alert">{{ initError() }}</p>
            }
          </div>
        } @else {
          @if (view() === 'stops') {
            <div class="lists">
              @for (l of lists(); track l.ws) {
                @if (l.name) { <h2 class="hmx-set-head">{{ l.name }}</h2> }
                <hmx-stops-view [workspaceId]="l.ws" [stops]="stops()[l.ws] ?? []" [agentIds]="agentIds()" [now]="now()" (openChat)="openChat($event)" (notify)="notify.emit($event)" />
              }
            </div>
          } @else if (view() === 'checks') {
            <div class="lists">
              @for (l of lists(); track l.ws) {
                @if (l.name) { <h2 class="hmx-set-head">{{ l.name }}</h2> }
                <hmx-proof-checks-view [workspaceId]="l.ws" [checks]="checks()[l.ws] ?? []" (openTicket)="openTicketTab.emit({ workspaceId: l.ws, id: $event })" (changed)="loadChecks(l.ws)" />
              }
            </div>
          } @else {
          <div class="work">
            <div class="cols">
              @for (name of b.columns; track $index; let i = $index) {
                <section class="col" [class.over]="overCol() === i">
                  <h2 class="col-title"><span class="t">{{ name }}</span> <span class="n">{{ column(i).length }}</span>
                    @if (i === 0 && claude()) {
                      <button type="button" class="add-btn" aria-label="New ticket" title="New ticket" (click)="newTicket.emit()">+</button>
                    }
                    @if (i === 3 && archivable().length) {
                      <button type="button" class="add-btn archive-btn" aria-label="Archive all done tickets" title="Archive all done tickets" (click)="archiveDone()">Archive all</button>
                    }
                  </h2>
                  <div class="cards">
                    @for (c of visible(i); track c.key) {
                      @let t = c.t;
                      <hmx-ticket-card
                        [attr.data-id]="t.id" [attr.data-key]="c.key" [ticket]="t" [waitsFor]="waitsFor(c)" [planning]="planningIds().has(c.key)" [now]="now()" [maxRetries]="maxRetries()"
                        [machine]="machineOf(c)" [away]="c.away" [unbrought]="unbroughtOf(c)"
                        [agentSinceMs]="t.agentId ? (agentSince()[t.agentId] ?? null) : null"
                        [agentLimitMs]="t.agentId ? (agentLimits()[t.agentId] ?? null) : null"
                        [class.lifted]="dragged()?.key === c.key" [class.insert-before]="overCard() === c.key"
                        (pointerdown)="pointerDown(c, $event)" (click)="cardClick(c)"
                      />
                      @if (t.kind === 'epic' && !svc.showSubtasks() && subtasksOf(c).length) {
                        <button type="button" class="sub-toggle" [attr.aria-expanded]="expandedEpics().has(c.key)" (click)="toggleEpic(c.key)">
                          {{ expandedEpics().has(c.key) ? 'Hide' : 'Show' }} sub-tasks
                        </button>
                        @if (expandedEpics().has(c.key)) {
                          <ul class="sub-list">
                            @for (s of subtasksOf(c); track s.id) {
                              <li class="sub-row" (click)="openTicketTab.emit({ workspaceId: c.ws, id: s.id })">
                                <span class="sub-dot" [attr.data-status]="dotOf(s)" aria-hidden="true"></span>
                                <span class="sub-id mono">{{ labelOf(s) }}</span>
                                <span class="sub-title">{{ s.title }}</span>
                              </li>
                            }
                          </ul>
                        }
                      }
                    }
                    @if (i === 3 && column(i).length > visible(i).length) {
                      <button type="button" class="more-btn" (click)="showMore()">Show more ({{ column(i).length - visible(i).length }})</button>
                    }
                  </div>
                </section>
              }
            </div>
          </div>
          }
        }
      } @else if (svc.loading()) {
        <div class="loading" role="status" aria-live="polite"><span class="spinner" aria-hidden="true"></span>Setting up board…</div>
      }
    </div>
    @if (form(); as f) {
      <hmx-schedule-dialog [workspaceId]="f.ws" [workspaceName]="workspaceName()" [trigger]="f.trigger" (closed)="closeForm()" />
    }
  `,
  styles: `
    /* A page: it fills the main area (the panes stay mounted, inert, beneath it). */
    :host { outline: none; position: absolute; inset: 0; z-index: 20; display: flex; flex-direction: column; background: var(--pane-bg); }
    /* The form's backdrop covers the title bar too. */
    :host(.modal) { z-index: 100; }
    button { font: inherit; color: inherit; cursor: default; }
    .head { position: relative; flex: none; display: flex; align-items: center; gap: 16px; min-height: 60px; padding: 8px 40px 0; box-sizing: border-box; flex-wrap: wrap; }
    /* The project name is already in the title bar's picker: keep it for screen readers only. */
    .name { position: absolute; width: 1px; height: 1px; margin: -1px; padding: 0; overflow: hidden; clip-path: inset(50%); white-space: nowrap; border: 0; }
    .view-seg > button { min-width: 64px; }
    .count { display: flex; align-items: center; gap: 6px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .live { width: 6px; height: 6px; border-radius: 50%; background: var(--st-running); }
    .spacer { flex: 1; }
    .sched { gap: 7px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .sched.open { background: var(--selected); color: var(--text); }
    .sched.stuck { color: var(--st-needs-you); }
    .new-btn {
      display: flex; align-items: center; gap: 6px; min-height: 30px; padding: 0 12px; border: 0; border-radius: 6px; background: transparent;
      color: var(--text-2); font-size: calc(12px * var(--text-scale, 1));
    }
    .new-btn:hover { background: var(--hover); color: var(--text); }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .show-sub { display: flex; align-items: center; gap: 6px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); cursor: default; }
    .show-sub:hover { color: var(--text-2); }
    .show-sub input { margin: 0; }
    .sub-toggle { flex: none; margin: -2px 0 0; min-height: 22px; padding: 0 13px; border: 0; background: transparent; color: var(--text-3); text-align: left; font-size: calc(11.5px * var(--text-scale, 1)); }
    .sub-toggle:hover { color: var(--text-2); }
    .sub-list { flex: none; list-style: none; margin: 0; padding: 0 0 0 13px; display: flex; flex-direction: column; gap: 2px; }
    .sub-row { display: flex; align-items: center; gap: 7px; min-height: 24px; padding: 0 8px; border-radius: 6px; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); }
    .sub-row:hover { background: var(--hover); color: var(--text); }
    .sub-dot { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-idle); }
    .sub-dot[data-status='running'] { background: var(--st-running); }
    .sub-dot[data-status='needs_you'] { background: var(--st-needs-you); }
    .sub-dot[data-status='done'] { background: var(--st-done); }
    .sub-dot[data-status='limited'] { box-sizing: border-box; width: 7px; height: 7px; background: transparent; border: 1.5px solid var(--text-3); }
    .sub-dot[data-status='checks'] { background: var(--st-running); animation: pulse 1.8s ease-in-out infinite; }
    @keyframes pulse { 50% { opacity: 0.3; } }
    @media (prefers-reduced-motion: reduce) { .sub-dot[data-status='checks'] { animation: none; } }
    .sub-id { flex: none; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .sub-title { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .page { flex: 1; min-height: 0; display: flex; }
    .loading { flex: 1; display: flex; align-items: center; justify-content: center; gap: 10px; color: var(--text-3); font-size: calc(13px * var(--text-scale, 1)); }
    .spinner { width: 14px; height: 14px; border: 2px solid var(--hairline); border-top-color: var(--accent); border-radius: 50%; animation: spin 0.8s linear infinite; }
    @keyframes spin { to { transform: rotate(360deg); } }
    @media (prefers-reduced-motion: reduce) { .spinner { animation-duration: 3s; } }
    .work { flex: 1; min-width: 0; display: flex; flex-direction: column; }
    /* One list per machine of a linked pair, scrolled together. */
    .lists { flex: 1; min-width: 0; overflow-y: auto; }
    .lists > h2 { margin-inline: 42px; }
    .lists > * { display: block; }
    .cols { flex: 1; min-height: 0; display: grid; grid-template-columns: repeat(4, minmax(200px, 1fr)); gap: 12px; padding: 12px 40px 20px; overflow-x: auto; }
    .col { display: flex; flex-direction: column; min-height: 0; min-width: 0; padding: 0 8px; border: 1px solid var(--hairline); border-radius: 10px; background: var(--sidebar-bg); transition: background 120ms var(--ease); }
    .col-title {
      flex: none; display: flex; align-items: center; gap: 8px; margin: 0; min-height: 24px; padding: 8px 6px; font-size: calc(12.5px * var(--text-scale, 1)); font-weight: 500; color: var(--text-2);
    }
    .add-btn { width: 24px; height: 24px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); font-size: calc(16px * var(--text-scale, 1)); line-height: 1; }
    .add-btn:hover { background: var(--hover); color: var(--text); }
    .archive-btn { width: auto; padding: 0 8px; font-size: calc(11.5px * var(--text-scale, 1)); font-weight: 400; }
    .more-btn { flex: none; min-height: 32px; padding: 0 13px; border: 0; border-radius: 8px; background: transparent; color: var(--text-3); text-align: left; font-size: calc(12px * var(--text-scale, 1)); }
    .more-btn:hover { background: var(--hover); color: var(--text); }
    /* The count sits at the far right, after any button. */
    .col-title .t { margin-right: auto; }
    .col-title .n { order: 1; color: var(--text-3); font-weight: 400; font-variant-numeric: tabular-nums; }
    .col.over { background: var(--selected); }
    hmx-ticket-card { touch-action: none; user-select: none; -webkit-user-select: none; }
    hmx-ticket-card.lifted { opacity: 0.4; }
    hmx-ticket-card.insert-before { box-shadow: 0 -4px 0 -2px var(--accent); }
    .cards { flex: 1; min-height: 0; overflow-y: auto; display: flex; flex-direction: column; gap: 6px; padding: 0 0 8px; }
    .empty { margin: auto; text-align: center; color: var(--text-3); }
    .empty h2 { margin: 0 0 4px; font-size: calc(14px * var(--text-scale, 1)); font-weight: 600; color: var(--text-2); }
    .empty p { margin: 0; }
    .init-btn {
      margin-top: 16px; min-height: 28px; padding: 0 14px; border: 1px solid var(--primary-bg); border-radius: 6px;
      background: var(--primary-bg); color: var(--primary-fg); font-weight: 500; font-size: calc(12px * var(--text-scale, 1));
    }
    .init-btn:disabled { opacity: 0.4; }
    .empty .err { margin-top: 8px; color: var(--danger); }
  `,
})
export class BoardComponent implements OnInit {
  private readonly api = inject(HmuxApi);
  protected readonly svc = inject(BoardService);
  private readonly destroyRef = inject(DestroyRef);
  protected readonly schedules = inject(SchedulesService);
  protected readonly schedulesOpen = signal(false);
  /** The add / edit form, while open (`trigger` null adds one). */
  protected readonly form = signal<{ trigger: TriggerDto | null; ws: string } | null>(null);
  private readonly schedulesButton = viewChild<ElementRef<HTMLButtonElement>>('schedBtn');
  private readonly store = inject(WorkspaceStore);
  private readonly farBoard = inject(FarBoardService);
  /** The linked remote whose tickets are on this board too. */
  private readonly twin = computed(() => {
    const t = this.farBoard.twin();
    return t && t.home === this.workspaceId() ? t : null;
  });
  private readonly far = computed<Far | null>(() => {
    const t = this.twin();
    return t ? { ws: t.ws, board: this.farBoard.board(), offline: t.offline } : null;
  });
  private readonly cards = computed(() => cardsOf(this.workspaceId(), this.svc.board(), this.far()));
  protected readonly count = computed(() => countOf(this.svc.board(), this.far()));
  /** Cards Claude is planning right now (dashed Planning cards). */
  protected readonly planningIds = computed(() => {
    const all = this.store.workspaces();
    const agentsOf = (ws: string) => all.find((w) => w.id === ws)?.agents ?? [];
    return new Set(this.cards().filter((c) => isPlanning(c.t, plannerOf(agentsOf(c.ws), c.t.id))).map((c) => c.key));
  });
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly chatJump = inject(ChatJump);
  /** Which of the header's views is showing. */
  protected readonly view = signal<'board' | 'stops' | 'checks'>('board');
  /** By workspace id: each machine of a linked pair has its own. */
  protected readonly checks = signal<Record<string, ProofCheckDto[]>>({});
  private readonly proofBy = signal<Record<string, boolean>>({});
  protected readonly stops = signal<Record<string, StopDto[]>>({});
  /** The machines whose Stops and To check are listed: a remote that is away is left out. */
  protected readonly lists = computed(() => {
    const t = this.twin();
    const here = { ws: this.workspaceId(), name: t ? 'This Mac' : '' };
    return t && !t.offline ? [here, { ws: t.ws, name: t.name }] : [here];
  });
  protected readonly openStops = computed(() => this.lists().reduce((n, l) => n + (this.stops()[l.ws] ?? []).filter((s) => s.closedMs === null).length, 0));
  protected readonly openChecks = computed(() => this.lists().reduce((n, l) => n + (this.checks()[l.ws]?.length ?? 0), 0));
  protected readonly proofOn = computed(() => this.lists().some((l) => this.proofBy()[l.ws]));
  protected readonly agentIds = computed(() => {
    const ids = new Set(this.lists().map((l) => l.ws));
    return new Set(this.store.workspaces().filter((w) => ids.has(w.id)).flatMap((w) => w.agents.map((a) => a.id)));
  });
  private readonly switching = signal(false);
  /** The machine picked in the Schedules list. */
  private readonly picked = signal<string | null>(null);
  protected readonly scheduleMachines = computed(() => {
    const t = this.twin();
    return t && !t.offline ? [{ ws: this.workspaceId(), name: 'This Mac' }, { ws: t.ws, name: t.name }] : [];
  });
  protected readonly scheduleWs = computed(() => this.scheduleMachines().find((m) => m.ws === this.picked())?.ws ?? this.workspaceId());

  /** Merge errors already toasted, by card, so a refetch does not repeat one. */
  private readonly toasted = new Map<string, string>();

  constructor() {
    // No data hides the button: don't let the list come back by itself later.
    effect(() => {
      if (!this.schedules.data() && !this.switching()) this.schedulesOpen.set(false);
    });
    // The picked machine went away: the list goes back to this Mac's, and stays there.
    effect(() => {
      const picked = this.picked();
      if (picked && picked !== this.scheduleWs()) untracked(() => this.pickSchedules(this.workspaceId()));
    });
    // The stops change when the board does.
    effect(() => {
      if (this.board()) untracked(() => this.loadLists(this.workspaceId()));
    });
    effect(() => {
      const far = this.far();
      if (far?.board && !far.offline) untracked(() => this.loadLists(far.ws));
    });
    // Keyboard focus moves in from the (inert) panes underneath.
    afterNextRender(() => this.host.nativeElement.focus());
    // A failed merge leaves the ticket in Review: say so once when the error appears.
    effect(() => {
      for (const { key, t } of this.cards()) {
        const e = t.state === 'review' ? (t.lastError ?? '') : '';
        if (e && this.toasted.get(key) !== e) this.notify.emit(`${ticketLabel(t)} merge failed: ${e}`);
        if (e) this.toasted.set(key, e);
        else this.toasted.delete(key);
      }
    });
  }

  readonly workspaceId = input.required<string>();
  /** An error to show as a toast. */
  readonly notify = output<string>();
  /** The project's name, for the page title. */
  readonly workspaceName = input<string>('');
  /** Show this agent's tab (the app selects it and closes the board). */
  readonly openTab = output<string>();
  /** Open this ticket in its own tab. */
  readonly openTicketTab = output<{ workspaceId: string; id: number }>();
  /** Claude is added: without it no new tickets, they run on it. */
  readonly claude = input(true);
  readonly addClaude = output<void>();
  /** + / New ticket: open the blank ticket. */
  readonly newTicket = output<void>();
  /** Agent id → its last status change (ms), so cards time like their agent's tab. */
  readonly agentSince = input<Record<string, number>>({});
  /** Agent id → when the usage limit it waits for lifts (ms); only waiting agents. */
  readonly agentLimits = input<Record<string, number>>({});

  protected readonly board = this.svc.board;

  /** A pointerdown on the dimmed backdrop itself (not the modal) closes the open ticket. */
  protected readonly maxRetries = this.svc.maxRetries;
  protected readonly now = signal(Date.now());
  /** The card being dragged (set once the pointer has moved past the threshold). */
  protected readonly dragged = signal<Card | null>(null);
  /** The column index under the pointer while dragging, and the Backlog card it would land before. */
  protected readonly overCol = signal<number | null>(null);
  protected readonly overCard = signal<string | null>(null);
  private press: { c: Card; x: number; y: number; el: HTMLElement; dx: number; dy: number; pointerId: number } | null = null;
  private ghost: HTMLElement | null = null;
  private suppressClick = false;
  private stopDrag: (() => void) | null = null;
  protected readonly initing = signal(false);
  protected readonly initError = signal('');

  private readonly byColumn = computed(() => {
    const cols: Card[][] = [[], [], [], []];
    const showSub = this.svc.showSubtasks();
    for (const c of this.cards()) {
      // Sub-tasks live under their epic unless the board header asks for their own cards.
      if (c.t.parentId != null && !showSub) continue;
      cols[c.t.state === 'blocked' ? 1 : Math.max(0, COLUMN_STATE.indexOf(c.t.state))].push(c);
    }
    // Done: most recently finished first.
    cols[3].sort((a, b) => b.t.updatedMs - a.t.updatedMs);
    return cols;
  });
  private readonly byKey = computed(() => new Map(this.cards().map((c) => [c.key, c.t])));
  protected waitsFor(c: Card): TicketDto | null {
    return c.t.startsAfter != null ? (this.byKey().get(cardKey(c.ws, c.t.startsAfter)) ?? null) : null;
  }
  protected readonly hasEpics = computed(() => this.cards().some((c) => c.t.kind === 'epic'));
  /** Epics whose compact sub-task list is open. */
  protected readonly expandedEpics = signal<ReadonlySet<string>>(new Set());
  protected machineOf(c: Card): string {
    const t = this.twin();
    return t ? (c.far ? t.name : 'This Mac') : '';
  }
  protected unbroughtOf(c: Card): string {
    return c.far && this.farBoard.unbrought()(c.t) ? (this.twin()?.name ?? '') : '';
  }
  /** The Done cards Archive all reaches: not those of a machine that is away. */
  protected readonly archivable = computed(() => this.byColumn()[3].filter((c) => !c.away));
  protected readonly dotOf = ticketDot;
  protected readonly labelOf = ticketLabel;

  protected subtasksOf(c: Card): TicketDto[] {
    if (c.t.kind !== 'epic') return [];
    return (c.t.subtaskIds ?? []).map((id) => this.byKey().get(cardKey(c.ws, id))).filter((x): x is TicketDto => !!x);
  }

  protected toggleEpic(key: string): void {
    this.expandedEpics.update((s) => {
      const n = new Set(s);
      if (!n.delete(key)) n.add(key);
      return n;
    });
  }

  /** How many Done tickets are shown (grows by `DONE_PAGE` per "Show more"). */
  private readonly doneShown = signal(DONE_PAGE);

  ngOnInit(): void {
    this.svc.open(this.workspaceId(), (m) => this.notify.emit(m)).catch((e) => this.notify.emit(errText(e)));
    void this.farBoard.refetch();
    void this.schedules.open(this.workspaceId(), (m) => this.notify.emit(m));
    const tick = setInterval(() => this.now.set(Date.now()), 1000);
    this.destroyRef.onDestroy(() => {
      clearInterval(tick);
      this.endDrag();
      this.svc.close();
      this.schedules.close();
    });
  }

  private loadLists(ws: string): void {
    void this.loadStops(ws);
    void this.loadChecks(ws);
  }

  private async loadStops(ws: string): Promise<void> {
    try {
      const stops = await this.api.ticketStops(ws);
      this.stops.update((all) => ({ ...all, [ws]: stops }));
    } catch {
      /* the list keeps what it had */
    }
  }

  protected async loadChecks(ws: string): Promise<void> {
    try {
      const [checks, config] = await Promise.all([this.api.ticketProofChecks(ws), this.api.boardConfigGet(ws)]);
      this.checks.update((all) => ({ ...all, [ws]: checks }));
      this.proofBy.update((all) => ({ ...all, [ws]: config.effective['proof_enabled'] === true }));
    } catch {
      /* the list keeps what it had */
    }
  }

  protected pickSchedules(ws: string): void {
    this.picked.set(ws === this.workspaceId() ? null : ws);
    this.switching.set(true);
    // The other machine's list is on its way: the button and the open list stay.
    void this.schedules.open(ws, (m) => this.notify.emit(m)).then(() => this.switching.set(false));
  }

  protected openChat(at: ChatPlace): void {
    if (at.mark !== null) this.chatJump.target.set({ agentId: at.agentId, mark: at.mark });
    this.openTab.emit(at.agentId);
  }

  protected toggleSchedules(): void {
    this.schedulesOpen.update((open) => !open);
    // Board settings changes don't always send board-changed.
    if (this.schedulesOpen()) void this.schedules.refetch();
  }

  protected openForm(trigger: TriggerDto | null): void {
    this.schedulesOpen.set(false);
    this.form.set({ trigger, ws: this.scheduleWs() });
  }

  protected closeForm(): void {
    this.form.set(null);
    (this.schedulesButton()?.nativeElement ?? this.host.nativeElement).focus();
  }

  protected column(i: number): Card[] {
    return this.byColumn()[i] ?? [];
  }

  /** The cards shown in a column: Done is capped until "Show more". */
  protected visible(i: number): Card[] {
    const c = this.column(i);
    return i === 3 ? c.slice(0, this.doneShown()) : c;
  }

  protected showMore(): void {
    this.doneShown.update((n) => n + DONE_PAGE);
  }

  /** Archive every Done ticket (after a native confirm); the board refetches. */
  protected archiveDone(): void {
    const cards = this.archivable();
    const n = cards.length;
    const machines = [...new Set(cards.map((c) => c.ws))].sort((a) => (a === this.workspaceId() ? -1 : 1));
    void this.run(() =>
      this.confirmThen(`Archive ${n} done ticket${n === 1 ? '' : 's'}? They are hidden from the board.`, 'Archive', async () => {
        for (const ws of machines) await this.svc.archiveDone(ws);
      }),
    );
  }

  /** Make the project folder a git repo (after a native confirm); the board then refetches. */
  protected async initRepo(): Promise<void> {
    if (this.initing()) return;
    const ok = await this.api.confirmAction(
      'Create a git repo here and commit the current files as the first commit? Files matched by .gitignore are skipped.',
      'Initialise',
    );
    if (!ok) return;
    this.initing.set(true);
    this.initError.set('');
    try {
      await this.svc.gitInit();
      await this.svc.refetch();
    } catch (e) {
      this.initError.set(errText(e));
    } finally {
      this.initing.set(false);
    }
  }

  protected cardClick(c: Card): void {
    if (this.suppressClick) {
      this.suppressClick = false;
      return;
    }
    this.openTicketTab.emit({ workspaceId: c.ws, id: c.t.id });
  }

  /**
   * Cards drag with pointer events: the webview's native drag-drop handling
   * swallows HTML5 drag events. A press only becomes a drag after moving a few
   * pixels, so a plain click still opens the card.
   */
  protected pointerDown(c: Card, e: PointerEvent | MouseEvent): void {
    if (e.button !== 0 || this.press || c.away) return;
    // Stop the press starting a text selection that spreads over the board as the card moves.
    e.preventDefault();
    window.getSelection()?.removeAllRanges();
    const el = e.currentTarget as HTMLElement;
    const r = el.getBoundingClientRect();
    this.press = { c, x: e.clientX, y: e.clientY, el, dx: e.clientX - r.left, dy: e.clientY - r.top, pointerId: (e as PointerEvent).pointerId };
    const move = (ev: Event) => this.pointerMove(ev as PointerEvent);
    const up = (ev: Event) => this.pointerUp(ev as PointerEvent, true);
    const cancel = (ev: Event) => this.pointerUp(ev as PointerEvent, false);
    const key = (ev: Event) => {
      if ((ev as KeyboardEvent).key === 'Escape') this.pointerUp(ev as unknown as PointerEvent, false);
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', cancel);
    window.addEventListener('keydown', key, true);
    this.stopDrag = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', cancel);
      window.removeEventListener('keydown', key, true);
    };
  }

  private pointerMove(e: PointerEvent): void {
    const p = this.press;
    if (!p) return;
    if (!this.dragged()) {
      if (Math.hypot(e.clientX - p.x, e.clientY - p.y) < DRAG_THRESHOLD) return;
      this.beginDrag(p);
    }
    if (this.ghost) {
      this.ghost.style.left = `${e.clientX - p.dx}px`;
      this.ghost.style.top = `${e.clientY - p.dy}px`;
    }
    const hit = this.hitTest(e.clientX, e.clientY);
    this.overCol.set(hit.col);
    this.overCard.set(hit.card);
  }

  private beginDrag(p: NonNullable<typeof this.press>): void {
    try {
      if (!Number.isNaN(p.pointerId) && p.pointerId !== undefined) p.el.setPointerCapture?.(p.pointerId);
    } catch {
      /* the pointer is already gone */
    }
    const r = p.el.getBoundingClientRect();
    const g = p.el.cloneNode(true) as HTMLElement;
    g.removeAttribute('data-id');
    g.removeAttribute('data-key');
    g.setAttribute('aria-hidden', 'true');
    Object.assign(g.style, {
      position: 'fixed', left: `${r.left}px`, top: `${r.top}px`, width: `${r.width}px`, margin: '0',
      pointerEvents: 'none', zIndex: '60', boxShadow: 'var(--shadow-pop)', opacity: '0.95',
    });
    // Keep the card's own state classes (amber, dashed) on the ghost.
    g.classList.remove('lifted', 'insert-before');
    g.classList.add('drag-ghost');
    this.host.nativeElement.appendChild(g);
    this.ghost = g;
    this.dragged.set(p.c);
  }

  /** Which column (and, for a Backlog reorder, which card) is under the point. */
  private hitTest(x: number, y: number): { col: number | null; card: string | null } {
    const under = document.elementFromPoint?.(x, y) ?? null;
    const colEl = under?.closest('.col') ?? null;
    if (!colEl) return { col: null, card: null };
    const col = Array.from(this.host.nativeElement.querySelectorAll('.col')).indexOf(colEl);
    const d = this.dragged();
    const cardEl = under?.closest('hmx-ticket-card') ?? null;
    const key = cardEl?.getAttribute('data-key') ?? null;
    const card = d?.t.state === 'backlog' && col === 0 && key !== d.key ? key : null;
    return { col: col < 0 ? null : col, card };
  }

  /** End the gesture: drop when `commit` and a drag was under way, abort otherwise. */
  private pointerUp(e: PointerEvent, commit: boolean): void {
    const d = this.dragged();
    const hit = commit && d ? this.hitTest(e.clientX, e.clientY) : null;
    this.endDrag();
    if (d) this.suppressClick = true;
    if (d && hit && hit.col !== null) this.drop(d, hit.col, hit.card);
  }

  private endDrag(): void {
    this.stopDrag?.();
    this.stopDrag = null;
    try {
      const p = this.press;
      if (p && p.pointerId !== undefined) p.el.releasePointerCapture?.(p.pointerId);
    } catch {
      /* already released */
    }
    this.ghost?.remove();
    this.ghost = null;
    this.press = null;
    this.dragged.set(null);
    this.overCol.set(null);
    this.overCard.set(null);
    // A click only follows a real drag release; clear the flag if none arrives.
    if (this.suppressClick) setTimeout(() => (this.suppressClick = false));
  }

  private drop(c: Card, col: number, target: string | null): void {
    const d = c.t;
    if (d.state === 'backlog' && col === 0) {
      if (target === null) return;
      const order = this.column(0).filter((x) => x.key !== c.key);
      order.splice(this.column(0).findIndex((x) => x.key === target), 0, c);
      // Each machine keeps its own order: only the dragged card's is sent.
      const own = (list: Card[]) => list.filter((x) => x.ws === c.ws).map((x) => x.t.id);
      const ids = own(order);
      if (ids.join() !== own(this.column(0)).join()) void this.run(() => this.svc.reorder(ids, c.ws));
      return;
    }
    const to = COLUMN_STATE[col];
    if (!to) return;
    const call = this.dropAction(c, to);
    if (call) void this.run(call);
    else if (!this.sameColumn(d, to)) this.notify.emit(`Can't move a ticket from ${this.columnName(d.state)} to ${this.columnName(to)}`);
  }

  private sameColumn(d: TicketDto, to: TicketState): boolean {
    return d.state === to || (d.state === 'blocked' && to === 'in_progress');
  }

  private columnName(state: TicketState): string {
    const i = state === 'blocked' ? 1 : COLUMN_STATE.indexOf(state);
    return this.board()?.columns[i] ?? state;
  }

  /**
   * What a drop asks of the backend, or null when it can't be allowed (the
   * card stays put): Backlog -> In Progress starts the ticket, Review ->
   * Done approves, anything -> Backlog resets. A blocked card already sits in
   * In Progress.
   */
  private dropAction(c: Card, to: TicketState): (() => Promise<void>) | null {
    const d = c.t;
    if (this.sameColumn(d, to)) return null;
    if (to === 'in_progress' && d.state === 'backlog') return async () => {
        const queued = await this.svc.start(d.id, c.ws);
        if (queued) this.notify.emit(`${ticketLabel(d)}: ${queued}`);
      };
    if (to === 'done' && d.state === 'review') {
      return () => this.confirmThen(`Approve ${ticketLabel(d)} and merge it into the base branch?`, 'Merge', () => this.svc.move(d.id, 'done', c.ws));
    }
    if (to === 'backlog') {
      const msg = `Reset ${ticketLabel(d)} to Backlog? This stops its agent and will delete its worktree and branch, including any commits.`;
      return () => this.confirmThen(msg, 'Reset', () => this.svc.move(d.id, 'backlog', c.ws));
    }
    return null;
  }

  /** Ask first (native dialog); declining does nothing. */
  private async confirmThen(message: string, okLabel: string, f: () => Promise<void>): Promise<void> {
    if (await this.api.confirmAction(message, okLabel)) await f();
  }

  /** Run an action; a refusal toasts its reason and refetches so the board shows the truth. */
  private async run(f: () => Promise<void>): Promise<void> {
    try {
      await f();
    } catch (e) {
      this.notify.emit(errText(e));
      void this.svc.refetch().catch(() => {});
    }
  }
}
