import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, Injector, OnInit, computed, effect, inject, input, output, signal, untracked, viewChild } from '@angular/core';
import { AgentIconComponent } from './agent-icon.component';
import { FoundFileDto, HmuxApi } from './api.service';
import { agentChip, agentsFor, chipAgent } from './at-agents';
import { atQuery, baseName, chipNames, withoutAt } from './at-mention';
import { ChatDrafts } from './chat-drafts';
import { ClaudeMarkComponent } from './claude-mark.component';
import { CommandMenuComponent, MenuRow, MenuSection } from './command-menu.component';
import { FileIconComponent } from './file-icon.component';
import { ago } from './notifications.service';
import { ServerCalls } from './overview/server-calls.service';
import { tabStatusLabel } from './status';
import { isVoiceHotkey, joinVoiceText, spliceDraft } from './voice';
import { VoicePillComponent } from './voice-pill.component';
import { VoiceService } from './voice.service';
import { WorkspaceStore } from './workspace-store';

/** The box grows to this height, then scrolls. */
const MAX_INPUT_PX = 200;

/** `now`: ⌘/Ctrl was held. */
export interface BoxMessage {
  text: string;
  files: string[];
  now: boolean;
}

/**
 * The box a message to an agent is written in: text, attached files and
 * agents, the `@` and `/` lists, dictation. It belongs to a key, not to an
 * agent, so it also works on a ticket no agent has been opened for. It never
 * sends: `sent` says what is in it, and the parent calls `clear()` once that
 * is on its way.
 * The lists open over the nearest positioned ancestor, which can hold more than the box.
 */
