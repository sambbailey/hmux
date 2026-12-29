import { NgTemplateOutlet } from '@angular/common';
import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, afterRenderEffect, computed, effect, inject, input, output, signal, viewChildren } from '@angular/core';
import type { SubName, SubState } from './subagent-names.service';

/** How long the pointer rests on a name before its work shows. */
const HOVER_MS = 120;
/** Between names; must match `gap` below. */
const GAP = 14;
const MORE_W = 34;
/** A longer name is cut with "…"; must match `max-width` of `.sn`. */
const MAX_W = 200;
const WORDS: Record<SubState, string> = { working: 'working', needs_you: 'needs you', done: 'finished', failed: 'stopped' };

/**
 * Which names are drawn, filling from the left; when some are left out,
 * `moreWidth` is kept free for "+N". A `keep` one is always drawn, at the
 * cost of others from the right.
 */
export function fit(widths: number[], room: number, moreWidth: number, keep: boolean[]): boolean[] {
  if (widths.reduce((a, b) => a + b, 0) <= room) return widths.map(() => true);
  let left = room - moreWidth - widths.reduce((sum, w, i) => sum + (keep[i] ? w : 0), 0);
  let full = false;
  return widths.map((w, i) => {
    if (keep[i]) return true;
    if (full || w > left) {
      full = true;
      return false;
    }
    left -= w;
    return true;
  });
}

/** The width a name wants, also while it is drawn shorter. */
export function naturalWidth(button: HTMLElement): number {
  const text = button.querySelector('.t');
  return Math.min(MAX_W, button.offsetWidth + (text ? text.scrollWidth - text.clientWidth : 0));
}

/**
 * A lead's subagents as names in its chat's bottom line. Resting on one (or
 * focusing it) asks to show its work, a click keeps it shown, right-click
 * offers Stop. Names that don't fit go behind "+N".
 */
@Component({
  selector: 'hmx-subagent-names',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [NgTemplateOutlet],
  template: `
    <ng-template #mark let-s>
      @switch (s.state) {
        @case ('done') {
          <svg class="ok" width="9" height="9" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12.5 10 17 19 7"></path></svg>
        }
        @case ('needs_you') {
          <span class="bang" aria-hidden="true">!</span>
        }
        @default {
          <span class="dot" [class.failed]="s.state === 'failed'" aria-hidden="true"></span>
        }
      }
    </ng-template>
    @for (s of names(); track s.id) {
      <button
        #name
        type="button"
        class="sn"
        [class.out]="out().has(s.id)"
        [class.on]="shown() === s.id"
        [attr.data-state]="s.state"
        [attr.aria-label]="s.name + ', ' + word(s)"
        [attr.aria-pressed]="shown() === s.id"
        [title]="s.name"
        (mouseenter)="rest(s.id)"
        (mouseleave)="leave()"
        (focus)="peek.emit(s.id)"
        (blur)="leave()"
        (click)="pin.emit(s.id)"
        (contextmenu)="openMenu($event, s)"
      >
        <ng-container *ngTemplateOutlet="mark; context: { $implicit: s }" />
        <span class="t">{{ s.name }}</span>
      </button>
    }
    @if (hiddenNames().length) {
      <button type="button" class="sn-more" aria-haspopup="true" [attr.aria-expanded]="moreOpen()" [attr.aria-label]="hiddenNames().length + ' more subagents'" (click)="moreOpen.set(!moreOpen())">+{{ hiddenNames().length }}</button>
    }
    @if (moreOpen() && hiddenNames().length) {
      <div class="hmx-pop up sn-pop">
        @for (s of hiddenNames(); track s.id) {
          <button
            type="button"
            [attr.aria-label]="s.name + ', ' + word(s)"
            (mouseenter)="rest(s.id)"
            (mouseleave)="leave()"
            (focus)="peek.emit(s.id)"
            (blur)="leave()"
            (click)="pick(s.id)"
            (contextmenu)="openMenu($event, s)"
          >
            <ng-container *ngTemplateOutlet="mark; context: { $implicit: s }" />
            <span class="t">{{ s.name }}</span>
          </button>
        }
      </div>
    }
    @if (menu(); as m) {
      <div class="hmx-pop up sn-menu" role="menu" [style.left.px]="m.left">
        <button type="button" role="menuitem" (click)="stopIt(m.id)">Stop</button>
      </div>
    }
  `,
  styles: `
    :host { position: relative; flex: 1 1 0; min-width: 0; display: flex; align-items: center; gap: 14px; }
    button { font: inherit; border: 0; background: none; cursor: default; }
    /* Names shorten only when even the always-drawn ones have no room. */
    .sn { flex: 0 1 auto; min-width: 28px; display: flex; align-items: center; gap: 6px; max-width: 200px; padding: 2px 0; color: var(--text-3); transition: color 120ms var(--ease); }
    .sn:hover, .sn:focus-visible, .sn.on { color: var(--text); }
    .sn:focus-visible, .sn-more:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; border-radius: 3px; }
    /* Left out, but still laid out so it can be measured. */
    /* Leftwards from the end: unseen names must not widen the line. */
    .sn.out { position: absolute; right: 0; top: 0; width: max-content; visibility: hidden; }
    .t { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .dot { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-running); animation: sn-pulse 1.8s ease-in-out infinite; }
    .dot.failed { background: var(--st-stopped); animation: none; }
    .ok { flex: none; color: var(--st-done); }
    .bang { flex: none; width: 6px; text-align: center; font-weight: 700; color: var(--st-needs-you); }
    .sn-more { flex: none; padding: 2px 0; color: var(--text-3); }
    .sn-more:hover, .sn-more[aria-expanded='true'] { color: var(--text); }
    .sn-pop, .sn-menu { position: absolute; bottom: calc(100% + 6px); padding: 4px; display: flex; flex-direction: column; font-family: var(--font-sans); }
    .sn-pop { right: 0; min-width: 160px; max-width: 280px; max-height: 240px; overflow: auto; }
    .sn-menu { min-width: 100px; }
    .sn-pop button, .sn-menu button { display: flex; align-items: center; gap: 8px; padding: 6px 10px; border-radius: 6px; color: var(--text-2); text-align: left; }
    .sn-pop button:hover, .sn-menu button:hover, .sn-pop button:focus-visible, .sn-menu button:focus-visible { background: var(--hover); color: var(--text); outline: none; }
    @keyframes sn-pulse { 50% { opacity: 0.35; } }
    @media (prefers-reduced-motion: reduce) { .dot { animation: none; } }
  `,
})
export class SubagentNamesComponent {
  readonly names = input.required<SubName[]>();
  /** The one whose work is kept on screen. */
  readonly shown = input<string | null>(null);
  /** Show this one's work while the pointer or focus is on it; null: no longer. */
  readonly peek = output<string | null>();
  readonly pin = output<string>();
  readonly stop = output<string>();

