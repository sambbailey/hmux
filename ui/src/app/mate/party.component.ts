import { NgTemplateOutlet } from '@angular/common';
import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, afterRenderEffect, computed, effect, inject, input, output, signal } from '@angular/core';
import { naturalWidth } from '../subagent-names.component';
import type { PartyMember } from '../subagent-names.service';
import type { MateDot } from './job';
import { MateIconComponent } from './mate-icon.component';

/** As many characters as stand in the line; the rest go behind "+N". */
const MOST = 8;
/** Between members; must match `gap` below. */
const GAP = 16;
/** A longer name is cut with "…"; must match `max-width` of `.nm`. */
const NAME_W = 120;
const ICON_W = 20;
/** Between a member's character, name and "!". */
const PART_GAP = 6;
const MORE_W = 24;
/** What the subagent names are left when the line is short: their "+N". */
const SUB_MORE_W = 34;
/** Between the parts of the bottom line (chat-pane's `.foot`), and between subagent names. */
const LINE_GAP = 12;
const SUB_GAP = 14;
const WORDS: Record<MateDot, string> = { running: 'working', idle: 'idle', needs_you: 'needs you', stopped: 'stopped' };

/** All the names are drawn, or none. */
export function partyFit(widths: number[], room: number): boolean {
  return widths.reduce((a, b) => a + b, GAP * Math.max(0, widths.length - 1)) <= room;
}

/** The first `most`, in order; one that needs you is never left behind "+N". */
export function partyShown(members: readonly PartyMember[], most = MOST): { shown: PartyMember[]; more: PartyMember[] } {
  const keep = new Set(members.filter((m) => m.dot === 'needs_you'));
  for (const m of members) if (keep.size < most) keep.add(m);
  return { shown: members.filter((m) => keep.has(m)), more: members.filter((m) => !keep.has(m)) };
}

/** How many characters, names gone, leave "+N" inside `room`; `bang` is the width of a "!". */
export function partyMost(members: readonly PartyMember[], bang: number, room: number): number {
  for (let most = MOST; most > 0; most--) {
    const { shown, more } = partyShown(members, most);
    const widths = shown.map((m) => ICON_W + (m.dot === 'needs_you' ? PART_GAP + bang : 0));
    if (more.length) widths.push(MORE_W);
    if (partyFit(widths, room)) return most;
  }
  return 0;
}

/**
 * The team under the lead's message box: each teammate's character with its status dot
 * and name. Too narrow, the names go, all at once, then the line's key hint, then
 * characters, behind "+N". A click opens the teammate.
 */
@Component({
  selector: 'hmx-party',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [MateIconComponent, NgTemplateOutlet],
  template: `
    <ng-template #who let-m>
      <hmx-mate-icon [job]="m.job" [look]="m.look" [dot]="m.dot" />
      <span class="nm">{{ m.name }}</span>
      @if (m.dot === 'needs_you') { <span class="bang" aria-hidden="true">!</span> }
    </ng-template>
    <!-- Those behind "+N" stay laid out, unseen, so they can be measured. -->
    @for (m of first().shown; track m.id) {
      <button type="button" class="mate" [class.out]="hidden().has(m.id)" [class.ask]="m.dot === 'needs_you'" [attr.aria-label]="label(m)" [title]="label(m)" (click)="opened.emit(m.id)">
        <ng-container *ngTemplateOutlet="who; context: { $implicit: m }" />
      </button>
    }
    @if (split().more.length) {
      <button type="button" class="more" aria-haspopup="true" [attr.aria-expanded]="open()" [attr.aria-label]="split().more.length + ' more teammates'" (click)="open.set(!open())">+{{ split().more.length }}</button>
    }
    @if (open() && split().more.length) {
      <div class="hmx-pop up pop">
        @for (m of split().more; track m.id) {
          <button type="button" [attr.aria-label]="label(m)" (click)="pick(m.id)"><ng-container *ngTemplateOutlet="who; context: { $implicit: m }" /></button>
        }
      </div>
    }
  `,
  styles: `
    :host { position: relative; flex: none; display: flex; align-items: center; gap: 16px; font: calc(12px * var(--text-scale, 1)) / 1.5 var(--font-sans); }
    button { font: inherit; border: 0; background: none; padding: 2px 0; color: var(--text-2); cursor: default; display: flex; align-items: center; gap: 6px; }
    button:hover, .ask { color: var(--text); }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; border-radius: 3px; }
    .nm { max-width: 120px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    /* Left out of the line, but still laid out so it can be measured. */
    :host(.bare) > button .nm, :host > .out { position: absolute; left: 0; top: 0; visibility: hidden; }
    .bang { font-weight: 700; color: var(--st-needs-you); }
    .more { color: var(--text-3); }
    .pop { position: absolute; bottom: calc(100% + 6px); left: 0; min-width: 160px; max-height: 240px; overflow: auto; padding: 4px; display: flex; flex-direction: column; }
    .pop button { gap: 8px; padding: 6px 10px; border-radius: 6px; }
    .pop button:hover { background: var(--hover); }
  `,
  host: { '[class.bare]': 'bare()' },
})
export class PartyComponent {
  readonly members = input.required<readonly PartyMember[]>();
  /** The bottom line it stands in, whose other parts leave it its room. */
  readonly line = input<HTMLElement | null>(null);
  /** Changes when those parts do, to measure again. */
  readonly watch = input('');
  readonly opened = output<string>();
  /** The line is too short for its key hint. */
  readonly crowded = output<boolean>();

