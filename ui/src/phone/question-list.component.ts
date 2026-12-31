import { ChangeDetectionStrategy, Component, computed, inject, output } from '@angular/core';
import { RemotesService } from '../app/remotes.service';
import { OpenQuestion, headlineOf } from '../app/open-question';
import { QuestionsService, Waiting } from './questions.service';
import { WhoComponent } from './who.component';

/** Everything that waits on the owner, the longest-waiting first. */
@Component({
  selector: 'hmx-ph-list',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [WhoComponent],
  host: { class: 'ph-screen' },
  template: `
    <header class="ph-top">
      <h1>Needs you@if (questions.waiting().length; as n) {<span class="mono">{{ n }}</span>}</h1>
      <button type="button" class="ph-ib" aria-label="Remotes" (click)="remotes.emit()">
        <svg class="ph-ic" viewBox="0 0 20 20" aria-hidden="true"><path d="M3 6h8M15 6h2M3 14h2M9 14h8" /><circle cx="13" cy="6" r="2" /><circle cx="7" cy="14" r="2" /></svg>
      </button>
    </header>
    @if (empty(); as e) {
      <div class="ph-center" role="status"><b>{{ e.title }}</b>@if (e.sub) {<span>{{ e.sub }}</span>}</div>
    } @else {
      <div class="ph-scroll">
        @for (m of troubled(); track m.id) {
          <div class="ph-off" role="status">
            <b>{{ m.up ? m.name : "Can't reach " + m.name }}</b>
            <p>{{ m.trouble }}@if (!m.up && m.lastSeen; as t) { Last seen {{ clock(t) }}.}</p>
            <button type="button" class="ph-b" (click)="retry(m.id)">Try again</button>
          </div>
        }
        @for (w of questions.waiting(); track w.machine.id + w.q.key) {
          <button type="button" class="ph-row" [disabled]="!w.machine.up" (click)="open.emit(w)">
            <div class="main">
              <hmx-ph-who [w]="w" />
              <div class="q">{{ title(w.q) }}</div>
              <div class="k">{{ kind(w.q) }}</div>
            </div>
            <svg class="ph-ic" viewBox="0 0 20 20" aria-hidden="true"><path d="M8 5l5 5-5 5" /></svg>
          </button>
        }
      </div>
    }
  `,
})
export class QuestionListComponent {
  protected readonly questions = inject(QuestionsService);
  private readonly links = inject(RemotesService);
  readonly open = output<Waiting>();
  readonly remotes = output<void>();

  protected readonly title = headlineOf;
  protected readonly troubled = computed(() => this.questions.machines().filter((m) => m.trouble));

  /** "Nothing needs you" only when every machine has said so. */
  protected readonly empty = computed(() => {
    const machines = this.questions.machines();
    if (this.questions.waiting().length || this.troubled().length) return null;
    if (machines.some((m) => !m.up || m.lastSeen === null)) return { title: 'Connecting…', sub: '' };
    return { title: 'Nothing needs you', sub: machines.length === 1 ? `${machines[0].name} is connected` : `${machines.length} machines connected` };
  });

  protected kind(q: OpenQuestion): string {
    if (q.kind === 'permission') return 'Asks for permission';
    if (q.kind === 'ticket' && q.options?.length) return `${q.options.length} designs`;
    if (q.kind === 'ticket') return q.approval ? 'Approve or request changes' : 'Type an answer';
    const n = q.fields.reduce((all, f) => all + (f.kind === 'text' ? 0 : f.options.length), 0);
    return n ? `${n} choices` : 'Type an answer';
  }

  protected clock(ms: number): string {
    return new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  }

  protected retry(id: string): void {
    if (this.questions.machines().some((m) => m.id === id && m.up)) void this.questions.refresh();
    else void this.links.connect(id);
  }
}
