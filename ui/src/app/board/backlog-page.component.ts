import { ChangeDetectionStrategy, Component, DestroyRef, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { AgentDto, HmuxApi, PlanStage, TicketDto } from '../api.service';
import { ChatPaneComponent } from '../chat-pane.component';
import { ClaudeMarkComponent } from '../claude-mark.component';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import { TicketBarComponent } from './ticket-bar.component';
import { WorkspaceStore } from '../workspace-store';
import { plannerOf } from './planning';
import { TicketDocComponent, TicketDocEdit } from './ticket-doc.component';
import { TicketTabsService } from './ticket-tabs.service';

const STAGE: Record<PlanStage, { i: number; word: string }> = {
  talk: { i: 0, word: 'Talk' }, design: { i: 1, word: 'Design' }, plan: { i: 2, word: 'Plan' }, approve: { i: 2, word: 'Plan' }, approved: { i: 2, word: 'Plan' },
};

const errText = (e: unknown): string => (e instanceof Error ? e.message : String(e));

/**
 * An unapproved Backlog ticket in its tab (planning-tab mock 2C / 4·M1).
 * While Claude plans it: chat left, draft right. Otherwise the draft alone,
 * centred and editable. Approving moves it on, and the ticket page swaps in
 * the ticket view.
 */
@Component({
  selector: 'hmx-backlog-page',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ChatPaneComponent, TicketDocComponent, ConfirmDialogComponent, TicketBarComponent, ClaudeMarkComponent],
  host: { '(keydown)': 'onKey($event)' },
  template: `
    <hmx-ticket-bar [label]="'T-' + ticket().id" [title]="ticket().title" [naming]="!!ticket().naming" [state]="planMode() || ticket().proposed ? 'Draft' : 'Backlog'"
      [dot]="planMode() ? (plannerWorking() ? 'running' : 'idle') : null" [editable]="!planMode()" (rename)="edit({ field: 'title', value: $event })" (closed)="closed.emit()">
      @if (planMode()) {
        <span class="dots" role="img" [attr.aria-label]="'Stage: ' + stage().word">
          @for (n of [0, 1, 2]; track n) { <i [class.done]="n < stage().i" [class.on]="n === stage().i"></i> }
          {{ stage().word }}
        </span>
      } @else {
        @if (ticket().proposed) { <button type="button" class="hmx-gbtn" [disabled]="busy()" (click)="markReady()">Mark ready</button> }
        <button type="button" class="hmx-gbtn" (click)="confirmDelete.set(true)">Delete</button>
        <button type="button" class="hmx-gbtn plan" (click)="openPlanner()"><hmx-claude-mark [size]="12" />Plan with Claude</button>
      }
    </hmx-ticket-bar>
    @if (planMode()) {
      <div class="split">
        <div class="chat">
          @if (agent(); as a) {
            <hmx-chat-pane class="pane" [agent]="a" [active]="true" [embedded]="true" [placeholder]="asksForChange() ? 'Ask for a change…' : 'Reply…'" />
          }
        </div>
        <hmx-ticket-doc mode="plan" [ticket]="ticket()" [subtasks]="subtasks()" [plannerWorking]="plannerWorking()" [busy]="busy()" [queued]="queued()" [error]="error()"
          (approve)="approve()" (openMock)="openMock()" />
      </div>
    } @else {
      <hmx-ticket-doc class="solo" mode="solo" [ticket]="ticket()" [busy]="busy()" [queued]="queued()" [error]="error()"
        (start)="start()" (edit)="edit($event)" />
    }
    @if (confirmDelete()) {
      <hmx-confirm-dialog [title]="'Delete T-' + ticket().id + '?'" body="It is removed from the board." confirmLabel="Delete" [danger]="true"
        (confirmed)="confirmDelete.set(false); remove()" (cancelled)="confirmDelete.set(false)" />
    }
  `,
  styles: `
    :host { flex: 1; min-height: 0; display: flex; flex-direction: column; }
    .dots { display: inline-flex; align-items: center; gap: 6px; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .dots i { width: 6px; height: 6px; border-radius: 50%; background: var(--st-idle); }
    .dots i.done { background: var(--text-2); }
    .dots i.on { background: var(--text); }
    .plan { display: inline-flex; align-items: center; gap: 6px; }
    .split { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); }
    .chat { min-width: 0; min-height: 0; display: flex; flex-direction: column; border-right: 1px solid var(--hairline); }
    .pane { flex: 1; min-height: 0; padding: 0 16px 12px; }
    .solo { width: 100%; max-width: 720px; margin: 0 auto; box-sizing: border-box; }
  `,
})
export class BacklogPageComponent {
  private readonly api = inject(HmuxApi);
  private readonly store = inject(WorkspaceStore);
  private readonly tabs = inject(TicketTabsService);

  readonly workspaceId = input.required<string>();
  readonly ticket = input.required<TicketDto>();
  /** The bar's close: the ticket tab closes. */
  readonly closed = output<void>();

