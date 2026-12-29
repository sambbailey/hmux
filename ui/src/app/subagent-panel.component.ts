import {
  ChangeDetectionStrategy,
  Component,
  DestroyRef,
  OnInit,
  ElementRef,
  afterRenderEffect,
  computed,
  inject,
  input,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { atWork } from './subagent-chips';
import { HmuxApi, SubagentDto, TranscriptBlock } from './api.service';
import { TranscriptBlocksComponent } from './transcript-blocks.component';
import { EMPTY_TOTALS, Totals, VERBS, addStats, formatElapsed, statusLine, stuckFor } from './transcript-status';
import { GroupItem, buildView } from './transcript-view';

/** Blocks kept besides the pinned prompt (the oldest are dropped). */
const KEEP = 1000;
/** Poll period while the panel is open. */
const POLL_MS = 500;
/** A running subagent whose transcript has not moved for this long looks stuck. */
const STUCK_MS = 30_000;
/** How long one spinner verb stays up. */
const VERB_MS = 4000;

/**
 * Live view of a background subagent's transcript: the prompt, tool calls
 * grouped like Claude Code's own view, a status line and a stuck hint. There
 * is no input: a subagent can only be steered through its lead, so "Message
 * via lead" just hands the owner back to the lead's prompt.
 */
@Component({
  selector: 'hmx-subagent-panel',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [TranscriptBlocksComponent],
  template: `
    <header class="head">
      <span class="title">From main · {{ sub().label || sub().agentType }}</span>
      <span class="meta">{{ sub().agentType }} · {{ atWork(sub()) ? 'running' : 'finished' }} · read-only</span>
      <span class="spacer"></span>
      <button type="button" class="msg-lead" (click)="messageLead.emit()">Message via lead</button>
      @if (closable()) {
        <button type="button" class="close-panel" aria-label="Close" (click)="closed.emit()">✕</button>
      }
    </header>
    @if (note(); as n) {
      <div class="note">{{ n }}</div>
    }
    <div #scroller class="body" tabindex="0" aria-label="Subagent transcript" aria-live="off">
      @if (!loaded()) {
        <div class="loading" role="status">Loading transcript…</div>
      }
      <hmx-transcript-blocks [items]="items()" [hiddenCount]="hidden()" [running]="atWork(sub())" />
    </div>
    <footer class="foot">
      @if (runningTool(); as r) {
        <span class="running-tool">{{ r.name }} running for {{ elapsed(now() - r.since) }}</span>
      } @else if (stuck(); as s) {
        <span class="stuck">no activity for {{ elapsed(s) }}</span>
      }
      @if (status(); as st) {
        <span class="status">{{ st }}</span>
      }
    </footer>
  `,
  styles: `
    :host { display: flex; flex-direction: column; flex: 1; min-width: 0; min-height: 0; background: var(--pane-bg); }
    .head { flex: none; display: flex; align-items: center; gap: 10px; min-height: 40px; padding: 0 14px; border-bottom: 1px solid var(--hairline); font-size: calc(12.5px * var(--text-scale, 1)); }
    .title { font-weight: 600; color: var(--text); }
    .meta { color: var(--text-3); }
    .title, .meta { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .meta { flex: 0 1000 auto; }
    .msg-lead { flex: none; }
    .spacer { flex: 1; }
    button { font: inherit; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); background: transparent; border: 1px solid var(--border); border-radius: 6px; padding: 3px 10px; cursor: default; }
    button:hover { color: var(--text); border-color: var(--field-border); }
    .close-panel { border: 0; padding: 3px 8px; }
    .note { flex: none; padding: 8px 14px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .body { flex: 1; min-height: 0; overflow-y: auto; padding: 8px 14px 14px; outline: none; }
    .foot { flex: none; display: flex; align-items: center; gap: 14px; min-height: 28px; padding: 0 14px; border-top: 1px solid var(--hairline); font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); font-family: ui-monospace, 'SF Mono', Menlo, monospace; }
    .foot:empty { display: none; }
    .stuck, .running-tool { color: var(--tool-run); }
    .loading { padding: 14px 0; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
  `,
})
export class SubagentPanelComponent implements OnInit {
  readonly agentId = input.required<string>();
  readonly sub = input.required<SubagentDto>();
  /** False where it sits in a panel with its own way back. */
  readonly closable = input(true);
  readonly closed = output<void>();
  readonly messageLead = output<void>();

  protected readonly blocks = signal<TranscriptBlock[]>([]);
  protected readonly hidden = signal(0);
  protected readonly totals = signal<Totals>(EMPTY_TOTALS);
  protected readonly now = signal(Date.now());
  protected readonly note = signal<string | null>(null);
  /** False until the first read has come back (success or failure). */
  protected readonly loaded = signal(false);

  protected readonly items = computed(() => buildView(this.blocks()));
  protected readonly status = computed(() =>
    statusLine(this.totals(), atWork(this.sub()), this.now(), VERBS[Math.floor(this.now() / VERB_MS) % VERBS.length]),
  );
  /** The call in flight in the last group of a running subagent: busy, not stuck. */
  protected readonly runningTool = computed(() => {
    if (!atWork(this.sub())) return null;
    const last = [...this.items()].reverse().find((i): i is GroupItem => i.type === 'group');
    const call = last?.active ? last.calls.filter((c) => !c.result && c.startedMs !== null).at(-1) : undefined;
    return call ? { name: call.name, since: call.startedMs! } : null;
  });
  protected readonly atWork = atWork;
  protected readonly stuck = computed(() => stuckFor(this.totals(), atWork(this.sub()), this.now(), STUCK_MS));
  protected readonly elapsed = formatElapsed;

  private readonly api = inject(HmuxApi);
  private readonly scroller = viewChild<ElementRef<HTMLElement>>('scroller');
  private offset = 0;
  private busy = false;
  private stick = true;

  private readonly destroyRef = inject(DestroyRef);

  ngOnInit(): void {
    void this.poll();
    const timer = setInterval(() => void this.poll(), POLL_MS);
    this.destroyRef.onDestroy(() => clearInterval(timer));
  }

  constructor() {
    afterRenderEffect(() => {
      this.items();
      const el = this.scroller()?.nativeElement;
      if (el && this.stick) el.scrollTop = el.scrollHeight;
    });
  }

  /** Append blocks, keeping the pinned prompt plus the latest KEEP. */
  private append(more: TranscriptBlock[]): void {
    const all = [...this.blocks(), ...more];
    const pinned = all[0]?.kind === 'prompt' ? [all[0]] : [];
    let rest = pinned.length ? all.slice(1) : all;
    if (rest.length > KEEP) {
      this.hidden.update((h) => h + rest.length - KEEP);
      rest = rest.slice(-KEEP);
    }
    this.blocks.set([...pinned, ...rest]);
  }

  private async poll(): Promise<void> {
    if (this.busy) return;
    this.busy = true;
    try {
      const el = this.scroller()?.nativeElement;
      if (el) this.stick = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
      const c = await this.api.subagentTranscript(this.agentId(), this.sub().id, this.offset);
      this.note.set(null);
      this.offset = c.offset;
      this.now.set(Date.now());
      this.totals.update((t) => addStats(t, c.stats));
      if (c.blocks.length) this.append(c.blocks);
    } catch (e) {
      this.note.set(typeof e === 'string' ? e : 'Could not read the transcript.');
    } finally {
      this.loaded.set(true);
      this.busy = false;
    }
  }
}
