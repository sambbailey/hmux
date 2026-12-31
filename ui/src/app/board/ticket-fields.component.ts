import { ChangeDetectionStrategy, Component, ElementRef, afterRenderEffect, computed, inject, input, output, viewChild } from '@angular/core';
import { HmuxApi, TicketDto } from '../api.service';
import { clickedLink, renderMarkdown } from '../markdown';
import { MarkdownDirective } from '../markdown.directive';
import { growTextarea } from './grow';
import { ModelPickComponent } from './model-pick.component';
import { PlanStepsComponent } from './plan-steps.component';
import { ScreenshotStripComponent } from './screenshot-strip.component';
import type { TicketField, TicketWords } from './ticket-editor.service';

/**
 * The ticket itself (one-page ticket, frames A to A5): title, detail and Done
 * when, always editable, then the design and plan once there are any. It only
 * shows and reports; the page's edit session holds the words.
 */
@Component({
  selector: 'hmx-ticket-fields',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [MarkdownDirective, ModelPickComponent, PlanStepsComponent, ScreenshotStripComponent],
  template: `
    <textarea data-app-shortcuts #title class="ttl" rows="1" aria-label="Title" spellcheck="false" [placeholder]="naming() ? 'Naming…' : 'What needs to happen?'" [value]="naming() ? '' : text().title"
      (input)="onTitle($any($event.target))" (keydown.enter)="titleEnter($any($event))" (keydown.shift.enter)="titleEnter($any($event))" (focus)="focused.emit('title')" (blur)="focused.emit(null)" (paste)="strip()?.paste($event)"></textarea>
    <div>
      <textarea data-app-shortcuts #detail class="body" rows="1" aria-label="Detail" spellcheck="false" placeholder="Add detail or paste a screenshot" [value]="text().description"
        (input)="on('description', $any($event.target))" (focus)="focused.emit('description')" (blur)="focused.emit(null)" (paste)="strip()?.paste($event)"></textarea>
      <hmx-screenshot-strip [hidden]="!screenshots().length" [workspaceId]="workspaceId()" [screenshots]="screenshots()" (screenshotsChange)="screenshotsChange.emit($event)" />
    </div>
    <section>
      <h2>Done when</h2>
      <textarea data-app-shortcuts #done class="body" rows="1" aria-label="Done when" spellcheck="false" placeholder="How will you know it works?" [value]="text().acceptance"
        (input)="on('acceptance', $any($event.target))" (focus)="focused.emit('acceptance')" (blur)="focused.emit(null)" (paste)="strip()?.paste($event)"></textarea>
    </section>
    <ng-content select="[runsOn]" />
    @if (ticket(); as t) {
      @if (t.design || t.mockPath) {
        <section class="in">
          <h2>Design</h2>
          @if (t.design) { <div class="md" [hmxMarkdown]="designHtml()" (click)="onLink($event)"></div> }
          @if (t.mockPath) { <button type="button" class="link" (click)="openMock.emit()">Open mock</button> }
        </section>
      }
      @if (t.plan.length) {
        <section class="in"><h2>Plan</h2><hmx-model-pick [workspaceId]="workspaceId()" [ticket]="t" /><hmx-plan-steps [workspaceId]="workspaceId()" [steps]="t.plan" [subtasks]="subtasks()" mode="review" /></section>
      }
    }
  `,
  styles: `
    :host { display: flex; flex-direction: column; gap: 20px; color: var(--text-2); font-size: calc(13px * var(--text-scale, 1)); line-height: 1.5; }
    textarea { display: block; box-sizing: border-box; width: 100%; resize: none; overflow: hidden; border: 0; outline: 0; padding: 0; background: transparent; color: inherit; font: inherit; field-sizing: content; }
    textarea::placeholder { color: var(--text-3); opacity: 1; }
    .ttl { margin-bottom: -8px; color: var(--text); font-size: calc(20px * var(--text-scale, 1)); font-weight: 600; line-height: 1.3; }
    .ttl::placeholder { font-weight: 500; }
    h2 { margin: 0 0 6px; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); font-weight: 500; }
    .md { overflow-wrap: anywhere; font-size: inherit; line-height: inherit; }
    hmx-plan-steps { margin: 0 -8px; }
    .md :first-child { margin-top: 0; }
    .md :last-child { margin-bottom: 0; }
    .link { margin-top: 6px; padding: 0; border: 0; background: none; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); text-decoration: underline; }
    .link:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
    .in { animation: rise 160ms var(--ease); }
    @keyframes rise { from { opacity: 0; transform: translateY(4px); } }
    @media (prefers-reduced-motion: reduce) { .in { animation: none; } }
  `,
})
export class TicketFieldsComponent {
  private readonly api = inject(HmuxApi);
  readonly workspaceId = input.required<string>();
  readonly text = input.required<TicketWords>();
  readonly screenshots = input<string[]>([]);
  /** Claude hasn't named the ticket yet: its title is a stopgap. */
  readonly naming = input(false);
  readonly ticket = input<TicketDto | null>(null);
  readonly subtasks = input<TicketDto[]>([]);
  readonly changed = output<{ field: TicketField; value: string }>();
  /** The field with the caret; null when it leaves them. */
  readonly focused = output<TicketField | null>();
  readonly screenshotsChange = output<string[]>();
  readonly openMock = output<void>();

  protected readonly designHtml = computed(() => renderMarkdown(this.ticket()?.design ?? ''));
  protected readonly strip = viewChild(ScreenshotStripComponent);
  private readonly title = viewChild.required<ElementRef<HTMLTextAreaElement>>('title');
  private readonly detail = viewChild.required<ElementRef<HTMLTextAreaElement>>('detail');
  private readonly done = viewChild.required<ElementRef<HTMLTextAreaElement>>('done');

  constructor() {
    afterRenderEffect(() => {
      this.text();
      this.naming();
      for (const f of [this.title(), this.detail(), this.done()]) growTextarea(f.nativeElement);
    });
  }

  focusTitle(): void {
    const el = this.title().nativeElement;
    el.focus({ preventScroll: true });
    el.setSelectionRange(el.value.length, el.value.length);
  }

  protected onLink(e: MouseEvent): void {
    const href = clickedLink(e);
    if (href) void this.api.openUrl(href).catch(() => {});
  }

  protected on(field: TicketField, el: HTMLTextAreaElement): void {
    this.changed.emit({ field, value: el.value });
  }

  /** A title is one line: pasted line breaks become spaces. */
  protected onTitle(el: HTMLTextAreaElement): void {
    if (el.value.includes('\n')) {
      const caret = el.value.slice(0, el.selectionStart).replace(/\s*\n\s*/g, ' ').length;
      el.value = el.value.replace(/\s*\n\s*/g, ' ');
      el.setSelectionRange(caret, caret);
    }
    this.on('title', el);
  }

  protected titleEnter(e: KeyboardEvent): void {
    // 229: WebKit's ↵ that confirms an input method's word.
    if (e.isComposing || e.keyCode === 229) return;
    e.preventDefault();
    const el = this.detail().nativeElement;
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }
}
