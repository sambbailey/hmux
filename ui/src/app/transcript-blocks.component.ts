import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, afterRenderEffect, computed, inject, input, output, signal } from '@angular/core';
import { CallView, GroupItem, Item, MateItem, groupSummary } from './transcript-view';
import { DiffRow, lineDiff } from './diff';
import { AgentLineComponent } from './agent-line.component';
import { MateLineComponent } from './mate/mate-line.component';
import { AgentDto, BgTaskDto, HmuxApi } from './api.service';
import { BgTaskRowComponent } from './bg-task-row.component';
import { clickedLink, renderMarkdown } from './markdown';
import { MarkdownDirective } from './markdown.directive';
import { FindState, stepped } from './find';
import { MatchPainter, TextMatch, findInSegments, relocate, segments } from './transcript-find';

/** Characters of a result shown before "show more" (the backend keeps at most 2000). */
const PREVIEW = 600;
/** A prompt longer than this (characters or lines) gets an expand control. */
const PROMPT_CHARS = 400;
const PROMPT_LINES = 6;

/** The structured transcript: pinned prompt, text, collapsed thinking, grouped tool calls. */
@Component({
  selector: 'hmx-transcript-blocks',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [AgentLineComponent, BgTaskRowComponent, MarkdownDirective, MateLineComponent],
  host: { '(click)': 'onLinkClick($event)' },
  template: `
    @for (it of items(); track $index; let i = $index) {
      @if (hiddenCount() > 0 && $index === markerAt()) {
        <div class="hidden-note">{{ hiddenCount() }} earlier blocks hidden</div>
      }
      @if (revealed() === $index) {
        <span class="reveal-here"></span>
      }
      @if (it.type === 'prompt') {
        <div class="prompt" [class.open]="isPromptOpen($index)">
          <div class="prompt-text" [attr.data-f]="'i' + $index">{{ it.text }}</div>
          @if (longPrompt(it.text)) {
            <button type="button" class="expand-prompt" (click)="toggle(promptOpen, $index)">{{ isPromptOpen($index) ? 'collapse' : 'expand' }}</button>
          }
        </div>
      } @else if (it.type === 'text') {
        <div class="text-block md" [attr.data-f]="'i' + $index" [hmxMarkdown]="md(it.text)"></div>
      } @else if (it.type === 'thinking') {
        <details class="thinking" [open]="isThinkingOpen($index)">
          <summary>Thinking</summary>
          <div class="thinking-text md" [attr.data-f]="'i' + $index" [hmxMarkdown]="md(it.text)"></div>
        </details>
      } @else if (it.type === 'agent') {
        <hmx-agent-line [item]="it" [agents]="agents()" [open]="isAgentOpen($index)" [html]="isAgentOpen($index) ? md(it.text) : ''" [key]="'i' + $index" (toggled)="toggle(agentOpen, $index)" />
      } @else if (it.type === 'mate') {
        <hmx-mate-line [item]="it" [agents]="agents()" [open]="isAgentOpen($index)" [html]="isAgentOpen($index) ? mateHtml(it) : []" [key]="'i' + $index" (toggled)="toggle(agentOpen, $index)" />
      } @else if (it.type === 'answered') {
        @for (p of it.pairs; track $index) {
          <div class="answered" [attr.data-f]="'i' + i + ':' + $index">{{ p.question }} <span class="said">{{ p.answer ?? 'Skipped' }}</span></div>
        }
      } @else if (it.type === 'bg_end') {
        @if (bgById().get(it.taskId); as t) {
          <hmx-bg-task-row [task]="t" mode="end" [now]="now()" (opened)="bgOpen.emit(t.id)" />
        }
      } @else if (it.type === 'orphan_result') {
        <div class="call-result" [class.err]="it.isError">⎿ <span [attr.data-f]="'i' + $index">{{ it.summary }}</span></div>
      } @else if (it.type === 'group') {
        <div class="group">
          <button type="button" class="group-head" [attr.aria-expanded]="isOpen(it)" (click)="toggleGroup(it)">
            <span class="chev">{{ isOpen(it) ? '⌄' : '›' }}</span> {{ summary(it) }}
          </button>
          @if (isOpen(it)) {
            @for (c of it.calls; track c.id) {
              <button type="button" class="call" [attr.aria-expanded]="isCallOpen(c.id)" (click)="toggleCall(c.id)"><span class="dot" [class.run]="!c.result && running()">●</span> <span [attr.data-f]="c.id + ':call'"><span class="name">{{ c.name }}</span><span class="arg">({{ c.arg }})</span></span></button>
              @if (c.diff) {
                <div class="diff" role="table" [attr.aria-label]="'Changes to ' + c.diff.path">
                  @for (r of diffRows(c); track $index) {
                    @if (r.kind === 'gap') {
                      <div class="d-gap" aria-hidden="true">⋯</div>
                    } @else {
                      <div class="d-row" role="row" [attr.data-kind]="r.kind"><span class="d-no">{{ r.no }}</span><span class="d-sign" aria-hidden="true">{{ r.kind === 'add' ? '+' : r.kind === 'del' ? '−' : ' ' }}</span><span class="d-text" [attr.data-f]="c.id + ':d' + $index">{{ r.text }}</span></div>
                    }
                  }
                </div>
              }
              @if (bgByCall().get(c.id); as t) {
                <hmx-bg-task-row [task]="t" [now]="now()" (opened)="bgOpen.emit(t.id)" (stopped)="bgStop.emit(t.id)" />
              } @else {
                <div class="call-result" [class.err]="c.result?.isError">⎿ <span [attr.data-f]="c.id + ':line'">{{ c.result ? resultLine(c) : running() ? 'running…' : 'no result' }}</span></div>
              }
              @if (isCallOpen(c.id) && c.result; as r) {
                <pre class="call-text" [attr.data-f]="c.id + ':text'">{{ shown(c) }}</pre>
                @if (r.text.length > PREVIEW && !isMoreOpen(c.id)) {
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
    :host { display: block; font-family: ui-monospace, 'SF Mono', Menlo, monospace; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); }
    .hidden-note { padding: 6px 0; color: var(--text-3); font-style: italic; }
    .prompt { background: var(--wash-5); border-radius: 6px; padding: 8px 12px; margin: 4px 0 10px; color: var(--text); cursor: text; transition: background-color 120ms var(--ease); }
    .prompt:hover { background: color-mix(in srgb, var(--wash) 9%, transparent); }
    .prompt-text { white-space: pre-wrap; overflow-wrap: anywhere; display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 6; overflow: hidden; }
    .prompt.open .prompt-text { display: block; -webkit-line-clamp: unset; }
    button { font: inherit; color: var(--text-3); background: transparent; border: 0; padding: 2px 0; cursor: default; text-align: left; }
    button:hover { color: var(--text); }
    .text-block { color: var(--text); padding: 8px 12px; border-radius: 6px; cursor: text; transition: background-color 120ms var(--ease); }
    .text-block:hover { background: var(--wash-5); }
    .prompt-text, .thinking-text, .call-result, .call-text, .d-text { cursor: text; }
    .thinking { color: var(--text-3); padding: 2px 0; }
    .thinking summary { cursor: default; }
    .thinking-text { padding: 4px 0 4px 12px; }
    .answered { padding: 4px 12px; color: var(--text-3); overflow-wrap: anywhere; cursor: text; }
    .said { color: var(--text); }
    .group { padding: 4px 0; }
    .group-head { color: var(--text-3); }
    .chev { display: inline-block; width: 12px; }
    .call { display: block; width: 100%; padding: 2px 0 0 14px; color: var(--text); cursor: default; }
    .dot { color: var(--tool-ok); }
    .dot.run { color: var(--tool-run); }
    .name { font-weight: 600; }
    .arg { color: var(--text-2); overflow-wrap: anywhere; }
    .call-result { padding: 0 0 2px 28px; color: var(--text-3); white-space: pre-wrap; overflow-wrap: anywhere; }
    .call-result.err { color: var(--danger); }
    .call-text { margin: 2px 0 2px 28px; padding: 6px 8px; background: color-mix(in srgb, var(--wash) 4%, transparent); border-radius: 4px; white-space: pre-wrap; overflow-wrap: anywhere; color: var(--text-2); font: inherit; }
    .show-more { margin-left: 28px; }
    /* A file change: numbered lines, additions green, removals red. */
    .diff {
      margin: 4px 0 4px 28px; max-height: 320px; overflow: auto; border: 1px solid var(--border); border-radius: 4px;
      background: color-mix(in srgb, var(--wash) 2%, transparent); font: inherit; line-height: 1.55;
    }
    .d-row { display: flex; min-width: max-content; white-space: pre; }
    .d-no { flex: none; width: 40px; padding-right: 8px; text-align: right; color: var(--text-3); opacity: 0.7; user-select: none; -webkit-user-select: none; }
    .d-sign { flex: none; width: 14px; color: var(--text-3); user-select: none; -webkit-user-select: none; }
    .d-text { flex: 1; padding-right: 12px; color: var(--text-2); }
    .d-row[data-kind='add'] { background: color-mix(in srgb, var(--st-done) 13%, transparent); }
    .d-row[data-kind='add'] .d-text, .d-row[data-kind='add'] .d-sign { color: var(--diff-add-fg); }
    .d-row[data-kind='del'] { background: color-mix(in srgb, var(--danger) 12%, transparent); }
    .d-row[data-kind='del'] .d-text, .d-row[data-kind='del'] .d-sign { color: var(--diff-del-fg); }
    .d-gap { padding-left: 54px; color: var(--text-3); line-height: 1.3; user-select: none; -webkit-user-select: none; }
  `,
})
export class TranscriptBlocksComponent {
  readonly items = input.required<Item[]>();
  /** Blocks dropped from the front by the cap; the marker sits after the pinned prompt. */
  readonly hiddenCount = input(0);
  /** False once the subagent has finished: an unresolved call is then "no result", not running. */
  readonly running = input(true);
  /** Background tasks of a Claude tab: start rows under their Bash call, end rows in place. */
  readonly bg = input<readonly BgTaskDto[]>([]);
  /** The workspace's agents, for the icons of messages between them. */
  readonly agents = input<readonly AgentDto[]>([]);
  /** Clock for the background tasks' elapsed times. */
  readonly now = input(0);
  readonly bgOpen = output<string>();
  readonly bgStop = output<string>();
  protected readonly bgByCall = computed(() => new Map(this.bg().map((t) => [t.toolCallId, t])));
  protected readonly bgById = computed(() => new Map(this.bg().map((t) => [t.id, t])));

