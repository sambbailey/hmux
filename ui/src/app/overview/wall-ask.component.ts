import { ChangeDetectionStrategy, Component, computed, input, output } from '@angular/core';
import { Reply, titleOf } from '../open-question';
import { Asked, offerFor } from './wall-questions';

/** What a row waits on the owner for, and what can be done about it there. */
@Component({
  selector: 'hmx-wall-ask',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (first(); as a) {
      <p class="q">@if (who(); as w) {<span class="who">{{ w }}: </span>}{{ title() }}</p>
    }
    @if (note(); as n) { <p class="note" role="status">{{ n }}</p> }
    @if (!inPanel() && (offer() || opens() || more())) {
      <div class="btns">
        @if (offer(); as o) {
          @switch (o.kind) {
            @case ('buttons') {
              @for (b of o.buttons; track $index) {
                <button type="button" class="hmx-gbtn" [class.primary]="b.go" [disabled]="busy()" (click)="send($event, b.reply)">{{ b.label }}</button>
              }
              @if (o.other) { <button type="button" class="hmx-gbtn" [disabled]="busy()" (click)="panel.emit()">Other…</button> }
            }
            @case ('panel') { <button type="button" class="hmx-gbtn" [disabled]="busy()" (click)="panel.emit()">Answer…</button> }
            @case ('ticket') {
              @if (o.approve) { <button type="button" class="hmx-gbtn primary" [disabled]="busy()" (click)="send($event, { type: 'approve' })">Approve</button> }
              <button type="button" class="hmx-gbtn" [disabled]="busy()" (click)="ticket.emit(first()!)">{{ o.label }}</button>
            }
          }
        } @else if (opens()) {
          <button type="button" class="hmx-gbtn" (click)="jump.emit()">Open</button>
        }
        @if (more(); as m) { <span class="more">+{{ m }} more</span> }
      </div>
    }
  `,
  styles: `
    :host { display: flex; flex-direction: column; gap: 8px; padding: 0 12px 12px 38px; }
    p { margin: 0; overflow-wrap: anywhere; font-size: calc(12.5px * var(--text-scale, 1)); color: var(--text-2); }
    .q { max-height: 160px; overflow-y: auto; white-space: pre-line; }
    .who { color: var(--text); }
    .note { color: var(--text-3); }
    .btns { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
    .hmx-gbtn { box-sizing: border-box; height: auto; min-height: 26px; max-width: 100%; padding: 3px 10px; text-align: left; white-space: normal; overflow-wrap: anywhere; }
    .hmx-gbtn:not(.primary) { color: var(--text); }
    .more { font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
  `,
})
export class WallAskComponent {
  /** What waits here, the longest-waiting first: that one is shown. */
  readonly asks = input.required<Asked[]>();
  /** The subagent that asks, on its lead's row. */
  readonly who = input<string | null>(null);
  readonly note = input<string | null>(null);
  /** An answer is on its way. */
  readonly busy = input(false);
  /** The side panel shows this agent: the buttons are there. */
  readonly inPanel = input(false);
  /** Nothing can be answered here: offer to go to it. */
  readonly opens = input(false);
  readonly reply = output<{ asked: Asked; reply: Reply }>();
  readonly panel = output<void>();
  readonly ticket = output<Asked>();
  readonly jump = output<void>();

  /** Never the second press of a double click: the question under it may have changed since the first. */
  protected send(e: MouseEvent, reply: Reply): void {
    const asked = this.first();
    if (asked && e.detail < 2) this.reply.emit({ asked, reply });
  }

  protected readonly first = computed(() => this.asks()[0] ?? null);
  protected readonly more = computed(() => Math.max(0, this.asks().length - 1));
  protected readonly title = computed(() => titleOf(this.first()!.q));
  protected readonly offer = computed(() => {
    const q = this.first()?.q;
    if (!q) return null;
    const o = offerFor(q);
    if (o.kind !== 'buttons') return o;
    const go = q.kind === 'permission' ? q.options.findIndex((x) => x.kind === 'allow_once') : -1;
    return { ...o, buttons: o.buttons.map((b, i) => ({ ...b, go: i === go })) };
  });
}
