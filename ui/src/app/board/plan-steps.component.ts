import { ChangeDetectionStrategy, Component, computed, input, output } from '@angular/core';
import { PlanChangeDto, PlanStepDto, TicketDto } from '../api.service';
import { ModelPickComponent } from './model-pick.component';
import { ticketLabel } from './ticket-card.component';

interface Group {
  sub: number | null;
  title: string;
  steps: PlanStepDto[];
}

/**
 * A ticket's plan as numbered steps. `review` is the read-through before
 * Approve (files, new-file marks, checks, grouped by sub-task); `building` is
 * progress against the plan, with the agent's open plan change when there is one.
 */
@Component({
  selector: 'hmx-plan-steps',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ModelPickComponent],
  template: `
    @if (mode() === 'building') {
      <div class="hmx-plan-progress">
        <span class="mono">{{ done() }} / {{ steps().length }}</span>
        <div class="hmx-plan-bar"><i [style.width.%]="percent()"></i></div>
        <span>steps</span>
      </div>
    }
    @for (g of groups(); track $index) {
      @if (g.sub !== null) {
        <div class="hmx-plan-sub">{{ g.title }}</div>
        @if (mode() === 'review' && workspaceId(); as ws) {
          @if (subtaskOf(g.sub); as sub) { <hmx-model-pick [workspaceId]="ws" [ticket]="sub" /> }
        }
      }
      <ol class="hmx-plan-steps">
        @for (s of g.steps; track s.n) {
          <li class="hmx-plan-step" [class.done]="isDone(s)" [class.cur]="s.n === current()">
            <span class="hmx-plan-n">{{ isDone(s) ? '✓' : s.n }}</span>
            <div>
              <div class="hmx-plan-title">{{ s.title }}</div>
              @if (mode() === 'review' || !isDone(s)) {
                @if (s.files.length) {
                  <div class="hmx-plan-files">
                    @for (f of s.files; track f) {
                      <span class="hmx-plan-file" [class.new]="s.newFiles.includes(f)">{{ fileLabel(s, f) }}</span>
                    }
                  </div>
                }
                @if (s.check) {
                  <div class="hmx-plan-chk">{{ s.check }}</div>
                }
              }
            </div>
          </li>
        }
      </ol>
    }
    @if (mode() === 'building' && change(); as c) {
      <div class="hmx-plan-change">
        <div class="hmx-plan-change-h"><span class="hmx-plan-dot"></span>Plan change for step {{ c.n }}</div>
        <p>{{ c.reason }}</p>
        <div class="hmx-plan-diff">
          @for (d of diffs(c); track d.label) {
            <div class="del">{{ d.label }}: {{ d.before }}</div>
            <div>{{ d.label }}: {{ d.after }}</div>
          }
        </div>
        <div class="hmx-plan-acts">
          <button type="button" class="hmx-plan-act" (click)="reply.emit()">Reply</button>
          <button type="button" class="hmx-plan-act primary" (click)="approveChange.emit()">Approve change</button>
        </div>
      </div>
    }
  `,
  host: { class: 'hmx-plan' },
})
export class PlanStepsComponent {
  /** Given where the sub-tasks' models can be picked (`review`). */
  readonly workspaceId = input<string | null>(null);
  readonly steps = input.required<PlanStepDto[]>();
  readonly subtasks = input<TicketDto[]>([]);
  readonly change = input<PlanChangeDto | null>(null);
  readonly mode = input<'review' | 'building'>('review');
  readonly approveChange = output<void>();
  readonly reply = output<void>();

  protected readonly done = computed(() => this.steps().filter((s) => this.isDone(s)).length);
  protected readonly percent = computed(() => (this.steps().length ? (this.done() / this.steps().length) * 100 : 0));
  /** The step being worked on: the first one not done. */
  protected readonly current = computed(() => (this.mode() === 'building' ? this.steps().find((s) => !this.isDone(s))?.n ?? null : null));

  /** Consecutive steps of one sub-task share a heading; ungrouped plans are one list. */
  protected readonly groups = computed<Group[]>(() => {
    const out: Group[] = [];
    for (const s of this.steps()) {
      const last = out[out.length - 1];
      if (last && last.sub === s.sub) last.steps.push(s);
      else out.push({ sub: s.sub, title: this.subTitle(s.sub), steps: [s] });
    }
    return out;
  });

  protected isDone(s: PlanStepDto): boolean {
    return s.status === 'done';
  }

  protected fileLabel(s: PlanStepDto, f: string): string {
    return s.newFiles.includes(f) ? `${f} · new` : f;
  }

  /** Every field the change rewrites, old → new, so the owner sees all of what they approve. */
  protected diffs(c: PlanChangeDto): { label: string; before: string; after: string }[] {
    const old = this.steps().find((s) => s.n === c.n);
    if (!old) return [];
    const rows = [
      { label: 'title', before: old.title, after: c.after.title },
      { label: 'change', before: old.change, after: c.after.change },
      { label: 'check', before: old.check, after: c.after.check },
      { label: 'files', before: old.files.map((f) => this.fileLabel(old, f)).join(', '), after: c.after.files.map((f) => this.fileLabel(c.after, f)).join(', ') },
    ];
    return rows.filter((r) => r.before !== r.after);
  }

  protected subtaskOf(id: number): TicketDto | null {
    return this.subtasks().find((x) => x.id === id) ?? null;
  }

  private subTitle(id: number | null): string {
    if (id === null) return '';
    const t = this.subtasks().find((x) => x.id === id);
    return t ? `${ticketLabel(t)} · ${t.title}` : `T-${id}`;
  }
}
