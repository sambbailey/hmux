import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, computed, effect, inject, input, output, signal, untracked, viewChild } from '@angular/core';
import { HmuxApi } from '../api.service';
import { ClaudeMarkComponent } from '../claude-mark.component';
import { chatPaths } from '../drop';
import { isVoiceHotkey, joinVoiceText, spliceDraft } from '../voice';
import { VoicePillComponent } from '../voice-pill.component';
import { VoiceService } from '../voice.service';
import { BoardService, MAX_SCREENSHOTS, isScreenshot } from './board.service';
import { ScreenshotStripComponent } from './screenshot-strip.component';

const errText = (e: unknown): string => (e instanceof Error ? e.message : String(e));
const TITLE_MAX = 60;

/** A ticket title from the owner's first thought: its first line, cut at 60 characters on a word boundary. */
export function ticketTitle(thought: string): string {
  const line = thought.split('\n').map((l) => l.trim()).find((l) => l) ?? '';
  if (line.length <= TITLE_MAX) return line;
  const cut = line.slice(0, TITLE_MAX);
  if (line[TITLE_MAX] === ' ') return cut;
  const at = cut.lastIndexOf(' ');
  return (at > 0 ? cut.slice(0, at) : cut).trimEnd();
}

/** Everything after the first non-empty line, trimmed: the description of a ticket made as typed. */
function rest(thought: string): string {
  const lines = thought.split('\n');
  const first = lines.findIndex((l) => l.trim());
  return first < 0 ? '' : lines.slice(first + 1).join('\n').trim();
}

/**
 * ⌘K → New ticket (planning-tab mock §1, §4·M1): one box. ↵ makes a Backlog
 * draft and asks for Claude to plan it; ⌘↵ makes it as typed. Either way the
 * host opens the ticket's tab. The text lives in the workspace draft, so Esc
 * keeps it.
 */
@Component({
  selector: 'hmx-new-ticket',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ClaudeMarkComponent, ScreenshotStripComponent, VoicePillComponent],
  host: { '(keydown)': 'onKey($event)', '(keyup)': 'onKeyup($event)' },
  template: `
    <div class="head"><hmx-claude-mark /><span class="ttl">New ticket</span><span class="sp"></span>@if (workspaceName()) { <span class="ws">{{ workspaceName() }}</span> }</div>
    <div class="ask">
      <textarea #ask rows="6" aria-label="New ticket" spellcheck="false" placeholder="What needs to happen?" [value]="text()" [disabled]="busy()"
        (input)="onInput($any($event.target).value)" (paste)="strip()?.paste($event)"></textarea>
      <hmx-screenshot-strip [screenshots]="shots()" (screenshotsChange)="board.patchDraft(workspaceId(), { screenshots: $event })" />
    </div>
    @if (error(); as e) { <div class="err" role="alert">{{ e }}</div> }
    <div class="foot">
      <span><kbd>↵</kbd> plan with Claude</span><span><kbd>⌘↵</kbd> create as is</span><span class="sp"></span><span><kbd>esc</kbd></span><hmx-voice-pill [agentId]="voiceOwner()" />
    </div>
  `,
  styles: `
    :host { display: flex; flex-direction: column; min-height: 0; }
    .head { flex: none; display: flex; align-items: center; gap: 8px; height: 44px; padding: 0 16px; border-bottom: 1px solid var(--hairline); color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .ttl { color: var(--text); font-weight: 500; }
    .sp { flex: 1; }
    .ask { display: flex; flex-direction: column; gap: 4px; padding: 14px 16px 12px; }
    textarea { min-height: 120px; resize: none; border: 0; outline: 0; padding: 0; background: transparent; color: var(--text); font: inherit; font-size: calc(14px * var(--text-scale, 1)); line-height: 1.5; }
    textarea::placeholder { color: var(--text-3); }
    .err { padding: 0 16px 8px; color: var(--danger); font-size: calc(12px * var(--text-scale, 1)); }
    .foot { flex: none; display: flex; align-items: center; gap: 14px; height: 44px; padding: 0 16px; border-top: 1px solid var(--hairline); color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    kbd { font: calc(11px * var(--text-scale, 1)) var(--font-mono); padding: 1px 6px; border: 1px solid var(--border); border-radius: 6px; color: var(--text-2); background: var(--surface); }
  `,
})
export class NewTicketComponent {
  private readonly api = inject(HmuxApi);
  protected readonly board = inject(BoardService);

  readonly workspaceId = input.required<string>();
  readonly workspaceName = input('');
  /** Esc: close ⌘K, keeping the text. */
  readonly closed = output<void>();
  /** The ticket was made: open its tab (planning when `plan`). */
  readonly created = output<{ id: number; plan: boolean }>();

