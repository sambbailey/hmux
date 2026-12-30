import { ChangeDetectionStrategy, Component, computed, inject, input, linkedSignal, output, signal } from '@angular/core';
import { NgTemplateOutlet } from '@angular/common';
import type { AgentDto } from '../api.service';
import { BurnerPopup } from '../burner-popup';
import { labelledTab, SideTabComponent } from '../side-tab.component';
import type { OverviewHost } from './overview.component';
import { AgentIconComponent } from '../agent-icon.component';
import { HeatService } from '../heat.service';
import { RailLabel, RailLabelComponent } from '../rail-label.component';
import { ScrollEdgesDirective } from '../scroll-edges.directive';
import { WorkspaceTileComponent } from '../workspace-tile.component';
import { MachineHeadComponent } from '../machine-head.component';
import { OverviewViewService } from './overview-view.service';
import { TabDrag } from '../tab-drag';
import { clusters, draggable, Group, hold, NeedCard, Shown, SidebarModel, TwinGroup, WorkRow } from './sidebar-model';

/** Overview's sidebar collapsed to icons: who needs you, then each workspace's tile and, unfolded, its agents. */
@Component({
  selector: 'hmx-overview-rail',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [MachineHeadComponent, NgTemplateOutlet, AgentIconComponent, RailLabelComponent, ScrollEdgesDirective, SideTabComponent, WorkspaceTileComponent],
  host: {
    role: 'navigation', 'aria-label': 'All agents',
    '(pointerenter)': 'pointer.set(true)', '(pointerleave)': 'pointer.set(false); label.set(null)', '(focusout)': 'label.set(null)', '(pointerdown)': 'label.set(null)',
  },
  template: `
    <div class="list" data-strip hmxScrollEdges (scroll)="label.set(null)">
      @for (c of shown().needs; track c.key) {
        <button type="button" class="it" [class.on]="isOn(c)" [attr.data-card]="c.key" [attr.aria-label]="c.title + ', needs you'" (click)="open.emit(c)" (pointerover)="tip($event, c.title, 'needs you')" (focusin)="tip($event, c.title, 'needs you')">
          @if (c.agent; as a) { <hmx-agent-icon [agent]="a" [connecting]="false" [heat]="heats.tabHeat(a)" /> }
          @else { <span class="tk"><svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true"><path [attr.d]="TICKET" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/></svg><i class="hmx-mark" data-mark="needs_you"></i></span> }
        </button>
      }
      @if (shown().needs.length) { <span class="line" aria-hidden="true"></span> }
      @for (g of shown().groups; track g.ws.id) {
        <div class="ws" [attr.data-ws]="g.ws.id" [class.tray]="!g.folded && (g.rows.length || !!g.twin)">
          <button type="button" class="it tile-btn" [attr.aria-expanded]="!g.folded" [attr.aria-label]="g.ws.name + (counts(g) ? ', ' + counts(g) : '')" (click)="view.setFold(g.ws.id, !g.folded)" (pointerover)="tip($event, g.ws.name, counts(g))" (focusin)="tip($event, g.ws.name, counts(g))">
            <span class="tk">
              <hmx-workspace-tile [ws]="g.ws" [size]="24" />
              @if (g.folded && urgent(g); as m) { <i class="hmx-mark" [attr.data-mark]="m"></i> }
            </span>
          </button>
          <ng-template #listTpl let-rows="rows">
              <ng-template #rowTpl let-r>
                @if (!r.under || !r.agent?.reviewOf) {
                  <hmx-side-tab [attr.data-tab]="draggable(r)" [class.dragging]="!!drag.state() && drag.state()!.agentId === draggable(r)" [class.drop-over]="overTab() !== null && overTab() === draggable(r)" (pointerdown)="draggable(r) && tabDown.emit({ ev: $event, row: r })"
                    [rail]="true" [under]="!!r.under" [agent]="r.agent" [sim]="r.sim" [ticket]="r.ticketTab" [workspace]="r.ws.id" [name]="r.title" [host]="host()" [selected]="isOn(r)"
                    (click)="open.emit(r)" (dblclick)="r.agent && jump.emit(r.agent.id)" (contextmenu)="tabMenu.emit({ ev: $event, row: r })" (remove)="closeTab.emit(r)" (restart)="restart.emit(r.agent!)"
                    (pointerover)="tipTab($event, r)" (focusin)="tipTab($event, r)"
                  />
                }
              </ng-template>
              @for (c of clusters(rows); track c.key) {
                @if (c.line) { <span class="line" aria-hidden="true"></span> }
                @if (c.size > 1) {
                  <div class="cluster" role="group" [attr.aria-label]="'Split group of ' + c.size">
                    @for (r of c.rows; track r.key) { <ng-container *ngTemplateOutlet="rowTpl; context: { $implicit: r }" /> }
                  </div>
                } @else {
                  @for (r of c.rows; track r.key) { <ng-container *ngTemplateOutlet="rowTpl; context: { $implicit: r }" /> }
                }
              }
          </ng-template>
          @if (!g.folded) {
            <div class="tabs" role="tablist" [attr.aria-label]="g.ws.name">
              <ng-container *ngTemplateOutlet="listTpl; context: { rows: g.rows }" />
            </div>
            @if (g.twin; as t) {
              <hmx-machine-head [rail]="true" [name]="t.name" [counts]="farCounts(t)" [folded]="view.isFolded(t.ws.id)" [offline]="t.offline" (toggle)="view.setFold(t.ws.id, !view.isFolded(t.ws.id))" />
              @if (!view.isFolded(t.ws.id)) {
                <div class="tabs" [class.off]="t.offline" role="tablist" [attr.aria-label]="g.ws.name + ' on ' + t.name">
                  <ng-container *ngTemplateOutlet="listTpl; context: { rows: t.rows }" />
                </div>
              }
            }
          }
        </div>
      }
    </div>
    <button type="button" class="ib" aria-label="Expand sidebar" title="Expand sidebar (⌘\\)" (click)="view.toggleRail()">
      <svg aria-hidden="true" width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="2.5" width="12" height="11" rx="2"/><path d="M6 2.5v11M9.5 6.5 11 8 9.5 9.5"/></svg>
    </button>
    @if (!burners.shown() && label(); as l) { <hmx-rail-label [label]="l" /> }
  `,
  styles: `
    :host { flex: none; position: relative; z-index: 1; width: 52px; box-sizing: border-box; padding-bottom: 12px; display: flex; flex-direction: column; align-items: center; gap: 8px; background: var(--sidebar-bg); border-right: 1px solid var(--hairline); --icon-cut: var(--sidebar-bg); user-select: none; -webkit-user-select: none; }
    .list { flex: 1 1 0; min-height: 0; width: 100%; box-sizing: border-box; padding: 10px 0 4px; overflow: hidden auto; scrollbar-width: none; display: flex; flex-direction: column; align-items: center; gap: 4px; }
    .list::-webkit-scrollbar { display: none; }
    .line { flex: none; width: 24px; height: 1px; margin: 6px 0; background: var(--divider); }
    .tabs .line { align-self: center; margin: 4px 0; }
    .ws { flex: none; display: flex; flex-direction: column; align-items: center; gap: 2px; padding: 0 2px; border-radius: 10px; }
    .tabs { width: 36px; display: flex; flex-direction: column; gap: 2px; }
    /* On the tray's own shade, as in a split group. */
    .tabs .selected { background: var(--hover-strong); --icon-cut: var(--hover-strong); }
    .tray { padding: 2px; background: color-mix(in srgb, var(--wash) 3.5%, transparent); box-shadow: inset 0 0 0 1px var(--hairline); }
    .ws { --rail-head-bg: color-mix(in srgb, var(--wash) 3.5%, var(--sidebar-bg)); }
    .tabs.off hmx-side-tab { opacity: .45; }
    button { padding: 0; display: grid; place-items: center; border: 0; border-radius: 8px; background: transparent; color: var(--text-2); font: inherit; cursor: default; }
    .it { flex: none; width: 36px; height: 36px; }
    .it:hover { background: var(--hover); --icon-cut: var(--hover); }
    .it.on { background: var(--hover-strong); --icon-cut: var(--hover-strong); }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .tk { position: relative; display: grid; }
    .tk .hmx-mark { position: absolute; right: -3px; bottom: -3px; background-color: var(--icon-cut); box-shadow: 0 0 0 2px var(--icon-cut); }
    .tk .hmx-mark[data-mark='working'] { background-color: var(--brand-claude); }
    .tk .hmx-mark[data-mark='done'] { background-color: var(--st-done); }
    .tk .hmx-mark[data-mark='needs_you'] { background-color: var(--st-needs-you); }
    .ib { width: 28px; height: 28px; border-radius: 6px; color: var(--text-3); }
    .ib:hover { background: var(--button-hover); color: var(--text); }
  `,
})
export class OverviewRailComponent {
  readonly model = input.required<SidebarModel>();
  readonly host = input.required<OverviewHost>();
  /** Pressed on a tab that can go into a split. */
  readonly tabDown = output<{ ev: PointerEvent; row: WorkRow }>();
  protected readonly drag = inject(TabDrag);
  protected readonly draggable = draggable;
  protected readonly clusters = clusters;
  /** The tab a dragged one would join. */
  protected readonly overTab = computed(() => {
    const o = this.drag.over();
    return this.drag.state() && o.kind === 'tab' ? o.agentId : null;
  });
  readonly jump = output<string>();
  readonly closeTab = output<WorkRow>();
  readonly restart = output<AgentDto>();
  readonly tabMenu = output<{ ev: MouseEvent; row: WorkRow }>();
  readonly open = output<WorkRow | NeedCard>();

