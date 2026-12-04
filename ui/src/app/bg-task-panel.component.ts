import {
  ChangeDetectionStrategy,
  Component,
  DestroyRef,
  ElementRef,
  OnInit,
  afterRenderEffect,
  computed,
  inject,
  input,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { BgTaskDto, HmuxApi } from './api.service';
import { BgTasks, bgElapsed, bgEndWord, bgLabel } from './bg-tasks';

/** Poll period while the task runs. */
const POLL_MS = 1000;
/** Output kept in view (the start is dropped past this). */
const KEEP_CHARS = 200_000;
/** Colour and cursor escapes: the panel shows plain text. */
// eslint-disable-next-line no-control-regex
const ANSI = /\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07|\r(?!\n)/g;

/** Plain text of a chunk of terminal output. */
export function plainOutput(s: string): string {
  return s.replace(ANSI, '');
}

/**
 * A background task opened from the chat or the status line: its command,
 * state, elapsed time and the latest output from its log, with Stop while it runs.
 */
@Component({
  selector: 'hmx-bg-task-panel',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <header class="head">
      <span class="title">Background · <span class="mono">{{ label() }}</span></span>
      <span class="meta">shell · {{ word() }} · {{ elapsed() }}</span>
      <span class="spacer"></span>
      @if (task().state === 'running' && !task().stopping) {
        <button type="button" class="stop" (click)="stop()">Stop</button>
      }
      <button type="button" class="close-panel" aria-label="Close" (click)="closed.emit()">✕</button>
    </header>
    @if (note(); as n) {
      <div class="note">{{ n }}</div>
    }
    <div #scroller class="body mono" tabindex="0" aria-label="Task output" aria-live="off">
      <div class="cmd"><span class="prompt" aria-hidden="true">$ </span>{{ task().command }}</div>
      @if (task().description; as d) {
        <div class="desc">{{ d }}</div>
      }
      @if (skipped()) {
        <div class="desc">Earlier output left out.</div>
      }
      <pre class="out">{{ text() }}</pre>
      @if (loaded() && !text()) {
        <div class="desc">No output yet.</div>
      }
    </div>
    <footer class="foot mono">
      <span class="state" [attr.data-state]="task().state"><span class="dot" aria-hidden="true"></span>{{ word() }} {{ elapsed() }}</span>
      <span class="spacer"></span>
      <span class="path" [title]="task().outputPath"><bdi>{{ task().outputPath }}</bdi></span>
    </footer>
  `,
  styles: `
    :host { display: flex; flex-direction: column; flex: 1; min-width: 0; min-height: 0; background: var(--pane-bg); }
    .mono { font-family: ui-monospace, 'SF Mono', Menlo, monospace; }
    .head { flex: none; display: flex; align-items: center; gap: 10px; min-height: 40px; padding: 0 14px; border-bottom: 1px solid var(--hairline); font-size: calc(12.5px * var(--text-scale, 1)); }
    .title { font-weight: 600; color: var(--text); min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .title .mono { font-weight: 500; }
    .meta { flex: none; color: var(--text-3); }
    .spacer { flex: 1; }
    button { font: inherit; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); background: transparent; border: 1px solid var(--border); border-radius: 6px; padding: 3px 10px; cursor: default; }
    button:hover { color: var(--text); border-color: var(--field-border); }
    .stop { color: var(--danger); }
    .close-panel { border: 0; padding: 3px 8px; }
    .note { flex: none; padding: 8px 14px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .body { flex: 1; min-height: 0; overflow-y: auto; padding: 12px 14px; outline: none; font-size: calc(12px * var(--text-scale, 1)); line-height: 1.55; color: var(--text-2); }
    .cmd { background: var(--wash-5); border-radius: 6px; padding: 8px 12px; color: var(--text); white-space: pre-wrap; overflow-wrap: anywhere; }
    .prompt { color: var(--text-3); }
    .desc { margin-top: 8px; color: var(--text-3); }
    .out { margin: 10px 0 0; font: inherit; white-space: pre-wrap; overflow-wrap: anywhere; }
    .foot { flex: none; display: flex; align-items: center; gap: 14px; min-height: 28px; padding: 0 14px; border-top: 1px solid var(--hairline); font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .state { display: inline-flex; align-items: center; gap: 6px; flex: none; font-variant-numeric: tabular-nums; }
    .dot { width: 6px; height: 6px; border-radius: 50%; background: var(--text-3); }
    .state[data-state='running'] .dot { background: var(--st-running); animation: mate-pulse 1.8s ease-in-out infinite; }
    .state[data-state='done'] .dot { background: var(--st-done); }
    .state[data-state='failed'] .dot { background: var(--st-stopped); }
    .path { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; direction: rtl; text-align: left; }
    @media (prefers-reduced-motion: reduce) { .state .dot { animation: none !important; } }
  `,
})
export class BgTaskPanelComponent implements OnInit {
  readonly agentId = input.required<string>();
  readonly task = input.required<BgTaskDto>();
  readonly closed = output<void>();

  protected readonly text = signal('');
  protected readonly skipped = signal(false);
  protected readonly note = signal<string | null>(null);
  protected readonly loaded = signal(false);
  private readonly store = inject(BgTasks);
  protected readonly label = computed(() => bgLabel(this.task()));
  protected readonly word = computed(() => bgEndWord(this.task()));
  protected readonly elapsed = computed(() => bgElapsed(this.task(), this.store.now()));

  private readonly api = inject(HmuxApi);
  private readonly destroyRef = inject(DestroyRef);
  private readonly scroller = viewChild<ElementRef<HTMLElement>>('scroller');
  private offset = 0;
  private busy = false;
  private stick = true;
  /** Reads after the task ended: one more, to catch its last lines. */
  private finalRead = false;

  constructor() {
    afterRenderEffect(() => {
      this.text();
      const el = this.scroller()?.nativeElement;
      if (el && this.stick) el.scrollTop = el.scrollHeight;
    });
  }

  ngOnInit(): void {
    void this.poll();
    const timer = setInterval(() => void this.poll(), POLL_MS);
    this.destroyRef.onDestroy(() => clearInterval(timer));
  }

  protected stop(): void {
    this.store.stop(this.agentId(), this.task().id).catch((e: unknown) => this.note.set(typeof e === 'string' ? e : 'Could not stop the task.'));
  }

  private async poll(): Promise<void> {
    if (this.busy) return;
    if (this.task().state !== 'running') {
      if (this.finalRead && this.loaded()) return;
      this.finalRead = true;
    }
    this.busy = true;
    try {
      const el = this.scroller()?.nativeElement;
      if (el) this.stick = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
      const c = await this.api.acpBgTaskOutput(this.agentId(), this.task().id, this.offset);
      this.note.set(null);
      if (this.offset === 0 && c.skipped) this.skipped.set(true);
      this.offset = c.offset;
      if (c.text) {
        const all = this.text() + plainOutput(c.text);
        if (all.length > KEEP_CHARS) this.skipped.set(true);
        this.text.set(all.length > KEEP_CHARS ? all.slice(all.length - KEEP_CHARS) : all);
      }
    } catch (e) {
      this.note.set(typeof e === 'string' ? e : 'Could not read the output.');
    } finally {
      this.loaded.set(true);
      this.busy = false;
    }
  }
}
