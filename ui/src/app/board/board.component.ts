import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, OnInit, afterNextRender, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { HmuxApi, TicketDto, TicketState } from '../api.service';
import { chatPaths } from '../drop';
import { BoardDraft, BoardService, MAX_SCREENSHOTS, isScreenshot } from './board.service';
import { ReviewDrawerComponent } from './review-drawer.component';
import { TicketCardComponent, ticketDot, ticketLabel } from './ticket-card.component';
import { TicketDraftComponent } from './ticket-draft.component';
import { TicketDrawerComponent } from './ticket-drawer.component';

/** Done tickets shown before "Show more"; each click reveals this many more. */
const DONE_PAGE = 10;

/** Pixels the pointer must travel before a press becomes a drag. */
const DRAG_THRESHOLD = 4;

/** The state a drop on each column asks for (Blocked cards live in In Progress). */
const COLUMN_STATE: TicketState[] = ['backlog', 'in_progress', 'review', 'done'];

/** Ticket ids in the order the board shows them: column by column, top to bottom. */
export function ticketOrder(cols: TicketDto[][]): number[] {
  return cols.flatMap((c) => c.map((t) => t.id));
}

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * A project's ticket board: four columns, cards you drag between them (or
 * within Backlog to reorder). A page: replaces the tab area while open. The board
 * only changes when the backend does, so a refused drop leaves the card in
 * place and says why through `notify`.
 */
