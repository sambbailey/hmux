import {
  Component,
  ElementRef,
  Injector,
  afterNextRender,
  afterRenderEffect,
  OnDestroy,
  OnInit,
  computed,
  effect,
  inject,
  signal,
  viewChild,
} from '@angular/core';
import { NgTemplateOutlet } from '@angular/common';
import { AgentDto, AgentKind, HoottyApi, SettingsDto, StateDto, WorkspaceDto } from './api.service';
import { TerminalPaneComponent } from './terminal-pane.component';
import { statusLabel } from './status';
import { AgentMenuAction, AgentMenuService } from './agent-menu.service';
import { WorkspaceMenuService } from './workspace-menu.service';
import { WorkspaceRailComponent } from './workspace-rail.component';
import { matchShortcut } from './shortcuts';
import { SettingsPanelComponent } from './settings-panel.component';
import { DEFAULT_SETTINGS } from './settings';

/** Matches the backend limit (hootty-core `MAX_AGENT_NAME`). */
const MAX_NAME = 40;

const COLORS: Record<string, string> = {
  running: 'var(--st-running)',
  needs_you: 'var(--st-needs-you)',
  done: 'var(--st-done)',
  idle: 'var(--st-idle)',
  stopped: 'var(--st-stopped)',
};

/** macOS gets an overlay title bar (see tauri.conf.json): the tabs clear its traffic lights. */
const IS_MAC = typeof navigator !== 'undefined' && /Mac/.test(navigator.platform || navigator.userAgent);

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** "/Users/me/Dev/x" -> "~/Dev/x" (also /home/me). Other paths unchanged. */
export function tildePath(path: string): string {
  return path.replace(/^\/(?:Users|home)\/[^/]+(?=\/|$)/, '~');
}

/** Typing in a real text field (inline rename) owns the keyboard; xterm's helper textarea does not. */
function typingInField(el: Element | null): boolean {
  if (el instanceof HTMLInputElement) return true;
  return el instanceof HTMLTextAreaElement && !el.classList.contains('xterm-helper-textarea');
}

