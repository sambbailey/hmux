import { ChangeDetectionStrategy, Component, ElementRef, computed, inject, input, signal } from '@angular/core';
import { BgTaskDto } from './api.service';
import { BgTasks, bgElapsed, bgLabel, bgMenuList, bgRunning } from './bg-tasks';

/**
 * "2 in background ⌄" (or "1 finished ⌄" once nothing runs) in a Claude tab's status line: the tab's background
 * tasks, running first, recently ended ones faded below. Picking one opens it.
 */
@Component({
  selector: 'hmx-bg-tasks-menu',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '(document:pointerdown)': 'outside($event)', '(document:keydown.escape)': 'open.set(false)' },
  template: `
    @if (list().length) {
      <button type="button" class="pill" [attr.aria-expanded]="open()" aria-haspopup="menu" (click)="open.set(!open())">
        <svg width="10" height="10" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="M3 4.5l3.5 3.5L3 11.5M8.5 12H13" /></svg>
        {{ running() ? running() + ' in background' : list().length + ' finished' }}
        <span class="chev" aria-hidden="true">⌄</span>
      </button>
      @if (open()) {
        <ul class="pop hmx-pop" role="menu" aria-label="Background tasks">
          @for (t of list(); track t.id) {
            <li role="menuitem" tabindex="0" [class.ended]="t.state !== 'running'" [title]="t.command" (click)="pick(t)" (keydown.enter)="pick(t)">
              <span class="mark" [attr.data-state]="t.state" aria-hidden="true"></span>
              <span class="name">{{ label(t) }}</span>
              <span class="time">{{ t.state === 'running' ? elapsed(t) : t.state === 'done' ? 'done' : t.state }}</span>
            </li>
          }
        </ul>
      }
    }
  `,
  styles: `
    :host { position: relative; display: inline-flex; flex: none; }
    .pill { display: inline-flex; align-items: center; gap: 6px; font: inherit; color: var(--text-3); background: transparent; border: 0; border-radius: 6px; padding: 2px 8px; cursor: default; }
    .pill:hover, .pill[aria-expanded='true'] { background: var(--hover); color: var(--text); }
    .chev { font-size: 10px; }
    .pop { position: absolute; top: calc(100% + 4px); left: 0; width: 340px; max-height: 320px; overflow-y: auto; margin: 0; padding: 6px; list-style: none; }
    li { display: flex; align-items: center; gap: 8px; padding: 6px 8px; border-radius: 6px; color: var(--text-2); font-family: ui-monospace, 'SF Mono', Menlo, monospace; font-size: calc(12px * var(--text-scale, 1)); outline: none; }
    li:hover, li:focus-visible { background: var(--hover-strong); color: var(--text); }
    li.ended { color: var(--text-3); }
    .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .time { flex: none; color: var(--text-3); font-variant-numeric: tabular-nums; }
    .mark { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-running); }
    .mark[data-state='done'] { background: var(--st-done); }
    .mark[data-state='failed'] { background: var(--st-stopped); }
    .mark[data-state='stopped'] { border-radius: 1px; background: var(--text-3); }
  `,
})
export class BgTasksMenuComponent {
  readonly agentId = input.required<string>();

  protected readonly open = signal(false);
  private readonly store = inject(BgTasks);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  protected readonly list = computed(() => bgMenuList(this.store.tasks(this.agentId()), this.store.now()));
  protected readonly running = computed(() => bgRunning(this.store.tasks(this.agentId())));
  protected readonly label = bgLabel;

  protected elapsed(t: BgTaskDto): string {
    return bgElapsed(t, this.store.now());
  }

  protected pick(t: BgTaskDto): void {
    this.open.set(false);
    this.store.open.set({ agentId: this.agentId(), taskId: t.id });
  }

  protected outside(e: Event): void {
    if (this.open() && !this.host.nativeElement.contains(e.target as Node)) this.open.set(false);
  }
}
