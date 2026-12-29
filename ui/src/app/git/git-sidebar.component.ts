import { ChangeDetectionStrategy, Component, ElementRef, OnDestroy, computed, effect, inject, input, model, output, signal, untracked } from '@angular/core';
import { HmuxApi, type BranchDto, type GitStatusDto, type GraphDto, type MergePreviewDto, type StashDto, type TagDto, type TicketDto } from '../api.service';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import { stateLabel } from '../board/ticket-drawer.component';
import { ago } from '../notifications.service';
import { GitViewService } from './git-view.service';
import { ticketLabel } from '../board/ticket-card.component';

interface MenuItem {
  label: string;
  danger?: boolean;
  run: () => void;
}

type Section = 'local' | 'remote' | 'tags' | 'stashes';

/**
 * The Git view's left column: a filter and the Local (ticket branches named
 * by their ticket), Remote, Tags and Stashes sections, each folding away, with
 * multi-select, right-click menu, rename, delete (with Undo), merge, switch
 * and a + for a new branch. The view owns the data and reloads on `changed`.
 */
@Component({
  selector: 'hmx-git-sidebar',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ConfirmDialogComponent],
  host: {
    '(window:click)': 'menu.set(null)',
    '(window:contextmenu)': 'onWindowContext($event)',
    '(window:keydown.escape)': 'menu.set(null)',
    '(keydown.escape)': 'onEscape($event)',
  },
  template: `
    <nav class="branches" aria-label="Branches">
      @if (graph(); as g) {
        <div class="bfilter">
          <input type="search" class="bfin" placeholder="Filter branches" aria-label="Filter branches" autocomplete="off" spellcheck="false" [value]="filter()" (input)="filter.set($any($event.target).value)" (keydown.escape)="clearFilter($event)" />
          @if (filtering()) { <span class="bfc mono" role="status">{{ filterCount() }} {{ filterCount() === 1 ? 'match' : 'matches' }}</span> }
        </div>
        @if (mergeConflicts(); as files) {
          <div class="bmerge" role="alert">
            <strong>Merge has conflicts</strong>
            <ul class="mono">
              @for (f of files; track f) { <li>{{ f }}</li> }
            </ul>
            <span class="muted">Resolve them in the working tree, or abort to go back.</span>
            <button type="button" class="bbtn danger" [disabled]="busyMerge()" (click)="abortMerge()">Abort merge</button>
          </div>
        }
        @if (filtering() && !filterCount()) { <div class="bnone">No matches</div> }
        @if (shownLocal().length || shownTickets().length || !filtering()) {
        <div class="sh">
          <button type="button" class="shb" [attr.aria-expanded]="open('local')" (click)="svc.toggleSection('local')">
            <svg class="chev" width="10" height="10" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 6l3 3 3-3"/></svg>
            <span class="shn">Local</span><span class="shc mono">{{ shownLocal().length + shownTickets().length }}</span>
          </button>
          <button type="button" class="plus" aria-label="New branch" title="New branch from HEAD" (click)="svc.askNewBranch(null, $any($event.currentTarget))">
            <svg width="10" height="10" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="M8 3v10M3 8h10"/></svg>
          </button>
        </div>
        @if (open('local')) {
          @for (b of shownLocal(); track b.name) {
            <div class="brw">
              @if (renaming() === b.name) {
                <input type="text" class="bren-in mono" aria-label="New branch name" spellcheck="false" autocomplete="off" [value]="b.name" (keydown.enter)="commitRename(b, $any($event.target).value)" (keydown.escape)="cancelRename($event)" (blur)="cancelRename()" />
              } @else {
                <button type="button" class="br" [class.on]="selectedBranch() === b.name" [class.picked]="picked().has(b.name)" [class.merged]="isMerged(b)" [class.busy]="switching() === b.name" [title]="rowTitle(b)" (click)="onBranchClick(b, $event)" (dblclick)="onBranchOpen(b.name, b)" (keydown.enter)="onBranchEnter(b.name, b, $event)" (contextmenu)="onBranchContext(b, $event)">
                  <svg class="bg" width="12" height="12" viewBox="0 0 16 16" fill="none" [attr.stroke]="branchColor(b)" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><circle cx="4.5" cy="3.5" r="1.6"/><circle cx="4.5" cy="12.5" r="1.6"/><circle cx="11.5" cy="5.5" r="1.6"/><path d="M4.5 5.1v5.8M11.5 7.1c0 2.4-3 2.4-7 3.4"/></svg>
                  <span class="bn">{{ b.name }}</span>
                  @if (b.current) { <span class="cur">HEAD</span> }
                  <span class="bc mono">{{ counts(b) }}</span>
                </button>
              }
            </div>
          }
          @for (tb of shownTickets(); track tb.b.name) {
            <div class="brw">
              @if (renaming() === tb.b.name) {
                <input type="text" class="bren-in mono" aria-label="New branch name" spellcheck="false" autocomplete="off" [value]="tb.b.name" (keydown.enter)="commitRename(tb.b, $any($event.target).value)" (keydown.escape)="cancelRename($event)" (blur)="cancelRename()" />
              } @else {
                <button type="button" class="br" [class.on]="selectedBranch() === tb.b.name" [class.picked]="picked().has(tb.b.name)" [class.merged]="isMerged(tb.b)" [class.busy]="switching() === tb.b.name" [title]="ticketTitle(tb)" (click)="onBranchClick(tb.b, $event)" (dblclick)="onBranchOpen(tb.b.name, tb.b)" (keydown.enter)="onBranchEnter(tb.b.name, tb.b, $event)" (contextmenu)="onBranchContext(tb.b, $event)">
                  <svg class="bg" width="12" height="12" viewBox="0 0 16 16" fill="none" [attr.stroke]="branchColor(tb.b)" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><circle cx="4.5" cy="3.5" r="1.6"/><circle cx="4.5" cy="12.5" r="1.6"/><circle cx="11.5" cy="5.5" r="1.6"/><path d="M4.5 5.1v5.8M11.5 7.1c0 2.4-3 2.4-7 3.4"/></svg>
                  <span class="bn">{{ label(tb.t) }}</span>
                  <span class="bs">{{ state(tb.t) }}</span>
                  @if (tb.b.current) { <span class="cur">HEAD</span> }
                  <span class="bc mono">{{ counts(tb.b) }}</span>
                </button>
              }
            </div>
          }
        }
        }
        @if (shownRemote().length || (!filtering() && remoteBranches().length)) {
          <div class="sh">
            <button type="button" class="shb" [attr.aria-expanded]="open('remote')" (click)="svc.toggleSection('remote')">
              <svg class="chev" width="10" height="10" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 6l3 3 3-3"/></svg>
              <span class="shn">Remote</span><span class="shc mono">{{ shownRemote().length }}</span>
            </button>
          </div>
          @if (open('remote')) {
            @for (b of shownRemote(); track b.name) {
              <div class="brw">
                <button type="button" class="br" [class.on]="selectedBranch() === b.name" [class.busy]="switching() === localName(b)" [title]="b.name" (click)="pickBranch.emit(b)" (dblclick)="onBranchOpen(localName(b), undefined, b)" (keydown.enter)="onBranchEnter(localName(b), null, $event, b)" (contextmenu)="onRemoteContext(b, $event)">
                  <svg class="bg" width="12" height="12" viewBox="0 0 16 16" fill="none" [attr.stroke]="'var(--text-3)'" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><circle cx="4.5" cy="3.5" r="1.6"/><circle cx="4.5" cy="12.5" r="1.6"/><circle cx="11.5" cy="5.5" r="1.6"/><path d="M4.5 5.1v5.8M11.5 7.1c0 2.4-3 2.4-7 3.4"/></svg>
                  <span class="bn">{{ b.name }}</span>
                </button>
              </div>
            }
          }
        }
        @if (shownTags().length || (!filtering() && tagList().length)) {
          <div class="sh">
            <button type="button" class="shb" [attr.aria-expanded]="open('tags')" (click)="svc.toggleSection('tags')">
              <svg class="chev" width="10" height="10" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 6l3 3 3-3"/></svg>
              <span class="shn">Tags</span><span class="shc mono">{{ shownTags().length }}</span>
            </button>
          </div>
          @if (open('tags')) {
            @for (t of shownTags(); track t.name) {
              <div class="brw">
                <button type="button" class="br tg" [title]="t.name" (click)="pickTag.emit(t)">
                  <span class="dia" aria-hidden="true">◇</span>
                  <span class="bn">{{ t.name }}</span>
                  <span class="bc mono">{{ t.hash.slice(0, 7) }}</span>
                </button>
              </div>
            }
          }
        }
        @if (shownStashes().length || (!filtering() && stashes().length)) {
          <div class="sh">
            <button type="button" class="shb" [attr.aria-expanded]="open('stashes')" (click)="svc.toggleSection('stashes')">
              <svg class="chev" width="10" height="10" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 6l3 3 3-3"/></svg>
              <span class="shn">Stashes</span><span class="shc mono">{{ shownStashes().length }}</span>
            </button>
          </div>
          @if (open('stashes')) {
            @for (s of shownStashes(); track s.hash) {
              <div class="brw">
                <button type="button" class="br st" [class.on]="selectedStash() === s.hash" [title]="s.name + ' · ' + s.message" (click)="onStashClick(s)" (dblclick)="svc.stashApply(workspaceId(), s, false)" (contextmenu)="onStashContext(s, $event)">
                  <span class="dia" aria-hidden="true">▣</span>
                  <span class="bn">{{ s.message }}</span>
                  <span class="sbr">{{ s.branch }}</span>
                  <span class="bc mono">{{ stashAgo(s) }}</span>
                </button>
              </div>
            }
          }
        }
      }
    </nav>
    @if (mergePlan(); as m) {
      <hmx-confirm-dialog [title]="'Merge ' + m.source + ' into ' + m.target + '?'" [body]="mergeBody(m)" [items]="[{ label: m.source + ' → ' + m.target, note: m.commits + (m.commits === 1 ? ' commit' : ' commits') }]" confirmLabel="Merge" (confirmed)="confirmMerge()" (cancelled)="mergePlan.set(null)" />
    }
    @if (confirming(); as c) {
      <hmx-confirm-dialog [title]="confirmTitle()" [body]="confirmBody()" [items]="c" [confirmLabel]="pendingRemote ? 'Delete from remote' : 'Delete'" [danger]="true" (confirmed)="confirmDelete()" (cancelled)="confirming.set(null)" />
    }
    @if (svc.dropAsk(); as d) {
      <hmx-confirm-dialog [title]="'Drop ' + d.name + '?'" body="Its changes are lost." [items]="[{ label: d.message }]" confirmLabel="Drop" [danger]="true" (confirmed)="confirmDrop(d)" (cancelled)="svc.dropAsk.set(null)" />
    }
    @if (menu(); as m) {
      <div class="bmenu hmx-pop" role="menu" [style.left.px]="m.x" [style.top.px]="m.y" (click)="$event.stopPropagation()">
        @for (it of m.items; track it.label) {
          @if (it.danger && !$first) { <div class="msep"></div> }
          <button type="button" role="menuitem" class="mi" [class.danger]="it.danger" (click)="runItem(it)">{{ it.label }}</button>
        }
      </div>
    }
  `,
  styles: `
    :host { display: block; min-width: 0; min-height: 0; overflow: hidden; }
    button { font: inherit; color: inherit; cursor: default; }
    :is(button, [tabindex]):focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .mono { font-family: var(--font-mono); }
    .muted { color: var(--text-3); }
    .branches { box-sizing: border-box; height: 100%; background: var(--nav-bg); padding: 8px 6px; overflow: auto; display: flex; flex-direction: column; gap: 1px; }
    .sh { display: flex; align-items: center; margin-top: 8px; padding: 0 2px; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .shb { flex: 1; min-width: 0; display: flex; align-items: center; gap: 6px; min-height: 24px; padding: 0 6px; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); text-align: left; }
    .shb:hover { background: var(--hover); color: var(--text-2); }
    .shc { font-size: calc(10.5px * var(--text-scale, 1)); }
    .chev { flex: none; transition: transform 140ms var(--ease); }
    .shb[aria-expanded='false'] .chev { transform: rotate(-90deg); }
    .plus { flex: none; width: 24px; height: 24px; display: grid; place-items: center; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); opacity: 0; }
    .sh:hover .plus, .plus:focus-visible { opacity: 1; }
    .plus:hover { background: var(--hover-strong); color: var(--text); }
    .dia { flex: none; width: 12px; text-align: center; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); line-height: 1; }
    .brw { position: relative; display: flex; align-items: center; }
    .br { flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px; min-height: 28px; padding: 0 8px; border: 0; border-radius: 6px; background: transparent; color: var(--text-2); text-align: left; font-size: calc(12.5px * var(--text-scale, 1)); }
    .br:hover { background: var(--hover-strong); }
    .br.on, .br.picked { background: var(--selected); color: var(--text); }
    .br.picked { background: var(--row-active); }
    .bmenu { position: fixed; z-index: 50; min-width: 200px; padding: 4px; }
    .mi { display: flex; align-items: center; width: 100%; min-height: 28px; padding: 0 10px; border: 0; border-radius: 6px; background: transparent; color: var(--text-2); text-align: left; font-size: calc(12.5px * var(--text-scale, 1)); }
    .mi:hover { background: var(--hover-strong); color: var(--text); }
    .mi.danger { color: var(--danger); }
    .msep { height: 1px; margin: 4px 6px; background: var(--hairline); }
    .br.merged { color: var(--text-3); }
    .br.busy { opacity: 0.5; }
    .bren-in { flex: 1; min-width: 0; height: 26px; margin: 0 2px; padding: 0 8px; border: 1px solid var(--focus-border); border-radius: 6px; background: var(--input-bg); color: var(--text); font-size: calc(12px * var(--text-scale, 1)); }
    .bbtn { min-height: 24px; padding: 0 9px; border: 1px solid var(--border); border-radius: 6px; background: transparent; color: var(--text-2); font-size: calc(11.5px * var(--text-scale, 1)); }
    .bbtn:hover:not(:disabled) { background: var(--button-hover); color: var(--text); }
    .bbtn.danger { border-color: var(--danger-line); color: var(--danger); }
    .bg { flex: none; }
    .bn { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .bn + :is(.cur, .bc) { margin-left: auto; }
    .st .bn { flex: 1 1 auto; }
    .sbr { flex: none; max-width: 64px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .bs { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .cur { font-size: calc(10.5px * var(--text-scale, 1)); color: var(--text-3); }
    .bfilter { position: relative; display: flex; align-items: center; margin: 0 2px 4px; }
    .bfin { flex: 1; min-width: 0; height: 26px; padding: 0 8px; border: 1px solid var(--border); border-radius: 6px; background: var(--input-bg); color: var(--text); font: inherit; font-size: calc(12px * var(--text-scale, 1)); }
    .bfin:focus-visible { outline: 2px solid var(--accent); outline-offset: -1px; }
    .bfc { position: absolute; right: 24px; color: var(--text-3); font-size: calc(10.5px * var(--text-scale, 1)); pointer-events: none; }
    .bmerge { display: flex; flex-direction: column; gap: 6px; margin: 2px 2px 8px; padding: 8px 10px; border: 1px solid var(--danger-line); border-radius: 8px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); }
    .bmerge ul { margin: 0; padding: 0 0 0 14px; overflow-wrap: anywhere; font-size: calc(11.5px * var(--text-scale, 1)); }
    .bmerge .bbtn { align-self: flex-start; }
    .bnone { padding: 8px 10px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .bc:empty { display: none; }
    .bc { margin-left: auto; flex: none; color: var(--text-3); font-size: calc(10.5px * var(--text-scale, 1)); }
  `,
})
export class GitSidebarComponent implements OnDestroy {
  readonly workspaceId = input.required<string>();
  readonly graph = input.required<GraphDto | null>();
  readonly status = input.required<GitStatusDto | null>();
  readonly tickets = input.required<TicketDto[]>();
  readonly selectedBranch = input.required<string | null>();
  /** Branch name → its lane color in the graph. */
  readonly colors = input.required<Map<string, string>>();
  /** Conflicted files of a merge in progress, else null. The view loads it; a merge here sets it. */
  readonly mergeConflicts = model<string[] | null>(null);
  /** Hash of the stash open in the detail pane, if any. */
  readonly selectedStash = input<string | null>(null);
  readonly pickBranch = output<BranchDto>();
  /** A tag was clicked: the view selects its commit. */
  readonly pickTag = output<TagDto>();
  /** A stash row was clicked: the view opens it in the detail. */
  readonly pickStash = output<StashDto>();
  /** A rename, delete, merge or switch happened: reload. */
  readonly changed = output<void>();
  /** The open branch was renamed (`to` is the new name) or deleted (`to` is null). */
  readonly retarget = output<{ from: string; to: string | null }>();