@Component({
  selector: 'app-root',
  imports: [NgTemplateOutlet, TerminalPaneComponent, WorkspaceRailComponent, SettingsPanelComponent],
  host: { '[class.mac]': 'mac', '[class.barred]': 'mac || !!workspace()' },
  template: `
    <!-- Kind icon (Claude ✳ or Terminal >_) with the status dot on its corner. -->
    <ng-template #kindIcon let-a>
      <span class="kind" [class.shell]="a.kind === 'shell'">
        @if (a.kind === 'shell') {
          <svg class="ic-shell" width="14" height="14" viewBox="0 0 16 16" aria-hidden="true">
            <path d="M2.5 4l4 4-4 4M8.5 12.5h5.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
          </svg>
        } @else {
          <svg class="ic-claude" width="14" height="14" viewBox="0 0 16 16" aria-hidden="true">
            <path d="M8 1.25v4.25M8 10.5v4.25M1.25 8H5.5M10.5 8h4.25M3.2 3.2l3 3M9.8 9.8l3 3M12.8 3.2l-3 3M6.2 9.8l-3 3" fill="none" stroke="#d97757" stroke-width="1.9" stroke-linecap="round"/>
          </svg>
        }
        @if (showDot(a)) {
          <span class="dot" [class.pulse]="a.status === 'needs_you'" [style.background]="color(a.status)"></span>
        }
      </span>
    </ng-template>
    @if (mac || workspace()) {
      <!-- Title bar: window controls (macOS) then the selected project's agent tabs. -->
      <div class="chrome" data-tauri-drag-region>
        @if (workspace(); as w) {
          <div class="tabs-wrap" data-tauri-drag-region>
          <div
            #strip
            class="tabs"
            role="tablist"
            aria-label="Agents"
            data-tauri-drag-region
            [class.fade-l]="stripScroll()?.atStart === false"
            [class.fade-r]="stripScroll()?.atEnd === false"
            (scroll)="measureStrip()"
            (wheel)="onStripWheel($event)"
          >
            @for (a of w.agents; track a.id; let i = $index) {
              <div
                class="tab"
                role="presentation"
                [class.selected]="a.id === selectedId()"
                [class.editing]="editingId() === a.id"
                [title]="tabTitle(a, i)"
                (click)="pickAgent(a.id)"
                (dblclick)="editingId.set(a.id)"
                (contextmenu)="openMenu($event, a)"
              >
                <ng-container *ngTemplateOutlet="kindIcon; context: { $implicit: a }" />
                @if (editingId() === a.id) {
                  <input
                    #rename
                    class="rename"
                    aria-label="Agent name"
                    [value]="a.name"
                    [attr.maxlength]="maxName"
                    (click)="$event.stopPropagation()"
                    (dblclick)="$event.stopPropagation()"
                    (keydown.enter)="commitRename(a, rename.value)"
                    (keydown.escape)="cancelRename()"
                    (blur)="commitRename(a, rename.value)"
                  />
                } @else {
                  <button
                    type="button"
                    class="tab-btn"
                    role="tab"
                    [attr.aria-selected]="a.id === selectedId()"
                  >
                    <span class="name">{{ a.name }}</span>
                    <span class="sr">{{ statusText(a) }}</span>
                  </button>
                  <button
                    type="button"
                    class="close"
                    tabindex="-1"
                    [attr.aria-label]="'Remove ' + a.name"
                    title="Remove agent"
                    (click)="$event.stopPropagation(); closeTab(a)"
                    (dblclick)="$event.stopPropagation()"
                  >
                    <svg width="8" height="8" viewBox="0 0 8 8" aria-hidden="true"><path d="M1 1l6 6M7 1L1 7" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/></svg>
                  </button>
                }
              </div>
            }
          </div>
          @if (stripScroll(); as sc) {
            <div class="scroll-ind" aria-hidden="true">
              <div class="thumb" [style.left.%]="sc.left" [style.width.%]="sc.width"></div>
            </div>
          }
          </div>
          <button
            type="button"
            class="icon-btn new"
            title="New agent (⌘T) or terminal (⇧⌘T)"
            aria-label="New agent"
            aria-haspopup="menu"
            (click)="openNewMenu()"
          >
            <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M6 1.5v9M1.5 6h9" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>
          </button>
        }
      </div>
    }
    @if (!workspace()) {
      <div class="create">
        <img class="brand" src="icon.png" width="48" height="48" alt="" />
        <h1>Hootty</h1>
        <p class="lede">Choose a project folder to start running Claude Code agents in it.</p>
        <button type="button" class="primary" (click)="addWorkspace()">Choose folder…</button>
        @if (error(); as e) {
          <div class="error">{{ e }}</div>
        }
      </div>
    } @else {
      <div class="layout">
        <hty-workspace-rail
          data-tauri-drag-region
          [workspaces]="workspaces()"
          [selectedId]="workspace()!.id"
          [settingsOpen]="settingsOpen()"
          (select)="pickWorkspace($event)"
          (add)="addWorkspace()"
          (openSettings)="toggleSettings()"
          (reorder)="reorder($event)"
          (contextMenu)="openWorkspaceMenu($event)"
        />
        <main>
          @if (error(); as e) {
            <div class="error">{{ e }}</div>
          }
          <header class="pane-head">
            @if (selectedAgent(); as a) {
              <ng-container *ngTemplateOutlet="kindIcon; context: { $implicit: a }" />
              <span class="pane-name">{{ a.name }}</span>
              @if (showDot(a)) {
                <span class="pane-status" [class.attn]="a.status === 'needs_you'">{{ label(a.status) }}</span>
              }
            }
            <span class="project" [class.lead]="!selectedAgent()">
              <svg class="folder" width="14" height="12" viewBox="0 0 16 14" aria-hidden="true">
                <path d="M1 2.5A1.5 1.5 0 0 1 2.5 1h3.6l1.6 1.8h5.8A1.5 1.5 0 0 1 15 4.3v7.2a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 1 11.5z" fill="#5aa9f0"/>
                <path d="M1 4.6h14v6.9a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 1 11.5z" fill="#7cc0fb"/>
              </svg>
              @if (editingWsId() === workspace()!.id) {
                <input
                  #wsRename
                  class="ws-rename"
                  aria-label="Project name"
                  [value]="workspace()!.name"
                  [attr.maxlength]="maxName"
                  (keydown.enter)="commitWsRename(workspace()!, wsRename.value)"
                  (keydown.escape)="cancelWsRename()"
                  (blur)="commitWsRename(workspace()!, wsRename.value)"
                />
              } @else {
                <span class="ws-name">{{ workspace()!.name }}</span>
              }
              <span class="ws-path" [title]="workspace()!.path">{{ tilde(workspace()!.path) }}</span>
            </span>
          </header>
          @if (selectedAgent(); as a) {
            <div class="pane-body">
              @for (k of [paneKey(a.id)]; track k) {
                <hty-terminal-pane #pane [agentId]="a.id" [fontSize]="settings().fontSize" />
              }
            </div>
          } @else {
            <div class="empty">
              <svg class="glyph" width="40" height="40" viewBox="0 0 40 40" aria-hidden="true">
                <rect x="4.75" y="8.75" width="30.5" height="22.5" rx="5" fill="none" stroke="currentColor" stroke-width="1.5"/>
                <path d="M11 16l4 3.5-4 3.5M18 23h9" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
              </svg>
              @if (workspace()!.agents.length === 0) {
                <h2>No agents yet</h2>
                <p>Start a Claude Code agent in {{ workspace()!.name }}.</p>
                <div class="actions">
                  <button type="button" class="primary" (click)="newAgent()">New Agent</button>
                  <button type="button" class="secondary" (click)="newAgent('shell')">New Terminal</button>
                </div>
              } @else {
                <h2>No agent selected</h2>
                <p>Choose an agent tab above.</p>
              }
            </div>
          }
        </main>
      </div>
      @if (settingsOpen()) {
        <hty-settings-panel
          [settings]="settings()"
          [version]="version()"
          (saved)="settings.set($event)"
          (close)="settingsOpen.set(false)"
        />
      }
    }
  `,
  styles: [
    `
      :host { display: block; position: relative; box-sizing: border-box; height: 100%; color: var(--text); background: var(--pane-bg); }
      /* A 52px title bar spans the window; on macOS the traffic lights sit
         in it (trafficLightPosition y 28.5 → centre 26 = half of 52). */
      :host(.barred) { padding-top: 52px; }
      .chrome {
        position: absolute; inset: 0 0 auto 0; height: 52px; box-sizing: border-box;
        background: var(--sidebar-bg); border-bottom: 1px solid rgba(0, 0, 0, 0.55);
        display: flex; align-items: center; gap: 4px; padding: 0 12px;
        user-select: none; -webkit-user-select: none; white-space: nowrap; overflow: hidden;
      }
      /* Clear of the traffic lights (x 20 + ~60pt). */
      :host(.mac) .chrome { padding-left: 88px; }
      .layout { display: flex; height: 100%; }
      hty-workspace-rail { flex: none; }
      button { font: inherit; color: inherit; cursor: default; }

      /* Agent tabs: they keep their size and the strip scrolls instead. The
         native scrollbar is an auto-hiding overlay on macOS, so a drawn
         indicator (and edge fades) show that more tabs exist. */
      .tabs-wrap { position: relative; flex: 0 1 auto; min-width: 0; height: 100%; display: flex; }
      .tabs {
        flex: 1; min-width: 0; height: 100%; box-sizing: border-box;
        display: flex; align-items: center; gap: 2px;
        overflow: auto hidden; overscroll-behavior-x: contain; scrollbar-width: none;
        --fl: #000; --fr: #000;
        mask-image: linear-gradient(to right, var(--fl), #000 28px, #000 calc(100% - 28px), var(--fr));
      }
      .tabs::-webkit-scrollbar { display: none; }
      .tabs.fade-l { --fl: transparent; }
      .tabs.fade-r { --fr: transparent; }
      .scroll-ind {
        position: absolute; left: 4px; right: 4px; bottom: 3px; height: 3px; border-radius: 2px;
        pointer-events: none;
      }
      .thumb {
        position: absolute; top: 0; height: 100%; border-radius: 2px;
        background: rgba(255, 255, 255, 0.16); transition: background-color 120ms var(--ease);
      }
      .tabs-wrap:hover .thumb { background: rgba(255, 255, 255, 0.3); }
      .tab {
        --tab-bg: var(--sidebar-bg);
        position: relative; flex: none; box-sizing: border-box;
        display: flex; align-items: center; gap: 8px;
        height: 32px; min-width: 120px; max-width: 240px; padding: 0 6px 0 12px;
        border: 1px solid transparent; border-radius: 8px; color: var(--text-2);
        transition: background-color 120ms var(--ease), color 120ms var(--ease), border-color 120ms var(--ease);
      }
      .tab:hover { --tab-bg: #2e2f32; background: var(--hover); color: var(--text); }
      .tab.selected {
        --tab-bg: var(--surface); background: var(--surface); color: var(--text);
        border-color: rgba(255, 255, 255, 0.08); box-shadow: 0 1px 2px rgba(0, 0, 0, 0.35);
      }
      .tab:has(.tab-btn:focus-visible) { outline: 2px solid var(--accent); outline-offset: -1px; }
      .tab-btn {
        flex: 1; min-width: 0; height: 100%; padding: 0; border: none; background: none; outline: none;
        display: flex; align-items: center; text-align: left;
      }
      .tab .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
      .tab.selected .name { font-weight: 500; }
      .sr {
        position: absolute; width: 1px; height: 1px; overflow: hidden;
        clip: rect(0 0 0 0); clip-path: inset(50%); white-space: nowrap;
      }
      .close {
        flex: none; display: grid; place-items: center; width: 18px; height: 18px; padding: 0;
        border: none; border-radius: 5px; background: transparent; color: var(--text-3);
        opacity: 0; transition: opacity 120ms var(--ease), background-color 120ms var(--ease), color 120ms var(--ease);
      }
      .tab:hover .close, .tab.selected .close { opacity: 1; }
      .close:hover { background: var(--selected); color: var(--text); }
      .tab.editing { padding-right: 8px; }
      .rename {
        flex: 1; min-width: 0; padding: 2px 4px; margin: 0 -4px; font-size: inherit;
        border-radius: 4px; user-select: text; -webkit-user-select: text;
      }
      .icon-btn {
        display: grid; place-items: center; width: 28px; height: 28px; padding: 0; flex: none;
        border: none; border-radius: 7px; background: transparent; color: var(--text-2);
        transition: background-color 120ms var(--ease), color 120ms var(--ease);
      }
      .icon-btn:hover { background: var(--hover); color: var(--text); }
      .icon-btn:active { background: var(--selected); }
      .new { margin-left: 2px; }
      /* No colour transition: the dot must change with its label, not after it. */
      .dot { width: 8px; height: 8px; border-radius: 50%; flex: none; }
      .kind { position: relative; flex: none; display: grid; place-items: center; width: 14px; height: 14px; }
      .kind svg { display: block; }
      .kind.shell { color: var(--text-2); }
      /* The status dot sits on the icon's corner, cut out of the tab surface. */
      .kind .dot {
        position: absolute; right: -3px; bottom: -3px; width: 7px; height: 7px;
        box-shadow: 0 0 0 2px var(--tab-bg, var(--pane-bg));
      }
      .pulse { animation: pulse 1.6s ease-in-out infinite; }
      @keyframes pulse { 0%, 100% { opacity: 1; } 50% { opacity: 0.35; } }

      /* Pane */
      main { flex: 1; min-width: 0; min-height: 0; height: 100%; display: flex; flex-direction: column; background: var(--pane-bg); }
      .pane-head {
        flex: none; display: flex; align-items: center; gap: 8px; box-sizing: border-box;
        height: 36px; padding: 0 16px; border-bottom: 1px solid var(--hairline);
        user-select: none; -webkit-user-select: none; white-space: nowrap; overflow: hidden;
      }
      .pane-name { flex: 0 1 auto; min-width: 24px; font-weight: 600; color: var(--text); overflow: hidden; text-overflow: ellipsis; }
      .pane-status { flex: none; color: var(--text-3); font-size: 12px; }
      .pane-status.attn { color: var(--st-needs-you); font-weight: 500; }
      .project { flex: 0 1000 auto; min-width: 0; display: flex; align-items: center; gap: 6px; margin-left: 12px; }
      .project.lead { margin-left: 0; }
      .folder { flex: none; }
      .ws-name { flex: none; font-size: 12px; font-weight: 500; color: var(--text-2); }
      .ws-rename { width: 180px; padding: 1px 4px; margin: 0 -4px; font-size: 12px; font-weight: 500; border-radius: 4px; user-select: text; -webkit-user-select: text; }
      .ws-path { min-width: 0; font-size: 12px; color: var(--text-3); overflow: hidden; text-overflow: ellipsis; }
      .pane-body { flex: 1; min-height: 0; padding: 8px 12px 8px 16px; animation: fade-in 160ms var(--ease); }
      @keyframes fade-in { from { opacity: 0; } to { opacity: 1; } }

      /* Empty states */
      .empty {
        flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center;
        gap: 8px; padding: 24px; text-align: center; user-select: none; -webkit-user-select: none;
      }
      .glyph { color: var(--text-3); margin-bottom: 4px; }
      .empty h2 { margin: 0; font-size: 15px; font-weight: 600; color: var(--text); }
      .empty p { margin: 0 0 8px; color: var(--text-2); }
      .actions { display: flex; gap: 8px; }
      .secondary {
        padding: 6px 12px; border-radius: 6px; border: 1px solid var(--field-border); background: transparent;
        color: var(--text); font-weight: 500; transition: background-color 120ms var(--ease);
      }
      .secondary:hover { background: var(--hover); }
      .secondary:active { background: var(--selected); }
      .secondary:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }

      /* Create workspace */
      .create {
        display: flex; flex-direction: column; gap: 12px; box-sizing: border-box;
        width: 380px; max-width: calc(100vw - 32px); padding: 24px; border-radius: 12px;
        background: var(--sidebar-bg); border: 1px solid var(--hairline);
        box-shadow: 0 12px 40px rgba(0, 0, 0, 0.35);
        position: absolute; top: 50%; left: 50%; transform: translate(-50%, -50%);
      }
      .create h1 { margin: 0; font-size: 20px; font-weight: 600; letter-spacing: -0.01em; }
      .brand { display: block; margin-bottom: 4px; }
      .lede { margin: -4px 0 4px; color: var(--text-2); text-wrap: pretty; }
      input {
        font: inherit; font-size: 13px; color: var(--text); background: #1a1a1c;
        border: 1px solid var(--field-border); border-radius: 6px; padding: 6px 8px; outline: none;
        transition: border-color 120ms var(--ease), box-shadow 120ms var(--ease);
      }
      input:focus { border-color: var(--accent); box-shadow: 0 0 0 3px rgba(76, 141, 255, 0.25); }
      .primary {
        padding: 6px 12px; border-radius: 6px; border: none; background: var(--accent-fill); color: #fff;
        font-weight: 500; transition: background-color 120ms var(--ease);
      }
      .create .primary { margin-top: 4px; padding: 8px 12px; align-self: stretch; }
      .primary:hover { background: #3a78e8; }
      .primary:active { background: #2860c4; }
      .icon-btn:focus-visible, .close:focus-visible, .primary:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
      .error { flex: none; color: var(--danger); white-space: pre-wrap; padding: 6px 16px; font-size: 12px; border-bottom: 1px solid var(--hairline); }
      .create .error { border: none; }
      .create .error { padding: 0; }
      @media (prefers-reduced-motion: reduce) {
        .pulse, .pane-body { animation: none; }
        * { transition: none !important; }
      }
    `,
  ],
})
export class AppComponent implements OnInit, OnDestroy {
  private readonly api = inject(HoottyApi);
  private readonly menu = inject(AgentMenuService);
  private readonly wsMenu = inject(WorkspaceMenuService);
  readonly maxName = MAX_NAME;
  /** Agent whose name is being edited inline. */
  readonly editingId = signal<string | null>(null);
  /** Workspace whose name is being edited inline (pane header). */
  readonly editingWsId = signal<string | null>(null);
  /** Bumped per agent on restart so its pane remounts and re-attaches. */
  private readonly paneGen = signal<Record<string, number>>({});
  private readonly renameRef = viewChild<ElementRef<HTMLInputElement>>('rename');
  private readonly wsRenameRef = viewChild<ElementRef<HTMLInputElement>>('wsRename');
  private readonly stripRef = viewChild<ElementRef<HTMLElement>>('strip');
  /** The mounted terminal pane: focus goes back to it when settings closes. */
  private readonly paneRef = viewChild<{ focus(): void }>('pane');
  private readonly injector = inject(Injector);
  private stripObserver: ResizeObserver | null = null;
  /** Tab strip overflow: thumb position/size in % of the strip, or null when it all fits. */
  readonly stripScroll = signal<{ left: number; width: number; atStart: boolean; atEnd: boolean } | null>(null);
  readonly workspaces = signal<WorkspaceDto[]>([]);
  readonly selectedWorkspaceId = signal<string | null>(null);
  /** Selected agent of the selected workspace. */
  readonly selectedId = signal<string | null>(null);
  readonly error = signal<string | null>(null);
  readonly version = signal<string | null>(null);
  /** Settings is a modal over the pane (which stays mounted behind it). */
  readonly settingsOpen = signal(false);
  readonly settings = signal<SettingsDto>({ ...DEFAULT_SETTINGS });
  /** The workspace on screen: the selected one, else the first (never a stale id). */
  readonly workspace = computed(() => {
    const list = this.workspaces();
    const id = this.selectedWorkspaceId();
    return list.find((w) => w.id === id) ?? list[0] ?? null;
  });
  readonly selectedAgent = computed(() => {
    const id = this.selectedId();
    return this.workspace()?.agents.find((a) => a.id === id) ?? null;
  });
  readonly mac = IS_MAC;
  /** Last-selected agent per workspace (seeded from the backend's lastAgentId). */
  private lastAgent: Record<string, string> = {};
  /** A focus-agent event that arrived before the state did. */
  private pendingFocus: string | null = null;
  /** Orders getState refetches: only the newest one is applied. */
  private stateSeq = 0;
  /** Workspace whose removal is in flight (its agent-removed events must not select a sibling). */
  private removingWs: string | null = null;
  /** Latest agent-status per agent, tagged with the refetch seq current when it arrived. */
  private readonly liveStatus = new Map<string, { status: string; seq: number }>();
  private unlisteners: (() => void)[] = [];
  private destroyed = false;

