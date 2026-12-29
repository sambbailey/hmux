import { afterRenderEffect, ChangeDetectionStrategy, Component, computed, DestroyRef, effect, ElementRef, inject, input, linkedSignal, output, signal, viewChild } from '@angular/core';
import { AgentIconComponent } from '../agent-icon.component';
import { AGENT_IDS } from '../agent-setup.service';
import { AgentId, NewAgentKind } from '../api.service';
import { BurnerAnchorDirective } from '../burner-popup';
import { BurnerRowComponent } from '../burner-row.component';
import { HeatService } from '../heat.service';
import { NewAgentMenuComponent } from '../new-agent-menu.component';
import type { Reply } from '../open-question';
import { SimIconComponent } from '../sim/sim-icon.component';
import { TicketTabIconComponent } from '../board/ticket-tab-icon.component';
import { WorkspaceTileComponent } from '../workspace-tile.component';
import { NeedCardComponent } from './need-card.component';
import type { OverviewHost } from './overview.component';
import { OverviewViewService, WIDTH } from './overview-view.service';
import { hold, NeedCard, numbered, search, Shown, ShownGroup, SidebarModel, WorkRow } from './sidebar-model';

/** Every agent, by workspace; what needs the owner on top (docs/design/overview-mock.html). */
@Component({
  selector: 'hmx-overview-sidebar',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [AgentIconComponent, BurnerAnchorDirective, BurnerRowComponent, NeedCardComponent, NewAgentMenuComponent, SimIconComponent, TicketTabIconComponent, WorkspaceTileComponent],
  host: { role: 'navigation', 'aria-label': 'All agents', '[class.narrow]': 'view.narrow()', '[style.width.px]': 'view.narrow() ? null : view.sideWidth()' },
  template: `
    <div class="head" data-tauri-drag-region>
      <label class="find">
        <svg aria-hidden="true" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>
        <input #box type="text" aria-label="Search agents" title="Search agents (⌘F)" placeholder="Search agents…" autocomplete="off" autocapitalize="off" autocorrect="off" spellcheck="false" [value]="text()" (input)="text.set(box.value)" (keydown.escape)="clear($event)" />
      </label>
    </div>
    <div #list class="list" (pointerenter)="pointer.set(true)" (pointerleave)="pointer.set(false)" (focusin)="keyboard.set(byKeyboard($event))" (focusout)="keyboard.set(false)">
      @let s = shown();
      @if (s.needs.length) {
        <section class="needs" aria-label="Needs you">
          <h2>Needs you <span class="n mono">{{ s.needs.length }}</span></h2>
          @for (c of s.needs; track c.key) {
            <hmx-need-card [card]="c" [on]="isOn(c)" [now]="now()" [busy]="held() || busy().has(c.key)" [note]="notes().get(c.key) ?? null"
              (reply)="reply.emit({ card: c, reply: $event })" (approve)="approve.emit(c)" (openTicket)="openTicket.emit(c)" (open)="open.emit(c)" (jump)="jump.emit(c.agent!.id)" />
          }
        </section>
      } @else if (!searching()) {
        <p class="calm-line">Nothing needs you</p>
      }
      <section #groups class="groups" aria-label="Workspaces" (pointerenter)="onRows = true" (pointerleave)="onRows = false">
        @for (g of s.groups; track g.ws.id) {
          <div class="group" [attr.data-ws]="g.ws.id">
            <div class="gh" [class.menu]="plus.open()">
              <button type="button" class="fold" [attr.aria-expanded]="!g.folded" (click)="fold(g)">
                <svg class="chev" aria-hidden="true" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9l6 6 6-6"/></svg>
                <hmx-workspace-tile [ws]="g.ws" />
                <span class="gn" [title]="g.ws.name">{{ g.ws.name }}</span>
                @if (host().machine(g.ws); as m) { <span class="mach">{{ m }}</span> }
                <span class="sp"></span>
                @if (g.counts.quiet; as n) { <span class="count mono" role="img" [attr.aria-label]="n + ' quiet'"><i class="hmx-mark" data-mark="quiet"></i>{{ n }}</span> }
                @if (g.counts.working; as n) { <span class="count mono" role="img" [attr.aria-label]="n + ' running'"><i class="hmx-mark" data-mark="working"></i>{{ n }}</span> }
                @if (g.counts.done; as n) {
                  <span class="count mono" role="img" [attr.aria-label]="n + ' done'"><svg class="tick" aria-hidden="true" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg>{{ n }}</span>
                }
              </button>
              <span class="acts">
                <hmx-new-agent-menu #plus floating [agents]="g.ws.connectionId ? every : agents()" [simulators]="simulators()" (addAgent)="addAgent.emit()" (opened)="menuOpened.emit()" (pick)="create.emit({ workspaceId: g.ws.id, kind: $event })" (simulator)="createSim.emit(g.ws.id)" />
                <button type="button" class="ib" [attr.aria-label]="'Open ' + g.ws.name" title="Open workspace" (click)="openWorkspace.emit(g.ws.id)">
                  <svg aria-hidden="true" width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5 11 11.5 4.5M6 4.5h5.5V10"/></svg>
                </button>
              </span>
            </div>
            @if (!g.folded && g.rows.length) {
              <div class="rows">
                @for (r of g.rows; track r.key) {
                  <div class="row" [class.on]="isOn(r)" [class.mate]="r.under" [class.asks]="r.agent?.status === 'needs_you'" [title]="r.title + hint(g, r)" (contextmenu)="tabMenu.emit({ ev: $event, row: r })" (click)="open.emit(r)" (dblclick)="r.agent && jump.emit(r.agent.id)">
                    @if (r.agent; as a) {
                      @if (r.under) { <span class="dot" [attr.data-status]="a.status" [style.--c]="host().mateColor(a)" aria-hidden="true"></span> }
                      @else { <hmx-agent-icon [agent]="a" [connecting]="false" [heat]="heats.tabHeat(a)" /> }
                    } @else if (r.sim; as x) {
                      <hmx-sim-icon [tablet]="host().simTablet(x)" />
                    } @else {
                      <hmx-ticket-tab-icon [ticket]="null" />
                    }
                    @if (r.agent && host().renaming(r.agent)) {
                      <input #rename class="rename" aria-label="Agent name" [attr.value]="r.title" [attr.maxlength]="maxName" (click)="$event.stopPropagation()" (dblclick)="$event.stopPropagation()"
                        (keydown.enter)="host().rename(r.agent, rename.value)" (keydown.escape)="host().rename(r.agent, null)" (blur)="host().rename(r.agent, rename.value)" />
                    } @else {
                      <button type="button" class="pick" [attr.data-agent]="r.agent?.id" [attr.aria-pressed]="isOn(r)"><span class="nm">{{ r.title }}</span></button>
                    }
                    @if (r.agent; as a) {
                      @let subs = host().burners(a);
                      @let over = host().finished(a);
                      @if (!r.under && (subs.length || over)) { <hmx-burner-row [burners]="subs" [finished]="over" [hmxBurnerAnchor]="a.id" /> }
                      @if (a.status === 'needs_you') { <span class="ask" role="img" aria-label="Needs you">!</span> }
                      @else if (r.time) { <span class="time mono" [class.warn]="r.state === 'quiet'">{{ r.time }}</span> }
                    }
                    @if (!r.agent?.reviewOf) {
                      <button type="button" class="x" tabindex="-1" [attr.aria-label]="'Close ' + r.title" title="Close tab" (click)="$event.stopPropagation(); closeTab.emit(r)" (dblclick)="$event.stopPropagation()">
                        <svg width="8" height="8" viewBox="0 0 8 8" aria-hidden="true"><path d="M1 1l6 6M7 1L1 7" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/></svg>
                      </button>
                    }
                  </div>
                }
              </div>
            }
          </div>
        } @empty {
          @if (searching() && !s.needs.length) { <p class="calm-line">No agents match “{{ text().trim() }}”</p> }
        }
      </section>
    </div>
    @if (!view.narrow()) {
      <div class="foot">
        <button type="button" class="ib" aria-label="Collapse sidebar" title="Collapse sidebar (⌘\\)" (click)="view.toggleRail()">
          <svg aria-hidden="true" width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="2.5" width="12" height="11" rx="2"/><path d="M6 2.5v11M11 6.5 9.5 8l1.5 1.5"/></svg>
        </button>
      </div>
      <div class="split" [class.dragging]="dragging()" role="separator" aria-orientation="vertical" aria-label="Resize sidebar" tabindex="0" [attr.aria-valuenow]="view.sideWidth()" [attr.aria-valuemin]="WIDTH.min" [attr.aria-valuemax]="WIDTH.max"
        title="Drag to resize · double-click to reset" (pointerdown)="startResize($event)" (dblclick)="view.setWidth(null)"
        (keydown.arrowright)="$event.preventDefault(); view.setWidth(view.sideWidth() + 16)" (keydown.arrowleft)="$event.preventDefault(); view.setWidth(view.sideWidth() - 16)"></div>
    }
  `,
  styles: `
    :host { position: fixed; inset: 0 auto 0 0; z-index: 1; box-sizing: border-box; display: flex; flex-direction: column; background: var(--sidebar-bg); border-right: 1px solid var(--hairline); --icon-cut: var(--sidebar-bg); }
    :host(.narrow) { top: 52px; right: 0; border-right: 0; }
    button { font: inherit; color: inherit; cursor: default; }
    .head { flex: none; box-sizing: border-box; height: 52px; padding: 0 12px 0 14px; display: flex; align-items: center; border-bottom: 1px solid var(--hairline); }
    :host-context(.mac) .head { padding-left: 96px; }
    :host-context(.mac):host(.narrow) .head { padding-left: 14px; }
    .find { flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px; color: var(--text-3); border-radius: 6px; }
    .find:focus-within { color: var(--text-2); }
    .find svg { flex: none; }
    .find input { flex: 1; min-width: 0; height: 28px; padding: 0; border: 0; outline: 0; background: transparent; font: inherit; font-size: calc(13px * var(--text-scale, 1)); color: var(--text); }
    .find input::placeholder { color: var(--text-3); opacity: 1; }
    .list { flex: 1 1 0; min-height: 0; overflow: hidden auto; padding: 10px 10px 12px; display: flex; flex-direction: column; gap: 14px; }
    section { min-width: 0; display: flex; flex-direction: column; }
    .needs { gap: 6px; }
    .groups { gap: 2px; }
    h2 { display: flex; align-items: center; gap: 8px; min-height: 28px; margin: 0; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; }
    h2 .n { font-size: calc(11.5px * var(--text-scale, 1)); font-weight: 400; color: var(--st-needs-you); }
    .calm-line { margin: 0; min-height: 28px; display: flex; align-items: center; font-size: calc(12.5px * var(--text-scale, 1)); color: var(--text-3); overflow-wrap: anywhere; }
    .gh { position: relative; }
    .fold { width: 100%; height: 32px; box-sizing: border-box; padding: 0 10px 0 6px; display: flex; align-items: center; gap: 8px; border: 0; border-radius: 8px; background: transparent; text-align: left; }
    .gh:hover .fold, .gh.menu .fold { background: var(--hover); }
    .fold:focus-visible, .row:has(> .pick:focus-visible) { outline: 2px solid var(--accent); outline-offset: -2px; }
    .chev { flex: none; color: var(--text-3); transition: transform 140ms var(--ease); }
    .fold[aria-expanded='false'] .chev { transform: rotate(-90deg); }
    .gn { min-width: 0; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; }
    .mach { flex: 0 1000 auto; min-width: 0; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    .gn, .mach, .nm { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .sp { flex: 1; }
    .count { flex: none; display: flex; align-items: center; gap: 5px; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-2); font-variant-numeric: tabular-nums; }
    /* Its rows throb themselves. */
    .fold[aria-expanded='true'] .hmx-mark { animation: none; }
    .tick { color: var(--st-done); }
    /* + and ⋯ stand in the counts' place while the heading is pointed at. */
    .acts { position: absolute; top: 1px; right: 4px; display: flex; align-items: center; opacity: 0; pointer-events: none; }
    .gh:is(:hover, .menu) .acts, .gh:has(.acts :focus-visible) .acts { opacity: 1; pointer-events: auto; }
    .gh:is(:hover, .menu) .count, .gh:has(.acts :focus-visible) .count { visibility: hidden; }
    /* The workspace sidebar's own rows; icon and name stand under the workspace's. */
    .rows { padding: 2px 0 6px; display: flex; flex-direction: column; gap: 2px; }
    .row { position: relative; --icon-cut: var(--sidebar-bg); box-sizing: border-box; min-width: 0; min-height: 32px; padding: 0 10px 0 28px; display: flex; align-items: center; gap: 10px; border-radius: 8px; font-size: calc(13px * var(--text-scale, 1)); color: var(--text-2); }
    .row.asks { background: var(--needs-you-bg); --icon-cut: var(--needs-you-bg); color: var(--text); }
    .row:hover { background: var(--hover); --icon-cut: var(--hover); color: var(--text); }
    .row.on { background: var(--selected); --icon-cut: var(--selected); color: var(--text); }
    .row.mate { min-height: 28px; padding-left: 52px; gap: 8px; }
    .dot { flex: none; width: 7px; height: 7px; border-radius: 50%; background: var(--c, var(--icon-dim)); opacity: 0.55; }
    .dot[data-status='running'] { opacity: 1; animation: mate-pulse 1.8s ease-in-out infinite; }
    .pick { flex: 1; min-width: 0; align-self: stretch; padding: 0; display: flex; align-items: center; border: 0; background: transparent; color: inherit; font: inherit; text-align: left; outline: none; }
    .rename { flex: 1; min-width: 0; height: 22px; box-sizing: border-box; padding: 0 5px; margin-left: -6px; border: 1px solid var(--border); border-radius: 5px; outline: 0; background: var(--pane-bg); color: var(--text); font: inherit; }
    /* As on a workspace's tabs: over the row's right end while it is pointed at. */
    .x { position: absolute; top: 50%; right: 6px; translate: 0 -50%; display: grid; place-items: center; width: 18px; height: 18px; padding: 0; border: 0; border-radius: 5px; background: var(--icon-cut); color: var(--text-3); box-shadow: -8px 0 8px var(--icon-cut); opacity: 0; }
    .row:hover .x { opacity: 1; }
    .row:hover:has(> .x) > :is(.time, .ask) { visibility: hidden; }
    .x:hover { background: var(--hover-strong); color: var(--text); }
    .time { flex: none; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); font-variant-numeric: tabular-nums; }
    .time.warn { color: var(--st-needs-you); }
    .ask { flex: none; min-width: 16px; box-sizing: border-box; padding: 0 5px; border-radius: 999px; text-align: center; background: var(--st-needs-you); color: var(--on-needs-you); font-size: calc(11px * var(--text-scale, 1)); font-weight: 600; line-height: calc(16px * var(--text-scale, 1)); }
    .ib:hover { background: var(--button-hover); color: var(--text); }
    .foot { flex: none; display: flex; justify-content: flex-end; padding: 0 10px 12px; }
    .ib { display: grid; place-items: center; width: 28px; height: 28px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); }
    .ib:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .split { position: absolute; top: 0; bottom: 0; right: -3px; width: 6px; z-index: 5; cursor: col-resize; touch-action: none; outline: none; }
    .split::after { content: ''; position: absolute; inset: 0 2.5px; transition: background 120ms var(--ease); }
    .split:is(:hover, .dragging, :focus-visible)::after { background: var(--accent); }
    @media (prefers-reduced-motion: reduce) { .chev { transition: none; } .dot { animation: none !important; } }
  `,
})
export class OverviewSidebarComponent {
  readonly model = input.required<SidebarModel>();
  readonly host = input.required<OverviewHost>();
  readonly now = input(0);
  /** The added agents. */
  readonly agents = input<readonly AgentId[]>(AGENT_IDS);
  /** A remote box offers them all: `agents` is about this Mac. */
  protected readonly every = AGENT_IDS;
  readonly simulators = input(false);
  /** No answer goes anywhere just now. */
  readonly held = input(false);
  /** Cards whose answer is on its way. */
  readonly busy = input<ReadonlySet<string>>(new Set());
  /** What happened to an answer, by card. */
  readonly notes = input<ReadonlyMap<string, string>>(new Map());