  protected readonly svc = inject(GitViewService);
  private readonly api = inject(HmuxApi);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private alive = true;

  private stashSeq = 0;
  private stashWs: string | null = null;

  constructor() {
    // Load the stashes on open, per workspace, and after any git change. A failed load keeps the last list, quietly.
    effect(() => {
      const ws = this.workspaceId();
      this.svc.tick();
      untracked(() => {
        // A drop confirm belongs to one workspace's stash.
        if (this.stashWs !== null && this.stashWs !== ws) this.svc.dropAsk.set(null);
        this.stashWs = ws;
        void this.loadStashes(ws);
      });
    });
  }

  ngOnDestroy(): void {
    this.alive = false;
  }

  private async loadStashes(ws: string): Promise<void> {
    const seq = ++this.stashSeq;
    try {
      const list = await this.api.gitStashList(ws);
      if (this.alive && seq === this.stashSeq) {
        this.svc.stashes.set(list);
        // The stash a drop confirm waits on is gone: confirming would drop a stale hash.
        const ask = this.svc.dropAsk();
        if (ask && !list.some((s) => s.hash === ask.hash)) this.svc.dropAsk.set(null);
      }
    } catch {
      // Background load: stay quiet.
    }
  }

  protected stashAgo(s: StashDto): string {
    return ago(s.timeSecs * 1000, Date.now());
  }