  constructor() {
    // Focus and select an inline rename field when it appears.
    effect(() => {
      const el = this.renameRef()?.nativeElement ?? this.wsRenameRef()?.nativeElement;
      if (el) {
        el.focus();
        el.select();
      }
    });
    // Settings closing hands the keyboard back to the terminal behind it.
    let wasOpen = false;
    afterRenderEffect(() => {
      const open = this.settingsOpen();
      if (wasOpen && !open) this.paneRef()?.focus();
      wasOpen = open;
    });
    // Keep the selected tab in view when the strip overflows (⌥⌘N, banners).
    afterRenderEffect(() => {
      this.selectedId();
      const tab = this.stripRef()?.nativeElement.querySelector<HTMLElement>('.tab.selected');
      this.workspace();
      tab?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
      this.measureStrip();
    });
    afterNextRender(() => {
      if (typeof ResizeObserver === 'undefined') return;
      this.stripObserver = new ResizeObserver(() => this.measureStrip());
      effect(
        () => {
          this.stripObserver?.disconnect();
          const el = this.stripRef()?.nativeElement;
          if (el) this.stripObserver?.observe(el);
        },
        { injector: this.injector },
      );
    });
  }

  async ngOnInit(): Promise<void> {
    // Capture phase: runs before xterm's textarea handlers see the key.
    window.addEventListener('keydown', this.onKeydown, true);
    const subs = await Promise.all([
      this.api.onAgentStatus((e) => this.setStatus(e.agentId, e.status)),
      this.api.onFocusAgent((e) => this.focusAgent(e.agentId)),
      this.api.onAgentRemoved((e) => this.dropAgent(e.agentId)),
      this.api.onAgentUpdated((e) => this.patchAgent(e.agentId, { name: e.name })),
      this.api.onWorkspacesChanged(() => void this.refetch()),
      this.api.onWorkspaceRemoved((e) => this.dropWorkspace(e.workspaceId)),
      this.api.onSettingsChanged((s) => this.settings.set(s)),
    ]);
    if (this.destroyed) subs.forEach((u) => u());
    else this.unlisteners.push(...subs);
    this.api.appVersion().then((v) => this.version.set(v), () => {});
    // Defaults until (or if never) loaded: a missing settings file is not an error.
    this.api.getSettings().then((s) => this.settings.set(s), () => {});
    await this.refetch();
  }

