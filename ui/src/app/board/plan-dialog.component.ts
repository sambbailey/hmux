import { ChangeDetectionStrategy, Component, DestroyRef, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { AgentDto, HmuxApi, TicketDetailDto, TicketDto } from '../api.service';
import { renderMarkdown } from '../markdown';
import { ChatPaneComponent } from '../chat-pane.component';
import { WorkspaceStore } from '../workspace-store';
import { BoardService } from './board.service';
import { PlanStepsComponent } from './plan-steps.component';

const errText = (e: unknown): string => (e instanceof Error ? e.message : String(e));
const TITLE_MAX = 60;
const STAGES = ['Talk', 'Design', 'Plan', 'Approve'] as const;
const STAGE_INDEX = { talk: 0, design: 1, plan: 2, approved: 3 } as const;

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
  imports: [ChatPaneComponent, PlanStepsComponent],
  host: { '(keydown)': 'onKey($event)' },
  template: `
    <div class="head">
      <span class="mark" aria-hidden="true">✻</span>
      <span class="ttl">{{ ticketId() === null ? 'New ticket' : 'Planning T-' + ticketId() }}</span>
      <span class="sp"></span>
      @if (ticketId() === null) {
        @if (workspaceName()) { <span class="chip">{{ workspaceName() }}</span> }
      } @else {
        <div class="stages" aria-label="Planning stage">
          @for (s of stages; track s; let i = $index) {
            @if (i) { <i aria-hidden="true">›</i> }
            <span [class.done]="i < stageIndex()" [class.now]="i === stageIndex()">{{ s }}</span>
          }
        </div>
      }
    </div>
    @if (ticketId() === null) {
      <div class="ask">
        <textarea
          rows="3" aria-label="New ticket" spellcheck="false" [value]="thought()" [disabled]="busy()"
          placeholder="What are you thinking? Claude reads the code, talks it through with you, and writes the plan."
          (input)="setThought($any($event.target).value)" (keydown)="onAskKey($event)"
        ></textarea>
      </div>
      @if (error(); as e) { <div class="err" role="alert">{{ e }}</div> }
      <div class="rows">
        <div class="row on" role="button" tabindex="0" (click)="start()" (keydown.enter)="start(); $event.stopPropagation()">
          <span class="ic mark" aria-hidden="true">✻</span>Plan it with Claude<span class="k"><kbd>↵</kbd></span>
        </div>
        <div class="row" role="button" tabindex="0" (click)="manual()" (keydown.enter)="manual(); $event.stopPropagation()">
          <span class="ic" aria-hidden="true">≡</span>Write it myself<span class="k"><kbd>⌘E</kbd></span>
        </div>
      </div>
      <div class="hints"><span><kbd>↵</kbd> plan with Claude</span><span><kbd>⇧↵</kbd> new line</span><span class="sp"></span><span><kbd>Esc</kbd> close</span></div>
    } @else {
      <div class="split">
        <div class="chat">
          @if (agent(); as a) {
            <hmx-chat-pane class="pane" [agent]="a" [active]="false" [embedded]="true" [placeholder]="stageIndex() >= 2 ? 'Ask for a change…' : 'Reply…'" />
          }
        </div>
        <div class="side">
          @if (ticket(); as t) {
            <div class="sc">
              <div>
                <div class="t-id mono">T-{{ t.id }} · Backlog · {{ t.kind ?? 'task' }}</div>
                <div class="t-title">{{ t.title }}</div>
              </div>
              <div class="sec">
                <h5>Design @if (t.design) { <span class="ok">✓ agreed</span> }</h5>
                @if (t.design) { <div class="md" [innerHTML]="md(t.design)"></div> } @else { <div class="pending"></div><div class="pending s"></div> }
              </div>
              <div class="sec">
                <h5>{{ t.plan.length ? 'Plan · ' + t.plan.length + ' steps' : 'Plan' }}</h5>
                @if (t.plan.length) { <hmx-plan-steps [steps]="t.plan" [subtasks]="subtasks()" mode="review" /> } @else { <div class="pending s"></div> }
              </div>
            </div>
            <div class="foot">
              <span class="note" [attr.role]="queued() ? 'status' : null">{{ queued() || (t.plan.length ? 'Starts T-' + t.id + ' with a fresh agent that follows these steps only' : "Approve unlocks once there's a plan") }}</span>
              @if (error(); as e) { <span class="note bad" role="alert">{{ e }}</span> }
              <button type="button" class="hmx-plan-act approve" [class.primary]="t.plan.length > 0" [disabled]="!t.plan.length || busy() || !!queued()" (click)="approve()">Approve <kbd>⌘↵</kbd></button>
            </div>
          }
        </div>
      </div>
    }
  `,
  styles: `
    :host { display: flex; flex-direction: column; flex: 1; min-height: 0; }
    .head { flex: none; display: flex; align-items: center; gap: 10px; height: 56px; padding: 0 18px; border-bottom: 1px solid var(--hairline); }
    .ttl { font-weight: 600; }
    .sp { flex: 1; }
    .mark { color: var(--brand-claude); }
    .chip { font-size: calc(12px * var(--text-scale, 1)); padding: 0 9px; line-height: 22px; border: 1px solid var(--border); border-radius: 14px; color: var(--text-3); }
    .stages { display: flex; align-items: center; gap: 6px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .stages span { padding: 0 9px; line-height: 22px; border-radius: 14px; }
    .stages .done { color: var(--text-2); }
    .stages .now { background: var(--hover-strong); color: var(--text); }
    .stages i { font-style: normal; color: var(--st-idle); }
    .ask { display: flex; padding: 18px; }
    textarea { flex: 1; min-height: 84px; resize: none; border: 0; outline: 0; background: transparent; color: var(--text); font: inherit; font-size: calc(16px * var(--text-scale, 1)); }
    textarea::placeholder { color: var(--text-3); }
    .err { padding: 0 18px 10px; color: var(--danger); font-size: calc(13px * var(--text-scale, 1)); }
    .rows { padding: 6px; border-top: 1px solid var(--hairline); }
    .row { display: flex; align-items: center; gap: 12px; height: 40px; padding: 0 12px; border-radius: 10px; color: var(--text-2); cursor: default; }
    .row:hover { background: var(--hover); }
    .row.on { background: var(--row-active); color: var(--text); }
    .row .ic { width: 18px; text-align: center; color: var(--text-3); }
    .row .ic.mark { color: var(--brand-claude); }
    .row .k { margin-left: auto; }
    .row:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .hints { flex: none; display: flex; align-items: center; gap: 16px; height: 44px; padding: 0 18px; border-top: 1px solid var(--hairline); color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    kbd { font: 11.5px var(--font-mono); padding: 1px 6px; border: 1px solid var(--border); border-radius: 6px; color: var(--text-2); background: var(--surface); }
    .split { flex: 1; min-height: 0; display: grid; grid-template-columns: 1fr 420px; }
    .chat { display: flex; flex-direction: column; min-width: 0; min-height: 0; border-right: 1px solid var(--hairline); }
    .pane { flex: 1; min-height: 0; padding: 0 16px 12px; }
    .side { min-height: 0; display: flex; flex-direction: column; background: var(--pane-bg); }
    .sc { flex: 1; min-height: 0; overflow-y: auto; padding: 18px 20px; display: flex; flex-direction: column; gap: 16px; }
    .t-id { font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .t-title { font-size: calc(19px * var(--text-scale, 1)); font-weight: 600; line-height: 1.3; margin-top: 2px; }
    .sec h5 { margin: 0 0 6px; font-size: calc(12px * var(--text-scale, 1)); font-weight: 500; color: var(--text-3); display: flex; align-items: center; gap: 8px; }
    .sec h5 .ok { color: var(--st-done); font-size: calc(11px * var(--text-scale, 1)); }
    .md { color: var(--text-2); font-size: calc(13.5px * var(--text-scale, 1)); }
    .md :first-child { margin-top: 0; }
    .md :last-child { margin-bottom: 0; }
    .md code { font: 12.5px var(--font-mono); padding: 0 4px; border-radius: 6px; background: var(--surface); }
    .pending { height: 10px; border-radius: 6px; background: var(--hover-strong); margin-top: 8px; }
    .pending.s { width: 60%; }
    .foot { flex: none; display: flex; align-items: center; gap: 10px; padding: 12px 20px; border-top: 1px solid var(--hairline); }
    .note { flex: 1; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .note.bad { color: var(--danger); }
    .approve { display: inline-flex; align-items: center; gap: 8px; }
    .approve:disabled { opacity: 0.5; }
    .approve.primary kbd { background: transparent; border-color: color-mix(in srgb, var(--primary-fg) 25%, transparent); color: var(--primary-fg); }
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

  protected readonly stages = STAGES;
  protected readonly busy = signal(false);
  protected readonly error = signal('');
  /** Approve's queue message (e.g. waiting for a slot): shown, not an error. */
  protected readonly queued = signal('');
  /** What was typed before Enter lives in the draft, so Esc keeps it. */
  protected readonly thought = computed(() => this.board.draft(this.workspaceId()).description);
  private readonly detail = signal<TicketDetailDto | null>(null);
  protected readonly subtasks = signal<TicketDto[]>([]);
  private readonly opened = signal<string | null>(null);

  protected readonly ticketId = computed(() => this.board.draft(this.workspaceId()).planTicket);
  protected readonly ticket = computed(() => this.detail()?.ticket ?? null);
  protected readonly stageIndex = computed(() => STAGE_INDEX[this.ticket()?.planStage ?? 'talk']);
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

  constructor() {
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

  protected md(text: string): string {
    return renderMarkdown(text);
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
      this.detail.set(d);
      if (d.ticket.subtaskIds?.length) void this.loadSubtasks(ws, id);
      else this.subtasks.set([]);
      if (!d.planAgent && !this.opened()) this.opened.set(await this.api.ticketPlanOpen(ws, id));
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
      const t = await this.api.ticketCreate(ws, ticketTitle(thought), thought, '', this.board.draft(ws).screenshots, false, 'task');
      this.board.patchDraft(ws, { planTicket: t.id });
      this.setThought('');
      this.opened.set(await this.api.ticketPlanOpen(ws, t.id));
    } catch (e) {
      this.error.set(errText(e));
    } finally {
      this.busy.set(false);
    }
  }

  /** Approve ⌘↵: lock the plan and start the ticket, then show it on the board. */
  protected async approve(): Promise<void> {
    const t = this.ticket();
    if (!t || !t.plan.length || this.busy() || this.queued()) return;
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
