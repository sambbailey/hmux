import { ChangeDetectionStrategy, Component, computed, inject, input, output } from '@angular/core';
import { AgentIconComponent } from '../agent-icon.component';
import { AskDesignsComponent } from '../board/ask-designs.component';
import { HeatService } from '../heat.service';
import { ago } from '../notifications.service';
import { Reply, titleOf } from '../open-question';
import { offerFor } from './questions';
import type { NeedCard } from './sidebar-model';

/** What waits for the owner, and what can be done about it right here. */
@Component({
  selector: 'hmx-need-card',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '[class.on]': 'on()' },
  imports: [AgentIconComponent, AskDesignsComponent],
  template: `
    <button type="button" class="pick" [attr.data-card]="card().key" [attr.data-agent]="card().agent?.id" [attr.aria-pressed]="on()" (click)="head()">
      <span class="ic">
        @if (card().agent; as a) {
          <hmx-agent-icon [agent]="a" [connecting]="false" [heat]="heats.tabHeat(a)" />
        } @else {
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true"><rect x="2" y="3" width="12" height="10" rx="2" stroke="currentColor" stroke-width="1.6"/><path d="M5 7h6M5 10h3.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/></svg>
        }
      </span>
      <span class="nm" [title]="card().title">{{ card().title }}</span>
      <span class="time mono">{{ time() }}</span>
      <span class="where">{{ where() }}</span>
    </button>
    @if (mustAsk(); as m) { <p class="must">Must ask · {{ m }}</p> }
    <p class="q">@if (who(); as w) {<span class="who">{{ w }}: </span>}{{ text() }}</p>
    @if (designs(); as d) {
      <hmx-ask-designs layout="rows" [options]="d.options" [source]="d.source" [question]="text()" [busy]="busy()" (pick)="reply.emit({ type: 'text', text: $event })" />
    }
    @if (merge(); as t) {
      @if (t.diffStat; as d) {
        <p class="diff mono">{{ d[0] }} {{ d[0] === 1 ? 'file' : 'files' }} <span class="add">+{{ d[1] }}</span>&ngsp;<span class="del">−{{ d[2] }}</span></p>
      }
      @if (t.lastError && !note()) { <p class="note">{{ t.lastError }}</p> }
    }
    @if (note(); as n) { <p class="note" role="status">{{ n }}</p> }
    <div class="btns">
      @if (offer(); as o) {
        @switch (o.kind) {
          @case ('buttons') {
            @for (b of o.buttons; track $index) {
              <button type="button" class="hmx-gbtn" [class.primary]="$index === allow()" [disabled]="busy()" (click)="send($event, b.reply)">{{ b.label }}</button>
            }
            @if (o.other) { <button type="button" class="hmx-gbtn" [disabled]="busy()" (click)="open.emit()">Other…</button> }
          }
          @case ('panel') { <button type="button" class="hmx-gbtn" [disabled]="busy()" (click)="open.emit()">Answer…</button> }
          @case ('ticket') {
            @if (o.approve) { <button type="button" class="hmx-gbtn primary" [disabled]="busy()" (click)="send($event, { type: 'approve' })">Approve</button> }
            <button type="button" class="hmx-gbtn" [disabled]="busy()" (click)="openTicket.emit()">{{ o.label }}</button>
          }
        }
      } @else if (merge()) {
        <button type="button" class="hmx-gbtn primary" [disabled]="busy()" (click)="$event.detail < 2 && approve.emit()">Approve</button>
        <button type="button" class="hmx-gbtn" [disabled]="busy()" (click)="openTicket.emit()">Request changes…</button>
      } @else {
        <button type="button" class="hmx-gbtn" (click)="jump.emit()">Open</button>
      }
      @if (more(); as m) { <span class="more">+{{ m }} more</span> }
    </div>
  `,
  styles: `
    :host { box-sizing: border-box; min-width: 0; display: flex; flex-direction: column; gap: 7px; padding: 10px; border: 1px solid var(--needs-you-line); border-radius: 8px; background: var(--needs-you-bg); --icon-cut: var(--sidebar-bg); }
    :host(.on) { background: color-mix(in srgb, var(--wash) 8%, var(--needs-you-bg)); }
    .pick { display: grid; grid-template-columns: 16px minmax(0, 1fr) auto; column-gap: 8px; align-items: center; width: 100%; padding: 0; border: 0; border-radius: 4px; background: transparent; color: inherit; font: inherit; text-align: left; cursor: default; }
    .pick:focus-visible { outline: 2px solid var(--accent); outline-offset: 3px; }
    .ic { display: grid; place-items: center; color: var(--text-2); }
    .nm, .where, .diff { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .nm { font-size: calc(13px * var(--text-scale, 1)); font-weight: 500; }
    .time { font-size: calc(11.5px * var(--text-scale, 1)); color: var(--st-needs-you); font-variant-numeric: tabular-nums; }
    .where { grid-column: 2 / -1; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    p { margin: 0; overflow-wrap: anywhere; font-size: calc(12.5px * var(--text-scale, 1)); line-height: 1.4; }
    .q { max-height: 160px; overflow-y: auto; white-space: pre-line; }
    .who, .note { color: var(--text-2); }
    .must { color: var(--text-3); }
    .diff { font-size: calc(11px * var(--text-scale, 1)); color: var(--text-2); }
    .add { color: var(--st-done); }
    .del { color: var(--danger); }
    .btns { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
    .hmx-gbtn { box-sizing: border-box; height: auto; min-height: 26px; max-width: 100%; padding: 3px 10px; text-align: left; white-space: normal; overflow-wrap: anywhere; }
    .hmx-gbtn:not(.primary) { color: var(--text); }
    .more { font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
  `,
})
export class NeedCardComponent {
  readonly card = input.required<NeedCard>();
  readonly now = input(0);
  /** Its agent is the open one. */
  readonly on = input(false);
  /** An answer is on its way, or was just given to another card. */
  readonly busy = input(false);
  readonly note = input<string | null>(null);
  readonly reply = output<Reply>();
  /** Merge it: asked once more elsewhere. */
  readonly approve = output<void>();
  readonly openTicket = output<void>();
  /** Show its agent beside the sidebar. */
  readonly open = output<void>();
  /** Go to its tab. */
  readonly jump = output<void>();