  protected onStashClick(s: StashDto): void {
    this.menu.set(null);
    this.picked.set(this.emptySet);
    this.pickStash.emit(s);
  }

  protected onStashContext(s: StashDto, e: MouseEvent): void {
    e.preventDefault();
    this.ownContext = e;
    const ws = this.workspaceId();
    this.menu.set({
      x: e.clientX,
      y: e.clientY,
      items: [
        { label: 'Apply', run: () => void this.svc.stashApply(ws, s, false) },
        { label: 'Pop', run: () => void this.svc.stashApply(ws, s, true) },
        { label: 'Drop', danger: true, run: () => this.svc.dropAsk.set(s) },
      ],
    });
  }

  protected confirmDrop(s: StashDto): void {
    this.svc.dropAsk.set(null);
    // A failed stash reload can leave a stale confirm: drop only a stash still listed.
    if (!this.svc.stashes().some((x) => x.hash === s.hash)) return;
    void this.svc.stashDrop(this.workspaceId(), s);
  }

  protected ticketTitle(tb: { b: BranchDto; t: TicketDto }): string {
    const base = `${tb.b.name} · ${tb.t.title}`;
    return this.isMerged(tb.b) ? `${base} · merged into ${this.graph()?.defaultBranch}` : base;
  }

  private readonly ticketByBranch = computed(() => new Map(this.tickets().filter((t) => t.branch).map((t) => [t.branch!, t])));

