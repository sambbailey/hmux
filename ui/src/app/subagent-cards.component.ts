import { ChangeDetectionStrategy, Component, computed, inject, input } from '@angular/core';
import { AcpTabState, HmuxApi, PermissionOption, QuestionContent } from './api.service';
import { QuestionCardComponent } from './question-card.component';
import type { SubName } from './subagent-names.service';

interface Ask {
  id: string;
  name: string;
  requestId: string;
  permission?: Extract<AcpTabState, { type: 'permission' }>;
  question?: Extract<AcpTabState, { type: 'question' }>;
}

/**
 * What a lead's subagents are asking, in the lead's chat: a subagent has no
 * chat of its own to ask in. Answers go to the subagent.
 */
@Component({
  selector: 'hmx-subagent-cards',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [QuestionCardComponent],
  template: `
    @if (asks().length) {
      <div class="cards">
        @for (a of asks(); track a.id + ' ' + a.requestId) {
          @if (a.permission; as p) {
            <div class="permission" role="group" [attr.aria-label]="'Permission request from ' + a.name">
              <div class="p-head">
                <span class="p-dot" aria-hidden="true"></span>
                <span class="p-text"><span class="who">{{ a.name }}</span> wants to <b>{{ p.title }}</b></span>
              </div>
              <div class="p-actions">
                @for (o of p.options; track o.id; let i = $index) {
                  <button type="button" [class.primary]="i === 0" [class.secondary]="i !== 0" [class.reject]="o.kind.startsWith('reject')" (click)="allow(a.id, p.request_id, o)">{{ o.label }}</button>
                }
              </div>
            </div>
          } @else if (a.question; as q) {
            <hmx-question-card [card]="q" [from]="a.name" (answer)="answer(a.id, q.request_id, $event)" (skip)="skip(a.id, q.request_id)" />
          }
        }
      </div>
    }
  `,
  styles: `
    :host { display: block; }
    .cards { max-height: 50cqh; overflow-y: auto; }
    .who { font-weight: 600; }
  `,
})
export class SubagentCardsComponent {
  readonly names = input.required<SubName[]>();
  private readonly api = inject(HmuxApi);

  protected readonly asks = computed(() => {
    const out: Ask[] = [];
    for (const { id, name, tab } of this.names()) {
      if (tab.type === 'permission') out.push({ id, name, requestId: tab.request_id, permission: tab });
      else if (tab.type === 'question') out.push({ id, name, requestId: tab.request_id, question: tab });
    }
    return out;
  });

  protected allow(id: string, requestId: string, o: PermissionOption): void {
    void this.api.acpPermission(id, requestId, o.id);
  }

  protected answer(id: string, requestId: string, content: QuestionContent): void {
    void this.api.acpAnswerQuestion(id, requestId, 'accept', content);
  }

  protected skip(id: string, requestId: string): void {
    void this.api.acpAnswerQuestion(id, requestId, 'decline');
  }
}