  ngOnDestroy(): void {
    this.destroyed = true;
    window.removeEventListener('keydown', this.onKeydown, true);
    this.stripObserver?.disconnect();
    this.unlisteners.forEach((u) => u());
  }

  color(status: string): string {
    return COLORS[status] ?? 'var(--st-idle)';
  }

  label(status: string): string {
    return statusLabel(status);
  }

  tilde(path: string): string {
    return tildePath(path);
  }

  /** Select an agent and remember it as its workspace's last agent. */
  select(id: string | null): void {
    this.selectedId.set(id);
    const ws = id ? this.workspaceOf(id) : null;
    if (ws && id) this.lastAgent[ws.id] = id;
  }

  /** Recompute the drawn scroll indicator for the tab strip. */
  measureStrip(): void {
    const el = this.stripRef()?.nativeElement;
    if (!el || el.scrollWidth <= el.clientWidth + 1) {
      if (this.stripScroll()) this.stripScroll.set(null);
      return;
    }
    const { scrollLeft, scrollWidth, clientWidth } = el;
    const next = {
      left: (scrollLeft / scrollWidth) * 100,
      width: (clientWidth / scrollWidth) * 100,
      atStart: scrollLeft <= 1,
      atEnd: scrollLeft + clientWidth >= scrollWidth - 1,
    };
    const cur = this.stripScroll();
    if (!cur || Object.entries(next).some(([k, v]) => cur[k as keyof typeof next] !== v)) this.stripScroll.set(next);
  }