  protected readonly localBranches = computed(() => {
    const g = this.graph();
    if (!g) return [];
    const byTicket = this.ticketByBranch();
    return g.branches
      .filter((b) => !b.remote && !byTicket.has(b.name))
      .sort((a, b) => Number(b.name === g.defaultBranch) - Number(a.name === g.defaultBranch) || Number(b.current) - Number(a.current) || b.timeSecs - a.timeSecs);
  });
  protected readonly ticketBranches = computed(() => {
    const byTicket = this.ticketByBranch();
    return (this.graph()?.branches ?? [])
      .filter((b) => !b.remote && byTicket.has(b.name))
      .map((b) => ({ b, t: byTicket.get(b.name)! }))
      .sort((a, b) => b.t.id - a.t.id);
  });
  /** Remote branches, without the remote's own HEAD pointer. */
  protected readonly remoteBranches = computed(() => (this.graph()?.branches ?? []).filter((b) => b.remote && !b.name.endsWith('/HEAD')));
  protected readonly tagList = computed(() => [...(this.graph()?.tags ?? [])].sort((a, b) => b.timeSecs - a.timeSecs));

  /** Sidebar filter text. */
  protected readonly filter = signal('');
  private readonly needle = computed(() => this.filter().trim().toLowerCase());
  protected readonly filtering = computed(() => !!this.needle());
  protected readonly shownLocal = computed(() => this.localBranches().filter((b) => this.hit(b.name)));
  protected readonly shownTickets = computed(() => this.ticketBranches().filter(({ b, t }) => this.hit(b.name, `t-${t.id}`, t.title)));
  protected readonly shownRemote = computed(() => this.remoteBranches().filter((b) => this.hit(b.name)));
  protected readonly shownTags = computed(() => this.tagList().filter((t) => this.hit(t.name)));
  protected readonly stashes = this.svc.stashes;
  protected readonly shownStashes = computed(() => this.stashes().filter((s) => this.hit(s.message, s.branch, s.name)));
  protected readonly filterCount = computed(() => this.shownLocal().length + this.shownTickets().length + this.shownRemote().length + this.shownTags().length + this.shownStashes().length);

