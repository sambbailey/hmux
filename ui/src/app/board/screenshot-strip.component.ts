import { ChangeDetectionStrategy, Component, effect, inject, input, model, signal, untracked } from '@angular/core';
import { HmuxApi } from '../api.service';
import { copyImage, savePasted } from '../attach-images';
import { WorkspaceStore } from '../workspace-store';
import { MAX_SCREENSHOTS, isScreenshot } from './board.service';

/**
 * A ticket's screenshots: thumbnails, a pick button, and `paste` for images on
 * the clipboard (the host's paste handler calls it). Up to five.
 */
@Component({
  selector: 'hmx-screenshot-strip',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
  <div class="shots" role="list" aria-label="Screenshots">
    @for (p of screenshots(); track p) {
      <div class="shot" role="listitem" [title]="p">
        @if (previews()[p]; as src) {
          <img [src]="src" alt="" />
        } @else {
          <span class="ph" aria-hidden="true"></span>
        }
        <button type="button" class="shot-remove" [attr.aria-label]="'Remove ' + baseName(p)" (click)="remove(p)">
          <svg width="9" height="9" viewBox="0 0 8 8" aria-hidden="true"><path d="M1.5 1.5l5 5M6.5 1.5l-5 5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/></svg>
        </button>
      </div>
    }
    @if (screenshots().length < max) {
      <button type="button" class="shot-add" title="Add screenshots (or paste / drop images)" (click)="pick()">
        <svg width="14" height="14" viewBox="0 0 12 12" aria-hidden="true"><rect x="1.25" y="1.75" width="9.5" height="8.5" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.1"/><circle cx="4.2" cy="4.6" r="0.9" fill="currentColor"/><path d="M1.6 9.2 4.6 6.6l2 1.7 1.6-1.3 2.3 2" fill="none" stroke="currentColor" stroke-width="1.1" stroke-linejoin="round"/></svg>
        <span>{{ screenshots().length ? 'Add' : 'Add screenshots' }}</span>
      </button>
    }
    @if (screenshots().length) { <span class="shot-count">{{ screenshots().length }}/{{ max }}</span> }
  </div>
  @if (shotNote(); as n) { <div class="shot-note" role="status">{{ n }}</div> }
  `,
  styles: `
    :host { display: block; }
    :host([hidden]) { display: none; }
    .shots { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; margin-top: 6px; }
    .shot { position: relative; width: 56px; height: 40px; border: 1px solid var(--border); border-radius: 4px; overflow: hidden; background: var(--hover); }
    .shot img { display: block; width: 100%; height: 100%; object-fit: cover; }
    .shot .ph { display: block; width: 100%; height: 100%; }
    .shot-remove {
      position: absolute; top: 2px; right: 2px; display: grid; place-items: center; width: 18px; height: 18px; padding: 0;
      border: 0; border-radius: 50%; background: var(--img-chip-bg); color: var(--img-chip-fg); opacity: 0;
    }
    .shot:hover .shot-remove, .shot-remove:focus-visible { opacity: 1; }
    .shot-add {
      display: inline-flex; align-items: center; gap: 5px; height: 24px; padding: 0 8px; border: 1px dashed var(--field-border);
      border-radius: 6px; background: transparent; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1));
    }
    .shot-add:hover { background: var(--hover); color: var(--text); }
    .shot-count { color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .shot-note { margin-top: 4px; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
  `,
})
export class ScreenshotStripComponent {
  private readonly api = inject(HmuxApi);
  private readonly store = inject(WorkspaceStore);
  protected readonly max = MAX_SCREENSHOTS;

  /** The ticket's workspace: the images are kept on its machine. */
  readonly workspaceId = input.required<string>();
  /** Image paths to attach; the owner of the strip holds them. */
  readonly screenshots = model<string[]>([]);
  /** Thumbnails (data URLs) by path. */
  protected readonly previews = signal<Record<string, string>>({});
  /** Why an image was not added (the limit, an unsupported type). */
  protected readonly shotNote = signal('');

  constructor() {
    effect(() => {
      const paths = this.screenshots();
      untracked(() => this.loadPreviews(paths));
    });
  }

  /** Add image paths, keeping at most `max`; says why any were left out. */
  protected add(paths: string[]): void {
    const next = [...this.screenshots()];
    let skipped = 0;
    let unsupported = 0;
    for (const p of paths) {
      if (!isScreenshot(p)) unsupported++;
      else if (next.includes(p)) continue;
      else if (next.length >= MAX_SCREENSHOTS) skipped++;
      else next.push(p);
    }
    this.shotNote.set(
      skipped ? `Up to ${MAX_SCREENSHOTS} screenshots per ticket.` : unsupported ? 'Screenshots must be PNG, JPEG, GIF or WebP images.' : '',
    );
    if (next.length !== this.screenshots().length) this.screenshots.set(next);
  }

  protected remove(path: string): void {
    this.shotNote.set('');
    this.screenshots.set(this.screenshots().filter((p) => p !== path));
  }

  async pick(): Promise<void> {
    const workspaceId = this.workspaceId();
    let paths: string[];
    try {
      paths = await this.api.pickImages();
    } catch {
      return; // picker unavailable or cancelled
    }
    // Picked on this machine: a remote's ticket gets a copy.
    if (this.store.workspaces().find((w) => w.id === workspaceId)?.connectionId) {
      const room = MAX_SCREENSHOTS - this.screenshots().length;
      try {
        const there = await Promise.all(paths.slice(0, room).map((p) => copyImage(this.api, p, { workspaceId })));
        paths = [...there, ...paths.slice(room)];
      } catch {
        this.shotNote.set('That image could not be attached.');
        return;
      }
    }
    this.add(paths);
  }

  /** A pasted image (a screenshot on the clipboard) is saved and attached; pasted text stays text. */
  paste(e: ClipboardEvent): void {
    const items = Array.from(e.clipboardData?.items ?? []);
    const images = items.filter((i) => i.kind === 'file' && i.type.startsWith('image/'));
    if (!images.length) return;
    if (!items.some((i) => i.kind === 'string' && i.type === 'text/plain')) e.preventDefault();
    for (const item of images) {
      const file = item.getAsFile();
      if (!file) continue;
      if (this.screenshots().length >= MAX_SCREENSHOTS) {
        this.shotNote.set(`Up to ${MAX_SCREENSHOTS} screenshots per ticket.`);
        return;
      }
      void savePasted(this.api, file, { workspaceId: this.workspaceId() })
        .then((path) => this.add([path]))
        .catch(() => this.shotNote.set('That image could not be attached.'));
    }
  }

  protected baseName(path: string): string {
    return path.split('/').filter(Boolean).pop() ?? path;
  }

  private loadPreviews(paths: string[]): void {
    const have = this.previews();
    const kept = Object.fromEntries(Object.entries(have).filter(([p]) => paths.includes(p)));
    if (Object.keys(kept).length !== Object.keys(have).length) this.previews.set(kept);
    for (const p of paths) {
      if (p in kept) continue;
      this.api
        .imagePreview(p, { workspaceId: this.workspaceId() })
        .then((src) => {
          if (this.screenshots().includes(p)) this.previews.update((m) => ({ ...m, [p]: src }));
        })
        .catch(() => {});
    }
  }
}
