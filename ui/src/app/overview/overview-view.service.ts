import { computed, inject, Injectable, Injector, signal } from '@angular/core';
import { leaves } from '../group-layout';
import { SimStore } from '../sim/sim-store';
import { splitOf } from '../strip';
import { WorkspaceStore } from '../workspace-store';
import type { NeedCard, WorkRow } from './sidebar-model';

const KEY = 'hmux.overview.';
export const WIDTH = { usual: 320, min: 260, max: 480 };

/**
 * Overview: every agent in a sidebar, and the picked one beside it. It lies over
 * whatever is open (tabs, board, Git) and changes none of it. ⌥⌘0 toggles it.
 * What it remembers is this window's own, across launches.
 */
@Injectable({ providedIn: 'root' })
export class OverviewViewService {
  /** Open when hmux quit: open again, on the same agent. */
  readonly visible = signal(read('open') === true);
  /** The agent open beside the sidebar. */
  readonly panel = signal<string | null>(null);
  /** The subagent of a terminal tab shown there instead of its output. */
  readonly sub = signal<string | null>(null);

  private readonly store = inject(WorkspaceStore);
  private readonly injector = inject(Injector);
  /** The split the open agent is part of in its workspace: shown whole here too. */
  readonly split = computed(() => {
    const ws = this.store.workspaceOf(this.panel() ?? '');
    if (!ws?.groups?.length) return null;
    const sims = this.injector.get(SimStore).tabs(ws);
    const split = splitOf(ws, this.panel(), sims);
    return split && { ...split, ws, sims };
  });
  private readonly picked = signal<string | null>(null);
  /** The simulator in that split that has the keyboard; null when an agent has. */
  readonly sim = computed(() => {
    const [id, s] = [this.picked(), this.split()];
    return s && s.sims.some((x) => x.id === id) && leaves(s.group.tree).includes(id!) ? id : null;
  });

  /** Workspaces folded (true) by hand. */
  readonly folds = signal(savedFolds());
  readonly width = signal(savedWidth());
  /** Collapsed to icons; apart from the workspace sidebar's own. */
  readonly rail = signal(read('rail') === true);
  private readonly window = signal(innerWidth);
  /** Too narrow for two: an opened agent covers the sidebar. */
  readonly narrow = computed(() => this.window() < 900);
  /** Never so wide that the agent beside it has no room. */
  readonly sideWidth = computed(() => Math.max(WIDTH.min, Math.min(this.width(), this.window() - 520)));
  /** Where the title bar starts: beside the wide sidebar, which reaches the top of the window. */
  readonly barStart = computed(() => (this.visible() && !this.rail() && !this.narrow() ? this.sideWidth() : 0));

  constructor() {
    addEventListener('resize', () => this.window.set(innerWidth));
    if (this.visible() && !this.narrow()) this.panel.set(this.last());
  }

  isFolded(wsId: string): boolean {
    return this.folds()[wsId] ?? false;
  }

  setFold(wsId: string, folded: boolean): void {
    this.folds.update((f) => ({ ...f, [wsId]: folded }));
    write('folds', this.folds());
  }

  /** null: the usual width again. */
  setWidth(px: number | null): void {
    this.width.set(clampWidth(px ?? WIDTH.usual));
    write('width', px === null ? null : this.width());
  }

  toggleRail(): void {
    this.rail.update((r) => !r);
    write('rail', this.rail() || null);
  }

  /** On the agent just worked with; in a narrow window that would cover the list. */
  open(agentId: string | null = null): void {
    if (agentId && !this.visible() && !this.narrow()) this.show(agentId);
    this.visible.set(true);
    write('open', true);
  }

  /** Open an agent beside the sidebar, or one of a terminal tab's subagents. */
  show(agentId: string, sub: string | null = null): void {
    this.panel.set(agentId);
    this.sub.set(sub);
    this.picked.set(null);
    write('last', agentId);
  }

  /** A cell of the split was clicked or got the keyboard. A click says so twice. */
  focusCell(id: string): void {
    const s = this.split();
    const sim = s?.sims.some((x) => x.id === id) ? id : null;
    this.picked.set(sim);
    if (!s || sim || s.cell === id) return;
    this.panel.set(id);
    write('last', id);
  }

  /** This agent's chat or terminal is up here, so its pane underneath lets go of it. */
  holds(id: string): boolean {
    if (!this.visible()) return false;
    if (this.panel() === id) return true;
    const s = this.split();
    return !!s && id !== s.cell && leaves(s.group.tree).includes(id);
  }

  /** Open an agent beside the sidebar once its row is there, with the keyboard in it. */
  readonly wanted = signal<string | null>(null);

  /** The agent looked at last, also before a restart. */
  last(): string | null {
    const id = read('last');
    return typeof id === 'string' ? id : null;
  }

  /** It is the one open beside the sidebar. */
  shows(r: WorkRow | NeedCard): boolean {
    const [open, sim] = [this.panel(), this.sim()];
    if (sim) return 'sim' in r && r.sim?.id === sim;
    return open !== null && (r.agent?.id === open || ('ask' in r && r.ticket?.t.reviewerId === open));
  }

  close(): void {
    this.panel.set(null);
    this.wanted.set(null);
    this.visible.set(false);
    write('open', null);
  }
}

function clampWidth(px: number): number {
  return Math.min(WIDTH.max, Math.max(WIDTH.min, Math.round(px)));
}

function savedWidth(): number {
  const n = read('width');
  return typeof n === 'number' ? clampWidth(n) : WIDTH.usual;
}

function savedFolds(): Readonly<Record<string, boolean>> {
  const f = read('folds');
  return f && typeof f === 'object' ? Object.fromEntries(Object.entries(f).filter(([, v]) => typeof v === 'boolean')) : {};
}

function read(name: string): unknown {
  try {
    return JSON.parse(localStorage.getItem(KEY + name) ?? 'null');
  } catch {
    return null;
  }
}

/** Storage off: it still holds until hmux quits. */
function write(name: string, value: unknown): void {
  try {
    if (value === null) localStorage.removeItem(KEY + name);
    else localStorage.setItem(KEY + name, JSON.stringify(value));
  } catch {
    /* see above */
  }
}
