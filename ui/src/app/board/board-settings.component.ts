import { ChangeDetectionStrategy, Component, OnDestroy, OnInit, computed, inject, Injector, input, signal } from '@angular/core';
import { BoardConfigDto, BrowserStateDto, HmuxApi, TicketState } from '../api.service';
import { PaneClipboard } from '../clipboard';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import { defaultModelChoices } from '../model';
import { EFFORTS } from '../effort';
import { LinkSettingsComponent } from '../link/link-settings.component';
import { LinkService } from '../link/link.service';
import { SharedSettingsService } from '../link/shared-settings.service';
import { LinkedService } from '../linked.service';
import { LevelSliderComponent } from '../level-slider.component';
import { SelectComponent, SelectOption } from '../select.component';
import { WorkspaceStore } from '../workspace-store';

const DEBOUNCE_MS = 400;
const SAVED_MS = 1600;
/** The draft of the remote's own Run at once. */
const FAR_KEY = 'max_concurrent@remote';

type Kind = 'bool' | 'int' | 'sizes' | 'level' | 'text' | 'opt_text' | 'select' | 'textarea' | 'notify' | 'columns';

interface Field {
  key: string;
  label: string;
  note?: string;
  kind: Kind;
  options?: SelectOption[];
  /** A Claude model select (read when shown: the list loads at runtime); `named` leaves out Default. */
  models?: 'any' | 'named';
  /** A select of numbers, saved as one. */
  numeric?: boolean;
  /** Greyed out while this boolean key is on. */
  disabledBy?: string;
}

interface Group {
  title: string;
  fields: Field[];
}

const opt = (pairs: [string, string][]): SelectOption[] => pairs.map(([value, label]) => ({ value, label }));

const modelOptions = (): SelectOption[] => defaultModelChoices().map((m) => ({ value: m.value ?? '', label: m.label }));
const EFFORT_OPTIONS: SelectOption[] = [{ value: '', label: 'Not set' }, ...EFFORTS.map((e) => ({ value: e.value, label: e.label }))];

const STATES: { value: TicketState; label: string }[] = [
  { value: 'backlog', label: 'Backlog' },
  { value: 'in_progress', label: 'In progress' },
  { value: 'blocked', label: 'Blocked' },
  { value: 'review', label: 'Review' },
  { value: 'done', label: 'Done' },
];

/** The hardest question agents settle themselves at each level (the scale is in crates/hmux-core/src/must_ask.rs). */
const levelText = (n: number): string =>
  n <= 0 ? 'Always ask me.' : n <= 3 ? 'Routine details.' : n <= 6 ? 'How to build it.' : n <= 8 ? 'Small visible changes.' : n === 9 ? 'Almost everything in the ticket.' : 'Also things on this Mac you won’t notice, like a free download.';

/** Template variables a prompt may use. */
export const PROMPT_VARS = [
  '{{id}}', '{{title}}', '{{description}}', '{{acceptance}}', '{{notes}}', '{{base_branch}}',
  '{{check_command}}', '{{branch}}', '{{output}}', '{{allow_subagents}}', '{{allow_teams}}', '{{screenshots}}',
];

