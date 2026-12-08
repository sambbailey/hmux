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
import { initials, railState, tileColour } from './rail';
import { tildePath } from './paths';

/** A remote as the menu shows it: a section header over its workspaces and an "Add project on" row. */
export interface RemoteChip {
  id: string;
  name: string;
  state: ConnState;
}

interface Row {
  ws: WorkspaceDto;
  /** Git repo (board and git panel) vs plain folder; null when the backend did not say. */
  repo: boolean | null;
  home: boolean;
  /** Section header when this row opens a machine's group; null otherwise or with no remotes. */
  group: { name: string; state: ConnState | null } | null;
  initials: string;
  colour: string;
  state: ReturnType<typeof railState>['state'];
  needs: number;
  path: string;
  hint: string | null;
  label: string;
}

/**
 * Title-bar project switcher: the current project's name and a chevron;
 * opens a panel listing every project with its aggregated agent state.
 * Arrows + Enter pick, Esc closes, a click outside closes.
 */
@Component({
  selector: 'hmx-project-menu',
  changeDetection: ChangeDetectionStrategy.OnPush,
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
      <span class="current">{{ current()?.name ?? 'No project' }}</span>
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
        role="listbox"
        aria-label="Projects"
        tabindex="-1"
        [attr.aria-activedescendant]="'pm-opt-' + active()"
        (keydown)="onKeydown($event)"
      >
        <div class="head">Projects</div>
        @for (r of rows(); track r.ws.id; let i = $index) {
          @if (r.group; as g) {
            <div class="head ghead" role="presentation">
              @if (g.state) { <span class="hmx-conn-dot" [attr.data-state]="g.state" [title]="g.name + ' is ' + g.state"></span> }
              {{ g.name }}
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
            (pointerenter)="active.set(i)"
            (click)="pick(r.ws.id)"
            (contextmenu)="onContext($event, r.ws)"
          >
            @if (r.home) {
              <span class="tile home" aria-hidden="true"><svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M3 11.5 12 4l9 7.5"/><path d="M5.5 10v9.5h13V10"/><path d="M10 19.5v-5h4v5"/></svg></span>
            } @else {
              <span class="tile" [style.--tint]="r.colour" aria-hidden="true">{{ r.initials }}</span>
            }
            <span class="text">
              <span class="name">
                {{ r.ws.name }}
                @if (r.ws.id === selectedId()) {
                  <svg class="mark" aria-hidden="true" width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5 10 17 19 7"></path></svg>
                }
              </span>
              <span class="path">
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
            </span>
            <span class="status" aria-hidden="true">
              @switch (r.state) {
                @case ('needs_you') { <span class="badge">{{ r.needs }}</span> }
                @case ('done') {
                  <svg class="done" width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5 10 17 19 7"></path></svg>
                }
                @case ('working') { <span class="working pulse"></span> }
              }
            </span>
            @if (r.hint) {
              <span class="hint mono" aria-hidden="true">{{ r.hint }}</span>
            }
            <button
              type="button"
              class="more"
              tabindex="-1"
              [attr.aria-label]="'More actions for ' + r.ws.name"
              [title]="r.home ? 'Reveal in Finder' : 'Rename, reveal, remove'"
              (click)="$event.stopPropagation(); onContext($event, r.ws)"
            >
              <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><circle cx="5" cy="12" r="1.7"/><circle cx="12" cy="12" r="1.7"/><circle cx="19" cy="12" r="1.7"/></svg>
            </button>
          </div>
          @if (r.home && !grouped() && i < rows().length - 1) {
            <div class="sep home-sep" role="presentation"></div>
          }
        }
        <div class="sep" role="presentation"></div>
        @for (a of adds(); track a.id; let j = $index) {
          <div
            class="row add"
            role="option"
            [id]="'pm-opt-' + (rows().length + j)"
            [class.active]="active() === rows().length + j"
            aria-selected="false"
            (pointerenter)="active.set(rows().length + j)"
            (click)="addProject(a.id)"
          >
            <span class="tile plus" aria-hidden="true">
              <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M12 5v14M5 12h14"></path></svg>
            </span>
            <span class="text"><span class="name">{{ a.label }}</span></span>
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
      overflow: hidden auto; box-sizing: border-box; padding: 6px; outline: none;
      background: var(--sidebar-bg); border: 1px solid var(--border); border-radius: 12px;
      box-shadow: var(--shadow-pop); animation: pop 140ms var(--ease);
    }
    @keyframes pop { from { opacity: 0; transform: translateY(-4px); } }
    .head { padding: 6px 10px 6px; font-size: calc(11px * var(--text-scale, 1)); font-weight: 500; color: var(--text-3); }
    .row {
      display: flex; align-items: center; gap: 10px; min-height: 44px; padding: 0 6px 0 8px; border-radius: 8px;
      color: var(--text-2);
    }
    .row.active { background: var(--selected); color: var(--text); }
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
    .name { display: flex; align-items: center; gap: 6px; font-size: calc(13px * var(--text-scale, 1)); font-weight: 500; color: var(--text-2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .row.active .name { color: var(--text); }
    .mark { flex: none; color: var(--text-2); }
    .path { display: flex; align-items: center; gap: 6px; min-width: 0; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .ptext { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .kind { flex: none; }
    .ghead { display: flex; align-items: center; gap: 6px; padding: 10px 10px 4px; }
    .status { flex: none; display: flex; align-items: center; }
    .badge {
      min-width: 16px; min-height: 16px; padding: 0 5px; box-sizing: border-box; border-radius: 999px;
      background: var(--st-needs-you); color: var(--on-needs-you); font-size: calc(11px * var(--text-scale, 1)); font-weight: 600; line-height: calc(16px * var(--text-scale, 1)); text-align: center;
    }
    .done { color: var(--st-done); }
    .working { width: 6px; height: 6px; border-radius: 50%; background: var(--st-running); }
    .pulse { animation: pulse 1.8s ease-in-out infinite; }
    @keyframes pulse { 50% { opacity: 0.3; } }
    .hint { flex: none; width: 22px; text-align: right; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .more {
      flex: none; display: grid; place-items: center; width: 24px; height: 24px; border-radius: 6px; color: var(--text-3);
      opacity: 0; transition: opacity 120ms var(--ease);
    }
    .row.active .more { opacity: 1; }
    .more:hover { background: var(--button-hover); color: var(--text); }
    .sep { height: 1px; margin: 6px 4px; background: var(--hairline); }
    .row.add { min-height: 36px; }
    @media (prefers-reduced-motion: reduce) { .pulse, .panel { animation: none; } .trigger svg { transition: none; } }
  `,
})
export class ProjectMenuComponent {
  readonly workspaces = input.required<WorkspaceDto[]>();
  readonly selectedId = input<string | null>(null);
  readonly select = output<string>();
  /** Add a project: no id is this machine (native picker), else a remote's id (folder browser). */
  readonly add = output<string | null>();
  /** Remotes this menu shows chips for and offers "Add project on" for. */
  readonly remotes = input<RemoteChip[]>([]);
  /** Right-click or "…" on a project: the native Rename / Reveal / Remove menu. */
  readonly contextMenu = output<WorkspaceDto>();

  readonly open = signal(false);
  /** Keyboard/hover row: 0..n-1 projects, n = "Add project…". */
  readonly active = signal(0);

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly panelRef = viewChild<ElementRef<HTMLElement>>('panel');
  private readonly triggerRef = viewChild.required<ElementRef<HTMLButtonElement>>('trigger');

  protected readonly current = computed(
    () => this.workspaces().find((w) => w.id === this.selectedId()) ?? null,
  );
  /** The remote the current project lives on; null for this machine or a removed remote. */
  protected readonly currentRemote = computed<RemoteChip | null>(() => {
    const id = this.current()?.connectionId;
    return id ? (this.remotes().find((r) => r.id === id) ?? null) : null;
  });
  protected readonly triggerLabel = computed(() => {
    const r = this.currentRemote();
    const base = 'Switch project, current ' + (this.current()?.name ?? 'none');
    return r ? `${base} on ${r.name} (${r.state})` : base;
  });
  protected readonly triggerTitle = computed(() => {
    const r = this.currentRemote();
    const hint = 'Switch project (⌥⌘1–9)';
    return r ? `${this.current()!.name} on ${r.name} (${r.state}). ${hint}` : hint;
  });
  protected readonly othersNeedYou = computed(() =>
    this.workspaces().some((w) => w.id !== this.selectedId() && w.agents.some((a) => a.status === 'needs_you')),
  );

  /** "Add project…" rows: this machine, then each connected remote. */
  protected readonly adds = computed(() => [
    { id: null as string | null, label: 'Add project…' },
    ...this.remotes()
      .filter((r) => r.state === 'connected')
      .map((r) => ({ id: r.id as string | null, label: `Add project on ${r.name}…` })),
  ]);

  /** Remotes are shown as their own sections only once one has a project. */
  protected readonly grouped = computed(() =>
    this.workspaces().some((w) => w.connectionId && this.remotes().some((r) => r.id === w.connectionId)),
  );

  /** Projects grouped by machine: this computer first, then each remote in order. ⌥⌘N hints keep the workspace order. */
  protected readonly rows = computed<Row[]>(() => {
    const remotes = this.remotes();
    const machine = (ws: WorkspaceDto): number => {
      const k = remotes.findIndex((r) => r.id === ws.connectionId);
      return k < 0 ? 0 : k + 1;
    };
    const grouped = this.grouped();
    const items = this.workspaces()
      .map((ws, i) => ({ ws, i, m: machine(ws) }))
      .sort((a, b) => a.m - b.m);
    return items.map(({ ws, i, m }, k) => {
      const { state, needsCount } = railState(ws.agents);
      const desc =
        state === 'needs_you' ? `${needsCount} need you` : state === 'quiet' ? 'quiet' : state;
      const rc = m > 0 ? remotes[m - 1] : null;
      return {
        ws,
        repo: ws.isRepo ?? null,
        home: !!ws.isHome,
        group:
          grouped && (k === 0 || items[k - 1].m !== m)
            ? { name: rc ? rc.name : 'This computer', state: rc ? rc.state : null }
            : null,
        initials: initials(ws.name),
        colour: tileColour(ws.id),
        state,
        needs: needsCount,
        path: tildePath(ws.path),
        hint: i < 9 ? `⌥⌘${i + 1}` : null,
        label: `${ws.name}, ${desc}`,
      };
    });
  });

  constructor() {
    // Focus the panel when it opens so arrows / Enter / Esc reach it.
    afterRenderEffect(() => {
      this.panelRef()?.nativeElement.focus({ preventScroll: true });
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
    const i = this.workspaces().findIndex((w) => w.id === this.selectedId());
    this.active.set(Math.max(0, i));
    this.open.set(true);
  }

  close(refocus = false): void {
    this.open.set(false);
    if (refocus) this.triggerRef().nativeElement.focus();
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
    const n = this.rows().length + this.adds().length;
    switch (e.key) {
      case 'ArrowDown':
        this.active.update((i) => (i + 1) % n);
        break;
      case 'ArrowUp':
        this.active.update((i) => (i - 1 + n) % n);
        break;
      case 'Home':
        this.active.set(0);
        break;
      case 'End':
        this.active.set(n - 1);
        break;
      case 'Enter':
      case ' ': {
        const r = this.rows()[this.active()];
        if (r) this.pick(r.ws.id);
        else this.addProject(this.adds()[this.active() - this.rows().length]?.id ?? null);
        break;
      }
      case 'Escape':
        this.close(true);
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