  /** A plain mouse wheel scrolls the strip sideways. */
  onStripWheel(e: WheelEvent): void {
    const el = e.currentTarget as HTMLElement;
    if (Math.abs(e.deltaY) <= Math.abs(e.deltaX) || el.scrollWidth <= el.clientWidth) return;
    e.preventDefault();
    el.scrollLeft += e.deltaY;
  }

  /** Shells have no needs-you/done states: they show a dot only when stopped. */
  showDot(agent: AgentDto): boolean {
    return agent.kind !== 'shell' || agent.status === 'stopped';
  }

  /** Status in words: Claude agents their status, shells "Terminal" (or Stopped). */
  statusText(agent: AgentDto): string {
    return this.showDot(agent) ? statusLabel(agent.status) : 'Terminal';
  }

  /** Tab tooltip: name, status and its ⌥⌘N shortcut (first nine only). */
  tabTitle(agent: AgentDto, index: number): string {
    const key = index < 9 ? ` · ⌥⌘${index + 1}` : '';
    return `${agent.name} — ${this.statusText(agent)}${key}`;
  }

  /** + button: native menu of Claude Code (⌘T) and Terminal (⇧⌘T). */
  openNewMenu(): void {
    this.menu
      .showNew((kind) => void this.newAgent(kind))
      .catch((e: unknown) => this.error.set(`Could not open menu: ${errText(e)}`));
  }