  /** Names with no room, behind "+N". */
  protected readonly out = signal<ReadonlySet<string>>(new Set());
  protected readonly hiddenNames = computed(() => this.names().filter((s) => this.out().has(s.id)));
  protected readonly moreOpen = signal(false);
  protected readonly menu = signal<{ id: string; left: number } | null>(null);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  private readonly buttons = viewChildren<ElementRef<HTMLElement>>('name');
  /** The room changed: measure again. */
  private readonly resized = signal(0);
  private hoverTimer: ReturnType<typeof setTimeout> | undefined;

  constructor() {
    afterRenderEffect(() => {
      this.names();
      this.shown();
      this.resized();
      this.measure();
    });
    const destroyRef = inject(DestroyRef);
    if (typeof ResizeObserver !== 'undefined') {
      const o = new ResizeObserver(() => this.resized.update((n) => n + 1));
      o.observe(this.host);
      destroyRef.onDestroy(() => o.disconnect());
    }
    destroyRef.onDestroy(() => clearTimeout(this.hoverTimer));
    // An open list or menu takes the next Esc (before the pane, where it stops Claude) and closes on a click elsewhere.
    effect((onCleanup) => {
      if (!this.moreOpen() && !this.menu()) return;
      const key = (e: KeyboardEvent) => {
        if (e.key !== 'Escape') return;
        e.preventDefault();
        e.stopImmediatePropagation();
        this.close();
      };
      const down = (e: Event) => {
        if (!this.host.contains(e.target as Node)) this.close();
      };
      document.addEventListener('keydown', key, true);
      document.addEventListener('pointerdown', down, true);
      onCleanup(() => {
        document.removeEventListener('keydown', key, true);
        document.removeEventListener('pointerdown', down, true);
      });
    });
  }

  protected word(s: SubName): string {
    return WORDS[s.state];
  }

  protected rest(id: string): void {
    clearTimeout(this.hoverTimer);
    this.hoverTimer = setTimeout(() => this.peek.emit(id), HOVER_MS);
  }

  protected leave(): void {
    clearTimeout(this.hoverTimer);
    this.peek.emit(null);
  }

  protected pick(id: string): void {
    this.close();
    this.pin.emit(id);
  }

  protected openMenu(e: MouseEvent, s: SubName): void {
    e.preventDefault();
    if (s.state !== 'working' && s.state !== 'needs_you') return;
    const left = (e.currentTarget as HTMLElement).getBoundingClientRect().left - this.host.getBoundingClientRect().left;
    this.menu.set({ id: s.id, left: Math.max(0, Math.min(left, this.host.clientWidth - 100)) });
  }

  protected stopIt(id: string): void {
    this.close();
    this.stop.emit(id);
  }

  private close(): void {
    // A removed row fires no mouseleave.
    if (this.moreOpen()) this.leave();
    this.moreOpen.set(false);
    this.menu.set(null);
  }

  private measure(): void {
    const names = this.names();
    const room = this.host.clientWidth;
    // Not laid out (a hidden pane): keep what was there.
    if (!room) return;
    const widths = this.buttons().map((b) => naturalWidth(b.nativeElement) + GAP);
    const drawn = fit(widths, room + GAP, MORE_W, names.map((s) => s.state === 'needs_you' || s.id === this.shown()));
    const out = names.filter((_, i) => drawn[i] === false).map((s) => s.id);
    const now = this.out();
    if (out.length !== now.size || out.some((id) => !now.has(id))) this.out.set(new Set(out));
    if (!out.length) this.moreOpen.set(false);
  }
}
