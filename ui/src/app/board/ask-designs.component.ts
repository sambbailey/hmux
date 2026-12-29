import { ChangeDetectionStrategy, Component, ElementRef, InjectionToken, computed, effect, inject, input, output, signal, untracked, viewChild } from '@angular/core';
import { AskOptionDto, HmuxApi } from '../api.service';

/** Whose worktree the pictures are in. `connectionId` where ids alone do not say the machine. */
export interface AskSource {
  workspaceId: string;
  id: number;
  connectionId?: string;
}

/** A design's picture as a data URL (the iPhone reads it from the machine that asks). */
export const ASK_PICTURE = new InjectionToken<(from: AskSource, file: string) => Promise<string>>('ask picture', {
  providedIn: 'root',
  factory: () => {
    const api = inject(HmuxApi);
    return (from, file) => api.ticketAskPicture(from.workspaceId, from.id, file);
  },
});

/**
 * The designs a `ticket_ask` offers, each a picture with Pick, and one of them
 * full size. `cards`: side by side (ticket view, agent's tab). `rows`: an
 * Overview card. `stack`: the iPhone.
 */
@Component({
  selector: 'hmx-ask-designs',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="hmx-ask-options" [class]="layout()">
      @for (o of options(); track o.name; let i = $index) {
        <div class="hmx-ask-option">
          <button type="button" class="hmx-ask-pic" [attr.aria-label]="'Show ' + o.name + ' full size'" (click)="shown.set(i)">
            @if (pictures()[o.picture]; as src) { <img [src]="src" [alt]="o.name" /> }
            @else if (pictures()[o.picture] === '') { <span>No picture</span> }
          </button>
          <div class="name">{{ o.name }}</div>
          <div class="line">{{ o.line }}</div>
          <button type="button" class="btn primary pick" [attr.aria-label]="'Pick ' + o.name" [disabled]="busy()" (click)="choose($event, o)">Pick</button>
        </div>
      }
    </div>
    @if (current(); as o) {
      <div #top popover="manual" class="hmx-modal-backdrop hmx-ask-full" (click)="$event.target === $event.currentTarget && close()" (keydown)="onKey($event)">
        <div #full class="hmx-modal" role="dialog" aria-modal="true" [attr.aria-label]="o.name" tabindex="-1">
          <div class="big">@if (pictures()[o.picture]; as src) { <img [src]="src" [alt]="o.name" /> }</div>
          <div class="bar">
            <div class="txt"><div class="name">{{ o.name }}</div><div class="line">{{ o.line }}</div></div>
            <button type="button" class="btn" aria-label="Previous" (click)="step(-1)">‹</button>
            <button type="button" class="btn" aria-label="Next" (click)="step(1)">›</button>
            <button type="button" class="btn close" (click)="close()">Close</button>
            <button type="button" class="btn primary pick" [disabled]="busy()" (click)="choose($event, o)">Pick</button>
          </div>
        </div>
      </div>
    }
  `,
  styles: `
    :host { display: block; }
    .btn {
      min-height: 28px; padding: 0 12px; border: 0; border-radius: 8px; background: var(--selected);
      color: var(--text); font: inherit; font-size: calc(12.5px * var(--text-scale, 1));
    }
    .btn:hover:not(:disabled) { background: var(--hover-strong); }
    .btn:disabled { opacity: 0.4; }
    .btn.primary { background: var(--primary-bg); color: var(--primary-fg); font-weight: 500; }
    .btn.primary:hover:not(:disabled) { background: var(--primary-bg); }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
  `,
})
export class AskDesignsComponent {
  readonly options = input.required<AskOptionDto[]>();
  readonly source = input<AskSource | null>(null);
  /** With the source and options, which question this is. */
  readonly question = input('');
  readonly busy = input(false);
  readonly layout = input<'cards' | 'rows' | 'stack'>('cards');
  readonly pick = output<string>();

  private readonly picture = inject(ASK_PICTURE);
  /** Data URLs by picture path; '' when it could not be read. */
  protected readonly pictures = signal<Record<string, string>>({});
  /** The option shown full size. */
  protected readonly shown = signal<number | null>(null);
  protected readonly current = computed(() => {
    const i = this.shown();
    return i === null ? null : (this.options()[i] ?? null);
  });
  private readonly top = viewChild<ElementRef<HTMLElement>>('top');
  private readonly full = viewChild<ElementRef<HTMLElement>>('full');
  /** Changes only when another question (or ticket) is shown, not on every reload. */
  private readonly asked = computed(() => JSON.stringify([this.source(), this.question(), this.options()]));

  constructor() {
    effect(() => {
      this.asked();
      untracked(() => this.loadPictures());
    });
    effect(() => {
      // The top layer: an Overview card sits under the title bar otherwise.
      this.top()?.nativeElement.showPopover?.();
      this.full()?.nativeElement.focus({ preventScroll: true });
    });
  }

  private loadPictures(): void {
    this.pictures.set({});
    this.shown.set(null);
    const from = this.source();
    if (!from) return;
    const asked = this.asked();
    for (const { picture } of this.options()) {
      const set = (src: string) => {
        if (this.asked() === asked) this.pictures.update((m) => ({ ...m, [picture]: src }));
      };
      this.picture(from, picture).then(set, () => set(''));
    }
  }

  /** Never the second press of a double click: another question may be there by then. */
  protected choose(e: MouseEvent, o: AskOptionDto): void {
    if (this.busy() || e.detail > 1) return;
    this.shown.set(null);
    this.pick.emit(o.name);
  }

  protected close(): void {
    this.shown.set(null);
  }

  protected step(by: number): void {
    const n = this.options().length;
    this.shown.update((i) => (i === null ? null : (i + by + n) % n));
  }

  /** Keys stay in the full-size view: the ticket and the tab have their own Esc and arrows. */
  protected onKey(e: KeyboardEvent): void {
    e.stopPropagation();
    if (e.key === 'Escape') this.close();
    else if (e.key === 'ArrowLeft') this.step(-1);
    else if (e.key === 'ArrowRight') this.step(1);
    else return;
    e.preventDefault();
  }
}
