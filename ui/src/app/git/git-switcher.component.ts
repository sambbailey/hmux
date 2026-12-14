import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import type { BranchDto } from '../api.service';
import { GitViewService } from './git-view.service';

/**
 * The branch switcher: a popover under the top bar's branch button. Type to
 * filter local branches; ↑/↓ and Enter switch; ⌘Enter creates the typed name
 * from HEAD; Esc closes. Errors go to the strip and the popover stays.
 */
@Component({
  selector: 'hmx-git-switcher',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '(window:mousedown)': 'onOutside($event)' },
  template: `
    <div class="sw hmx-pop" role="dialog" aria-label="Switch branch">
      <input
        type="text"
        class="mono"
        placeholder="Switch to a branch"
        aria-label="Filter branches"
        spellcheck="false"
        autocomplete="off"
        [value]="filter()"
        (input)="onFilter($any($event.target).value)"
        (keydown)="onKey($event)"
      />
      <div class="list" role="listbox" aria-label="Local branches">
        @for (b of shown(); track b.name; let i = $index) {
          <button type="button" role="option" class="opt" [class.cur]="b.current" [class.act]="i === active()" [attr.aria-selected]="i === active()" (mousemove)="active.set(i)" (click)="pick(b)">
            <span class="ck" aria-hidden="true">{{ b.current ? '✓' : '' }}</span>
            <span class="nm mono">{{ b.name }}</span>
          </button>
        }
        @if (!shown().length && !typed()) {
          <div class="none">No branches</div>
        } @else if (!shown().length) {
          <button type="button" class="opt create" (click)="create()" >
            <span class="nm">Create branch "{{ typed() }}"</span><span class="kb mono">⌘↩</span>
          </button>
        }
      </div>
    </div>
  `,
  styles: `
    .sw { position: absolute; top: calc(100% + 4px); left: 0; z-index: 60; width: 280px; padding: 6px; display: flex; flex-direction: column; gap: 6px; }
    input { height: 28px; padding: 0 8px; border: 1px solid var(--border); border-radius: 6px; background: var(--input-bg); color: var(--text); font-size: calc(12px * var(--text-scale, 1)); }
    input:focus-visible { outline: 2px solid var(--accent); outline-offset: -1px; }
    .list { display: flex; flex-direction: column; max-height: 280px; overflow: auto; }
    .opt { display: flex; align-items: center; gap: 6px; height: 26px; padding: 0 6px; border: 0; border-radius: 5px; background: transparent; color: var(--text-2); font: inherit; font-size: calc(12px * var(--text-scale, 1)); text-align: left; cursor: default; }
    .opt.act { background: var(--hover-strong); color: var(--text); }
    .opt.cur { color: var(--text); font-weight: 600; }
    .opt:disabled { opacity: 0.5; }
    .ck { flex: none; width: 12px; color: var(--text-3); }
    .nm { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .none { padding: 6px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .kb { flex: none; color: var(--text-3); }
    .mono { font-family: var(--font-mono); }
  `,
})
export class GitSwitcherComponent {
  readonly workspaceId = input.required<string>();
  /** The graph's branches; only the local ones are listed. */
  readonly branches = input<BranchDto[]>([]);
  /** Dismissed, or a branch was made or switched to. */
  readonly closed = output<void>();
  /** git switched the checkout. */
  readonly switched = output<void>();

  protected readonly svc = inject(GitViewService);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  protected readonly filter = signal('');
  protected readonly active = signal(0);
  protected readonly typed = computed(() => this.filter().trim());
  protected readonly shown = computed(() => {
    const q = this.typed().toLowerCase();
    const local = this.branches().filter((b) => !b.remote && b.name.toLowerCase().includes(q));
    return [...local.filter((b) => b.current), ...local.filter((b) => !b.current)];
  });

  constructor() {
    queueMicrotask(() => this.host.nativeElement.querySelector('input')?.focus());
    effect(() => {
      const n = this.shown().length;
      untracked(() => this.active.update((a) => Math.min(a, Math.max(0, n - 1))));
    });
  }

  protected onFilter(v: string): void {
    this.filter.set(v);
    this.active.set(0);
  }

  protected onKey(e: KeyboardEvent): void {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      this.closed.emit();
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const n = this.shown().length;
      if (n) this.active.update((a) => (a + (e.key === 'ArrowDown' ? 1 : n - 1)) % n);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      if (e.metaKey || e.ctrlKey) void this.create();
      else {
        const b = this.shown()[this.active()];
        if (b) void this.pick(b);
      }
    }
  }

  protected async pick(b: BranchDto): Promise<void> {
    if (b.current) {
      this.closed.emit();
      return;
    }
    if (await this.svc.switchBranch(this.workspaceId(), b.name, false)) this.done();
  }

  protected async create(): Promise<void> {
    const name = this.typed();
    if (!name) return;
    if (await this.svc.switchBranch(this.workspaceId(), name, true)) this.done();
  }

  private done(): void {
    this.switched.emit();
    this.closed.emit();
  }

  /** A press outside closes it; the branch button toggles it itself. */
  protected onOutside(e: Event): void {
    const t = e.target as Element | null;
    if (!this.host.nativeElement.contains(t) && !t?.closest?.('.bname')) this.closed.emit();
  }
}
