import { ChangeDetectionStrategy, Component, effect, inject, input, signal, untracked } from '@angular/core';
import { FileDiffsComponent } from '../board/file-diffs.component';
import { FileView, fileRows } from '../board/file-rows';
import { GitViewService } from '../git/git-view.service';
import { WorkspaceStore } from '../workspace-store';
import { LinkService } from './link.service';

/** See changes: what the remote's base changes, in the Git view's commit area. */
@Component({
  selector: 'hmx-link-changes',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [FileDiffsComponent],
  template: `
    <header>
      <span class="title">Changes on {{ name() }}</span>
      <span class="hmx-pop-muted">Not on this Mac yet</span>
      <button type="button" class="hmx-gbtn" (click)="gitView.compare.set(null)">Back<span class="long">&ngsp;to history</span></button>
    </header>
    <div class="body">
      @if (error()) {
        <div class="note">{{ error() }}</div>
      } @else if (files(); as list) {
        @if (list.length) {
          <hmx-file-diffs [files]="list" />
        } @else {
          <div class="note">Nothing differs.</div>
        }
      } @else {
        <div class="note" aria-busy="true">Loading…</div>
      }
    </div>
  `,
  styles: `
    :host { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
    header { container-type: inline-size; display: flex; align-items: center; gap: 10px; padding: 8px 12px; border-bottom: 1px solid var(--hairline); }
    .title { font-weight: 600; }
    header button { margin-left: auto; flex: none; }
    .title, header button { white-space: nowrap; }
    .title { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
    @container (max-width: 320px) { .long, header .hmx-pop-muted { display: none; } }
    header .hmx-pop-muted { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .body { flex: 1; min-height: 0; overflow: auto; padding: 10px 12px; }
    .note { color: var(--text-3); }
  `,
})
export class LinkChangesComponent {
  readonly workspaceId = input.required<string>();
  protected readonly gitView = inject(GitViewService);
  private readonly links = inject(LinkService);
  private readonly store = inject(WorkspaceStore);
  protected readonly files = signal<FileView[] | null>(null);
  protected readonly error = signal('');

  constructor() {
    effect(() => {
      const id = this.workspaceId();
      // A new fetch changes the tip.
      this.links.state(id)()?.tip;
      untracked(() => void this.load(id));
    });
  }

  protected name(): string {
    return this.store.workspaces().find((w) => w.id === this.workspaceId())?.link?.remoteName ?? 'the remote';
  }

  private async load(id: string): Promise<void> {
    try {
      const files = await this.links.changes(id);
      if (id !== this.workspaceId()) return;
      this.files.set(files.map((f) => ({ path: f.path, status: f.status, rows: fileRows(f) })));
      this.error.set('');
    } catch (e) {
      this.error.set(e instanceof Error ? e.message : String(e));
    }
  }
}
