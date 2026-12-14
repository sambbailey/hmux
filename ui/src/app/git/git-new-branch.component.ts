import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { GitViewService } from './git-view.service';

/** Where a new branch starts, as the popover words it: HEAD, a branch, or a commit's short SHA. */
function fromLabel(from: string | null): string {
  if (from === null) return 'HEAD';
  return /^[0-9a-f]{40}$/.test(from) ? from.slice(0, 7) : from;
}

/**
 * The new-branch popover: a name, and where it starts. Enter creates the
 * branch and switches to it; a git error stays in the popover with the name.
 */
@Component({
  selector: 'hmx-git-new-branch',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    '(window:mousedown)': 'onOutside($event)',
    '(window:keydown.escape)': 'onWindowEscape()',
  },
  template: `
    @if (svc.newBranch(); as nb) {
      <div class="nb hmx-pop" role="dialog" aria-label="New branch" [style.left.px]="nb.x" [style.top.px]="nb.y" (keydown.escape)="close($event)">
        <input type="text" class="mono" placeholder="New branch name" aria-label="New branch name" spellcheck="false" autocomplete="off" [value]="name()" (input)="name.set($any($event.target).value)" (keydown.enter)="create()" />
        <div class="from">from <span class="mono">{{ label() }}</span></div>
      </div>
    }
  `,
  styles: `
    .nb { position: fixed; z-index: 60; width: 248px; padding: 8px; display: flex; flex-direction: column; gap: 6px; }
    input { height: 28px; padding: 0 8px; border: 1px solid var(--border); border-radius: 6px; background: var(--input-bg); color: var(--text); font-size: calc(12px * var(--text-scale, 1)); }
    input:focus-visible { outline: 2px solid var(--accent); outline-offset: -1px; }
    .from { padding: 0 2px; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .mono { font-family: var(--font-mono); }
  `,
})
export class GitNewBranchComponent {
  readonly workspaceId = input.required<string>();
  /** The branch was made and checked out. */
  readonly done = output<void>();

  protected readonly svc = inject(GitViewService);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  protected readonly name = signal('');
  protected readonly label = computed(() => fromLabel(this.svc.newBranch()?.from ?? null));

  constructor() {
    // Each time it opens: an empty name, and the cursor in it.
    effect(() => {
      if (!this.svc.newBranch()) return;
      untracked(() => {
        this.name.set('');
        queueMicrotask(() => this.host.nativeElement.querySelector('input')?.focus());
      });
    });
  }

  protected async create(): Promise<void> {
    const nb = this.svc.newBranch();
    const name = this.name().trim();
    if (!nb || !name) return;
    if (await this.svc.switchBranch(this.workspaceId(), name, true, nb.from)) {
      this.svc.newBranch.set(null);
      this.done.emit();
    }
  }

  protected close(e: Event): void {
    e.stopPropagation();
    this.svc.newBranch.set(null);
  }

  /** Esc closes it wherever focus is. */
  protected onWindowEscape(): void {
    this.svc.newBranch.set(null);
  }

  protected onOutside(e: Event): void {
    if (this.svc.newBranch() && !this.host.nativeElement.contains(e.target as Node)) this.svc.newBranch.set(null);
  }
}