  /** Tab ×: same as the menu's Remove (confirm first). */
  closeTab(agent: AgentDto): Promise<void> {
    return this.onMenuAction('remove', agent);
  }

  /** Tab click: show it (closing settings). */
  pickAgent(id: string): void {
    this.settingsOpen.set(false);
    this.select(id);
  }

  /** Rail tile click: show it (closing settings, even for the tile already shown). */
  pickWorkspace(id: string): void {
    this.settingsOpen.set(false);
    this.switchWorkspace(id);
  }

  toggleSettings(): void {
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.settingsOpen.update((o) => !o);
  }

  /** Show another workspace. Its agents keep running; only the pane re-attaches. */
  switchWorkspace(id: string): void {
    if (id === this.workspace()?.id || !this.workspaces().some((w) => w.id === id)) return;
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.error.set(null);
    this.selectedWorkspaceId.set(id);
    this.selectedId.set(this.agentFor(id));
    this.api
      .selectWorkspace(id)
      .catch((e: unknown) => this.error.set(`Could not switch project: ${errText(e)}`));
  }

  /** Rail ＋ and the first-run card: pick a folder, add it (or find it) and show it. */
  async addWorkspace(): Promise<void> {
    let path: string | null;
    let ws: WorkspaceDto;
    try {
      path = await this.api.pickFolder();
      if (!path) return;
      ws = await this.api.createWorkspace('', path);
    } catch (e) {
      this.error.set(`Could not add project: ${errText(e)}`);
      return;
    }
    this.error.set(null);
    this.settingsOpen.set(false);
    const added = { ...ws, agents: ws.agents ?? [] };
    this.workspaces.update((l) => (l.some((w) => w.id === added.id) ? l : [...l, added]));
    if (added.lastAgentId && !this.lastAgent[added.id]) this.lastAgent[added.id] = added.lastAgentId;
    // The backend already selected it (create selects, dedupe included).
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.selectedWorkspaceId.set(added.id);
    this.selectedId.set(this.agentFor(added.id));
  }

  /** Drag-reorder from the rail: apply now, persist in the background. */
  async reorder(ids: string[]): Promise<void> {
    const byId = new Map(this.workspaces().map((w) => [w.id, w]));
    const next = ids.map((id) => byId.get(id)).filter((w): w is WorkspaceDto => !!w);
    if (next.length !== byId.size) return;
    this.workspaces.set(next);
    try {
      await this.api.reorderWorkspaces(ids);
    } catch (e) {
      this.error.set(`Could not reorder projects: ${errText(e)}`);
      await this.refetch();
    }
  }

  openWorkspaceMenu(ws: WorkspaceDto): void {
    this.wsMenu
      .open(ws, {
        rename: () => this.startWsRename(ws.id),
        reveal: () =>
          void this.api
            .revealWorkspace(ws.id)
            .catch((e: unknown) => this.error.set(`Could not reveal project: ${errText(e)}`)),
        remove: () => void this.removeWorkspace(ws.id),
      })
      .catch((e: unknown) => this.error.set(`Could not open menu: ${errText(e)}`));
  }