@Component({
  selector: 'hmx-message-box',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [AgentIconComponent, ClaudeMarkComponent, CommandMenuComponent, FileIconComponent, VoicePillComponent],
  template: `
    @if (menuShown() && !away()) {
      <div class="slash">
        <hmx-command-menu #menu [sections]="slashSections()" ariaLabel="Commands" listId="hmx-slash-list" (picked)="onPick($event)" (closed)="slashDismissed.set(true)" />
      </div>
    }
    @if (atShown() && !away()) {
      <div class="slash at">
        <hmx-command-menu #atMenu [sections]="atSections()" [hints]="atHints" [empty]="atSections().length ? '' : 'Nothing matches “' + (atFor() ?? '') + '”'" ariaLabel="Agents, folders and files" listId="hmx-at-list" (picked)="pickAt($event)" />
      </div>
    }
    <div class="box hmx-msgbox" [style.display]="away() ? 'none' : null" [class.joined]="joined()" [class.busy]="busy()" [class.dropping]="dropping()" [class.expanded]="expanded()">
      <ng-content select="[boxTop]" />
      @if (files().length) {
        <div class="files" role="list" aria-label="Attached files">
          @for (f of files(); track f) {
            <span class="file" role="listitem" [title]="agentOf(f) ? chips()[f] + '’s chat' : f">
              @if (previews()[f]; as src) {
                <!-- Styled inline: the component's CSS is at its size budget. -->
                <img class="f-thumb f-icon" [src]="src" alt="" height="40" style="max-width: 64px; margin: 3px 0 3px -4px; border-radius: 3px; object-fit: cover" />
              } @else if (chipAgents()[f]; as a) {
                <hmx-agent-icon [agent]="a" />
              } @else {
                <hmx-file-icon class="f-icon" [attr.data-kind]="f.endsWith('/') ? 'folder' : 'file'" [name]="f" [dir]="f.endsWith('/')" [size]="14" />
              }
              <span class="f-name">{{ chips()[f] }}</span>
              <button type="button" class="f-remove" [attr.aria-label]="'Remove ' + chips()[f]" (click)="removeFile(f)">
                <svg width="8" height="8" viewBox="0 0 8 8" aria-hidden="true"><path d="M1.5 1.5l5 5M6.5 1.5l-5 5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/></svg>
              </button>
            </span>
          }
        </div>
      }
      <div class="row" [class.hmx-msgrow]="dock()">
      @if (dock()) { <hmx-claude-mark /> }
      <textarea
        #field
        data-app-shortcuts
        rows="1"
        [attr.aria-label]="label()"
        [attr.placeholder]="placeholder()"
        spellcheck="false"
        autocorrect="off"
        autocapitalize="off"
        autocomplete="off"
        writingsuggestions="false"
        [value]="draft()"
        [attr.aria-expanded]="menuShown() || atShown()"
        [attr.aria-controls]="menuShown() ? 'hmx-slash-list' : atShown() ? 'hmx-at-list' : null"
        [attr.aria-activedescendant]="menuShown() ? (menu()?.activeDomId() ?? null) : atShown() ? (atMenu()?.activeDomId() ?? null) : null"
        (input)="onInput($event)"
        (keyup)="onKeyup($event)"
        (click)="syncCaret()"
        (keydown)="onKeydown($event)"
        (paste)="onPaste($event)"
      ></textarea>
      <div class="actions">
      @if (dock()) {
        <button type="button" class="hmx-ib" aria-label="Add screenshot" title="Add screenshot" (click)="pickImages()">
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" aria-hidden="true"><rect x="2" y="2.5" width="12" height="11" rx="2"/><circle cx="5.6" cy="6" r="1"/><path d="M2.5 12 6.4 8.6l2.6 2.2 2.1-1.7 2.6 2.4"/></svg>
        </button>
        <hmx-voice-pill [agentId]="ownerKey()" />
      } @else {
      <button
        type="button"
        class="expand"
        [attr.aria-pressed]="expanded()"
        [attr.aria-label]="expanded() ? 'Collapse message box' : 'Expand message box'"
        [title]="expanded() ? 'Collapse (Esc)' : 'Expand'"
        (click)="toggleExpanded()"
      >
        @if (expanded()) {
          <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M5 1.5V5H1.5M7 10.5V7h3.5M5 5 1 1M7 7l4 4" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>
        } @else {
          <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M7.5 1.5h3v3M4.5 10.5h-3v-3M10.5 1.5 7 5M1.5 10.5 5 7" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>
        }
      </button>
      }
      @if (stoppable() && !hasDraft() && !dock()) {
        <button type="button" class="stop" title="Stop (Esc)" aria-label="Stop" (click)="stop.emit()">
          <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><rect x="1" y="1" width="8" height="8" rx="1.5" fill="currentColor"/></svg>
        </button>
      } @else {
        <button type="button" class="send" [title]="busy() ? 'Queue (Enter): Claude reads it at its next step' : 'Send (Enter)'" [attr.aria-label]="busy() ? 'Queue message' : 'Send'" [disabled]="!canSend()" (click)="submit()">
          <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M6 10V2M2.5 5.5 6 2l3.5 3.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>
        </button>
      }
      </div>
      </div>
    </div>
  `,
  styles: `
    :host { display: block; }
    .slash { position: absolute; left: 0; right: 0; bottom: 100%; margin-bottom: 6px; z-index: 5; }
    /* Its surface is the shared .hmx-msgbox (styles.css). */
    .box { display: flex; flex-direction: column; gap: 6px; padding: 8px 8px 8px 14px; }
    /* Resting: a three-line area; expand at the top right, send at the bottom right. */
    .row { display: flex; align-items: stretch; gap: 8px; min-height: 66px; }
    .actions { flex: none; display: flex; flex-direction: column; justify-content: space-between; align-items: center; }
    .expand {
      flex: none; display: grid; place-items: center; width: 26px; height: 26px; padding: 0; border: 0; border-radius: 5px;
      background: transparent; color: var(--text-3); cursor: default; transition: background-color 120ms var(--ease), color 120ms var(--ease);
    }
    .expand:hover { background: var(--hover); color: var(--text); }
    .expand:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    /* Expanded: a tall editor; expand at the top right, send at the bottom right. */
    .box.expanded { height: min(52vh, 560px, 50cqh); }
    .box.expanded .row { flex: 1; min-height: 66px; align-items: stretch; }
    .box.expanded textarea { max-height: none; height: auto; }

    /* Attached files: one quiet chip each (icon, name, remove on hover). */
    .files { display: flex; flex-wrap: wrap; gap: 6px; padding-top: 2px; }
    .file {
      display: inline-flex; align-items: center; gap: 6px; min-height: 24px; max-width: 260px; padding: 0 4px 0 8px;
      border-radius: 4px; background: var(--wash-5); border: 1px solid var(--border); color: var(--text);
      font-family: var(--font-mono); font-size: calc(12px * var(--text-scale, 1)); animation: fade-in 120ms var(--ease);
    }
    .f-icon { flex: none; }
    .f-name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .f-remove {
      flex: none; display: grid; place-items: center; width: 16px; height: 16px; padding: 0; border: 0; border-radius: 4px;
      background: transparent; color: var(--text-3); opacity: 0; transition: opacity 120ms var(--ease);
    }
    .file:hover .f-remove, .f-remove:focus-visible { opacity: 1; }
    .f-remove:hover { background: var(--hover); color: var(--text); }
    .f-remove:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    /* Files dragged over the window land here. */
    .box.dropping { border-color: var(--accent); box-shadow: 0 0 0 3px var(--accent-halo); }
    textarea {
      flex: 1; min-width: 0; resize: none; border: 0; outline: none; background: transparent; color: var(--text);
      /* 20px lines from the top, level with the expand button's middle. */
      box-sizing: border-box; display: block; height: 20px; min-height: 60px; margin: 0; padding: 3px 0 0;
      font: inherit; font-size: calc(13px * var(--text-scale, 1)); line-height: calc(20px * var(--text-scale, 1)); max-height: ${MAX_INPUT_PX}px; overflow-y: auto;
    }
    textarea::placeholder { color: var(--text-3); }
    .send, .stop {
      flex: none; display: grid; place-items: center; width: 26px; height: 26px; padding: 0; border-radius: 5px; cursor: default;
      transition: background-color 120ms var(--ease), opacity 120ms var(--ease);
    }
    .send { border: 0; background: var(--primary-bg); color: var(--primary-fg); }
    .send:hover:not(:disabled) { background: var(--primary-hover); }
    .send:disabled { opacity: 0.25; }
    .stop { border: 1px solid var(--border); background: transparent; color: var(--text); }
    .stop:hover { background: var(--hover); border-color: var(--field-border); }
    .send:focus-visible, .stop:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    button { font: inherit; cursor: default; }
    @keyframes fade-in { from { opacity: 0; } to { opacity: 1; } }
  `,
})
export class MessageBoxComponent implements OnInit {
  private readonly api = inject(HmuxApi);
  private readonly drafts = inject(ChatDrafts);
  private readonly store = inject(WorkspaceStore);
  private readonly injector = inject(Injector);
  private readonly destroyRef = inject(DestroyRef);

