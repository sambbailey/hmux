import { jobOf } from './mate/job';
import { lookOf } from './mate/looks';
import { MateIconComponent } from './mate/mate-icon.component';
import { PartyComponent } from './mate/party.component';
import { HARNESSES, harnessOf } from './harness';
import { modelMark } from './local-models';
import {
  ChangeDetectionStrategy,
  Component,
  DestroyRef,
  ElementRef,
  Injectable,
  Injector,
  OnInit,
  afterNextRender,
  afterRenderEffect,
  computed,
  effect,
  untracked,
  inject,
  input,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { NgTemplateOutlet } from '@angular/common';
import { BoardService } from './board/board.service';
import { OverviewViewService } from './overview/overview-view.service';
import { claimPaneFocus, isRemount, releasePaneFocus, typingOutsidePanes } from './pane-focus';
import { ClaudeHere } from './claude-here.service';
import { ChatJump } from './chat-jump.service';
import { AcpCommand, AcpConfigOption, AcpQueued, AcpTabState, AgentDto, AuthStatus, ChatBlock, FoundFileDto, HmuxApi, OpenAskDto, PermissionOption, QuestionContent } from './api.service';
import { QuestionCardComponent, typedAnswerKey } from './question-card.component';
import { BoardConfirmCardComponent } from './board/board-confirm-card.component';
import { BoardConfirmService } from './board/board-confirm.service';
import { RuleSuggestionsComponent } from './rule-suggestions.component';
import { AgentAskService } from './board/agent-ask.service';
import { NeedsYouComponent } from './board/needs-you.component';
import { agentChip, agentsFor, chipAgent } from './at-agents';
import { AgentIconComponent } from './agent-icon.component';
import { ServerCalls } from './overview/server-calls.service';
import { WorkspaceStore } from './workspace-store';
import { ago } from './notifications.service';
import { limitWaitMs, tabStatusLabel } from './status';
import { atQuery, baseName, chipNames, withoutAt } from './at-mention';
import { ClaudeActionId, lockAccountRows, lockSignIn, slashMenu } from './claude-actions';
import { ChatFooterComponent } from './chat-footer.component';
import { PickerCategory } from './picker-cycle';
import { PickerShortcuts } from './picker-shortcuts.service';
import { TasksToggleComponent } from './team-tasks.component';
import { CommandMenuComponent, MenuRow, MenuSection } from './command-menu.component';
import { TranscriptBlocksComponent } from './transcript-blocks.component';
import { SubagentCardsComponent } from './subagent-cards.component';
import { SubagentNamesComponent } from './subagent-names.component';
import { SubagentPeekComponent } from './subagent-peek.component';
import { SubagentNames } from './subagent-names.service';
import { VERBS, formatElapsed } from './transcript-status';
import { formatWhen } from './usage';
import { agentNote, buildView, categoryOf } from './transcript-view';
import { clickedLink, renderMarkdown } from './markdown';
import { MarkdownDirective } from './markdown.directive';
import { formatElapsed as clock } from './elapsed';
import { FileIconComponent } from './file-icon.component';
import { ClaudeMarkComponent } from './claude-mark.component';
import { VoicePillComponent } from './voice-pill.component';
import { BgTasks, bgEnds } from './bg-tasks';
import { RestartLineComponent } from './restart-line.component';
import { RestartWait, restartLabel } from './restart-wait';
import { BRIEF_PROMPT } from './handoff';
import { BRAND_ICONS } from './brand-icons';
import { Findable, NO_MATCH } from './find';
import { VoiceService } from './voice.service';
import { isVoiceHotkey, joinVoiceText, spliceDraft } from './voice';


/** How long one spinner verb stays up. */
const VERB_MS = 4000;
const BRIEF_FAILED = "Couldn't get a brief. Try again.";
/** How often a pane waiting for Ollama looks for it. */
const OLLAMA_LOOK_MS = 3000;
const OLLAMA_DOWNLOAD = 'https://ollama.com/download';
const errText = (e: unknown): string => (e instanceof Error ? e.message : String(e));
/** The composer grows to this height, then scrolls. */
const MAX_INPUT_PX = 200;

/** Unsent drafts per Claude tab, so switching tabs keeps what you typed. */
@Injectable({ providedIn: 'root' })
export class ChatDrafts {
  private readonly drafts = new Map<string, string>();
  private readonly attached = new Map<string, string[]>();
  private readonly watchers = new Map<string, (text: string, files: string[]) => void>();
  private readonly revSig = signal(0);
  /** Goes up with each change, for a box to show what someone else put in it. */
  readonly rev = this.revSig.asReadonly();
  /** Tell `fn` about each change to this one, to keep it across a relaunch. */
  watch(id: string, fn: (text: string, files: string[]) => void): void {
    this.watchers.set(id, fn);
  }
  private changed(id: string): void {
    this.revSig.update((n) => n + 1);
    this.watchers.get(id)?.(this.get(id), this.files(id));
  }
  files(id: string): string[] {
    return this.attached.get(id) ?? [];
  }
  setFiles(id: string, files: string[]): void {
    if (files.length) this.attached.set(id, files);
    else this.attached.delete(id);
    this.changed(id);
  }
  get(id: string): string {
    return this.drafts.get(id) ?? '';
  }
  set(id: string, text: string): void {
    if (text) this.drafts.set(id, text);
    else this.drafts.delete(id);
    this.changed(id);
  }
}

/** The last message of the conversation (a subagent's brief is not one). */
const lastPrompt = (blocks: ChatBlock[]): number => blocks.map((b) => b.kind === 'prompt' && !b.parent).lastIndexOf(true);

const replyParts = (blocks: ChatBlock[]): string[] =>
  blocks.slice(lastPrompt(blocks) + 1).flatMap((b) => (b.kind === 'text' && !b.parent && b.text.trim() ? [b.text.trim()] : []));

/** What Claude itself has written since the last message. */
export function latestReply(blocks: ChatBlock[]): string {
  return replyParts(blocks).join('\n\n');
}

const foldOf = (blocks: ChatBlock[]) => {
  const parts = replyParts(blocks);
  return { at: lastPrompt(blocks), parts: parts.length, length: parts.join('').length };
};

/** What Claude is doing right now, from the tool call it is waiting on. */
function activity(blocks: ChatBlock[]): string {
  const last = blocks.filter((b) => !b.parent).at(-1);
  if (last?.kind !== 'tool_use') return 'Working';
  switch (categoryOf(last.name)) {
    case 'read':
      return `Reading ${last.arg.split('/').filter(Boolean).pop() ?? 'a file'}`;
    case 'search':
      return 'Searching';
    case 'shell':
      return 'Running a command';
    default:
      return 'Working';
  }
}

/**
 * hmux's own "Claude" tab (ACP): the conversation, drawn with the same blocks
 * as the subagent view, a permission card when Claude asks, and a composer.
 * Enter sends, Shift+Enter adds a line, Esc stops a running turn.
 */
/** The tab's agent can't take a prompt until the user does something. */
function cannotRun(type: AcpTabState['type']): boolean {
  return type === 'crashed' || type === 'not_logged_in' || type.endsWith('_not_installed');
}

@Component({
  selector: 'hmx-chat-pane',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '[attr.data-layout]': "dock() ? 'dock' : null", '(window:focus)': 'checkHarnessLogin()', '(keydown)': 'onPaneKey($event)' },
  imports: [RestartLineComponent, AgentIconComponent, ClaudeMarkComponent, FileIconComponent, MarkdownDirective, NgTemplateOutlet, VoicePillComponent, TranscriptBlocksComponent, CommandMenuComponent, ChatFooterComponent, TasksToggleComponent, QuestionCardComponent, SubagentNamesComponent, MateIconComponent, PartyComponent, SubagentCardsComponent, SubagentPeekComponent, BoardConfirmCardComponent, RuleSuggestionsComponent, NeedsYouComponent],
  template: `
    <ng-template #ask>
      @if (permission(); as p) {
        <div class="permission" role="group" aria-label="Permission request">
          <div class="p-head">
            <span class="p-dot" aria-hidden="true"></span>
            <span class="p-text">Allow {{ who() }} to <b>{{ p.title }}</b>?</span>
          </div>
          <div class="p-actions">
            @for (o of p.options; track o.id; let i = $index) {
              <button type="button" [class.primary]="i === 0" [class.secondary]="i !== 0" [class.reject]="isReject(o)" (click)="answer(p.request_id, o)">{{ o.label }}</button>
            }
          </div>
        </div>
      }
    </ng-template>
    @if (hasTeammates()) {
      <hmx-tasks-toggle [agentId]="agent().id" />
    }
    @if (agent().parentId) {
      <div class="sub-head">@if (agent().teammate) { <hmx-mate-icon [job]="mateJob()" [look]="mateLook()" style="vertical-align: middle; margin-right: 6px" /> }From {{ leadName() ?? 'Claude' }} · {{ agent().name }}</div>
    }
    <!-- Styled inline: this component's CSS is at its size budget. -->
    <div class="view" style="position: relative; flex: 1; min-height: 0; display: flex; flex-direction: column" [style.display]="chatShown() ? 'flex' : 'none'">
    <div #scroller class="body" [attr.inert]="peeked() ? '' : null" tabindex="-1" aria-label="Conversation" aria-live="off" (scroll)="onScroll()" (wheel)="onWheel($event)">
      @if (items().length === 0 && !pending().length) {
        @if (resuming()) {
          <div class="loading" role="status">Loading conversation…</div>
        } @else if (unloaded()) {
          <div class="loading">Not loaded <button type="button" class="secondary" style="margin-left: 8px" [disabled]="loading()" (click)="load()">Load conversation</button>@if (loadError(); as why) { <div role="status">{{ why }}</div> }</div>
        } @else if (loaded()) {
          <div class="welcome">
            @if (harness(); as h) {
              <svg class="logo harness" [class]="'ic-' + h.id" width="26" height="26" viewBox="0 0 24 24" aria-hidden="true"><path [attr.d]="h.id === 'local' ? localIcon() : h.icon" fill="currentColor" fill-rule="evenodd"/></svg>
            } @else {
              <svg class="logo claude" width="26" height="26" viewBox="0 0 24 24" aria-hidden="true"><path [attr.d]="logo" fill="currentColor"/></svg>
            }
            <h2>{{ who() }}</h2>
            <p>{{ harness()?.welcome ?? 'Ask Claude to work in this workspace. It asks before it runs a tool or changes a file.' }}</p>
          </div>
        }
      } @else {
        <hmx-transcript-blocks [items]="items()" [agents]="mates()" [running]="busy()" [bg]="bgList()" [now]="bgTasks.now()" (bgOpen)="openBg($event)" (bgStop)="stopBg($event)" />
      }
      @for (p of pending(); track $index) {
        <div class="pending mono" aria-label="Sending">{{ p.shown }}</div>
      }
      @if (!dock()) { <ng-container [ngTemplateOutlet]="ask" /> }
    </div>
    @if (peeked(); as s) {
      <hmx-subagent-peek [agentId]="s.id" [name]="s.name" [running]="s.state === 'working' || s.state === 'needs_you'" />
    }
    </div>
    @if (notice(); as n) {
      <div class="notice" role="status" [attr.data-kind]="n.kind">
        <div class="n-main">
          @if (n.title) {
            <span class="n-title">{{ n.title }}</span>
          }
          <span class="n-text">{{ n.text }}</span>
          @if (n.detail) {
            <details class="n-detail">
              <summary>Details</summary>
              <pre>{{ n.detail }}</pre>
            </details>
          }
        </div>
        @if (n.kind === 'login') {
          <button type="button" class="secondary" [disabled]="acting() === 'login'" (click)="login.emit()">Log in</button>
        } @else if (n.kind === 'ollama') {
          <button type="button" class="secondary" (click)="openOllama()">Open Ollama</button>
        } @else if (n.kind === 'no-ollama') {
          <button type="button" class="secondary" (click)="getOllama()">Get Ollama</button>
        } @else if (n.kind === 'model') {
          <button type="button" class="secondary" (click)="openPicker('model')">Choose a model</button>
        } @else if (n.kind === 'install' && harness()?.id === 'local') {
          <button type="button" class="secondary" (click)="agentSettings.emit()">Open Settings</button>
        } @else if (n.kind === 'crashed') {
          <button type="button" class="secondary restart" (click)="restart()">Restart</button>
        }
      </div>
    }
    @if (!readOnly()) {
    <div class="composer" [class.wide]="expanded()">
      @if (dock()) {
        @if (reply(); as html) { <div class="hmx-reply md" role="region" aria-label="Claude’s latest reply" tabindex="0" [hmxMarkdown]="html" (click)="onLink($event)"></div> }
        @if (line(); as l) {
          <div class="hmx-dockline">
            @if (l.text) {
              <span class="dot" [attr.data-kind]="l.kind"></span>
              <span class="t" role="status">{{ l.text }}</span>
              @if (l.time) { <span class="mono">{{ l.time }}</span> }
            } @else { <span class="t"></span> }
            @if (hasChat()) { <button type="button" class="hmx-tb" [attr.aria-expanded]="chatShown()" (click)="toggleChat()">{{ chatShown() ? 'Hide chat' : 'Show chat' }}</button> }
            @if (stoppable()) { <button type="button" class="hmx-tb" (click)="cancel()">Stop</button> }
          </div>
        }
        <ng-container [ngTemplateOutlet]="ask" />
      }
      @if (menuShown() && !viewing()) {
        <div class="slash">
          <hmx-command-menu #menu [sections]="slashSections()" ariaLabel="Commands" listId="hmx-slash-list" (picked)="onPick($event)" (closed)="slashDismissed.set(true)" />
        </div>
      }
      @if (atShown() && !viewing()) {
        <div class="slash at">
          <hmx-command-menu #atMenu [sections]="atSections()" [hints]="atHints" [empty]="atSections().length ? '' : 'Nothing matches “' + (atFor() ?? '') + '”'" ariaLabel="Agents, folders and files" listId="hmx-at-list" (picked)="pickAt($event)" />
        </div>
      }
      @if (subNames().length) {
        <hmx-subagent-cards [names]="subNames()" />
      }
      @for (c of confirms(); track c.id) {
        <hmx-board-confirm-card [confirm]="c" [error]="confirmErrors()[c.id] ?? null" (decide)="decideConfirm(c.id, $event)" />
      }
      <hmx-rule-suggestions [agentId]="agent().id" />
      @if (ticketAsk(); as a) {
        <hmx-needs-you class="ticket-ask" [question]="a.question" [mustAsk]="a.mustAsk ?? null" [detail]="a.detail" [file]="a.file" [approval]="a.approval" [options]="a.options ?? []" [source]="a" [busy]="askBusy()" [error]="askError()"
          (answer)="answerTicketAsk(a, $event)" (open)="openAskFile(a)" />
      }
      @if (!dock() && question(); as qc) {
        <hmx-question-card [card]="qc" (answer)="answerQuestion(qc.request_id, $event)" (skip)="skipQuestion(qc.request_id)" />
      }
      @if (handoff() === 'review') {
        <div class="handoff" role="group" aria-label="Handoff brief">
          <div class="h-title">Brief for the new session</div>
          <textarea class="h-text" rows="10" aria-label="Brief" [value]="brief()" (input)="brief.set($any($event.target).value)"></textarea>
          <div class="h-actions">
            <button type="button" class="primary h-start" [disabled]="!brief().trim()" (click)="confirmHandoff()">Start new session</button>
            <button type="button" class="secondary h-cancel" (click)="cancelHandoff()">Cancel</button>
          </div>
        </div>
      }
      <!-- The message box goes to the lead, so it is hidden (not removed: it keeps its draft and size) while a subagent's work is kept on screen. -->
      @if (viewing(); as s) {
        <div class="hmx-viewing" role="group" [attr.aria-label]="'Viewing ' + s.name + ', read-only'">
          <span class="v-dot" [attr.data-state]="s.state" aria-hidden="true"></span>
          <span class="v-name">{{ s.name }}</span>
          <span class="v-note">Read-only</span>
          @if (s.state === 'working' || s.state === 'needs_you') {
            <button type="button" class="secondary v-stop" [attr.aria-label]="'Stop ' + s.name" (click)="stopSub(s.id)">Stop</button>
          }
          <button #back type="button" class="secondary v-back" title="Back to the chat (Esc)" (click)="unpin()">Back to chat</button>
        </div>
      }
      @if (restartWait.waits(agent().id)) {
        <hmx-restart-line [label]="restartText()" (now)="restartNow()" (cancelled)="cancelRestart()" />
      }
      <div class="box hmx-msgbox" [style.display]="viewing() ? 'none' : null" [class.joined]="queue().length > 0" [class.busy]="busy()" [class.dropping]="dropping()" [class.expanded]="expanded()">
        @if (dock() && question(); as qc) {
          <hmx-question-card [joined]="true" [card]="qc" (answer)="answerQuestion(qc.request_id, $event)" (skip)="skipQuestion(qc.request_id)" />
        }
        @if (queue().length) {
          <div class="queue" [class.open]="queueOpen()">
            @if (queue().length > 1) {
              <div class="q-head">
                <button type="button" class="q-toggle" [attr.aria-expanded]="queueOpen()" (click)="queueOpen.set(!queueOpen())">
                  <svg class="q-chev" width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M2.5 3.75 5 6.25l2.5-2.5" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>
                  <span class="q-count">{{ queue().length }} queued</span>
                </button>
                <button type="button" class="q-btn q-clear" (click)="clearQueue()">Clear all</button>
              </div>
            }
            @if (queueOpen() || queue().length === 1) {
              <div class="q-list" role="list" aria-label="Queued messages">
                @for (m of queue(); track m.id; let first = $first) {
                  <div class="q-item" role="listitem" [class.next]="first" [attr.title]="m.sent ? 'Claude reads it at its next step' : null">
                    <svg class="q-clock" width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><circle cx="6" cy="6" r="4.6" fill="none" stroke="currentColor" stroke-width="1.1"/><path d="M6 3.6V6l1.6 1" fill="none" stroke="currentColor" stroke-width="1.1" stroke-linecap="round" stroke-linejoin="round"/></svg>
                    @if (editingId() === m.id) {
                      <textarea #qField class="q-field" rows="1" aria-label="Edit queued message" [value]="editText()" [style.height.px]="editHeight()"
                        (input)="onEditInput($any($event.target))" (keydown)="onEditKey($event)" (blur)="saveEdit()"></textarea>
                    } @else {
                    <span class="q-text" [title]="queuedText(m)">{{ queuedText(m) }}</span>
                    @if (m.why) {
                      <span class="q-why" [title]="m.why">{{ m.why }}</span>
                    }
                    <span class="q-actions">
                      @if (!agent().runOn || m.text.trim() !== '/clear') {
                        <button type="button" class="q-icon q-now" aria-label="Send now" title="Interrupt Claude and send this now" (click)="sendNow(m)">
                          <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M6 9.75v-7.5M2.75 5.25 6 2l3.25 3.25" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/></svg>
                        </button>
                      }
                      @if (!m.sent) {
                        <button type="button" class="q-icon q-edit" aria-label="Edit queued message" title="Edit" (click)="editQueued(m)">
                          <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M7.6 2.1 9.9 4.4 4.3 10H2v-2.3zM6.6 3.1l2.3 2.3" fill="none" stroke="currentColor" stroke-width="1.1" stroke-linejoin="round"/></svg>
                        </button>
                        <button type="button" class="q-icon q-remove" aria-label="Remove queued message" title="Remove" (click)="removeQueued(m)">
                          <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3 3 9" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/></svg>
                        </button>
                      }
                    </span>
                    }
                  </div>
                }
              </div>
            }
          </div>
        }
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
          [attr.aria-label]="'Message ' + who()"
          [attr.placeholder]="peeked() ? 'Message lead…' : (dock() ? (typedKey() ? 'Or type your own answer' : (placeholder() ?? 'Message ' + who())) : (placeholder() ?? 'Message ' + who() + '…'))"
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
          <hmx-voice-pill [agentId]="agent().id" />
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
          <button type="button" class="stop" title="Stop (Esc)" aria-label="Stop" (click)="cancel()">
            <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><rect x="1" y="1" width="8" height="8" rx="1.5" fill="currentColor"/></svg>
          </button>
        } @else {
          <button type="button" class="send" [title]="busy() ? 'Queue (Enter): Claude reads it at its next step' : 'Send (Enter)'" [attr.aria-label]="busy() ? 'Queue message' : 'Send'" [disabled]="!canSend()" (click)="send()">
            <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M6 10V2M2.5 5.5 6 2l3.5 3.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>
          </button>
        }
        </div>
        </div>
      </div>
      @if (!embedded()) {
      <hmx-chat-footer [style.display]="viewing() ? 'none' : null" [agent]="agent()" [config]="config()" [busy]="busy()" [starting]="state().type === 'starting'" (failed)="actionNote.set($event)" [canCompact]="canCompact()" (compact)="compact()" (handoff)="startHandoff()" />
      <div #foot class="foot mono">
        @if (pinned()) {
          <button type="button" class="f-status" title="Back to the chat" (click)="unpin()">{{ footStatus() || 'Back to chat' }}</button>
        } @else {
          <span class="f-status" [class.live]="busy()">{{ footStatus() }}</span>
        }
        @if (party().length) {
          <hmx-party [members]="party()" [line]="foot" [watch]="footStatus() + footHint() + subNames().length" (opened)="subs.openMate($event)" (crowded)="noHint.set($event)" />
        }
        @if (subNames().length) {
          <hmx-subagent-names [names]="subNames()" [shown]="pinned()" (peek)="hovered.set($event)" (pin)="pin($event)" (stop)="stopSub($event)" />
        }
        <!-- Unseen, not gone: the party measures it to know when it fits again. -->
        <span class="f-hint" [style]="noHint() && party().length ? 'position: absolute; right: 0; visibility: hidden; white-space: nowrap' : null">{{ footHint() }}</span>
      </div>
      }
    </div>
    }
  `,
  styles: `
    /* A size container, so the expanded message box can take at most half of this pane (cqh), not of the window. */
    :host { display: flex; flex-direction: column; flex: 1; min-width: 0; min-height: 0; background: var(--pane-bg); position: relative; container-type: size; }
    .sub-head { flex: none; padding: 8px 56px 0 0; text-align: center; color: var(--text-3); font-size: 11.5px; }
    /* The tab body already insets 24px left / 20px right, like a terminal. */
    .body { flex: 1; min-height: 0; overflow-y: auto; padding: 6px 0 28px; outline: none; display: flex; flex-direction: column; }
    /* One centred column, nearly the full width like Claude Code; capped only on very wide windows. */
    .body { align-items: center; }
    hmx-transcript-blocks, .welcome, .pending, .permission, .notice, .composer { width: 100%; max-width: min(100%, 1600px); box-sizing: border-box; }
    .notice, .composer { margin-left: auto; margin-right: auto; }
    hmx-transcript-blocks { font-size: calc(12.5px * var(--text-scale, 1)); line-height: 1.5; }
    /* Empty conversation */
    .welcome {
      flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 8px;
      padding: 24px; text-align: center; user-select: none; -webkit-user-select: none; animation: fade-in 160ms var(--ease);
    }
    .logo { color: var(--brand-claude); margin-bottom: 4px; }
    .logo.harness { color: var(--text-2); }
    .welcome h2 { margin: 0; display: inline-flex; align-items: center; gap: 8px; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .welcome p { margin: 0; max-width: 340px; color: var(--text-2); text-wrap: pretty; }
    .loading { padding: 14px 0; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    /* A message sent while Claude starts: shown dimmed until Claude has it. */
    .pending {
      margin: 4px 0 10px; padding: 8px 12px; border-radius: 6px; background: var(--wash-5);
      color: var(--text-2); font-size: calc(12.5px * var(--text-scale, 1)); white-space: pre-wrap; overflow-wrap: anywhere; opacity: 0.7;
    }
    /* The permission card's rules live in styles.css (this component's style budget is full). */
    /* Notices above the composer: not logged in, not installed, stopped. */
    .notice {
      flex: none; display: flex; align-items: center; gap: 12px; margin-bottom: 8px; padding: 10px 8px 10px 14px;
      border-radius: 10px; background: var(--surface); border: 1px solid var(--border); animation: fade-in 160ms var(--ease);
    }
    .notice[data-kind='crashed'], .notice[data-kind='failed'] { border-color: var(--danger-line); }
    .n-main { flex: 1; min-width: 0; display: flex; flex-wrap: wrap; align-items: baseline; column-gap: 6px; }
    .n-title { font-weight: 600; color: var(--text); }
    .n-text { color: var(--text-2); }
    .n-detail { flex-basis: 100%; margin-top: 6px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .n-detail summary { cursor: default; }
    .n-detail pre { margin: 6px 0 0; max-height: 140px; overflow: auto; white-space: pre-wrap; overflow-wrap: anywhere; font-family: var(--font-mono); font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-2); }
    .handoff { flex: none; display: flex; flex-direction: column; gap: 8px; margin: 0 auto 8px; width: 100%; box-sizing: border-box; padding: 12px 14px; border-radius: 10px; background: var(--surface); border: 1px solid var(--border); }
    .h-title { font-weight: 600; color: var(--text); }
    .h-text { width: 100%; box-sizing: border-box; resize: vertical; padding: 8px; border: 1px solid var(--border); border-radius: 8px; background: transparent; color: var(--text); font-family: var(--font-mono); font-size: calc(12px * var(--text-scale, 1)); }
    .h-actions { display: flex; gap: 8px; }
    /* Composer */
    .ticket-ask { margin-bottom: 12px; padding: 0 2px; max-height: 65vh; overflow-y: auto; }
    .composer { flex: none; position: relative; }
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
    /* Messages waiting for the turn to end: dimmed rows at the top of the message box, over a hairline. */
    .queue {
      margin: -8px -8px 2px -14px; border-bottom: 1px solid var(--hairline);
      font-size: calc(12.5px * var(--text-scale, 1)); animation: fade-in 120ms var(--ease);
    }
    .q-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; min-height: 26px; padding: 2px 6px 0 10px; }
    .q-toggle {
      display: inline-flex; align-items: center; gap: 6px; padding: 2px 4px; border: 0; border-radius: 5px; background: transparent;
      color: var(--text-3); font: inherit; font-size: calc(11.5px * var(--text-scale, 1)); cursor: default;
    }
    .q-toggle:hover { color: var(--text); }
    .q-chev { transition: transform 120ms var(--ease); transform: rotate(-90deg); }
    .queue.open .q-chev { transform: none; }
    .q-btn {
      min-height: 22px; padding: 0 8px; border: 0; border-radius: 6px; background: transparent;
      color: var(--text-3); font: inherit; font-size: calc(11.5px * var(--text-scale, 1)); cursor: default;
    }
    .q-btn:hover { background: var(--hover); color: var(--text); }
    .q-list { display: flex; flex-direction: column; padding: 2px 0; max-height: 168px; overflow-y: auto; }
    .q-item { display: flex; align-items: center; gap: 8px; min-height: 30px; padding: 0 6px 0 14px; color: var(--text-3); }
    .q-clock { flex: none; }
    .q-item:has(.q-field) { align-items: flex-start; padding-top: 5px; padding-bottom: 5px; }
    .q-item:has(.q-field) .q-clock { margin-top: 4px; }
    .q-field {
      flex: 1; min-width: 0; min-height: 0; max-height: 160px; margin: 0; padding: 0; border: 0; outline: 0; resize: none; overflow: hidden; background: transparent;
      color: var(--text); font: inherit; line-height: calc(20px * var(--text-scale, 1));
    }
    .q-text { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .q-item:hover .q-text { color: var(--text-2); }
    /* Actions show on hover or keyboard focus only. */
    .q-actions { flex: none; display: inline-flex; align-items: center; gap: 2px; opacity: 0; transition: opacity 120ms var(--ease); }
    .q-item:hover .q-actions, .q-item:focus-within .q-actions { opacity: 1; }
    .q-icon {
      width: 22px; height: 22px; display: inline-flex; align-items: center; justify-content: center; padding: 0; border: 0; border-radius: 5px;
      background: transparent; color: var(--text-3); cursor: default;
    }
    .q-icon:hover { background: var(--hover-strong); color: var(--text); }
    .q-icon:focus-visible, .q-btn:focus-visible, .q-toggle:focus-visible { outline: 2px solid var(--accent); outline-offset: -1px; }
    .foot { display: flex; align-items: center; gap: 12px; min-height: 26px; padding: 0 2px; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); user-select: none; -webkit-user-select: none; }
    .f-status { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-variant-numeric: tabular-nums; }
    .f-status:empty { display: none; }
    .f-status.live { color: var(--text-2); }
    .f-hint { margin-left: auto; flex: none; }
    button { font: inherit; cursor: default; }
    /* The buttons' rules (.primary, .secondary) live in styles.css: subagent cards use them too. */
    .send:focus-visible, .stop:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    @keyframes fade-in { from { opacity: 0; } to { opacity: 1; } }
    @media (prefers-reduced-motion: reduce) { .welcome, .permission, .notice { animation: none; } }
  `,
})
export class ChatPaneComponent implements OnInit, Findable {
  readonly agent = input.required<AgentDto>();
  /** For a subagent tab: the name of the Claude tab that started it. */
  readonly leadName = input<string | null>(null);
  /** The lead has at least one teammate: show the team's task list. */
  readonly hasTeammates = input(false);
  /** Whether this pane is the one being viewed (only the focused cell of a split group). */
  readonly active = input(true);
  /** Show the conversation only: no composer (a ticket's finished planning chat). */
  readonly readOnly = input(false);
  /**
   * Shown inside a ticket (its planning chat): hmux's opening brief is hidden,
   * and so is the model / mode / context footer.
   */
  readonly embedded = input(false);
  /** The one in Overview. It acts as in its workspace; Overview reports which agent is being looked at. */
  readonly peek = input(false);
  /** Composer placeholder; null keeps "Message <who>…". */
  readonly placeholder = input<string | null>(null);
  /** `dock`: under a ticket. The conversation is folded away; the latest reply, one line and the box remain. */
  readonly layout = input<'pane' | 'dock'>('pane');
  /** The dock's line while Claude is idle ("Plan ready"). */
  readonly readyLine = input('');
  /** The owner is editing the ticket: fold the reply they have read, until a new one. */
  readonly foldReply = input(false);
  /** A message or an answer is about to go to Claude. */
  readonly sent = output<void>();
  /** Whether the box holds something unsent. */
  readonly draftChange = output<boolean>();
  /** The tab isn't logged in and the user asked to log in. */
  readonly login = output<void>();
  /** Open Settings › Agents (a Local tab that needs OpenCode). */
  readonly agentSettings = output<void>();

