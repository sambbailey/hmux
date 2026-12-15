import { ChangeDetectionStrategy, Component, ElementRef, OnInit, computed, inject, input, output, signal } from '@angular/core';
import { HmuxApi, type BranchDto } from '../api.service';
import { ago } from '../notifications.service';
import { GitViewService } from './git-view.service';

/** One row of the picker: create the typed name, a local branch, or a remote one to check out. */
export interface PickRow {
  kind: 'create' | 'local' | 'remote';
  /** Branch name as shown (`origin/x` for a remote). */
  name: string;
  /** Age and ↑ count, muted. */
  meta: string;
  current: boolean;
}

const REMOTE_MAX = 30;

/** "origin/feat/x" → "feat/x". */
export function localName(remote: string): string {
  const i = remote.indexOf('/');
  return i < 0 ? remote : remote.slice(i + 1);
}

/**
 * The picker's rows for `typed`: Create (when the name isn't a local branch yet),
 * local branches newest first, then remote branches that have no local copy.
 */
export function pickRows(branches: BranchDto[], typed: string, now: number): PickRow[] {
  const q = typed.trim().toLowerCase();
  const meta = (b: BranchDto) => [b.timeSecs ? ago(b.timeSecs * 1000, now) : '', b.ahead && !b.remote ? `↑${b.ahead}` : ''].filter(Boolean).join(' · ');
  const local = branches.filter((b) => !b.remote).sort((a, b) => b.timeSecs - a.timeSecs);
  const localNames = new Set(local.map((b) => b.name));
  const remote = branches
    .filter((b) => b.remote && !b.name.endsWith('/HEAD') && !localNames.has(localName(b.name)))
    .sort((a, b) => b.timeSecs - a.timeSecs);
  const match = (b: BranchDto) => b.name.toLowerCase().includes(q);
  const rows: PickRow[] = [];
  if (q && !localNames.has(typed.trim())) rows.push({ kind: 'create', name: typed.trim(), meta: '', current: false });
  for (const b of local.filter(match)) rows.push({ kind: 'local', name: b.name, meta: meta(b), current: b.current });
  for (const b of remote.filter(match).slice(0, REMOTE_MAX)) rows.push({ kind: 'remote', name: b.name, meta: meta(b), current: false });
  return rows;
}

/**
 * The Git pane's branch picker: type to filter; ↵ switches (a remote branch is
 * checked out as a local one that tracks it); a Create row offers the typed
 * name from the current branch (⌘↵). Esc or a press outside closes.
 */
@Component({
  selector: 'hmx-git-branch-picker',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '(window:mousedown)': 'onOutside($event)' },
  template: `
    <div class="bp hmx-pop" role="dialog" aria-label="Switch or create a branch">
      <input
        type="text"
        class="q mono"
        placeholder="Switch to or create a branch"
        aria-label="Branch name"
        spellcheck="false"
        autocomplete="off"
        [value]="filter()"
        (input)="onFilter($any($event.target).value)"
        (keydown)="onKey($event)"
      />
      <div class="list" role="listbox" aria-label="Branches">
        @for (r of rows(); track r.kind + r.name; let i = $index) {
          @if (r.kind === 'create') {
            <button type="button" role="option" class="opt create" [class.act]="i === active()" [attr.aria-selected]="i === active()" (mousemove)="active.set(i)" (click)="run(r)">
              <span class="ic" aria-hidden="true"><svg width="11" height="11" viewBox="0 0 12 12"><path d="M6 2.5v7M2.5 6h7" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/></svg></span>
              <span class="nm">Create <span class="mono">{{ r.name }}</span></span>
              <span class="meta">from {{ current() }}</span>
            </button>
            @if (rows().length > 1) {
              <div class="sep"></div>
            }
          } @else {
            @if (head(i) === 'local') {
              <div class="cap">Branches</div>
            } @else if (head(i) === 'remote') {
              <div class="cap">Remote</div>
            }
            <button type="button" role="option" class="opt" [class.cur]="r.current" [class.act]="i === active()" [attr.aria-selected]="i === active()" (mousemove)="active.set(i)" (click)="run(r)">
              <span class="ic" aria-hidden="true">
                @if (r.current) {
                  <svg width="11" height="11" viewBox="0 0 12 12"><path d="M2.5 6.2l2.3 2.3 4.7-4.7" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>
                }
              </span>
              <span class="nm mono">{{ r.name }}</span>
              @if (r.meta) {
                <span class="meta">{{ r.meta }}</span>
              }
            </button>
          }
        }
        @if (!rows().length) {
          <div class="none">{{ loaded() ? 'No branches' : 'Loading…' }}</div>
        }
      </div>
      <div class="keys" aria-hidden="true"><span><span class="mono">↵</span> switch</span><span><span class="mono">⌘↵</span> create</span><span><span class="mono">esc</span> close</span></div>
    </div>
  `,
  styles: `
    :host { position: absolute; top: calc(100% - 2px); left: 6px; z-index: 40; }
    button, input { font: inherit; color: inherit; }
    .bp { width: 300px; box-sizing: border-box; padding: 6px; display: flex; flex-direction: column; gap: 6px; }
    .mono { font-family: var(--font-mono); }
    .q { height: 30px; padding: 0 8px; border: 1px solid var(--border); border-radius: 6px; background: var(--input-bg); color: var(--text); font-size: calc(12px * var(--text-scale, 1)); }
    .q:focus { border-color: var(--focus-border); outline: none; }
    .q::placeholder { color: var(--text-3); font-family: var(--font-sans); }
    .list { display: flex; flex-direction: column; max-height: 320px; overflow: auto; }
    .opt { display: flex; align-items: center; gap: 8px; min-height: 28px; padding: 0 8px; border: 0; border-radius: 6px; background: transparent; color: var(--text-2); text-align: left; font-size: calc(12px * var(--text-scale, 1)); cursor: default; }
    .opt.create { min-height: 30px; font-size: calc(12.5px * var(--text-scale, 1)); color: var(--text); }
    .opt.act { background: var(--hover-strong); color: var(--text); }
    .opt.cur { color: var(--text); }
    .opt:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .ic { flex: none; width: 12px; display: grid; place-items: center; color: var(--text-2); }
    .nm { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .meta { flex: none; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .sep { flex: none; height: 1px; margin: 4px 6px; background: var(--hairline); }
    .cap { padding: 4px 8px 2px; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .none { padding: 6px 8px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .keys { display: flex; gap: 12px; padding: 6px 8px 2px; border-top: 1px solid var(--hairline); color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
  `,
})
export class GitBranchPickerComponent implements OnInit {
  readonly workspaceId = input.required<string>();
  /** The checked-out branch (what Create starts from). */
  readonly current = input.required<string>();
  /** Dismissed, or a branch was switched to or made. */
  readonly closed = output<void>();