  /** Whose unsent text, files and dictation these are. */
  readonly ownerKey = input.required<string>();
  /** The agent it writes to: `@` looks where that one works. */
  readonly agentId = input<string | null>(null);
  /** Where `@` looks while there is no agent. */
  readonly workspaceId = input<string | null>(null);
  readonly placeholder = input.required<string>();
  readonly label = input('Message Claude');
  /** Being used: dictation ends when it no longer is. */
  readonly active = input(true);
  /** Whether files dropped on the window are for this box, asked at each drop. */
  readonly takesDrops = input<() => boolean>(() => true);
  /** Dictation goes on when the box is closed (its tab is only being moved). */
  readonly keepDictation = input(false);
  /** Another box with this key lies over it: leave the draft and dictation to that one. */
  readonly covered = input(false);
  /** Hidden, keeping what is in it. */
  readonly away = input(false);
  /** Something sits on top, inside the box (`boxTop`). */
  readonly joined = input(false);
  /** The agent is at work: a message waits its turn. */
  readonly busy = input(false);
  /** Esc, and an empty box's button, stop the agent. */
  readonly stoppable = input(false);
  readonly canSendEmpty = input(false);
  /** With nothing to send, ⌘↵ is the page's. */
  readonly leaveCmdEnter = input(false);
  /** The rows after a `/`; null: there is no such list. */
  readonly commands = input<((query: string) => MenuSection[]) | null>(null);
  /** Under a ticket: one line that grows. */
  readonly dock = input(false);
  readonly sent = output<BoxMessage>();
  readonly stop = output<void>();
  /** An `action:` row was picked. */
  readonly command = output<string>();
  /** The owner typed. */
  readonly typed = output<void>();
  /** Words or files came in some other way: dictated, dropped, pasted. */
  readonly engaged = output<void>();
  readonly draftChange = output<boolean>();

