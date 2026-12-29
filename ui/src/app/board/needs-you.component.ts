import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, inject, input, output, signal, untracked, viewChild } from '@angular/core';
import { AskOptionDto, HmuxApi } from '../api.service';

/** What the agent says when the owner approves. */
export const APPROVED_TEXT = 'Approved. Go ahead.';

/**
 * The agent's open `ticket_ask`, one quiet block: a one-line question, its
 * detail folded away, the designs to pick from (each a picture with Pick), an
 * Open button when it names a file, and either Approve / Request changes (an
 * approval) or an answer box. Used by the ticket view and the agent's own tab.
 * No box, tint or accent around it: only the amber label.
 */
@Component({
  selector: 'hmx-needs-you',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="lbl"><span class="dot" aria-hidden="true"></span>Needs you</div>
    <div class="q">{{ question() }}</div>
    @if (detail(); as d) {
      <details class="more"><summary>Details</summary><div class="detail">{{ d }}</div></details>
    }
    @if (error(); as e) {
      <div class="err" role="alert">{{ e }}</div>
    }
    @if (options().length) {
      <div class="hmx-ask-options">
        @for (o of options(); track o.name; let i = $index) {
          <div class="hmx-ask-option">
            <button type="button" class="hmx-ask-pic" [attr.aria-label]="'Show ' + o.name + ' full size'" (click)="shown.set(i)">
              @if (pictures()[o.picture]; as src) { <img [src]="src" [alt]="o.name" /> }
              @else if (pictures()[o.picture] === '') { <span>No picture</span> }
            </button>
            <div class="name">{{ o.name }}</div>
            <div class="line">{{ o.line }}</div>
            <button type="button" class="btn primary pick" [attr.aria-label]="'Pick ' + o.name" [disabled]="busy()" (click)="pick(o)">Pick</button>
          </div>
        }
      </div>
    } @else if (file()) {
      <div class="hmx-ask-file">
        <span class="mono" [title]="file()">{{ fileName() }}</span>
        <button type="button" class="btn primary open" (click)="open.emit()">Open file</button>
      </div>
    }
    @if (approval() && !changing()) {
      <div class="row">
        <button type="button" class="btn primary" [disabled]="busy()" (click)="answer.emit(approved)">Approve</button>
        <button type="button" class="btn" [disabled]="busy()" (click)="changing.set(true)">Request changes</button>
      </div>
    } @else {
      <textarea class="answer"  [rows]="options().length ? 1 : 2" [attr.placeholder]="approval() ? 'What should change?' : options().length ? 'Or type an answer' : 'Your answer'" aria-label="Answer" spellcheck="false"
        [value]="text()" (input)="text.set($any($event.target).value)" (keydown.meta.enter)="send()" (keydown.control.enter)="send()"></textarea>
      <div class="row">
        @if (!options().length || text().trim()) {
          <button type="button" class="btn primary" [disabled]="!text().trim() || busy()" (click)="send()">{{ approval() ? 'Send' : 'Answer' }}</button>
        }
        @if (approval()) {
          <button type="button" class="btn" [disabled]="busy()" (click)="changing.set(false)">Back</button>
        } @else if (canResume()) {
          <button type="button" class="btn" [disabled]="busy()" title="Carry on without answering" (click)="resume.emit()">Resume</button>
        }
        @if (file() && options().length) { <button type="button" class="btn ghost" (click)="open.emit()">Open {{ fileName() }}</button> }
      </div>
    }
    @if (current(); as o) {
      <div class="hmx-modal-backdrop hmx-ask-full" (click)="$event.target === $event.currentTarget && close()" (keydown)="onKey($event)">
        <div #full class="hmx-modal" role="dialog" aria-modal="true" [attr.aria-label]="o.name" tabindex="-1">
          <div class="big">@if (pictures()[o.picture]; as src) { <img [src]="src" [alt]="o.name" /> }</div>
          <div class="bar">
            <div class="txt"><div class="name">{{ o.name }}</div><div class="line">{{ o.line }}</div></div>
            <button type="button" class="btn" aria-label="Previous" (click)="step(-1)">‹</button>
            <button type="button" class="btn" aria-label="Next" (click)="step(1)">›</button>
            <button type="button" class="btn close" (click)="close()">Close</button>
            <button type="button" class="btn primary pick" [disabled]="busy()" (click)="pick(o)">Pick</button>
          </div>
        </div>
      </div>
    }
  `,
  styles: `
    :host { display: flex; flex-direction: column; gap: 8px; }
    .lbl { display: flex; align-items: center; gap: 6px; color: var(--st-needs-you); font-size: calc(11.5px * var(--text-scale, 1)); font-weight: 500; }
    .dot { width: 6px; height: 6px; border-radius: 50%; background: var(--st-needs-you); }
    .q { color: var(--text); font-weight: 500; line-height: 1.5; overflow-wrap: anywhere; user-select: text; }
    .more { color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .more summary { color: var(--text-3); cursor: default; }
    .detail { margin-top: 6px; max-height: 200px; overflow-y: auto; color: var(--text-2); line-height: 1.55; white-space: pre-wrap; overflow-wrap: anywhere; user-select: text; }
    .err { color: var(--danger); font-size: calc(12px * var(--text-scale, 1)); }
    textarea {
      width: 100%; box-sizing: border-box; padding: 6px 10px; color: var(--text); background: var(--pane-bg);
      border: 1px solid var(--hairline); border-radius: 8px; font: inherit; resize: vertical;
    }
    textarea:focus { border-color: var(--focus-border); outline: none; box-shadow: 0 0 0 3px var(--focus-ring); }
    .row { display: flex; flex-wrap: wrap; gap: 8px; }
    .btn {
      min-height: 28px; padding: 0 12px; border: 0; border-radius: 8px; background: var(--selected);
      color: var(--text); font: inherit; font-size: calc(12.5px * var(--text-scale, 1));
    }
    .btn:hover:not(:disabled) { background: var(--hover-strong); }
    .btn:disabled { opacity: 0.4; }
    .btn.primary { background: var(--primary-bg); color: var(--primary-fg); font-weight: 500; }
    .btn.primary:hover:not(:disabled) { background: var(--primary-bg); }
    .btn.ghost { margin-left: auto; background: transparent; color: var(--text-2); }
    .btn.ghost:hover { background: var(--hover); }
    .row:empty { display: none; }
    button:focus-visible, summary:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
  `,
})
export class NeedsYouComponent {
  readonly question = input.required<string>();
  readonly detail = input<string | null>(null);
  /** A path the question is about; shows an Open button. */
  readonly file = input<string | null>(null);
  readonly approval = input(false);
  readonly busy = input(false);
  readonly error = input('');
  /** The ticket view can resume without answering; the agent's tab cannot. */
  readonly canResume = input(false);
  readonly answer = output<string>();
  readonly resume = output<void>();
  readonly open = output<void>();

  protected readonly approved = APPROVED_TEXT;
  protected readonly text = signal('');
  protected readonly changing = signal(false);

  /** The designs to pick from, and whose worktree their pictures are in. */
  readonly options = input<AskOptionDto[]>([]);
  readonly source = input<{ workspaceId: string; id: number } | null>(null);

  private readonly api = inject(HmuxApi);
  /** Data URLs by picture path; '' when it could not be read. */
  protected readonly pictures = signal<Record<string, string>>({});
  /** The option shown full size. */
  protected readonly shown = signal<number | null>(null);
  protected readonly current = computed(() => {
    const i = this.shown();
    return i === null ? null : (this.options()[i] ?? null);
  });
  private readonly full = viewChild<ElementRef<HTMLElement>>('full');
  /** Changes only when another question (or ticket) is shown, not on every reload. */
  private readonly asked = computed(() => JSON.stringify([this.source(), this.question(), this.options()]));

  constructor() {
    effect(() => {
      this.asked();
      untracked(() => this.loadPictures());
    });
    effect(() => this.full()?.nativeElement.focus({ preventScroll: true }));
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
      this.api.ticketAskPicture(from.workspaceId, from.id, picture).then(set, () => set(''));
    }
  }

  protected pick(o: AskOptionDto): void {
    if (this.busy()) return;
    this.shown.set(null);
    this.answer.emit(o.name);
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

  protected fileName(): string {
    const f = this.file() ?? '';
    return f.split('/').pop() ?? f;
  }

  protected send(): void {
    const t = this.text().trim();
    if (!t || this.busy()) return;
    this.answer.emit(this.approval() ? `Changes requested: ${t}` : t);
  }
}
