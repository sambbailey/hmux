import { PhoneAlertsGroupComponent } from './phone-alerts-group.component';
import { NgTemplateOutlet } from '@angular/common';
import { HARNESSES, Harness, HarnessId } from './harness';
import { type ThemeId } from './theme';
import { ThemePickerComponent } from './theme-picker.component';
import {
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  Injector,
  OnDestroy,
  OnInit,
  afterNextRender,
  computed,
  effect,
  inject,
  input,
  linkedSignal,
  output,
  signal,
  untracked,
  viewChild,
  AfterViewInit,
} from '@angular/core';
import { AgentId, AlertSound, FullRunsDto, HarnessModelDto, HmuxApi, HooksStatus, SettingsDto } from './api.service';
import { CLAUDE_TAB_MODES, COMPACT_MAX, COMPACT_MIN, COMPACT_STEP, CONTEXT_WINDOWS, FONT_MAX, FONT_MIN, MAX_ARGS, USAGE_POLL_MINS, validateSettings } from './settings';
import { defaultModelChoices, listedModel } from './model';
import { formatTokens } from './transcript-status';
import { EFFORTS } from './effort';
import { SelectComponent, SelectOption } from './select.component';
import { BoardSettingsComponent } from './board/board-settings.component';
import { SimSettingsComponent } from './sim/sim-settings.component';
import { RemotesPanelComponent } from './remotes-panel.component';
import { RemotePageComponent } from './remote-page.component';
import { SERVER_ICON } from './server-icon.component';
import { ServerPageComponent } from './servers/server-page.component';
import { ServersPanelComponent } from './servers/servers-panel.component';
import { TERMINAL_ICON } from './terminal-icon';
import { Toasts } from './toasts.service';
import { AboutYouSettingsComponent } from './about-you-settings.component';
import { AgentPageComponent, AgentsSettingsComponent } from './agents-settings.component';
import { AgentSetupService, addedAgents } from './agent-setup.service';

const FOCUSABLE = 'button:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])';

const DEBOUNCE_MS = 400;
const SAVED_MS = 1600;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

type SaveState = { kind: 'idle' } | { kind: 'saving' } | { kind: 'saved' } | { kind: 'error'; text: string };

type ModelList = { state: 'idle' | 'loading' } | { state: 'ok'; models: HarnessModelDto[] } | { state: 'error'; kind: string };

type Awake = 'off' | 'working' | 'always';

/** Settings sections, in nav order. */
export const SETTINGS_SECTIONS = [
  { id: 'general', label: 'General' },
  { id: 'agents', label: 'Agents' },
  { id: 'board', label: 'Board' },
  { id: 'simulators', label: 'Simulators' },
  { id: 'remotes', label: 'Remotes' },
  { id: 'servers', label: 'Servers' },
  { id: 'notifications', label: 'Notifications' },
  { id: 'appearance', label: 'Appearance' },
  { id: 'about', label: 'About' },
] as const;
export type SettingsSection = (typeof SETTINGS_SECTIONS)[number]['id'];

/**
 * Settings as a modal dialog over the (still mounted) pane: a nav of
 * sections on the left, the chosen one on the right. Every change saves at
 * once (flags after a short pause). Backdrop click closes; Esc and ⌘, are the
 * app's (window keydown). Focus stays inside while open.
 */
