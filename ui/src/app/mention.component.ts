import { ChangeDetectionStrategy, Component, computed, inject, input, output } from '@angular/core';
import { AgentIconComponent } from './agent-icon.component';
import { AgentDto } from './api.service';
import { chipAgent, chipName } from './at-agents';
import { baseName } from './at-mention';
import { FileIconComponent } from './file-icon.component';
import { isChatCopy, mentionParts } from './mentions';
import { WorkspaceStore } from './workspace-store';

/** A mention's chip: in the message box, and at the same place in the sent message. Its look is `.hmx-mention` (styles.css). */
@Component({
  selector: 'hmx-mention',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [AgentIconComponent, FileIconComponent],
  host: { class: 'hmx-mention', '[class.sel]': 'selected()', '[class.rm]': 'removable()', '[title]': 'title()' },
  template: `@if (icon() || removable()) {<span class="ic" [class.none]="!icon()">@if (agent(); as a) {<hmx-agent-icon [agent]="a" />} @else if (icon()) {<hmx-file-icon [name]="ref()" [dir]="ref().endsWith('/')" [size]="14" />}@if (removable()) {<button type="button" tabindex="-1" [attr.aria-label]="'Remove ' + name()" (click)="removed.emit()"><svg width="8" height="8" viewBox="0 0 8 8" aria-hidden="true"><path d="M1.5 1.5l5 5M6.5 1.5l-5 5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/></svg></button>}</span>}<span class="n">{{ name() }}</span>`,
})
export class MentionComponent {
  private readonly store = inject(WorkspaceStore);
  readonly ref = input.required<string>();
  readonly name = input.required<string>();
  readonly selected = input(false);
  readonly removable = input(false);
  /** The agents a sent message's chat copy is looked for among. */
  readonly among = input<readonly AgentDto[]>([]);
  readonly removed = output<void>();

  /** An agent's chat: not sent yet, or the copy that was. */
  private readonly ofAgent = computed(() => chipAgent(this.ref()) !== null || isChatCopy(this.ref()));
  protected readonly agent = computed<AgentDto | null>(() => {
    const picked = chipAgent(this.ref());
    if (picked) return this.store.agentById(picked.id);
    if (!isChatCopy(this.ref())) return null;
    const name = baseName(this.ref());
    return this.among().find((a) => chipName(a.name) === name) ?? null;
  });
  /** A closed or renamed agent keeps its name, without an icon. */
  protected readonly icon = computed(() => this.agent() !== null || !this.ofAgent());
  protected readonly title = computed(() => (this.ofAgent() ? (this.agent()?.name ?? baseName(this.ref())) : this.ref()));
}

/** A message's text with its mentions as chips. It adds no characters of its own: the text content is `shownText(text)`. */
@Component({
  selector: 'hmx-mention-text',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [MentionComponent],
  template: `@for (p of parts(); track $index) {@if (p.ref) {<span class="hmx-mention-run"><hmx-mention [ref]="p.ref" [name]="p.name" [among]="among()" />{{ p.tail }}</span>} @else {<ng-container>{{ p.text }}</ng-container>}}`,
})
export class MentionTextComponent {
  readonly text = input.required<string>();
  readonly among = input<readonly AgentDto[]>([]);
  protected readonly parts = computed(() =>
    mentionParts(this.text()).map((p) => ('ref' in p ? { ...p, text: '' } : { ref: '', name: '', tail: '', text: p.text })),
  );
}
