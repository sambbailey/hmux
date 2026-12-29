import { afterRenderEffect, ChangeDetectionStrategy, Component, computed, DestroyRef, ElementRef, inject, input, output, signal, untracked } from '@angular/core';
import { ActivityRow, HmuxApi, SubagentDto } from './api.service';
import { BurnerPopup, PopupSpot } from './burner-popup';
import type { Burner, BurnerState } from './burners';
import { formatDuration } from './elapsed';

const POLL_MS = 1_000;
/** Kept clear of the window's edges, and between the tab and the list. */
const GAP = 8;

interface Item {
  id: string;
  name: string;
  state: BurnerState | 'finished';
  action: string;
  time: string;
}

/** A lead's subagents, what needs a look first; a click opens one's work. */
@Component({
  selector: 'hmx-burner-list',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    class: 'hmx-pop',
    role: 'group',
    'aria-label': 'Agents',
    '[style.left.px]': 'at().left',
    '[style.top.px]': 'at().top',
    '(pointerenter)': 'popup.keep()',
    '(pointerleave)': 'popup.leave()',
    '(keydown)': 'move($event)',
    '(focusin)': 'focused = $any($event.target).dataset.sub',
  },
  template: `
    @for (g of groups(); track g.title) {
      <div class="head">{{ g.label }}</div>
      @for (i of g.items; track i.id) {
        <button type="button" [attr.data-sub]="i.id" (click)="picked.emit(i.id)">
          <span class="slot" aria-hidden="true">
            @if (i.state === 'finished') {
              <span class="ok">✓</span>
            } @else {
              <span class="hmx-heat" [attr.data-heat]="i.state"></span>
            }
          </span>
          <span class="nm">{{ i.name }}</span>
          <span class="act mono">{{ i.action }}</span>
          <span class="time mono" [class.quiet]="i.state === 'quiet'">{{ i.time }}</span>
        </button>
      }
    }
  `,
  styles: `
    :host { position: fixed; width: 400px; max-width: calc(100vw - 16px); max-height: calc(100vh - 16px); padding: 6px; overflow: hidden auto; }
    .head { padding: 10px 10px 4px; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .head:first-child { padding-top: 6px; }
    button {
      display: flex; align-items: center; gap: 10px; width: 100%; height: 28px; padding: 0 10px; border: 0; border-radius: 6px;
      background: none; color: var(--text-2); font: inherit; text-align: left; white-space: nowrap; cursor: default;
    }
    button:hover, button:focus-visible { background: var(--row-active); color: var(--text); outline: none; }
    .slot { flex: none; width: 7px; display: grid; place-items: center; }
    .ok { color: var(--st-done); font-size: calc(11px * var(--text-scale, 1)); }
    .nm { flex: none; width: 150px; overflow: hidden; text-overflow: ellipsis; }
    .act { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    .time { flex: none; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); font-variant-numeric: tabular-nums; }
    .time.quiet { color: var(--st-needs-you); }
  `,
})
export class BurnerListComponent {
  readonly leadId = input.required<string>();
  readonly burners = input.required<Burner[]>();
  readonly finished = input<SubagentDto[]>([]);
  readonly picked = output<string>();

  protected readonly popup = inject(BurnerPopup);
  private readonly api = inject(HmuxApi);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  private readonly rows = signal<ReadonlyMap<string, ActivityRow>>(new Map());
  protected readonly at = signal({ left: 0, top: 0 }, { equal: (a, b) => a.left === b.left && a.top === b.top });

  protected readonly groups = computed(() => {
    const rows = this.rows();
    const all = this.burners().map((b): Item => {
      const r = rows.get(b.id);
      const silent = r ? formatDuration(r.silentMs) : '';
      const time = b.state === 'needs_you' || b.state === 'limited' ? '' : b.state === 'quiet' ? `quiet ${silent}`.trim() : silent;
      return { id: b.id, name: b.name, state: b.state, action: r?.lastAction ?? '', time };
    });
    const over = this.finished().map((s): Item => ({
      id: s.id, name: s.label || s.agentType, state: 'finished', action: s.lastMessage?.split('\n')[0] ?? '', time: '',
    }));
    const group = (title: string, items: Item[], count = false) => ({ title, label: count ? `${title} · ${items.length}` : title, items });
    const of = (s: BurnerState) => all.filter((i) => i.state === s);
    return [
      group('Needs you', of('needs_you')),
      group('Gone quiet', of('quiet')),
      group('Active', of('active'), true),
      group('Slow', of('slow'), true),
      group('Waiting for limit', of('limited'), true),
      group('Finished', over),
    ].filter((g) => g.items.length);
  });

  constructor() {
    const poll = setInterval(() => void this.refresh(), POLL_MS);
    inject(DestroyRef).onDestroy(() => clearInterval(poll));
    // Beside (or under) the tab, moved to stay inside the window.
    let entered: PopupSpot | null = null;
    afterRenderEffect(() => {
      const spot = this.popup.shown();
      this.groups();
      if (!spot) return;
      const t = spot.tab.getBoundingClientRect();
      const me = this.el.getBoundingClientRect();
      const side = !!spot.tab.closest('.agent-side, hmx-side-tab');
      const left = side ? t.right + GAP : t.left;
      const top = side ? t.top : t.bottom + GAP;
      const inside = (v: number, size: number, room: number) => Math.max(GAP, Math.min(v, room - size - GAP));
      this.at.set({ left: inside(left, me.width, window.innerWidth), top: inside(top, me.height, window.innerHeight) });
      if (spot.keyboard && spot !== entered) this.el.querySelector('button')?.focus();
      entered = spot;
    });
    // A row that changes group is drawn anew, and one that finished is gone: the keyboard stays in the list.
    afterRenderEffect(() => {
      this.groups();
      if (!this.focused || document.activeElement !== document.body) return;
      const all = Array.from(this.el.querySelectorAll('button'));
      (all.find((b) => b.dataset['sub'] === this.focused) ?? all[0])?.focus();
    });
    afterRenderEffect(() => {
      this.leadId();
      untracked(() => {
        this.rows.set(new Map());
        void this.refresh();
      });
    });
  }

  /** The question still out: a slow remote gets one at a time, and a late answer about another lead is dropped. */
  private asking: { lead: string } | null = null;

  private async refresh(): Promise<void> {
    const lead = this.leadId();
    if (this.asking?.lead === lead) return;
    const ask = (this.asking = { lead });
    try {
      const rows = await this.api.agentActivity(lead);
      if (this.asking === ask) this.rows.set(new Map(rows.map((r) => [r.id, r])));
    } catch {
      // An older runtime, or a remote that is away: names and heats still show.
    } finally {
      if (this.asking === ask) this.asking = null;
    }
  }

  /** The row the keyboard is on. */
  protected focused: string | undefined;

  /** ↑ and ↓ go through the rows. */
  protected move(e: KeyboardEvent): void {
    const step = e.key === 'ArrowDown' ? 1 : e.key === 'ArrowUp' ? -1 : 0;
    if (!step) return;
    e.preventDefault();
    const all = Array.from(this.el.querySelectorAll('button'));
    const i = all.indexOf(document.activeElement as HTMLButtonElement);
    all[(i + step + all.length) % all.length]?.focus();
  }
}