@Component({
  selector: 'hmx-settings-panel',
  imports: [PhoneAlertsGroupComponent, NgTemplateOutlet, SelectComponent, BoardSettingsComponent, SimSettingsComponent, RemotesPanelComponent, RemotePageComponent, ServersPanelComponent, ServerPageComponent, ThemePickerComponent, AboutYouSettingsComponent, AgentPageComponent, AgentsSettingsComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    '(click)': 'onBackdrop($event)',
    '(keydown)': 'byMouse = false; trapTab($event)',
    '(pointerdown)': 'byMouse = true',
  },
  template: `
    <ng-template #harnessPage let-h>
        <div class="group harness-defaults">
          <div class="row">
            <div class="text">
              <div class="label">Default model</div>
              <div class="note">{{ h.autoNote }}</div>
              @if (harnessModelsMessage(h); as msg) {
                <div class="note harness-models-note">{{ msg }}</div>
              }
            </div>
            <hmx-select [ariaLabel]="h.label + ' default model'" [options]="harnessModelOptions(h)" [value]="savedModel(h)"
              (changed)="saveHarness(h.modelKey, $event || null)" />
          </div>
          <div class="row">
            <div class="text">
              <div class="label">Default mode</div>
              <div class="note">{{ h.modeNote }}</div>
            </div>
            @if (h.id === 'local') {
              <div class="hmx-seg" role="radiogroup" [attr.aria-label]="h.label + ' default mode'">
                @for (m of h.modes; track m.value) {
                  <button type="button" role="radio" [attr.aria-checked]="savedMode(h) === m.value" (click)="saveHarness(h.modeKey, m.value)">{{ m.label }}</button>
                }
              </div>
            } @else {
              <hmx-select [ariaLabel]="h.label + ' default mode'" [options]="h.modes" [value]="savedMode(h)"
                (changed)="saveHarness(h.modeKey, $event)" />
            }
          </div>
        </div>
    </ng-template>
    <div
      #dialog
      class="dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="settings-title"
      tabindex="-1"
    >
      <nav class="nav" aria-label="Settings sections">
        <div id="settings-title" class="title">Settings</div>
        @for (s of sections; track s.id) {
          <button
            type="button"
            class="nav-item"
            [class.active]="section() === s.id"
            [attr.aria-current]="section() === s.id ? 'page' : null"
            [title]="s.label"
            (click)="go(s.id)"
          >
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              @switch (s.id) {
                @case ('general') { <path d="M2 4.75h6M12 4.75h2M2 11.25h2M8 11.25h6"/><circle cx="10" cy="4.75" r="1.75"/><circle cx="6" cy="11.25" r="1.75"/> }
                @case ('agents') { <rect x="2.5" y="5" width="11" height="8.25" rx="2.5"/><path d="M8 5V2.5M6 8.4v1.4M10 8.4v1.4M1 8.5v1.5M15 8.5v1.5"/> }
                @case ('board') { <rect x="2" y="2.75" width="3.5" height="10.5" rx="1"/><rect x="6.25" y="2.75" width="3.5" height="7" rx="1"/><rect x="10.5" y="2.75" width="3.5" height="9" rx="1"/> }
                @case ('simulators') { <rect x="4" y="1.75" width="8" height="12.5" rx="1.75"/><path d="M7.2 12h1.6"/> }
                @case ('remotes') { <path [attr.d]="serverIcon"/> }
                @case ('servers') { <path [attr.d]="terminalIcon" fill="currentColor" stroke="none" fill-rule="evenodd"/> }
                @case ('notifications') { <path d="M4 11V7a4 4 0 0 1 8 0v4l1.2 1.5H2.8zM6.5 14h3"/> }
                @case ('appearance') { <rect x="1.75" y="2.75" width="12.5" height="10.5" rx="2"/><path d="M4.5 6.5L6.5 8l-2 1.5M8 10h3"/> }
                @case ('about') { <circle cx="8" cy="8" r="6.25"/><path d="M8 7.25v4M8 4.9v.1"/> }
              }
            </svg>
            <span>{{ s.label }}</span>
          </button>
        }
      </nav>
      <div class="content">
        <header class="head">
          <span class="save-state" [class.err]="save().kind === 'error'" aria-live="polite">
            @switch (save().kind) {
              @case ('saving') { Saving… }
              @case ('saved') { Saved }
              @case ('error') { Could not save: {{ saveError() }} }
            }
          </span>
          <button type="button" class="close" title="Close (Esc)" aria-label="Close settings" (click)="close.emit()">
            <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M1.5 1.5l7 7M8.5 1.5l-7 7" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>
          </button>
        </header>
        <div class="body">
        @switch (section()) {
          @case ('general') {
          <section>
            <h2>General</h2>
            <div class="group">
              <div class="row">
                <div class="text">
                  <div class="label">Keep this Mac awake</div>
                  <div class="note">While working: until a minute after your agents finish. Always: also while hmux is closed. Closing the lid still sleeps the Mac.</div>
                </div>
                <div class="hmx-seg awake" role="radiogroup" aria-label="Keep this Mac awake">
                  @for (o of awakeOptions; track o.value) {
                    <button type="button" role="radio" [attr.aria-checked]="awake() === o.value" (click)="setAwake(o.value)">{{ o.label }}</button>
                  }
                </div>
              </div>
            </div>
            <div class="group full-runs">
              <div class="row">
                <div class="text">
                  <div class="label">Queue full test runs</div>
                  <div class="note">New chats in every workspace on this Mac are told to wait for a turn before running a whole test suite. Tickets always do. Open chats follow after a restart.</div>
                </div>
                <button type="button" role="switch" class="switch" aria-label="Queue full test runs"
                  [attr.aria-checked]="local().queueFullRuns !== false"
                  (click)="patch({ queueFullRuns: local().queueFullRuns === false })"><span></span></button>
              </div>
              <div class="row">
                <div class="text">
                  <div class="label">Full runs at once</div>
                  <div class="note">Chats, tickets and checks share these. Each one after the first can take about 20 GB of disk for hmux’s own checks.</div>
                  @if (fullRuns(); as r) {
                    @if (r.fromEnv) {
                      <div class="note">Set to {{ r.runs }} by HMUX_FULL_RUNS in hmux’s environment, which wins over this setting.</div>
                    } @else if (r.note) {
                      <div class="note">{{ r.note }}</div>
                    }
                  }
                  @if (fullRunsError(); as e) {
                    <div class="field-error" role="alert">Could not read it: {{ e }}</div>
                  }
                </div>
                @if (fullRuns(); as r) {
                  <div class="stepper" role="group" aria-label="Full runs at once">
                    <button type="button" aria-label="Fewer full runs at once"
                      [disabled]="r.fromEnv || runsShown() <= 1"
                      (click)="setRuns(runsShown() - 1)">−</button>
                    <span class="font-value" aria-live="polite">{{ runsShown() }}</span>
                    <button type="button" aria-label="More full runs at once"
                      [disabled]="r.fromEnv || runsShown() >= r.max"
                      (click)="setRuns(runsShown() + 1)">+</button>
                  </div>
                }
              </div>
            </div>
          </section>
          }
          @case ('agents') {
          <section>
          @if (!agent()) {
            <h2>Agents</h2>
            <hmx-agents-settings [added]="added()" (open)="openAgent($event)" (signIn)="signIn.emit($event)" />
          } @else {
          <hmx-agent-page [id]="agent()!" (back)="backToAgents()" (signIn)="signIn.emit(agent()!)">
          @switch (agent()) {
          @case ('claude') {
            <h3 class="sub">Claude Code</h3>
            <div class="group use-default-settings">
              <div class="row">
                <div class="text">
                  <div class="label">Use default settings</div>
                  <div class="note">
                    Claude tabs load your Claude Code settings, plugins, skills, hooks and CLAUDE.md, and start with your
                    default model, effort and permission mode. Applies to new and restarted tabs.
                  </div>
                </div>
                <button type="button" role="switch" class="switch" aria-label="Use default settings"
                  [attr.aria-checked]="local().useDefaultSettings !== false"
                  (click)="patch({ useDefaultSettings: local().useDefaultSettings === false })"><span></span></button>
              </div>
            </div>
            <div class="group">
              <div class="row stack">
                <label for="flags" class="label">Extra <code>claude</code> flags</label>
                <input
                  id="flags"
                  class="flags"
                  type="text"
                  spellcheck="false"
                  autocomplete="off"
                  autocapitalize="off"
                  placeholder="--dangerously-skip-permissions"
                  [attr.maxlength]="maxArgs + 1"
                  [attr.aria-invalid]="argsError() ? 'true' : null"
                  aria-describedby="flags-note"
                  [value]="argsDraft()"
                  (input)="onArgsInput($any($event.target).value)"
                  (blur)="flushArgs()"
                />
                <code class="preview">claude{{ argsDraft().trim() ? ' ' + argsDraft().trim() : '' }}{{ modelFlag() }}</code>
                @if (argsError(); as e) {
                  <div class="field-error" role="alert">{{ e }}</div>
                }
                <div id="flags-note" class="note">Applies to new and restarted agents.</div>
              </div>
              <div class="row">
                <div class="text">
                  <div class="label">Default model</div>
                  <div class="note">For new Claude Code and Claude tabs. A restart keeps a Claude Code agent's last model; a <code>--model</code> flag above wins.</div>
                </div>
                <hmx-select
                  ariaLabel="Default model"
                  [options]="defaultModelOptions()"
                  [value]="local().defaultModel ?? ''"
                  (changed)="patch({ defaultModel: $event || null })"
                />
              </div>
              <div class="row">
                <div class="text">
                  <div class="label">Claude tab effort</div>
                  @if (local().useDefaultSettings !== false) { <div class="note">Follows your Claude Code settings</div> }
                </div>
                <hmx-select ariaLabel="Claude tab effort" [disabled]="local().useDefaultSettings !== false" [options]="tabEffortOptions" [value]="local().claudeEffort ?? ''"
                  (changed)="patch({ claudeEffort: $event || undefined })" />
              </div>
              <div class="row">
                <div class="text">
                  <div class="label">Claude tab mode</div>
                  @if (local().useDefaultSettings !== false) { <div class="note">Follows your Claude Code settings</div> }
                </div>
                <hmx-select ariaLabel="Claude tab mode" [disabled]="local().useDefaultSettings !== false" [options]="tabModeOptions" [value]="local().claudeMode ?? 'default'"
                  (changed)="patch({ claudeMode: $event })" />
              </div>
            </div>
            <div class="group">
              <div class="row">
                <div class="text">
                  <div class="label hooks-state">
                    @if (hooks(); as h) {
                      <span class="mark" [class.ok]="h.installed"></span>{{ h.installed ? 'Installed' : 'Not installed' }}
                    } @else {
                      Checking…
                    }
                  </div>
                  @if (hooks()?.devBuild) {
                    <div class="note dev-hooks">Dev build: uses the hooks installed by hmux. Install hmux to get agent status here.</div>
                  }
                  <div class="note path" [title]="hooks()?.settingsPath ?? ''">
                    {{ hooks()?.settingsPath ?? 'hmux adds hooks to Claude Code’s settings so it can see agent status.' }}
                  </div>
                  @if (hooksError(); as e) {
                    <div class="field-error" role="alert">{{ e }}</div>
                  }
                </div>
                <button
                  type="button"
                  class="reinstall"
                  [disabled]="reinstalling() || !!hooks()?.devBuild"
                  [title]="hooks()?.devBuild ? 'Dev builds never change Claude Code’s settings' : ''"
                  (click)="reinstall()"
                >
                  {{ reinstalling() ? 'Reinstalling…' : 'Reinstall hooks' }}
                </button>
              </div>
            </div>
            <div class="group statusline">
              <div class="row">
                <div class="text">
                  <div class="label">Use hmux statusline</div>
                  <div class="note">
                    Shows folder, branch, model, context and plan usage in Claude Code, and feeds the usage meter.
                    Your current statusline is saved and restored when you turn this off.
                  </div>
                  @if (hooks()?.devBuild) {
                    <div class="note dev-statusline">Dev build: never changes Claude Code’s settings. Turn this on in hmux.</div>
                  } @else if (showUsageHint()) {
                    <div class="note usage-hint">
                      The usage meter stays hidden until hmux sees your plan usage. Turn this on, or pipe your own
                      statusline’s input to <code>hmux-hook usage</code>.
                    </div>
                  }
                </div>
                <button type="button" role="switch" class="switch" aria-label="Use hmux statusline"
                  [disabled]="!!hooks()?.devBuild"
                  [attr.aria-checked]="local().hmuxStatusline" (click)="patch({ hmuxStatusline: !local().hmuxStatusline })"><span></span></button>
              </div>
            </div>
            <div class="group skill">
              <div class="row">
                <div class="text">
                  <div class="label">Teach Claude about hmux terminals</div>
                  <div class="note">
                    Adds a Claude Code skill so agents can open, read and type into terminal tabs in their
                    workspace with <code>hmux term</code>.
                  </div>
                  @if (hooks()?.devBuild) {
                    <div class="note">Dev build: never changes Claude Code’s config. Turn this on in hmux.</div>
                  }
                </div>
                <button type="button" role="switch" class="switch" aria-label="Teach Claude about hmux terminals"
                  [disabled]="!!hooks()?.devBuild"
                  [attr.aria-checked]="local().hmuxSkill" (click)="patch({ hmuxSkill: !local().hmuxSkill })"><span></span></button>
              </div>
              <div class="row">
                <div class="text">
                  <div class="label">Agents can use linked terminals</div>
                  <div class="note">
                    An agent can see and type into a terminal you link to it. Tabs that are open now get this after a restart.
                  </div>
                </div>
                <button type="button" role="switch" class="switch" aria-label="Agents can use linked terminals"
                  [attr.aria-checked]="local().agentTerminals !== false" (click)="patch({ agentTerminals: local().agentTerminals === false })"><span></span></button>
              </div>
            </div>
            <div class="group auto-compact">
              <div class="row">
                <div class="text">
                  <div class="label">Auto-compact long conversations</div>
                  <div class="note">
                    Claude can compact during a turn. If a turn ends at the threshold, hmux sends <code>/compact</code>,
                    never twice in a row. A chat picks up changes when it next starts or reconnects to a new process.
                  </div>
                </div>
                <button type="button" role="switch" class="switch" aria-label="Auto-compact long conversations"
                  [attr.aria-checked]="local().autoCompact !== false" (click)="patch({ autoCompact: local().autoCompact === false })"><span></span></button>
              </div>
              <div class="row">
                <div class="text"><div class="label">Compact at</div><div class="note">Percent of the context window.</div></div>
                <div class="stepper" role="group" aria-label="Auto-compact threshold">
                  <button type="button" aria-label="Lower the auto-compact threshold"
                    [disabled]="local().autoCompact === false || compactAt() <= compactMin"
                    (click)="patch({ autoCompactThreshold: compactAt() - compactStep })">−</button>
                  <span class="compact-value" aria-live="polite">{{ compactAt() }}%</span>
                  <button type="button" aria-label="Raise the auto-compact threshold"
                    [disabled]="local().autoCompact === false || compactAt() >= compactMax"
                    (click)="patch({ autoCompactThreshold: compactAt() + compactStep })">+</button>
                </div>
              </div>
              <div class="row">
                <div class="text"><div class="label">Context window</div><div class="note">{{ autoWindowNote() }}</div></div>
                <div class="hmx-seg" role="radiogroup" aria-label="Context window">
                  @for (o of windowOptions; track o.label) {
                    <button type="button" role="radio" [attr.aria-checked]="(local().contextWindow ?? null) === o.value"
                      (click)="patch({ contextWindow: o.value })">{{ o.label }}</button>
                  }
                </div>
              </div>
            </div>
            <div class="group agent-teams">
              <div class="row">
                <div class="text">
                  <div class="label">Agent teams</div>
                  <div class="note">
                    Claude Code tabs show each teammate as its own tab. In Claude tabs the lead can start teammates that
                    stay around, message each other and share a task list. Applies to new and restarted agents.
                  </div>
                </div>
                <button type="button" role="switch" class="switch" aria-label="Agent teams"
                  [attr.aria-checked]="local().agentTeams" (click)="patch({ agentTeams: !local().agentTeams })"><span></span></button>
              </div>
              <div class="row">
                <div class="text">
                  <div class="label">Agent folders</div>
                  <div class="note">
                    Where subagents and teammates work. A worktree is a separate git checkout on its own branch; workspaces
                    that aren't git repos always use the workspace folder.
                  </div>
                </div>
                <hmx-select ariaLabel="Agent folders" [options]="agentFolderOptions" [value]="local().agentFolders"
                  (changed)="patch({ agentFolders: $any($event) })" />
              </div>
            </div>
            <div class="group usage-poll">
              <div class="row">
                <div class="text">
                  <div class="label">Show usage in the title bar</div>
                  <div class="note">The session and week rings at the top right. Off also stops checking usage.</div>
                </div>
                <button type="button" role="switch" class="switch" aria-label="Show usage in the title bar"
                  [attr.aria-checked]="local().usageMeter" (click)="patch({ usageMeter: !local().usageMeter })"><span></span></button>
              </div>
              <div class="row">
                <div class="text">
                  <div class="label">Check usage in the background</div>
                  <div class="note">
                    Asks Claude Code for your plan usage so the meter stays fresh while idle. No model turn, no quota
                    used. Checks every 5 minutes when hmux is in the background.
                  </div>
                </div>
                <button type="button" role="switch" class="switch" aria-label="Check usage in the background"
                  [attr.aria-checked]="local().usageBackground" (click)="patch({ usageBackground: !local().usageBackground })"><span></span></button>
              </div>
              <div class="row">
                <div class="text">
                  <div class="label">Check usage every</div>
                  <div class="note">While hmux is the active app or the usage card is open.</div>
                </div>
                <hmx-select
                  ariaLabel="Check usage every"
                  [options]="usagePollOptions"
                  [value]="'' + local().usagePollMins"
                  (changed)="patch({ usagePollMins: +$event })"
                />
              </div>
            </div>
            <hmx-about-you-settings (findRules)="findRules.emit()" />
          }
          @case ('codex') { <ng-container [ngTemplateOutlet]="harnessPage" [ngTemplateOutletContext]="{ $implicit: harnesses.codex }" /> }
          @case ('grok') { <ng-container [ngTemplateOutlet]="harnessPage" [ngTemplateOutletContext]="{ $implicit: harnesses.grok }" /> }
          @case ('local') {
            <p class="note">Chats with a model on this Mac, through Ollama and OpenCode. Nothing you type leaves this Mac.</p>
            <ng-container [ngTemplateOutlet]="harnessPage" [ngTemplateOutletContext]="{ $implicit: harnesses.local }" />
          }
          }
          </hmx-agent-page>
          }
          </section>
          }
          @case ('board') {
          <section>
            <h2>Board</h2>
            <div class="group board-scope">
              <div class="row">
                <div class="text">
                  <div class="label">Settings for</div>
                  <div class="note">
                    @if (boardScope()) { This workspace’s overrides. “Reset” returns a setting to the inherited value (your global defaults, else the built-in default). }
                    @else { Defaults for every workspace. A workspace can override any of them. }
                  </div>
                </div>
                <hmx-select ariaLabel="Board settings for" [options]="scopeOptions()" [value]="boardScope()" (changed)="boardScope.set($event)" />
              </div>
            </div>
            @for (k of [boardScope()]; track k) {
              <hmx-board-settings [workspaceId]="k || undefined" />
            }
          </section>
          }
          @case ('simulators') {
          <section>
            <h2>Simulators</h2>
            <hmx-sim-settings [show]="local().showSimulators !== false" (showChange)="patch({ showSimulators: $event })" [agents]="local().agentSimulators !== false" (agentsChange)="patch({ agentSimulators: $event })" />
          </section>
          }
          @case ('notifications') {
          <section>
            <h2>Notifications</h2>
            <div class="group">
              <div class="row">
                <div class="text"><div class="label">Show banners</div><div class="note">When an agent needs you or finishes, or a command ends. The Dock badge is unaffected.</div></div>
                <button type="button" role="switch" class="switch" aria-label="Show banners"
                  [attr.aria-checked]="local().banners" (click)="patch({ banners: !local().banners })"><span></span></button>
              </div>
              <div class="row" [class.off]="!local().banners">
                <div class="text"><div class="label">Play sound</div><div class="note">With each banner or in-app toast (once per burst). Commands have their own sound.</div></div>
                <button type="button" role="switch" class="switch" aria-label="Play sound"
                  [attr.aria-checked]="local().sound" (click)="patch({ sound: !local().sound })"><span></span></button>
              </div>
              <div class="row" [class.off]="!local().banners || !local().sound">
                <div class="text"><div class="label">Sound</div><div class="note">{{ local().sound ? 'Plays as you pick it.' : 'Turn on Play sound to choose.' }}</div></div>
                <div class="hmx-seg" role="radiogroup" aria-label="Alert sound">
                  @for (o of soundOptions; track o.value) {
                    <button type="button" role="radio" [attr.aria-checked]="(local().alertSound ?? 'pop') === o.value" [disabled]="!local().sound" (click)="pickSound(o.value)">{{ o.label }}</button>
                  }
                </div>
              </div>
            </div>
            <hmx-phone-alerts-group />
          </section>
          }
          @case ('appearance') {
          <section>
            <h2>Appearance</h2>
            <div class="group">
              <div class="row stack">
                <div class="text"><div class="label">Theme</div><div class="note">Colours across hmux, including terminals. Hover to preview. Claude Code tabs pick it up when (re)started.</div></div>
                <hmx-theme-picker
                  [value]="local().theme"
                  [pair]="{ dark: local().themeDark ?? 'dark', light: local().themeLight ?? 'light' }"
                  (changed)="patch({ theme: $event })"
                  (pairChanged)="patch({ themeDark: $event.dark, themeLight: $event.light })"
                  (previewed)="themePreview.emit($event)"
                  (previewEnded)="themePreview.emit(null)"
                />
              </div>
              <div class="row">
                <div class="text"><div class="label">Font size</div><div class="note">Text size across hmux, including terminals.</div></div>
                <div class="stepper" role="group" aria-label="Font size">
                  <button type="button" aria-label="Decrease font size" [disabled]="local().fontSize <= fontMin"
                    (click)="patch({ fontSize: local().fontSize - 1 })">−</button>
                  <span class="font-value" aria-live="polite">{{ local().fontSize }} pt</span>
                  <button type="button" aria-label="Increase font size" [disabled]="local().fontSize >= fontMax"
                    (click)="patch({ fontSize: local().fontSize + 1 })">+</button>
                </div>
              </div>
            </div>
          </section>
          }
          @case ('remotes') {
          <section>
          @if (!remote()) {
            <h2>Remotes</h2>
            <hmx-remotes-panel (open)="openRemote($event)" />
          } @else {
            <hmx-remote-page [id]="remote()!" [failedLate]="remoteFailed" (back)="backToRemotes()" />
          }
          </section>
          }
          @case ('servers') {
          <section>
          @if (!server()) {
            <h2>Servers</h2>
            <hmx-servers-panel (open)="openServerPage($event)" (signIn)="openServer.emit($event)" />
          } @else {
            <hmx-server-page [id]="server()!" (back)="backToServers()" (signIn)="openServer.emit($event)" />
          }
          </section>
          }
          @case ('about') {
          <section>
            <h2>About</h2>
            <div class="group">
              <div class="row">
                <div class="label">hmux</div>
                <span class="version">{{ version() ? 'v' + version() : '—' }}</span>
              </div>
              <div class="row">
                <div class="label">File icons</div>
                <span class="credit">vscode-icons team, CC BY-SA 4.0</span>
              </div>
            </div>
          </section>
          }
        }
        </div>
      </div>
    </div>
  `,
  styles: `
    /* The host is the backdrop (shared .hmx-modal-backdrop values): the pane stays mounted and visible behind it. */
    :host {
      position: fixed; inset: 0; z-index: 100; display: grid; place-items: center;
      padding: 32px; box-sizing: border-box; background: color-mix(in srgb, var(--shade) 55%, transparent);
      animation: fade-in 140ms var(--ease);
    }
    /* :where: weaker than the shared .hmx-seg button styles. */
    :where(button) { font: inherit; color: inherit; cursor: default; }
    .dialog {
      display: flex; width: min(max(1000px, 82vw), 1400px, 100%); height: min(max(720px, 84vh), 1000px, 100%); overflow: hidden;
      background: var(--sidebar-bg); border: 1px solid var(--border); border-radius: 14px;
      box-shadow: 0 24px 64px color-mix(in srgb, var(--shade) 50%, transparent), 0 2px 8px color-mix(in srgb, var(--shade) 30%, transparent);
      outline: none; animation: pop-in 160ms var(--ease);
    }
    @keyframes fade-in { from { opacity: 0; } to { opacity: 1; } }
    @keyframes pop-in { from { opacity: 0; transform: scale(0.98); } to { opacity: 1; transform: none; } }
    .nav {
      flex: none; width: 220px; box-sizing: border-box; padding: 16px 10px; overflow: auto;
      display: flex; flex-direction: column; gap: 2px;
      background: var(--nav-bg); border-right: 1px solid var(--hairline);
      user-select: none; -webkit-user-select: none;
    }
    .title { padding: 4px 10px 12px; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .nav-item {
      display: flex; align-items: center; gap: 10px; min-height: 32px; padding: 0 10px; border: none;
      border-radius: 6px; background: transparent; color: var(--text-2); text-align: left;
      transition: background-color 120ms var(--ease), color 120ms var(--ease);
    }
    .nav-item svg { flex: none; color: var(--text-3); }
    .nav-item:hover { background: var(--hover); color: var(--text); }
    .nav-item.active { background: var(--selected); color: var(--text); }
    .nav-item.active svg { color: var(--text-2); }
    .content { flex: 1; min-width: 0; display: flex; flex-direction: column; }
    .head {
      flex: none; display: flex; align-items: center; gap: 8px; min-height: 44px; padding: 0 10px 0 28px;
      user-select: none; -webkit-user-select: none;
    }
    .save-state { flex: 1; text-align: right; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .save-state.err { color: var(--danger); }
    .close {
      flex: none; display: grid; place-items: center; width: 26px; height: 26px; padding: 0;
      border: none; border-radius: 6px; background: transparent; color: var(--text-2);
    }
    .close:hover { background: var(--hover); color: var(--text); }
    .body { flex: 1; min-height: 0; overflow: auto; padding: 0 28px 28px; }
    section { max-width: clamp(640px, 52vw, 880px); }
    .board-scope { margin-bottom: 20px; }
    h2 {
      margin: 0 0 10px 2px; font-size: calc(11px * var(--text-scale, 1)); font-weight: 600; color: var(--text-3);
      text-transform: uppercase; letter-spacing: 0.06em;
    }
    h3.sub { margin: 0 0 8px 2px; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .group { background: var(--surface); border: 1px solid var(--hairline); border-radius: 8px; }
    .group + .group { margin-top: 12px; }
    .row {
      display: flex; align-items: center; justify-content: space-between; gap: 16px;
      min-height: 40px; box-sizing: border-box; padding: 10px 12px;
    }
    .awake { flex: none; white-space: nowrap; }
    .row + .row { border-top: 1px solid var(--hairline); }
    .row.stack { flex-direction: column; align-items: stretch; gap: 6px; }
    .row.off .text { opacity: 0.55; }
    .text { min-width: 0; }
    .label { color: var(--text); }
    .note { margin-top: 2px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .row.stack .note { margin-top: 0; }
    .path { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    code, .flags, .path, .version { font-family: ui-monospace, 'SF Mono', Menlo, monospace; font-size: calc(12px * var(--text-scale, 1)); }
    .label code { font-size: calc(12px * var(--text-scale, 1)); }
    input {
      color: var(--text); background: var(--input-bg); border: 1px solid var(--field-border); border-radius: 6px;
      padding: 6px 8px; outline: none; transition: border-color 120ms var(--ease), box-shadow 120ms var(--ease);
    }
    input:focus { border-color: var(--focus-border); box-shadow: 0 0 0 3px var(--focus-ring); }
    input[aria-invalid='true'] { border-color: var(--danger); }
    .preview { color: var(--text-2); overflow-wrap: anywhere; }
    .field-error { font-size: calc(12px * var(--text-scale, 1)); color: var(--danger); }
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
    .switch:disabled { opacity: 0.4; }
    .stepper { flex: none; display: flex; align-items: center; border: 1px solid var(--field-border); border-radius: 6px; overflow: hidden; }
    .stepper button { width: 26px; min-height: 24px; padding: 0; border: none; background: transparent; color: var(--text-2); font-size: calc(14px * var(--text-scale, 1)); }
    .stepper button:hover:not(:disabled) { background: var(--hover); color: var(--text); }
    .stepper button:disabled { color: var(--text-3); opacity: 0.5; }
    .font-value { min-width: 44px; text-align: center; font-variant-numeric: tabular-nums; border-inline: 1px solid var(--hairline); line-height: calc(24px * var(--text-scale, 1)); }
    .hooks-state { display: flex; align-items: center; gap: 6px; }
    .mark { width: 8px; height: 8px; border-radius: 50%; background: var(--st-needs-you); }
    .mark.ok { background: var(--st-done); }
    .reinstall {
      flex: none; padding: 4px 10px; border-radius: 6px; border: 1px solid var(--field-border);
      background: var(--selected); transition: background-color 120ms var(--ease);
    }
    .reinstall:hover:not(:disabled) { background: var(--button-hover); }
    .reinstall:disabled { color: var(--text-3); }
    .version, .credit { color: var(--text-2); }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    @media (prefers-reduced-motion: reduce) {
      :host, .dialog { animation: none; }
      .nav-item, .close { transition: none; }
      .switch, .switch span, input, .reinstall { transition: none; }
    }
    /* A narrow window: the nav is its icons; their names stay for screen readers. */
    @media (max-width: 760px) {
      :host { padding: 12px; }
      .nav { width: 52px; padding: 12px 8px; }
      .title, .nav-item span { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
      .head { padding-left: 14px; }
      .body { padding: 0 14px 28px; }
    }
  `,
})
export class SettingsPanelComponent implements OnInit, AfterViewInit, OnDestroy {
  /** Settings › Notifications › Sound: hmux's own chimes, or the macOS sounds. */
  protected readonly soundOptions: { value: AlertSound; label: string }[] = [
    { value: 'pop', label: 'Pop' },
    { value: 'knock', label: 'Knock' },
    { value: 'system', label: 'macOS' },
  ];

