import {
  ChangeDetectionStrategy,
  Component,
  DestroyRef,
  OnInit,
  ElementRef,
  afterRenderEffect,
  inject,
  input,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { HmuxApi, SubagentDto } from './api.service';

interface Row {
  kind: string;
  text: string;
}

/** Most rows kept in memory (oldest dropped). */
const KEEP = 1000;

/**
 * Read-only live view of a background subagent's transcript. There is no
 * input: a subagent can only be steered through its lead, so "Message via
 * lead" just hands the owner back to the lead's prompt.
 */
@Component({
  selector: 'hmx-subagent-panel',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <header class="head">
      <span class="title">{{ sub().label || sub().agentType }}</span>
      <span class="meta">{{ sub().agentType }} · {{ sub().running ? 'running' : 'finished' }} · read-only</span>
      <span class="spacer"></span>
      <button type="button" class="msg-lead" (click)="messageLead.emit()">Message via lead</button>
      <button type="button" class="close-panel" aria-label="Close" (click)="closed.emit()">✕</button>
    </header>
    @if (note(); as n) {
      <div class="note">{{ n }}</div>
    }
    <div #scroller class="rows" tabindex="0" aria-label="Subagent transcript" aria-live="off">
      @for (r of rows(); track $index) {
        <div class="row" [attr.data-kind]="r.kind">
          <span class="kind">{{ label(r.kind) }}</span>
          <span class="text">{{ r.text }}</span>
        </div>
      }
    </div>
  `,
  styles: `
    :host { display: flex; flex-direction: column; flex: 1; min-height: 0; background: var(--pane-bg); }
    .head { flex: none; display: flex; align-items: center; gap: 10px; height: 40px; padding: 0 14px; border-bottom: 1px solid var(--hairline); font-size: 12.5px; }
    .title { font-weight: 600; color: var(--text); }
    .meta { color: var(--text-3); }
    .spacer { flex: 1; }
    button { font: inherit; font-size: 12px; color: var(--text-2); background: transparent; border: 1px solid var(--border); border-radius: 6px; padding: 3px 10px; cursor: default; }
    button:hover { color: var(--text); border-color: var(--field-border); }
    .close-panel { border: 0; padding: 3px 8px; }
    .note { flex: none; padding: 8px 14px; font-size: 12px; color: var(--text-3); }
    .rows { flex: 1; min-height: 0; overflow-y: auto; padding: 8px 14px 14px; font-family: ui-monospace, 'SF Mono', Menlo, monospace; font-size: 12px; outline: none; }
    .row { display: flex; gap: 12px; padding: 3px 0; }
    .kind { flex: none; width: 64px; color: var(--text-3); }
    .text { min-width: 0; white-space: pre-wrap; overflow-wrap: anywhere; color: var(--text-2); }
    .row[data-kind='assistant'] .text { color: var(--text); }
    .row[data-kind='tool_use'] .text { color: #c8a86b; }
    .row[data-kind='tool_result'] .text { color: var(--text-3); }
  `,
})
export class SubagentPanelComponent implements OnInit {
  readonly agentId = input.required<string>();
  readonly sub = input.required<SubagentDto>();
  readonly closed = output<void>();
  readonly messageLead = output<void>();

  protected readonly rows = signal<Row[]>([]);
  protected readonly note = signal<string | null>(null);

  private readonly api = inject(HmuxApi);
  private readonly scroller = viewChild<ElementRef<HTMLElement>>('scroller');
  private offset = 0;
  private busy = false;
  private stick = true;

  private readonly destroyRef = inject(DestroyRef);

  ngOnInit(): void {
    void this.poll();
    const timer = setInterval(() => void this.poll(), 1000);
    this.destroyRef.onDestroy(() => clearInterval(timer));
  }

  constructor() {
    afterRenderEffect(() => {
      this.rows();
      const el = this.scroller()?.nativeElement;
      if (el && this.stick) el.scrollTop = el.scrollHeight;
    });
  }

  protected label(kind: string): string {
    return ({ user: 'prompt', assistant: 'agent', tool_use: 'tool', tool_result: 'result' } as Record<string, string>)[kind] ?? kind;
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
      if (c.rows.length) this.rows.update((r) => [...r, ...c.rows].slice(-KEEP));
    } catch (e) {
      this.note.set(typeof e === 'string' ? e : 'Could not read the transcript.');
    } finally {
      this.busy = false;
    }
  }
}
