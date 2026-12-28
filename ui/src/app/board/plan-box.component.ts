import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, OnInit, afterRenderEffect, computed, effect, inject, input, output, signal, untracked, viewChild } from '@angular/core';
import { HmuxApi } from '../api.service';
import { ChatDrafts } from '../chat-pane.component';
import { ClaudeMarkComponent } from '../claude-mark.component';
import { chatPaths } from '../drop';
import { isVoiceHotkey, joinVoiceText, spliceDraft } from '../voice';
import { VoicePillComponent } from '../voice-pill.component';
import { VoiceService } from '../voice.service';
import { BoardService, MAX_SCREENSHOTS, isScreenshot } from './board.service';
import { growTextarea } from './grow';
import { ScreenshotStripComponent } from './screenshot-strip.component';

/** The line above Claude's box. */
export interface DockLine {
  text: string;
  /** Something failed: a red dot and Try again. */
  retry: boolean;
}

/**
 * Claude's box under a ticket nobody has planned yet (one-page ticket, frames
 * A and A2): say what's needed, then ↵ or Plan with Claude. The unsent message
 * is kept by `ownerKey`; the page clears it once Claude has it.
 */
@Component({
  selector: 'hmx-plan-box',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ClaudeMarkComponent, ScreenshotStripComponent, VoicePillComponent],
  host: { '(keydown)': 'onKey($event)', '(keyup)': 'onKeyup($event)' },
  template: `
    @if (line(); as l) {
      <div class="hmx-dockline" [attr.role]="l.retry ? 'alert' : 'status'">
        @if (l.retry) { <span class="dot" data-kind="bad"></span> }
        <span class="t">{{ l.text }}</span>
        @if (l.retry) { <button type="button" class="hmx-tb strong" (click)="retry.emit()">Try again</button> }
      </div>
    }
    <div class="hmx-msgbox">
      <hmx-screenshot-strip [hidden]="!files().length" [screenshots]="files()" (screenshotsChange)="setFiles($event)" />
      <div class="hmx-msgrow">
        <hmx-claude-mark />
        <textarea #field rows="1" aria-label="Message Claude" spellcheck="false" [placeholder]="hasTitle() ? 'Add anything Claude should know' : 'Or describe it to Claude'" [value]="text()"
          (input)="onInput($any($event.target).value)" (paste)="strip()?.paste($event)"></textarea>
        <button type="button" class="hmx-ib" aria-label="Add screenshot" title="Add screenshot" (click)="strip()?.pick()">
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" aria-hidden="true"><rect x="2" y="2.5" width="12" height="11" rx="2"/><circle cx="5.6" cy="6" r="1"/><path d="M2.5 12 6.4 8.6l2.6 2.2 2.1-1.7 2.6 2.4"/></svg>
        </button>
        <hmx-voice-pill [agentId]="ownerKey()" />
        <button type="button" class="hmx-gbtn plan" [disabled]="!canPlan()" (click)="go()">Plan with Claude</button>
      </div>
    </div>
  `,
  styles: `
    :host { display: block; }
    hmx-screenshot-strip { padding: 4px 14px 0; }
  `,
})
export class PlanBoxComponent implements OnInit {
  private readonly api = inject(HmuxApi);
  private readonly drafts = inject(ChatDrafts);
  private readonly board = inject(BoardService);
  private readonly voice = inject(VoiceService);

  /** Whose unsent message and dictation this is. */
  readonly ownerKey = input.required<string>();
  readonly hasTitle = input(false);
  /** Claude is being opened. */
  readonly busy = input(false);
  readonly line = input<DockLine | null>(null);
  readonly plan = output<{ message: string; files: string[] }>();
  readonly retry = output<void>();
  readonly hasTextChange = output<boolean>();

  protected readonly text = signal('');
  protected readonly files = signal<string[]>([]);
  protected readonly canPlan = computed(() => !this.busy() && (!!this.text().trim() || this.hasTitle()));
  protected readonly strip = viewChild(ScreenshotStripComponent);
  private readonly field = viewChild.required<ElementRef<HTMLTextAreaElement>>('field');

  /** Where this session's words sit in the text, and how many characters they take. */
  private voiceAt = -1;
  private voiceLen = 0;
  /** The owner typed over the words mid-session: leave the text alone from then on. */
  private voiceDetached = false;

