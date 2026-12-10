import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, computed, effect, inject, input, output, signal, untracked, viewChild } from '@angular/core';
import { AgentDto, HmuxApi, TicketDetailDto, TicketDto } from '../api.service';
import { ChatPaneComponent } from '../chat-pane.component';
import { ClaudeMarkComponent } from '../claude-mark.component';
import { WorkspaceStore } from '../workspace-store';
import { BoardService } from './board.service';
import { PlanCardComponent } from './plan-card.component';
import { PlanStagesComponent } from './plan-stages.component';
import { ScreenshotStripComponent } from './screenshot-strip.component';

const errText = (e: unknown): string => (e instanceof Error ? e.message : String(e));
const TITLE_MAX = 60;

/** A ticket title from the owner's first thought: its first line, cut at 60 characters on a word boundary. */
export function ticketTitle(thought: string): string {
  const line = thought.split('\n').map((l) => l.trim()).find((l) => l) ?? '';
  if (line.length <= TITLE_MAX) return line;
  const cut = line.slice(0, TITLE_MAX);
  if (line[TITLE_MAX] === ' ') return cut;
  const at = cut.lastIndexOf(' ');
  return (at > 0 ? cut.slice(0, at) : cut).trimEnd();
}

/**
 * ⌘K → New ticket as a chat first (frames 1–3 of the plan-first mock): one
 * textarea; Enter makes the Backlog ticket and opens its planner, and the
 * dialog grows into the chat with the ticket filling in beside it. The open
 * ticket lives in the workspace draft, so Esc and reopening come back to it.
 */
@Component({
  selector: 'hmx-plan-dialog',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ChatPaneComponent, ClaudeMarkComponent, PlanCardComponent, PlanStagesComponent, ScreenshotStripComponent],
  host: { '(keydown)': 'onKey($event)' },
  template: `
    <div class="head">
      <hmx-claude-mark />
      <span class="ttl"><span class="nm">{{ headline() }}</span>@if (named()) { <span class="id mono">T-{{ ticketId() }}</span> }</span>
      <span class="sp"></span>
      @if (ticketId() === null) {
        @if (workspaceName()) { <span class="chip">{{ workspaceName() }}</span> }
      } @else {
        <hmx-plan-stages [stage]="ticket()?.planStage ?? 'talk'" />
        <button type="button" class="tab-btn" aria-label="Open in tab" title="Open in tab" (click)="openInTab()">
          <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true"><path d="M5 2H2.5v7.5H10V7M7 1.5h3.5V5M10.5 1.5 5.5 6.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>
        </button>
      }
    </div>
    @if (ticketId() === null) {
      <div class="ask">
        <textarea
          #ask rows="8" aria-label="New ticket" spellcheck="false" [value]="thought()" [disabled]="busy()"
          placeholder="What are you thinking? Claude reads the code, talks it through with you, and writes the plan."
          (input)="setThought($any($event.target).value)" (keydown)="onAskKey($event)" (paste)="strip()?.paste($event)"
        ></textarea>
        <hmx-screenshot-strip [screenshots]="shots()" (screenshotsChange)="setShots($event)" />
      </div>
      @if (error(); as e) { <div class="err" role="alert">{{ e }}</div> }
      <div class="rows">
        <div class="row on" role="button" tabindex="0" (click)="start()" (keydown.enter)="start(); $event.stopPropagation()">
          <span class="ic"><hmx-claude-mark /></span>Plan it with Claude<span class="k"><kbd>↵</kbd></span>
        </div>
        <div class="row" role="button" tabindex="0" (click)="manual()" (keydown.enter)="manual(); $event.stopPropagation()">
          <span class="ic" aria-hidden="true">≡</span>Write it myself<span class="k"><kbd>⌘E</kbd></span>
        </div>
      </div>
    } @else {
      <div class="split">
        <div class="chat">
          @if (agent(); as a) {
            <hmx-chat-pane class="pane" [agent]="a" [active]="false" [embedded]="true" [placeholder]="asksForChange() ? 'Ask for a change…' : 'Reply…'" />
          }
        </div>
        <div class="side">
          @if (ticket(); as t) {
            <hmx-plan-card [ticket]="t" [subtasks]="subtasks()" [busy]="busy()" [queued]="queued()" [plannerWorking]="plannerWorking()" [error]="error()" (approve)="approve()" (openMock)="openMock(t.id)" />
          }
        </div>
      </div>
    }
  `,
  styles: `
    :host { display: flex; flex-direction: column; flex: 1; min-height: 0; }
    .head { flex: none; display: flex; align-items: center; gap: 8px; height: 44px; padding: 0 16px; font-size: calc(13px * var(--text-scale, 1)); }
    :host-context(.wide) .head { border-bottom: 1px solid var(--hairline); }
    .ttl { display: flex; align-items: baseline; gap: 8px; min-width: 0; font-weight: 500; color: var(--text-2); }
    .ttl .nm { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .ttl .id { flex: none; font-weight: 400; color: var(--text-3); }
    .sp { flex: 1; }
    .tab-btn { flex: none; display: grid; place-items: center; width: 30px; height: 30px; margin-right: -6px; padding: 0; border: 0; border-radius: 8px; background: transparent; color: var(--text-3); cursor: default; }
    .tab-btn:hover { background: var(--hover); color: var(--text); }
    .tab-btn:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .chip { font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    .ask { display: flex; flex-direction: column; gap: 4px; padding: 0 16px 12px; }
    textarea { flex: none; min-height: 170px; resize: none; border: 0; outline: 0; background: transparent; color: var(--text); font: inherit; font-size: calc(14px * var(--text-scale, 1)); line-height: 1.45; }
    textarea::placeholder { color: var(--text-3); }
    .err { padding: 0 16px 8px; color: var(--danger); font-size: calc(12px * var(--text-scale, 1)); }
    .rows { padding: 6px; border-top: 1px solid var(--hairline); }
    .row { display: flex; align-items: center; gap: 10px; height: 32px; padding: 0 10px; border-radius: 6px; color: var(--text-2); font-size: calc(12.5px * var(--text-scale, 1)); cursor: default; }
    .row:hover { background: var(--hover); }
    .row.on { background: var(--row-active); color: var(--text); }
    .row .ic { width: 16px; display: grid; place-items: center; text-align: center; color: var(--text-3); }
    .row .k { margin-left: auto; }
    .row:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    kbd { font: calc(11px * var(--text-scale, 1)) var(--font-mono); color: var(--text-3); }
    .split { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(0, 1fr) minmax(420px, 1fr); }
    .chat { display: flex; flex-direction: column; min-width: 0; min-height: 0; border-right: 1px solid var(--hairline); }
    .pane { flex: 1; min-height: 0; padding: 0 16px 12px; }
    .side { min-height: 0; display: flex; flex-direction: column; background: var(--pane-bg); }
    .side hmx-plan-card { flex: 1; }
  `,
})
export class PlanDialogComponent {
  private readonly api = inject(HmuxApi);
  private readonly board = inject(BoardService);
  private readonly store = inject(WorkspaceStore);