/** One control per `BoardConfig` key (src-tauri/src/tickets/config.rs). */
const GROUPS: Group[] = [
  {
    title: 'Running',
    fields: [
      { key: 'unattended', label: 'Unattended', note: 'Agents decide up to at least level 9, the reviewer checks and merges, and a restart carries on. Must-ask questions still come to you.', kind: 'bool' },
      { key: 'auto_start', label: 'Start tickets automatically', note: 'Move waiting tickets into progress as slots free up.', kind: 'bool' },
      { key: 'max_concurrent', label: 'Run at once', note: 'Tickets running in parallel.', kind: 'int' },
      { key: 'on_restart', label: 'After an app restart', note: 'What running tickets do when hmux starts again.', kind: 'select', options: opt([['block', 'Block for me'], ['auto_resume', 'Resume automatically']]) },
      { key: 'notify_on', label: 'Notify when a ticket reaches', kind: 'notify' },
    ],
  },
  {
    title: 'Agent',
    fields: [
      { key: 'model', label: 'Model', note: 'Set by the Advisor while it is on.', kind: 'select', models: 'any', disabledBy: 'advisor_enabled' },
      { key: 'effort', label: 'Effort', kind: 'select', options: EFFORT_OPTIONS },
      { key: 'advisor_enabled', label: 'Opus 5.5 Advisor', note: 'Start on the base model, or the one the planner picks, and move to the escalation model when a trigger below fires. Off: Model is used throughout.', kind: 'bool' },
      { key: 'advisor_base_model', label: 'Advisor: base model', note: 'Default Sonnet 5.5. Used instead of Model.', kind: 'select', models: 'named' },
      { key: 'advisor_model', label: 'Advisor: escalation model', note: 'Default Opus 5.5.', kind: 'select', models: 'named' },
      { key: 'advisor_planner_picks', label: 'Advisor: planner picks the model', note: 'The planner chooses the base or escalation model for each ticket. You can change it until the ticket starts.', kind: 'bool' },
      { key: 'advisor_escalate_after_check_failures', label: 'Advisor: escalate after failed checks', note: 'Failures in a run. 0 turns this trigger off.', kind: 'int' },
      { key: 'advisor_escalate_on_send_back', label: 'Advisor: escalate when the reviewer sends it back', note: 'Moves a ticket on the base model to the escalation model, once.', kind: 'bool' },
      { key: 'advisor_escalate_on_ask', label: 'Advisor: escalate when the agent asks', note: 'When it uses ticket_ask. Each escalation shows in the ticket’s timeline.', kind: 'bool' },
      { key: 'permission_mode', label: 'Permission mode', kind: 'select', options: opt([['default', 'Ask first'], ['accept_edits', 'Accept edits'], ['bypass_permissions', 'Bypass permissions']]) },
      { key: 'allow_subagents', label: 'Allow subagents', kind: 'bool' },
      { key: 'allow_teams', label: 'Allow agent teams', kind: 'bool' },
      { key: 'agent_ticket_mode', label: 'Tickets agents create', note: 'Start them, or hold them in Backlog for you.', kind: 'select', options: opt([['auto', 'Start automatically'], ['hold', 'Hold for me']]) },
      { key: 'max_created_per_run', label: 'Tickets an agent may create', note: 'Per run.', kind: 'int' },
      { key: 'max_nudges', label: 'Nudges', note: 'Reminders when an agent stops without submitting.', kind: 'int' },
      { key: 'agents_decide_up_to', label: 'Agents decide up to', kind: 'level' },
      { key: 'ask_timeout_secs', label: 'Question timeout', note: 'Seconds to wait for your answer.', kind: 'int' },
      { key: 'confirm_timeout_secs', label: 'Chat confirm timeout', note: 'Seconds Claude chat waits for your Allow.', kind: 'int' },
      { key: 'chats_message_ticket_agents', label: 'Chats can message ticket agents', note: 'Without an @, when you ask for it. Messages use the other agent’s account.', kind: 'bool' },
      { key: 'blocked_after_secs', label: 'Blocked after', note: 'Seconds a stalled agent waits before the ticket shows as blocked.', kind: 'int' },
    ],
  },
  {
    title: 'Planner',
    fields: [
      { key: 'planner_model', label: 'Planner: model', note: 'The Claude that plans a Backlog ticket with you. Defaults to Opus 5.5. Not set uses the app’s Claude default.', kind: 'select', models: 'any' },
      { key: 'planner_effort', label: 'Planner: effort', kind: 'select', options: EFFORT_OPTIONS },
    ],
  },
  {
    title: 'Reviewer',
    fields: [
      { key: 'reviewer_enabled', label: 'Reviewer agent', note: 'A read-only Claude reviews each ticket that passes checks: pass, send back with notes, or raise follow-up tickets. Off: you review every ticket.', kind: 'bool' },
      { key: 'reviewer_model', label: 'Reviewer: model', note: 'Use a model at least as strong as the ticket model.', kind: 'select', models: 'any' },
      { key: 'reviewer_effort', label: 'Reviewer: effort', kind: 'select', options: EFFORT_OPTIONS },
      { key: 'reviewer_permission_mode', label: 'Reviewer: permission mode', note: 'Ask first: the reviewer asks before commands outside its read-only list. Bypass: it runs them without asking (it still cannot edit files).', kind: 'select', options: opt([['default', 'Ask first'], ['accept_edits', 'Accept edits'], ['bypass_permissions', 'Bypass permissions']]) },
      { key: 'reviewer_auto_merge', label: 'Reviewer: auto-merge', note: 'Merge to base when the reviewer passes. Off: you still approve.', kind: 'bool' },
      { key: 'reviewer_max_rounds', label: 'Reviewer: max send-backs', note: 'Per run. After this the ticket waits for you.', kind: 'int' },
      { key: 'reviewer_max_raised', label: 'Reviewer: max raised tickets', note: 'Follow-up tickets one run’s reviews may raise.', kind: 'int' },
      { key: 'reviewer_max_concurrent', label: 'Reviewer: run at once', note: 'Reviewers in parallel, separate from Run at once.', kind: 'int' },
      { key: 'reviewer_prompt', label: 'Reviewer prompt', kind: 'textarea' },
    ],
  },
  {
    title: 'Proof',
    fields: [
      { key: 'proof_enabled', label: 'Proof', note: 'Before a ticket merges, hmux runs what was built and tries each acceptance criterion, keeping what it saw.', kind: 'bool' },
      { key: 'proof_build_command', label: 'Build command', note: 'Builds the app to prove, in the ticket’s worktree.', kind: 'text' },
      { key: 'proof_start_command', label: 'Start command', note: 'Starts it and leaves it running.', kind: 'text' },
      { key: 'proof_stop_command', label: 'Stop command', note: 'Stops it afterwards.', kind: 'text' },
      { key: 'proof_sizes', label: 'Sizes to check', note: 'Window widths in pixels.', kind: 'sizes' },
      { key: 'proof_design_guide', label: 'Design guide', note: 'Empty: found by itself.', kind: 'opt_text' },
      { key: 'proof_model', label: 'Proof: model', kind: 'select', models: 'any' },
      { key: 'proof_effort', label: 'Proof: effort', kind: 'select', options: EFFORT_OPTIONS },
      { key: 'proof_max_rounds', label: 'Rounds before alerting', note: '1 to 5.', kind: 'int' },
      { key: 'proof_unproved', label: 'When something needs a Mac or you', kind: 'select', options: opt([['merge', 'Merge and list it'], ['wait', 'Wait for me']]) },
      { key: 'proof_prompt', label: 'Proof prompt', kind: 'textarea' },
    ],
  },
  {
    title: 'Merger',
    fields: [
      { key: 'combine_local_edits', label: 'Combine with your edits', note: 'Merge around uncommitted edits in the same file when they don’t overlap; yours stay uncommitted. Off: the merge waits.', kind: 'bool' },
      { key: 'merger_for', label: 'Merger agent', note: 'A Claude that settles what can’t be combined. Off: the merge waits for you.', kind: 'select', options: opt([['all', 'All conflicts'], ['committed', 'Committed changes only'], ['off', 'Off']]) },
      { key: 'merger_model', label: 'Merger: model', note: 'Not set uses the Advisor’s escalation model.', kind: 'select', models: 'any' },
      { key: 'merger_effort', label: 'Merger: effort', kind: 'select', options: EFFORT_OPTIONS },
      { key: 'merger_decides_up_to', label: 'Merger decides up to', note: 'Results rated higher wait for you.', kind: 'select', numeric: true, options: opt([['', 'Same as agents'], ...Array.from({ length: 9 }, (_, i): [string, string] => [`${i + 1}`, `${i + 1}`])]) },
      { key: 'merger_show_first', label: 'Show me before changing my files', kind: 'bool' },
      { key: 'merger_quiet_mins', label: 'Merger: quiet time', note: 'Minutes the files must be left alone before it starts.', kind: 'int' },
      { key: 'merger_max_attempts', label: 'Merger: attempts', note: '1 to 5.', kind: 'int' },
      { key: 'merger_undo_days', label: 'Keep undo for', note: 'Days, 1 to 30.', kind: 'int' },
      { key: 'merger_prompt', label: 'Merger prompt', kind: 'textarea' },
    ],
  },
  {
    title: 'Checks',
    fields: [
      { key: 'check_command', label: 'Check command', note: 'Runs in the ticket’s worktree. Empty skips checks.', kind: 'text' },
      { key: 'check_timeout_secs', label: 'Check timeout', note: 'Seconds.', kind: 'int' },
      { key: 'max_check_retries', label: 'Check retries', note: 'Times a failing check goes back to the agent.', kind: 'int' },
      { key: 'require_commits_to_submit', label: 'Require commits to submit', kind: 'bool' },
      { key: 'setup_command', label: 'Setup command', note: 'Runs once in a new worktree.', kind: 'text' },
    ],
  },
  {
    title: 'Git',
    fields: [
      { key: 'base_branch', label: 'Base branch', note: 'Empty uses the repo’s current branch.', kind: 'opt_text' },
      { key: 'branch_template', label: 'Branch name', kind: 'text' },
      { key: 'worktree_root', label: 'Worktree folder', note: 'Empty uses the agent folder.', kind: 'opt_text' },
      { key: 'merge_style', label: 'Merge style', kind: 'select', options: opt([['no_ff', 'Merge commit'], ['squash', 'Squash'], ['ff_only', 'Fast-forward only']]) },
      { key: 'merge_message_template', label: 'Merge message', kind: 'text' },
      { key: 'rerun_checks_before_merge', label: 'Re-run checks before merge', kind: 'select', options: opt([['always', 'Always'], ['when_base_moved', 'When base moved'], ['never', 'Never']]) },
      { key: 'auto_rebase_on_behind', label: 'Rebase when behind base', note: 'No effect while the merger handles committed work.', kind: 'bool' },
      { key: 'delete_branch_on_merge', label: 'Delete branch on merge', kind: 'bool' },
      { key: 'archive_tab_on_done', label: 'Archive the tab when done', kind: 'bool' },
    ],
  },
  {
    title: 'Prompts',
    fields: [
      { key: 'prompt_template', label: 'Start prompt', kind: 'textarea' },
      { key: 'nudge_prompt', label: 'Nudge', kind: 'textarea' },
      { key: 'checks_failed_prompt', label: 'Checks failed', kind: 'textarea' },
      { key: 'rebase_prompt', label: 'Rebase', kind: 'textarea' },
      { key: 'send_back_prompt', label: 'Sent back from review', kind: 'textarea' },
    ],
  },
  {
    title: 'Epics',
    fields: [
      { key: 'epic_max_concurrent', label: 'Epics at once', note: 'Epics in progress, blocked or in review. Their lead does not count against Run at once; sub-tasks do.', kind: 'int' },
      { key: 'epic_max_conflict_attempts', label: 'Conflict attempts', note: 'Times the lead tries to resolve a sub-task’s merge conflict before asking you.', kind: 'int' },
      { key: 'epic_questions_to', label: 'Sub-task questions go to', note: 'Questions an agent rated above "Agents decide up to" always come to you.', kind: 'select', options: opt([['lead', 'Lead'], ['owner', 'Me']]) },
      { key: 'epic_prompt', label: 'Lead prompt', kind: 'textarea' },
      { key: 'epic_ready_prompt', label: 'Sub-task ready', kind: 'textarea' },
      { key: 'epic_conflict_prompt', label: 'Sub-task conflict', kind: 'textarea' },
      { key: 'epic_question_prompt', label: 'Sub-task question', kind: 'textarea' },
      { key: 'epic_integrate_prompt', label: 'Integrate', note: 'Sent to the lead when every sub-task is merged. {{check_hint}} names the check command.', kind: 'textarea' },
    ],
  },
  {
    title: 'Columns',
    fields: [{ key: 'columns', label: 'Column names', note: 'Display only; the states behind them are fixed.', kind: 'columns' }],
  },
];