  private readonly api = inject(HmuxApi);
  private readonly svc = inject(GitViewService);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);

  protected readonly filter = signal('');
  protected readonly active = signal(0);
  protected readonly loaded = signal(false);
  private readonly branches = signal<BranchDto[]>([]);
  protected readonly rows = computed(() => pickRows(this.branches(), this.filter(), Date.now()));

  ngOnInit(): void {
    queueMicrotask(() => this.host.nativeElement.querySelector<HTMLInputElement>('input')?.focus());
    void this.api.gitGraph(this.workspaceId(), 1).then(
      (g) => {
        this.branches.set(g?.branches ?? []);
        this.loaded.set(true);
        this.active.set(this.defaultActive());
      },
      () => this.loaded.set(true),
    );
  }

  /** The first branch match, so typing part of a name and ↵ switches to it; Create only when nothing else matches. */
  private defaultActive(): number {
    const rows = this.rows();
    const i = rows.findIndex((r) => r.kind !== 'create');
    return i < 0 ? 0 : i;
  }

  /** Where a section caption goes: before the first local and the first remote row. */
  protected head(i: number): 'local' | 'remote' | null {
    const rows = this.rows();
    const r = rows[i];
    if (r.kind === 'create') return null;
    return rows[i - 1]?.kind === r.kind ? null : r.kind;
  }

  protected onFilter(v: string): void {
    this.filter.set(v);
    this.active.set(this.defaultActive());
  }

  protected onKey(e: KeyboardEvent): void {
    const n = this.rows().length;
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      this.closed.emit();
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (n) this.active.update((a) => (a + (e.key === 'ArrowDown' ? 1 : n - 1)) % n);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      if (e.metaKey || e.ctrlKey) {
        const c = this.rows().find((r) => r.kind === 'create');
        if (c) void this.run(c);
      } else {
        const r = this.rows()[this.active()];
        if (r) void this.run(r);
      }
    }
  }

  protected async run(r: PickRow): Promise<void> {
    if (r.current) {
      this.closed.emit();
      return;
    }
    const ws = this.workspaceId();
    const ok =
      r.kind === 'create'
        ? await this.svc.switchBranch(ws, r.name, true)
        : // A remote branch: git creates a local one that tracks it.
          await this.svc.switchBranch(ws, r.kind === 'remote' ? localName(r.name) : r.name, false);
    if (ok) this.closed.emit();
  }

  /** A press outside closes it; the branch button toggles it itself. */
  protected onOutside(e: Event): void {
    const t = e.target as Element | null;
    if (!this.host.nativeElement.contains(t) && !t?.closest?.('.brbtn')) this.closed.emit();
  }
}
