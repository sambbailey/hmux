import { ChangeDetectionStrategy, Component, ElementRef, inject, input, output } from '@angular/core';

/** What the choice means for `name`. */
export function runClaudeNote(here: boolean, name: string): string {
  return here
    ? `Uses this Mac’s Claude account. Files, commands and builds stay on ${name}. Agents stop if this Mac sleeps, disconnects or quits hmux.`
    : `Uses the Claude account signed in on ${name}. Agents keep running without this Mac.`;
}

/** "Run Claude on": this Mac or the remote. A radio group, moved through with the arrow keys. */
@Component({
  selector: 'hmx-run-claude-on',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="hmx-seg" role="radiogroup" aria-label="Run Claude on" (keydown)="onKey($event)">
      @for (o of [true, false]; track o) {
        <button type="button" role="radio" [attr.aria-checked]="here() === o" [tabindex]="here() === o ? 0 : -1" [disabled]="disabled()" [title]="o ? '' : name()" (click)="pick(o)">{{ o ? 'This Mac' : name() }}</button>
      }
    </div>
  `,
  styles: `
    :host { display: block; flex: none; min-width: 0; max-width: 100%; }
    .hmx-seg { display: flex; }
    button { min-width: 56px; max-width: 220px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    :host(.wide) button { flex: 1; min-width: 0; max-width: none; }
  `,
})
export class RunClaudeOnComponent {
  readonly here = input.required<boolean>();
  /** The remote's name. */
  readonly name = input.required<string>();
  readonly disabled = input(false);
  readonly changed = output<boolean>();

  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef);

  protected pick(here: boolean): void {
    if (here !== this.here()) this.changed.emit(here);
  }

  protected onKey(e: KeyboardEvent): void {
    if (!['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(e.key)) return;
    e.preventDefault();
    // Two choices: every arrow goes to the other one.
    const other = !this.here();
    this.el.nativeElement.querySelectorAll('button')[other ? 0 : 1].focus();
    this.pick(other);
  }
}