  async removeWorkspace(id: string): Promise<void> {
    const ws = this.workspaces().find((w) => w.id === id);
    if (!ws || !(await this.wsMenu.confirmRemove(ws))) return;
    this.removingWs = id;
    // Its agent-removed events arrive before the invoke resolves: unmount the
    // pane now so no neighbour agent of the doomed workspace gets attached.
    if (this.workspace()?.id === id) this.selectedId.set(null);
    try {
      await this.api.removeWorkspace(id);
    } catch (e) {
      this.error.set(`Could not remove project: ${errText(e)}`);
      await this.refetch();
      return;
    } finally {
      this.removingWs = null;
    }
    this.error.set(null);
    this.dropWorkspace(id);
  }

  /** Rename edits the pane header, so a hidden workspace (or settings' cover) gives way first. */
  private startWsRename(id: string): void {
    this.settingsOpen.set(false);
    this.switchWorkspace(id);
    this.editingWsId.set(id);
  }

  async commitWsRename(ws: WorkspaceDto, value: string): Promise<void> {
    // Enter then blur (or Esc then blur) must act only once.
    if (this.editingWsId() !== ws.id) return;
    this.editingWsId.set(null);
    if (!value.trim() || value.trim() === ws.name) return;
    try {
      const updated = await this.api.renameWorkspace(ws.id, value);
      this.workspaces.update((l) => l.map((w) => (w.id === ws.id ? { ...w, name: updated.name } : w)));
      this.error.set(null);
    } catch (e) {
      this.error.set(`Could not rename project: ${errText(e)}`);
    }
  }

  cancelWsRename(): void {
    this.editingWsId.set(null);
  }

  async newAgent(kind: AgentKind = 'claude'): Promise<void> {
    const ws = this.workspace();
    if (!ws) return;
    let agent: AgentDto;
    try {
      agent = await this.api.createAgent(ws.id, undefined, kind);
    } catch (e) {
      this.error.set(`Could not start ${kind === 'shell' ? 'terminal' : 'agent'}: ${errText(e)}`);
      return;
    }
    this.error.set(null);
    this.settingsOpen.set(false);
    this.workspaces.update((l) =>
      l.map((w) => (w.id === ws.id ? { ...w, agents: [...w.agents, agent] } : w)),
    );
    this.select(agent.id);
  }

  paneKey(id: string): string {
    return `${id}:${this.paneGen()[id] ?? 0}`;
  }

  openMenu(ev: MouseEvent, agent: AgentDto): void {
    ev.preventDefault();
    this.menu
      .show(agent, (action) => void this.onMenuAction(action, agent))
      .catch((e: unknown) => this.error.set(`Could not open menu: ${errText(e)}`));
  }

  async onMenuAction(action: AgentMenuAction, agent: AgentDto): Promise<void> {
    switch (action) {
      case 'rename':
        this.editingId.set(agent.id);
        return;
      case 'restart':
        return this.run('restart', async () => {
          // Status comes from the backend's agent-status events only: a
          // local patch here could clobber a newer one.
          await this.api.restartAgent(agent.id);
          this.paneGen.update((g) => ({ ...g, [agent.id]: (g[agent.id] ?? 0) + 1 }));
        });
      case 'stop':
        return this.run('stop', () => this.api.stopAgent(agent.id));
      case 'remove': {
        if (!(await this.menu.confirmRemove(agent))) return;
        return this.run('remove', async () => {
          await this.api.removeAgent(agent.id);
          this.dropAgent(agent.id);
        });
      }
    }
  }

  async commitRename(agent: AgentDto, value: string): Promise<void> {
    // Enter then blur (or Esc then blur) must act only once.
    if (this.editingId() !== agent.id) return;
    this.editingId.set(null);
    if (!value.trim() || value.trim() === agent.name) return;
    await this.run('rename', async () => {
      const a = await this.api.renameAgent(agent.id, value);
      this.patchAgent(agent.id, { name: a.name });
    });
  }

  cancelRename(): void {
    this.editingId.set(null);
  }

  /**
   * ⌘1-9 -> workspace N, ⌥⌘1-9 -> agent N, ⌘T / ⇧⌘T -> new agent / terminal
   * (not while typing in a field);
   * ⌘, toggles settings anywhere; Esc closes settings unless a tab
   * rename field has it.
   */
  private readonly onKeydown = (e: KeyboardEvent): void => {
    const active = document.activeElement;
    if (e.key === 'Escape' && this.settingsOpen()) {
      if (typingInField(active) && !active?.closest('hty-settings-panel')) return;
      e.preventDefault();
      this.settingsOpen.set(false);
      return;
    }
    const s = matchShortcut(e);
    if (!s) return;
    if (s.kind === 'settings') {
      e.preventDefault();
      if (this.workspace()) this.toggleSettings();
      return;
    }
    if (typingInField(active)) return;
    e.preventDefault();
    if (s.kind === 'new') {
      void this.newAgent(s.agent);
    } else if (s.kind === 'workspace') {
      const ws = this.workspaces()[s.index];
      if (ws) this.pickWorkspace(ws.id);
    } else {
      const agent = this.workspace()?.agents[s.index];
      if (agent) this.pickAgent(agent.id);
    }
  };

