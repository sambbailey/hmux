import { ChangeDetectionStrategy, Component, computed, input, signal } from '@angular/core';
import { CallView, GroupItem, Item, groupSummary } from './transcript-view';

/** Characters of a result shown before "show more" (the backend keeps at most 2000). */
const PREVIEW = 600;
/** A prompt longer than this (characters or lines) gets an expand control. */
const PROMPT_CHARS = 400;
const PROMPT_LINES = 6;

/** The structured transcript: pinned prompt, text, collapsed thinking, grouped tool calls. */
@Component({
  selector: 'hmx-transcript-blocks',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @for (it of items(); track $index) {
      @if (hiddenCount() > 0 && $index === markerAt()) {
        <div class="hidden-note">{{ hiddenCount() }} earlier blocks hidden</div>
      }
      @if (it.type === 'prompt') {
        <div class="prompt" [class.open]="promptOpen()">
          <div class="prompt-text">{{ it.text }}</div>
          @if (longPrompt(it.text)) {
            <button type="button" class="expand-prompt" (click)="promptOpen.set(!promptOpen())">{{ promptOpen() ? 'collapse' : 'expand' }}</button>
          }
        </div>
      } @else if (it.type === 'text') {
        <div class="text-block">{{ it.text }}</div>
      } @else if (it.type === 'thinking') {
        <details class="thinking">
          <summary>Thinking</summary>
          <div class="thinking-text">{{ it.text }}</div>
        </details>
      } @else if (it.type === 'orphan_result') {
        <div class="call-result" [class.err]="it.isError">⎿ {{ it.summary }}</div>
      } @else if (it.type === 'group') {
        <div class="group">
          <button type="button" class="group-head" [attr.aria-expanded]="isOpen(it)" (click)="toggleGroup(it)">
            <span class="chev">{{ isOpen(it) ? '⌄' : '›' }}</span> {{ summary(it) }}
          </button>
          @if (isOpen(it)) {
            @for (c of it.calls; track c.id) {
              <button type="button" class="call" [attr.aria-expanded]="callOpen().has(c.id)" (click)="toggleCall(c.id)"><span class="dot" [class.run]="!c.result && running()">●</span> <span class="name">{{ c.name }}</span><span class="arg">({{ c.arg }})</span></button>
              <div class="call-result" [class.err]="c.result?.isError">⎿ {{ c.result ? c.result.summary : running() ? 'running…' : 'no result' }}</div>
              @if (callOpen().has(c.id) && c.result; as r) {
                <pre class="call-text">{{ shown(c) }}</pre>
                @if (r.text.length > PREVIEW && !moreOpen().has(c.id)) {
                  <button type="button" class="show-more" (click)="toggle(moreOpen, c.id); $event.stopPropagation()">show more</button>
                }
              }
            }
          }
        </div>
      }
    }
  `,
  styles: `
    :host { display: block; font-family: ui-monospace, 'SF Mono', Menlo, monospace; font-size: 12px; color: var(--text-2); }
    .hidden-note { padding: 6px 0; color: var(--text-3); font-style: italic; }
    .prompt { background: var(--field-bg, rgba(255,255,255,.05)); border-radius: 6px; padding: 8px 12px; margin: 4px 0 10px; color: var(--text); }
    .prompt-text { white-space: pre-wrap; overflow-wrap: anywhere; display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 6; overflow: hidden; }
    .prompt.open .prompt-text { display: block; -webkit-line-clamp: unset; }
    button { font: inherit; color: var(--text-3); background: transparent; border: 0; padding: 2px 0; cursor: default; text-align: left; }
    button:hover { color: var(--text); }
    .text-block { white-space: pre-wrap; overflow-wrap: anywhere; color: var(--text); padding: 6px 0; }
    .thinking { color: var(--text-3); padding: 2px 0; }
    .thinking summary { cursor: default; }
    .thinking-text { white-space: pre-wrap; padding: 4px 0 4px 12px; }
    .group { padding: 4px 0; }
    .group-head { color: var(--text-3); }
    .chev { display: inline-block; width: 12px; }
    .call { display: block; width: 100%; padding: 2px 0 0 14px; color: var(--text); cursor: default; }
    .dot { color: #6bb27b; }
    .dot.run { color: #c8a86b; }
    .name { font-weight: 600; }
    .arg { color: var(--text-2); overflow-wrap: anywhere; }
    .call-result { padding: 0 0 2px 28px; color: var(--text-3); white-space: pre-wrap; overflow-wrap: anywhere; }
    .call-result.err { color: var(--danger); }
    .call-text { margin: 2px 0 2px 28px; padding: 6px 8px; background: rgba(255,255,255,.04); border-radius: 4px; white-space: pre-wrap; overflow-wrap: anywhere; color: var(--text-2); font: inherit; }
    .show-more { margin-left: 28px; }
  `,
})
export class TranscriptBlocksComponent {
  readonly items = input.required<Item[]>();
  /** Blocks dropped from the front by the cap; the marker sits after the pinned prompt. */
  readonly hiddenCount = input(0);
  /** False once the subagent has finished: an unresolved call is then "no result", not running. */
  readonly running = input(true);

  protected readonly PREVIEW = PREVIEW;
  protected readonly promptOpen = signal(false);
  protected readonly openGroups = signal<ReadonlySet<string>>(new Set());
  protected readonly callOpen = signal<ReadonlySet<string>>(new Set());
  protected readonly moreOpen = signal<ReadonlySet<string>>(new Set());
  protected readonly markerAt = computed(() => (this.items()[0]?.type === 'prompt' ? 1 : 0));

  protected longPrompt(t: string): boolean {
    return t.length > PROMPT_CHARS || t.split('\n').length > PROMPT_LINES;
  }
  protected summary(g: GroupItem): string {
    return groupSummary(g.calls);
  }
  /** The active group of a running subagent is always open; any other opens on click. */
  protected isOpen(g: GroupItem): boolean {
    return (g.active && this.running()) || this.openGroups().has(g.calls[0].id);
  }
  protected toggleGroup(g: GroupItem): void {
    this.toggle(this.openGroups, g.calls[0].id);
  }
  protected toggleCall(id: string): void {
    this.toggle(this.callOpen, id);
  }
  protected shown(c: CallView): string {
    const t = c.result?.text ?? '';
    return this.moreOpen().has(c.id) ? t : t.slice(0, PREVIEW);
  }
  protected toggle(s: { (): ReadonlySet<string>; set(v: ReadonlySet<string>): void }, key: string): void {
    const next = new Set(s());
    if (!next.delete(key)) next.add(key);
    s.set(next);
  }
}
