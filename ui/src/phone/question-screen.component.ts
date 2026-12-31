import { ChangeDetectionStrategy, Component, ElementRef, Injector, afterNextRender, computed, inject, input, output, signal } from '@angular/core';
import { QuestionField, QuestionOption } from '../app/api.service';
import { QuestionForm } from '../app/question-form';
import { AskDesignsComponent } from '../app/board/ask-designs.component';
import { Reply, headlineOf, titleOf } from '../app/open-question';
import { QuestionsService, Waiting } from './questions.service';
import { WhoComponent } from './who.component';

/** One question and its answer. */
@Component({
  selector: 'hmx-ph-question',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [WhoComponent, AskDesignsComponent],
  host: { class: 'ph-screen' },
  template: `
    <header class="ph-top back">
      <button type="button" class="ph-ib" aria-label="Back" (click)="done.emit()">
        <svg class="ph-ic" viewBox="0 0 20 20" aria-hidden="true"><path d="M12 4l-6 6 6 6" /></svg>
      </button>
    </header>
    @if (gone()) {
      <div class="ph-center" role="status">
        <b>No longer waiting for you</b>
        <span>{{ unsure() ? 'Your answer probably arrived.' : 'It was answered or withdrawn. Nothing was sent.' }}</span>
        <button type="button" class="ph-b" (click)="done.emit()">Back</button>
      </div>
    } @else {
      <div class="ph-scroll ph-pad">
        <hmx-ph-who [w]="w()" />
        @if (groups().length > 1) { <div class="ph-lbl mono">{{ step() + 1 }} of {{ groups().length }}</div> }
        @if (mustAsk(); as m) { <p class="ph-sub">Must ask · {{ m }}</p> }
        <h2 class="ph-big">{{ heading() }}</h2>
        @if (sub(); as s) { <p class="ph-sub">{{ s }}</p> }
        @if (ticket(); as t) {
          @if (detail(); as d) {
            <details class="ph-more" [open]="t.planChange">
              <summary><svg class="ph-ic" viewBox="0 0 20 20" aria-hidden="true"><path d="M6 8l4 4 4-4" /></svg>Details</summary>
              <div>{{ d }}</div>
            </details>
          }
          @if (t.file) { <p class="ph-sub"><span class="mono">{{ t.file }}</span><br />Open it on your Mac.</p> }
          @if (designs(); as d) {
            <hmx-ask-designs layout="stack" [options]="d.options" [source]="d.source" [question]="t.question" [busy]="busy()" (pick)="send({ type: 'text', text: $event })" />
          }
          @if (!t.approval || changing()) {
            <textarea class="ph-f" [attr.aria-label]="changing() ? 'What should change?' : 'Your answer'" [placeholder]="changing() ? 'What should change?' : designs() ? 'Or type an answer' : 'Your answer'"
              [value]="text()" (input)="text.set($any($event.target).value)"></textarea>
          }
        }
        @for (f of group(); track f.key) {
          @if (f.kind === 'text') {
            @if (!form.isOther(f) || other()[f.key]) {
              <textarea class="ph-f" [attr.aria-label]="f.title || 'Your answer'" placeholder="Your answer" [value]="form.text(f.key)" (input)="form.setText(f.key, $any($event.target).value)"></textarea>
            }
          } @else {
            <div [attr.role]="f.kind === 'multi' ? 'group' : 'radiogroup'" [attr.aria-label]="heading()">
              @for (o of f.options; track o.value) {
                <button type="button" class="ph-opt" [class.multi]="f.kind === 'multi'" [attr.role]="f.kind === 'multi' ? 'checkbox' : 'radio'" [attr.aria-checked]="form.isPicked(f, o.value)" (click)="pick(f, o)">
                  <i aria-hidden="true"></i><span>{{ o.title }}@if (o.description) {<small>{{ o.description }}</small>}</span>
                </button>
                @if (o.preview && form.isPicked(f, o.value)) { <pre class="ph-pre">{{ o.preview }}</pre> }
              }
              @if (otherOf(f); as box) {
                <button type="button" class="ph-opt" [class.multi]="f.kind === 'multi'" [attr.role]="f.kind === 'multi' ? 'checkbox' : 'radio'" [attr.aria-checked]="!!other()[box.key]" (click)="pickOther(f, box)">
                  <i aria-hidden="true"></i><span>Other…</span>
                </button>
              }
            </div>
          }
        }
      </div>
      @if (failed() || !designs() || text().trim()) {
      <footer class="ph-foot">
        @if (failed()) { <p class="ph-err" role="alert">{{ failed() }}</p> }
        @if (permission(); as p) {
          @for (o of p.options; track o.id) {
            <button type="button" class="ph-b" [class.p]="o.id === primary()" [disabled]="busy()" (click)="send({ type: 'option', optionId: o.id })">{{ o.label }}</button>
          }
        } @else if (ticket(); as t) {
          @if (designs() && !text().trim()) {
          } @else if (t.approval && !changing()) {
            <button type="button" class="ph-b p" [disabled]="busy()" (click)="send({ type: 'approve' })">Approve</button>
            <button type="button" class="ph-b" [disabled]="busy()" (click)="changing.set(true); toBox()">Request changes</button>
          } @else {
            <button type="button" class="ph-b p" [disabled]="busy() || !text().trim()" (click)="send({ type: changing() ? 'changes' : 'text', text: text().trim() })">{{ changing() ? 'Send' : 'Answer' }}</button>
            @if (changing()) { <button type="button" class="ph-b g" [disabled]="busy()" (click)="changing.set(false)">Back</button> }
          }
        } @else {
          <div class="two">
            @if (step() > 0) { <button type="button" class="ph-b" [disabled]="busy()" (click)="step.set(step() - 1)">Back</button> }
            @if (step() < groups().length - 1) {
              <button type="button" class="ph-b p" (click)="step.set(step() + 1)">Next</button>
            } @else {
              <button type="button" class="ph-b p" [disabled]="busy() || !filled()" (click)="send({ type: 'fields', content: form.content() })">Answer</button>
            }
          </div>
          <button type="button" class="ph-b g" [disabled]="busy()" (click)="send({ type: 'skip' })">Skip question</button>
        }
      </footer>
      }
    }
  `,
})
export class QuestionScreenComponent {
  private readonly questions = inject(QuestionsService);
  private readonly injector = inject(Injector);
  private readonly el: HTMLElement = inject(ElementRef).nativeElement;
  /** As it was opened: it stays on screen while its machine is away. */
  readonly w = input.required<Waiting>();
  readonly done = output<void>();