  readonly open = output<WorkRow | NeedCard>();
  /** Go to that agent's tab. */
  readonly jump = output<string>();
  readonly reply = output<{ card: NeedCard; reply: Reply }>();
  readonly approve = output<NeedCard>();
  readonly openTicket = output<NeedCard>();
  readonly closeTab = output<WorkRow>();
  readonly tabMenu = output<{ ev: MouseEvent; row: WorkRow }>();
  readonly openWorkspace = output<string>();
  readonly create = output<{ workspaceId: string; kind: NewAgentKind }>();
  readonly createSim = output<string>();
  readonly addAgent = output<void>();
  readonly menuOpened = output<void>();

  protected readonly view = inject(OverviewViewService);
  protected readonly heats = inject(HeatService);
  protected readonly WIDTH = WIDTH;
  private readonly box = viewChild.required<ElementRef<HTMLInputElement>>('box');
  protected readonly text = signal('');
  protected readonly searching = computed(() => !!this.text().trim());
  protected readonly pointer = signal(false);
  protected readonly keyboard = signal(false);
  protected readonly dragging = signal(false);
  /** As it is, except under the pointer or the keyboard: there it stays as it was. */
  protected readonly shown = linkedSignal<{ next: Shown; text: string; held: boolean }, Shown>({
    source: () => {
      const m = search(this.model(), this.text());
      const all = this.searching();
      return { next: { needs: m.needs, groups: m.groups.map((g) => ({ ...g, folded: !all && this.view.isFolded(g.ws.id) })) }, text: this.text(), held: this.pointer() || this.keyboard() };
    },
    computation: (s, prev) => (s.held && prev && prev.source.text === s.text ? hold(prev.value, s.next) : s.next),
  });