  protected readonly logo = BRAND_ICONS.claude.path;
  protected readonly state = signal<AcpTabState>({ type: 'not_started' });
  protected readonly blocks = signal<ChatBlock[]>([]);
  protected readonly loaded = signal(false);
  /** A stored conversation is being loaded (the tab was opened after a relaunch). */
  protected readonly resuming = signal(false);
  /** Its stored conversation could not be loaded: say why, and offer to try again. */
  protected readonly unloaded = computed(() => this.state().type === 'not_started' && this.loadError() !== null);
  protected readonly loading = signal(false);
  protected readonly loadError = signal<string | null>(null);
  private readonly overview = inject(OverviewViewService);
  /** Overview lies over this pane: files and picked subagents are for the panel's. */
  private readonly beneath = computed(() => this.overview.visible() && !this.peek());
  protected readonly draft = signal('');
  protected readonly now = signal(Date.now());
  /** Files are being dragged over the window. */
  protected readonly dropping = signal(false);
  /** The message box is a tall editor (long prompts). */
  protected readonly expanded = signal(false);

  /** Shell commands Claude left running in the background (rows in the chat). */
  protected readonly bgTasks = inject(BgTasks);
  protected readonly restartWait = inject(RestartWait);
  protected readonly restartText = computed(() => restartLabel(this.who(), this.busy(), this.bgTasks.running(this.agent().id)));
  protected readonly bgList = computed(() => this.bgTasks.tasks(this.agent().id));
  /** The workspace's agents: messages between them show their icons. */
  protected readonly mates = computed(() => this.store.workspaceOf(this.agent().id)?.agents ?? []);
  protected readonly items = computed(() => {
    const blocks = this.blocks();
    // The first prompt of an embedded chat is hmux's brief, not the owner's words.
    const i = this.embedded() ? blocks.findIndex((b) => b.kind === 'prompt') : -1;
    const shown = i < 0 ? blocks : blocks.map((b, j) => (j === i ? ({ kind: 'note', text: '' } as ChatBlock) : b));
    const team = this.mates().filter((a) => a.parentId === this.agent().id && a.teammate);
    return buildView(shown, bgEnds(this.bgList()), team);
  });
  /** Text just sent, until it shows up as a prompt block (or the send fails). */
  protected readonly pending = signal<Sending[]>([]);
  protected readonly busy = computed(() => ['starting', 'running', 'permission', 'question'].includes(this.state().type));
  /** Files attached to the next message (absolute paths). */
  protected readonly files = signal<string[]>([]);
  /** Thumbnails (data: URLs) of attached images, by path. */
  protected readonly previews = signal<Record<string, string>>({});
  protected readonly hasDraft = computed(() => this.draft().trim().length > 0 || this.files().length > 0);
  /** Mid-turn messages: waiting for Claude to take them in (`sent`), or for the turn to end. */
  protected readonly canSend = computed(() => this.hasDraft());
  /** Messages waiting for the turn to end, oldest first. */
  protected readonly queue = signal<AcpQueued[]>([]);
  protected readonly queueOpen = signal(true);
  /** A turn that Stop / Esc can end (not while the adapter is still starting). */
  protected readonly stoppable = computed(() => ['running', 'permission', 'question'].includes(this.state().type));
  protected readonly subs = inject(SubagentNames);
  /** This Claude tab's subagents, as names in the bottom line. */
  protected readonly subNames = computed(() => (this.agent().parentId ? [] : this.subs.names(this.agent().id)));
  /** This Claude tab's teammates, under the message box. */
  protected readonly party = computed(() => (this.agent().parentId ? [] : this.subs.party(this.agent().id)));
  protected readonly noHint = signal(false);
  protected readonly mateJob = computed(() => jobOf(this.agent()));
  protected readonly mateLook = computed(() => lookOf(this.agent()));
  protected readonly permission = computed(() => {
    const s = this.state();
    return s.type === 'permission' ? s : null;
  });
  protected readonly question = computed(() => {
    const s = this.state();
    return s.type === 'question' ? s : null;
  });
  /** The subagent under the pointer (or focus), and the one a click keeps on screen. */
  protected readonly hovered = signal<string | null>(null);
  protected readonly pinned = signal<string | null>(null);
  /** Whose work covers the chat; never while Claude's own permission card waits there. */
  protected readonly peeked = computed(() => {
    if (this.permission()) return null;
    const names = this.subNames();
    return names.find((s) => s.id === this.hovered()) ?? names.find((s) => s.id === this.pinned()) ?? null;
  });
  /** The one kept on screen by a click: a read-only line stands in for the message box. */
  protected readonly viewing = computed(() => (this.pinned() ? this.peeked() : null));
  protected readonly dock = computed(() => this.layout() === 'dock');
  private readonly chatOpen = signal(false);
  protected readonly chatShown = computed(() => !this.dock() || this.chatOpen() || this.peeked() !== null);
  /** There is more than hmux's own brief to show. */
  protected readonly hasChat = computed(() => this.items().some((i) => i.type !== 'orphan_result'));
  /** The reply the owner folded away by editing the ticket: its message, and how much of it there was. */
  private readonly folded = signal<{ at: number; parts: number; length: number } | null>(null);
  /** Claude has said more since: a new paragraph, or the rest of one once the turn is over. */
  private readonly foldHolds = computed(() => {
    const was = this.folded();
    if (!was) return false;
    const now = foldOf(this.blocks());
    return now.at === was.at && now.parts === was.parts && (this.state().type === 'running' || now.length === was.length);
  });
  protected readonly reply = computed(() => {
    if (this.chatShown() || this.foldHolds()) return '';
    const text = latestReply(this.blocks());
    return text && renderMarkdown(text);
  });
  /** The field a typed answer fills, when Claude's question takes one. */
  protected readonly typedKey = computed(() => {
    const q = this.question();
    return q && typedAnswerKey(q);
  });
  protected readonly line = computed<{ kind: 'run' | 'ask' | 'ready'; text: string; time: string } | null>(() => {
    const type = this.state().type;
    if (this.question() || this.permission() || this.confirms().length || this.ticketAsk()) return { kind: 'ask', text: `${this.who()} has a question`, time: '' };
    if (type === 'starting') return { kind: 'run', text: `Starting ${this.who()}`, time: '' };
    if (type === 'running') {
      const since = this.agent().status === 'running' ? this.agent().statusChangedMs : null;
      return { kind: 'run', text: activity(this.blocks()), time: since ? clock(this.now() - since) : '' };
    }
    return this.readyLine() || this.hasChat() ? { kind: 'ready', text: this.readyLine(), time: '' } : null;
  });
  private readonly back = viewChild<ElementRef<HTMLElement>>('back');
  protected readonly adapterCommands = signal<AcpCommand[]>([]);
  /** The adapter's session config options (model, effort). */
  protected readonly config = signal<AcpConfigOption[]>([]);
  protected readonly auth = signal<AuthStatus | null>(null);
  protected readonly slashDismissed = signal(false);
  private readonly caret = signal(0);
  /** Progress or failure of the last menu action (login, logout, reload). */
  protected readonly actionNote = signal<string | null>(null);
  /** Handoff from the context pill: asking for a brief, then the user reviewing it. */
  protected readonly handoff = signal<'idle' | 'writing' | 'review'>('idle');
  protected readonly brief = signal('');
  /** The brief turn has started (a stale ready state before it doesn't count). */
  private briefTurnSeen = false;
  /** An action is in flight (its note is progress, not a failure). */
  protected readonly acting = signal<ClaudeActionId | null>(null);
  /** The text after `/` up to the caret, while the caret is in the first word of a draft that starts with `/`. */
  protected readonly slashQuery = computed<string | null>(() => {
    const d = this.draft();
    if (!d.startsWith('/')) return null;
    const caret = Math.min(this.caret(), d.length);
    const end = d.search(/\s/);
    if (caret < 1 || (end !== -1 && caret > end)) return null;
    return d.slice(1, caret);
  });
  protected readonly menuShown = computed(() => this.slashQuery() !== null && !this.slashDismissed() && this.slashSections().length > 0);
  /** A Codex or Grok tab: no Claude account actions, slash commands or subagent controls. */
  protected readonly harness = computed(() => harnessOf(this.agent()));
  protected readonly who = computed(() => this.harness()?.label ?? 'Claude');
  protected readonly localIcon = computed(() => modelMark(this.agent().acpModel).icon);
  /** Whether `/compact` means something to the tab's agent. */
  protected readonly canCompact = computed(() => !this.harness() || this.adapterCommands().some((c) => c.name === 'compact'));
  protected readonly slashSections = computed(() => {
    if (this.harness()) return [];
    // hmux doesn't send `/clear` to a Claude on another Mac.
    const commands = this.adapterCommands().filter((c) => !this.agent().runOn || c.name !== 'clear');
    const sections = lockAccountRows(slashMenu(this.slashQuery() ?? '', this.auth(), commands), this.acting() !== null);
    return this.elsewhere() ? lockSignIn(sections) : sections;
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
  private readonly store = inject(WorkspaceStore);
  /** What agents did last: asked for only while the `@` list is open. */
  private readonly calls = signal<ServerCalls | null>(null);
  private readonly footer = viewChild(ChatFooterComponent);
  /** Why a Local tab's last message wasn't sent, when there is something to do about it. */
  private readonly localStop = signal<(Notice & { kind: 'no-ollama' | 'ollama' | 'model' }) | null>(null);
  private readonly claudeHere = inject(ClaudeHere);
  /** The other Mac this tab's Claude runs on: its account is not ours to sign in. */
  private readonly elsewhere = computed(() => this.claudeHere.elsewhere(this.agent()));
  /** Why Claude isn't running here for this tab. The remote may still show it waiting. */
  private readonly hereNotice = computed<Notice | null>(() => {
    const failure = this.claudeHere.failures()[this.agent().id];
    const { type } = this.state();
    if (!failure || !this.claudeHere.mine(this.agent()) || ['ready', 'running', 'permission', 'question'].includes(type)) return null;
    switch (failure.reason) {
      case 'crashed': {
        // Restart is for a tab the remote calls crashed; a waiting one starts with the next message.
        const crashed = type === 'crashed';
        return { kind: crashed ? 'crashed' : 'failed', title: 'Claude stopped.', text: crashed ? 'Restart to continue this conversation.' : 'Send a message to carry on.', detail: failure.detail?.trim() || undefined };
      }
      case 'not_installed':
        return { kind: 'install', title: "Claude Code isn't installed on this Mac.", text: 'Install Claude Code, then send your message again.' };
      case 'start':
        return { kind: 'failed', title: "Claude couldn't start on this Mac.", text: 'Send a message to try again.', detail: failure.detail };
      case 'link_lost':
        // Only until the tab says more: that it waits, or needs a sign-in.
        return type !== 'starting' && type !== 'not_started' ? null : { kind: 'waiting', title: 'This Mac lost its connection to the remote.', text: 'Send a message to try again.' };
    }
  });
  protected readonly notice = computed<Notice | null>(() => {
    const here = this.hereNotice();
    if (here) return here;
    const s = this.state();
    const h = this.harness();
    const note = this.actionNote();
    // State notices (log in, install, restart) carry buttons; the action note never replaces them.
    const fallback = this.localStop() ?? (note ? { kind: 'action' as const, title: '', text: note } : null);
    switch (s.type) {
      case 'not_logged_in':
        if (h) {
          return {
            kind: 'login',
            title: `${h.label} isn't logged in.`,
            text: this.harnessLoggedIn()
              ? "You're logged in now. Send your message again."
              : `Run \`${h.login}\` (the button opens it in a Terminal tab), then send your message again.`,
          };
        }
        if (this.elsewhere()) {
          return { kind: 'action', title: `Claude isn't logged in on ${this.elsewhere()}.`, text: 'Log in there, then send your message again.' };
        }
        return {
          kind: 'login',
          title: this.agent().runOn ? "Claude isn't logged in on this Mac." : "Claude isn't logged in.",
          text: this.acting() === 'login' ? 'Finish logging in in your browser…' : 'Log in with Claude Code, then send your message again.',
        };
      case 'waiting_for_app':
        return { kind: 'waiting', title: `Waiting for ${s.name}`, text: `Claude runs on ${s.name}. Send a message to carry on once it is connected.` };
      case 'codex_not_installed':
        return { kind: 'install', ...HARNESSES.codex.missing };
      case 'grok_not_installed':
        return { kind: 'install', ...HARNESSES.grok.missing };
      case 'open_code_not_installed':
        return { kind: 'install', ...HARNESSES.local.missing };
      case 'claude_not_installed':
        return { kind: 'install', title: "Claude Code isn't installed.", text: 'The Claude tab runs on your Claude Code install and login. Install Claude Code, then try again.' };
      case 'crashed':
        return { kind: 'crashed', title: `${this.who()} stopped.`, text: 'Restart to continue this conversation.', detail: s.stderr_tail.trim() || undefined };
      default:
        return fallback;
    }
  });
  protected readonly footStatus = computed(() => {
    const s = this.state();
    switch (s.type) {
      case 'starting':
        return `Starting ${this.who()}…`;
      case 'running': {
        const reset = limitWaitMs(this.agent());
        if (reset !== null) return `Waiting for limit · resets ${formatWhen(reset, this.now())}`;
        const since = this.agent().statusChangedMs;
        const verb = VERBS[Math.floor(this.now() / VERB_MS) % VERBS.length];
        return since && this.agent().status === 'running' ? `${verb}… (${formatElapsed(this.now() - since)})` : `${verb}…`;
      }
      case 'permission':
      case 'question':
        return 'Waiting for your answer';
      default:
        return '';
    }
  });
  protected readonly footHint = computed(() => {
    if (this.viewing()) return 'esc to go back';
    const queued = !this.hasDraft() && this.queue().length > 0;
    if (this.stoppable()) return this.hasDraft() ? '⏎ queue · esc to stop' : queued ? '⌘⏎ send queued now · esc to stop' : 'esc to stop';
    if (this.busy()) return '';
    if (queued) return '⏎ send queued';
    return this.expanded() ? '⌘⏎ send · ⏎ new line' : '⏎ send · ⇧⏎ new line';
  });

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  private readonly api = inject(HmuxApi);
  private readonly board = inject(BoardService);
  private readonly confirmSvc = inject(BoardConfirmService);
  /** Claude's board actions in this tab waiting for Allow/Deny, oldest first. */
  protected readonly confirms = computed(() => this.confirmSvc.forAgent(this.agent().id)());
  private readonly askSvc = inject(AgentAskService);
  /** The ticket question this tab's agent is waiting on (a `ticket_ask`), if any. */
  protected readonly ticketAsk = computed(() => this.askSvc.forAgent(this.agent().id)());
  protected readonly askBusy = signal(false);
  /** Why answering or opening failed; tied to the ask it happened on. */
  private readonly askFailure = signal<{ ask: OpenAskDto; text: string } | null>(null);
  protected readonly askError = computed(() => {
    const f = this.askFailure();
    const a = this.ticketAsk();
    return f && a && f.ask.workspaceId === a.workspaceId && f.ask.id === a.id && f.ask.question === a.question ? f.text : '';
  });
  /** Why answering a confirm failed, by confirm id. */
  protected readonly confirmErrors = signal<Record<number, string>>({});
  private readonly drafts = inject(ChatDrafts);
  private readonly destroyRef = inject(DestroyRef);
  private readonly scroller = viewChild<ElementRef<HTMLElement>>('scroller');
  private readonly field = viewChild<ElementRef<HTMLTextAreaElement>>('field');
  private stick = true;
  private readonly chatJump = inject(ChatJump);
  private readonly transcript = viewChild(TranscriptBlocksComponent);
  readonly findState = computed(() => this.transcript()?.findState() ?? NO_MATCH);
  /** Lowest block index an event asked for while a fetch ran. */
  private pendingFrom: number | null = null;
  private fetching = false;

  private initialised = false;

  /** Dictation into the box: where this session's text sits in the draft. */
  private readonly voice = inject(VoiceService);
  private voiceAt = 0;
  private voiceLen = 0;
  private voicing = false;
  /** The user typed mid-dictation: leave their edit alone until it ends. */
  private voiceDetached = false;

  constructor() {
    this.initVoice();
    this.watchOllama();
    effect(() => this.draftChange.emit(this.hasDraft()));
    effect(() => {
      if (!this.foldReply()) return;
      untracked(() => {
        if (latestReply(this.blocks())) this.folded.set(foldOf(this.blocks()));
      });
    });
    // ⌘K Model… / Effort… / Mode… for this tab: open the picker once the palette has closed.
    const shortcuts = inject(PickerShortcuts);
    const injector = inject(Injector);
    let seenSeq = untracked(shortcuts.request)?.seq ?? 0;
    effect(() => {
      const r = shortcuts.request();
      if (!r || r.seq === seenSeq) return;
      seenSeq = r.seq;
      if (r.agentId !== untracked(this.agent).id) return;
      afterNextRender(() => this.openPicker(r.category), { injector });
    });
    // An inactive -> active flip (focus moved into this cell) reports focus again;
    // going inactive gives it up.
    let wasActive = this.active();
    effect(() => {
      const now = this.active();
      const gained = now && !wasActive;
      wasActive = now;
      const id = untracked(() => this.agent().id);
      if (gained && this.initialised) {
        if (!this.embedded()) claimPaneFocus(this.api, id);
        // Picked by keyboard: another pane of the split still has the caret, and would get what is typed.
        const cell = document.activeElement?.closest('hmx-agent-cell');
        if (cell && !cell.contains(this.host)) untracked(() => this.focus());
      }
      else if (!now && !this.peek() && !this.embedded()) releasePaneFocus(this.api, id);
    });
    // A Codex or Grok tab that isn't logged in: notice when the login happens elsewhere.
    effect(() => {
      this.state();
      untracked(() => {
        this.harnessLoggedIn.set(false);
        this.checkHarnessLogin();
      });
    });
    afterRenderEffect(() => {
      this.items();
      this.permission();
      this.question();
      this.pending();
      this.chatShown();
      const el = this.scroller()?.nativeElement;
      // A match being looked at holds the view still.
      if (el && this.stick && untracked(this.findState).index < 0) el.scrollTop = el.scrollHeight;
    });
    // "Open chat" on a stop: show the place it happened, once the chat has it.
    afterRenderEffect(() => {
      const to = this.chatJump.target();
      const transcript = this.transcript();
      const blocks = this.blocks();
      if (!to || to.agentId !== this.agent().id || !transcript || !blocks.length) return;
      this.chatJump.target.set(null);
      this.stick = false;
      // The item holding block `mark` is the last one built from the blocks up to it.
      transcript.reveal(buildView(blocks.slice(0, to.mark + 1)).length - 1);
    });
    // The keyboard follows the swap between the message box and the read-only line, unless it is elsewhere (find, another pane).
    let wasViewing = false;
    afterRenderEffect(() => {
      const now = this.viewing() !== null;
      if (now === wasViewing) return;
      wasViewing = now;
      untracked(() => {
        const box = this.field()?.nativeElement;
        // Its height can't be measured while hidden.
        if (!now) this.resize();
        const at = document.activeElement;
        const free = !at || at === document.body || at === box || (this.host.contains(at) && !at.matches('input, textarea'));
        if (this.active() && free) (now ? this.back()?.nativeElement : box)?.focus({ preventScroll: true });
      });
    });
    // A finished name stays while its work is on screen.
    effect((onCleanup) => {
      const id = this.agent().id;
      const ids = [this.hovered(), this.pinned()].filter((x): x is string => x !== null);
      this.subs.setViewed(id, ids);
      onCleanup(() => this.subs.setViewed(id, []));
    });
    // A shown subagent whose name went (removed, or cleared): back to the chat for good.
    effect(() => {
      const ids = new Set(this.subNames().map((s) => s.id));
      untracked(() => {
        if (this.pinned() && !ids.has(this.pinned()!)) this.pinned.set(null);
        if (this.hovered() && !ids.has(this.hovered()!)) this.hovered.set(null);
      });
    });
    // Picked in the sidebar's list of subagents.
    effect(() => {
      const id = this.subs.pinRequest(this.agent().id);
      if (!id || this.beneath()) return;
      untracked(() => {
        this.pinned.set(id);
        this.subs.pinTaken();
      });
    });
    // Overview's panel shares this tab's draft: take what became of it there.
    let wasBeneath = false;
    effect(() => {
      const now = this.beneath();
      const uncovered = wasBeneath && !now;
      wasBeneath = now;
      if (uncovered) untracked(() => this.readDraft());
    });
    this.watchAt();
    this.watchActions();
    // Dismissal lasts until the `/` word is gone.
    effect(() => {
      if (this.slashQuery() === null) untracked(() => this.slashDismissed.set(false));
    });
    // Fresh account line whenever the menu opens.
    effect(() => {
      if (this.menuShown()) untracked(() => this.refreshAuth());
    });
    // Tick the elapsed time while a turn runs.
    effect((onCleanup) => {
      if (!this.busy()) return;
      this.now.set(Date.now());
      const t = setInterval(() => this.now.set(Date.now()), 1000);
      onCleanup(() => clearInterval(t));
    });
  }

  protected openBg(taskId: string): void {
    this.bgTasks.open.set({ agentId: this.agent().id, taskId });
  }

  protected stopBg(taskId: string): void {
    void this.bgTasks.stop(this.agent().id, taskId).catch(() => {});
  }

  ngOnInit(): void {
    void this.bgTasks.refresh(this.agent().id);
    void this.restartWait.refresh(this.agent().id);
    const id = this.agent().id;
    // Like a terminal pane taking focus: the backend remembers this tab as its
    // workspace's last one (reopened on relaunch) and marks a Done tab viewed.
    // Only when active: an unfocused cell of a split group isn't being viewed.
    // Embedded in a ticket it lies over the panes: the app reports it (`borrowPaneFocus`).
    const remount = isRemount(id);
    if (this.active() && !this.embedded()) claimPaneFocus(this.api, id);
    // Gone (another tab, workspace or view): it is no longer being looked at.
    if (!this.peek() && !this.embedded()) this.destroyRef.onDestroy(() => releasePaneFocus(this.api, id));
    this.initialised = true;
    this.readDraft();
    const subs = [
      this.api.onAcpBlocks((e) => {
        if (e.agentId === this.agent().id) void this.fetch(e.from);
      }),
      this.api.onAcpCommands((e) => {
        if (e.agentId === this.agent().id) this.adapterCommands.set(e.commands);
      }),
      this.api.onAcpConfig((e) => {
        if (e.agentId === this.agent().id) this.config.set(e.options);
      }),
      this.api.onAcpQueue((e) => {
        if (e.agentId !== this.agent().id) return;
        this.queue.set(e.queue);
        this.arrived(e.queue.map((m) => this.shownAs(m.text, m.files)));
      }),
      this.api.onAcpNotice((e) => {
        if (e.agentId === this.agent().id) this.actionNote.set(e.message);
      }),
      this.api.onFileDrop((e) => {
        // In a split, the focused chat takes it, not each of them.
        const focused = this.peek() ? this.overview.panel() === this.agent().id && !this.overview.sim() : this.active();
        if (this.beneath() || !focused || (this.board.visible() && !this.peek())) {
          this.dropping.set(false);
          return;
        }
        this.dropping.set(e.type === 'enter' || e.type === 'over');
        if (e.type === 'drop' && e.paths.length) this.attach(e.paths);
      }),
      this.api.onAcpState((e) => {
        // A remote's event is not trusted to be in shape.
        if (e?.agentId !== this.agent().id || !e.state?.type) return;
        this.state.set(e.state);
        // The runtime holds the message in its queue until the owner sends it.
        if (e.state.type === 'waiting_for_app') this.pending.set([]);
        this.clearFailure();
        this.onHandoffState(e.state.type);
        if (e.state.type !== 'starting') this.resuming.set(false);
        // The prompt never went out (not logged in, crashed while starting): back to the composer.
        const p = this.pending();
        if (p.length && cannotRun(e.state.type)) {
          this.pending.set([]);
          if (!this.draft()) p.forEach((m) => this.giveBack(m));
        }
      }),
    ];
    // Listen first, then take the snapshot: a change in between is then
    // caught by an event instead of lost.
    void Promise.all(subs)
      .catch(() => {})
      .then(() => {
        void this.api
          .acpState(id)
          .then(async (s) => {
            this.state.set(s);
            if (s.type === 'not_started') await this.load();
          })
          .catch(() => {});
        void this.api.acpCommands(id).then((c) => this.adapterCommands.update((cur) => (cur.length ? cur : c))).catch(() => {});
        void this.api.acpConfig(id).then((c) => this.config.update((cur) => (cur.length ? cur : c))).catch(() => {});
        void this.api.acpQueue(id).then((q) => this.queue.update((cur) => (cur.length ? cur : q))).catch(() => {});
        this.refreshAuth();
        void this.fetch(0).finally(() => this.loaded.set(true));
      });
    this.destroyRef.onDestroy(() => subs.forEach((p) => void p.then((un) => un())));
    setTimeout(() => {
      // An unfocused cell of a split must not take the keyboard: that would make it the focused one.
      // Docked under a ticket, the caret may be in one of its fields: leave it there.
      const at = document.activeElement;
      const free = !this.dock() || !at || at === document.body;
      if (this.active() && free && !(remount && typingOutsidePanes())) this.field()?.nativeElement.focus({ preventScroll: true });
      this.resize();
    });
  }

  private readDraft(): void {
    const id = this.agent().id;
    this.draft.set(this.drafts.get(id));
    this.files.set(this.drafts.files(id));
    this.loadPreviews(this.files());
    const el = this.field()?.nativeElement;
    if (el) el.value = this.draft();
  }

  /** Start the agent with its stored conversation, if it has one. */
  protected async load(): Promise<void> {
    if (this.loading()) return;
    this.loading.set(true);
    try {
      if (await this.api.acpResume(this.agent().id)) this.resuming.set(true);
      this.loadError.set(null);
      if (this.ollamaAway()) this.localStop.set(null);
    } catch (e) {
      if (this.harness()?.id === 'local' && errText(e).startsWith('Ollama ')) {
        const stored = !!this.agent().stored;
        const then = stored ? 'this conversation loads' : 'you can start chatting';
        this.explainOllama(errText(e), `Open it and ${then}.`, `Install it and ${then}.`);
        // The notice has the reason; a stored chat shows as not loaded, not as new.
        this.loadError.set(stored ? '' : null);
      } else {
        this.loadError.set(`Could not load it: ${errText(e)}`);
      }
    } finally {
      this.loading.set(false);
    }
  }

  /** Fetch blocks from `from` and replace the tail from there. */
  private async fetch(from: number): Promise<void> {
    if (this.fetching) {
      this.pendingFrom = Math.min(this.pendingFrom ?? from, from);
      return;
    }
    this.fetching = true;
    try {
      const start = Math.min(from, this.blocks().length);
      const page = await this.api.acpBlocks(this.agent().id, start);
      this.blocks.update((b) => [...b.slice(0, start), ...page.blocks]);
      this.arrived(page.blocks.flatMap((b) => (b.kind === 'prompt' ? [b.text] : [])));
    } catch {
      // The next event fetches again.
    } finally {
      this.fetching = false;
      const again = this.pendingFrom;
      this.pendingFrom = null;
      if (again !== null) await this.fetch(again);
    }
  }

  private mineVoice(): boolean {
    return this.voice.phase() !== 'idle' && this.voice.ownerId() === this.agent().id;
  }

  /** Live text streams into the draft at the caret; Esc takes it back out. */
  private initVoice(): void {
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
      if (owner !== this.agent().id) return;
      if (!this.voiceDetached) this.applyVoice(text);
      this.voicing = this.voiceDetached = false;
    });
    const offCancel = this.voice.onCancel((owner) => {
      if (owner !== this.agent().id) return;
      if (!this.voiceDetached) this.applyVoice('');
      this.voicing = this.voiceDetached = false;
    });
    this.destroyRef.onDestroy(() => {
      // The panel's is never the active one, so closing it is not a switch away.
      if (this.peek() && this.mineVoice()) this.voice.stop();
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
      this.unpin(); // the words go to the message box
      const el = this.field()?.nativeElement;
      this.voiceAt = Math.min(el?.selectionStart ?? this.draft().length, this.draft().length);
      this.voiceLen = 0;
      this.voicing = true;
    }
    const r = spliceDraft(this.draft(), this.voiceAt, this.voiceLen, text);
    this.voiceLen = r.len;
    const end = this.voiceAt + r.len;
    this.draft.set(r.draft);
    this.drafts.set(this.agent().id, r.draft);
    this.caret.set(end);
    const el = this.field()?.nativeElement;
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

  protected onInput(e: Event): void {
    if (this.voicing && this.mineVoice()) {
      this.voiceDetached = true;
      this.voice.stop();
    }
    const v = (e.target as HTMLTextAreaElement).value;
    this.draft.set(v);
    this.drafts.set(this.agent().id, v);
    this.caret.set((e.target as HTMLTextAreaElement).selectionStart ?? v.length);
    this.clearFailure();
    this.resize();
  }

  /** Drop a failed action's note (not the progress note of one still running). */
  private clearFailure(): void {
    if (this.acting() === null) this.actionNote.set(null);
  }

  protected syncCaret(): void {
    const el = this.field()?.nativeElement;
    if (el) this.caret.set(el.selectionStart ?? el.value.length);
  }

  private refreshAuth(): Promise<void> {
    return this.api
      .authStatus()
      .then((a) => {
        // A new object would re-render the open menus and snap their active row to the first.
        const c = this.auth();
        const same = c && c.loggedIn === a.loggedIn && c.email === a.email && c.orgName === a.orgName && c.plan === a.plan;
        if (same) return;
        this.auth.set(a);
      })
      .catch(() => {});
  }

  protected onPick(id: string): void {
    if (id.startsWith('action:')) {
      this.setDraft('');
      void this.runAction(id.slice('action:'.length) as ClaudeActionId);
    } else if (id.startsWith('cmd:')) {
      this.setDraft(`/${id.slice('cmd:'.length)} `);
    }
    this.field()?.nativeElement.focus({ preventScroll: true });
  }

  /** Ask for the rows of the `@…` being typed; a late answer to older text is dropped. */
  private watchAt(): void {
    effect((done) => {
      const id = this.agent().id;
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
        const ws = this.store.workspaceOf(id);
        const agents = agentsFor(ws?.agents ?? [], id, query).map((a) => a.id);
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
        this.api.filesSearch(id, query).then(show, () => show(null));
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
      const calls = this.editInjector.get(ServerCalls);
      this.calls.set(calls);
      done(untracked(() => calls.watchActions()));
    });
  }

  /** The files a message goes out with: each `@agent` becomes a copy of its chat as it is now. */
  private async withCopies(files: string[]): Promise<string[]> {
    const to = this.agent().id;
    const out: string[] = [];
    for (const f of files) {
      const a = chipAgent(f);
      if (!a) out.push(f);
      else {
        out.push(
          await this.api.chatCopy(to, a.id, a.name).catch((e: unknown) => {
            if (this.agent().id === to) this.actionNote.set(`Not sent. Couldn’t read ${a.name}’s chat: ${errText(e)}`);
            throw e;
          }),
        );
      }
    }
    return out;
  }

  /** Send, with no wait unless an agent's chat has to be copied first. */
  private prompt(text: string, files: string[]): Promise<void> {
    const id = this.agent().id;
    this.claudeHere.retry(id);
    const mentions = files.flatMap((f) => chipAgent(f)?.id ?? []);
    this.localStop.set(null);
    const sent = !mentions.length ? this.api.acpPrompt(id, text, files) : this.withCopies(files).then((real) => this.api.acpPrompt(id, text, real, mentions));
    if (this.harness()?.id !== 'local') return sent;
    return sent.catch((e: unknown) => {
      if (this.agent().id === id) this.explainLocal(errText(e));
      throw e;
    });
  }

  /** Put the runtime's refusal of a Local message into words, with what to do. */
  private explainLocal(why: string): void {
    if (why.includes('Ollama isn\'t running') || why.includes('Ollama isn\'t installed')) {
      this.explainOllama(why, 'Open it, then send your message again.', 'Install it, then send your message again.');
    } else if (why.includes('is no longer in Ollama')) {
      const model = why.slice(0, why.indexOf(' is no longer'));
      this.localStop.set({ kind: 'model', title: `${model} is no longer in Ollama`, text: 'Pick another model to carry on. Local never swaps one by itself.' });
    } else {
      this.actionNote.set(why);
    }
  }

  private explainOllama(why: string, open: string, install: string): void {
    if (why.includes('isn\'t installed')) {
      this.localStop.set({ kind: 'no-ollama', title: 'Local needs Ollama', text: `It runs the models on this Mac. ${install}` });
      return;
    }
    const slow = why.includes('didn\'t answer');
    this.localStop.set({
      kind: 'ollama',
      title: slow ? 'Ollama didn’t answer' : 'Ollama isn’t running',
      text: `Local needs it to reach your models. ${open}`,
    });
  }

  private ollamaAway(): boolean {
    const kind = this.localStop()?.kind;
    return kind === 'ollama' || kind === 'no-ollama';
  }

  /** While the notice says Ollama is away, look for it; then load what waited. */
  private watchOllama(): void {
    const away = computed(() => this.ollamaAway());
    effect((onCleanup) => {
      if (!away()) return;
      const timer = setInterval(() => {
        this.api.localModels().then(
          () => {
            if (!away()) return;
            this.localStop.set(null);
            if (this.state().type === 'not_started') void this.load();
          },
          (e: unknown) => {
            // Installed since: now it only needs opening.
            if (errText(e) === 'not_running' && this.localStop()?.kind === 'no-ollama') {
              this.explainOllama('Ollama isn\'t running', 'Open it to carry on.', '');
            }
          },
        );
      }, OLLAMA_LOOK_MS);
      onCleanup(() => clearInterval(timer));
    });
    // Another model picked: the one the notice asked for.
    const model = computed(() => this.agent().acpModel);
    effect(() => {
      model();
      untracked(() => {
        if (this.localStop()?.kind === 'model') this.localStop.set(null);
      });
    });
  }

  protected getOllama(): void {
    void this.api.openUrl(OLLAMA_DOWNLOAD).catch(() => {});
  }

  protected openOllama(): void {
    void this.api.openOllama().catch((e: unknown) => this.actionNote.set(`Couldn't open Ollama: ${errText(e)}`));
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
      this.field()?.nativeElement.focus({ preventScroll: true });
      return;
    }
    this.setDraft(withoutAt(draft, at), at.start);
    this.attach([row.path]);
  }

  /** Replace the draft (and its stored copy), caret at the end or at `caret`. */
  private setDraft(v: string, caret = v.length): void {
    this.draft.set(v);
    this.drafts.set(this.agent().id, v);
    this.caret.set(caret);
    const el = this.field()?.nativeElement;
    if (el) {
      el.value = v;
      el.setSelectionRange(caret, caret);
    }
    this.resize();
  }

  /** Run a Claude account/agent action from the `/` menu. */
  protected async runAction(id: ClaudeActionId): Promise<void> {
    const verb = { login: 'log in', logout: 'log out', reload: 'reload' }[id];
    if (this.acting() !== null || (id !== 'reload' && this.elsewhere())) return;
    this.acting.set(id);
    this.actionNote.set(id === 'login' ? 'Finish logging in in your browser…' : null);
    try {
      if (id === 'login') {
        const r = await this.api.authLogin();
        if (r.type === 'needs_terminal') this.login.emit();
      } else if (id === 'logout') {
        await this.api.authLogout();
      } else {
        const id = this.agent().id;
        if (!(await this.restartWait.begin(id))) await this.api.acpReload(id);
      }
      this.actionNote.set(null);
    } catch (e) {
      this.actionNote.set(`Couldn't ${verb}: ${e instanceof Error ? e.message : String(e)}`);
    } finally {
      this.acting.set(null);
    }
    if (id !== 'reload') await this.refreshAuth();
  }

  /** Open the footer's Model, Effort or Mode picker (⌥P, ⌥M, ⌘K). */
  openPicker(category: PickerCategory): void {
    if (this.viewing()) return; // the lead's pickers are hidden
    this.footer()?.open(category);
  }

  /** ⌥E cycles effort, ⌥P / ⌥M open the Model / Mode picker, anywhere in the pane. Matched by `code`: on macOS ⌥P types π. */
  protected onPaneKey(e: KeyboardEvent): void {
    if (this.viewing()) {
      if (e.key !== 'Escape' || e.defaultPrevented || e.isComposing) return;
      e.preventDefault();
      this.unpin();
      return;
    }
    if (!e.altKey || e.metaKey || e.ctrlKey || e.shiftKey || e.isComposing || e.defaultPrevented) return;
    if (this.menuShown()) return;
    if ((e.target as Element | null)?.closest?.('[role=listbox]')) return;
    const act = { KeyE: () => this.footer()?.cycle('thought_level'), KeyP: () => this.openPicker('model'), KeyM: () => this.openPicker('mode') }[e.code];
    if (!act) return;
    e.preventDefault();
    act();
  }

  protected onKeydown(e: KeyboardEvent): void {
    // Confirming an input method's word is not a send (WebKit says so only by the key code).
    if (e.key === 'Enter' && (e.isComposing || e.keyCode === 229)) return;
    if (isVoiceHotkey(e)) {
      // ⌥Space would type a non-breaking space; hold it to dictate instead.
      e.preventDefault();
      if (!e.repeat) void this.voice.start(this.agent().id);
      return;
    }
    if (e.key === 'Escape' && this.mineVoice()) {
      e.preventDefault();
      this.voice.cancel();
      return;
    }
    // ⇧Tab in the box cycles the mode (Manual, Accept edits, Plan), as in Claude Code.
    if (e.key === 'Tab' && e.shiftKey && !this.embedded() && !e.altKey && !e.metaKey && !e.ctrlKey && !e.isComposing && !this.menuShown()) {
      e.preventDefault();
      this.footer()?.cycle('mode');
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
    // Docked with nothing to send, ⌘↵ is the page's button.
    if (this.dock() && e.key === 'Enter' && (e.metaKey || e.ctrlKey) && !this.hasDraft() && !this.queue().length) return;
    // Collapsed: Enter sends. Expanded (a tall editor): Enter is a new line, Cmd+Enter sends.
    const sends = this.expanded() ? e.metaKey || e.ctrlKey : !e.shiftKey && !e.altKey;
    if (e.key === 'Enter' && sends && !e.isComposing) {
      e.preventDefault();
      this.send(e.metaKey || e.ctrlKey);
    } else if (e.key === 'Escape' && this.expanded()) {
      e.preventDefault();
      this.toggleExpanded();
    } else if (e.key === 'Escape' && this.stoppable()) {
      e.preventDefault();
      this.cancel();
    }
  }

  /** Take the unsent message out of the box: the page is keeping it. */
  takeDraft(): { text: string; files: string[] } {
    // The page keeps words and files; an agent's chat is only ever copied into a message.
    const named = this.files().filter(chipAgent).map((f) => `@${baseName(f)}`);
    const out = { text: [this.draft().trim(), named.join(' ')].filter(Boolean).join('\n\n'), files: this.files().filter((f) => !chipAgent(f)) };
    this.setFiles([]);
    this.cutVoice();
    this.setDraft('');
    return out;
  }

  /** `now`: ⌘/Ctrl was held, so an empty box stops a running turn to send the queue. */
  protected send(now = false): void {
    const text = this.draft().trim();
    const files = this.files();
    if (!text && !files.length) {
      // An empty box with messages waiting: send them oldest first (the rest follow as each turn ends).
      // Mid-turn only ⌘/Ctrl+Enter does it, because that stops the turn; plain Enter leaves the queue to go out by itself.
      const next = this.queue()[0];
      if (next && (now || !this.stoppable())) this.sendNow(next);
      return;
    }
    this.sent.emit();
    this.cutVoice();
    const asked = this.dock() ? this.question() : null;
    const key = this.typedKey();
    if (asked && key) {
      this.setFiles([]);
      this.setDraft('');
      const id = this.agent().id;
      const answer = (real: string[]) => this.api.acpAnswerQuestion(id, asked.request_id, 'accept', { [key]: [text, ...real].filter(Boolean).join('\n') });
      (files.some(chipAgent) ? this.withCopies(files).then(answer) : answer(files)).catch(() => {
        this.setFiles([...this.files(), ...files]);
        this.setDraft(this.givenBack(text));
      });
      return;
    }
    // Mid-turn the backend queues it (in Claude Code's own queue when it can, which Claude
    // reads at its next step); it shows in the queue, not as "sending".
    const queued = ['running', 'permission', 'question'].includes(this.state().type) || (this.state().type === 'starting' && this.pending().length > 0);
    this.subs.clearFinished(this.agent().id);
    this.unpin();
    this.draft.set('');
    this.drafts.set(this.agent().id, '');
    const el = this.field()?.nativeElement;
    if (el) el.value = '';
    this.resize();
    this.stick = true;
    this.expanded.set(false);
    this.setFiles([]);
    this.scrollToBottom();
    if (queued) {
      void this.prompt(text, files).catch(() => {
        this.setFiles([...this.files(), ...files]);
        this.setDraft(this.givenBack(text));
      });
      return;
    }
    const sending: Sending = { text, files, shown: this.shownAs(text, files), back: false };
    this.pending.update((p) => [...p, sending]);
    void this.prompt(text, files).catch(() => {
      // Busy or failed: give the text and files back.
      this.pending.update((p) => p.filter((m) => m !== sending));
      this.giveBack(sending);
    });
  }

  /** Once only: a crash's state event and its failed call both ask for it. */
  private giveBack(m: Sending): void {
    if (m.back) return;
    m.back = true;
    this.setFiles([...this.files(), ...m.files]);
    const back = this.givenBack(m.text);
    this.draft.set(back);
    this.drafts.set(this.agent().id, back);
  }

  /** A prompt as the chat shows it: its files by name under the text. */
  private shownAs(text: string, files: string[]): string {
    return files.length ? [text, files.map((f) => `@${this.baseName(f)}`).join(' ')].filter(Boolean).join('\n\n') : text;
  }

  /** Prompts that are in the conversation or its queue are no longer "sending". */
  private arrived(texts: string[]): void {
    if (this.pending().some((p) => texts.includes(p.shown))) this.pending.update((all) => all.filter((p) => !texts.includes(p.shown)));
  }

  /** An unsent prompt goes under what the box holds, so none is lost when several fail. */
  private givenBack(text: string): string {
    return [this.draft(), text].filter(Boolean).join('\n\n');
  }

  /** Follow the reply only while the user is at the bottom. */
  protected onScroll(): void {
    const el = this.scroller()?.nativeElement;
    if (el) this.stick = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
  }

  /** Scrolling up wins at once, even if a reply chunk renders before the scroll event. */
  protected onWheel(e: WheelEvent): void {
    if (e.deltaY < 0) this.stick = false;
  }

  find(query: string): void {
    if (query) this.unpin(); // a subagent's work may cover the chat
    this.transcript()?.find(query);
  }

  findStep(dir: 1 | -1): void {
    this.transcript()?.findStep(dir);
  }

  findClear(): void {
    this.transcript()?.findClear();
    this.onScroll();
  }

  focus(): void {
    if (this.viewing()) this.back()?.nativeElement.focus();
    else this.field()?.nativeElement.focus();
  }

  private scrollToBottom(): void {
    this.stick = true;
    const el = this.scroller()?.nativeElement;
    if (el) el.scrollTop = el.scrollHeight;
  }

  protected queuedText(m: AcpQueued): string {
    const mentions = m.files.map((f) => `@${this.baseName(f)}`).join(' ');
    const text = m.text.replace(/<\/?hmux-note>/g, '').trim();
    const said = agentNote(text);
    return [said ? `${said.name}: ${said.text}` : text, mentions].filter(Boolean).join(' ');
  }

  protected sendNow(m: AcpQueued): void {
    this.scrollToBottom();
    void this.api.acpSendNow(this.agent().id, m.id).catch(() => {});
  }

  protected clearQueue(): void {
    for (const m of this.queue().filter((q) => !q.sent)) void this.api.acpUnqueue(this.agent().id, m.id).catch(() => {});
  }

  protected removeQueued(m: AcpQueued): void {
    void this.api.acpUnqueue(this.agent().id, m.id).catch(() => {});
  }

  /** The queued message being edited in place (it keeps its place in line). */
  protected readonly editingId = signal<number | null>(null);
  protected readonly editText = signal('');
  protected readonly editHeight = signal(20);
  private readonly qField = viewChild<ElementRef<HTMLTextAreaElement>>('qField');
  private readonly editInjector = inject(Injector);

  /** Edit in place: the backend holds it (it won't go out mid-edit) and the text changes where it stands. */
  protected async editQueued(m: AcpQueued): Promise<void> {
    if (this.editingId() !== null) await this.saveEdit();
    const held = await this.api.acpBeginEdit(this.agent().id, m.id).catch(() => false);
    if (!held) return;
    this.editText.set(m.text.replace(/<\/?hmux-note>/g, '').trim());
    this.editingId.set(m.id);
    afterNextRender(() => {
      const el = this.qField()?.nativeElement;
      if (!el) return;
      this.fitEdit(el);
      el.focus({ preventScroll: true });
      el.setSelectionRange(el.value.length, el.value.length);
    }, { injector: this.editInjector });
  }

  protected onEditInput(el: HTMLTextAreaElement): void {
    this.editText.set(el.value);
    this.fitEdit(el);
  }

  private fitEdit(el: HTMLTextAreaElement): void {
    el.style.height = 'auto';
    this.editHeight.set(Math.min(el.scrollHeight, 160));
    el.style.height = '';
  }

  /** Enter saves, Shift+Enter is a new line, Escape cancels. */
  protected onEditKey(e: KeyboardEvent): void {
    e.stopPropagation();
    if (e.key === 'Escape') {
      e.preventDefault();
      void this.endEdit(null);
    } else if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      void this.saveEdit();
    }
  }

  protected saveEdit(): Promise<void> {
    return this.endEdit(this.editText());
  }

  private async endEdit(text: string | null): Promise<void> {
    const id = this.editingId();
    if (id === null) return;
    this.editingId.set(null);
    const kept = await this.api.acpEndEdit(this.agent().id, id, text).catch(() => false);
    // Gone meanwhile (removed or cleared): the edit isn't lost, it goes to the message box.
    if (!kept && text?.trim()) {
      const cur = this.draft().trim();
      this.setDraft(cur ? `${cur}\n\n${text}` : text);
    }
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
    this.unpin(); // files go to the message box
    const next = [...this.files()];
    const bare = (p: string) => p.replace(/(.)\/$/, '$1'); // a dropped folder has no slash at its end
    for (const p of paths) if (!next.some((f) => bare(f) === bare(p))) next.push(p);
    this.setFiles(next);
    this.field()?.nativeElement.focus({ preventScroll: true });
  }

  protected onLink(e: MouseEvent): void {
    const href = clickedLink(e);
    if (href) void this.api.openUrl(href).catch(() => {});
  }

  protected toggleChat(): void {
    const open = !this.chatShown();
    this.unpin();
    this.stick = true;
    this.chatOpen.set(open);
  }

  protected async pickImages(): Promise<void> {
    const picked = await this.api.pickImages().catch(() => [] as string[]);
    if (picked.length) this.attach(picked);
  }

  protected removeFile(path: string): void {
    this.setFiles(this.files().filter((f) => f !== path));
    this.field()?.nativeElement.focus({ preventScroll: true });
  }

  private setFiles(files: string[]): void {
    this.files.set(files);
    this.drafts.setFiles(this.agent().id, files);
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

  protected readonly baseName = baseName;


  protected toggleExpanded(): void {
    this.expanded.update((v) => !v);
    this.field()?.nativeElement.focus({ preventScroll: true });
    // Let the box take its new size before measuring the text.
    setTimeout(() => this.resize());
  }

  protected compact(): void {
    this.api.acpPrompt(this.agent().id, '/compact').catch((e) => this.actionNote.set(`Couldn't compact: ${errText(e)}`));
  }

  protected async startHandoff(): Promise<void> {
    if (this.busy()) return;
    if (this.queue().length) {
      this.actionNote.set('Send or remove the queued messages first.');
      return;
    }
    this.briefTurnSeen = false;
    this.actionNote.set(null);
    this.handoff.set('writing');
    try {
      // The brief turn must not be auto-compacted: that would bury the brief.
      await this.api.acpHoldAutoCompact(this.agent().id);
      await this.api.acpPrompt(this.agent().id, BRIEF_PROMPT);
    } catch (e) {
      this.abortHandoff(`Couldn't ask for a brief: ${errText(e)}`);
    }
  }

  private onHandoffState(type: AcpTabState['type']): void {
    if (this.handoff() !== 'writing') return;
    if (['running', 'permission', 'question'].includes(type)) {
      this.briefTurnSeen = true;
    } else if (cannotRun(type) || type === 'waiting_for_app') {
      this.abortHandoff(BRIEF_FAILED);
    } else if (this.briefTurnSeen && type === 'ready') {
      // A queued message goes out the moment the brief turn ends: its text would race the brief.
      if (this.queue().length) this.abortHandoff('Queued messages ran first. Try again.');
      else void this.finishBrief();
    } else if (this.briefTurnSeen && type === 'not_started') {
      this.abortHandoff(BRIEF_FAILED);
    }
  }

  private async finishBrief(): Promise<void> {
    let reply: string | null = null;
    try {
      reply = await this.api.acpLastReply(this.agent().id);
    } catch {
      /* treated as no brief */
    }
    if (this.handoff() !== 'writing') return;
    if (reply?.trim()) {
      this.brief.set(reply.trim());
      this.handoff.set('review');
    } else {
      this.abortHandoff(BRIEF_FAILED);
    }
  }

  private abortHandoff(note: string): void {
    this.handoff.set('idle');
    this.actionNote.set(note);
  }

  protected cancelHandoff(): void {
    this.handoff.set('idle');
  }

  protected async confirmHandoff(): Promise<void> {
    const brief = this.brief().trim();
    if (!brief) return;
    try {
      await this.api.acpRollover(this.agent().id, brief);
      this.handoff.set('idle');
      this.actionNote.set(null);
    } catch (e) {
      this.actionNote.set(`Couldn't start a new session: ${errText(e)}`);
    }
  }

  protected cancel(): void {
    if (this.handoff() === 'writing') this.handoff.set('idle');
    void this.api.acpCancel(this.agent().id);
  }

  /** Keep a subagent's work on screen; the same name again goes back. */
  protected pin(id: string): void {
    if (this.pinned() === id) this.unpin();
    else this.pinned.set(id);
  }

  /** Esc in Overview's panel: from a subagent's work back to the chat. False when there is none. */
  leaveSubagent(): boolean {
    if (!this.viewing()) return false;
    this.unpin();
    return true;
  }

  protected unpin(): void {
    this.pinned.set(null);
    this.hovered.set(null);
  }

  /** Stop one subagent; the lead and the others go on. */
  protected stopSub(id: string): void {
    this.subs.hideWhenDone(this.agent().id, id);
    void this.api.acpCancel(id).catch(() => {});
  }

  protected answer(requestId: string, o: PermissionOption): void {
    void this.api.acpPermission(this.agent().id, requestId, o.id);
  }

  protected decideConfirm(id: number, allow: boolean): void {
    this.confirmErrors.update(({ [id]: _, ...rest }) => rest);
    this.confirmSvc.respond(id, allow).catch((e: unknown) => {
      this.confirmErrors.update((all) => ({ ...all, [id]: typeof e === 'string' ? e : e instanceof Error ? e.message : 'Could not answer.' }));
    });
  }

  protected answerTicketAsk(a: OpenAskDto, text: string): void {
    if (this.askBusy()) return;
    this.askBusy.set(true);
    this.askFailure.set(null);
    this.api
      .ticketAnswer(a.workspaceId, a.id, text)
      .then(
        () => this.askSvc.clear(this.agent().id),
        (e: unknown) => this.askFailure.set({ ask: a, text: errText(e) }),
      )
      .finally(() => this.askBusy.set(false));
  }

  protected openAskFile(a: OpenAskDto): void {
    this.askFailure.set(null);
    if (a.file) this.api.ticketOpenFile(a.workspaceId, a.id, a.file).catch((e: unknown) => this.askFailure.set({ ask: a, text: errText(e) }));
  }

  protected answerQuestion(requestId: string, content: QuestionContent): void {
    this.sent.emit();
    void this.api.acpAnswerQuestion(this.agent().id, requestId, 'accept', content).catch(() => {});
  }

  protected skipQuestion(requestId: string): void {
    void this.api.acpAnswerQuestion(this.agent().id, requestId, 'decline');
  }

  protected isReject(o: PermissionOption): boolean {
    return o.kind.startsWith('reject');
  }

  /** The login check says this tab's agent is logged in now (after a login elsewhere). */
  protected readonly harnessLoggedIn = signal(false);

  protected checkHarnessLogin(): void {
    const h = this.harness();
    if (!h || h.id === 'local' || this.state().type !== 'not_logged_in') return;
    void this.api
      .harnessAuthStatus(h.id)
      .then((ok) => this.harnessLoggedIn.set(ok))
      .catch(() => {});
  }

  protected restart(): void {
    this.claudeHere.retry(this.agent().id);
    void this.api.restartAgent(this.agent().id).then(() => this.state.set({ type: 'not_started' }));
  }

  /** The owner won't wait for the work to end. */
  protected restartNow(): void {
    void this.api.acpReload(this.agent().id).catch((e: unknown) => this.actionNote.set(`Couldn't restart: ${e instanceof Error ? e.message : String(e)}`));
  }

  protected cancelRestart(): void {
    void this.api.acpCancelRestart(this.agent().id).catch((e: unknown) => this.actionNote.set(`Couldn't cancel the restart: ${e instanceof Error ? e.message : String(e)}`));
  }

  private resize(): void {
    const el = this.field()?.nativeElement;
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

/** The banner above the message box. */
interface Notice {
  kind: 'login' | 'install' | 'crashed' | 'failed' | 'waiting' | 'action' | 'no-ollama' | 'ollama' | 'model';
  title: string;
  text: string;
  detail?: string;
}

/** A prompt on its way to the agent. */
interface Sending {
  text: string;
  files: string[];
  /** As the chat shows it. */
  shown: string;
  /** It is in the message box again. */
  back: boolean;
}
