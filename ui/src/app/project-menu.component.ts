import {
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  afterRenderEffect,
  computed,
  inject,
  input,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { WorkspaceDto } from './api.service';
import { ConnState } from './transport';
import { initials, isBusy, isRunning, railState, tileColour } from './rail';
import { statusAgents } from './acp-subagents';
import { tildePath } from './paths';
import { ago } from './notifications.service';
import { movable } from './workspace-order';
import { WorkspaceOrderComponent } from './workspace-order.component';

/** A remote as the menu shows it: a section header over its workspaces and an "Add workspace on" row. */
export interface RemoteChip {
  id: string;
  name: string;
  state: ConnState;
}

interface Row {
  /** Unique per row: a remote workspace can be listed twice (Favorites or Active, and its machine). */
  key: string;
  /** The machine-section copy of a workspace already listed above; search leaves it out. */
  repeat: boolean;
  ws: WorkspaceDto;
  /** Git repo (board and git panel) vs plain folder; null when the backend did not say. */
  repo: boolean | null;
  home: boolean;
  /** Section header this row opens (Favorites, Active, Workspaces or a machine); null otherwise. */
  group: { name: string; state: ConnState | null } | null;
  initials: string;
  colour: string;
  state: ReturnType<typeof railState>['state'];
  needs: number;
  /** Status in words for an active project ("2 need you", "Done · 2m ago", "Running"); null when quiet. */
  words: string | null;
  /** Main agents (not subagents) still running behind a needs-you or done status, said after it; 0 when `words` covers it. */
  alsoRunning: number;
  path: string;
  /** The remote it lives on; null for this machine. */
  machine: string | null;
  /** Say the machine on the row: no machine heading is over it. */
  named: boolean;
  /** The name split around the searched text: before, match, after. */
  parts: [string, string, string];
  hint: string | null;
  label: string;
}

/** ⌘K's Active order: needs you, then just finished, then running. */
const RANK: Record<string, number> = { needs_you: 0, done: 1, working: 2, quiet: 3 };
/** The agent status behind each rail state, for "newest change first". */
const RANK_STATUS: Record<string, string> = { needs_you: 'needs_you', done: 'done', working: 'running', quiet: '' };

/** `name` around the first place `term` (lower case) appears in it. */
function split(name: string, term: string): [string, string, string] {
  const i = name.toLowerCase().indexOf(term);
  return [name.slice(0, i), name.slice(i, i + term.length), name.slice(i + term.length)];
}

/**
 * Title-bar workspace switcher: the current workspace's name and a chevron;
 * opens a panel with a search box over every workspace and its aggregated agent state.
 * Typing filters, arrows + Enter pick, Esc clears the search then closes, a click outside closes.
 */
@Component({
  selector: 'hmx-project-menu',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [WorkspaceOrderComponent],
  host: { '(document:pointerdown)': 'onDocPointer($event)' },
  template: `
    <button
      #trigger
      type="button"
      class="trigger"
      [class.open]="open()"
      [class.remote]="!!currentRemote()"
      aria-haspopup="listbox"
      [attr.aria-expanded]="open()"
      [attr.aria-label]="triggerLabel()"
      [title]="triggerTitle()"
      (click)="toggle()"
      (contextmenu)="onContext($event, current())"
    >
      @if (currentRemote(); as r) { <span class="hmx-conn-dot" [attr.data-state]="r.state" aria-hidden="true"></span> }
      <span class="current">{{ overviewOpen() ? 'Overview' : (current()?.name ?? 'No workspace') }}</span>
      @if (currentRemote(); as r) { <span class="machine">{{ r.name }}</span> }
      @if (othersNeedYou()) {
        <span class="attn" aria-hidden="true"></span>
      }
      <svg aria-hidden="true" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m7 10 5 5 5-5"></path></svg>
    </button>
    @if (open()) {
      <div
        #panel
        class="panel"
        [class.ordering]="ordering()"
        (keydown)="onKeydown($event)"
        (mousedown)="keepFocus($event)"
      >
        @if (ordering()) {
        <hmx-workspace-order
          [workspaces]="workspaces()"
          [selectedId]="selectedId()"
          [remotes]="remotes()"
          (reorder)="reorder.emit($event)"
          (done)="ordering.set(false)"
        />
        } @else {
        <input
          #search
          class="search"
          type="text"
          role="combobox"
          aria-label="Search workspaces"
          aria-expanded="true"
          aria-controls="pm-list"
          aria-autocomplete="list"
          [attr.aria-activedescendant]="active() === OVERVIEW ? 'pm-opt-overview' : active() < 0 ? null : 'pm-opt-' + active()"
          placeholder="Search workspaces…"
          autocomplete="off"
          autocapitalize="off"
          autocorrect="off"
          spellcheck="false"
          [value]="query()"
          (input)="onSearch(search.value)"
        />
        <div id="pm-list" class="opts" role="listbox" aria-label="Workspaces">
        <div class="list">
        @if (!terms().length) {
          <div
            class="overview"
            role="option"
            id="pm-opt-overview"
            [class.active]="active() === OVERVIEW"
            [attr.aria-selected]="overviewOpen()"
            (pointermove)="active.set(OVERVIEW)"
            (click)="pickOverview()"
          >
            <span class="tile plus" aria-hidden="true">
              <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="2" y="2" width="5" height="5" rx="1"/><rect x="9" y="2" width="5" height="5" rx="1"/><rect x="2" y="9" width="5" height="5" rx="1"/><rect x="9" y="9" width="5" height="5" rx="1"/></svg>
            </span>
            <span class="text"><span class="name">Overview</span></span>
            <span class="hint mono" aria-hidden="true">⌥⌘0</span>
          </div>
        }
        @if (terms().length) {
          @if (!rows().length) { <div class="none" role="status">No workspaces match “{{ query().trim() }}”</div> }
        } @else if (!rows()[0]?.group) { <div class="head">Workspaces @if (canReorder()) { <button type="button" class="reorder" tabindex="-1" title="Change the order of your workspaces" (click)="ordering.set(true)">Reorder</button> }</div> }
        @for (r of rows(); track r.key; let i = $index) {
          @if (r.group; as g) {
            <div class="head" [class.ghead]="i > 0 || (g.name !== 'Active' && g.name !== 'Favorites')" role="presentation">
              @if (g.state) { <span class="hmx-conn-dot" [attr.data-state]="g.state" [title]="g.name + ' is ' + g.state"></span> }
              {{ g.name }}
              @if (canReorder() && i === reorderAt()) { <button type="button" class="reorder" tabindex="-1" title="Change the order of your workspaces" (click)="ordering.set(true)">Reorder</button> }
            </div>
          }
          <div
            class="row"
            role="option"
            [id]="'pm-opt-' + i"
            [class.active]="active() === i"
            [class.current]="r.ws.id === selectedId()"
            [attr.aria-selected]="r.ws.id === selectedId()"
            [attr.aria-label]="r.label"
            [attr.data-state]="r.state"
            [title]="r.words ? r.path : ''"
            (pointermove)="active.set(i)"
            (click)="pick(r.ws.id)"
            (contextmenu)="onContext($event, r.ws)"
          >
            @if (r.home) {
              <span class="tile home" aria-hidden="true"><svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M3 11.5 12 4l9 7.5"/><path d="M5.5 10v9.5h13V10"/><path d="M10 19.5v-5h4v5"/></svg></span>
            } @else {
              <span class="tile" [style.--tint]="r.colour" aria-hidden="true">{{ r.initials }}</span>
            }
            <span class="text">
              <span class="title">
                <span class="name">{{ r.parts[0] }}@if (r.parts[1]) {<mark>{{ r.parts[1] }}</mark>}{{ r.parts[2] }}</span>
                @if (r.ws.id === selectedId()) { <span class="cur">current</span> }
              </span>
              @if (r.words) {
                <span class="status" aria-hidden="true">
                  @if (r.named) { <span class="on">{{ r.machine }}</span> }
                  <span class="part first" [class.needs]="r.state === 'needs_you'">
                    @switch (r.state) {
                      @case ('done') { <span class="sdot done"></span> }
                      @case ('working') { <span class="sdot working pulse"></span> }
                    }
                    {{ r.words }}
                  </span>
                  @if (r.alsoRunning) { <span class="part"><span class="sdot working pulse"></span>{{ r.alsoRunning }} running</span> }
                </span>
              } @else {
                <span class="path">
                  @if (r.named) { <span class="on">{{ r.machine }}</span> }
                  <span class="ptext mono">{{ r.path }}</span>
                  @if (r.repo !== null) {
                    <svg class="kind" role="img" width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"
                      [attr.aria-label]="r.repo ? 'Git repo: board and git panel' : 'Plain folder: agents and terminals'">
                      <title>{{ r.repo ? 'Git repo: board and git panel' : 'Plain folder: agents and terminals' }}</title>
                      @if (r.repo) { <circle cx="4.5" cy="3.5" r="1.5"/><circle cx="4.5" cy="12.5" r="1.5"/><circle cx="11.5" cy="6" r="1.5"/><path d="M4.5 5v6M11.5 7.5c0 2.5-3 2-7 3.5"/> }
                      @else { <path d="M1.75 4.5a1 1 0 0 1 1-1h3l1.5 1.75h6a1 1 0 0 1 1 1V11.5a1 1 0 0 1-1 1h-10.5a1 1 0 0 1-1-1z"/> }
                    </svg>
                  }
                </span>
              }
            </span>
            <span class="end">
              @if (r.hint) {
                <span class="hint mono" aria-hidden="true">{{ r.hint }}</span>
              }
              <button
                type="button"
                class="star"
                tabindex="-1"
                [attr.aria-pressed]="!!r.ws.favorite"
                [attr.aria-label]="'Favorite ' + r.ws.name"
                [title]="r.ws.favorite ? 'Remove from favorites' : 'Add to favorites'"
                (click)="$event.stopPropagation(); favorite.emit(r.ws)"
              >
                <svg aria-hidden="true" width="13" height="13" viewBox="0 0 24 24" [attr.fill]="r.ws.favorite ? 'currentColor' : 'none'" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><path d="m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2L12 17.3l-5.6 2.9 1.1-6.2L3 9.6l6.2-.9z"/></svg>
              </button>
              <button
                type="button"
                class="more"
                tabindex="-1"
                [attr.aria-label]="'More actions for ' + r.ws.name"
                [title]="r.home ? 'Reveal, favorite' : 'Rename, reveal, remove'"
                (click)="$event.stopPropagation(); onContext($event, r.ws)"
              >
                <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><circle cx="5" cy="12" r="1.7"/><circle cx="12" cy="12" r="1.7"/><circle cx="19" cy="12" r="1.7"/></svg>
              </button>
            </span>
          </div>
          @if (r.home && !terms().length && !grouped() && i < rows().length - 1 && !rows()[i + 1].group) {
            <div class="sep home-sep" role="presentation"></div>
          }
        }
        </div>
        <div class="foot">
        @for (a of adds(); track a.id; let j = $index) {
          <div
            class="row add"
            role="option"
            [id]="'pm-opt-' + (rows().length + j)"
            [class.active]="active() === rows().length + j"
            aria-selected="false"
            (pointermove)="active.set(rows().length + j)"
            (click)="addProject(a.id)"
          >
            <span class="tile plus" aria-hidden="true">
              <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M12 5v14M5 12h14"></path></svg>
            </span>
            <span class="text"><span class="name">{{ a.label }}</span></span>
          </div>
        }
        </div>
        </div>
        }
      </div>
    }
  `,
  styles: `
    :host { position: relative; display: flex; flex: none; align-items: center; height: 100%; }
    button { font: inherit; color: inherit; background: none; border: 0; padding: 0; cursor: default; }
    .trigger {
      display: flex; align-items: center; gap: 6px; min-height: 30px; padding: 0 10px; border-radius: 8px;
      font-weight: 600; color: var(--text); max-width: 220px;
      transition: background-color 120ms var(--ease);
    }
    .trigger.remote { max-width: 260px; }
    .machine { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-weight: 400; color: var(--text-3); }
    .machine::before { content: '·'; margin-right: 6px; }
    @container chrome (max-width: 800px) {
      .trigger { max-width: 120px; }
      .trigger.remote { max-width: 150px; }
      .machine { flex-shrink: 1000; }
    }
    .trigger svg { flex: none; color: var(--text-3); transition: transform 160ms var(--ease); }
    .trigger:hover, .trigger.open { background: var(--hover); }
    .trigger.open svg { transform: rotate(180deg); }
    .trigger:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .current { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .attn { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-needs-you); box-shadow: 0 0 0 3px var(--needs-you-halo); }

    .panel {
      position: absolute; z-index: 30; top: calc(100% - 6px); left: 0; width: 340px; max-height: min(480px, calc(100vh - 80px));
      display: flex; flex-direction: column; overflow: hidden; box-sizing: border-box;
      background: var(--sidebar-bg); border: 1px solid var(--border); border-radius: 12px;
      box-shadow: var(--shadow-pop); animation: pop 140ms var(--ease);
    }
    @keyframes pop { from { opacity: 0; transform: translateY(-4px); } }
    .panel.ordering { overflow: visible; }
    .search {
      flex: none; box-sizing: border-box; width: 100%; height: 42px; padding: 0 16px; background: none; outline: none;
      border: 0; border-bottom: 1px solid var(--hairline); font: inherit; font-size: calc(13px * var(--text-scale, 1)); color: var(--text);
    }
    .search::placeholder { color: var(--text-3); opacity: 1; }
    .opts { display: flex; flex-direction: column; min-height: 0; }
    .list { min-height: 0; overflow: hidden auto; padding: 6px; }
    .foot { flex: none; padding: 6px; border-top: 1px solid var(--hairline); }
    .none { padding: 12px 10px; font-size: calc(12.5px * var(--text-scale, 1)); color: var(--text-3); overflow-wrap: anywhere; }
    mark { background: none; color: var(--text); font-weight: 600; }
    .on { flex: none; }
    .head { display: flex; align-items: center; gap: 6px; padding: 6px 10px 6px; font-size: calc(11px * var(--text-scale, 1)); font-weight: 500; color: var(--text-3); }
    .row, .overview {
      display: flex; align-items: center; gap: 10px; min-height: 44px; padding: 0 6px 0 8px; border-radius: 8px;
      color: var(--text-2);
    }
    .row.active, .overview.active { background: var(--selected); color: var(--text); }
    .row.current .name { color: var(--text); }
    .tile {
      flex: none; display: grid; place-items: center; width: 26px; height: 26px; border-radius: 7px;
      background: color-mix(in srgb, var(--tint) 13%, var(--sidebar-bg)); color: color-mix(in oklab, var(--tint) var(--ident-strength), var(--text));
      font-size: calc(11px * var(--text-scale, 1)); font-weight: 600; letter-spacing: 0.02em;
      box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--tint) 18%, transparent);
    }
    .tile.home { --tint: var(--ident-home); }
    .tile.plus { --tint: var(--text-3); color: var(--text-2); background: transparent; box-shadow: inset 0 0 0 1px var(--border); }
    .text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 1px; }
    .title { display: flex; align-items: baseline; gap: 6px; min-width: 0; }
    .name { min-width: 0; font-size: calc(13px * var(--text-scale, 1)); font-weight: 500; color: var(--text-2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .row.active .name, .overview.active .name { color: var(--text); }
    .cur { flex: none; font-size: calc(11px * var(--text-scale, 1)); font-weight: 400; color: var(--text-3); }
    .path { display: flex; align-items: center; gap: 6px; min-width: 0; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .ptext { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .kind { flex: none; }
    .ghead { padding: 10px 10px 4px; }
    .reorder { margin: -2px -6px -2px auto; padding: 2px 6px; border-radius: 6px; color: var(--text-2); }
    .reorder:hover { background: var(--button-hover); color: var(--text); }
    .status { display: flex; align-items: center; gap: 12px; min-width: 0; overflow: hidden; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); white-space: nowrap; }
    .status .on { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; }
    .part { flex: none; display: flex; align-items: center; gap: 6px; }
    .part.needs { color: var(--st-needs-you); }
    .sdot { width: 6px; height: 6px; border-radius: 50%; }
    .done { background: var(--st-done); }
    .working { background: var(--st-running); }
    .pulse { animation: pulse 1.8s ease-in-out infinite; }
    @keyframes pulse { 50% { opacity: 0.3; } }
    .end { position: relative; flex: none; display: flex; justify-content: flex-end; width: 48px; }
    .end .hint { position: absolute; right: 4px; top: 50%; transform: translateY(-50%); }
    .row.active .end .hint { opacity: 0; }
    .hint { flex: none; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .more, .star {
      flex: none; display: grid; place-items: center; width: 24px; height: 24px; border-radius: 6px; color: var(--text-3);
      opacity: 0; transition: opacity 120ms var(--ease);
    }
    .row.active .more, .row.active .star { opacity: 1; }
    .more:hover, .star:hover { background: var(--button-hover); color: var(--text); }
    .sep { height: 1px; margin: 6px 4px; background: var(--hairline); }
    .row.add, .overview { min-height: 36px; }
    .overview .hint { margin-right: 4px; }
    @media (prefers-reduced-motion: reduce) { .pulse, .panel { animation: none; } .trigger svg { transition: none; } }
  `,
})
export class ProjectMenuComponent {
  readonly workspaces = input.required<WorkspaceDto[]>();
  readonly selectedId = input<string | null>(null);
  readonly select = output<string>();
  /** Add a project: no id is this machine (native picker), else a remote's id (folder browser). */
  readonly add = output<string | null>();
  /** Remotes this menu shows chips for and offers "Add workspace on" for. */
  readonly remotes = input<RemoteChip[]>([]);
  /** Right-click or "…" on a project: the native Rename / Reveal / Remove menu. */
  readonly contextMenu = output<WorkspaceDto>();

  /** Reorder mode moved a workspace: its machine's ids in their new order. */
  readonly reorder = output<string[]>();
  /** The star on a row: add to the favorites, or take out. */
  readonly favorite = output<WorkspaceDto>();

  /** Overview is on screen, not a workspace. */
  readonly overviewOpen = input(false);
  readonly overview = output<void>();
  /** `active` for the Overview row, before the first workspace. */
  protected readonly OVERVIEW = -2;

  readonly open = signal(false);
  /** Reorder mode: the panel is one draggable list in saved order. */
  protected readonly ordering = signal(false);
  /** Some machine has two workspaces that can trade places. */
  protected readonly canReorder = computed(() => this.workspaces().some((w) => movable(this.workspaces(), w.id).length > 1));
  /** Keyboard/hover row: 0..n-1 workspaces, then the "Add workspace…" rows; -1 when a search finds nothing. */
  readonly active = signal(0);
  /** What is typed in the search box. */
  protected readonly query = signal('');
  /** Its lower-case words; a workspace must match them all. */
  protected readonly terms = computed(() => this.query().toLowerCase().split(/\s+/).filter(Boolean));
  /** Clock for "Done · 2m ago", set each time the menu opens. */
  private readonly now = signal(Date.now());

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly panelRef = viewChild<ElementRef<HTMLElement>>('panel');
  private readonly searchRef = viewChild<ElementRef<HTMLInputElement>>('search');
  private readonly triggerRef = viewChild.required<ElementRef<HTMLButtonElement>>('trigger');

  protected readonly current = computed(
    () => this.workspaces().find((w) => w.id === this.selectedId()) ?? null,
  );
  /** The remote the current project lives on; null for this machine or a removed remote. */
  protected readonly currentRemote = computed<RemoteChip | null>(() => {
    if (this.overviewOpen()) return null;
    const id = this.current()?.connectionId;
    return id ? (this.remotes().find((r) => r.id === id) ?? null) : null;
  });
  protected readonly triggerLabel = computed(() => {
    if (this.overviewOpen()) return 'Switch workspace, on Overview';
    const r = this.currentRemote();
    const base = 'Switch workspace, current ' + (this.current()?.name ?? 'none');
    return r ? `${base} on ${r.name} (${r.state})` : base;
  });
  protected readonly triggerTitle = computed(() => {
    const r = this.currentRemote();
    const hint = 'Switch workspace (⌥⌘1–9)';
    return r ? `${this.current()!.name} on ${r.name} (${r.state}). ${hint}` : hint;
  });
  protected readonly othersNeedYou = computed(() =>
    this.workspaces().some((w) => w.id !== this.selectedId() && w.agents.some((a) => a.status === 'needs_you')),
  );

  /** "Add workspace…" rows: this machine, then each connected remote. */
  protected readonly adds = computed(() => [
    { id: null as string | null, label: 'Add workspace…' },
    ...this.remotes()
      .filter((r) => r.state === 'connected')
      .map((r) => ({ id: r.id as string | null, label: `Add workspace on ${r.name}…` })),
  ]);

  /** Remotes are shown as their own sections only once one has a project. */
  protected readonly grouped = computed(() =>
    this.workspaces().some((w) => w.connectionId && this.remotes().some((r) => r.id === w.connectionId)),
  );

  /**
   * Favorites come first and never move: saved order, whatever their state. Then other projects
   * with tabs that need you, just finished or are running, under Active, as in ⌘K
   * (needs you, then done, then running; newest change first). The rest follow grouped by machine:
   * the current workspace's remote, this computer, then the other remotes in order. A remote's
   * section lists all its workspaces, also those in Favorites or Active, so its heading never
   * goes away. ⌥⌘N hints keep the workspace order.
   */
  private readonly allRows = computed<Row[]>(() => {
    const remotes = this.remotes();
    const machine = (ws: WorkspaceDto): number => {
      const k = remotes.findIndex((r) => r.id === ws.connectionId);
      return k < 0 ? 0 : k + 1;
    };
    const grouped = this.grouped();
    const now = this.now();
    const all = this.workspaces().map((ws, i) => {
      const agents = statusAgents(ws.agents);
      const { state, needsCount } = railState(agents.filter((a) => isBusy(a, now)));
      const status = RANK_STATUS[state];
      const changed = Math.max(0, ...agents.filter((a) => (status === 'running' ? isRunning(a) : a.status === status)).map((a) => a.statusChangedMs ?? 0));
      const alsoRunning = state === 'needs_you' || state === 'done' ? agents.filter(isRunning).length : 0;
      return { ws, i, m: machine(ws), state, needsCount, changed, alsoRunning };
    });
    const favs = all.filter((x) => x.ws.favorite);
    const active = all
      .filter((x) => !x.ws.favorite && x.state !== 'quiet')
      .sort((a, b) => RANK[a.state] - RANK[b.state] || b.changed - a.changed);
    const here = this.current();
    const first = here ? machine(here) : 0;
    const place = (m: number): number => (m === first ? -1 : m);
    const rest = all
      .filter((x) => x.m > 0 || (!x.ws.favorite && x.state === 'quiet'))
      .sort((a, b) => place(a.m) - place(b.m));
    const items = [...favs, ...active, ...rest];
    return items.map(({ ws, i, m, state, needsCount, changed, alsoRunning }, k) => {
      const desc =
        state === 'needs_you' ? `${needsCount} need you` : state === 'quiet' ? 'quiet' : state;
      const rc = m > 0 ? remotes[m - 1] : null;
      const r = k - favs.length - active.length;
      const repeat = r >= 0 && (!!ws.favorite || state !== 'quiet');
      const named = r < 0 && !!rc;
      let group: Row['group'] = null;
      if (k === 0 && favs.length) group = { name: 'Favorites', state: null };
      else if (k === favs.length && active.length) group = { name: 'Active', state: null };
      else if (r >= 0 && grouped && (r === 0 || rest[r - 1].m !== m))
        group = { name: rc ? rc.name : 'This computer', state: rc ? rc.state : null };
      else if (r === 0 && k > 0) group = { name: 'Workspaces', state: null };
      let words: string | null = null;
      if (state === 'needs_you') words = `${needsCount} ${needsCount === 1 ? 'needs' : 'need'} you`;
      else if (state === 'working') words = 'Running';
      else if (state === 'done') {
        const t = changed ? ago(changed, now) : null;
        words = t ? `Done · ${t === 'now' ? 'just now' : `${t} ago`}` : 'Done';
      }
      return {
        key: repeat ? `${ws.id}:machine` : ws.id,
        repeat,
        ws,
        repo: ws.isRepo ?? null,
        home: !!ws.isHome,
        group,
        initials: initials(ws.name),
        colour: tileColour(ws.id),
        state,
        needs: needsCount,
        words,
        alsoRunning,
        path: tildePath(ws.path),
        machine: rc ? rc.name : null,
        named,
        parts: [ws.name, '', ''],
        hint: i < 9 ? `⌥⌘${i + 1}` : null,
        label: `${ws.name}${named ? ` on ${rc!.name}` : ''}, ${desc}${alsoRunning ? `, ${alsoRunning} running` : ''}`,
      };
    });
  });

  /** The rows on show: all of them, or while searching the matches with name matches first and no headings. */
  protected readonly rows = computed<Row[]>(() => {
    const all = this.allRows();
    const terms = this.terms();
    if (!terms.length) return all;
    const byName: Row[] = [];
    const other: Row[] = [];
    for (const r of all) {
      if (r.repeat) continue;
      const name = r.ws.name.toLowerCase();
      const text = `${name}\n${r.path.toLowerCase()}\n${(r.machine ?? '').toLowerCase()}`;
      if (!terms.every((t) => text.includes(t))) continue;
      const hit = terms.find((t) => name.includes(t));
      (hit ? byName : other).push({ ...r, group: null, named: !!r.machine, parts: hit ? split(r.ws.name, hit) : r.parts });
    }
    return [...byName, ...other];
  });

  /** The row whose heading carries "Reorder": the first after Favorites and Active, else the first. */
  protected readonly reorderAt = computed(() => {
    const rows = this.rows();
    return Math.max(rows.findIndex((r) => r.group && r.group.name !== 'Active' && r.group.name !== 'Favorites'), 0);
  });

  constructor() {
    // Focus the search box when the menu opens so typing, arrows / Enter / Esc reach it.
    afterRenderEffect(() => {
      this.searchRef()?.nativeElement.focus({ preventScroll: true });
    });
    afterRenderEffect(() => {
      const i = this.active();
      this.panelRef()?.nativeElement.querySelector(`#pm-opt-${i}`)?.scrollIntoView?.({ block: 'nearest' });
    });
  }

  toggle(): void {
    if (this.open()) this.close();
    else this.show();
  }

  show(): void {
    this.now.set(Date.now());
    this.query.set('');
    this.ordering.set(false);
    this.active.set(this.startRow());
    this.open.set(true);
  }

  /** Where the keyboard starts with nothing searched. */
  private startRow(): number {
    // The most urgent project, wherever it is listed; with none active, the current one.
    const rows = this.rows();
    const top = Math.min(...rows.map((r) => RANK[r.state]));
    const i = rows.findIndex((r) => (top < RANK['quiet'] ? RANK[r.state] === top : r.ws.id === this.selectedId()));
    return Math.max(0, i);
  }

  protected onSearch(q: string): void {
    this.query.set(q);
    // Nothing found: highlight nothing, so Enter does not open the folder picker by surprise.
    this.active.set(!this.terms().length ? this.startRow() : this.rows().length ? 0 : -1);
  }

  /** Clicks on headings and buttons leave the caret in the search box. */
  protected keepFocus(e: Event): void {
    if (e.target !== this.searchRef()?.nativeElement) e.preventDefault();
  }

  close(refocus = false): void {
    this.open.set(false);
    if (refocus) this.triggerRef().nativeElement.focus();
  }

  protected pickOverview(): void {
    this.close();
    this.overview.emit();
  }

  pick(id: string): void {
    this.close();
    this.select.emit(id);
  }

  addProject(remoteId: string | null = null): void {
    this.close();
    this.add.emit(remoteId);
  }

  protected onContext(e: Event, ws: WorkspaceDto | null): void {
    e.preventDefault();
    if (ws) this.contextMenu.emit(ws);
  }

  protected onKeydown(e: KeyboardEvent): void {
    if (e.isComposing) return;
    if (this.ordering()) {
      if (e.key === 'Tab') this.close();
      return;
    }
    const n = this.rows().length + this.adds().length;
    const top = this.terms().length ? 0 : this.OVERVIEW;
    switch (e.key) {
      case 'ArrowDown':
        this.active.update((i) => (i === this.OVERVIEW ? 0 : i + 1 === n ? top : i + 1));
        break;
      case 'ArrowUp':
        this.active.update((i) => (i === 0 && top < 0 ? top : i <= 0 ? n - 1 : i - 1));
        break;
      case 'Home':
        if (this.query()) return; // moves the caret
        this.active.set(0);
        break;
      case 'End':
        if (this.query()) return;
        this.active.set(n - 1);
        break;
      case 'Enter': {
        if (this.active() === this.OVERVIEW) this.pickOverview();
        if (this.active() < 0) break;
        const r = this.rows()[this.active()];
        if (r) this.pick(r.ws.id);
        else this.addProject(this.adds()[this.active() - this.rows().length]?.id ?? null);
        break;
      }
      case 'Escape':
        if (this.query()) this.onSearch('');
        else this.close(true);
        break;
      case 'Tab':
        this.close();
        return;
      default:
        return;
    }
    e.preventDefault();
    e.stopPropagation();
  }

  protected onDocPointer(e: PointerEvent): void {
    if (this.open() && !this.host.nativeElement.contains(e.target as Node)) this.close();
  }
}