  private readonly list = viewChild.required<ElementRef<HTMLElement>>('list');
  private readonly groups = viewChild.required<ElementRef<HTMLElement>>('groups');
  protected readonly maxName = 80;
  private readonly rename = viewChild<ElementRef<HTMLInputElement>>('rename');
  /** The pointer is on the workspaces. */
  protected onRows = false;

  constructor() {
    inject(DestroyRef).onDestroy(() => this.stopDrag?.());
    effect(() => {
      const box = this.rename()?.nativeElement;
      box?.focus();
      box?.select();
    });
    // Cards come and go above the rows: the one under the pointer stays there.
    let top: number | null = null;
    afterRenderEffect(() => {
      this.shown();
      this.notes();
      const now = this.groups().nativeElement.offsetTop;
      if (this.onRows && top !== null && now !== top) this.list().nativeElement.scrollTop += now - top;
      top = now;
    });
  }

  /** ⌘F. */
  find(): void {
    this.box().nativeElement.focus();
    this.box().nativeElement.select();
  }

  /** With text in it the box takes Esc; empty, Esc closes Overview. */
  protected clear(e: Event): void {
    if (!this.text()) return;
    e.preventDefault();
    this.text.set('');
  }

  protected byKeyboard(e: Event): boolean {
    return (e.target as HTMLElement).matches(':focus-visible');
  }