  readonly workspaceId = input.required<string>();
  readonly workspaceName = input('');
  /** Esc: close ⌘K, keeping the open ticket. */
  readonly closed = output<void>();
  /** Approved and started: the ticket to show on the board. */
  readonly approved = output<number>();
  /** ⧉: hand the open ticket to its ticket tab, which hosts the same planning chat. */
  readonly openTab = output<number>();

  protected readonly busy = signal(false);
  protected readonly error = signal('');
  /** Approve's queue message (e.g. waiting for a slot): shown, not an error. */
  protected readonly queued = signal('');
  /** What was typed before Enter lives in the draft, so Esc keeps it. */
  protected readonly thought = computed(() => this.board.draft(this.workspaceId()).description);
  /** The screenshots picked or pasted on the first prompt; they live in the draft too. */
  protected readonly shots = computed(() => this.board.draft(this.workspaceId()).screenshots);
  protected readonly strip = viewChild(ScreenshotStripComponent);
  private readonly detail = signal<TicketDetailDto | null>(null);
  protected readonly subtasks = signal<TicketDto[]>([]);
  private readonly opened = signal<string | null>(null);
  /** A ticketPlanOpen is in flight: a board event meanwhile must not open a second planner. */
  private opening = false;

  protected readonly ticketId = computed(() => this.board.draft(this.workspaceId()).planTicket);
  protected readonly ticket = computed(() => this.detail()?.ticket ?? null);
  protected readonly plannerWorking = computed(() => this.agent()?.status === 'running');
  /** The planner (or owner) has renamed the ticket, so its title is worth showing. */
  protected readonly named = computed(() => {
    const t = this.ticket();
    return t !== null && !t.naming;
  });
  protected readonly headline = computed(() => {
    const id = this.ticketId();
    if (id === null) return 'New ticket';
    return 'Planning ' + (this.named() ? this.ticket()!.title : 'T-' + id);
  });
  /** Past the first chat stages, the composer is for changes. */
  protected readonly asksForChange = computed(() => ['plan', 'approve', 'approved'].includes(this.ticket()?.planStage ?? 'talk'));
  private readonly agentId = computed(() => this.opened() ?? this.detail()?.planAgent ?? null);
  protected readonly agent = computed<AgentDto | null>(() => {
    const id = this.agentId();
    if (!id) return null;
    for (const w of this.store.workspaces()) {
      const a = w.agents.find((x) => x.id === id);
      if (a) return a;
    }
    return { id, name: 'Planning', status: 'idle', kind: 'acp', planOf: `T-${this.ticketId()}` } as AgentDto;
  });

  private readonly askRef = viewChild<ElementRef<HTMLTextAreaElement>>('ask');

  constructor() {
    // Opening New ticket (or coming back to it) puts the caret in the box, so typing starts at once.
    effect(() => this.askRef()?.nativeElement.focus());
    effect(() => {
      const id = this.ticketId();
      untracked(() => void this.load(id));
    });
    const off = this.api.onBoardChanged((e) => {
      const id = this.ticketId();
      if (e.workspaceId === this.workspaceId() && id !== null) void this.load(id);
    });
    inject(DestroyRef).onDestroy(() => {
      void off.then((f) => f());
      if (this.queued()) this.board.patchDraft(this.workspaceId(), { planTicket: null });
    });
  }

