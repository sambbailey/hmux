import { ChangeDetectionStrategy, Component, computed, input, output } from '@angular/core';
import { BgTaskDto } from './api.service';
import { bgElapsed, bgEndWord, bgLabel } from './bg-tasks';

/**
 * A background task in the chat. `start`: under the Bash call that started it
 * (in place of "Command running in background with ID…"). `end`: where it ended.
 */
@Component({
  selector: 'hmx-bg-task-row',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @let t = task();
    @if (mode() === 'start') {
      <span class="lead" aria-hidden="true">⎿</span>
      @if (running()) {
        <span class="dot" aria-hidden="true"></span><span class="what">{{ t.stopping ? 'Stopping…' : 'Running in background' }}</span>
      } @else {
        <span class="mark" [attr.data-state]="t.state" aria-hidden="true"></span><span>Ran in background · {{ endWord() }}</span>
      }
      <span class="time">{{ elapsed() }}</span>
    } @else {
      <span class="mark" [attr.data-state]="t.state" aria-hidden="true"></span>
      <span class="what">{{ label() }}</span>
      <span>{{ t.state === 'done' ? 'finished in background' : t.state === 'failed' ? 'failed in background · exit ' + t.exitCode : 'stopped by you' }} · {{ elapsed() }}</span>
    }
    <span class="sep" aria-hidden="true">·</span>
    <button type="button" (click)="opened.emit(); $event.stopPropagation()" [attr.aria-label]="(running() ? 'Open ' : 'Output of ') + label()">{{ running() ? 'open' : 'output' }}</button>
    @if (running() && !t.stopping) {
      <span class="sep" aria-hidden="true">·</span>
      <button type="button" (click)="stopped.emit(); $event.stopPropagation()" [attr.aria-label]="'Stop ' + label()">stop</button>
    }
  `,
  styles: `
    :host { display: flex; align-items: center; flex-wrap: wrap; gap: 0 7px; color: var(--text-3); font-family: ui-monospace, 'SF Mono', Menlo, monospace; }
    :host(.start) { padding: 0 0 2px 28px; }
    :host(.end) { padding: 4px 0; }
    .lead { margin-right: -2px; }
    .what { color: var(--text-2); }
    .dot { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-running); animation: mate-pulse 1.8s ease-in-out infinite; }
    .mark { flex: none; width: 7px; height: 7px; border-radius: 1.5px; background: var(--text-3); }
    .mark[data-state='done'] { width: 9px; height: 9px; border-radius: 0; background: none; border: solid var(--st-done); border-width: 0 2px 2px 0; transform: translateY(-2px) rotate(45deg) scale(0.7); }
    .mark[data-state='failed'] { background: var(--st-stopped); }
    .time { font-variant-numeric: tabular-nums; }
    .sep { color: var(--border); }
    button { font: inherit; color: var(--text-3); background: none; border: 0; padding: 0; cursor: default; text-decoration: underline; text-decoration-color: var(--border); text-underline-offset: 2px; }
    button:hover { color: var(--text); }
    @media (prefers-reduced-motion: reduce) { .dot { animation: none; } }
  `,
  host: { '[class.start]': "mode() === 'start'", '[class.end]': "mode() === 'end'" },
})
export class BgTaskRowComponent {
  readonly task = input.required<BgTaskDto>();
  readonly mode = input<'start' | 'end'>('start');
  readonly now = input(0);
  readonly opened = output<void>();
  readonly stopped = output<void>();

  protected readonly running = computed(() => this.task().state === 'running');
  protected readonly label = computed(() => bgLabel(this.task()));
  protected readonly elapsed = computed(() => bgElapsed(this.task(), this.now()));
  protected readonly endWord = computed(() => bgEndWord(this.task()));
}