  /** A section's rows show unless it is folded; a filter shows its matches regardless. */
  protected open(section: Section): boolean {
    return this.filtering() || !this.svc.collapsed()[section];
  }

  /** True with no filter, or when any of the texts contains it (case-insensitive). */
  private hit(...texts: string[]): boolean {
    const n = this.needle();
    return !n || texts.some((t) => t.toLowerCase().includes(n));
  }

  protected clearFilter(e: Event): void {
    if (!this.filter()) return;
    e.stopPropagation();
    this.filter.set('');
    (e.target as HTMLInputElement).value = '';
  }

  protected state(t: TicketDto): string {
    return stateLabel(t.state);
  }

  protected branchColor(b: BranchDto): string {
    return this.colors().get(b.name) ?? 'var(--text-3)';
  }

  protected readonly emptySet: ReadonlySet<string> = new Set();
  /** Ticked local branches (a set of names). */
  protected readonly picked = signal<ReadonlySet<string>>(this.emptySet);
  private anchor: string | null = null;
  /** Branches awaiting the confirm modal, as dialog rows. */
  protected readonly confirming = signal<{ label: string; note?: string }[] | null>(null);
  private pendingNames: string[] = [];
  /** The pending delete is of a remote branch (`git push --delete`). */
  protected pendingRemote = false;
  /** Last batch deleted, for Undo. */
  protected readonly deleted = signal<{ name: string; hash: string }[]>([]);

  /** Not the checked-out branch and not the default branch. */
  protected selectable(b: BranchDto): boolean {
    return !b.remote && !b.current && b.name !== this.graph()?.defaultBranch;
  }

  /** The open right-click menu: viewport position and its items. */
  protected readonly menu = signal<{ x: number; y: number; items: MenuItem[] } | null>(null);
  /** The right-click that opened `menu`, so the window listener lets it be. */
  private ownContext: Event | null = null;

  /** Any other right-click (here or in the commit log) closes this menu. */
  protected onWindowContext(e: Event): void {
    if (e !== this.ownContext) this.menu.set(null);
  }

  /** Plain click opens the branch; Ctrl/Cmd+click toggles it in the selection; Shift+click selects a range. */
  protected onBranchClick(b: BranchDto, e: MouseEvent): void {
    this.menu.set(null);
    if (!this.selectable(b) || !(e.ctrlKey || e.metaKey || e.shiftKey)) {
      this.picked.set(this.emptySet);
      this.anchor = null;
      this.pickBranch.emit(b);
      return;
    }
    this.toggleSelect(b, e);
  }