  private readonly api = inject(HmuxApi);
  protected readonly PREVIEW = PREVIEW;
  /** Items (by index) the user, or a find that ended there, opened. */
  protected readonly promptOpen = signal<ReadonlySet<number>>(new Set());
  protected readonly thinkingOpen = signal<ReadonlySet<number>>(new Set());
  protected readonly agentOpen = signal<ReadonlySet<number>>(new Set());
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
  /**
   * The active group of a running turn is always open; a group that changed
   * files opens by default (so the diff shows) and closes on click; any other
   * opens on click.
   */
  protected isOpen(g: GroupItem): boolean {
    if ((g.active && this.running()) || this.shownBy()?.at.group === g.calls[0].id) return true;
    return this.openByUser(g);
  }
  private openByUser(g: GroupItem): boolean {
    const toggled = this.openGroups().has(g.calls[0].id);
    return g.calls.some((c) => c.diff) ? !toggled : toggled;
  }

  /** A file change's result reads as its size ("Added 3 lines, removed 1"); others as reported. */
  protected resultLine(c: CallView): string {
    const r = c.result!;
    if (!c.diff || r.isError) return r.summary;
    const rows = this.diffRows(c);
    const add = rows.filter((x) => x.kind === 'add').length;
    const del = rows.filter((x) => x.kind === 'del').length;
    const n = (k: number) => `${k} line${k === 1 ? '' : 's'}`;
    if (!add && !del) return 'No changes';
    return [add ? `Added ${n(add)}` : '', del ? `${add ? 'removed' : 'Removed'} ${del}` : ''].filter(Boolean).join(', ');
  }

