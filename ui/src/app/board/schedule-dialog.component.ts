import { ChangeDetectionStrategy, Component, ElementRef, OnInit, afterNextRender, computed, effect, inject, input, output, signal } from '@angular/core';
import { HmuxApi, ScheduleDto, TriggerDto, TriggerInput } from '../api.service';
import { WorkspaceStore } from '../workspace-store';
import { whenText } from './schedule-text';
import { SchedulesService } from './schedules.service';

type Mode = 'hours' | 'daily' | 'weekdays' | 'days';

const MODES: [Mode, string][] = [['hours', 'Hours'], ['daily', 'Every day'], ['weekdays', 'Weekdays'], ['days', 'Days…']];
/** 1 = Monday, as the backend counts them. */
const DAY_NAMES = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
const WEEKDAYS = [1, 2, 3, 4, 5];
const ALL_DAYS = [1, 2, 3, 4, 5, 6, 7];
const MAX_HOURS = 168;
const PREVIEW_DELAY = 300;
const FOCUSABLE = 'button:not([disabled]), input:not([disabled]), textarea:not([disabled])';

/** One spelling per schedule, so two can be compared. */
function normal(s: ScheduleDto): ScheduleDto {
  return s.every === 'hours' ? { every: 'hours', n: s.n } : { every: 'days', days: [...s.days].sort((a, b) => a - b), at: s.at };
}

/**
 * Add or edit a schedule (docs/design/scheduled-tickets-mock.html, "The form").
 * It only asks to be closed; the board owns whether it is open.
 */
@Component({
  selector: 'hmx-schedule-dialog',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { class: 'hmx-modal-backdrop', '(mousedown)': 'onPress($event)', '(click)': 'onBackdrop($event)', '(keydown)': 'onTab($event)', '(document:keydown.escape)': 'onEsc($event)' },
  template: `
    <form class="hmx-modal dlg" role="dialog" aria-modal="true" aria-labelledby="sched-title" tabindex="-1" (submit)="$event.preventDefault(); save()">
      <div class="dh">
        <h2 id="sched-title">{{ trigger() ? 'Edit schedule' : 'Add schedule' }}</h2>
        <span>{{ workspaceName() }}</span>
      </div>
      <div class="fields">
        <span class="lbl">Name</span>
        <input aria-label="Name" autocomplete="off" [value]="name()" [disabled]="busy()" (input)="name.set($any($event.target).value)" />
        <span class="lbl">When</span>
        <div class="whens">
          <div class="hmx-seg" role="radiogroup" aria-label="When">
            @for (m of modes; track m[0]) {
              <button type="button" role="radio" [attr.aria-checked]="mode() === m[0]" [disabled]="busy()" (click)="mode.set(m[0])">{{ m[1] }}</button>
            }
          </div>
          @if (mode() === 'days') {
            <div class="hmx-seg days" role="group" aria-label="Days">
              @for (d of dayNames; track d; let i = $index) {
                <button type="button" [attr.aria-pressed]="days().has(i + 1)" [disabled]="busy()" (click)="toggleDay(i + 1)">{{ d }}</button>
              }
            </div>
          }
          <div class="when">
            @if (mode() === 'hours') {
              <span class="muted">every</span>
              <input aria-label="Hours" class="mono short" type="number" min="1" [max]="maxHours" step="1" [value]="hours()" [disabled]="busy()" (input)="hours.set($any($event.target).value)" />
              <span class="muted">hours</span>
            } @else {
              <span class="muted">at</span>
              <input aria-label="Time" class="mono short" spellcheck="false" autocomplete="off" placeholder="HH:MM" [value]="at()" [disabled]="busy()" (input)="at.set($any($event.target).value)" />
            }
            @if (next(); as n) {
              <span class="muted next">{{ n }}</span>
            }
          </div>
        </div>
        <span class="lbl">Task</span>
        <textarea aria-label="Task" class="big" [value]="description()" [disabled]="busy()" (input)="description.set($any($event.target).value)"></textarea>
        <span class="lbl">Done when</span>
        <textarea aria-label="Done when" rows="1" [value]="acceptance()" [disabled]="busy()" (input)="acceptance.set($any($event.target).value)"></textarea>
        @if (svc.data()?.unattended) {
          <p class="warn">Runs commands without asking and merges by itself (your board settings).</p>
        }
        @if (error(); as e) {
          <p class="err" role="alert">{{ e }}</p>
        }
      </div>
      <div class="df">
        @if (trigger()) {
          <button type="button" class="hmx-gbtn" [disabled]="busy() || dirty()" [title]="dirty() ? 'Save your changes first' : ''" (click)="runNow()">Run now</button>
          <button type="button" class="hmx-gbtn" [disabled]="busy()" (click)="remove()">Delete…</button>
        }
        <span class="sp"></span>
        <button type="button" class="hmx-gbtn" [disabled]="busy()" (click)="closed.emit()">Cancel</button>
        <button type="submit" class="hmx-gbtn primary" [disabled]="busy() || !valid()">Save</button>
      </div>
    </form>
  `,
  styles: `
    :host { z-index: 110; }
    .dlg { width: min(560px, 100%); height: auto; max-height: 100%; overflow: auto; }
    .dh { display: flex; align-items: baseline; gap: 8px; padding: 12px 16px; border-bottom: 1px solid var(--hairline); }
    h2 { margin: 0; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .dh span { color: var(--text-3); }
    .fields { display: grid; grid-template-columns: 84px minmax(0, 1fr); gap: 10px 12px; align-items: start; padding: 12px 16px; }
    .lbl { padding-top: 7px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    input, textarea { box-sizing: border-box; width: 100%; min-height: 32px; padding: 6px 8px; border: 1px solid var(--field-border); border-radius: 6px; background: var(--input-bg); color: var(--text); font: inherit; line-height: 1.45; outline: none; user-select: text; -webkit-user-select: text; }
    input:focus, textarea:focus { border-color: var(--focus-border); box-shadow: 0 0 0 3px var(--focus-ring); }
    textarea { resize: none; field-sizing: content; max-height: 160px; }
    textarea.big { min-height: 84px; }
    .mono { font-family: var(--font-mono); font-size: calc(12px * var(--text-scale, 1)); }
    .short { width: 76px; }
    .whens { display: flex; flex-direction: column; align-items: flex-start; gap: 8px; }
    .days > button { min-width: 0; }
    .when { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; }
    .muted { color: var(--text-3); }
    .next { font-size: calc(12px * var(--text-scale, 1)); }
    .warn, .err { grid-column: 2; margin: 0; font-size: calc(12px * var(--text-scale, 1)); }
    .warn { color: var(--st-needs-you); }
    .err { color: var(--danger); overflow-wrap: anywhere; }
    .df { display: flex; align-items: center; gap: 6px; padding: 12px 16px; border-top: 1px solid var(--hairline); }
    .df .hmx-gbtn { border-color: transparent; }
    .sp { flex: 1; }
  `,
})
export class ScheduleDialogComponent implements OnInit {
  readonly workspaceId = input.required<string>();
  readonly workspaceName = input<string>('');
  /** The schedule to edit; null to add one. */
  readonly trigger = input<TriggerDto | null>(null);
  readonly closed = output<void>();