  /** Ctrl/Cmd toggles a branch in the selection; Shift selects a range from the anchor. */
  private toggleSelect(b: BranchDto, e: MouseEvent): void {
    const order = [...this.shownLocal(), ...this.shownTickets().map((x) => x.b)].filter((x) => this.selectable(x)).map((x) => x.name);
    const next = new Set(this.picked());
    // The branch opened by a plain click is the implicit start of a new selection.
    const open = this.selectedBranch();
    if (!next.size && open && open !== b.name && order.includes(open)) {
      next.add(open);
      this.anchor ??= open;
    }
    if (e.shiftKey && this.anchor && order.includes(this.anchor)) {
      const [i, j] = [order.indexOf(this.anchor), order.indexOf(b.name)];
      if (!e.ctrlKey && !e.metaKey) next.clear();
      for (const n of order.slice(Math.min(i, j), Math.max(i, j) + 1)) next.add(n);
    } else {
      if (next.has(b.name)) next.delete(b.name);
      else next.add(b.name);
      this.anchor = b.name;
    }
    this.picked.set(next);
  }

  /** Right-click: act on the whole selection if the row is in it, else on just this row. */
  protected onBranchContext(b: BranchDto, e: MouseEvent): void {
    // macOS reports Ctrl+click as `contextmenu` (button 0) with no `click`: treat it as a toggle.
    if (e.ctrlKey && e.button === 0) {
      e.preventDefault();
      this.menu.set(null);
      if (this.selectable(b)) this.toggleSelect(b, e);
      return;
    }
    e.preventDefault();
    this.ownContext = e;
    if (this.selectable(b) && !this.picked().has(b.name)) {
      this.picked.set(new Set([b.name]));
      this.anchor = b.name;
    }
    const n = this.picked().size;
    const items = this.selectable(b) && n > 1 ? [{ label: `Delete ${n} branches`, danger: true, run: () => this.deletePicked() }] : this.branchItems(b, e.currentTarget as HTMLElement);
    this.menu.set(items.length ? { x: e.clientX, y: e.clientY, items } : null);
  }

  /** Menu for one local branch: switch, new branch from it, merge, rename and delete. */
  private branchItems(b: BranchDto, anchor: HTMLElement): MenuItem[] {
    const isDefault = b.name === this.graph()?.defaultBranch;
    const rename = !isDefault ? [{ label: 'Rename', run: () => this.startRename(b) }] : [];
    const fork = { label: 'New branch from here…', run: () => this.svc.askNewBranch(b.name, anchor) };
    if (b.current) return [fork, ...rename];
    const s = this.status();
    const merge = s?.branch && !s.detached && !this.mergeConflicts() ? [{ label: `Merge into ${s.branch}…`, run: () => void this.requestMerge(b.name) }] : [];
    const del = this.selectable(b) ? [{ label: 'Delete', danger: true, run: () => this.deletePicked() }] : [];
    return [{ label: 'Switch to', run: () => void this.switchTo(b.name) }, fork, ...merge, ...rename, ...del];
  }

  protected onRemoteContext(b: BranchDto, e: MouseEvent): void {
    e.preventDefault();
    this.ownContext = e;
    const anchor = e.currentTarget as HTMLElement;
    const items: MenuItem[] = [{ label: 'New branch from here…', run: () => this.svc.askNewBranch(b.name, anchor) }];
    if (this.remoteDeletable(b)) items.push({ label: 'Delete from remote', danger: true, run: () => this.requestDeleteRemote(b) });
    this.menu.set({ x: e.clientX, y: e.clientY, items });
  }

  protected runItem(it: MenuItem): void {
    this.menu.set(null);
    it.run();
  }

  protected deletePicked(): void {
    const names = [...this.picked()];
    this.requestDelete(names, names.some((n) => this.ticketByBranch().has(n)));
  }

  /** The local branch being switched to (its row dims). */
  protected readonly switching = signal<string | null>(null);

  private async switchTo(name: string, create = false): Promise<boolean> {
    if (this.svc.busy()) return false;
    this.switching.set(name);
    let ok = false;
    try {
      ok = await this.svc.switchBranch(this.workspaceId(), name, create);
    } finally {
      if (this.alive) this.switching.set(null);
    }
    if (this.alive) this.changed.emit();
    return ok;
  }

  /** `origin/feat/x` → `feat/x`: git's DWIM makes the tracking branch, or switches to the existing local. */
  protected localName(b: BranchDto): string {
    return b.name.slice(b.name.indexOf('/') + 1);
  }