  constructor() {
    effect(() => this.hasTextChange.emit(!!this.text().trim()));
    afterRenderEffect(() => {
      this.text();
      growTextarea(this.field().nativeElement);
    });
    // Dropped images go with the message (while there is room); other files by path in the text.
    const un = this.api.onFileDrop((e) => {
      if (this.board.visible() || e.type !== 'drop' || !e.paths.length) return;
      const shots = [...this.files()];
      const other: string[] = [];
      for (const p of e.paths) {
        if (isScreenshot(p) && shots.length < MAX_SCREENSHOTS) {
          if (!shots.includes(p)) shots.push(p);
        } else other.push(p);
      }
      this.setFiles(shots);
      const t = this.text();
      if (other.length) this.setText((t && !t.endsWith('\n') ? t + '\n' : t) + chatPaths(other));
    });
    // Live words stream into the box at the caret; Esc takes them back out.
    effect(() => {
      const text = joinVoiceText(this.voice.settled(), this.voice.volatile());
      untracked(() => {
        if (!this.mineVoice()) return;
        if (!this.voiceDetached && (text || this.voiceAt >= 0)) this.applyVoice(text);
      });
    });
    const offFinal = this.voice.onFinal((owner, text) => {
      if (owner !== this.ownerKey()) return;
      if (!this.voiceDetached) this.applyVoice(text);
      this.endVoice();
    });
    const offCancel = this.voice.onCancel((owner) => {
      if (owner !== this.ownerKey()) return;
      if (!this.voiceDetached) this.applyVoice('');
      this.endVoice();
    });
    inject(DestroyRef).onDestroy(() => {
      void un.then((f) => f());
      offFinal();
      offCancel();
      if (this.mineVoice()) this.voice.stop();
    });
  }

  ngOnInit(): void {
    this.reload();
  }

  /** Show the kept message (again): the page gave one back. */
  reload(): void {
    this.text.set(this.drafts.get(this.ownerKey()));
    this.files.set(this.drafts.files(this.ownerKey()));
  }

  protected setFiles(files: string[]): void {
    this.files.set(files);
    this.drafts.setFiles(this.ownerKey(), files);
  }

  private setText(v: string): void {
    this.text.set(v);
    this.drafts.set(this.ownerKey(), v);
  }

  protected onInput(v: string): void {
    if (this.voiceAt >= 0 && this.mineVoice()) {
      this.voiceDetached = true;
      this.voice.stop();
    }
    this.setText(v);
  }

  protected go(): void {
    if (!this.canPlan()) return;
    // Dictating: stop and keep the words so far.
    if (this.mineVoice()) {
      this.voiceDetached = true;
      this.voice.stop();
    }
    this.plan.emit({ message: this.text().trim(), files: this.files() });
  }

  protected onKeyup(e: KeyboardEvent): void {
    if ((e.code === 'Space' || e.key === 'Alt') && this.mineVoice()) this.voice.stop();
  }

  protected onKey(e: KeyboardEvent): void {
    if (isVoiceHotkey(e)) {
      // ⌥Space would type a non-breaking space; hold it to dictate instead.
      e.preventDefault();
      e.stopPropagation();
      if (!e.repeat) void this.voice.start(this.ownerKey());
      return;
    }
    if (e.key === 'Escape' && this.mineVoice()) {
      e.preventDefault();
      e.stopPropagation();
      this.voice.cancel();
      return;
    }
    // 229: WebKit's ↵ that confirms an input method's word.
    if (e.key !== 'Enter' || e.target !== this.field().nativeElement || e.shiftKey || e.isComposing || e.keyCode === 229) return;
    if (e.metaKey || e.ctrlKey) {
      // Presses the page's button, but never with a message still unsent here.
      if (!this.text().trim()) return;
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    e.preventDefault();
    this.go();
  }

  private mineVoice(): boolean {
    return this.voice.phase() !== 'idle' && this.voice.ownerId() === this.ownerKey();
  }

  private applyVoice(text: string): void {
    const cur = this.text();
    const el = this.field().nativeElement;
    if (this.voiceAt < 0) {
      this.voiceAt = Math.min(el.selectionStart ?? cur.length, cur.length);
      this.voiceLen = 0;
    }
    const r = spliceDraft(cur, this.voiceAt, this.voiceLen, text);
    this.voiceLen = r.len;
    this.setText(r.draft);
    el.value = r.draft;
    const end = this.voiceAt + r.len;
    el.setSelectionRange(end, end);
  }

  private endVoice(): void {
    this.voiceAt = -1;
    this.voiceLen = 0;
    this.voiceDetached = false;
  }
}