  protected readonly awakeOptions: { value: Awake; label: string }[] = [
    { value: 'off', label: 'Off' },
    { value: 'working', label: 'While working' },
    { value: 'always', label: 'Always' },
  ];
  protected readonly awake = computed<Awake>(() => {
    const s = this.local();
    return s.keepAwake === false ? 'off' : s.keepAwakeAlways ? 'always' : 'working';
  });

  protected setAwake(v: Awake): void {
    this.patch({ keepAwake: v !== 'off', keepAwakeAlways: v === 'always' });
  }

  /** This Mac's number of full test runs at once, as last saved; null until read. */
  protected readonly fullRuns = signal<FullRunsDto | null>(null);
  protected readonly fullRunsError = signal<string | null>(null);
  /** The number pressed and not saved yet. */
  private readonly runsDraft = signal<number | null>(null);
  protected readonly runsShown = computed(() => this.runsDraft() ?? this.fullRuns()?.runs ?? 1);
  private runsSeq = 0;

  /** Save the number of full runs at once; the last press wins. */
  protected async setRuns(runs: number): Promise<void> {
    const seq = ++this.runsSeq;
    this.runsDraft.set(runs);
    clearTimeout(this.savedTimer);
    this.save.set({ kind: 'saving' });
    try {
      const saved = await this.api.setFullRuns(runs);
      if (seq !== this.runsSeq || this.destroyed) return;
      this.fullRuns.set(saved);
      this.runsDraft.set(null);
      this.save.set({ kind: 'saved' });
      this.savedTimer = setTimeout(() => this.save.set({ kind: 'idle' }), SAVED_MS);
    } catch (e) {
      if (seq !== this.runsSeq || this.destroyed) return;
      this.runsDraft.set(null);
      this.save.set({ kind: 'error', text: errText(e) });
    }
  }

