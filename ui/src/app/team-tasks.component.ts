import { ChangeDetectionStrategy, Component, DestroyRef, OnInit, inject, input, signal } from '@angular/core';
import { HmuxApi, TeamTaskDto } from './api.service';

/** A Claude team's shared task list, read-only. */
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
    :host { display: block; font-size: 12.5px; color: var(--text); }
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
