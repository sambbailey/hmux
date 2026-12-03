import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, OnInit, afterNextRender, computed, effect, inject, input, output, signal } from '@angular/core';
import { HmuxApi, TicketDto, TicketState } from '../api.service';
import { chatPaths } from '../drop';
import { BoardService } from './board.service';
import { ReviewDrawerComponent } from './review-drawer.component';
import { TicketCardComponent } from './ticket-card.component';
import { TicketDrawerComponent } from './ticket-drawer.component';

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
@Component({
  selector: 'hmx-board',
  imports: [TicketCardComponent, TicketDrawerComponent, ReviewDrawerComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { tabindex: '-1' },
  template: `
    <header class="head">
      <h1 class="name">{{ workspaceName() }}</h1>
      @if (board(); as b) {
        @if (b.isGit) {
          <span class="count">{{ b.running }} of {{ b.maxConcurrent }} running</span>
        }
      }
      <span class="spacer"></span>
      <button type="button" class="link" (click)="openSettings.emit()">Board settings</button>
      @if (board()?.isGit) {
        <button type="button" class="new-btn" [attr.aria-expanded]="formOpen()" (click)="formOpen.set(!formOpen())">New ticket</button>
      }
    </header>
    <div class="page">
      @if (board(); as b) {
        @if (!b.isGit) {
          <div class="empty">
            <h2>This project needs a git repo for the board</h2>
            <p>Tickets run in their own git worktrees.</p>
          </div>
        } @else {
          <div class="work">
            @if (formOpen()) {
              <form class="new-form" (submit)="$event.preventDefault(); create()" (keydown.escape)="$event.stopPropagation(); resetForm()">
                <input type="text" placeholder="Title" aria-label="Title" autocomplete="off" spellcheck="false"
                  [value]="title()" (input)="title.set($any($event.target).value)" />
                <textarea rows="4" placeholder="Description (markdown)" aria-label="Description" spellcheck="false"
                  [value]="description()" (input)="description.set($any($event.target).value)"></textarea>
                <textarea rows="2" placeholder="Acceptance criteria" aria-label="Acceptance" spellcheck="false"
                  [value]="acceptance()" (input)="acceptance.set($any($event.target).value)"></textarea>
                <div class="actions">
                  <button type="button" class="secondary" (click)="resetForm()">Cancel</button>
                  <button type="submit" class="create" [disabled]="!title().trim() || creating()">Create</button>
                </div>
              </form>
            }
            <div class="cols">
              @for (name of b.columns; track $index; let i = $index) {
                <section class="col" (dragover)="$event.preventDefault()" (drop)="dropOnColumn(i, $event)">
                  <h2 class="col-title"><span class="t">{{ name }}</span> <span class="n">{{ column(i).length }}</span></h2>
                  <div class="cards">
                    @for (t of column(i); track t.id) {
                      <hmx-ticket-card
                        [attr.data-id]="t.id" [ticket]="t" [now]="now()" [maxRetries]="maxRetries()"
                        (dragstart)="dragStart(t, $event)" (dragend)="dragged.set(null)"
                        (drop)="dropOnCard(t, $event)" (click)="selectedId.set(t.id)"
                      />
                    }
                  </div>
                </section>
              }
            </div>
          </div>
        }
      }
      @if (selected(); as t) {
        @if (t.state === 'review') {
          <hmx-review-drawer [workspaceId]="workspaceId()" [ticket]="t" (closed)="selectedId.set(null)" (openTab)="openTab.emit($event)" />
        } @else {
          <hmx-ticket-drawer [workspaceId]="workspaceId()" [ticket]="t" (closed)="selectedId.set(null)" (openTab)="openTab.emit($event)" />
        }
      }
    </div>
  `,
  styles: `
    /* A page: it fills the main area (the panes stay mounted, inert, beneath it). */
    :host { outline: none; position: absolute; inset: 0; z-index: 20; display: flex; flex-direction: column; background: var(--pane-bg); }
    button { font: inherit; color: inherit; cursor: default; }
    .head { flex: none; display: flex; align-items: center; gap: 12px; min-height: 48px; padding: 0 24px; box-sizing: border-box; border-bottom: 1px solid var(--hairline); }
    .name { margin: 0; font-size: calc(14px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .count { color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .spacer { flex: 1; }
    .link { padding: 0; border: 0; background: transparent; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); text-decoration: underline; text-underline-offset: 2px; }
    .link:hover { color: var(--text); }
    .new-btn, .secondary, .create {
      min-height: 28px; padding: 0 12px; border: 1px solid var(--field-border); border-radius: 6px; background: transparent;
      color: var(--text-2); font-size: calc(12px * var(--text-scale, 1));
    }
    .new-btn:hover, .secondary:hover { background: var(--hover); color: var(--text); }
    .new-btn[aria-expanded='true'] { background: var(--selected); color: var(--text); }
    .create { background: var(--primary-bg); border-color: var(--primary-bg); color: var(--primary-fg); font-weight: 500; }
    .create:disabled { opacity: 0.4; }
    button:focus-visible, input:focus-visible, textarea:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .page { flex: 1; min-height: 0; display: flex; }
    .work { flex: 1; min-width: 0; display: flex; flex-direction: column; }
    .new-form {
      flex: none; display: flex; flex-direction: column; gap: 8px; max-width: 640px; margin: 16px 24px 0; padding: 12px;
      box-sizing: border-box; background: var(--surface); border: 1px solid var(--hairline); border-radius: 8px;
    }
    input, textarea {
      width: 100%; box-sizing: border-box; padding: 6px 10px; color: var(--text); background: var(--pane-bg);
      border: 1px solid var(--field-border); border-radius: 6px; font: inherit; font-size: calc(12.5px * var(--text-scale, 1)); resize: vertical;
    }
    input:focus, textarea:focus { border-color: #5a5a63; outline: none; box-shadow: 0 0 0 3px rgba(237, 237, 239, 0.08); }
    .actions { display: flex; justify-content: flex-end; gap: 8px; }
    .cols { flex: 1; min-height: 0; display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 12px; padding: 16px 24px 24px; }
    .col { display: flex; flex-direction: column; min-height: 0; min-width: 0; background: var(--sidebar-bg); border: 1px solid var(--hairline); border-radius: 8px; }
    .col-title {
      flex: none; margin: 0; padding: 10px 12px 8px; font-size: calc(11px * var(--text-scale, 1)); font-weight: 600; color: var(--text-3);
      text-transform: uppercase; letter-spacing: 0.06em;
    }
    .col-title .n { margin-left: 4px; font-weight: 400; font-variant-numeric: tabular-nums; }
    .cards { flex: 1; min-height: 0; overflow-y: auto; display: flex; flex-direction: column; gap: 8px; padding: 0 8px 8px; }
    .empty { margin: auto; text-align: center; color: var(--text-3); }
    .empty h2 { margin: 0 0 4px; font-size: calc(14px * var(--text-scale, 1)); font-weight: 600; color: var(--text-2); }
    .empty p { margin: 0; }
  `,
})
export class BoardComponent implements OnInit {
  private readonly api = inject(HmuxApi);
  private readonly svc = inject(BoardService);
  private readonly destroyRef = inject(DestroyRef);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);

  /** Merge errors already toasted, by ticket id, so a refetch does not repeat one. */
  private readonly toasted = new Map<number, string>();

  constructor() {
    // Keyboard focus moves in from the (inert) panes underneath.
    afterNextRender(() => this.host.nativeElement.focus());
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
  /** Open Settings on the Board section with this project selected. */
  readonly openSettings = output<void>();
  /** Show this agent's tab (the app selects it and closes the board). */
  readonly openTab = output<string>();

  protected readonly board = this.svc.board;
  protected readonly maxRetries = this.svc.maxRetries;
  protected readonly now = signal(Date.now());
  protected readonly dragged = signal<TicketDto | null>(null);
  protected readonly selectedId = signal<number | null>(null);
  /** The ticket whose drawer is open, from the live board so it follows the backend. */
  protected readonly selected = computed(() => this.board()?.tickets.find((t) => t.id === this.selectedId()) ?? null);
  protected readonly formOpen = signal(false);
  protected readonly creating = signal(false);
  protected readonly title = signal('');
  protected readonly description = signal('');
  protected readonly acceptance = signal('');

  private readonly byColumn = computed(() => {
    const cols: TicketDto[][] = [[], [], [], []];
    for (const t of this.board()?.tickets ?? []) {
      cols[t.state === 'blocked' ? 1 : Math.max(0, COLUMN_STATE.indexOf(t.state))].push(t);
    }
    return cols;
  });

  ngOnInit(): void {
    this.svc.open(this.workspaceId(), (m) => this.notify.emit(m)).catch((e) => this.notify.emit(errText(e)));
    const tick = setInterval(() => this.now.set(Date.now()), 1000);
    // A file dropped while the form is open adds its path to the description (the agent reads it).
    const un = this.api.onFileDrop((e) => {
      if (e.type === 'drop' && this.formOpen() && e.paths.length) {
        this.description.update((d) => (d && !d.endsWith('\n') ? d + '\n' : d) + chatPaths(e.paths));
      }
    });
    this.destroyRef.onDestroy(() => {
      clearInterval(tick);
      void un.then((f) => f());
      this.svc.close();
    });
  }

  protected column(i: number): TicketDto[] {
    return this.byColumn()[i] ?? [];
  }

  protected resetForm(): void {
    this.formOpen.set(false);
    this.title.set('');
    this.description.set('');
    this.acceptance.set('');
  }

  protected async create(): Promise<void> {
    if (!this.title().trim() || this.creating()) return;
    this.creating.set(true);
    try {
      await this.svc.create(this.title(), this.description(), this.acceptance());
      this.resetForm();
    } catch (e) {
      this.notify.emit(errText(e));
    } finally {
      this.creating.set(false);
    }
  }

  protected dragStart(t: TicketDto, e: DragEvent): void {
    this.dragged.set(t);
    e.dataTransfer?.setData('text/plain', `T-${t.id}`);
  }

  /** Drop on a card: reorders within Backlog; anywhere else it is a drop on that card's column. */
  protected dropOnCard(target: TicketDto, e: Event): void {
    const d = this.dragged();
    if (!d) return;
    if (d.state === 'backlog' && target.state === 'backlog') {
      e.preventDefault();
      e.stopPropagation();
      this.dragged.set(null);
      if (d.id === target.id) return;
      const ids = this.column(0).map((t) => t.id).filter((id) => id !== d.id);
      ids.splice(this.column(0).findIndex((t) => t.id === target.id), 0, d.id);
      void this.run(() => this.svc.reorder(ids));
    }
  }

  protected dropOnColumn(i: number, e: Event): void {
    e.preventDefault();
    const d = this.dragged();
    this.dragged.set(null);
    const to = COLUMN_STATE[i];
    if (!d || !to) return;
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
    if (to === 'in_progress' && d.state === 'backlog') return () => this.svc.start(d.id);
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
