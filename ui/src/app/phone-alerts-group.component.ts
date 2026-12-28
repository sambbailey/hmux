import { ChangeDetectionStrategy, Component, inject, signal } from '@angular/core';
import { ConfirmDialogComponent } from './confirm-dialog.component';
import { PhoneAlertsService, PhoneRow } from './phone-alerts.service';
import { formatWhen } from './usage';

/** Settings › Notifications: the iPhone group. */
@Component({
  selector: 'hmx-phone-alerts-group',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ConfirmDialogComponent],
  template: `
    <h2>iPhone</h2>
    <div class="group">
      <div class="row" [class.off]="!svc.phones().length">
        <div class="text">
          <div class="label">Alert my iPhone</div>
          <div class="note">{{ svc.phones().length ? "Only when you've been away from this Mac for 2 minutes." : 'Open hmux on your iPhone and allow alerts.' }}</div>
          @if (failed(); as f) { <div class="note err" role="alert">{{ f }}</div> }
        </div>
        <button type="button" role="switch" class="switch" aria-label="Alert my iPhone" [disabled]="!svc.phones().length"
          [attr.aria-checked]="svc.phones().length > 0 && svc.on()" (click)="run(svc.setOn(!svc.on()))"><span></span></button>
      </div>
      @for (p of svc.phones(); track p.id) {
        <div class="row">
          <div class="text">
            <div class="label">{{ p.name }}</div>
            @if (p.error) { <div class="note err">{{ p.error }}</div> }
            @else if (p.lastAlertMs) { <div class="note">Last alert {{ when(p.lastAlertMs) }}</div> }
          </div>
          <button type="button" class="act" (click)="run(svc.test(p.id))">Send test</button>
          <button type="button" class="act" (click)="removing.set(p)">Remove</button>
        </div>
      }
    </div>
    @if (removing(); as r) {
      <hmx-confirm-dialog
        [title]="'Remove ' + r.name + '?'"
        body="It gets no more alerts. To add it again, turn hmux's notifications off in the iPhone's Settings, open hmux, then turn them on and open it again."
        confirmLabel="Remove"
        [danger]="true"
        (confirmed)="remove(r)"
        (cancelled)="removing.set(null)"
      />
    }
  `,
  styles: `
    :host { display: block; margin-top: 20px; }
    h2 { margin: 0 0 10px 2px; font-size: calc(11px * var(--text-scale, 1)); font-weight: 600; color: var(--text-3); text-transform: uppercase; letter-spacing: 0.06em; }
    .group { background: var(--surface); border: 1px solid var(--hairline); border-radius: 8px; }
    .row { display: flex; align-items: center; gap: 8px; min-height: 40px; box-sizing: border-box; padding: 10px 12px; }
    .row + .row { border-top: 1px solid var(--hairline); }
    .row.off .text { opacity: 0.55; }
    .text { flex: 1; min-width: 0; }
    .label { color: var(--text); }
    .note { margin-top: 2px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .err { color: var(--danger); }
    .switch { flex: none; position: relative; width: 32px; height: 18px; margin-left: 8px; padding: 0; border: none; border-radius: 9px; background: var(--switch-off); transition: background-color 120ms var(--ease); }
    .switch span { position: absolute; top: 2px; left: 2px; width: 14px; height: 14px; border-radius: 50%; background: var(--switch-knob); box-shadow: 0 1px 2px color-mix(in srgb, var(--shade) 40%, transparent); transition: transform 120ms var(--ease); }
    .switch[aria-checked='true'] { background: var(--accent-fill); }
    .switch[aria-checked='true'] span { transform: translateX(14px); }
    .switch:disabled { opacity: 0.4; }
    .act { flex: none; min-height: 26px; padding: 0 10px; border: 1px solid var(--field-border); border-radius: 6px; background: var(--selected); color: var(--text); font: inherit; font-size: calc(12px * var(--text-scale, 1)); transition: background-color 120ms var(--ease); }
    .act:hover { background: var(--button-hover); }
    .switch:focus-visible, .act:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    @media (prefers-reduced-motion: reduce) { .switch, .switch span, .act { transition: none; } }
  `,
})
export class PhoneAlertsGroupComponent {
  protected readonly svc = inject(PhoneAlertsService);
  protected readonly removing = signal<PhoneRow | null>(null);
  protected readonly failed = signal<string | null>(null);

  protected when(ms: number): string {
    return formatWhen(ms, Date.now());
  }

  protected run(done: Promise<void>): void {
    this.failed.set(null);
    done.catch((e: unknown) => this.failed.set(String((e as { message?: string })?.message ?? e)));
  }

  protected remove(p: PhoneRow): void {
    this.removing.set(null);
    this.run(this.svc.remove(p.id));
  }
}
