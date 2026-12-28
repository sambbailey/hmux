import { ChangeDetectionStrategy, Component, computed, inject, input } from '@angular/core';
import { formatDuration } from '../app/elapsed';
import { QuestionsService, Waiting } from './questions.service';

/** Who asks, where, and for how long they have waited. */
@Component({
  selector: 'hmx-ph-who',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="ph-who">
      <span class="ph-dot" aria-hidden="true"></span>
      <span>{{ w().q.from }}</span>
      <span>{{ where() }}</span>
      <span class="mono">{{ since() }}</span>
    </div>
  `,
})
export class WhoComponent {
  private readonly questions = inject(QuestionsService);
  readonly w = input.required<Waiting>();

  protected readonly where = computed(() => {
    const { q, machine } = this.w();
    return this.questions.machines().length > 1 ? `${q.workspaceName} on ${machine.name}` : q.workspaceName;
  });
  protected readonly since = computed(() => formatDuration(this.questions.now() - this.w().q.askedMs));
}