  protected readonly busy = signal(false);
  protected readonly error = signal('');
  protected readonly queued = signal('');
  protected readonly subtasks = signal<TicketDto[]>([]);
  protected readonly confirmDelete = signal(false);
  private readonly detailPlanner = signal<string | null>(null);
  private readonly opened = signal<string | null>(null);
  private readonly opening = signal(false);

  private readonly agents = computed(() => this.store.workspaces().find((w) => w.id === this.workspaceId())?.agents ?? []);
  private readonly plannerId = computed(() => this.opened() ?? this.detailPlanner() ?? plannerOf(this.agents(), this.ticket().id)?.id ?? null);
  /** Planning: a planner exists, is being opened, or the tab was opened to plan. */
  protected readonly planMode = computed(() => !!this.plannerId() || this.opening() || this.tabs.wantsPlan(this.workspaceId(), this.ticket().id));
  protected readonly agent = computed<AgentDto | null>(() => {
    const id = this.plannerId();
    if (!id) return null;
    return this.agents().find((a) => a.id === id) ?? ({ id, name: 'Planning', status: 'idle', kind: 'acp', planOf: `T-${this.ticket().id}` } as AgentDto);
  });
  protected readonly stage = computed(() => STAGE[this.ticket().planStage] ?? STAGE.talk);
  protected readonly plannerWorking = computed(() => this.agent()?.status === 'running');
  protected readonly asksForChange = computed(() => ['plan', 'approve', 'approved'].includes(this.ticket().planStage));

  constructor() {
    effect(() => {
      const ws = this.workspaceId();
      const id = this.ticket().id;
      untracked(() => void this.load(ws, id));
    });
    // Opened to plan (⌘K ↵): open the planner once it's known there isn't one.
    effect(() => {
      if (this.tabs.wantsPlan(this.workspaceId(), this.ticket().id) && this.detailLoaded() && !this.plannerId() && !this.opening()) untracked(() => void this.openPlanner());
    });
    const off = this.api.onBoardChanged((e) => {
      if (e.workspaceId === this.workspaceId()) void this.load(this.workspaceId(), this.ticket().id);
    });
    inject(DestroyRef).onDestroy(() => void off.then((f) => f()));
  }

  private readonly detailLoaded = signal(false);

  private async load(ws: string, id: number): Promise<void> {
    try {
      const d = await this.api.ticketDetail(ws, id);
      if (id !== this.ticket().id) return;
      this.detailPlanner.set(d.planAgent ?? null);
      this.detailLoaded.set(true);
      if (d.ticket.subtaskIds?.length) {
        const b = await this.api.boardState(ws);
        this.subtasks.set(b.tickets.filter((t) => t.parentId === id));
      } else this.subtasks.set([]);
    } catch (e) {
      console.warn(errText(e));
    }
  }

  /** Plan with Claude (or the ⌘K ↵ request): open the planner, once. */
  protected async openPlanner(): Promise<void> {
    if (this.opening() || this.opened()) return;
    const ws = this.workspaceId();
    const id = this.ticket().id;
    this.opening.set(true);
    this.error.set('');
    try {
      this.opened.set(await this.api.ticketPlanOpen(ws, id));
    } catch (e) {
      this.error.set(errText(e));
    } finally {
      this.opening.set(false);
      this.tabs.clearPlan(ws, id);
    }
  }

  private async act(fn: () => Promise<string | null | void>): Promise<void> {
    if (this.busy()) return;
    this.busy.set(true);
    this.error.set('');
    try {
      const msg = await fn();
      if (typeof msg === 'string' && msg) this.queued.set(msg);
    } catch (e) {
      this.error.set(errText(e));
    } finally {
      this.busy.set(false);
    }
  }

  protected approve(): void {
    const t = this.ticket();
    if (!t.plan.length || this.queued() || this.plannerWorking()) return;
    void this.act(() => this.api.ticketPlanApprove(this.workspaceId(), t.id));
  }

  protected start(): void {
    void this.act(() => this.api.ticketStart(this.workspaceId(), this.ticket().id));
  }

  protected edit(e: TicketDocEdit): void {
    void this.act(() => this.api.ticketUpdate(this.workspaceId(), this.ticket().id, { [e.field]: e.value }));
  }

  protected markReady(): void {
    void this.act(() => this.api.ticketReady(this.workspaceId(), this.ticket().id));
  }

  protected remove(): void {
    void this.act(() => this.api.ticketDelete(this.workspaceId(), this.ticket().id));
  }

  protected openMock(): void {
    this.api.openTicketMock(this.workspaceId(), this.ticket().id).catch((e: unknown) => this.error.set(errText(e)));
  }

  /** ⌘↵ outside the chat composer: Approve while planning, else Start. */
  protected onKey(e: KeyboardEvent): void {
    if (e.defaultPrevented || !(e.metaKey || e.ctrlKey) || e.key !== 'Enter') return;
    const target = e.target as Element | null;
    if (target?.closest?.('hmx-chat-pane') || target?.tagName === 'TEXTAREA') return;
    e.preventDefault();
    if (this.planMode()) this.approve();
    else this.start();
  }
}
