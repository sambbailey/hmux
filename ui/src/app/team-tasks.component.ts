import { ChangeDetectionStrategy, Component, DestroyRef, OnInit, inject, input, signal } from '@angular/core';
import { HmuxApi, TeamTaskDto } from './api.service';

/** A Claude team's shared task list, read-only, shown as a popover over its chat pane. */
@Component({
  selector: 'hmx-team-tasks',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (tasks().length === 0) {
      <p class="empty">No team tasks yet.</p>
    } @else {
      <ul>
        @for (t of tasks(); track t.id) {
          <li [attr.data-status]="t.status">
            <span class="title">#{{ t.id }} {{ t.title }} — {{ t.status }}{{ t.owner ? ' (' + t.owner + ')' : '' }}</span>
            @if (t.note) {
              <div class="note">{{ t.note }}</div>
            }
          </li>
        }
      </ul>
    }
  `,
  styles: `
    :host { display: block; position: absolute; top: 36px; right: 8px; z-index: 7; width: 320px; max-height: 50%; overflow-y: auto; padding: 10px 12px; box-sizing: border-box; border-radius: 8px; background: var(--pane-bg); border: 1px solid var(--border, rgba(255, 255, 255, 0.12)); box-shadow: 0 6px 24px rgba(0, 0, 0, 0.35); font-size: 12.5px; color: var(--text); }
    ul { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
    li[data-status='done'] .title { color: var(--text-3); text-decoration: line-through; }
    .note { margin-top: 2px; color: var(--text-3); font-size: 11.5px; }
    .empty { margin: 0; color: var(--text-3); }
  `,
})
export class TeamTasksComponent implements OnInit {
  private readonly api = inject(HmuxApi);
  private readonly destroyRef = inject(DestroyRef);
  readonly agentId = input.required<string>();
  protected readonly tasks = signal<TeamTaskDto[]>([]);

  ngOnInit(): void {
    const un = this.api.onAcpSubagents((e) => {
      if (e.agentId === this.agentId()) this.load();
    });
    this.destroyRef.onDestroy(() => void un.then((f) => f()));
    this.load();
  }

  private load(): void {
    this.api.acpTeamTasks(this.agentId()).then((t) => this.tasks.set(t)).catch(() => {});
  }
}

/** The chat pane's "Tasks" button; opens the team task list over the pane. */
@Component({
  selector: 'hmx-tasks-toggle',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [TeamTasksComponent],
  template: `
    <button type="button" [attr.aria-expanded]="open()" title="The team's shared task list" (click)="open.set(!open())">Tasks</button>
    @if (open()) {
      <hmx-team-tasks [agentId]="agentId()" />
    }
  `,
  styles: `
    :host { display: contents; }
    button { position: absolute; top: 6px; right: 40px; z-index: 6; height: 26px; padding: 0 9px; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); font-size: 12px; }
    button:hover, button[aria-expanded='true'] { background: var(--hover, rgba(255, 255, 255, 0.08)); color: var(--text); }
  `,
})
export class TasksToggleComponent {
  readonly agentId = input.required<string>();
  protected readonly open = signal(false);
}