  /** Pick a sound and play it, so the choice is heard as it is made. */
  protected pickSound(sound: AlertSound): void {
    if ((this.local().alertSound ?? 'pop') !== sound) this.patch({ alertSound: sound });
    void this.api.previewAlertSound(sound).catch(() => {});
  }

  /** The app's last saved settings; the panel's view resets to them when they change. */
  readonly settings = input.required<SettingsDto>();
  readonly version = input<string | null>(null);
  /** A save succeeded (newest only). */
  readonly saved = output<SettingsDto>();
  readonly close = output<void>();
  /** Agents › Claude › About you › Find rules. */
  readonly findRules = output<void>();
  /** A theme being previewed from the picker (arrow keys; not saved), or null to drop it. */
  readonly themePreview = output<ThemeId | null>();
  /** Log in to an agent, in a Terminal tab. */
  readonly signIn = output<AgentId>();
  /** Servers: open a terminal on this one, to sign in there. */
  readonly openServer = output<string>();
  /** The section to open on (default General). */
  readonly initialSection = input<SettingsSection | undefined>(undefined);
  /** With the section `agents`: the agent whose page to open on. */
  readonly initialAgent = input<AgentId | undefined>(undefined);
  /** Projects for the Board section's picker. */
  readonly workspaces = input<{ id: string; name: string }[]>([]);
  /** The project the Board section opens on; unset means Global defaults. */
  readonly initialBoardWorkspace = input<string | undefined>(undefined);