@Component({
  selector: 'hmx-board',
  imports: [TicketCardComponent, TicketDraftComponent, TicketDrawerComponent, ReviewDrawerComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { tabindex: '-1' },
  template: `
    <header class="head">
      <h1 class="name">{{ workspaceName() }}</h1>
      @if (board(); as b) {
        @if (b.isGit) {
          <span class="count">@if (b.running) {<span class="live" aria-hidden="true"></span>}{{ b.running }} of {{ b.maxConcurrent }} running</span>
        }
      }
      <span class="spacer"></span>
      @if (hasEpics()) {
        <label class="show-sub"><input type="checkbox" [checked]="svc.showSubtasks()" (change)="svc.setShowSubtasks($any($event.target).checked)" />Show sub-tasks</label>
      }
      @if (board()?.isGit) {
        <button type="button" class="new-btn" [attr.aria-expanded]="formOpen()" (click)="toggleDraft()"><svg width="11" height="11" viewBox="0 0 12 12" aria-hidden="true"><path d="M6 1.5v9M1.5 6h9" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>New ticket</button>
      }
    </header>
    <div class="page">
      @if (board(); as b) {
        @if (!b.isGit) {
          <div class="empty">
            <h2>This project needs a git repo for the board</h2>
            <p>Tickets run in their own git worktrees.</p>
            <button type="button" class="init-btn" [disabled]="initing()" (click)="initRepo()">Initialise git repo</button>
            @if (initError()) {
              <p class="err" role="alert">{{ initError() }}</p>
            }
          </div>
        } @else {
          <div class="work">
            <div class="cols">
              @for (name of b.columns; track $index; let i = $index) {
                <section class="col" [class.over]="overCol() === i">
                  <h2 class="col-title"><span class="t">{{ name }}</span> <span class="n">{{ column(i).length }}</span>
                    @if (i === 0) {
                      <button type="button" class="add-btn" aria-label="New ticket" title="New ticket" (click)="openDraft()">+</button>
                    }
                    @if (i === 3 && column(i).length) {
                      <button type="button" class="add-btn archive-btn" aria-label="Archive all done tickets" title="Archive all done tickets" (click)="archiveDone()">Archive all</button>
                    }
                  </h2>
                  <div class="cards">
                    @if (i === 0 && formOpen()) {
                      <hmx-ticket-draft
                        [title]="draft().title" (titleChange)="patch({ title: $event })"
                        [description]="draft().description" (descriptionChange)="patch({ description: $event })"
                        [acceptance]="draft().acceptance" (acceptanceChange)="patch({ acceptance: $event })"
                        [epic]="draft().epic" (epicChange)="patch({ epic: $event })"
                        [screenshots]="draft().screenshots" (screenshotsChange)="patch({ screenshots: $event })"
                        [expanded]="true" [collapsible]="false" (dismiss)="patch({ open: false })"
                        [creating]="creating()" [error]="createError()" (create)="create()" (saveDraft)="create(true)" (planWithAi)="planWithAi()" (cancel)="resetForm()"
                      />
                    }
                    @for (t of visible(i); track t.id) {
                      <hmx-ticket-card
                        [attr.data-id]="t.id" [ticket]="t" [now]="now()" [maxRetries]="maxRetries()"
                        [agentSinceMs]="t.agentId ? (agentSince()[t.agentId] ?? null) : null"
                        [class.lifted]="dragged()?.id === t.id" [class.insert-before]="overCard() === t.id"
                        (pointerdown)="pointerDown(t, $event)" (click)="cardClick(t)"
                      />
                      @if (t.kind === 'epic' && !svc.showSubtasks() && subtasksOf(t).length) {
                        <button type="button" class="sub-toggle" [attr.aria-expanded]="expandedEpics().has(t.id)" (click)="toggleEpic(t.id)">
                          {{ expandedEpics().has(t.id) ? 'Hide' : 'Show' }} sub-tasks
                        </button>
                        @if (expandedEpics().has(t.id)) {
                          <ul class="sub-list">
                            @for (s of subtasksOf(t); track s.id) {
                              <li class="sub-row" (click)="svc.select(workspaceId(), s.id)">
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
      } @else if (svc.loading()) {
        <div class="loading" role="status" aria-live="polite"><span class="spinner" aria-hidden="true"></span>Setting up board…</div>
      }
      @if (selected(); as t) {
        <div class="modal-backdrop" (pointerdown)="onBackdrop($event)">
          <!-- Keyed on the ticket: stepping to another ticket starts a fresh view, never carrying typed text over. -->
          @for (k of [t.id]; track k) {
          @if (t.state === 'review') {
            <hmx-review-drawer [workspaceId]="workspaceId()" [ticket]="t" [position]="positionOf(t.id)" (step)="stepFrom(t.id, $event)" (popOut)="popOut($event)" [parent]="parentOf(t)" (openTicket)="svc.select(workspaceId(), $event)" (closed)="svc.select(workspaceId(), null)" (openTab)="openTab.emit($event)" />
          } @else {
            <hmx-ticket-drawer [workspaceId]="workspaceId()" [ticket]="t" [openPlan]="planFor() === t.id" [position]="positionOf(t.id)" (step)="stepFrom(t.id, $event)" (popOut)="popOut($event)" [subtasks]="subtasksOf(t)" [parent]="parentOf(t)" [noCheckCommand]="svc.noCheckCommand()" (closed)="svc.select(workspaceId(), null)" (openTab)="openTab.emit($event)" (openTicket)="svc.select(workspaceId(), $event)" />
          }
          }
        </div>
      }
    </div>
  `,
  styles: `
    /* A page: it fills the main area (the panes stay mounted, inert, beneath it). */
    :host { outline: none; position: absolute; inset: 0; z-index: 20; display: flex; flex-direction: column; background: var(--pane-bg); }
    button { font: inherit; color: inherit; cursor: default; }
    /* Ticket/review modal: the shared .hmx-modal-backdrop values (see styles.css). */
    /* Ticket quick look: a centred dialog over the dimmed board. */
    .modal-backdrop {
      position: absolute; inset: 0; z-index: 100; display: flex; justify-content: center; align-items: flex-start; padding-top: 64px;
      background: color-mix(in srgb, var(--shade) 55%, transparent);
      animation: modal-fade-in 140ms var(--ease);
    }
    .modal-backdrop > * { animation: panel-in 140ms var(--ease); }
    @keyframes modal-fade-in { from { opacity: 0; } to { opacity: 1; } }
    @keyframes panel-in { from { transform: translateY(4px); opacity: 0; } to { transform: none; opacity: 1; } }
    @media (prefers-reduced-motion: reduce) { .modal-backdrop, .modal-backdrop > * { animation: none; } }
    .head { flex: none; display: flex; align-items: center; gap: 16px; min-height: 60px; padding: 8px 40px 0; box-sizing: border-box; flex-wrap: wrap; }
    /* The project name is already in the title bar's picker: keep it for screen readers only. */
    .name { position: absolute; width: 1px; height: 1px; margin: -1px; padding: 0; overflow: hidden; clip-path: inset(50%); white-space: nowrap; border: 0; }
    .count { display: flex; align-items: center; gap: 6px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .live { width: 6px; height: 6px; border-radius: 50%; background: var(--st-running); }
    .spacer { flex: 1; }
    .new-btn {
      display: flex; align-items: center; gap: 6px; min-height: 30px; padding: 0 12px; border: 0; border-radius: 6px; background: transparent;
      color: var(--text-2); font-size: calc(12px * var(--text-scale, 1));
    }
    .new-btn:hover { background: var(--hover); color: var(--text); }
    .new-btn[aria-expanded='true'] { background: var(--selected); color: var(--text); }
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
    .sub-id { flex: none; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .sub-title { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .page { flex: 1; min-height: 0; display: flex; }
    .loading { flex: 1; display: flex; align-items: center; justify-content: center; gap: 10px; color: var(--text-3); font-size: calc(13px * var(--text-scale, 1)); }
    .spinner { width: 14px; height: 14px; border: 2px solid var(--hairline); border-top-color: var(--accent); border-radius: 50%; animation: spin 0.8s linear infinite; }
    @keyframes spin { to { transform: rotate(360deg); } }
    @media (prefers-reduced-motion: reduce) { .spinner { animation-duration: 3s; } }
    .work { flex: 1; min-width: 0; display: flex; flex-direction: column; }
    .cols { flex: 1; min-height: 0; display: grid; grid-template-columns: repeat(4, minmax(200px, 1fr)); gap: 32px; padding: 12px 40px 0; overflow-x: auto; }
    .col { display: flex; flex-direction: column; min-height: 0; min-width: 0; margin: 0 -8px; padding: 0 8px; border-radius: 10px; transition: background 120ms var(--ease); }
    .col-title {
      flex: none; display: flex; align-items: center; gap: 8px; margin: 0; padding: 8px 0 12px; font-size: calc(12.5px * var(--text-scale, 1)); font-weight: 500; color: var(--text-2);
    }
    .add-btn { margin-left: auto; width: 24px; height: 24px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); font-size: calc(16px * var(--text-scale, 1)); line-height: 1; }
    .add-btn:hover { background: var(--hover); color: var(--text); }
    .archive-btn { width: auto; padding: 0 8px; font-size: calc(11.5px * var(--text-scale, 1)); font-weight: 400; }
    .more-btn { flex: none; min-height: 32px; padding: 0 13px; border: 0; border-radius: 8px; background: transparent; color: var(--text-3); text-align: left; font-size: calc(12px * var(--text-scale, 1)); }
    .more-btn:hover { background: var(--hover); color: var(--text); }
    .col-title .n { color: var(--text-3); font-weight: 400; font-variant-numeric: tabular-nums; }
    .col.over { background: var(--hover); }
    hmx-ticket-card { touch-action: none; user-select: none; -webkit-user-select: none; }
    hmx-ticket-card.lifted { opacity: 0.4; }
    hmx-ticket-card.insert-before { box-shadow: 0 -4px 0 -2px var(--accent); }
    .cards { flex: 1; min-height: 0; overflow-y: auto; display: flex; flex-direction: column; gap: 6px; padding: 0 0 32px; }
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
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);

  /** Merge errors already toasted, by ticket id, so a refetch does not repeat one. */
  private readonly toasted = new Map<number, string>();

  constructor() {
    // Keyboard focus moves in from the (inert) panes underneath.
    afterNextRender(() => this.host.nativeElement.focus());
    // The open-with-chat request is for that one arrival: drop it once the view moves on.
    effect(() => {
      const sel = this.selectedId();
      if (sel !== untracked(() => this.planFor())) untracked(() => this.planFor.set(null));
    });
    // A failed merge leaves the ticket in Review: say so once when the error appears.
    effect(() => {
      for (const t of this.board()?.tickets ?? []) {
        const e = t.state === 'review' ? (t.lastError ?? '') : '';
        if (e && this.toasted.get(t.id) !== e) this.notify.emit(`T-${t.id} merge failed: ${e}`);
        if (e) this.toasted.set(t.id, e);
        else this.toasted.delete(t.id);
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
  readonly openTicketTab = output<number>();
  /** Agent id → its last status change (ms), so cards time like their agent's tab. */
  readonly agentSince = input<Record<string, number>>({});

  protected readonly board = this.svc.board;

  /** A pointerdown on the dimmed backdrop itself (not the modal) closes the open ticket. */
  protected onBackdrop(e: PointerEvent): void {
    if (e.target === e.currentTarget) this.svc.select(this.workspaceId(), null);
  }

  private readonly order = computed(() => ticketOrder(this.byColumn()));
  protected positionOf(id: number): { index: number; total: number } | null {
    const o = this.order();
    const index = o.indexOf(id);
    return index < 0 ? null : { index, total: o.length };
  }

  /** Quick look's previous / next: the neighbour in board order, staying put at either end. */
  protected stepFrom(id: number, d: -1 | 1): void {
    const o = this.order();
    const next = o[o.indexOf(id) + d];
    if (next !== undefined) this.svc.select(this.workspaceId(), next);
  }

  protected popOut(id: number): void {
    this.svc.select(this.workspaceId(), null);
    this.openTicketTab.emit(id);
  }

  protected readonly maxRetries = this.svc.maxRetries;
  protected readonly now = signal(Date.now());
  /** The ticket being dragged (set once the pointer has moved past the threshold). */
  protected readonly dragged = signal<TicketDto | null>(null);
  /** The column index under the pointer while dragging, and the Backlog card it would land before. */
  protected readonly overCol = signal<number | null>(null);
  protected readonly overCard = signal<number | null>(null);
  private press: { t: TicketDto; x: number; y: number; el: HTMLElement; dx: number; dy: number; pointerId: number } | null = null;
  private ghost: HTMLElement | null = null;
  private suppressClick = false;
  private stopDrag: (() => void) | null = null;
  protected readonly selectedId = computed(() => this.svc.selectedId(this.workspaceId()));
  /** The ticket whose drawer is open, from the live board so it follows the backend. */
  protected readonly selected = computed(() => this.board()?.tickets.find((t) => t.id === this.selectedId()) ?? null);
  protected readonly draft = computed(() => this.svc.draft(this.workspaceId()));
  protected readonly formOpen = computed(() => this.draft().open);
  protected readonly creating = signal(false);
  protected readonly createError = signal('');
  protected readonly initing = signal(false);
  protected readonly initError = signal('');

  private readonly byColumn = computed(() => {
    const cols: TicketDto[][] = [[], [], [], []];
    const showSub = this.svc.showSubtasks();
    for (const t of this.board()?.tickets ?? []) {
      // Sub-tasks live under their epic unless the board header asks for their own cards.
      if (t.parentId != null && !showSub) continue;
      cols[t.state === 'blocked' ? 1 : Math.max(0, COLUMN_STATE.indexOf(t.state))].push(t);
    }
    // Done: most recently finished first.
    cols[3].sort((a, b) => b.updatedMs - a.updatedMs);
    return cols;
  });
  protected readonly hasEpics = computed(() => (this.board()?.tickets ?? []).some((t) => t.kind === 'epic'));
  /** Epics whose compact sub-task list is open. */
  protected readonly expandedEpics = signal<ReadonlySet<number>>(new Set());
  protected readonly dotOf = ticketDot;
  protected readonly labelOf = ticketLabel;

  protected subtasksOf(t: TicketDto): TicketDto[] {
    if (t.kind !== 'epic') return [];
    const all = this.board()?.tickets ?? [];
    return (t.subtaskIds ?? []).map((id) => all.find((x) => x.id === id)).filter((x): x is TicketDto => !!x);
  }

  protected parentOf(t: TicketDto): TicketDto | null {
    return t.parentId == null ? null : (this.board()?.tickets.find((x) => x.id === t.parentId) ?? null);
  }

  protected toggleEpic(id: number): void {
    this.expandedEpics.update((s) => {
      const n = new Set(s);
      if (!n.delete(id)) n.add(id);
      return n;
    });
  }

  /** How many Done tickets are shown (grows by `DONE_PAGE` per "Show more"). */
  private readonly doneShown = signal(DONE_PAGE);

  ngOnInit(): void {
    this.svc.open(this.workspaceId(), (m) => this.notify.emit(m)).catch((e) => this.notify.emit(errText(e)));
    const tick = setInterval(() => this.now.set(Date.now()), 1000);
    // A file dropped while the form is open: images become screenshots (while
    // there is room); anything else adds its path to the description (the agent reads it).
    const un = this.api.onFileDrop((e) => {
      if (e.type === 'drop' && this.formOpen() && e.paths.length) {
        const shots = [...this.draft().screenshots];
        const rest: string[] = [];
        for (const p of e.paths) {
          if (isScreenshot(p) && shots.length < MAX_SCREENSHOTS) {
            if (!shots.includes(p)) shots.push(p);
          } else rest.push(p);
        }
        const patch: Partial<BoardDraft> = { screenshots: shots };
        if (rest.length) {
          const d = this.draft().description;
          patch.description = (d && !d.endsWith('\n') ? d + '\n' : d) + chatPaths(rest);
        }
        this.patch(patch);
      }
    });
    this.destroyRef.onDestroy(() => {
      clearInterval(tick);
      this.endDrag();
      void un.then((f) => f());
      this.svc.close();
    });
  }

  protected column(i: number): TicketDto[] {
    return this.byColumn()[i] ?? [];
  }

  /** The cards shown in a column: Done is capped until "Show more". */
  protected visible(i: number): TicketDto[] {
    const c = this.column(i);
    return i === 3 ? c.slice(0, this.doneShown()) : c;
  }

  protected showMore(): void {
    this.doneShown.update((n) => n + DONE_PAGE);
  }

  /** Archive every Done ticket (after a native confirm); the board refetches. */
  protected archiveDone(): void {
    const n = this.column(3).length;
    void this.run(() =>
      this.confirmThen(`Archive ${n} done ticket${n === 1 ? '' : 's'}? They are hidden from the board.`, 'Archive', () => this.svc.archiveDone()),
    );
  }

  protected toggleDraft(): void {
    if (this.formOpen()) this.resetForm();
    else this.openDraft();
  }

  /** New ticket opens as a modal; a closed one comes back with what was typed. */
  protected openDraft(): void {
    this.patch({ open: true, expanded: true });
  }

  protected patch(p: Partial<BoardDraft>): void {
    this.svc.patchDraft(this.workspaceId(), p);
  }

  /** Cancel or finish: the draft is discarded. */
  protected resetForm(): void {
    this.createError.set('');
    this.svc.clearDraft(this.workspaceId());
  }

  protected async create(draft = false): Promise<void> {
    const d = this.draft();
    if (!d.title.trim() || this.creating()) return;
    this.creating.set(true);
    this.createError.set('');
    try {
      await this.svc.create(d.title, d.description, d.acceptance, d.screenshots, draft, d.epic ? 'epic' : 'task');
      this.resetForm();
    } catch (e) {
      this.createError.set(errText(e));
    } finally {
      this.creating.set(false);
    }
  }

  /** The ticket just made from New ticket → Plan with AI: its quick look opens with the chat. */
  protected readonly planFor = signal<number | null>(null);

  /** New ticket → Plan with AI: save it as a draft, then open it with its planning chat. */
  protected async planWithAi(): Promise<void> {
    const d = this.draft();
    if (!d.title.trim() || this.creating()) return;
    this.creating.set(true);
    this.createError.set('');
    try {
      const t = await this.api.ticketCreate(this.workspaceId(), d.title.trim(), d.description, d.acceptance, d.screenshots, true, d.epic ? 'epic' : 'task');
      this.resetForm();
      this.planFor.set(t.id);
      await this.svc.refetch();
      this.svc.select(this.workspaceId(), t.id);
    } catch (e) {
      this.createError.set(errText(e));
    } finally {
      this.creating.set(false);
    }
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

  protected cardClick(t: TicketDto): void {
    if (this.suppressClick) {
      this.suppressClick = false;
      return;
    }
    this.svc.select(this.workspaceId(), t.id);
  }

  /**
   * Cards drag with pointer events: the webview's native drag-drop handling
   * swallows HTML5 drag events. A press only becomes a drag after moving a few
   * pixels, so a plain click still opens the card.
   */
  protected pointerDown(t: TicketDto, e: PointerEvent | MouseEvent): void {
    if (e.button !== 0 || this.press) return;
    // Stop the press starting a text selection that spreads over the board as the card moves.
    e.preventDefault();
    window.getSelection()?.removeAllRanges();
    const el = e.currentTarget as HTMLElement;
    const r = el.getBoundingClientRect();
    this.press = { t, x: e.clientX, y: e.clientY, el, dx: e.clientX - r.left, dy: e.clientY - r.top, pointerId: (e as PointerEvent).pointerId };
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
    g.setAttribute('aria-hidden', 'true');
    Object.assign(g.style, {
      position: 'fixed', left: `${r.left}px`, top: `${r.top}px`, width: `${r.width}px`, margin: '0',
      pointerEvents: 'none', zIndex: '60', boxShadow: 'var(--shadow-pop)', opacity: '0.95',
    });
    g.className = 'drag-ghost';
    this.host.nativeElement.appendChild(g);
    this.ghost = g;
    this.dragged.set(p.t);
  }

  /** Which column (and, for a Backlog reorder, which card) is under the point. */
  private hitTest(x: number, y: number): { col: number | null; card: number | null } {
    const under = document.elementFromPoint?.(x, y) ?? null;
    const colEl = under?.closest('.col') ?? null;
    if (!colEl) return { col: null, card: null };
    const col = Array.from(this.host.nativeElement.querySelectorAll('.col')).indexOf(colEl);
    const d = this.dragged();
    const cardEl = under?.closest('hmx-ticket-card') ?? null;
    const id = cardEl ? Number(cardEl.getAttribute('data-id')) : NaN;
    const card = d?.state === 'backlog' && col === 0 && !Number.isNaN(id) && id !== d.id ? id : null;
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

  private drop(d: TicketDto, col: number, targetId: number | null): void {
    if (d.state === 'backlog' && col === 0) {
      if (targetId === null) return;
      const ids = this.column(0).map((t) => t.id).filter((id) => id !== d.id);
      ids.splice(this.column(0).findIndex((t) => t.id === targetId), 0, d.id);
      void this.run(() => this.svc.reorder(ids));
      return;
    }
    const to = COLUMN_STATE[col];
    if (!to) return;
    const call = this.dropAction(d, to);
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
  private dropAction(d: TicketDto, to: TicketState): (() => Promise<void>) | null {
    if (this.sameColumn(d, to)) return null;
    if (to === 'in_progress' && d.state === 'backlog') return async () => {
        const queued = await this.svc.start(d.id);
        if (queued) this.notify.emit(`T-${d.id}: ${queued}`);
      };
    if (to === 'done' && d.state === 'review') {
      return () => this.confirmThen(`Approve T-${d.id} and merge it into the base branch?`, 'Merge', () => this.svc.move(d.id, 'done'));
    }
    if (to === 'backlog') {
      const msg = `Reset T-${d.id} to Backlog? This stops its agent and will delete its worktree and branch, including any commits.`;
      return () => this.confirmThen(msg, 'Reset', () => this.svc.move(d.id, 'backlog'));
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
