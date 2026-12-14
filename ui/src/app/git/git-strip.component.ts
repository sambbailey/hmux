import { ChangeDetectionStrategy, Component, inject } from '@angular/core';
import { GitViewService } from './git-view.service';

/** The one feedback line of the Git view: every result and error lands here. */
@Component({
  selector: 'hmx-git-strip',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="strip" [class.err]="svc.note()?.kind === 'err'" [attr.role]="svc.note() ? (svc.note()!.kind === 'err' ? 'alert' : 'status') : null">
      @if (svc.note(); as n) {
        <span class="msg" [title]="n.text">{{ n.text }}</span>
        @if (n.action; as a) {
          <button type="button" class="act" [disabled]="!!svc.busy()" (click)="run(a.run)">{{ a.label }}</button>
        }
        @if (n.kind === 'err') {
          <button type="button" class="x" aria-label="Dismiss" (click)="svc.dismiss()">
            <svg aria-hidden="true" width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M3 3l6 6M9 3l-6 6"/></svg>
          </button>
        }
      }
    </div>
  `,
  styles: `
    :host { display: block; min-width: 0; border-top: 1px solid var(--hairline); }
    .strip { display: flex; align-items: center; gap: 8px; height: 32px; padding: 0 16px; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); }
    .strip.err { color: var(--danger); }
    .msg { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    button { font: inherit; cursor: default; }
    .act { flex: none; padding: 0; border: 0; background: none; color: var(--text); text-decoration: underline; text-underline-offset: 2px; }
    .act:disabled { color: var(--text-3); text-decoration: none; }
    .x { flex: none; display: grid; place-items: center; width: 22px; height: 22px; padding: 0; border: 0; border-radius: 6px; background: none; color: var(--text-3); }
    .x:hover { background: var(--hover-strong); color: var(--text); }
    :is(button):focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
  `,
})
export class GitStripComponent {
  protected readonly svc = inject(GitViewService);

  protected run(fn: () => void): void {
    this.svc.dismiss();
    fn();
  }
}