  protected readonly fontMin = FONT_MIN;
  protected readonly compactMin = COMPACT_MIN;
  protected readonly compactMax = COMPACT_MAX;
  protected readonly compactStep = COMPACT_STEP;
  protected readonly compactAt = computed(() => this.local().autoCompactThreshold ?? 90);
  /** Settings › Context window: Auto (Claude Code's own window), or a size. */
  protected readonly windowOptions: { value: number | null; label: string }[] = [
    { value: null, label: 'Auto' },
    ...CONTEXT_WINDOWS.map((w) => ({ value: w, label: formatTokens(w) })),
  ];
  /** Windows terminal Claude tabs reported, by model id. */
  protected readonly seenWindows = signal<Record<string, number>>({});
  protected readonly autoWindowNote = computed(() => {
    const seen = Object.entries(this.seenWindows())
      .map(([id, w]) => `${listedModel(id)?.label ?? id}: ${formatTokens(w)}`)
      .join(', ');
    const auto = 'Auto: Claude Code’s own window, or the one you saved in it.';
    return seen ? `${auto} Models report ${seen}.` : auto;
  });
  protected readonly fontMax = FONT_MAX;
  protected readonly maxArgs = MAX_ARGS;
  protected readonly defaultModelOptions = computed<SelectOption[]>(() =>
    defaultModelChoices().map((m) => ({ value: m.value ?? '', label: m.label })),
  );
  protected readonly tabEffortOptions: SelectOption[] = [{ value: '', label: 'Not set' }, ...EFFORTS.map((e) => ({ value: e.value, label: e.label }))];
  protected readonly agentFolderOptions: SelectOption[] = [
    { value: 'same', label: 'Same folder' },
    { value: 'lead', label: 'Lead decides' },
    { value: 'always', label: 'Own worktree' },
  ];
  protected readonly tabModeOptions: SelectOption[] = CLAUDE_TAB_MODES.map((m) => ({ value: m.value, label: m.label }));
  protected readonly harnesses = HARNESSES;
  /** Each agent page's model list: loaded when the page first shows. */
  protected readonly harnessLists = signal<Record<HarnessId, ModelList>>({ codex: { state: 'idle' }, grok: { state: 'idle' }, local: { state: 'idle' } });
  protected savedModel(h: Harness): string {
    // Local has no Auto: unset is the first model Ollama lists.
    const list = this.harnessLists()[h.id];
    const first = h.id === 'local' && list.state === 'ok' ? list.models[0]?.id : undefined;
    return this.local()[h.modelKey] ?? first ?? '';
  }
  protected savedMode(h: Harness): string {
    return this.local()[h.modeKey] ?? h.defaultMode;
  }
  protected saveHarness(key: Harness['modelKey'] | Harness['modeKey'], value: string | null): void {
    this.patch({ [key]: value });
  }
  /** Per agent: Auto first, then its models; a saved model it doesn't list (or can't be asked for) stays selectable. */
  private readonly modelOptions = computed(() => {
    const of = (h: Harness): SelectOption[] => {
      const l = this.harnessLists()[h.id];
      const models = l.state === 'ok' ? l.models : [];
      const saved = this.local()[h.modelKey];
      const auto = h.id === 'local' ? [] : [{ value: '', label: 'Auto' }];
      const opts: SelectOption[] = [...auto, ...models.map((m) => ({ value: m.id, label: m.name }))];
      if (saved && !models.some((m) => m.id === saved)) opts.push({ value: saved, label: saved });
      return opts;
    };
    return { codex: of(HARNESSES.codex), grok: of(HARNESSES.grok), local: of(HARNESSES.local) };
  });
  protected harnessModelOptions(h: Harness): SelectOption[] {
    return this.modelOptions()[h.id];
  }
  protected harnessModelsMessage(h: Harness): string {
    const l = this.harnessLists()[h.id];
    if (l.state === 'loading') return `Loading ${h.label} models…`;
    if (l.state !== 'error') return '';
    // Local's list comes from Ollama: these say nothing about OpenCode.
    if (h.id === 'local' && l.kind === 'not_running') return 'Ollama isn’t running, so the model list isn’t available.';
    if (h.id === 'local' && l.kind === 'not_installed') return "Ollama isn't installed, so the model list isn't available.";
    if (l.kind === 'not_installed') return `${h.missing.title.slice(0, -1)}, so the model list isn't available.`;
    if (l.kind === 'not_logged_in') return `Log in with \`${h.login}\` to see ${h.label} models.`;
    return `Couldn't load ${h.label} models.`;
  }
  protected readonly usagePollOptions: SelectOption[] = USAGE_POLL_MINS.map((m) => ({ value: '' + m, label: `${m} min` }));
  /** ` --model <alias>` the preview adds for the default model, unless the flags pick one. */
  protected readonly modelFlag = computed(() => {
    const m = this.local().defaultModel;
    return m && !/(^|\s)--model(=|\s|$)/.test(this.argsDraft()) ? ` --model ${m}` : '';
  });

