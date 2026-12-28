import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, afterRenderEffect, computed, effect, inject, input, signal, untracked, viewChild } from '@angular/core';
import { ChatBlock, HmuxApi } from './api.service';
import { TranscriptBlocksComponent } from './transcript-blocks.component';
import { buildView } from './transcript-view';

/**
 * A subagent's work, laid over its lead's chat. It only reads what hmux
 * already holds: a chat pane would resume a stopped subagent and count as
 * looking at it, which keeps its process up.
 */
@Component({
  selector: 'hmx-subagent-peek',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [TranscriptBlocksComponent],
  template: `
    <div class="who">{{ name() }}</div>
    <div #scroller class="scroll" tabindex="-1" [attr.aria-label]="'Work of ' + name()" (scroll)="onScroll()" (wheel)="onWheel($event)">
      @if (items().length) {
        <hmx-transcript-blocks [items]="items()" [running]="running()" />
      } @else if (loaded()) {
        <div class="none">Nothing to show yet.</div>
      }
    </div>
  `,
  styles: `
    :host { position: absolute; inset: 0; z-index: 1; display: flex; flex-direction: column; background: var(--pane-bg); }
    .who { flex: none; padding: 6px 0; text-align: center; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    /* Like the lead's chat (.body): room for the scrollbar from the start, so the column doesn't jump once the work is long enough to scroll. */
    .scroll { flex: 1; min-height: 0; overflow-y: auto; overflow-x: hidden; scrollbar-gutter: stable; padding-bottom: 28px; outline: none; display: flex; flex-direction: column; align-items: center; }
    hmx-transcript-blocks { width: 100%; max-width: min(100%, 1600px); box-sizing: border-box; font-size: calc(12.5px * var(--text-scale, 1)); line-height: 1.5; }
    .none { padding: 14px 0; color: var(--text-3); }
  `,
})
export class SubagentPeekComponent {
  readonly agentId = input.required<string>();
  readonly name = input.required<string>();
  readonly running = input(false);

  private readonly api = inject(HmuxApi);
  private readonly blocks = signal<ChatBlock[]>([]);
  protected readonly items = computed(() => buildView(this.blocks()));
  protected readonly loaded = signal(false);
  private readonly scroller = viewChild<ElementRef<HTMLElement>>('scroller');
  private stick = true;
  /** Counts changes of subagent (and the end): a reply from before is dropped. */
  private turn = 0;
  private fetching = false;
  private pendingFrom: number | null = null;

  constructor() {
    const un = this.api.onAcpBlocks((e) => {
      if (e.agentId === this.agentId()) void this.fetch(e.from);
    });
    inject(DestroyRef).onDestroy(() => {
      this.turn++;
      void un.then((off) => off()).catch(() => {});
    });
    effect(() => {
      this.agentId();
      untracked(() => {
        this.turn++;
        this.fetching = false;
        this.pendingFrom = null;
        this.stick = true;
        this.blocks.set([]);
        this.loaded.set(false);
        void this.fetch(0);
      });
    });
    afterRenderEffect(() => {
      this.items();
      const el = this.scroller()?.nativeElement;
      if (el && this.stick) el.scrollTop = el.scrollHeight;
    });
  }

  protected onScroll(): void {
    const el = this.scroller()?.nativeElement;
    if (el) this.stick = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
  }

  protected onWheel(e: WheelEvent): void {
    if (e.deltaY < 0) this.stick = false;
  }

  /** Fetch blocks from `from` and replace the tail; one at a time, the earliest asked for next. */
  private async fetch(from: number): Promise<void> {
    if (this.fetching) {
      this.pendingFrom = Math.min(this.pendingFrom ?? from, from);
      return;
    }
    this.fetching = true;
    const turn = this.turn;
    try {
      const start = Math.min(from, this.blocks().length);
      const page = await this.api.acpBlocks(this.agentId(), start);
      if (turn !== this.turn) return;
      this.blocks.update((b) => [...b.slice(0, start), ...page.blocks]);
    } catch {
      // The next event fetches again.
    } finally {
      if (turn === this.turn) {
        this.loaded.set(true);
        this.fetching = false;
        const next = this.pendingFrom;
        this.pendingFrom = null;
        if (next !== null) void this.fetch(next);
      }
    }
  }
}