  /** Double-click: switch to `name` (the row may be the current branch: nothing to do) and drop any multi-select. */
  protected onBranchOpen(name: string, b?: BranchDto, remote?: BranchDto): void {
    this.menu.set(null);
    this.picked.set(this.emptySet);
    this.anchor = null;
    if (b?.current) return;
    // A remote row whose local name is already checked out: nothing to switch.
    if (remote && this.graph()?.branches.some((x) => !x.remote && x.current && x.name === name)) return;
    void this.switchTo(name).then((ok) => {
      // The open selection was the remote row: follow it to the new local branch.
      if (ok && remote && this.alive && this.selectedBranch() === remote.name) this.retarget.emit({ from: remote.name, to: name });
    });
  }

  /** Enter on a focused row switches; the preventDefault stops the button's own click (a select). */
  protected onBranchEnter(name: string, b: BranchDto | null, e: Event, remote?: BranchDto): void {
    e.preventDefault();
    this.onBranchOpen(name, b ?? undefined, remote);
  }

  protected readonly label = ticketLabel;

  protected confirmTitle(): string {
    const n = this.pendingNames.length;
    if (this.pendingRemote) return `Delete ${this.pendingNames[0]} from the remote?`;
    return n === 1 ? `Delete branch ${this.pendingNames[0]}?` : `Delete ${n} branches?`;
  }

  protected confirmBody(): string {
    const base = this.graph()?.defaultBranch ?? 'the default branch';
    if (this.pendingRemote) return 'Runs git push --delete. Anyone using this branch on the remote loses it, and this cannot be undone here.';
    return this.pendingNames.some((n) => this.aheadOf(n) > 0)
      ? `Commits not on ${base} will be lost from ${this.pendingNames.length === 1 ? 'this branch' : 'these branches'}. You can undo right after.`
      : 'You can undo right after.';
  }

  private aheadOf(name: string): number {
    return this.graph()?.branches.find((b) => !b.remote && b.name === name)?.ahead ?? 0;
  }

  /** Delete now when it is one fully merged branch; otherwise ask first. `ask` always asks (ticket branches). */
  protected requestDelete(names: string[], ask = false): void {
    if (!names.length) return;
    const base = this.graph()?.defaultBranch ?? 'the default branch';
    if (!ask && names.length === 1 && this.aheadOf(names[0]) === 0) {
      void this.runDelete(names);
      return;
    }
    this.pendingRemote = false;
    this.pendingNames = names;
    this.confirming.set(
      names.map((n) => {
        const a = this.aheadOf(n);
        const notes = [a > 0 ? `${a} ${a === 1 ? 'commit' : 'commits'} not on ${base}` : '', this.ticketNote(n)].filter(Boolean);
        return notes.length ? { label: n, note: notes.join(' · ') } : { label: n };
      }),
    );
  }

  /** Warning for a ticket's branch while the ticket is still being worked. */
  private ticketNote(branch: string): string {
    const t = this.ticketByBranch().get(branch);
    return t && t.state !== 'done' ? `${ticketLabel(t)} is still ${stateLabel(t.state).toLowerCase()}. Deleting its branch loses the work on it.` : '';
  }

  /** Remote branches the UI offers to delete: never the default branch or the remote's HEAD. */
  protected remoteDeletable(b: BranchDto): boolean {
    const d = this.graph()?.defaultBranch;
    const rest = b.name.slice(b.name.indexOf('/') + 1);
    return b.remote && rest !== 'HEAD' && rest !== d;
  }

  protected requestDeleteRemote(b: BranchDto): void {
    if (!this.remoteDeletable(b)) return;
    this.pendingRemote = true;
    this.pendingNames = [b.name];
    this.confirming.set([{ label: b.name }]);
  }

  protected confirmDelete(): void {
    const names = this.pendingNames;
    this.confirming.set(null);
    void (this.pendingRemote ? this.runDeleteRemote(names[0]) : this.runDelete(names));
  }

  protected deletedLabel(): string {
    const d = this.deleted();
    return d.length === 1 ? d[0].name : `${d.length} branches`;
  }

  private async runDeleteRemote(name: string): Promise<void> {
    this.clearErr();
    let err = '';
    try {
      await this.api.gitDeleteRemoteBranch(this.workspaceId(), name);
      if (this.alive && this.selectedBranch() === name) this.retarget.emit({ from: name, to: null });
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    }
    if (!this.alive) return;
    this.changed.emit();
    if (err) this.svc.fail(err);
  }

  private async runDelete(names: string[]): Promise<void> {
    const ws = this.workspaceId();
    this.clearErr();
    try {
      const results = await this.api.gitDeleteBranches(ws, names);
      if (!this.alive) return;
      const ok = results.filter((r): r is typeof r & { hash: string } => !r.error && !!r.hash);
      const failed = results.filter((r) => r.error);
      const gone = new Set(ok.map((r) => r.name));
      const open = this.selectedBranch();
      if (open && gone.has(open)) this.retarget.emit({ from: open, to: null });
      this.picked.update((p) => new Set([...p].filter((n) => !gone.has(n))));
      this.deleted.set(ok.map((r) => ({ name: r.name, hash: r.hash })));
      if (ok.length) this.changed.emit();
      if (failed.length) {
        // Keep the way back for the ones that did go.
        this.svc.fail(failed.map((r) => `${r.name}: ${r.error}`).join('\n'), ok.length ? { label: 'Undo', run: () => void this.restoreBranches() } : undefined);
      } else if (ok.length) this.svc.say(`Deleted ${this.deletedLabel()}.`, { label: 'Undo', run: () => void this.restoreBranches() });
    } catch (e) {
      if (this.alive) this.svc.fail(e instanceof Error ? e.message : String(e));
    }
  }