  protected readonly busy = signal(false);
  protected readonly failed = signal('');
  protected readonly text = signal('');
  protected readonly changing = signal(false);
  protected readonly step = signal(0);
  /** Which "Other" boxes are open, by key. */
  protected readonly other = signal<Record<string, boolean>>({});
  private readonly refused = signal(false);
  /** An answer was sent, and nobody knows whether it arrived. */
  protected readonly unsure = signal(false);

  private readonly q = computed(() => this.w().q);
  private readonly fields = computed(() => {
    const q = this.q();
    return q.kind === 'question' ? q.fields : [];
  });
  protected readonly form = new QuestionForm(this.fields);
  protected readonly groups = this.form.groups;
  protected readonly group = computed(() => this.groups()[this.step()] ?? []);
  protected readonly filled = computed(() => this.groups().some((g) => this.form.answered(g)));
  protected readonly ticket = computed(() => {
    const q = this.q();
    return q.kind === 'ticket' ? q : null;
  });
  protected readonly mustAsk = computed(() => {
    const q = this.q();
    return q.kind === 'permission' ? null : q.mustAsk;
  });
  /** A plan's detail opens with its title, for apps that do not head the screen with it. */
  protected readonly detail = computed(() => {
    const t = this.ticket();
    if (!t?.planApproval || !t.detail) return t?.detail;
    const title = `${t.ticketTitle}\n\n`;
    return t.detail.startsWith(title) ? t.detail.slice(title.length) : t.detail;
  });
  protected readonly designs = computed(() => {
    const t = this.ticket();
    if (!t?.options?.length || t.ticketId === undefined) return null;
    return { options: t.options, source: { connectionId: this.w().machine.id, workspaceId: t.workspaceId, id: t.ticketId } };
  });
  protected readonly permission = computed(() => {
    const q = this.q();
    return q.kind === 'permission' ? q : null;
  });
  protected readonly primary = computed(() => this.permission()?.options.find((o) => o.kind === 'allow_once')?.id);

  protected readonly heading = computed(() => {
    const f = this.group()[0];
    return (this.groups().length > 1 && (f.description || f.title)) || headlineOf(this.q());
  });
  protected readonly sub = computed(() => {
    const q = this.q();
    // Under a plan's title: why it waits.
    const text = q.kind === 'ticket' && q.planApproval ? titleOf(q) : this.group()[0]?.description;
    return text && text !== this.heading() ? text : null;
  });

  /** Answered on the Mac, or withdrawn, while it was open here. */
  protected readonly gone = computed(
    () => this.refused() || (!this.busy() && !this.questions.waiting().some((x) => x.machine.id === this.w().machine.id && x.q.key === this.q().key)),
  );

  protected otherOf(f: QuestionField): QuestionField | undefined {
    return this.group().find((x) => x !== f && this.form.isOther(x));
  }

  protected pick(f: QuestionField, o: QuestionOption): void {
    this.form.toggle(f, o.value);
    const box = this.otherOf(f);
    if (box && f.kind === 'single') this.closeOther(box);
  }

  protected pickOther(f: QuestionField, box: QuestionField): void {
    if (this.other()[box.key]) {
      if (f.kind === 'multi') this.closeOther(box);
      return;
    }
    // One answer only: the pick gives way.
    if (f.kind === 'single') this.form.setText(f.key, '');
    this.other.update((o) => ({ ...o, [box.key]: true }));
    this.toBox();
  }

  /** The box that just opened may be below the fold. */
  protected toBox(): void {
    afterNextRender(() => this.el.querySelector<HTMLElement>('textarea')?.focus(), { injector: this.injector });
  }

  private closeOther(box: QuestionField): void {
    this.other.update((o) => ({ ...o, [box.key]: false }));
    this.form.setText(box.key, '');
  }

  protected async send(reply: Reply): Promise<void> {
    if (this.busy() || this.gone()) return;
    this.busy.set(true);
    this.failed.set('');
    try {
      const did = await this.questions.answer(this.w(), reply);
      if (did === 'gone') this.refused.set(true);
      else if (did === 'answered') this.done.emit();
      else {
        this.unsure.set(true);
        this.failed.set(`Could not tell if ${this.w().machine.name} got it. Check again once it is connected.`);
      }
    } catch (e) {
      this.failed.set(String(e));
    }
    this.busy.set(false);
  }
}