  private readonly api = inject(HmuxApi);
  private readonly injector = inject(Injector);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly dialog = viewChild.required<ElementRef<HTMLElement>>('dialog');
  private readonly toasts = inject(Toasts);
  protected readonly sections = SETTINGS_SECTIONS;
  protected readonly serverIcon = SERVER_ICON;
  protected readonly terminalIcon = TERMINAL_ICON;
  /** The section shown on the right. */
  readonly section = signal<SettingsSection>('general');
  /** Agents: whose page shows; null is the list. */
  protected readonly agent = signal<AgentId | null>(null);
  /** Remotes: whose page shows; null is the list. */
  protected readonly remote = signal<string | null>(null);
  /** Servers: whose page shows; null is the list. */
  protected readonly server = signal<string | null>(null);
  protected readonly added = computed(() => addedAgents(this.settings()));
  /** Board section scope: '' is the global defaults, else a workspace id. */
  protected readonly boardScope = signal('');
  protected readonly scopeOptions = computed<SelectOption[]>(() => [
    { value: '', label: 'Global defaults' },
    ...this.workspaces().map((w) => ({ value: w.id, label: w.name })),
  ]);
  /** What the controls show: the saved settings plus an in-flight change. */
  protected readonly local = linkedSignal(() => this.settings());
  /** The flags field text. Kept while being edited so a save landing mid-typing can't clobber it. */
  protected readonly argsDraft = linkedSignal<SettingsDto, string>({
    source: this.settings,
    computation: (s, prev) => (prev && this.argsDirty ? prev.value : s.claudeArgs),
  });
  protected readonly argsError = signal<string | null>(null);
  protected readonly save = signal<SaveState>({ kind: 'idle' });
  protected readonly saveError = computed(() => {
    const s = this.save();
    return s.kind === 'error' ? s.text : '';
  });
  protected readonly hooks = signal<HooksStatus | null>(null);
  protected readonly hooksError = signal<string | null>(null);
  protected readonly reinstalling = signal(false);
  /** Whether plan usage was ever observed (null until known). */
  protected readonly usageSeen = signal<boolean | null>(null);
  /** No usage yet and our statusline is off: say how to get the meter. */
  protected readonly showUsageHint = computed(() => this.usageSeen() === false && !this.local().hmuxStatusline);

