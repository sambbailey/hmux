import { ChangeDetectionStrategy, Component, ElementRef, inject, input, output, signal } from '@angular/core';

/** What the choice means for `name`. */
export function runClaudeNote(here: boolean, name: string): string {
  return here
    ? `Uses this Mac’s Claude account. Files, commands and builds stay on ${name}. Agents stop if this Mac sleeps, disconnects or quits hmux.`
    : `Uses the Claude account signed in on ${name}. Agents keep running without this Mac.`;
}

/** Why the choice is off for a remote too old for it. */
export function updateHmuxNote(name: string): string {
  return `Update hmux on ${name} to run Claude on this Mac.`;
}

/**
 * "Run Claude on": this Mac or the remote. A pick can stop running agents, so
 * the arrow keys only move focus; Space, Enter or a click picks.
 */
@Component({
  selector: 'hmx-run-claude-on',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="hmx-seg" role="radiogroup" aria-label="Run Claude on" (keydown)="onKey($event)" (focusout)="focused.set(null)">
      @for (o of [true, false]; track o) {
        <button type="button" role="radio" [attr.aria-checked]="here() === o" [tabindex]="(focused() ?? here()) === o ? 0 : -1" [disabled]="disabled()" [attr.aria-disabled]="saving() || null" (focus)="focused.set(o)" [title]="o ? '' : name()" (click)="pick(o)">{{ o ? 'This Mac' : name() }}</button>
      }
    </div>
  `,
  styles: `
    :host { display: block; flex: none; min-width: 0; max-width: 100%; }
    .hmx-seg { display: flex; }
    button { min-width: 56px; max-width: 220px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    button[aria-disabled='true'] { opacity: 0.4; }
    :host(.wide) button { flex: 1; min-width: 0; max-width: none; }
  `,
})
export class RunClaudeOnComponent {
  readonly here = input.required<boolean>();
  /** The remote's name. */
  readonly name = input.required<string>();
  readonly disabled = input(false);
  /** A pick is being saved: takes no other, but keeps focus, which `disabled` would drop. */
  readonly saving = input(false);
  readonly changed = output<boolean>();

  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef);
  /** The choice with keyboard focus, picked or not. */
  protected readonly focused = signal<boolean | null>(null);

  protected pick(here: boolean): void {
    if (here !== this.here() && !this.saving()) this.changed.emit(here);
  }

  protected onKey(e: KeyboardEvent): void {
    if (!['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(e.key)) return;
    e.preventDefault();
    // Two choices: every arrow goes to the other one.
    const other = !(this.focused() ?? this.here());
    this.el.nativeElement.querySelectorAll('button')[other ? 0 : 1].focus();
  }
}