  /** Banner click or tray: show the agent, switching workspace if needed. */
  private focusAgent(agentId: string): void {
    const ws = this.workspaceOf(agentId);
    if (!ws) {
      this.pendingFocus = agentId;
      return;
    }
    this.settingsOpen.set(false);
    this.switchWorkspace(ws.id);
    this.select(agentId);
  }

  /** Fetch the state; keep the selection if it still exists, else the backend's. */
  private async refetch(): Promise<void> {
    const seq = ++this.stateSeq;
    let state: StateDto;
    try {
      state = await this.api.getState();
    } catch (e) {
      this.error.set(`Could not load projects: ${errText(e)}`);
      return;
    }
    if (seq !== this.stateSeq || this.destroyed) return;
    this.applyState(state, seq);
  }

  private applyState(state: StateDto, appliedSeq: number): void {
    const list = state.workspaces.map((w) => ({ ...w, agents: w.agents ?? [] }));
    // agent-status events that arrived while this getState was in flight are
    // newer than its snapshot (events and invoke replies use separate channels).
    for (const w of list) {
      w.agents = w.agents.map((a) => {
        const s = this.liveStatus.get(a.id);
        return s && s.seq >= appliedSeq ? { ...a, status: s.status } : a;
      });
    }
    this.liveStatus.clear();
    for (const w of list) {
      const mine = this.lastAgent[w.id];
      if (mine && w.agents.some((a) => a.id === mine)) continue;
      if (w.lastAgentId) this.lastAgent[w.id] = w.lastAgentId;
      else delete this.lastAgent[w.id];
    }
    this.workspaces.set(list);
    const cur = this.selectedWorkspaceId();
    const keep = list.find((w) => w.id === cur);
    const ws = keep ?? list.find((w) => w.id === state.selectedWorkspaceId) ?? list[0] ?? null;
    if (!keep) {
      this.editingWsId.set(null);
      this.selectedWorkspaceId.set(ws?.id ?? null);
    }
    const sel = this.selectedId();
    if (!ws) this.selectedId.set(null);
    else if (!keep || !ws.agents.some((a) => a.id === sel)) this.selectedId.set(this.agentFor(ws.id));
    const pending = this.pendingFocus;
    this.pendingFocus = null;
    if (pending && this.workspaceOf(pending)) this.focusAgent(pending);
  }

  /** The agent to show for a workspace: its last agent if still there, else the first. */
  private agentFor(wsId: string | null): string | null {
    const ws = this.workspaces().find((w) => w.id === wsId);
    if (!ws) return null;
    const last = this.lastAgent[ws.id];
    return (ws.agents.find((a) => a.id === last) ?? ws.agents[0])?.id ?? null;
  }

  private workspaceOf(agentId: string): WorkspaceDto | null {
    return this.workspaces().find((w) => w.agents.some((a) => a.id === agentId)) ?? null;
  }

  private async run(what: string, f: () => Promise<unknown>): Promise<void> {
    try {
      await f();
      this.error.set(null);
    } catch (e) {
      this.error.set(`Could not ${what} agent: ${errText(e)}`);
    }
  }

  /** Remove a workspace; if it was on screen, show the next (else previous, else first-run). */
  private dropWorkspace(id: string): void {
    const list = this.workspaces();
    const i = list.findIndex((w) => w.id === id);
    if (i < 0) return;
    const shown = this.workspace()?.id === id;
    const next = list[i + 1] ?? list[i - 1] ?? null;
    delete this.lastAgent[id];
    if (this.editingWsId() === id) this.editingWsId.set(null);
    if (list[i].agents.some((a) => a.id === this.editingId())) this.editingId.set(null);
    this.workspaces.set(list.filter((w) => w.id !== id));
    if (!shown) return;
    // The backend selected the same neighbour when it removed the workspace.
    this.selectedWorkspaceId.set(next?.id ?? null);
    this.selectedId.set(this.agentFor(next?.id ?? null));
  }

  /** Remove an agent row; if it was selected, select the next (else previous, else none) in its workspace. */
  private dropAgent(agentId: string): void {
    const ws = this.workspaceOf(agentId);
    if (!ws) return;
    const i = ws.agents.findIndex((a) => a.id === agentId);
    const next = ws.agents[i + 1] ?? ws.agents[i - 1] ?? null;
    if (this.lastAgent[ws.id] === agentId) delete this.lastAgent[ws.id];
    if (this.editingId() === agentId) this.editingId.set(null);
    this.workspaces.update((l) =>
      l.map((w) => (w.id === ws.id ? { ...w, agents: w.agents.filter((a) => a.id !== agentId) } : w)),
    );
    if (this.selectedId() === agentId) this.select(ws.id === this.removingWs ? null : (next?.id ?? null));
  }

  private patchAgent(agentId: string, patch: Partial<AgentDto>): void {
    this.workspaces.update((l) =>
      l.map((w) => ({
        ...w,
        agents: w.agents.map((a) => (a.id === agentId ? { ...a, ...patch } : a)),
      })),
    );
  }

  private setStatus(agentId: string, status: string): void {
    this.liveStatus.set(agentId, { status, seq: this.stateSeq });
    this.patchAgent(agentId, { status });
  }
}
