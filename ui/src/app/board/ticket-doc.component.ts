import { ChangeDetectionStrategy, Component, computed, input, output, signal } from '@angular/core';
import { PlanStage, TicketDto } from '../api.service';
import { ClaudeMarkComponent } from '../claude-mark.component';
import { renderMarkdown } from '../markdown';
import { PlanStepsComponent } from './plan-steps.component';

export type TicketDocField = 'title' | 'description' | 'acceptance';
export interface TicketDocEdit { field: TicketDocField; value: string }

const STAGE: Record<PlanStage, { i: number; word: string }> = {
  talk: { i: 0, word: 'Talk' }, design: { i: 1, word: 'Design' }, plan: { i: 2, word: 'Plan' }, approve: { i: 2, word: 'Plan' }, approved: { i: 2, word: 'Plan' },
};

/**
 * A Backlog ticket as a quiet document (planning-tab mock 2C and 4·M1). In
 * `plan` mode Claude owns it: design, plan steps, Approve once there's a plan.
 * In `solo` mode the owner edits it in place and starts it. The host acts.
 */
@Component({
  selector: 'hmx-ticket-doc',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ClaudeMarkComponent, PlanStepsComponent],
  host: { '[attr.data-mode]': 'mode()' },
  template: `
    <div class="meta">
      <span class="mono">T-{{ ticket().id }}</span><span>·</span><span>{{ mode() === 'plan' || ticket().proposed ? 'Draft' : 'Backlog' }}</span>
      <span class="sp"></span>
      @if (mode() === 'plan') {
        <span class="dots" role="img" [attr.aria-label]="'Stage: ' + stage().word">
          @for (n of [0, 1, 2]; track n) { <i [class.done]="n < stage().i" [class.on]="n === stage().i"></i> }
          {{ stage().word }}
        </span>
      } @else {
        <button type="button" class="hmx-pill plan" (click)="planWithClaude.emit()"><hmx-claude-mark [size]="12" />Plan with Claude</button>
        <span class="more-wrap">
          <button type="button" class="more" aria-label="More" [attr.aria-expanded]="menu()" (click)="menu.set(!menu())">⋯</button>
          @if (menu()) {
            <div class="hmx-pop menu" role="menu">
              @if (ticket().proposed) { <button type="button" role="menuitem" (click)="menu.set(false); markReady.emit()">Mark ready</button> }
              <button type="button" role="menuitem" class="danger" (click)="menu.set(false); remove.emit()">Delete</button>
            </div>
          }
        </span>
      }
    </div>

    @if (editing() === 'title') {
      <textarea class="ttl" rows="1" [value]="draftText()" (input)="draftText.set($any($event.target).value)" (blur)="commit()" (keydown)="editKey($event)"></textarea>
    } @else if (ticket().naming) {
      <div class="ttl ph">Naming…</div>
    } @else {
      <div class="ttl" (click)="begin('title')">{{ ticket().title }}</div>
    }

    @if (mode() === 'plan') {
      <section>
        <h4>Design</h4>
        @if (ticket().design) { <div class="md" [innerHTML]="designHtml()"></div> } @else { <p class="pending">Claude writes the design as you talk.</p> }
        @if (ticket().mockPath) { <button type="button" class="link" (click)="openMock.emit()">Open mock</button> }
      </section>
      <section>
        <h4>Plan</h4>
        @if (ticket().plan.length) { <hmx-plan-steps [steps]="ticket().plan" [subtasks]="subtasks()" mode="review" /> } @else { <p class="pending">Claude writes the steps once the design is agreed.</p> }
      </section>
      @if (ticket().plan.length) {
        <div class="act">
          <button type="button" class="go" [disabled]="busy() || plannerWorking() || !!queued()" (click)="approve.emit()">Approve and start <kbd>⌘↵</kbd></button>
        </div>
      }
    } @else {
      <section>
        <h4>Description</h4>
        @if (editing() === 'description') {
          <textarea class="body" rows="4" [value]="draftText()" (input)="draftText.set($any($event.target).value)" (blur)="commit()" (keydown)="editKey($event)"></textarea>
        } @else {
          <p class="text" [class.pending]="!ticket().description" (click)="begin('description')">{{ ticket().description || 'Add a description…' }}</p>
        }
      </section>
      <section>
        <h4>Done when</h4>
        @if (editing() === 'acceptance') {
          <textarea class="body" rows="3" [value]="draftText()" (input)="draftText.set($any($event.target).value)" (blur)="commit()" (keydown)="editKey($event)"></textarea>
        } @else {
          <p class="text" [class.pending]="!ticket().acceptance" (click)="begin('acceptance')">{{ ticket().acceptance || 'Add a check…' }}</p>
        }
      </section>
      <div class="act"><button type="button" class="go" [disabled]="busy()" (click)="start.emit()">Start <kbd>⌘↵</kbd></button></div>
    }
    @if (queued(); as q) { <p class="note" role="status">{{ q }}</p> } @else if (plannerWorking() && ticket().plan.length) { <p class="note">Claude is still planning</p> }
    @if (error(); as e) { <p class="note bad" role="alert">{{ e }}</p> }
  `,
  styles: `
    :host { display: flex; flex-direction: column; gap: 18px; padding: 22px 26px; overflow-y: auto; min-height: 0; }
    .meta { display: flex; align-items: center; gap: 8px; min-height: 26px; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .sp { flex: 1; }
    .dots { display: inline-flex; align-items: center; gap: 6px; }
    .dots i { width: 6px; height: 6px; border-radius: 50%; background: var(--st-idle); }
    .dots i.done { background: var(--text-2); }
    .dots i.on { background: var(--text); }
    .plan { gap: 6px; height: 26px; padding: 0 10px; font-size: calc(12px * var(--text-scale, 1)); }
    .more-wrap { position: relative; }
    .more { width: 26px; height: 26px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); font-size: 14px; }
    .more:hover { background: var(--hover); color: var(--text); }
    .menu { position: absolute; right: 0; top: 30px; z-index: 5; display: flex; flex-direction: column; min-width: 140px; padding: 4px; }
    .menu button { height: 28px; padding: 0 10px; border: 0; border-radius: 6px; background: transparent; color: var(--text-2); text-align: left; font-size: calc(12.5px * var(--text-scale, 1)); }
    .menu button:hover { background: var(--hover); color: var(--text); }
    .menu .danger { color: var(--danger); }
    .ttl { margin: 0; font-size: calc(20px * var(--text-scale, 1)); font-weight: 600; line-height: 1.3; color: var(--text); }
    .ttl.ph { color: var(--text-3); font-weight: 500; }
    textarea { width: 100%; box-sizing: border-box; resize: none; border: 0; outline: 0; padding: 0; background: transparent; color: var(--text); font-family: inherit; }
    textarea.body { font-size: calc(13px * var(--text-scale, 1)); line-height: 1.45; }
    section h4 { margin: 0 0 6px; font-size: calc(11.5px * var(--text-scale, 1)); font-weight: 500; color: var(--text-3); }
    .text, .md { margin: 0; color: var(--text-2); font-size: calc(13px * var(--text-scale, 1)); line-height: 1.45; white-space: pre-wrap; }
    .md { white-space: normal; }
    .md :first-child { margin-top: 0; }
    .md :last-child { margin-bottom: 0; }
    .pending { margin: 0; color: var(--text-3); font-style: italic; font-size: calc(13px * var(--text-scale, 1)); }
    .link { margin-top: 6px; padding: 0; border: 0; background: none; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); text-decoration: underline; }
    .go { display: inline-flex; align-items: center; gap: 8px; height: 30px; padding: 0 14px; border: 0; border-radius: 8px; background: var(--primary-bg); color: var(--primary-fg); font: 500 calc(12px * var(--text-scale, 1)) var(--font-sans); }
    .go:hover:not(:disabled) { background: var(--primary-hover); }
    .go:disabled { opacity: 0.45; }
    kbd { font: calc(11px * var(--text-scale, 1)) var(--font-mono); padding: 0 5px; border-radius: 5px; border: 1px solid color-mix(in srgb, var(--primary-fg) 25%, transparent); }
    .note { margin: -8px 0 0; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .note.bad { color: var(--danger); }
    button:focus-visible, textarea:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
  `,
})
export class TicketDocComponent {
  readonly ticket = input.required<TicketDto>();
  readonly mode = input.required<'plan' | 'solo'>();
  readonly subtasks = input<TicketDto[]>([]);
  /** The planner is mid-reply, so the plan may still change: Approve waits. */
  readonly plannerWorking = input(false);
  readonly busy = input(false);
  /** Approve/Start's queue message (e.g. waiting for a slot): shown, not an error. */
  readonly queued = input('');
  readonly error = input('');