  protected readonly view = inject(OverviewViewService);
  protected readonly heats = inject(HeatService);
  protected readonly TICKET = 'M4 3h8a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2ZM5 7h6M5 10h3.5';
  protected readonly label = signal<RailLabel | null>(null);
  protected readonly pointer = signal(false);
  protected readonly burners = inject(BurnerPopup);

  /** Under the pointer nothing changes places. */
  protected readonly shown = linkedSignal<{ next: Shown; held: boolean }, Shown>({
    source: () => ({ next: { needs: this.model().needs, groups: this.model().groups.map((g) => ({ ...g, folded: this.view.isFolded(g.ws.id) })) }, held: this.pointer() }),
    computation: (s, prev) => (s.held && prev ? hold(prev.value, s.next) : s.next),
  });

  protected isOn(r: WorkRow | NeedCard): boolean {
    return this.view.shows(r);
  }

  protected farCounts(t: TwinGroup) {
    return { needs: t.needs, ...t.counts };
  }

  protected urgent({ counts }: Group): string | null {
    return counts.quiet ? 'quiet' : counts.working ? 'working' : counts.done ? 'done' : null;
  }

  protected counts({ counts: { quiet, working, done } }: Group): string {
    return [quiet && `${quiet} quiet`, working && `${working} running`, done && `${done} done`].filter(Boolean).join(', ');
  }

  protected tip(e: Event, name: string, state: string): void {
    const tab = e.currentTarget as HTMLElement;
    if (e.type === 'focusin' && !tab.matches(':focus-visible')) return;
    this.label.set({ tab, name, state, stopped: false, hint: '' });
  }

  protected tipTab(e: Event, r: WorkRow): void {
    const [tab, at] = [labelledTab(e), r.agent ?? r.sim];
    if (tab || e.type !== 'focusin') this.label.set(tab && { tab, name: r.title, ...(at ? this.host().railState(at) : { state: '', stopped: false }), hint: '' });
  }
}
