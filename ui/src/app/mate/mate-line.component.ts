import { ChangeDetectionStrategy, Component, computed, input, output } from '@angular/core';
import { NgTemplateOutlet } from '@angular/common';
import { AgentDto } from '../api.service';
import { MarkdownDirective } from '../markdown.directive';
import { MateItem } from '../transcript-view';
import { jobFromName, jobOf } from './job';
import { lookOf } from './looks';
import { MateIconComponent } from './mate-icon.component';

/** Teammates in the lead's chat: "Messaged ⟨⟩ Frontend" in the middle; a click opens the text. */
@Component({
  selector: 'hmx-mate-line',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [MarkdownDirective, MateIconComponent, NgTemplateOutlet],
  template: `
    <ng-template #words>
      @if (item().how === 'to') { <span>Messaged&ngsp;</span> }
      @if (item().how === 'from') { <span>Message from&ngsp;</span> }
      <span class="all">
        @for (m of members(); track $index) {
          <!-- One box, so a long name is cut and the words around it are not. -->
          <span class="who"><hmx-mate-icon [job]="m.job" [look]="m.look" /><span class="name">{{ m.name }}</span></span>&ngsp;
        }
      </span>
      @if (item().how === 'failed') { <span>did not finish</span> }
      @if (item().how === 'left') { <span>left</span> }
      @if (item().how === 'joined') { <span>joined</span> }
    </ng-template>
    @if (item().how === 'left') {
      <div class="mate-line"><ng-container *ngTemplateOutlet="words" /></div>
    } @else {
      <button type="button" class="mate-line" [class.wrap]="item().how === 'joined'" [attr.aria-expanded]="open()" (click)="toggled.emit()"><ng-container *ngTemplateOutlet="words" /></button>
    }
    @if (open() && item().how !== 'left') {
      <div class="mate-text">
        @for (m of members(); track $index) {
          @if (item().how === 'joined') { <div class="brief-name">{{ m.name }}</div> }
          <div class="md" [attr.data-f]="item().how === 'joined' ? key() + ':' + $index : key() + ':0'" [hmxMarkdown]="html()[$index]"></div>
        }
      </div>
    }
  `,
  styles: `
    :host { display: block; padding: 6px 0; }
    .mate-line {
      display: flex; flex-wrap: wrap; align-items: center; justify-content: center; gap: 6px; width: fit-content; max-width: 100%; margin: 0 auto; padding: 4px 8px;
      border: 0; border-radius: 6px; background: transparent; color: var(--text-3); cursor: default;
      font: calc(12px * var(--text-scale, 1)) / 1.5 var(--font-sans); white-space: nowrap; transition: color 120ms var(--ease);
    }
    button.mate-line:hover, .mate-line[aria-expanded='true'] { color: var(--text); }
    .all { display: inline-flex; align-items: center; gap: 14px; min-width: 0; }
    .wrap .all { flex-wrap: wrap; justify-content: center; row-gap: 6px; }
    .who { display: inline-flex; align-items: center; gap: 6px; min-width: 0; max-width: 100%; color: var(--text-2); }
    .name { overflow: hidden; text-overflow: ellipsis; }
    hmx-mate-icon { --icon-cut: var(--pane-bg); }
    .mate-text { margin-top: 4px; padding: 8px 12px; border-radius: 6px; background: var(--wash-5); color: var(--text-2); cursor: text; overflow-wrap: anywhere; }
    .brief-name { font-weight: 600; color: var(--text); }
    .md + .brief-name { margin-top: 8px; }
    @media (prefers-reduced-motion: reduce) { .mate-line { transition: none; } }
  `,
})
export class MateLineComponent {
  readonly item = input.required<MateItem>();
  readonly agents = input<readonly AgentDto[]>([]);
  readonly open = input(false);
  /** Each member's text as HTML, and the line's key for find. */
  readonly html = input<readonly string[]>([]);
  readonly key = input('');
  readonly toggled = output<void>();

  /** As they are now: a live agent's name, job and character over what the conversation said. */
  protected readonly members = computed(() =>
    this.item().members.map((m) => {
      const live = this.agents().find((a) => a.id === m.id) ?? this.agents().find((a) => a.teammate && a.name === m.name);
      return live ? { name: live.name, job: jobOf(live), look: lookOf(live) } : { name: m.name, job: m.job ?? jobFromName(m.name), look: lookOf(m) };
    }),
  );
}