  /** While searching all are open. */
  protected fold(g: ShownGroup): void {
    if (!this.searching()) this.view.setFold(g.ws.id, !g.folded);
  }

  /** Its ⌘N, in the workspace of the open agent (`OverviewComponent.pickTab`). */
  protected hint(g: ShownGroup, r: WorkRow): string {
    if (!g.rows.some((x) => x.agent && this.view.panel() === x.agent.id)) return '';
    const i = numbered(g.rows).indexOf(r);
    return i >= 0 && i < 9 ? ` · ⌘${i + 1}` : '';
  }

  protected isOn(r: WorkRow | NeedCard): boolean {
    return this.view.shows(r);
  }

  protected startResize(e: PointerEvent): void {
    if (e.button !== 0) return;
    e.preventDefault();
    this.stopDrag?.();
    const [x0, w0] = [e.clientX, this.view.sideWidth()];
    const move = (ev: PointerEvent) => this.view.setWidth(w0 + ev.clientX - x0);
    const ends = ['pointerup', 'pointercancel'];
    this.stopDrag = () => {
      window.removeEventListener('pointermove', move);
      for (const end of ends) window.removeEventListener(end, this.stopDrag!);
      this.dragging.set(false);
      this.stopDrag = undefined;
    };
    this.dragging.set(true);
    window.addEventListener('pointermove', move);
    for (const end of ends) window.addEventListener(end, this.stopDrag);
  }
  private stopDrag: (() => void) | undefined;
}