  protected setThought(v: string): void {
    this.board.patchDraft(this.workspaceId(), { description: v });
  }

  /** Leave the modal for the ticket tab: the draft forgets the ticket so ⌘K starts fresh; the planner keeps running. */
  protected openInTab(): void {
    const id = this.ticketId();
    if (id === null) return;
    this.board.patchDraft(this.workspaceId(), { planTicket: null });
    this.openTab.emit(id);
  }

  protected setShots(screenshots: string[]): void {
    this.board.patchDraft(this.workspaceId(), { screenshots });
  }

  private async load(id: number | null): Promise<void> {
    if (id === null) {
      this.detail.set(null);
      this.opened.set(null);
      this.subtasks.set([]);
      return;
    }
    const ws = this.workspaceId();
    try {
      const d = await this.api.ticketDetail(ws, id);
      if (this.ticketId() !== id) return;
      // Approved, started, or reset elsewhere: this is no longer a ticket being planned.
      if ((d.ticket.state !== 'backlog' || d.ticket.planApprovedMs) && !this.queued() && !this.busy()) {
        this.board.patchDraft(ws, { planTicket: null });
        return;
      }
      this.detail.set(d);
      if (d.ticket.subtaskIds?.length) void this.loadSubtasks(ws, id);
      else this.subtasks.set([]);
      if (!d.planAgent && !this.opened() && !this.opening) {
        this.opening = true;
        try {
          const agent = await this.api.ticketPlanOpen(ws, id);
          if (this.ticketId() === id) this.opened.set(agent);
        } finally {
          this.opening = false;
        }
      }
    } catch (e) {
      // Only a ticket that is gone (deleted) goes back to a fresh New ticket; a hiccup keeps the chat.
      if (this.ticketId() === id && /no (such )?ticket|not found/i.test(errText(e))) this.board.patchDraft(ws, { planTicket: null });
    }
  }

  /** The epic's sub-tasks, so the plan's headings read `T-6 · Runner`. */
  private async loadSubtasks(ws: string, id: number): Promise<void> {
    try {
      const b = await this.api.boardState(ws);
      if (this.ticketId() === id) this.subtasks.set(b.tickets.filter((t) => t.parentId === id));
    } catch {
      /* headings fall back to the bare T-<n> */
    }
  }

  protected onAskKey(e: KeyboardEvent): void {
    if (e.key !== 'Enter' || e.shiftKey || e.isComposing) return;
    if (e.metaKey || e.ctrlKey) return;
    e.preventDefault();
    e.stopPropagation();
    void this.start();
  }

  protected onKey(e: KeyboardEvent): void {
    const meta = e.metaKey || e.ctrlKey;
    if (e.defaultPrevented) return; // the chat composer already handled it (slash menu, stop, collapse, send)
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      this.closed.emit();
    } else if (meta && e.key.toLowerCase() === 'e' && this.ticketId() === null) {
      e.preventDefault();
      this.manual();
    } else if (meta && e.key === 'Enter' && this.ticketId() !== null && !(e.target as Element | null)?.closest?.('hmx-chat-pane')) {
      e.preventDefault();
      void this.approve();
    }
  }

  protected manual(): void {
    this.board.patchDraft(this.workspaceId(), { mode: 'manual' });
  }

  /** Enter: make the Backlog ticket from the thought and open its planner. */
  protected async start(): Promise<void> {
    const thought = this.thought().trim();
    const ws = this.workspaceId();
    if (!thought || this.busy()) return;
    this.busy.set(true);
    this.error.set('');
    try {
      const t = await this.api.ticketCreate(ws, ticketTitle(thought), thought, '', this.board.draft(ws).screenshots, true, 'task', undefined, true);
      // Parked (draft) so auto-start never takes it; the planner opens from load() once planTicket is set.
      this.board.patchDraft(ws, { planTicket: t.id, screenshots: [] });
      this.setThought('');
    } catch (e) {
      this.error.set(errText(e));
    } finally {
      this.busy.set(false);
    }
  }

  protected openMock(id: number): void {
    this.api.openTicketMock(this.workspaceId(), id).catch((e: unknown) => this.error.set(errText(e)));
  }

  /** Approve ⌘↵: lock the plan and start the ticket, then show it on the board. */
  protected async approve(): Promise<void> {
    const t = this.ticket();
    if (!t || !t.plan.length || this.busy() || this.queued() || this.plannerWorking()) return;
    const ws = this.workspaceId();
    this.busy.set(true);
    this.error.set('');
    try {
      const msg = await this.api.ticketPlanApprove(ws, t.id);
      if (msg) this.queued.set(msg); // the dialog stays to show it; closing it clears the ticket
      else {
        this.board.patchDraft(ws, { planTicket: null });
        this.approved.emit(t.id);
      }
    } catch (e) {
      this.error.set(errText(e));
    } finally {
      this.busy.set(false);
    }
  }
}
