import { ChangeDetectionStrategy, Component, computed, inject, input, output, signal } from '@angular/core';
import { AgentDto, HmuxApi, TicketDto, TicketEventDto } from '../api.service';
import { ChatPaneComponent } from '../chat-pane.component';
import { PlanCardComponent } from './plan-card.component';
import { WorkspaceStore } from '../workspace-store';

interface Change {
  event: number;
  what: string;
}

const errText = (e: unknown): string => (e instanceof Error ? e.message : String(e));

const FIELDS = ['title', 'description', 'acceptance'] as const;

/** One planning change as a short line: what it changed. */
export function changeLine(e: TicketEventDto): string {
  const p = (e.payload ?? {}) as Record<string, Record<string, unknown> | number | undefined>;
  if (e.kind === 'plan_subtask') return `Added sub-task T-${p['id']}`;
  const before = (p['before'] ?? {}) as Record<string, unknown>;
  const after = (p['after'] ?? {}) as Record<string, unknown>;
  const changed = FIELDS.filter((k) => before[k] !== after[k]);
  return `Changed ${changed.length ? changed.join(', ') : 'nothing'}`;
}

/** The chat's changes that still stand (not undone), newest first. */
export function standingChanges(events: TicketEventDto[]): Change[] {
  const undone = new Set(events.filter((e) => e.kind === 'plan_undone').map((e) => (e.payload as { event?: number })?.event));
  return events
    .filter((e) => (e.kind === 'plan_edit' || e.kind === 'plan_subtask') && !undone.has(e.id))
    .map((e) => ({ event: e.id, what: changeLine(e) }))
    .reverse();
}

/**
 * A ticket's planning chat beside it: the conversation with Claude (read-only
 * once the ticket leaves Backlog) and the changes it made, each undoable.
 */