  /** Last rendered text per block text; a streaming block re-renders only when it grows. */
  private readonly mdCache = new Map<string, string>();
  protected md(text: string): string {
    let html = this.mdCache.get(text);
    if (html === undefined) {
      html = renderMarkdown(text);
      if (this.mdCache.size > 500) this.mdCache.clear();
      this.mdCache.set(text, html);
    }
    return html;
  }

  protected mateHtml(it: MateItem): string[] {
    return it.members.map((m) => this.md(m.text));
  }

  /** A link in Claude's text opens in the browser; the app's webview never navigates. */
  protected onLinkClick(e: MouseEvent): void {
    const href = clickedLink(e);
    if (href) void this.api.openUrl(href).catch(() => {});
  }

  private readonly diffCache = new WeakMap<object, DiffRow[]>();
  protected diffRows(c: CallView): DiffRow[] {
    const d = c.diff!;
    let rows = this.diffCache.get(d);
    if (!rows) {
      rows = lineDiff(d.old_text, d.new_text);
      this.diffCache.set(d, rows);
    }
    return rows;
  }
  protected toggleGroup(g: GroupItem): void {
    this.toggle(this.openGroups, g.calls[0].id);
  }
  protected toggleCall(id: string): void {
    this.toggle(this.callOpen, id);
  }
  protected shown(c: CallView): string {
    const t = c.result?.text ?? '';
    return this.isMoreOpen(c.id) ? t : t.slice(0, PREVIEW);
  }
  protected toggle<K>(s: { (): ReadonlySet<K>; set(v: ReadonlySet<K>): void }, key: K): void {
    const next = new Set(s());
    if (!next.delete(key)) next.add(key);
    s.set(next);
  }

