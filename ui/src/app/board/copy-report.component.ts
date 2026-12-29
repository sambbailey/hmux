import { ChangeDetectionStrategy, Component, inject, input, signal } from '@angular/core';
import { HmuxApi } from '../api.service';
import { PaneClipboard } from '../clipboard';

/** A ticket's whole history, onto the clipboard. */
@Component({
  selector: 'hmx-copy-report',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `<button type="button" class="hmx-gbtn" (click)="copy()">{{ said() || 'Copy debug report' }}</button>`,
})
export class CopyReportComponent {
  private readonly api = inject(HmuxApi);
  private readonly clipboard = inject(PaneClipboard);
  readonly workspaceId = input.required<string>();
  readonly ticketId = input.required<number>();
  /** What the button says after a click. */
  protected readonly said = signal('');

  protected async copy(): Promise<void> {
    try {
      await this.clipboard.writeText(await this.api.ticketDebugReport(this.workspaceId(), this.ticketId()));
      this.said.set('Copied');
    } catch {
      this.said.set('Could not copy');
    }
    setTimeout(() => this.said.set(''), 2000);
  }
}
