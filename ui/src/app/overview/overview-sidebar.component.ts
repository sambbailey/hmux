import { afterRenderEffect, ChangeDetectionStrategy, Component, computed, DestroyRef, ElementRef, inject, input, linkedSignal, output, signal, viewChild } from '@angular/core';
import { AgentIconComponent } from '../agent-icon.component';
import { AGENT_IDS } from '../agent-setup.service';
import { AgentId, NewAgentKind } from '../api.service';
import { BurnerAnchorDirective } from '../burner-popup';
import { BurnerRowComponent } from '../burner-row.component';
import { HeatService } from '../heat.service';
import { NewAgentMenuComponent } from '../new-agent-menu.component';
import type { Reply } from '../open-question';
import { WorkspaceTileComponent } from '../workspace-tile.component';
import { GroupMenuComponent } from './group-menu.component';
import { NeedCardComponent } from './need-card.component';
import type { OverviewHost } from './overview.component';
import { OverviewViewService, WIDTH } from './overview-view.service';
import { Group, hold, NeedCard, search, Shown, ShownGroup, SidebarModel, WorkRow } from './sidebar-model';

/** Every agent, by workspace; what needs the owner on top (docs/design/overview-mock.html). */
@Component({
  selector: 'hmx-overview-sidebar',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [AgentIconComponent, BurnerAnchorDirective, BurnerRowComponent, GroupMenuComponent, NeedCardComponent, NewAgentMenuComponent, WorkspaceTileComponent],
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
          <div class="group" [attr.data-ws]="g.ws.id" [class.calm]="!g.counts.quiet && !g.counts.working && !g.counts.done">
            <div class="gh" [class.menu]="plus.open() || more.open()">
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
                <hmx-group-menu #more [name]="g.ws.name" [canClear]="g.counts.done > 0" (openWorkspace)="openWorkspace.emit(g.ws.id)" (clear)="clearDone.emit(g); cleared.update(plus1)" />
              </span>
            </div>
            @if (!g.folded) {
              <div class="rows">
                @for (r of rowsOf(g); track r.key) {
                  <div class="row" [class.on]="isOn(r)" [class.dim]="r.state === 'idle'" (click)="open.emit(r)" (dblclick)="r.agent && jump.emit(r.agent.id)">
                    <button type="button" class="pick" [attr.data-agent]="r.agent?.id" [attr.aria-pressed]="isOn(r)">
                      <span class="ic">
                        @if (r.agent; as a) {
                          <hmx-agent-icon [agent]="a" [connecting]="false" [heat]="heats.tabHeat(a)" />
                        } @else {
                          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true"><rect x="2" y="3" width="12" height="10" rx="2" stroke="currentColor" stroke-width="1.6"/><path d="M5 7h6M5 10h3.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/></svg>
                        }
                      </span>
                      <span class="txt">
                        <span class="nm" [title]="r.title">{{ r.title }}</span>
                        <span class="line">{{ r.line }}</span>
                      </span>
                    </button>
                    @if (r.agent; as a) {
                      @let subs = host().burners(a);
                      @let over = host().finished(a);
                      @if (subs.length || over) { <hmx-burner-row [burners]="subs" [finished]="over" [hmxBurnerAnchor]="a.id" /> }
                    }
                    <span class="meta mono"><span [class.warn]="r.state === 'quiet'">{{ r.time }}</span><span>{{ r.ticket?.t?.label }}</span></span>
                  </div>
                }
                @if (g.idle.length && !searching()) {
                  <button type="button" class="idle" [attr.aria-expanded]="idleOpen().has(g.ws.id)" (click)="toggleIdle(g.ws.id)">{{ g.idle.length }} idle</button>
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
    :is(.fold, .idle):focus-visible, .row:has(> .pick:focus-visible) { outline: 2px solid var(--accent); outline-offset: -2px; }
    .chev { flex: none; color: var(--text-3); transition: transform 140ms var(--ease); }
    .fold[aria-expanded='false'] .chev { transform: rotate(-90deg); }
    .gn { min-width: 0; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; }
    .calm .gn { color: var(--text-3); }
    .mach { flex: 0 1000 auto; min-width: 0; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    .gn, .mach, .nm, .line { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .sp { flex: 1; }
    .count { flex: none; display: flex; align-items: center; gap: 5px; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-2); font-variant-numeric: tabular-nums; }
    .tick { color: var(--st-done); }
    /* + and ⋯ stand in the counts' place while the heading is pointed at. */
    .acts { position: absolute; top: 1px; right: 4px; display: flex; align-items: center; opacity: 0; pointer-events: none; }
    .gh:is(:hover, .menu) .acts, .gh:has(.acts :focus-visible) .acts { opacity: 1; pointer-events: auto; }
    .gh:is(:hover, .menu) .count, .gh:has(.acts :focus-visible) .count { visibility: hidden; }
    .rows { padding-left: 8px; display: flex; flex-direction: column; }
    .row { box-sizing: border-box; min-width: 0; padding: 8px 10px; display: flex; align-items: center; gap: 10px; border-radius: 8px; }
    .row:hover { background: var(--hover); --icon-cut: var(--hover); }
    .row.on { background: var(--selected); --icon-cut: var(--selected); }
    .pick { flex: 1; min-width: 0; padding: 0; display: flex; align-items: flex-start; gap: 10px; border: 0; background: transparent; text-align: left; outline: none; }
    .ic { flex: none; display: grid; place-items: center; width: 16px; height: 19px; color: var(--text-2); }
    .txt { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
    .nm { font-size: calc(13px * var(--text-scale, 1)); font-weight: 500; }
    .dim .nm { color: var(--text-2); }
    .line { min-height: 17px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .meta { flex: none; align-self: stretch; display: flex; flex-direction: column; justify-content: space-between; align-items: flex-end; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); font-variant-numeric: tabular-nums; }
    .warn { color: var(--st-needs-you); }
    .idle { align-self: flex-start; height: 28px; margin-left: 28px; padding: 0 8px; border: 0; border-radius: 6px; background: transparent; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .idle:hover, .ib:hover { background: var(--button-hover); color: var(--text); }
    .foot { flex: none; display: flex; justify-content: flex-end; padding: 0 10px 12px; }
    .ib { display: grid; place-items: center; width: 28px; height: 28px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); }
    .ib:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .split { position: absolute; top: 0; bottom: 0; right: -3px; width: 6px; z-index: 5; cursor: col-resize; touch-action: none; outline: none; }
    .split::after { content: ''; position: absolute; inset: 0 2.5px; transition: background 120ms var(--ease); }
    .split:is(:hover, .dragging, :focus-visible)::after { background: var(--accent); }
    @media (prefers-reduced-motion: reduce) { .chev { transition: none; } }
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
  readonly openWorkspace = output<string>();
  readonly create = output<{ workspaceId: string; kind: NewAgentKind }>();
  readonly createSim = output<string>();
  readonly addAgent = output<void>();
  readonly menuOpened = output<void>();
  readonly clearDone = output<Group>();

  protected readonly view = inject(OverviewViewService);
  protected readonly heats = inject(HeatService);
  protected readonly WIDTH = WIDTH;
  private readonly box = viewChild.required<ElementRef<HTMLInputElement>>('box');
  protected readonly text = signal('');
  protected readonly searching = computed(() => !!this.text().trim());
  protected readonly pointer = signal(false);
  protected readonly keyboard = signal(false);
  protected readonly idleOpen = signal<ReadonlySet<string>>(new Set());
  protected readonly dragging = signal(false);
  /** Cleared by hand: those rows go at once, also under the pointer. */
  protected readonly cleared = signal(0);
  protected readonly plus1 = (n: number) => n + 1;

  /** As it is, except under the pointer or the keyboard: there it stays as it was. */
  protected readonly shown = linkedSignal<{ next: Shown; text: string; held: boolean; cleared: number; folds: Readonly<Record<string, boolean>> }, Shown>({
    source: () => {
      const m = search(this.model(), this.text());
      const all = this.searching();
      return { next: { needs: m.needs, groups: m.groups.map((g) => ({ ...g, folded: !all && this.view.isFolded(g) })) }, text: this.text(), held: this.pointer() || this.keyboard(), cleared: this.cleared(), folds: this.view.folds() };
    },
    computation: (s, prev) => (s.held && prev && prev.source.text === s.text && prev.source.cleared === s.cleared ? hold(prev.value, s.next, s.text.trim() ? {} : s.folds) : s.next),
  });

  private readonly list = viewChild.required<ElementRef<HTMLElement>>('list');
  private readonly groups = viewChild.required<ElementRef<HTMLElement>>('groups');
  /** The pointer is on the workspaces. */
  protected onRows = false;

  constructor() {
    inject(DestroyRef).onDestroy(() => this.stopDrag?.());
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

  protected rowsOf(g: ShownGroup): WorkRow[] {
    return this.searching() || this.idleOpen().has(g.ws.id) ? [...g.rows, ...g.idle] : g.rows;
  }

  protected toggleIdle(id: string): void {
    this.idleOpen.update((s) => new Set(s.has(id) ? [...s].filter((x) => x !== id) : [...s, id]));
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
