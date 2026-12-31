import { ChangeDetectionStrategy, Component, computed, inject, input, output } from '@angular/core';
import { AgentDto, HmuxApi } from '../api.service';
import { ClaudeMarkComponent } from '../claude-mark.component';
import { TermLinks } from './term-link-store';
import { TermModeComponent } from './term-mode.component';

/**
 * A linked terminal's part of the status line: which agent has it, Drive or
 * Guide, Take over or Hand back, and a password only the owner may type.
 * Mock: docs/design/linked-terminal-mock.html (A).
 */
@Component({
  selector: 'hmx-term-link-line',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ClaudeMarkComponent, TermModeComponent],
  template: `
    @if (secret()) {
      <span class="ask" role="status">Type your password here</span>
    } @else if (words(); as w) {
      <span class="hmx-user" role="status" [title]="w"><hmx-claude-mark [size]="12" /><span>{{ w }}</span></span>
    }
    <span class="sp"></span>
    @if (secret()) {
      <button type="button" class="hmx-hold quiet" title="It asks for something else: let the agent answer" (click)="act('terminalNotAPassword')">Not a password</button>
    } @else if (!narrow() && by() !== 'owner') {
      <hmx-term-mode [guide]="link().guide" [name]="link().name" (changed)="mode($event)" />
    }
    @if (!(secret() && narrow())) {
      @if (by() === 'agent') {
        <button type="button" class="hmx-hold" [title]="link().name + ' is using it'" (click)="act('takeOverTerminal')">Take over</button>
      } @else if (by() === 'owner') {
        <button type="button" class="hmx-hold" [title]="'Hand back to ' + link().name" (click)="act('handBackTerminal')">Hand back</button>
      }
    }
  `,
  styles: `
    :host { flex: 1; min-width: 0; display: flex; align-items: center; gap: 4px; }
    .ask { min-width: 0; overflow: hidden; text-overflow: ellipsis; color: var(--st-needs-you); }
    .sp { flex: 1; }
  `,
})
export class TermLinkLineComponent {
  private readonly links = inject(TermLinks);
  /** A linked terminal. */
  readonly agent = input.required<AgentDto>();
  /** No room for the mode; the pane's ⋯ has it. */
  readonly narrow = input(false);
  /** A button here was used and may be gone: the keyboard goes back to the terminal. */
  readonly acted = output<void>();

  protected readonly link = computed(() => this.agent().link!);
  private readonly use = computed(() => this.links.use(this.agent().id));
  protected readonly by = computed(() => this.use()?.by ?? null);
  protected readonly secret = computed(() => !!this.use()?.secret);
  protected readonly words = computed(() => {
    const { name, guide } = this.link();
    if (this.by() === 'owner') return null;
    return `${name} ${this.by() === 'agent' ? 'is using it' : guide ? 'is watching' : 'can use it'}`;
  });

  protected act(what: 'takeOverTerminal' | 'handBackTerminal' | 'terminalNotAPassword'): void {
    const id = this.agent().id;
    void this.links.run((api: HmuxApi) => api[what](id));
    this.acted.emit();
  }

  protected mode(guide: boolean): void {
    const id = this.agent().id;
    void this.links.run((api) => api.setTerminalGuide(id, guide));
    this.acted.emit();
  }
}