  protected readonly heats = inject(HeatService);
  private readonly question = computed(() => {
    const { ask } = this.card();
    return ask.kind === 'question' ? ask.asked.q : null;
  });
  protected readonly designs = computed(() => {
    const q = this.question();
    if (q?.kind !== 'ticket' || !q.options?.length || q.ticketId === undefined) return null;
    return { options: q.options, source: { workspaceId: q.workspaceId, id: q.ticketId } };
  });
  protected readonly mustAsk = computed(() => {
    const q = this.question();
    return q?.kind === 'ticket' ? q.mustAsk : null;
  });
  protected readonly merge = computed(() => (this.card().ask.kind === 'merge' ? (this.card().ticket?.t ?? null) : null));
  protected readonly more = computed(() => {
    const { ask } = this.card();
    return ask.kind === 'question' ? ask.more : 0;
  });
  protected readonly time = computed(() => {
    const at = this.card().sinceMs;
    return at === null ? '' : ago(at, this.now());
  });
  protected readonly where = computed(() => {
    const { ws, ticket } = this.card();
    const q = this.question();
    const label = ticket?.t.label ?? (q?.kind === 'ticket' ? q.from : null);
    const { machine } = this.card();
    const at = machine ? `${ws.name} · ${machine}` : ws.name;
    return label ? `${label} · ${at}` : at;
  });
  /** The subagent that asks, on its lead's card. */
  protected readonly who = computed(() => {
    const { agent, ws } = this.card();
    const id = this.question()?.agentId;
    return id && agent && id !== agent.id ? (ws.agents.find((a) => a.id === id)?.name ?? null) : null;
  });
  protected readonly text = computed(() => {
    const { ask } = this.card();
    if (ask.kind === 'question') return titleOf(ask.asked.q);
    if (ask.kind === 'open') return ask.line;
    const t = this.merge();
    return `${t?.reviewVerdict === 'pass' ? 'Reviewer passed. ' : ''}Merge${t?.baseBranch ? ` into ${t.baseBranch}` : ''}?`;
  });
  protected readonly offer = computed(() => {
    const q = this.question();
    return q && offerFor(q);
  });
  protected readonly allow = computed(() => {
    const q = this.question();
    return q?.kind === 'permission' ? q.options.findIndex((o) => o.kind === 'allow_once') : -1;
  });

  protected head(): void {
    if (this.card().agent) this.open.emit();
    else this.openTicket.emit();
  }

  /** Never the second press of a double click: the question under it may have changed since the first. */
  protected send(e: MouseEvent, reply: Reply): void {
    if (e.detail < 2) this.reply.emit(reply);
  }
}
