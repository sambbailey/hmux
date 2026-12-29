import { ChangeDetectionStrategy, Component, computed, input, output } from '@angular/core';
import { AgentDto } from './api.service';
import { AgentIconComponent } from './agent-icon.component';
import { MarkdownDirective } from './markdown.directive';
import { AgentItem } from './transcript-view';

/** A message between agents: "Messaged ⟨icon⟩ Codex" in the middle of the chat; a click opens its text. */
@Component({
  selector: 'hmx-agent-line',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [AgentIconComponent, MarkdownDirective],
  template: `
    <button type="button" class="agent-line" [attr.aria-expanded]="open()" (click)="toggled.emit()">
      @if (item().how !== 'failed') { <span>{{ item().how === 'to' ? 'Messaged' : 'Message from' }}&ngsp;</span> }
      <!-- One box, so a long name is cut and the words around it are not. -->
      <span class="who">
        @if (agent(); as a) { <hmx-agent-icon [agent]="a" [still]="true" /> }
        <span class="name">{{ agent()?.name ?? item().name }}</span>
      </span>
      @if (item().how === 'failed') { <span>&ngsp;did not finish</span> }
    </button>
    @if (open()) {
      <div class="agent-text md" [attr.data-f]="key()" [hmxMarkdown]="html()"></div>
    }
  `,
  styles: `
    :host { display: block; padding: 6px 0; }
    .agent-line {
      display: flex; align-items: center; justify-content: center; gap: 3px; max-width: 100%; margin: 0 auto; padding: 4px 8px;
      border: 0; border-radius: 6px; background: transparent; color: var(--text-3); cursor: default;
      font: calc(12px * var(--text-scale, 1)) / 1.5 var(--font-sans); white-space: nowrap; transition: color 120ms var(--ease);
    }
    .agent-line:hover, .agent-line[aria-expanded='true'] { color: var(--text); }
    .who { display: inline-flex; align-items: center; gap: 6px; min-width: 0; }
    .name { overflow: hidden; text-overflow: ellipsis; }
    .agent-text { margin-top: 4px; padding: 8px 12px; border-radius: 6px; background: var(--wash-5); color: var(--text-2); cursor: text; overflow-wrap: anywhere; }
    @media (prefers-reduced-motion: reduce) { .agent-line { transition: none; } }
  `,
})
export class AgentLineComponent {
  readonly item = input.required<AgentItem>();
  readonly agents = input<readonly AgentDto[]>([]);
  readonly open = input(false);
  /** Its text as HTML, and its key for find. */
  readonly html = input('');
  readonly key = input('');
  readonly toggled = output<void>();

  /** By id, else by the name it had; none once it is closed. */
  protected readonly agent = computed(() => {
    const { who, name } = this.item();
    const all = this.agents();
    return all.find((a) => a.id === who) ?? all.find((a) => a.name === name) ?? null;
  });
}