  readonly draft = signal('');
  /** Files are being dragged over the window. */
  protected readonly dropping = signal(false);
  /** The message box is a tall editor (long prompts). */
  readonly expanded = signal(false);
  /** Files attached to the next message (absolute paths). */
  readonly files = signal<string[]>([]);
  /** Thumbnails (data: URLs) of attached images, by path. */
  protected readonly previews = signal<Record<string, string>>({});
  readonly hasDraft = computed(() => this.draft().trim().length > 0 || this.files().length > 0);
  /** Mid-turn messages: waiting for Claude to take them in (`sent`), or for the turn to end. */
  protected readonly canSend = computed(() => this.hasDraft() || this.canSendEmpty());
  protected readonly slashDismissed = signal(false);
  private readonly caret = signal(0);
  /** The text after `/` up to the caret, while the caret is in the first word of a draft that starts with `/`. */
  protected readonly slashQuery = computed<string | null>(() => {
    const d = this.draft();
    if (!d.startsWith('/')) return null;
    const caret = Math.min(this.caret(), d.length);
    const end = d.search(/\s/);
    if (caret < 1 || (end !== -1 && caret > end)) return null;
    return d.slice(1, caret);
  });
  readonly menuShown = computed(() => this.slashQuery() !== null && !this.slashDismissed() && this.slashSections().length > 0);
  protected readonly slashSections = computed(() => {
    const q = this.slashQuery();
    return q === null ? [] : (this.commands()?.(q) ?? []);
  });
  protected readonly menu = viewChild<CommandMenuComponent>('menu');
  /** The `@…` the caret is in, and the folder Tab last opened (its name may have spaces). */
  private readonly atInside = signal('');
  private readonly at = computed(() => atQuery(this.draft(), this.caret(), this.atInside()), { equal: (a, b) => a?.start === b?.start && a?.end === b?.end && a?.query === b?.query });
  /** Rows for `atFor`; null until the first answer, or when this machine can't search. */
  protected readonly atRows = signal<FoundFileDto[] | null>(null);
  protected readonly atFor = signal<string | null>(null);
  /** The agents found with those rows, by id: the list keeps their order while their status changes. */
  private readonly atAgents = signal<string[]>([]);
  /** Where the `@` closed with Esc is. */
  private readonly atDismissed = signal<number | null>(null);
  /** Enter or Tab pressed before the rows for the newest text came. */
  private atWaiting: 'Enter' | 'Tab' | null = null;
  protected readonly atShown = computed(() => !this.menuShown() && this.atRows() !== null && this.at() !== null && this.at()!.start !== this.atDismissed());
  protected readonly atSections = computed<MenuSection[]>(() => {
    const match = (this.atFor() ?? '').split('/').pop();
    const now = Date.now();
    const did = this.calls()?.lastActions();
    const agents: MenuRow[] = this.atAgents().map((id) => this.store.agentById(id)).filter((a) => a !== null).map((a) => ({
      id: `ag-${a.id}`, label: a.name, agent: a, match, enabled: true,
      path: (a.status === 'needs_you' || a.status === 'stopped' ? null : did?.get(a.id)) ?? tabStatusLabel(a),
      time: a.statusChangedMs == null ? '' : ago(a.statusChangedMs, now),
    }));
    const files: MenuRow[] = (this.atRows() ?? []).map((f, i) => ({ id: `at-${i}`, label: f.name, icon: f.dir ? 'folder' : 'file', path: f.detail, match, enabled: true }));
    return [{ heading: 'Agents', rows: agents }, { heading: 'Folders and files', rows: files }].filter((s) => s.rows.length);
  });
  protected readonly atHints: [string, string][] = [['↵', 'add'], ['⇥', 'look inside'], ['esc', 'close']];
  protected readonly atMenu = viewChild<CommandMenuComponent>('atMenu');
  protected readonly chips = computed(() => chipNames(this.files()));
  protected readonly agentOf = chipAgent;
  /** The agents among the chips, as they are now; one that was closed has no icon. */
  protected readonly chipAgents = computed(() => Object.fromEntries(this.files().map((f) => [f, this.store.agentById(chipAgent(f)?.id ?? null)])));
  /** What agents did last: asked for only while the `@` list is open. */
  private readonly calls = signal<ServerCalls | null>(null);

