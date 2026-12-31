import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, afterNextRender, computed, inject, input, output } from '@angular/core';
import { TriggerDto } from '../api.service';
import { resultText, scheduleText, whenText } from './schedule-text';
import { SchedulesService } from './schedules.service';

/** What a click can focus; `tabindex="-1"` areas (the board itself) don't count. */
const FOCUSABLE = 'button:not(:disabled), input:not(:disabled), select, textarea, label, a[href], [tabindex]:not([tabindex="-1"])';

/**
 * The board's list of schedules (docs/design/scheduled-tickets-mock.html,
 * option B). It only asks to be closed; the board owns whether it is open.
 */
@Component({
  selector: 'hmx-schedules-menu',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    class: 'hmx-pop',
    role: 'dialog',
    'aria-label': 'Schedules',
    tabindex: '-1',
    '(document:keydown.escape)': 'onEsc($event)',
  },
  template: `
    @if (machines().length > 1) {
      <div class="hmx-seg machines" role="group" aria-label="Machine">
        @for (m of machines(); track m.ws) {
          <button type="button" [attr.aria-pressed]="m.ws === at()" (click)="pick.emit(m.ws)">{{ m.name }}</button>
        }
      </div>
    }
    @for (r of rows(); track r.t.id) {
      <div class="row" [class.off]="!r.t.enabled">
        <button type="button" class="main" (click)="edit.emit(r.t)">
          <span class="text">
            <span class="nm">{{ r.t.name }}</span>
            <span class="note">{{ r.schedule }}</span>
            @if (r.last; as last) {
              <span class="note last" [class.need]="last.needsYou" [title]="r.t.last?.reason ?? ''">{{ last.text }}</span>
            }
          </span>
          <span class="next">{{ r.next }}</span>
        </button>
        <button type="button" role="switch" class="switch" [attr.aria-checked]="r.t.enabled" [attr.aria-label]="r.t.name" (click)="svc.toggle(r.t)"><span></span></button>
      </div>
    } @empty {
      <p class="empty">No schedules yet</p>
    }
    @if (svc.data()?.autoStart === false) {
      <p class="manual">Start tickets automatically is off, so new tickets wait in Backlog.</p>
    }
    <button type="button" class="foot" (click)="add.emit()"><svg width="11" height="11" viewBox="0 0 12 12" aria-hidden="true"><path d="M6 1.5v9M1.5 6h9" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>Add schedule…</button>
  `,
  styles: `
    :host { position: absolute; top: calc(100% - 6px); right: 40px; width: 410px; max-width: calc(100% - 80px); max-height: calc(100vh - 140px); overflow-y: auto; padding: 4px; outline: none; }
    button { font: inherit; color: inherit; cursor: default; border: 0; background: transparent; }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .machines { margin: 2px 2px 6px; }
    .row { display: flex; align-items: center; gap: 14px; padding-right: 10px; border-radius: 6px; }
    .row:hover { background: var(--row-active); }
    .main { flex: 1; min-width: 0; display: flex; align-items: center; gap: 14px; padding: 9px 0 9px 10px; border-radius: 6px; text-align: left; }
    .text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
    .nm { overflow-wrap: anywhere; }
    .off .nm { color: var(--text-3); }
    .note { color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .need { color: var(--st-needs-you); }
    .next { flex: none; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); white-space: nowrap; font-variant-numeric: tabular-nums; }
    button.switch { flex: none; position: relative; width: 32px; height: 18px; padding: 0; border-radius: 9px; background: var(--switch-off); transition: background-color 120ms var(--ease); }
    button.switch:focus-visible { outline-offset: 1px; }
    .switch span { position: absolute; top: 2px; left: 2px; width: 14px; height: 14px; border-radius: 50%; background: var(--switch-knob); box-shadow: 0 1px 2px color-mix(in srgb, var(--shade) 40%, transparent); transition: transform 120ms var(--ease); }
    button.switch[aria-checked='true'] { background: var(--accent-fill); }
    .switch[aria-checked='true'] span { transform: translateX(14px); }
    .empty, .manual { margin: 0; padding: 9px 10px; color: var(--text-3); }
    .manual { font-size: calc(12px * var(--text-scale, 1)); }
    .foot { display: flex; align-items: center; gap: 6px; width: 100%; margin-top: 4px; padding: 9px 10px 7px; border-top: 1px solid var(--hairline); color: var(--text-2); text-align: left; }
    .foot:hover { color: var(--text); }
    @media (prefers-reduced-motion: reduce) { .switch, .switch span { transition: none; } }
  `,
})
export class SchedulesMenuComponent {
  protected readonly svc = inject(SchedulesService);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);

  /** The button that opened the list: a click on it is its own business, not an outside click. */
  readonly anchor = input<HTMLElement>();
  /** Of a linked pair: both machines, and whose list is showing. */
  readonly machines = input<{ ws: string; name: string }[]>([]);
  readonly at = input('');
  readonly pick = output<string>();
  readonly edit = output<TriggerDto>();
  readonly add = output<void>();
  /** True when the button should take focus back. */
  readonly closed = output<boolean>();

  protected readonly rows = computed(() => {
    const data = this.svc.data();
    const now = Date.now();
    return (data?.triggers ?? []).map((t) => ({
      t,
      schedule: scheduleText(t.schedule),
      last: resultText(t, now, data!.timeZone),
      next: !t.enabled ? 'Off' : t.nextRunMs === null ? '' : whenText(t.nextRunMs, now, data!.timeZone),
    }));
  });

  constructor() {
    afterNextRender(() => this.host.nativeElement.focus());
    // Capture: close (and hand focus back) before the clicked control acts, so what it opens keeps the focus.
    const onClick = (e: Event) => this.onDocClick(e);
    document.addEventListener('click', onClick, true);
    inject(DestroyRef).onDestroy(() => document.removeEventListener('click', onClick, true));
  }

  protected onEsc(e: Event): void {
    // Something above the list took this Esc.
    if (!e.defaultPrevented) this.closed.emit(true);
  }

  private onDocClick(e: Event): void {
    const path = e.composedPath();
    const anchor = this.anchor();
    if (path.includes(this.host.nativeElement) || (anchor && path.includes(anchor))) return;
    this.closed.emit(!path.some((n) => n instanceof Element && n.matches(FOCUSABLE)));
  }
}