function errText(e: unknown): string {
  if (e && typeof e === 'object' && 'message' in e) return String((e as { message: unknown }).message);
  return String(e);
}

type KeyState = { kind: 'saving' } | { kind: 'saved' };

/**
 * Board config: one control per key, saved key by key as you change it. With a
 * `workspaceId` it edits that project's overrides: untouched keys say
 * "Inherited" and an overridden key has "Reset" (sends `null`). Without, it
 * edits the global defaults. Sits in Settings → Board and looks like the other sections.
 */
@Component({
  selector: 'hmx-board-settings',
  imports: [ConfirmDialogComponent, LevelSliderComponent, LinkSettingsComponent, SelectComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (loadError(); as e) {
      <div class="field-error" role="alert">Could not load board settings: {{ e }}</div>
    }
    @if (linkable(); as id) {
      <hmx-link-settings [workspaceId]="id" [describe]="describe" />
    }
    @if (cfg(); as c) {
      @for (g of groups; track g.title) {
        <h3 class="sub">{{ g.title }}</h3>
        <div class="group">
          @for (f of g.fields; track f.key) {
            <div class="row" [class.stack]="f.kind === 'textarea' || f.kind === 'columns'" [class.wraps]="f.kind === 'notify' || f.kind === 'level'" [class.level]="f.kind === 'level'" [attr.data-key]="f.key">
              <div class="top">
                <div class="text">
                  <div class="label">{{ f.label }}</div>
                  @if (f.kind === 'level') { <div class="note">{{ levelNote(f.key) }}</div> }
                  @if (f.note) { <div class="note">{{ f.key === 'max_concurrent' && link() ? 'Tickets running in parallel, on each machine.' : f.note }}</div> }
                  @if (f.key === 'unattended' && notInForce(); as n) { <div class="note">{{ n }}</div> }
                  @if (f.key === 'unattended' && !offHere() && stillWaits(); as w) { <div class="note">{{ w }}</div> }
                  @if (f.key === 'unattended' && !offHere() && c['unattended'] && !c['proof_enabled']) { <div class="note">Proof is off: nobody sees the result before it merges.</div> }
                  @if (f.key === 'proof_enabled') {
                    @if (browser(); as b) {
                      @switch (b.state) {
                        @case ('ready') { @if (c['proof_enabled']) { <div class="note">Browser ready</div> } }
                        @case ('installing') { <div class="note">Downloading the browser…</div> }
                        @case ('failed') {
                          <div class="field-error" role="alert">{{ $any(b).detail }}</div>
                          @if ($any(b).command; as cmd) {
                            <div class="cmd"><code>{{ cmd }}</code><button type="button" class="reset copy" (click)="copy(cmd)">Copy</button></div>
                          }
                        }
                      }
                    }
                  }
                </div>
                @switch (f.kind) {
                  @case ('bool') {
                    <button type="button" role="switch" class="switch" [attr.aria-label]="f.label"
                      [attr.aria-checked]="c[f.key] === true" (click)="flip(f.key, c[f.key] !== true)"><span></span></button>
                  }
                  @case ('select') {
                    <hmx-select [ariaLabel]="f.label" [options]="optionsFor(f)" [value]="selectValue(f.key)"
                      [disabled]="!!f.disabledBy && c[f.disabledBy] === true"
                      (changed)="pick(f.key, $event)" />
                  }
                  @case ('int') {
                    @if (f.key === 'max_concurrent' && link(); as l) {
                      <label class="each">This Mac
                        <input class="num" type="number" min="0" step="1" [attr.aria-label]="f.label + ' on this Mac'"
                          [attr.aria-invalid]="errors()[f.key] ? 'true' : null"
                          [value]="draftOf(f.key)" (input)="onText(f, $any($event.target).value)" (blur)="flush(f)" />
                      </label>
                      <label class="each">{{ l.remoteName }}
                        <input class="num" type="number" min="0" step="1" [attr.aria-label]="f.label + ' on ' + l.remoteName"
                          [disabled]="farRunAtOnce() === null || !online()" [attr.aria-invalid]="errors()[f.key] ? 'true' : null"
                          [value]="farRunAtOnce() ?? ''" (input)="onFar($any($event.target).value)" (blur)="flushFar()" />
                      </label>
                    } @else {
                    <input class="num" type="number" min="0" step="1" [attr.aria-label]="f.label"
                      [attr.aria-invalid]="errors()[f.key] ? 'true' : null"
                      [value]="draftOf(f.key)" (input)="onText(f, $any($event.target).value)" (blur)="flush(f)" />
                    }
                  }
                  @case ('sizes') {
                    <input class="wide" type="text" inputmode="numeric" spellcheck="false" autocomplete="off" [attr.aria-label]="f.label"
                      [attr.aria-invalid]="errors()[f.key] ? 'true' : null"
                      [value]="draftOf(f.key)" (input)="onText(f, $any($event.target).value)" (blur)="flush(f)" />
                  }
                  @case ('level') {
                    <hmx-level-slider [ariaLabel]="f.label" [value]="levelOf(f.key)" [valueText]="levelNote(f.key)"
                      (moved)="onDrag(f.key, $event)" (picked)="onText(f, '' + $event)" />
                  }
                  @case ('text') {
                    <input class="wide" type="text" spellcheck="false" autocomplete="off" [attr.aria-label]="f.label"
                      [attr.aria-invalid]="errors()[f.key] ? 'true' : null"
                      [value]="draftOf(f.key)" (input)="onText(f, $any($event.target).value)" (blur)="flush(f)" />
                  }
                  @case ('opt_text') {
                    <input class="wide" type="text" spellcheck="false" autocomplete="off" [attr.aria-label]="f.label"
                      [attr.aria-invalid]="errors()[f.key] ? 'true' : null"
                      [value]="draftOf(f.key)" (input)="onText(f, $any($event.target).value)" (blur)="flush(f)" />
                  }
                  @case ('notify') {
                    <div class="checks" role="group" [attr.aria-label]="f.label">
                      @for (s of states; track s.value) {
                        <label class="check">
                          <input type="checkbox" [value]="s.value" [checked]="notifyHas(s.value)" (change)="toggleNotify(s.value)" />
                          {{ s.label }}
                        </label>
                      }
                    </div>
                  }
                }
                <span class="meta" [class.scoped]="!!ws()" [class.still]="f.kind === 'level' && !ws()" aria-live="polite">
                  @if (errors()[f.key]) {
                    <!-- the error shows under the field instead -->
                  } @else if (state()[f.key]?.kind === 'saving') { Saving…
                  } @else if (state()[f.key]?.kind === 'saved') { Saved
                  } @else if (ws()) {
                    @if (isOverridden(f.key)) {
                      <button type="button" class="reset" (click)="reset(f.key)">Reset</button>
                    } @else {
                      <span class="inherited">Inherited</span>
                    }
                  }
                </span>
              </div>
              @if (f.kind === 'level' && mustAskNote(); as n) { <div class="note">{{ n }}</div> }
              @if (f.kind === 'textarea') {
                <textarea rows="5" spellcheck="false" [attr.aria-label]="f.label"
                  [attr.aria-invalid]="errors()[f.key] ? 'true' : null"
                  [value]="draftOf(f.key)" (input)="onText(f, $any($event.target).value)" (blur)="flush(f)"></textarea>
              }
              @if (f.kind === 'columns') {
                <div class="cols">
                  @for (n of columnNames(); track $index; let i = $index) {
                    <input type="text" spellcheck="false" autocomplete="off" [attr.aria-label]="'Column ' + (i + 1)"
                      [value]="n" (input)="onColumn(i, $any($event.target).value)" (blur)="flushColumns()" />
                  }
                </div>
              }
              @if (f.key === 'permission_mode' && c['permission_mode'] === 'bypass_permissions') {
                <div class="warn" role="note">Agents can run any command as you, including outside their worktree.</div>
              }
              @if (f.key === 'check_command') {
                @for (w of unchecked(); track w) { <div class="warn" role="note">{{ w }}</div> }
              }
              @if (errors()[f.key]; as e) {
                <div class="field-error" role="alert">{{ e }}</div>
              }
            </div>
          }
        </div>
        @if (g.title === 'Prompts') {
          <div class="vars">Variables: @for (v of vars; track v) { <code>{{ v }}</code> }</div>
        }
      }
    }
    @if (askingBrowser()) {
      <hmx-confirm-dialog title="Download a browser for Proof?" body="hmux keeps its own headless Chromium in its data folder. Your own browsers aren’t used."
        cancelLabel="Not now" confirmLabel="Download" (confirmed)="download()" (cancelled)="askingBrowser.set(false)" />
    }
  `,
  styles: `
    :host { display: block; }
    button { font: inherit; color: inherit; cursor: default; }
    h3.sub { margin: 20px 0 8px 2px; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
        .group { background: var(--surface); border: 1px solid var(--hairline); border-radius: 8px; }
    .row { display: flex; flex-direction: column; gap: 6px; min-height: 40px; box-sizing: border-box; padding: 10px 12px; }
    .row + .row { border-top: 1px solid var(--hairline); }
    .top { display: flex; align-items: center; justify-content: space-between; gap: 16px; }
    .text { min-width: 0; flex: 1; }
    /* The boxes drop under the label rather than squeezing it. */
    .wraps .top { flex-wrap: wrap; row-gap: 8px; }
    .wraps .text { flex: 1 0 auto; }
    .wraps .checks { flex: 1 1 260px; }
    .level .text { flex: 1 1 180px; }
    .label { color: var(--text); }
    .note { margin-top: 2px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .meta { flex: none; text-align: right; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .meta.scoped { min-width: 64px; }
    .meta:empty, .meta.still { display: none; } /* still: "Saved" would push the slider sideways */
    .inherited { color: var(--text-3); }
    .reset { padding: 0; border: none; background: transparent; color: var(--text-2); text-decoration: underline; }
    .reset:hover { color: var(--text); }
    code { font-family: ui-monospace, 'SF Mono', Menlo, monospace; font-size: calc(12px * var(--text-scale, 1)); }
    input[type='text'], input[type='number'], textarea {
      color: var(--text); background: var(--input-bg); border: 1px solid var(--field-border); border-radius: 6px;
      padding: 6px 8px; outline: none; font: inherit; box-sizing: border-box;
      transition: border-color 120ms var(--ease), box-shadow 120ms var(--ease);
    }
    input.num { flex: none; width: 88px; font-variant-numeric: tabular-nums; }
    .each { display: inline-flex; align-items: center; gap: 8px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .each input.num { width: 56px; font-size: calc(13px * var(--text-scale, 1)); }
    input.wide { flex: none; width: 240px; font-family: ui-monospace, 'SF Mono', Menlo, monospace; font-size: calc(12px * var(--text-scale, 1)); }
    textarea { width: 100%; resize: vertical; font-family: ui-monospace, 'SF Mono', Menlo, monospace; font-size: calc(12px * var(--text-scale, 1)); }
    input:focus, textarea:focus { border-color: var(--focus-border); box-shadow: 0 0 0 3px var(--focus-ring); }
    [aria-invalid='true'] { border-color: var(--danger) !important; }
    .cols { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 8px; }
    .cols input { width: 100%; }
    .checks { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 4px 12px; }
    .check { display: flex; align-items: center; gap: 5px; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); }
    .field-error, .warn { font-size: calc(12px * var(--text-scale, 1)); }
    .field-error { color: var(--danger); }
    .warn { color: var(--st-needs-you); }
    .cmd { display: flex; align-items: baseline; gap: 8px; margin-top: 4px; }
    .cmd code { min-width: 0; overflow-wrap: anywhere; color: var(--text-2); user-select: text; }
    .vars { margin: 6px 0 0 2px; display: flex; flex-wrap: wrap; gap: 2px 8px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .vars code { color: var(--text-2); }
    .switch {
      flex: none; position: relative; width: 32px; height: 18px; padding: 0; border: none; border-radius: 9px;
      background: var(--switch-off); transition: background-color 120ms var(--ease);
    }
    .switch span {
      position: absolute; top: 2px; left: 2px; width: 14px; height: 14px; border-radius: 50%; background: var(--switch-knob);
      box-shadow: 0 1px 2px color-mix(in srgb, var(--shade) 40%, transparent); transition: transform 120ms var(--ease);
    }
    .switch[aria-checked='true'] { background: var(--accent-fill); }
    .switch[aria-checked='true'] span { transform: translateX(14px); }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    @media (prefers-reduced-motion: reduce) { .switch, .switch span, input, textarea { transition: none; } }
  `,
})
export class BoardSettingsComponent implements OnInit, OnDestroy {
  /** A project's overrides; omit for the global defaults. */
  readonly workspaceId = input<string | undefined>(undefined);

  private readonly store = inject(WorkspaceStore);
  private readonly linked = inject(LinkedService);
  private readonly injector = inject(Injector);
  /** A linked pair has one page: the remote's side opens the Mac's. */
  protected readonly ws = computed(() => {
    const id = this.workspaceId();
    return id && this.linked.homeOf(id);
  });
  private readonly project = computed(() => this.store.workspaces().find((w) => w.id === this.ws() && !w.connectionId));
  protected readonly link = computed(() => this.project()?.link ?? null);
  /** Asked for only once linked: they need both machines. */
  private get shared(): SharedSettingsService {
    return this.injector.get(SharedSettingsService);
  }
  protected readonly online = computed(() => !!this.link() && this.injector.get(LinkService).online(this.ws()!)());
  private readonly far = computed(() => (this.link() ? this.shared.remote(this.ws()!)() : null));
  protected readonly farRunAtOnce = computed(() => {
    const d = this.drafts()[FAR_KEY];
    return d ?? (this.far()?.['max_concurrent'] as number | undefined) ?? null;
  });
  /** Boards whose tickets merge with nothing run. */
  protected readonly unchecked = computed(() => {
    // Any machine's: an unlinked remote's board is set here too.
    const w = this.store.workspaces().find((x) => x.id === this.ws());
    if (!w || w.isHome || w.isRepo === false) return [];
    const blank = (c: Record<string, unknown> | null) => !!c && !String(c['check_command'] ?? '').trim();
    const out = blank(this.cfg()) ? ['No check command: tickets here merge without hmux running any checks.'] : [];
    const l = this.link();
    if (l && blank(this.far())) out.push(`No check command on ${l.remoteName}: tickets there merge without hmux running any checks.`);
    return out;
  });
  protected readonly describe = (key: string, value: unknown): { label: string; text: string } => {
    const f = this.fields.get(key);
    let text: string;
    if (value === null || value === undefined || value === '') text = 'Not set';
    else if (typeof value === 'boolean') text = value ? 'On' : 'Off';
    else if (Array.isArray(value)) text = value.join(', ');
    else text = (f && this.optionsFor(f).find((o) => o.value === String(value))?.label) ?? String(value).split('\n')[0];
    return { label: f?.label ?? key, text: text.length > 40 ? `${text.slice(0, 40)}…` : text };
  };
  /** The workspace to offer Machines for: one of this Mac's repos, not global defaults. */
  protected readonly linkable = computed(
    () => this.store.workspaces().find((w) => w.id === this.ws() && !w.connectionId && !w.isHome && w.isRepo !== false)?.id,
  );

  protected readonly groups = GROUPS;
  /** A field's choices; the model selects read the current Claude model list. */
  protected optionsFor(f: Field): SelectOption[] {
    if (f.models === 'any') return modelOptions();
    if (f.models === 'named') return modelOptions().filter((o) => o.value !== '');
    return f.options ?? [];
  }
  protected readonly states = STATES;
  protected readonly vars = PROMPT_VARS;

  private readonly api = inject(HmuxApi);
  private readonly data = signal<BoardConfigDto | null>(null);
  protected readonly cfg = computed(() => this.data()?.effective ?? null);
  protected readonly mustAskNote = computed(() => this.data()?.mustAskNote ?? '');
  protected readonly loadError = signal<string | null>(null);
  protected readonly errors = signal<Record<string, string>>({});
  protected readonly state = signal<Record<string, KeyState | undefined>>({});
  /** Text being edited, by key; cleared once it saves. */
  private readonly drafts = signal<Record<string, string>>({});
  protected readonly columnNames = computed(() => {
    const d = this.drafts()['columns'];
    return d !== undefined ? (JSON.parse(d) as string[]) : ((this.cfg()?.['columns'] as string[] | undefined) ?? []);
  });

  private readonly timers = new Map<string, ReturnType<typeof setTimeout>>();
  private readonly fields = new Map<string, Field>(GROUPS.flatMap((g) => g.fields).map((f) => [f.key, f]));
  private destroyed = false;

  private readonly clipboard = inject(PaneClipboard);
  /** Proof's own browser; unknown until asked. */
  protected readonly browser = signal<BrowserStateDto | null>(null);
  protected readonly askingBrowser = signal(false);
  private browserTimer: ReturnType<typeof setTimeout> | undefined;

  ngOnInit(): void {
    this.api.boardConfigGet(this.ws()).then(
      (d) => {
        this.data.set(d);
        if (d.effective['proof_enabled']) void this.watchBrowser();
      },
      (e: unknown) => this.loadError.set(errText(e)),
    );
  }

  ngOnDestroy(): void {
    if (this.timers.has(FAR_KEY)) this.flushFar();
    for (const k of [...this.timers.keys()]) this.flush(this.fields.get(k)!);
    this.destroyed = true;
    clearTimeout(this.browserTimer);
  }

  /** A switch was clicked. Proof asks first when it has no browser to run. */
  protected async flip(key: string, on: boolean): Promise<void> {
    if (key === 'proof_enabled' && on) {
      const b = await this.watchBrowser();
      if (b?.state === 'missing') {
        this.askingBrowser.set(true);
        return;
      }
    }
    await this.commit(key, on);
  }

  protected async download(): Promise<void> {
    this.askingBrowser.set(false);
    this.browser.set({ state: 'installing' });
    try {
      await this.api.proofBrowserInstall(this.ws() ?? '');
    } catch (e) {
      this.browser.set({ state: 'failed', detail: errText(e), command: null });
      return;
    }
    void this.commit('proof_enabled', true);
    this.pollBrowser();
  }

  protected copy(text: string): void {
    this.clipboard.writeText(text).catch(() => {});
  }

  /** Read the browser's state, and keep reading while it downloads. */
  private async watchBrowser(): Promise<BrowserStateDto | null> {
    try {
      const b = await this.api.proofBrowserState(this.ws() ?? '');
      if (this.destroyed) return null;
      this.browser.set(b);
      if (b.state === 'installing') this.pollBrowser();
      return b;
    } catch {
      return null; // the switch still works; the board says why Proof couldn't run
    }
  }

  private pollBrowser(): void {
    clearTimeout(this.browserTimer);
    if (this.destroyed) return;
    this.browserTimer = setTimeout(async () => {
      const b = await this.watchBrowser();
      // Right after Download the thread may not have started yet.
      if (b?.state === 'missing') {
        this.browser.set({ state: 'installing' });
        this.pollBrowser();
      }
    }, 1000);
  }

  /** With Unattended on and no check command, where it takes effect. */
  protected readonly notInForce = computed(() => {
    const c = this.cfg();
    if (!c?.['unattended'] || String(c['check_command'] ?? '').trim()) return '';
    return this.workspaceId()
      ? 'Not in effect here: this workspace needs a check command. Without one, nothing would test a merge.'
      : 'Takes effect in each workspace that has a check command.';
  });

  /** This workspace is not running unattended, whatever is saved. */
  protected readonly offHere = computed(() => !!this.workspaceId() && !!this.notInForce());

  /** With Unattended on, why a conflict can still wait for the owner. */
  protected readonly stillWaits = computed(() => {
    const c = this.cfg();
    if (!c?.['unattended']) return '';
    if (c['merger_for'] === 'off') return 'Conflicts can still wait for you: the merger is off.';
    if (c['merger_show_first']) return 'Conflicts can still wait for you: you see merger results first.';
    return '';
  });

  protected isOverridden(key: string): boolean {
    return this.data()?.overridden.includes(key) ?? false;
  }

  protected selectValue(key: string): string {
    const v = this.cfg()?.[key];
    return typeof v === 'string' || typeof v === 'number' ? String(v) : '';
  }

  protected pick(key: string, value: string): void {
    void this.commit(key, value === '' ? null : this.fields.get(key)?.numeric ? Number(value) : value);
  }

  protected draftOf(key: string): string {
    const d = this.drafts()[key];
    if (d !== undefined) return d;
    const v = this.cfg()?.[key];
    return v == null ? '' : Array.isArray(v) ? v.join(', ') : String(v);
  }

  protected levelOf(key: string): number {
    return Number(this.draftOf(key)) || 0;
  }

  /** Beside "Inherited" there is no room for the second sentence. */
  protected levelNote(key: string): string {
    const n = this.levelOf(key);
    return levelText(n) + (n > 0 && n < 10 && !this.ws() ? ' Harder ones come to you.' : '');
  }

  /** Show a level being dragged over; it saves once let go. */
  protected onDrag(key: string, n: number): void {
    clearTimeout(this.timers.get(key));
    this.timers.delete(key);
    this.setDraft(key, String(n));
  }

  protected notifyHas(s: TicketState): boolean {
    return ((this.cfg()?.['notify_on'] as string[] | undefined) ?? []).includes(s);
  }

  protected toggleNotify(s: TicketState): void {
    const cur = (this.cfg()?.['notify_on'] as TicketState[] | undefined) ?? [];
    const next = cur.includes(s) ? cur.filter((x) => x !== s) : STATES.map((x) => x.value).filter((x) => x === s || cur.includes(x));
    void this.commit('notify_on', next);
  }

  protected reset(key: string): void {
    this.setDraft(key, undefined);
    void this.commit(key, null);
  }

  protected onText(f: Field, value: string): void {
    this.setDraft(f.key, value);
    clearTimeout(this.timers.get(f.key));
    this.timers.set(f.key, setTimeout(() => this.flush(f), DEBOUNCE_MS));
  }

  protected onColumn(i: number, value: string): void {
    const next = [...this.columnNames()];
    next[i] = value;
    this.setDraft('columns', JSON.stringify(next));
    clearTimeout(this.timers.get('columns'));
    this.timers.set('columns', setTimeout(() => this.flushColumns(), DEBOUNCE_MS));
  }

  protected flushColumns(): void {
    this.flush(this.fields.get('columns')!);
  }

  /** Save an edited text/number/columns field now (pause, blur, or close). */
  protected flush(f: Field): void {
    clearTimeout(this.timers.get(f.key));
    this.timers.delete(f.key);
    const draft = this.drafts()[f.key];
    if (draft === undefined) return;
    let value: unknown;
    switch (f.kind) {
      case 'int':
      case 'level':
        value = draft.trim() === '' ? NaN : Number(draft);
        if (!Number.isInteger(value)) {
          this.setError(f.key, 'Enter a whole number.');
          return;
        }
        break;
      case 'sizes': {
        const parts = draft.split(/[\s,]+/).filter(Boolean);
        value = parts.map(Number);
        if (parts.some((p) => !/^\d+$/.test(p))) {
          this.setError(f.key, 'Enter widths as numbers, like 375, 768, 1280.');
          return;
        }
        break;
      }
      case 'opt_text':
        value = draft.trim() === '' ? null : draft;
        break;
      case 'columns':
        value = JSON.parse(draft);
        break;
      default:
        value = draft;
    }
    void this.commit(f.key, value, draft);
  }

  protected onFar(value: string): void {
    this.setDraft(FAR_KEY, value);
    clearTimeout(this.timers.get(FAR_KEY));
    this.timers.set(FAR_KEY, setTimeout(() => this.flushFar(), DEBOUNCE_MS));
  }

  /** The remote's own Run at once; never copied from here. */
  protected flushFar(): void {
    clearTimeout(this.timers.get(FAR_KEY));
    this.timers.delete(FAR_KEY);
    const draft = this.drafts()[FAR_KEY];
    if (draft === undefined) return;
    const n = draft.trim() === '' ? NaN : Number(draft);
    if (!Number.isInteger(n)) {
      this.setError('max_concurrent', 'Enter a whole number.');
      return;
    }
    this.setError('max_concurrent', null);
    this.shared.setRemote(this.ws()!, 'max_concurrent', n).then(
      () => {
        if (this.drafts()[FAR_KEY] === draft) this.setDraft(FAR_KEY, undefined);
      },
      (e: unknown) => {
        const errs = (e as { errors?: { message: string }[] } | null)?.errors;
        this.setError('max_concurrent', errs?.[0]?.message ?? errText(e));
      },
    );
  }

  /** `sent` is the draft text this value came from; it's dropped only if not edited meanwhile. */
  protected async commit(key: string, value: unknown, sent?: string): Promise<void> {
    this.setError(key, null);
    this.setState(key, { kind: 'saving' });
    try {
      const d = await this.api.boardConfigSet(this.ws(), { [key]: value });
      if (this.destroyed) return;
      this.data.set(d);
      if (sent === undefined || this.drafts()[key] === sent) this.setDraft(key, undefined);
      this.setState(key, { kind: 'saved' });
      setTimeout(() => {
        if (!this.destroyed && this.state()[key]?.kind === 'saved') this.setState(key, undefined);
      }, SAVED_MS);
    } catch (e) {
      if (this.destroyed) return;
      this.setState(key, undefined);
      const errs = (e as { errors?: { key: string; message: string }[] } | null)?.errors;
      if (errs?.length) for (const x of errs) this.setError(this.fields.has(x.key) ? x.key : key, x.message);
      else this.setError(key, errText(e));
    }
  }

  private setDraft(key: string, v: string | undefined): void {
    this.drafts.update((d) => {
      const n = { ...d };
      if (v === undefined) delete n[key];
      else n[key] = v;
      return n;
    });
  }

  private setError(key: string, msg: string | null): void {
    this.errors.update((m) => {
      const n = { ...m };
      if (msg === null) delete n[key];
      else n[key] = msg;
      return n;
    });
  }

  private setState(key: string, s: KeyState | undefined): void {
    this.state.update((m) => ({ ...m, [key]: s }));
  }
}
