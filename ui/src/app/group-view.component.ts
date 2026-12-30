import { Component, OnDestroy, computed, input, output, signal, viewChildren } from '@angular/core';
import { NgTemplateOutlet } from '@angular/common';
import { AgentDto, GroupDto, LayoutNode, SimTabDto, SubagentDto } from './api.service';
import { AgentCellComponent } from './agent-cell.component';
import { leaves } from './group-layout';
import { SimPaneComponent } from './sim/sim-pane.component';
import type { ResolvedTheme } from './theme';

/** Smallest a cell may be dragged to, in px. */
const MIN_CELL = 160;
/** Mirrors group-layout's setRatio clamp. */
const MIN_RATIO = 0.1;
const MAX_RATIO = 0.9;

interface Drag {
  key: string;
  ratio: number;
}

/**
 * A split group: its layout tree as nested flex boxes of `hmx-agent-cell`s.
 * Only the focused cell is `active` (takes keyboard focus). Dividers drag by
 * pointer events; the new ratio is emitted once, on pointer-up. A leaf whose
 * agent is gone is skipped, so a stale group never crashes the view.
 *
 * Tree paths travel as strings of 'a'/'b' (stable values for the template).
 */
@Component({
  selector: 'hmx-group-view',
  imports: [AgentCellComponent, SimPaneComponent, NgTemplateOutlet],
  template: `
    <ng-template #nodeTpl let-node let-key="key" let-grow="grow" let-dir="dir">
      <div class="slot" [class.in-row]="dir === 'row'" [class.in-col]="dir === 'col'" [style.flex]="grow + ' 1 0'">
        @if (node.type === 'leaf') {
          @if (cellAgent(node.agentId); as a) {
            <hmx-agent-cell
              [attr.data-cell]="node.agentId"
              [agent]="a"
              [machine]="machine()"
              [focused]="node.agentId === focusedId()"
              [active]="!peek() && node.agentId === focusedId()"
              [peek]="peek()"
              [paneKey]="paneKey()(a.id)"
              [leadName]="leadName()(a)"
              [hasTeammates]="hasTeammates()(a)"
              [fontSize]="fontSize()"
              [theme]="theme()"
              [elapsed]="elapsed()(a)"
              [waitingOnBg]="waitingOnBg()(a)"
              [openSub]="openSub()(a)"
              (focusCell)="focusCell.emit(node.agentId)"
              (login)="login.emit(a)"
              (runAgain)="runAgain.emit(a)"
              (agentSettings)="agentSettings.emit()"
              (closeSub)="closeSub.emit()"
              (messageLead)="messageLead.emit({ agent: a, sub: $event })"
            >
              @if (node.agentId === focusedId() && pathText()) {
                <span class="ws-path mono" [title]="pathTitle()">{{ pathText() }}</span>
              }
            </hmx-agent-cell>
          } @else if (simById().get(node.agentId); as s) {
            <hmx-sim-pane [attr.data-cell]="s.id" [tab]="s" [focused]="s.id === focusedId()" [covered]="covered()" (focusCell)="focusCell.emit(s.id)" />
          }
        } @else {
          <div class="split" [attr.data-dir]="node.dir">
            @if (alive(node.a) && alive(node.b)) {
              <ng-container *ngTemplateOutlet="nodeTpl; context: { $implicit: node.a, key: key + 'a', grow: ratioOf(key, node.ratio), dir: node.dir }" />
              <div
                class="divider"
                [class.col]="node.dir === 'col'"
                [class.dragging]="drag()?.key === key"
                role="separator"
                [attr.aria-orientation]="node.dir === 'row' ? 'vertical' : 'horizontal'"
                (pointerdown)="startDrag($event, key, node.dir, node.ratio)"
              ></div>
              <ng-container *ngTemplateOutlet="nodeTpl; context: { $implicit: node.b, key: key + 'b', grow: 1 - ratioOf(key, node.ratio), dir: node.dir }" />
            } @else if (alive(node.a)) {
              <ng-container *ngTemplateOutlet="nodeTpl; context: { $implicit: node.a, key: key + 'a', grow: 1, dir: node.dir }" />
            } @else if (alive(node.b)) {
              <ng-container *ngTemplateOutlet="nodeTpl; context: { $implicit: node.b, key: key + 'b', grow: 1, dir: node.dir }" />
            }
          </div>
        }
      </div>
    </ng-template>
    <ng-container *ngTemplateOutlet="nodeTpl; context: { $implicit: group().tree, key: '', grow: 1, dir: '' }" />
  `,
  styles: [
    `
      :host { flex: 1; min-width: 0; min-height: 0; display: flex; }
      .slot { display: flex; min-width: 0; min-height: 0; }
      .slot.in-row { min-width: ${MIN_CELL}px; }
      .slot.in-col { min-height: ${MIN_CELL}px; }
      .split { flex: 1; min-width: 0; min-height: 0; display: flex; }
      .split[data-dir='col'] { flex-direction: column; }
      hmx-agent-cell { position: relative; }
      /* Focus by contrast, not a line: the other panes sit under a dark veil.
         Not a simulator: its colours are what you look at while you type elsewhere. */
      hmx-agent-cell::after {
        content: ''; position: absolute; inset: 0; pointer-events: none; z-index: 2;
        background: color-mix(in srgb, var(--shade) 45%, transparent); transition: opacity 160ms var(--ease);
      }
      hmx-agent-cell.focused::after { opacity: 0; }
      hmx-agent-cell:not(.focused):hover::after { opacity: 0.7; }
      /* 6px hit area, 1px visible line through its middle. */
      .divider { flex: none; position: relative; width: 6px; cursor: col-resize; touch-action: none; z-index: 3; }
      .divider.col { width: auto; height: 6px; cursor: row-resize; }
      .divider::after {
        content: ''; position: absolute; background: var(--border); transition: background 120ms var(--ease);
        left: 50%; top: 0; bottom: 0; width: 1px; transform: translateX(-50%);
      }
      .divider.col::after { left: 0; right: 0; top: 50%; bottom: auto; width: auto; height: 1px; transform: translateY(-50%); }
      .divider:hover::after, .divider.dragging::after { background: var(--accent); }
      .ws-path { margin-left: auto; min-width: 0; font-size: calc(11.5px * var(--text-scale, 1)); overflow: hidden; text-overflow: ellipsis; }
    `,
  ],
})
export class GroupViewComponent implements OnDestroy {
  readonly group = input.required<GroupDto>();
  /** The focused cell: a leaf's agent id (a subagent shown in a cell focuses its lead's cell). */
  readonly focusedId = input.required<string>();
  /** A subagent or reviewer tab shown inside its lead's cell instead of the lead. */
  readonly shownChild = input<{ leadId: string; agent: AgentDto } | null>(null);
  readonly agents = input.required<AgentDto[]>();
  readonly sims = input<SimTabDto[]>([]);
  /** Another screen lies over the panes. */
  readonly covered = input(false);
  /** The one in Overview. */
  readonly peek = input(false);
  readonly paneKey = input.required<(id: string) => string>();