  protected readonly busy = signal(false);
  protected readonly error = signal('');
  protected readonly text = computed(() => this.board.draft(this.workspaceId()).description);
  protected readonly shots = computed(() => this.board.draft(this.workspaceId()).screenshots);
  protected readonly strip = viewChild(ScreenshotStripComponent);
  private readonly askRef = viewChild<ElementRef<HTMLTextAreaElement>>('ask');

  private readonly voice = inject(VoiceService);
  /** The dictation owner id for this box (one per project). */
  protected readonly voiceOwner = computed(() => `new-ticket:${this.workspaceId()}`);
  /** Where this session's words sit in the text, and how many characters they take. */
  private voiceAt = -1;
  private voiceLen = 0;
  /** The owner typed over the words mid-session: leave the text alone from then on. */
  private voiceDetached = false;

  constructor() {
    effect(() => this.askRef()?.nativeElement.focus());
    // A file dropped while the box is open: images become screenshots (while there is room); other paths go in the text.
    const un = this.api.onFileDrop((e) => {
      if (e.type !== 'drop' || !e.paths.length) return;
      const shots = [...this.shots()];
      const other: string[] = [];
      for (const p of e.paths) {
        if (isScreenshot(p) && shots.length < MAX_SCREENSHOTS) {
          if (!shots.includes(p)) shots.push(p);
        } else other.push(p);
      }
      const t = this.text();
      this.board.patchDraft(this.workspaceId(), { screenshots: shots, ...(other.length ? { description: (t && !t.endsWith('\n') ? t + '\n' : t) + chatPaths(other) } : {}) });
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
      if (owner !== this.voiceOwner()) return;
      if (!this.voiceDetached) this.applyVoice(text);
      this.endVoice();
    });
    const offCancel = this.voice.onCancel((owner) => {
      if (owner !== this.voiceOwner()) return;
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

  private mineVoice(): boolean {
    return this.voice.phase() !== 'idle' && this.voice.ownerId() === this.voiceOwner();
  }

  private applyVoice(text: string): void {
    const cur = this.text();
    if (this.voiceAt < 0) {
      const el = this.askRef()?.nativeElement;
      this.voiceAt = Math.min(el?.selectionStart ?? cur.length, cur.length);
      this.voiceLen = 0;
    }
    const r = spliceDraft(cur, this.voiceAt, this.voiceLen, text);
    this.voiceLen = r.len;
    this.setText(r.draft);
    const el = this.askRef()?.nativeElement;
    if (el) {
      el.value = r.draft;
      const end = this.voiceAt + r.len;
      el.setSelectionRange(end, end);
    }
  }

  private endVoice(): void {
    this.voiceAt = -1;
    this.voiceLen = 0;
    this.voiceDetached = false;
  }

  protected onInput(v: string): void {
    if (this.voiceAt >= 0 && this.mineVoice()) {
      this.voiceDetached = true;
      this.voice.stop();
    }
    this.setText(v);
  }

  protected onKeyup(e: KeyboardEvent): void {
    if ((e.code === 'Space' || e.key === 'Alt') && this.mineVoice()) this.voice.stop();
  }

  protected setText(v: string): void {
    this.board.patchDraft(this.workspaceId(), { description: v });
  }

  protected onKey(e: KeyboardEvent): void {
    if (isVoiceHotkey(e)) {
      // ⌥Space would type a non-breaking space; hold it to dictate instead.
      e.preventDefault();
      e.stopPropagation();
      if (!e.repeat) void this.voice.start(this.voiceOwner());
      return;
    }
    if (e.key === 'Escape' && this.mineVoice()) {
      e.preventDefault();
      e.stopPropagation();
      this.voice.cancel();
      return;
    }
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      this.closed.emit();
    } else if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      e.stopPropagation();
      // Dictating: stop and keep the words so far, then create.
      if (this.mineVoice()) {
        this.voiceDetached = true;
        this.voice.stop();
      }
      void this.create(!(e.metaKey || e.ctrlKey));
    }
  }

  /** ↵ (plan) or ⌘↵ (as typed): make a parked Backlog ticket so auto-start never takes it. */
  private async create(plan: boolean): Promise<void> {
    const thought = this.text().trim();
    const ws = this.workspaceId();
    if (!thought || this.busy()) return;
    this.busy.set(true);
    this.error.set('');
    try {
      const shots = this.shots();
      const t = plan
        ? await this.api.ticketCreate(ws, ticketTitle(thought), thought, '', shots, true, 'task', undefined, true)
        : await this.api.ticketCreate(ws, ticketTitle(thought), rest(thought), '', shots, true);
      this.board.clearDraft(ws);
      this.created.emit({ id: t.id, plan });
    } catch (e) {
      this.error.set(errText(e));
    } finally {
      this.busy.set(false);
    }
  }
}