  readonly approve = output<void>();
  readonly start = output<void>();
  readonly planWithClaude = output<void>();
  readonly markReady = output<void>();
  readonly remove = output<void>();
  readonly openMock = output<void>();
  readonly edit = output<TicketDocEdit>();

  protected readonly menu = signal(false);
  protected readonly editing = signal<TicketDocField | null>(null);
  protected readonly draftText = signal('');
  protected readonly stage = computed(() => STAGE[this.ticket().planStage] ?? STAGE.talk);
  protected readonly designHtml = computed(() => renderMarkdown(this.ticket().design));

  /** Click to edit, in solo mode only: Claude owns the draft while planning. */
  protected begin(field: TicketDocField): void {
    if (this.mode() !== 'solo' || this.editing()) return;
    this.draftText.set(this.ticket()[field] ?? '');
    this.editing.set(field);
  }

  protected commit(): void {
    const field = this.editing();
    if (!field) return;
    this.editing.set(null);
    const value = field === 'title' ? this.draftText().trim() : this.draftText();
    if (field === 'title' && !value) return;
    if (value !== (this.ticket()[field] ?? '')) this.edit.emit({ field, value });
  }

  protected editKey(e: KeyboardEvent): void {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      this.editing.set(null);
    } else if (e.key === 'Enter' && (e.metaKey || e.ctrlKey || (this.editing() === 'title' && !e.shiftKey))) {
      e.preventDefault();
      e.stopPropagation();
      (e.target as HTMLElement).blur();
    }
  }
}