@Component({
  selector: 'hmx-plan-panel',
  imports: [ChatPaneComponent, PlanCardComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { role: 'complementary', 'aria-label': 'Planning chat' },
  template: `
    <div class="plan-head">
      <span class="mark" aria-hidden="true">✻</span><span class="name">Planning with Claude</span>
      <span class="muted">reads code, edits only this ticket</span>
      <button type="button" class="hide" aria-label="Hide chat" title="Hide chat (⌘J)" (click)="closed.emit()">
        <svg width="11" height="11" viewBox="0 0 10 10" aria-hidden="true"><path d="M1.5 1.5l7 7M8.5 1.5l-7 7" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>
      </button>
    </div>
    <hmx-chat-pane class="chat" [agent]="agent()" [active]="false" [embedded]="true" [readOnly]="ticket().state !== 'backlog'" />
    @if (ticket().state === 'backlog') {
      <hmx-plan-card class="card" [ticket]="ticket()" [subtasks]="subtasks()" [busy]="busy()" [queued]="queued()" [error]="approveError()" (approve)="approve()" />
    }
    @if (changes().length) {
      <section class="changes" aria-label="Changes from chat">
        <h3 class="changes-title">Changes from chat</h3>
        @for (c of changes(); track c.event) {
          <div class="change">
            <span class="what">{{ c.what }}</span>
            @if (ticket().state === 'backlog') {
              <button type="button" class="undo" [attr.aria-label]="'Undo: ' + c.what" [disabled]="busy()" (click)="undo(c.event)">Undo</button>
            }
          </div>
        }
        @if (error(); as e) { <div class="change-error" role="alert">{{ e }}</div> }
      </section>
    }
  `,
  styles: `
    :host { display: flex; flex-direction: column; min-width: 0; min-height: 0; background: var(--sidebar-bg); border-left: 1px solid var(--hairline); }
    :host { animation: plan-in 180ms var(--ease); }
    @keyframes plan-in { from { transform: translateX(32px); opacity: 0; } to { transform: none; opacity: 1; } }
    @media (prefers-reduced-motion: reduce) { :host { animation: none; } }
    .plan-head { flex: none; display: flex; align-items: center; gap: 8px; height: 56px; padding: 0 12px 0 22px; border-bottom: 1px solid var(--hairline); font-size: calc(13.5px * var(--text-scale, 1)); color: var(--text-2); }
    .plan-head .muted { margin-left: 4px; font-size: calc(12.5px * var(--text-scale, 1)); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .hide { flex: none; display: grid; place-items: center; width: 30px; height: 30px; margin-left: auto; padding: 0; border: 0; border-radius: 10px; background: transparent; color: var(--text-3); cursor: default; }
    .hide:hover { background: var(--hover); color: var(--text); }
    .hide:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .mark { color: var(--brand-claude); }
    .name { color: var(--text); }
    .muted { color: var(--text-3); }
    .chat { flex: 1; min-height: 140px; padding: 0 20px 12px; background: var(--sidebar-bg); }
    .card { flex: none; max-height: 68%; border-top: 1px solid var(--hairline); background: var(--pane-bg); }
    .changes { flex: none; max-height: 30%; overflow-y: auto; display: flex; flex-direction: column; gap: 6px; padding: 12px 20px 16px; border-top: 1px solid var(--hairline); }
    .changes-title { margin: 0 0 2px; font-size: calc(13px * var(--text-scale, 1)); font-weight: 500; color: var(--text-3); }
    .change { display: flex; align-items: center; gap: 10px; min-height: 34px; padding: 0 6px 0 12px; border-radius: 10px; background: var(--surface); font-size: calc(13.5px * var(--text-scale, 1)); color: var(--text-2); }
    .what { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .undo { height: 28px; padding: 0 12px; border: 0; border-radius: 8px; background: transparent; color: var(--text-2); font: inherit; cursor: default; }
    .undo:hover:not(:disabled) { background: var(--hover-strong); color: var(--text); }
    .undo:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .change-error { color: var(--danger); font-size: calc(13px * var(--text-scale, 1)); }
  `,
})
export class PlanPanelComponent {
  private readonly api = inject(HmuxApi);
  private readonly store = inject(WorkspaceStore);
  readonly workspaceId = input.required<string>();
  readonly ticket = input.required<TicketDto>();
  readonly agentId = input.required<string>();
  readonly events = input<TicketEventDto[]>([]);
  /** The epic's sub-tasks, so plan headings read `T-6 · Runner`. */
  readonly subtasks = input<TicketDto[]>([]);
  /** The owner hid the chat. */
  readonly closed = output<void>();

  protected readonly busy = signal(false);
  protected readonly error = signal('');
  protected readonly approveError = signal('');
  protected readonly queued = signal('');
  protected readonly changes = computed(() => standingChanges(this.events()));
  /** The planner from the store, or a stand-in until the store has it. */
  protected readonly agent = computed<AgentDto>(() => {
    const id = this.agentId();
    for (const w of this.store.workspaces()) {
      const a = w.agents.find((x) => x.id === id);
      if (a) return a;
    }
    return { id, name: 'Planning', status: 'idle', kind: 'acp', planOf: `T-${this.ticket().id}` } as AgentDto;
  });

  protected async undo(event: number): Promise<void> {
    this.busy.set(true);
    this.error.set('');
    try {
      await this.api.ticketPlanUndo(this.workspaceId(), this.ticket().id, event);
    } catch (e) {
      this.error.set(errText(e));
    } finally {
      this.busy.set(false);
    }
  }

  /** Approve the plan: the ticket starts (or queues, which the card shows). */
  protected async approve(): Promise<void> {
    if (this.busy() || this.queued()) return;
    this.busy.set(true);
    this.approveError.set('');
    try {
      const msg = await this.api.ticketPlanApprove(this.workspaceId(), this.ticket().id);
      if (msg) this.queued.set(msg);
    } catch (e) {
      this.approveError.set(errText(e));
    } finally {
      this.busy.set(false);
    }
  }
}