  private argsDirty = false;
  private argsTimer?: ReturnType<typeof setTimeout>;
  private savedTimer?: ReturnType<typeof setTimeout>;
  private seq = 0;
  private destroyed = false;

  constructor() {
    const setup = inject(AgentSetupService);
    effect((onCleanup) => {
      if (this.section() === 'agents') onCleanup(untracked(() => setup.watch()));
    });
  }

  ngOnInit(): void {
    document.addEventListener('focusin', this.keepFocus, true);
    const section = this.initialSection();
    if (section) this.section.set(section);
    if (section === 'agents') this.showAgent(this.initialAgent() ?? null);
    if (section === 'board') this.boardScope.set(this.initialBoardWorkspace() ?? '');
    this.api.hooksStatus().then(
      (h) => this.hooks.set(h),
      (e: unknown) => this.hooksError.set(`Could not check hooks: ${errText(e)}`),
    );
    Promise.resolve()
      .then(() => this.api.getFullRuns())
      .then(
        (r) => this.fullRuns.set(r),
        (e: unknown) => this.fullRunsError.set(errText(e)),
      );
    Promise.resolve()
      .then(() => this.api.getContextWindows())
      .then(
        (w) => this.seenWindows.set(w ?? {}),
        () => {},
      );
    Promise.resolve()
      .then(() => this.api.getUsage())
      .then(
        (u) => this.usageSeen.set(u != null),
        () => this.usageSeen.set(null),
      );
  }