  /** Per-cell lookups the host app owns (all keyed by the cell's agent). */
  readonly leadName = input<(a: AgentDto) => string | null>(() => null);
  readonly hasTeammates = input<(a: AgentDto) => boolean>(() => false);
  readonly elapsed = input<(a: AgentDto) => string | null>(() => null);
  readonly waitingOnBg = input<(a: AgentDto) => boolean>(() => false);
  readonly openSub = input<(a: AgentDto) => SubagentDto | null>(() => null);
  readonly fontSize = input(13);
  readonly theme = input<ResolvedTheme>('dark');
  /** The workspace path, shown once, in the focused cell's status line. */
  readonly pathText = input('');
  readonly pathTitle = input('');
  /** The linked remote the split is on. */
  readonly machine = input<string | null>(null);

  readonly focusCell = output<string>();
  readonly ratioChange = output<{ path: ('a' | 'b')[]; ratio: number }>();
  readonly login = output<AgentDto>();
  readonly agentSettings = output<void>();
  /** Run again on a finished command. */
  readonly runAgain = output<AgentDto>();
  readonly closeSub = output<void>();
  readonly messageLead = output<{ agent: AgentDto; sub: SubagentDto }>();

  private readonly byId = computed(() => new Map(this.agents().map((a) => [a.id, a])));
  protected readonly simById = computed(() => new Map(this.sims().map((s) => [s.id, s])));
  protected readonly drag = signal<Drag | null>(null);
  private stopDrag?: () => void;
  private readonly cells = viewChildren(AgentCellComponent);
  private readonly simPanes = viewChildren(SimPaneComponent);

  /** Hand the keyboard to the focused cell's terminal (after a modal closes). */
  focus(): void {
    (this.focusedCell() ?? this.simPanes().find((p) => p.focused()))?.focus?.();
  }

  /** ⌘F in the focused cell. */
  openFind(): void {
    this.focusedCell()?.openFind();
  }

  focusedCell(): AgentCellComponent | undefined {
    return this.cells().find((c) => c.agent().id === this.focusedId() || c.agent().id === this.shownChild()?.agent.id);
  }

  protected agentOf(id: string): AgentDto | null {
    return this.byId().get(id) ?? null;
  }

  /** What a cell shows: its leaf's agent, or the selected child tab of that agent. */
  protected cellAgent(leafId: string): AgentDto | null {
    const lead = this.agentOf(leafId);
    const c = this.shownChild();
    return lead && c && c.leadId === leafId ? c.agent : lead;
  }

  protected alive(node: LayoutNode): boolean {
    return leaves(node).some((id) => this.byId().has(id) || this.simById().has(id));
  }

  /** The split's ratio, or the live value while its divider is being dragged. */
  protected ratioOf(key: string, ratio: number): number {
    const d = this.drag();
    return d && d.key === key ? d.ratio : ratio;
  }

  protected startDrag(e: MouseEvent, key: string, dir: 'row' | 'col', startRatio: number): void {
    const box = (e.currentTarget as HTMLElement).parentElement;
    if (!box) return;
    e.preventDefault();
    this.stopDrag?.();
    const ratioAt = (ev: MouseEvent): number => {
      const r = box.getBoundingClientRect();
      const size = dir === 'row' ? r.width : r.height;
      if (size <= 0) return startRatio;
      const pos = dir === 'row' ? ev.clientX - r.left : ev.clientY - r.top;
      const lo = Math.max(MIN_RATIO, MIN_CELL / size);
      const hi = Math.min(MAX_RATIO, 1 - MIN_CELL / size);
      const raw = pos / size;
      return lo > hi ? Math.min(MAX_RATIO, Math.max(MIN_RATIO, raw)) : Math.min(hi, Math.max(lo, raw));
    };
    const move = (ev: MouseEvent) => this.drag.set({ key, ratio: ratioAt(ev) });
    const end = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', end);
      this.stopDrag = undefined;
      this.drag.set(null);
    };
    const up = (ev: MouseEvent) => {
      const ratio = ratioAt(ev);
      end();
      if (Math.abs(ratio - startRatio) > 0.001) this.ratioChange.emit({ path: key.split('') as ('a' | 'b')[], ratio });
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', end);
    this.stopDrag = end;
  }

  ngOnDestroy(): void {
    this.stopDrag?.();
  }
}