  private readonly field = viewChild<ElementRef<HTMLTextAreaElement>>('field');
  /** Dictation into the box: where this session's text sits in the draft. */
  private readonly voice = inject(VoiceService);
  private voiceAt = 0;
  private voiceLen = 0;
  private voicing = false;
  /** The user typed mid-dictation: leave their edit alone until it ends. */
  private voiceDetached = false;

  constructor() {
    this.initVoice();
    this.watchAt();
    this.watchActions();
    effect(() => this.draftChange.emit(this.hasDraft()));
    // Dismissal lasts until the `/` word is gone.
    effect(() => {
      if (this.slashQuery() === null) untracked(() => this.slashDismissed.set(false));
    });
    // Another key's draft, or someone else changed this one (⌘K, the same chat in Overview).
    effect(() => {
      this.ownerKey();
      this.drafts.rev();
      if (!this.covered()) untracked(() => this.follow());
    });
    const un = this.api.onFileDrop((e) => {
      if (!this.takesDrops()()) {
        this.dropping.set(false);
        return;
      }
      this.dropping.set(e.type === 'enter' || e.type === 'over');
      if (e.type === 'drop' && e.paths.length) this.attach(e.paths);
    });
    this.destroyRef.onDestroy(() => void un.then((f) => f()));
  }

  ngOnInit(): void {
    this.follow();
    setTimeout(() => this.resize());
  }

  private follow(): void {
    const key = this.ownerKey();
    const files = this.drafts.files(key);
    if (files.length !== this.files().length || files.some((f, i) => f !== this.files()[i])) {
      this.files.set(files);
      this.loadPreviews(files);
    }
    const text = this.drafts.get(key);
    if (text === this.draft()) return;
    this.draft.set(text);
    this.caret.set(text.length);
    const el = this.element();
    if (el) el.value = text;
    this.resize();
  }

  focus(): void {
    this.element()?.focus({ preventScroll: true });
  }

  /** The text field. */
  element(): HTMLTextAreaElement | undefined {
    return this.field()?.nativeElement;
  }

  /** What was in it is on its way. */
  clear(): void {
    this.cutVoice();
    this.expanded.set(false);
    this.setFiles([]);
    this.setDraft('');
  }

  /** A message that didn't go goes under what the box holds, so none is lost when several fail. */
  giveBack(text: string, files: string[] = []): void {
    this.setFiles([...this.files(), ...files]);
    this.insert(text);
  }

  insert(text: string): void {
    this.setDraft([this.draft().trim() && this.draft(), text].filter(Boolean).join('\n\n'));
  }

  /** Take the unsent message out of the box: the page is keeping it. */
  take(): { text: string; files: string[] } {
    // The page keeps words and files; an agent's chat is only ever copied into a message.
    const named = this.files().filter(chipAgent).map((f) => `@${baseName(f)}`);
    const out = { text: [this.draft().trim(), named.join(' ')].filter(Boolean).join('\n\n'), files: this.files().filter((f) => !chipAgent(f)) };
    this.clear();
    return out;
  }

  protected submit(now = false): void {
    this.sent.emit({ text: this.draft().trim(), files: this.files(), now });
  }

  protected onInput(e: Event): void {
    if (this.voicing && this.mineVoice()) {
      this.voiceDetached = true;
      this.voice.stop();
    }
    const v = (e.target as HTMLTextAreaElement).value;
    this.draft.set(v);
    this.drafts.set(this.ownerKey(), v);
    this.caret.set((e.target as HTMLTextAreaElement).selectionStart ?? v.length);
    this.typed.emit();
    this.resize();
  }