  protected readonly svc = inject(SchedulesService);
  private readonly api = inject(HmuxApi);
  private readonly store = inject(WorkspaceStore);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef);

  protected readonly modes = MODES;
  protected readonly dayNames = DAY_NAMES;
  protected readonly maxHours = MAX_HOURS;
  protected readonly name = signal('');
  protected readonly mode = signal<Mode>('daily');
  protected readonly hours = signal('6');
  protected readonly at = signal('02:00');
  protected readonly days = signal<ReadonlySet<number>>(new Set());
  protected readonly description = signal('');
  protected readonly acceptance = signal('');
  protected readonly busy = signal(false);
  protected readonly error = signal('');
  /** When the schedule as typed would first run, from the host. */
  private readonly preview = signal<number | null>(null);
  private previewSeq = 0;
  /** A click counts as the backdrop's only if the press began there. */
  private pressedBackdrop = false;

  /** The schedule as typed; null while it is not one. */
  private readonly schedule = computed<ScheduleDto | null>(() => {
    const mode = this.mode();
    if (mode === 'hours') {
      const n = Number(this.hours());
      return /^\d+$/.test(this.hours()) && n >= 1 && n <= MAX_HOURS ? { every: 'hours', n } : null;
    }
    const at = this.at().trim();
    const days = mode === 'daily' ? ALL_DAYS : mode === 'weekdays' ? WEEKDAYS : [...this.days()].sort((a, b) => a - b);
    return /^([01]?\d|2[0-3]):[0-5]\d$/.test(at) && days.length ? { every: 'days', days, at: at.padStart(5, '0') } : null;
  });
  private readonly changed = computed(() => {
    const t = this.trigger();
    return !t || JSON.stringify(this.schedule()) !== JSON.stringify(normal(t.schedule));
  });
  protected readonly valid = computed(() => !!this.name().trim() && !!this.schedule());
  protected readonly dirty = computed(() => {
    const t = this.trigger();
    return !!t && (this.changed() || this.name().trim() !== t.name || this.description() !== t.description || this.acceptance() !== t.acceptance);
  });

  protected readonly next = computed(() => {
    const t = this.trigger();
    // A schedule that is off has no next run; an untouched one keeps the one it has.
    if ((t && !t.enabled) || !this.schedule()) return '';
    const ms = this.changed() ? this.preview() : t!.nextRunMs;
    if (ms === null) return '';
    const when = whenText(ms, Date.now(), this.svc.data()?.timeZone ?? null).replace(/^(Today|Tomorrow)/, (w) => w.toLowerCase());
    const remote = !!this.store.workspaces().find((w) => w.id === this.workspaceId())?.connectionId;
    // A server whose zone has no name: the time above is in this machine's zone, so claim neither.
    if (remote && !this.svc.data()?.timeZone) return `Next: ${when}`;
    return `Next: ${when}, ${remote ? 'the server’s time' : 'this Mac’s time'}`;
  });

  constructor() {
    afterNextRender(() => this.focusName());
    effect((onCleanup) => {
      const schedule = this.schedule();
      // Drops whatever is still on its way for the schedule before this one.
      const seq = ++this.previewSeq;
      this.preview.set(null);
      if (!schedule || !this.changed()) return;
      const timer = setTimeout(async () => {
        const ms = await this.api.triggerPreview(this.workspaceId(), schedule).catch(() => null);
        if (seq === this.previewSeq) this.preview.set(ms);
      }, PREVIEW_DELAY);
      onCleanup(() => clearTimeout(timer));
    });
  }

  ngOnInit(): void {
    // Board settings may have changed since the list was fetched.
    void this.svc.refetch();
    const t = this.trigger();
    if (!t) return;
    this.name.set(t.name);
    this.description.set(t.description);
    this.acceptance.set(t.acceptance);
    const s = normal(t.schedule);
    if (s.every === 'hours') {
      this.mode.set('hours');
      this.hours.set(String(s.n));
      return;
    }
    this.at.set(s.at);
    const days = s.days.join();
    this.mode.set(days === ALL_DAYS.join() ? 'daily' : days === WEEKDAYS.join() ? 'weekdays' : 'days');
    if (this.mode() === 'days') this.days.set(new Set(s.days));
  }

  protected toggleDay(day: number): void {
    this.days.update((s) => {
      const next = new Set(s);
      if (!next.delete(day)) next.add(day);
      return next;
    });
  }

  protected async save(): Promise<void> {
    const schedule = this.schedule();
    if (!schedule || !this.valid()) return;
    await this.run(() => {
      const t = this.trigger();
      const input: TriggerInput = {
        name: this.name().trim(),
        schedule,
        description: this.description(),
        acceptance: this.acceptance(),
        // Another window may have switched it since the form opened.
        enabled: t ? (this.svc.data()?.triggers.find((x) => x.id === t.id)?.enabled ?? t.enabled) : true,
      };
      return t ? this.api.triggerUpdate(this.workspaceId(), t.id, input) : this.api.triggerCreate(this.workspaceId(), input);
    });
  }

  protected async runNow(): Promise<void> {
    const t = this.trigger();
    if (t && !this.dirty()) await this.run(() => this.api.triggerRunNow(this.workspaceId(), t.id));
  }

  protected async remove(): Promise<void> {
    const t = this.trigger();
    if (!t) return;
    await this.run(async () => {
      if (!(await this.api.confirmAction(`Delete the schedule “${t.name}”? Its tickets stay.`, 'Delete'))) return false;
      return this.api.triggerDelete(this.workspaceId(), t.id);
    });
  }

  /** One command at a time; close when it worked, unless it answers `false`. */
  private async run(command: () => Promise<unknown>): Promise<void> {
    if (this.busy()) return;
    this.busy.set(true);
    this.error.set('');
    try {
      if ((await command()) !== false) {
        void this.svc.refetch();
        this.closed.emit();
        return;
      }
    } catch (e) {
      this.error.set(e instanceof Error ? e.message : String(e));
    }
    this.busy.set(false);
    // Disabling the pressed button dropped the focus: bring it back inside.
    setTimeout(() => {
      if (!this.el.nativeElement.contains(document.activeElement)) this.focusName();
    });
  }

  private focusName(): void {
    this.el.nativeElement.querySelector<HTMLInputElement>('input')?.focus({ preventScroll: true });
  }

  protected onPress(e: MouseEvent): void {
    this.pressedBackdrop = e.target === this.el.nativeElement;
  }

  protected onBackdrop(e: MouseEvent): void {
    if (this.pressedBackdrop && e.target === this.el.nativeElement && !this.busy()) this.closed.emit();
  }

  protected onEsc(e: Event): void {
    // Something above the form took this Esc.
    if (e.defaultPrevented) return;
    e.preventDefault();
    if (!this.busy()) this.closed.emit();
  }

  protected onTab(e: KeyboardEvent): void {
    if (e.key !== 'Tab') return;
    const items = Array.from(this.el.nativeElement.querySelectorAll<HTMLElement>(FOCUSABLE));
    if (!items.length) return;
    const first = items[0];
    const last = items[items.length - 1];
    const inside = items.includes(document.activeElement as HTMLElement);
    if (e.shiftKey && (!inside || document.activeElement === first)) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    }
  }
}