  ngAfterViewInit(): void {
    this.dialog().nativeElement.focus({ preventScroll: true });
  }

  ngOnDestroy(): void {
    document.removeEventListener('focusin', this.keepFocus, true);
    // Closing within the debounce still saves what was typed.
    this.flushArgs();
    this.destroyed = true;
    clearTimeout(this.savedTimer);
  }

  /** Show a section (a pending flags edit saves first: its field is going away). */
  go(id: SettingsSection, agent: AgentId | null = null, boardWorkspace?: string): void {
    this.flushArgs();
    if (boardWorkspace) this.boardScope.set(boardWorkspace);
    this.section.set(id);
    this.remote.set(null);
    this.server.set(null);
    this.showAgent(agent);
  }

  private showAgent(id: AgentId | null): void {
    this.agent.set(id);
    if (id && id !== 'claude') this.loadModels(id);
  }

  protected openAgent(id: AgentId): void {
    this.showAgent(id);
    this.focusNext('hmx-agent-page .hmx-back');
  }

  /** From an agent's page to the list, on that agent's row. */
  protected backToAgents(): void {
    const id = this.agent();
    this.flushArgs();
    this.showAgent(null);
    this.focusNext(`[data-agent="${id}"] button`);
  }

  protected openRemote(id: string): void {
    this.remote.set(id);
    this.focusNext('hmx-remote-page .hmx-back');
  }

  /** From a remote's page to the list, on its row (gone if it was removed: then the dialog). */
  protected backToRemotes(): void {
    const id = this.remote();
    this.remote.set(null);
    this.focusNext(`[data-remote="${id}"] button`);
  }

  protected openServerPage(id: string): void {
    this.server.set(id);
    this.focusNext('hmx-server-page .hmx-back');
  }

  /** From a server's page to the list, on its row. */
  protected backToServers(): void {
    const id = this.server();
    this.server.set(null);
    this.focusNext(`[data-server="${id}"] button`);
  }

  /** A remote's page was left while it saved: say it failed in the header, or in a toast once Settings is closed. */
  protected readonly remoteFailed = (text: string): void => {
    if (this.destroyed) return this.toasts.show(`Could not save ${text}`);
    clearTimeout(this.savedTimer);
    this.save.set({ kind: 'error', text });
  };

  /** The last press was the mouse's: WebKit would ring a button focused from code. */
  protected byMouse = false;

  /** Focus what the next render draws (the focused button is about to go); after a mouse press, the dialog. */
  private focusNext(selector: string): void {
    const next = this.byMouse ? null : selector;
    afterNextRender(() => ((next && this.el.nativeElement.querySelector<HTMLElement>(next)) || this.dialog().nativeElement).focus({ preventScroll: !next }), { injector: this.injector });
  }

  /** Ask an agent for its models (once per successful load; a failure is retried on the next visit). */
  private loadModels(id: HarnessId): void {
    const st = this.harnessLists()[id].state;
    if (st === 'loading' || st === 'ok') return;
    const set = (l: ModelList) => !this.destroyed && this.harnessLists.update((all) => ({ ...all, [id]: l }));
    set({ state: 'loading' });
    (id === 'local' ? this.api.localModels() : this.api.harnessModels(id)).then(
      (models) => set({ state: 'ok', models }),
      (e: unknown) => set({ state: 'error', kind: errText(e) }),
    );
  }

  /** A click on the dimmed backdrop (not the dialog) closes. */
  protected onBackdrop(e: MouseEvent): void {
    if (e.target === this.el.nativeElement) this.close.emit();
  }

  /** Tab / ⇧Tab cycle within the dialog. */
  protected trapTab(e: KeyboardEvent): void {
    if (e.key !== 'Tab') return;
    const items = this.focusables();
    if (items.length === 0) return;
    const first = items[0];
    const last = items[items.length - 1];
    const active = document.activeElement;
    if (e.shiftKey && (active === first || active === this.dialog().nativeElement)) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && active === last) {
      e.preventDefault();
      first.focus();
    }
  }

  /** Focus that lands outside the dialog (a click behind it, a stray script) comes back. */
  private readonly keepFocus = (e: FocusEvent): void => {
    const t = e.target as Node | null;
    if (t && !this.el.nativeElement.contains(t)) this.dialog().nativeElement.focus({ preventScroll: true });
  };

  private focusables(): HTMLElement[] {
    return Array.from(this.dialog().nativeElement.querySelectorAll<HTMLElement>(FOCUSABLE));
  }

  protected onArgsInput(value: string): void {
    this.argsDirty = true;
    this.argsDraft.set(value);
    clearTimeout(this.argsTimer);
    this.argsTimer = setTimeout(() => this.flushArgs(), DEBOUNCE_MS);
  }

  /** Save a pending flags edit now (debounce fired, blur, or close). */
  protected flushArgs(): void {
    clearTimeout(this.argsTimer);
    this.argsTimer = undefined;
    if (!this.argsDirty) return;
    const claudeArgs = this.argsDraft();
    const err = validateSettings({ ...this.local(), claudeArgs });
    this.argsError.set(err);
    if (err) return;
    this.argsDirty = false;
    if (claudeArgs !== this.local().claudeArgs) void this.patch({ claudeArgs });
  }

  async patch(change: Partial<SettingsDto>): Promise<void> {
    const next = { ...this.local(), ...change };
    const err = validateSettings(next);
    if (err) {
      this.save.set({ kind: 'error', text: err });
      return;
    }
    const seq = ++this.seq;
    this.local.set(next);
    clearTimeout(this.savedTimer);
    this.save.set({ kind: 'saving' });
    try {
      const saved = await this.api.updateSettings(next);
      if (seq !== this.seq || this.destroyed) return;
      this.save.set({ kind: 'saved' });
      this.savedTimer = setTimeout(() => this.save.set({ kind: 'idle' }), SAVED_MS);
      this.saved.emit(saved);
    } catch (e) {
      if (seq !== this.seq || this.destroyed) return;
      this.save.set({ kind: 'error', text: errText(e) });
      if ('claudeArgs' in change) this.argsError.set(errText(e));
      this.local.set(this.settings());
    }
  }

  protected async reinstall(): Promise<void> {
    this.reinstalling.set(true);
    this.hooksError.set(null);
    try {
      this.hooks.set(await this.api.reinstallHooks());
    } catch (e) {
      this.hooksError.set(`Could not reinstall hooks: ${errText(e)}`);
    } finally {
      this.reinstalling.set(false);
    }
  }
}