  protected onPick(id: string): void {
    if (id.startsWith('action:')) {
      this.setDraft('');
      this.command.emit(id.slice('action:'.length));
    } else if (id.startsWith('cmd:')) {
      this.setDraft(`/${id.slice('cmd:'.length)} `);
    }
    this.focus();
  }

  protected onKeydown(e: KeyboardEvent): void {
    // Confirming an input method's word is not a send (WebKit says so only by the key code).
    if (e.key === 'Enter' && (e.isComposing || e.keyCode === 229)) return;
    if (isVoiceHotkey(e)) {
      // ⌥Space would type a non-breaking space; hold it to dictate instead.
      e.preventDefault();
      if (!e.repeat) void this.voice.start(this.ownerKey());
      return;
    }
    if (e.key === 'Escape' && this.mineVoice()) {
      e.preventDefault();
      this.voice.cancel();
      return;
    }
    if (this.atShown() && !e.isComposing && this.onAtKey(e)) {
      e.preventDefault();
      return;
    }
    if (this.menuShown() && !e.isComposing) {
      const menu = this.menu();
      const plain = !e.shiftKey && !e.altKey && !e.metaKey && !e.ctrlKey;
      if (e.key === 'Escape') {
        e.preventDefault();
        this.slashDismissed.set(true);
        return;
      } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        menu?.move(e.key === 'ArrowDown' ? 1 : -1);
        return;
      } else if ((e.key === 'Enter' && plain) || (e.key === 'Tab' && plain)) {
        if (menu?.pickActive()) {
          e.preventDefault();
          return;
        }
        // A disabled hmux row (login while one runs, logout while out): never send it to Claude as a prompt.
        if (e.key === 'Enter' && /^\/(login|logout)$/i.test(this.draft().trimStart().split(/\s/)[0])) {
          e.preventDefault();
          return;
        }
      }
    }
    if (this.leaveCmdEnter() && e.key === 'Enter' && (e.metaKey || e.ctrlKey) && !this.hasDraft()) return;
    // Collapsed: Enter sends. Expanded (a tall editor): Enter is a new line, Cmd+Enter sends.
    const sends = this.expanded() ? e.metaKey || e.ctrlKey : !e.shiftKey && !e.altKey;
    if (e.key === 'Enter' && sends && !e.isComposing) {
      e.preventDefault();
      this.submit(e.metaKey || e.ctrlKey);
    } else if (e.key === 'Escape' && this.expanded()) {
      e.preventDefault();
      this.toggleExpanded();
    } else if (e.key === 'Escape' && this.stoppable()) {
      e.preventDefault();
      this.stop.emit();
    }
  }

  private mineVoice(): boolean {
    return !this.covered() && this.voice.phase() !== 'idle' && this.voice.ownerId() === this.ownerKey();
  }

  /** Live text streams into the draft at the caret; Esc takes it back out. */
  private initVoice(): void {
    let key = '';
    effect(() => {
      const was = key;
      key = this.ownerKey();
      // It writes to someone else now.
      if (was && was !== key) untracked(() => this.voice.phase() !== 'idle' && this.voice.ownerId() === was && this.voice.stop());
    });
    // Switching away from the tab ends its dictation (the text is kept).
    effect(() => {
      if (!this.active() && untracked(() => this.mineVoice())) this.voice.stop();
    });
    effect(() => {
      const mine = this.mineVoice();
      const text = joinVoiceText(this.voice.settled(), this.voice.volatile());
      untracked(() => {
        if (!mine) {
          this.voicing = this.voiceDetached = false;
          return;
        }
        if (!this.voiceDetached && (text || this.voicing)) this.applyVoice(text);
      });
    });
    const offFinal = this.voice.onFinal((owner, text) => {
      if (owner !== this.ownerKey() || this.covered()) return;
      if (!this.voiceDetached) this.applyVoice(text);
      this.voicing = this.voiceDetached = false;
    });
    const offCancel = this.voice.onCancel((owner) => {
      if (owner !== this.ownerKey() || this.covered()) return;
      if (!this.voiceDetached) this.applyVoice('');
      this.voicing = this.voiceDetached = false;
    });
    this.destroyRef.onDestroy(() => {
      if (!this.keepDictation() && this.mineVoice()) this.voice.stop();
      offFinal();
      offCancel();
    });
  }

  /** The box was emptied into a message: dictation carries on into the next one. */
  private cutVoice(): void {
    if (!this.mineVoice()) return;
    this.voice.cut();
    this.voicing = false;
  }

  private applyVoice(text: string): void {
    if (!this.voicing) {
      this.engaged.emit();
      const el = this.element();
      this.voiceAt = Math.min(el?.selectionStart ?? this.draft().length, this.draft().length);
      this.voiceLen = 0;
      this.voicing = true;
    }
    const r = spliceDraft(this.draft(), this.voiceAt, this.voiceLen, text);
    this.voiceLen = r.len;
    const end = this.voiceAt + r.len;
    this.draft.set(r.draft);
    this.drafts.set(this.ownerKey(), r.draft);
    this.caret.set(end);
    const el = this.element();
    if (el) {
      el.value = r.draft;
      el.setSelectionRange(end, end);
    }
    this.resize();
  }

  protected onKeyup(e: KeyboardEvent): void {
    if ((e.code === 'Space' || e.key === 'Alt') && this.mineVoice()) this.voice.release();
    this.syncCaret();
  }

  protected syncCaret(): void {
    const el = this.element();
    if (el) this.caret.set(el.selectionStart ?? el.value.length);
  }

  /** Ask for the rows of the `@…` being typed; a late answer to older text is dropped. */
  private watchAt(): void {
    effect((done) => {
      const id = this.agentId();
      const place = this.workspaceId();
      const query = this.at()?.query;
      this.atWaiting = null;
      if (query === undefined) {
        untracked(() => {
          this.atRows.set(null);
          this.atAgents.set([]);
          this.atFor.set(null);
          this.atDismissed.set(null);
          this.atInside.set('');
        });
        return;
      }
      let live = true;
      const show = (rows: FoundFileDto[] | null) => {
        if (!live) return;
        const ws = id ? this.store.workspaceOf(id) : this.store.workspaces().find((w) => w.id === place);
        const agents = agentsFor(ws?.agents ?? [], id ?? '', query).map((a) => a.id);
        this.atAgents.set(agents);
        // An older remote finds no files, but its agents are known here.
        this.atRows.set(rows ?? (agents.length ? [] : null));
        this.atFor.set(query);
        const key = this.atWaiting;
        this.atWaiting = null;
        const first = this.atSections()[0]?.rows[0];
        if (key && first) this.pickAt(first.id, key === 'Tab');
      };
      const timer = setTimeout(() => {
        // An older remote has no `files_search`: no list, and typing goes on.
        this.api.filesSearch(id ? { agentId: id } : { workspaceId: place ?? '' }, query).then(show, () => show(null));
      }, 80);
      done(() => {
        live = false;
        clearTimeout(timer);
      });
    });
  }

  /** Follow what agents do while the list is open. */
  private watchActions(): void {
    effect((done) => {
      if (!this.atShown()) return;
      const calls = this.injector.get(ServerCalls);
      this.calls.set(calls);
      done(untracked(() => calls.watchActions()));
    });
  }

  /** A key while the `@` list is open; true when the list took it. */
  private onAtKey(e: KeyboardEvent): boolean {
    if (e.shiftKey || e.altKey || e.metaKey || e.ctrlKey) return false;
    if (e.key === 'Escape') {
      this.atDismissed.set(this.at()!.start);
      return true;
    }
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      this.atMenu()?.move(e.key === 'ArrowDown' ? 1 : -1);
      return true;
    }
    if (e.key !== 'Enter' && e.key !== 'Tab') return false;
    if (this.at()!.query !== this.atFor()) {
      this.atWaiting = e.key;
      return true;
    }
    const id = this.atMenu()?.activeId();
    if (!id) return false;
    this.pickAt(id, e.key === 'Tab');
    return true;
  }

  /** Add a row as a chip, in place of its `@…`; `open` looks inside a folder instead. */
  protected pickAt(id: string, open = false): void {
    const at = this.at();
    const agent = id.startsWith('ag-') ? this.store.agentById(id.slice('ag-'.length)) : null;
    if (at && agent) {
      this.setDraft(withoutAt(this.draft(), at), at.start);
      this.attach([agentChip(agent)]);
      return;
    }
    const row = this.atRows()?.[Number(id.slice('at-'.length))];
    if (!at || !row) return;
    const draft = this.draft();
    if (open && row.dir) {
      const typed = (row.detail ? row.detail + '/' : '') + row.name;
      this.atInside.set(typed);
      this.setDraft(`${draft.slice(0, at.start)}@${typed}${draft.slice(at.end)}`, at.start + 1 + typed.length);
      this.focus();
      return;
    }
    this.setDraft(withoutAt(draft, at), at.start);
    this.attach([row.path]);
  }

  /** Replace the draft (and its stored copy), caret at the end or at `caret`. */
  private setDraft(v: string, caret = v.length): void {
    this.draft.set(v);
    this.drafts.set(this.ownerKey(), v);
    this.caret.set(caret);
    const el = this.element();
    if (el) {
      el.value = v;
      el.setSelectionRange(caret, caret);
    }
    this.resize();
  }

  /** A pasted image (a screenshot, an image copied in a browser) is saved and
   *  attached like a dropped file; pasted text is the text box's. */
  protected onPaste(e: ClipboardEvent): void {
    const images = Array.from(e.clipboardData?.items ?? []).filter((i) => i.kind === 'file' && i.type.startsWith('image/'));
    const hasText = Array.from(e.clipboardData?.items ?? []).some((i) => i.kind === 'string' && i.type === 'text/plain');
    if (!images.length) return;
    if (!hasText) e.preventDefault();
    for (const item of images) {
      const file = item.getAsFile();
      if (!file) continue;
      void readBase64(file)
        .then((data) => this.api.savePastedImage(data, file.type))
        .then((path) => this.attach([path]))
        .catch(() => {});
    }
  }

  /** Attach dropped files (no duplicates) and focus the box. */
  private attach(paths: string[]): void {
    this.engaged.emit();
    const next = [...this.files()];
    const bare = (p: string) => p.replace(/(.)\/$/, '$1'); // a dropped folder has no slash at its end
    for (const p of paths) if (!next.some((f) => bare(f) === bare(p))) next.push(p);
    this.setFiles(next);
    this.focus();
  }

  protected async pickImages(): Promise<void> {
    const picked = await this.api.pickImages().catch(() => [] as string[]);
    if (picked.length) this.attach(picked);
  }

  protected removeFile(path: string): void {
    this.setFiles(this.files().filter((f) => f !== path));
    this.focus();
  }

  private setFiles(files: string[]): void {
    this.files.set(files);
    this.drafts.setFiles(this.ownerKey(), files);
    this.loadPreviews(files);
  }

  /** Fetch a thumbnail for each newly attached image; drop ones no longer attached. */
  private loadPreviews(files: string[]): void {
    const have = this.previews();
    const kept = Object.fromEntries(Object.entries(have).filter(([p]) => files.includes(p)));
    if (Object.keys(kept).length !== Object.keys(have).length) this.previews.set(kept);
    for (const f of files) {
      if (f in kept || !/\.(png|jpe?g|gif|webp)$/i.test(f)) continue;
      this.api
        .imagePreview(f)
        .then((src) => {
          if (this.files().includes(f)) this.previews.update((m) => ({ ...m, [f]: src }));
        })
        .catch(() => {});
    }
  }

  protected toggleExpanded(): void {
    this.expanded.update((v) => !v);
    this.focus();
    // Let the box take its new size before measuring the text.
    setTimeout(() => this.resize());
  }

  resize(): void {
    const el = this.element();
    if (!el) return;
    if (this.expanded()) {
      // The expanded box sizes the text area; it scrolls inside.
      el.style.height = '';
      return;
    }
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, MAX_INPUT_PX)}px`;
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
