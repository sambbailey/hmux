import { NgTemplateOutlet } from '@angular/common';
import { ChangeDetectionStrategy, Component, ElementRef, Injector, afterNextRender, effect, inject, input, model, output, signal, untracked } from '@angular/core';
import { HmuxApi } from '../api.service';
import { MAX_SCREENSHOTS, isScreenshot } from './board.service';

/**
 * A ticket being written: a card-shaped draft at the top of Backlog that can
 * expand to a centred modal editor over the board. Both views edit the same
 * fields (owned by the board, so collapsing or expanding loses nothing);
 * the board creates or discards. Esc collapses the modal, or cancels the
 * inline one; ⌘/Ctrl+Enter creates from either. Up to five screenshots
 * (picked, pasted, or dropped on the board) go to the agent as images.
 */
@Component({
  selector: 'hmx-ticket-draft',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [NgTemplateOutlet],
  host: {
    '(paste)': 'onPaste($event)',
    '(keydown.escape)': 'onEscape($event)',
    '(keydown.meta.enter)': 'onCreate($event)',
    '(keydown.control.enter)': 'onCreate($event)',
    '[class.full]': 'expanded()',
  },
  template: `
    @if (expanded()) {
      <div class="hmx-modal-backdrop draft-full" role="dialog" aria-modal="true" aria-label="New ticket">
        <div class="hmx-modal sheet">
          <div class="bar">
            <span class="label">New ticket</span>
            <button type="button" class="icon collapse" aria-label="Collapse to card" title="Collapse (Esc)" (click)="setExpanded(false)">
              <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M10 2v4h4M6 14v-4H2M10 6l4-4M6 10l-4 4" /></svg>
            </button>
          </div>
          <input class="d-title big" type="text" placeholder="Title" aria-label="Title" autocomplete="off" spellcheck="false"
            [value]="title()" (input)="title.set($any($event.target).value)" (keydown.enter)="onCreate($event)" />
          <label class="field">Description (markdown)
            <textarea class="d-desc grow" placeholder="What should the agent do?" spellcheck="false"
              [value]="description()" (input)="description.set($any($event.target).value)"></textarea>
          </label>
          <label class="field">{{ epic() ? 'Done when (whole epic)' : 'Acceptance criteria' }}
            <textarea class="d-acc" rows="4" placeholder="How will we know it is done?" spellcheck="false"
              [value]="acceptance()" (input)="acceptance.set($any($event.target).value)"></textarea>
          </label>
          <label class="epic-toggle"><input class="d-epic" type="checkbox" [checked]="epic()" (change)="epic.set($any($event.target).checked)" />Epic <span class="label">split into sub-tasks, run by a lead</span></label>
          <div class="field">Screenshots <ng-container [ngTemplateOutlet]="shots" /></div>
          @if (error(); as e) { <div class="d-error" role="alert">{{ e }}</div> }
          <div class="actions">
            <span class="hint">⌘↵ to create</span>
            <button type="button" class="btn d-cancel" (click)="cancel.emit()">Cancel</button>
            <button type="button" class="btn d-save-draft" title="Save as a draft: not started until you mark it ready" [disabled]="!title().trim() || creating()" (click)="saveDraft.emit()">Save draft</button>
          <button type="button" class="btn primary d-create" title="Create (⌘↵)" [disabled]="!title().trim() || creating()" (click)="create.emit()">Create</button>
          </div>
        </div>
      </div>
    } @else {
      <div class="card">
        <div class="top">
          <span class="dot" aria-hidden="true"></span>
          <span class="label">New ticket</span>
          <button type="button" class="icon expand" aria-label="Expand to full screen" title="Expand" (click)="setExpanded(true)">
            <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M9.5 2H14v4.5M6.5 14H2V9.5M14 2L9 7M2 14l5-5" /></svg>
          </button>
        </div>
        <input class="d-title" type="text" placeholder="Title" aria-label="Title" autocomplete="off" spellcheck="false"
          [value]="title()" (input)="title.set($any($event.target).value)" (keydown.enter)="onCreate($event)" />
        <textarea class="d-desc" rows="3" placeholder="Short description" aria-label="Description" spellcheck="false"
          [value]="description()" (input)="description.set($any($event.target).value)"></textarea>
        @if (epic()) {
          <textarea class="d-acc" rows="2" placeholder="Done when (whole epic)" aria-label="Done when (whole epic)" spellcheck="false"
            [value]="acceptance()" (input)="acceptance.set($any($event.target).value)"></textarea>
        }
        <label class="epic-toggle"><input class="d-epic" type="checkbox" [checked]="epic()" (change)="epic.set($any($event.target).checked)" />Epic</label>
        <ng-container [ngTemplateOutlet]="shots" />
        @if (error(); as e) { <div class="d-error" role="alert">{{ e }}</div> }
        <div class="actions">
          <span class="hint" aria-hidden="true">⌘↵</span>
          <button type="button" class="btn d-cancel" (click)="cancel.emit()">Cancel</button>
          <button type="button" class="btn d-save-draft" title="Save as a draft: not started until you mark it ready" [disabled]="!title().trim() || creating()" (click)="saveDraft.emit()">Save draft</button>
          <button type="button" class="btn primary d-create" title="Create (⌘↵)" [disabled]="!title().trim() || creating()" (click)="create.emit()">Create</button>
        </div>
      </div>
    }
    <ng-template #shots>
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
    </ng-template>
  `,
  styles: `
    :host { display: block; }
    button { font: inherit; color: inherit; cursor: default; }
    button:focus-visible, input:focus-visible, textarea:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .card { box-sizing: border-box; padding: 8px 10px; border: 1px solid var(--border); border-radius: 6px; background: var(--surface); font-size: calc(12.5px * var(--text-scale, 1)); }
    .top { display: flex; align-items: center; gap: 6px; min-height: 18px; }
    .dot { flex: none; width: 7px; height: 7px; border-radius: 50%; background: var(--st-idle); }
    .epic-toggle { display: flex; align-items: center; gap: 6px; margin-top: 6px; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); }
    .epic-toggle input { width: auto; margin: 0; }
    .label { color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .icon { margin-left: auto; display: grid; place-items: center; width: 24px; height: 24px; padding: 0; border: 0; border-radius: 4px; background: transparent; color: var(--text-3); }
    .icon:hover { background: var(--hover); color: var(--text); }
    input, textarea {
      width: 100%; box-sizing: border-box; color: var(--text); background: transparent; border: 0; border-radius: 4px;
      font: inherit; font-size: inherit; resize: none;
    }
    .card input { margin-top: 4px; padding: 2px 0; }
    .card textarea { margin-top: 2px; padding: 2px 0; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); }
    input:focus, textarea:focus { outline: none; }
    .card input:focus-visible, .card textarea:focus-visible { outline: none; }
    ::placeholder { color: var(--text-3); }
    .actions { display: flex; align-items: center; justify-content: flex-end; gap: 6px; margin-top: 6px; }
    .btn {
      min-height: 24px; padding: 0 10px; border: 1px solid var(--field-border); border-radius: 6px; background: transparent;
      color: var(--text-2); font-size: calc(12px * var(--text-scale, 1));
    }
    .btn:hover { background: var(--hover); color: var(--text); }
    .btn.primary { background: var(--primary-bg); border-color: var(--primary-bg); color: var(--primary-fg); font-weight: 500; }
    .btn:disabled { opacity: 0.4; }
    .d-error { margin-top: 6px; color: var(--danger); font-size: calc(12px * var(--text-scale, 1)); overflow-wrap: anywhere; }
    .hint { margin-right: auto; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }

    /* Expanded editor: the shared modal frame (styles.css), as Settings used. */
    .sheet { box-sizing: border-box; gap: 14px; padding: 20px 32px 24px; overflow-y: auto; }
    .bar { display: flex; align-items: center; }
    .bar .label { font-size: calc(12px * var(--text-scale, 1)); }
    .big { padding: 6px 0; font-size: calc(24px * var(--text-scale, 1)); font-weight: 600; border-bottom: 1px solid var(--hairline); border-radius: 0; }
    .field { display: flex; flex-direction: column; gap: 6px; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .field textarea {
      padding: 8px 10px; color: var(--text); border: 1px solid var(--field-border); border-radius: 6px;
      font-size: calc(13.5px * var(--text-scale, 1)); line-height: 1.5; resize: vertical;
    }
    .field textarea:focus { border-color: var(--focus-border); }
    .grow { flex: 1; min-height: 120px; }

    .shots { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; margin-top: 6px; }
    .field .shots { margin-top: 0; }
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
export class TicketDraftComponent {
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly injector = inject(Injector);
  private readonly api = inject(HmuxApi);
  protected readonly max = MAX_SCREENSHOTS;

  readonly title = model('');
  readonly description = model('');
  readonly acceptance = model('');
  /** Image paths to attach; the board owns them like the text fields. */
  readonly screenshots = model<string[]>([]);
  /** Thumbnails (data URLs) by path. */
  protected readonly previews = signal<Record<string, string>>({});
  /** Why an image was not added (the limit, an unsupported type). */
  protected readonly shotNote = signal('');
  readonly expanded = model(false);
  /** Create an epic: split into sub-tasks and run by a lead. */
  readonly epic = model(false);
  readonly creating = input(false);
  /** Why the last create failed; shown in whichever view is open. */
  readonly error = input('');
  readonly create = output<void>();
  /** Create parked: a draft the owner marks ready later. */
  readonly saveDraft = output<void>();
  readonly cancel = output<void>();

  constructor() {
    afterNextRender(() => this.focusTitle());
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

  protected async pick(): Promise<void> {
    try {
      this.add(await this.api.pickImages());
    } catch {
      /* picker unavailable or cancelled */
    }
  }

  /** A pasted image (a screenshot on the clipboard) is saved and attached; pasted text stays text. */
  protected onPaste(e: ClipboardEvent): void {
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
      void readBase64(file)
        .then((data) => this.api.savePastedImage(data, file.type))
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
        .imagePreview(p)
        .then((src) => {
          if (this.screenshots().includes(p)) this.previews.update((m) => ({ ...m, [p]: src }));
        })
        .catch(() => {});
    }
  }

  protected setExpanded(v: boolean): void {
    this.expanded.set(v);
    afterNextRender(() => this.focusTitle(), { injector: this.injector });
  }

  protected onEscape(e: Event): void {
    // The draft takes its own Esc: collapse when full-screen, otherwise cancel.
    e.stopPropagation();
    if (this.expanded()) this.setExpanded(false);
    else this.cancel.emit();
  }

  protected onCreate(e: Event): void {
    e.preventDefault();
    if (this.title().trim() && !this.creating()) this.create.emit();
  }

  private focusTitle(): void {
    this.host.nativeElement.querySelector<HTMLInputElement>('.d-title')?.focus();
  }
}

/** A file's bytes as base64 (no `data:` prefix). */
function readBase64(file: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).replace(/^data:[^,]*,/, ''));
    r.onerror = () => reject(r.error);
    r.readAsDataURL(file);
  });
}