  private readonly most = signal(MOST);
  protected readonly first = computed(() => partyShown(this.members()));
  protected readonly split = computed(() => partyShown(this.members(), this.most()));
  protected readonly hidden = computed(() => new Set(this.split().more.map((m) => m.id)));
  protected readonly bare = signal(false);
  protected readonly open = signal(false);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  private readonly resized = signal(0);

  constructor() {
    afterRenderEffect(() => {
      this.first();
      this.watch();
      this.resized();
      this.measure();
    });
    const destroyRef = inject(DestroyRef);
    effect((onCleanup) => {
      const line = this.line();
      if (!line || typeof ResizeObserver === 'undefined') return;
      const o = new ResizeObserver(() => this.resized.update((n) => n + 1));
      o.observe(line);
      onCleanup(() => o.disconnect());
    });
    // An open list takes the next Esc (before the pane, where it stops Claude) and closes on a click elsewhere.
    effect((onCleanup) => {
      if (!this.open()) return;
      const key = (e: KeyboardEvent) => {
        if (e.key !== 'Escape') return;
        e.preventDefault();
        e.stopImmediatePropagation();
        this.open.set(false);
      };
      const down = (e: Event) => {
        if (!this.host.contains(e.target as Node)) this.open.set(false);
      };
      document.addEventListener('keydown', key, true);
      document.addEventListener('pointerdown', down, true);
      onCleanup(() => {
        document.removeEventListener('keydown', key, true);
        document.removeEventListener('pointerdown', down, true);
      });
    });
    destroyRef.onDestroy(() => this.open.set(false));
  }

  protected label(m: PartyMember): string {
    return `${m.name}, ${WORDS[m.dot]}`;
  }

  protected pick(id: string): void {
    this.open.set(false);
    this.opened.emit(id);
  }

  private measure(): void {
    const line = this.line();
    // Not laid out (a hidden pane): keep what was there.
    if (!line?.clientWidth) return;
    // All of the first eight, also those now behind "+N": `most` does not change what is measured.
    const buttons = [...this.host.querySelectorAll<HTMLElement>(':scope > .mate')];
    const widths = buttons.map((b) => {
      const name = Math.min(NAME_W, b.querySelector('.nm')!.scrollWidth);
      const bang = b.querySelector<HTMLElement>('.bang')?.offsetWidth;
      return ICON_W + PART_GAP + name + (bang ? PART_GAP + bang : 0);
    });
    const members = this.members();
    if (members.length > buttons.length) widths.push(MORE_W);
    const style = getComputedStyle(line);
    let room = line.clientWidth - (parseFloat(style.paddingLeft) || 0) - (parseFloat(style.paddingRight) || 0);
    let subs = 0;
    let hint = 0;
    for (const part of [...line.children] as HTMLElement[]) {
      if (part === this.host) continue;
      if (part.tagName === 'HMX-SUBAGENT-NAMES') {
        // Subagent names take what is left: count what they want, not what they have.
        subs = [...part.querySelectorAll<HTMLElement>('.sn')].reduce((sum, n) => sum + naturalWidth(n) + SUB_GAP, -SUB_GAP);
      } else if (part.classList.contains('f-hint')) {
        hint = part.offsetWidth;
      } else if (part.offsetWidth > 0) {
        room -= part.offsetWidth + LINE_GAP;
      }
    }
    const taken = (width: number) => (width > 0 ? width + LINE_GAP : 0);
    // Teammate names go first, then the key hint, then characters.
    const named = partyFit(widths, room - taken(subs) - taken(hint));
    let most = MOST;
    let crowded = false;
    if (!named) {
      room -= taken(Math.min(subs, SUB_MORE_W));
      const bang = this.host.querySelector<HTMLElement>('.bang')?.offsetWidth ?? 0;
      crowded = hint > 0 && partyMost(members, bang, room - taken(hint)) < Math.min(MOST, members.length);
      most = partyMost(members, bang, crowded ? room : room - taken(hint));
    }
    this.bare.set(!named);
    this.most.set(most);
    this.crowded.emit(crowded);
  }
}