  // --- Find (⌘F) ---

  private readonly query = signal('');
  private readonly painter = new MatchPainter();
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef);
  /** The match find is on, as it was when it got there. */
  private readonly currentMatch = signal<TextMatch | null>(null);
  /** Its place before the conversation last changed. */
  private lastState: FindState = { index: -1, total: 0 };
  private readonly plainCache = new Map<string, string>();
  private readonly matches = computed(() =>
    this.query()
      ? findInSegments(segments(this.items(), { plain: (t) => this.plain(t), diffRows: (c) => this.diffRows(c), resultLine: (c) => this.resultLine(c) }), this.query())
      : [],
  );
  readonly findState = computed<FindState>(() => {
    const all = this.matches();
    return (this.lastState = { index: relocate(all, this.currentMatch(), this.lastState), total: all.length });
  });
  /** What the current match is in: held open while find is on it. */
  private readonly foundMatch = computed(() => this.matches()[this.findState().index] ?? null);
  private readonly shownBy = computed(() => this.foundMatch()?.seg ?? null);
  /** Set by a find or a step: bring the match into view once it is drawn. */
  private readonly jump = signal(0);
  private jumped = 0;
  /** The item `reveal` is scrolling to, marked just long enough to be found. */
  protected readonly revealed = signal<number | null>(null);

  constructor() {
    afterRenderEffect(() => {
      if (this.revealed() === null) return;
      const mark = this.el.nativeElement.querySelector('.reveal-here');
      mark?.scrollIntoView?.({ block: 'center' });
      this.revealed.set(null);
    });
    afterRenderEffect(() => {
      const index = this.findState().index;
      const matches = this.matches();
      // Anything opened or closed draws other text.
      this.openGroups();
      this.callOpen();
      this.moreOpen();
      this.promptOpen();
      this.agentOpen();
      this.running();
      const jump = this.jump();
      const range = this.painter.paint(this.el.nativeElement, matches, index);
      if (jump === this.jumped) return;
      this.jumped = jump;
      this.bringIntoView(range);
    });
    inject(DestroyRef).onDestroy(() => this.painter.clear());
  }

  /** Scroll item `index` to the middle of the conversation. */
  reveal(index: number): void {
    this.revealed.set(index);
  }

  find(query: string): void {
    this.currentMatch.set(null);
    this.query.set(query);
    this.goTo(this.matches().length - 1);
  }

  findStep(dir: 1 | -1): void {
    this.goTo(stepped(this.findState(), dir));
  }

  /** Find closed: the block it ended in stays open, everything else folds as it was. */
  findClear(): void {
    const m = this.foundMatch();
    if (m) {
      const it = this.items()[m.seg.at.item];
      const { item, group, call } = m.seg.at;
      const add = <K>(s: { (): ReadonlySet<K>; set(v: ReadonlySet<K>): void }, key: K) => s.set(new Set(s()).add(key));
      if (it.type === 'prompt' && this.longPrompt(it.text)) add(this.promptOpen, item);
      if (it.type === 'thinking') add(this.thinkingOpen, item);
      if (it.type === 'agent' || it.type === 'mate') add(this.agentOpen, item);
      if (it.type === 'group' && group && !this.openByUser(it)) this.toggle(this.openGroups, group);
      if (call) add(this.callOpen, call);
      if (call && m.end > PREVIEW) add(this.moreOpen, call);
    }
    this.query.set('');
    this.currentMatch.set(null);
  }

  private goTo(index: number): void {
    this.currentMatch.set(this.matches()[index] ?? null);
    this.jump.update((n) => n + 1);
  }

  protected isPromptOpen(i: number): boolean {
    return this.promptOpen().has(i) || this.shownBy()?.at.item === i;
  }
  protected isThinkingOpen(i: number): boolean {
    return this.thinkingOpen().has(i) || this.shownBy()?.at.item === i;
  }
  protected isAgentOpen(i: number): boolean {
    return this.agentOpen().has(i) || this.shownBy()?.at.item === i;
  }
  protected isCallOpen(id: string): boolean {
    return this.callOpen().has(id) || this.shownBy()?.at.call === id;
  }
  protected isMoreOpen(id: string): boolean {
    return this.moreOpen().has(id) || (this.shownBy()?.at.call === id && this.foundMatch()!.end > PREVIEW);
  }

  private plain(markdown: string): string {
    let text = this.plainCache.get(markdown);
    if (text === undefined) {
      const t = document.createElement('template');
      t.innerHTML = this.md(markdown);
      text = t.content.textContent ?? '';
      if (this.plainCache.size > 2000) this.plainCache.clear();
      this.plainCache.set(markdown, text);
    }
    return text;
  }

  /** Scroll the match to the middle, unless it can be seen already. */
  private bringIntoView(range: Range | null): void {
    const from = range?.startContainer.parentElement;
    if (!range || !from) return;
    // A diff scrolls inside the conversation: every scroller on the way up.
    for (let box = from.parentElement; box; box = box.parentElement) {
      if (box.scrollHeight <= box.clientHeight || !/auto|scroll/.test(getComputedStyle(box).overflowY)) continue;
      const m = range.getBoundingClientRect();
      const b = box.getBoundingClientRect();
      if (m.top < b.top || m.bottom > b.bottom) box.scrollTop += m.top - b.top - b.height / 2;
    }
  }
}
