import { ChangeDetectionStrategy, Component, ElementRef, OnInit, inject, input, output, signal } from '@angular/core';
import { FsListingDto, HmuxApi } from './api.service';

/**
 * Pick a folder on a remote (its native picker is on another machine).
 * Starts at the remote's home; a repo is marked, since only repos get a board.
 */
@Component({
  selector: 'hmx-remote-folder-dialog',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { class: 'hmx-modal-backdrop', '(click)': 'onBackdrop($event)', '(keydown)': 'onKey($event)' },
  template: `
    <div class="hmx-modal dlg" role="dialog" aria-modal="true" aria-labelledby="rfd-title" tabindex="-1">
      <h2 id="rfd-title">Choose a folder on {{ remoteName() }}</h2>
      <div class="bar">
        <button type="button" class="up" aria-label="Parent folder" title="Parent folder" [disabled]="!listing()?.parent" (click)="up()">
          <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 13V3M3.5 7.5 8 3l4.5 4.5"/></svg>
        </button>
        <span class="cur mono" [title]="listing()?.path ?? ''">{{ listing()?.path ?? '…' }}</span>
      </div>
      @if (error(); as e) {
        <p class="err" role="alert">{{ e }}</p>
      }
      <div class="list" role="list">
        @for (e of listing()?.entries ?? []; track e.name) {
          <button type="button" class="entry" role="listitem" (click)="open(e.name)">
            <svg class="kind" [attr.data-repo]="e.isRepo" width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M1.75 4.5a1 1 0 0 1 1-1h3l1.5 1.75h6a1 1 0 0 1 1 1V11.5a1 1 0 0 1-1 1h-10.5a1 1 0 0 1-1-1z"/>
            </svg>
            <span class="nm">{{ e.name }}</span>
            @if (e.isRepo) { <span class="tag">repo</span> }
          </button>
        } @empty {
          @if (listing()) { <p class="none">No folders here.</p> }
        }
      </div>
      <div class="acts">
        <button type="button" class="btn" (click)="cancelled.emit()">Cancel</button>
        <button type="button" class="btn" [disabled]="!listing()" (click)="choose()">Choose this folder</button>
      </div>
    </div>
  `,
  styles: `
    :host { z-index: 110; }
    .dlg { width: min(460px, 100%); height: min(440px, 100%); padding: 18px 20px; gap: 10px; }
    h2 { margin: 0; font-size: calc(14px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .bar { display: flex; align-items: center; gap: 8px; min-width: 0; }
    .up { flex: none; display: grid; place-items: center; width: 26px; height: 26px; border: 1px solid var(--hairline); border-radius: 6px; background: transparent; color: var(--text-2); }
    .up:hover:not(:disabled) { background: var(--hover); color: var(--text); }
    .up:disabled { opacity: 0.4; }
    .cur { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); }
    .err { margin: 0; color: var(--danger); font-size: calc(12px * var(--text-scale, 1)); }
    .list { flex: 1; min-height: 0; overflow: auto; display: flex; flex-direction: column; gap: 1px; border: 1px solid var(--hairline); border-radius: 8px; padding: 4px; }
    .entry { display: flex; align-items: center; gap: 8px; min-height: 28px; padding: 0 8px; border: 0; border-radius: 6px; background: transparent; color: var(--text-2); font: inherit; font-size: calc(12.5px * var(--text-scale, 1)); text-align: left; }
    .entry:hover, .entry:focus-visible { background: var(--hover); color: var(--text); }
    .entry:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .kind { flex: none; color: var(--text-3); }
    .nm { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .tag { flex: none; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .none { margin: 8px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .acts { display: flex; justify-content: flex-end; gap: 8px; }
    .btn { min-height: 28px; padding: 0 12px; border: 1px solid var(--hairline); border-radius: 6px; background: transparent; color: var(--text-2); font-size: calc(12.5px * var(--text-scale, 1)); }
    .btn:hover:not(:disabled) { background: var(--hover); color: var(--text); }
    .btn:disabled { opacity: 0.4; }
    .btn:focus-visible, .up:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
  `,
})
export class RemoteFolderDialogComponent implements OnInit {
  readonly connectionId = input.required<string>();
  readonly remoteName = input.required<string>();
  readonly chosen = output<string>();
  readonly cancelled = output<void>();

  private readonly api = inject(HmuxApi);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef);
  protected readonly listing = signal<FsListingDto | null>(null);
  protected readonly error = signal<string | null>(null);

  ngOnInit(): void {
    void this.go('');
  }

  private async go(path: string): Promise<void> {
    try {
      this.listing.set(await this.api.fsList(path, this.connectionId()));
      this.error.set(null);
    } catch (e) {
      // Stay where we were: the error says why that folder did not open.
      this.error.set(e instanceof Error ? e.message : String(e));
    }
  }

  protected open(name: string): void {
    const at = this.listing()?.path;
    if (at) void this.go(at === '/' ? `/${name}` : `${at}/${name}`);
  }

  protected up(): void {
    const p = this.listing()?.parent;
    if (p) void this.go(p);
  }

  protected choose(): void {
    const at = this.listing()?.path;
    if (at) this.chosen.emit(at);
  }

  protected onBackdrop(e: MouseEvent): void {
    if (e.target === this.el.nativeElement) this.cancelled.emit();
  }

  protected onKey(e: KeyboardEvent): void {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      this.cancelled.emit();
    }
  }
}