  protected async restoreBranches(): Promise<void> {
    const list = this.deleted();
    if (!list.length) return;
    this.clearErr();
    const errors: string[] = [];
    for (const d of list) {
      try {
        await this.api.gitRestoreBranch(this.workspaceId(), d.name, d.hash);
      } catch (e) {
        errors.push(`${d.name}: ${e instanceof Error ? e.message : String(e)}`);
      }
    }
    if (!this.alive) return;
    this.deleted.set([]);
    this.changed.emit();
    if (errors.length) this.svc.fail(errors.join('\n'));
  }

  protected readonly mergePlan = signal<MergePreviewDto | null>(null);
  protected readonly busyMerge = signal(false);

  protected mergeBody(m: MergePreviewDto): string {
    if (!m.commits) return `${m.target} already has everything on ${m.source}.`;
    return m.fastForward ? `${m.target} moves forward to ${m.source}; no merge commit.` : `Creates a merge commit on ${m.target}.`;
  }

  protected async requestMerge(source: string): Promise<void> {
    this.clearErr();
    try {
      const plan = await this.api.gitMergePreview(this.workspaceId(), source);
      if (this.alive) this.mergePlan.set(plan);
    } catch (e) {
      if (this.alive) this.svc.fail(e instanceof Error ? e.message : String(e));
    }
  }

  protected async confirmMerge(): Promise<void> {
    const m = this.mergePlan();
    this.mergePlan.set(null);
    if (!m) return;
    this.busyMerge.set(true);
    this.clearErr();
    let err = '';
    try {
      const r = await this.api.gitMergeBranch(this.workspaceId(), m.source);
      if (this.alive) this.mergeConflicts.set(r.conflicts.length ? r.conflicts : null);
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    }
    if (!this.alive) return;
    this.changed.emit();
    if (err) this.svc.fail(err);
    this.busyMerge.set(false);
  }

  protected async abortMerge(): Promise<void> {
    this.busyMerge.set(true);
    this.clearErr();
    let err = '';
    try {
      await this.api.gitMergeAbort(this.workspaceId());
      if (this.alive) this.mergeConflicts.set(null);
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    }
    if (!this.alive) return;
    this.changed.emit();
    if (err) this.svc.fail(err);
    this.busyMerge.set(false);
  }

  /** The branch being renamed inline. */
  protected readonly renaming = signal<string | null>(null);

  protected startRename(b: BranchDto): void {
    this.clearErr();
    this.renaming.set(b.name);
    queueMicrotask(() => {
      const el = this.host.nativeElement.querySelector<HTMLInputElement>('.bren-in');
      el?.focus();
      el?.select();
    });
  }

  protected cancelRename(e?: Event): void {
    e?.stopPropagation();
    this.renaming.set(null);
  }

  protected async commitRename(b: BranchDto, value: string): Promise<void> {
    const name = value.trim();
    if (!name || name === b.name) {
      this.renaming.set(null);
      return;
    }
    this.renaming.set(null);
    this.clearErr();
    let err = '';
    try {
      await this.api.gitRenameBranch(this.workspaceId(), b.name, name);
      if (this.selectedBranch() === b.name) this.retarget.emit({ from: b.name, to: name });
      this.picked.update((p) => new Set([...p].map((n) => (n === b.name ? name : n))));
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    }
    if (!this.alive) return;
    this.changed.emit();
    if (err) this.svc.fail(`Rename failed: ${err}`);
  }

  /** A local non-default branch with nothing the default branch lacks. */
  protected isMerged(b: BranchDto): boolean {
    const g = this.graph();
    return !!g?.defaultBranch && !b.remote && b.name !== g.defaultBranch && b.ahead === 0;
  }

  protected rowTitle(b: BranchDto): string {
    return this.isMerged(b) ? `${b.name} · merged into ${this.graph()?.defaultBranch}` : b.name;
  }

  protected counts(b: BranchDto): string {
    return [b.ahead ? `↑${b.ahead}` : '', b.behind ? `↓${b.behind}` : ''].filter(Boolean).join(' ');
  }


  /** Esc closes an open right-click menu first; otherwise the key goes on up to the view. */
  protected onEscape(e: Event): void {
    if (!this.menu()) return;
    e.preventDefault();
    e.stopPropagation();
    this.menu.set(null);
  }

  private clearErr(): void {
    if (this.svc.note()?.kind === 'err') this.svc.dismiss();
  }
}
