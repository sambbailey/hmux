import {
  Component,
  ElementRef,
  Injector,
  afterNextRender,
  afterRenderEffect,
  OnDestroy,
  OnInit,
  HostListener,
  computed,
  effect,
  untracked,
  inject,
  signal,
  viewChild,
} from '@angular/core';
import { RemotesService } from './remotes.service';
import { RemoteFolderDialogComponent } from './remote-folder-dialog.component';
import { RemoteChip } from './project-menu.component';
import { AcpSubagentDto, AgentDto, AgentKind, AgentToastEvent, GroupDto, HmuxApi, LayoutNode, NewAgentKind, SubagentDto, SettingsDto, StateDto, TicketRef, UpdateDto, UsageDto, UsageStatusDto, WorkspaceDto } from './api.service';
import { UsageMeterComponent } from './usage-meter.component';
import { GitPillComponent } from './git-pill.component';
import { GitViewComponent } from './git/git-view.component';
import { GitViewService, type GitTab } from './git/git-view.service';
import { ModelChoice, ModelSwitcher } from './model';
import { NgTemplateOutlet } from '@angular/common';
import { AgentCellComponent } from './agent-cell.component';
import { GroupViewComponent } from './group-view.component';
import { GroupGlyphComponent } from './group-glyph.component';
import { applyDrop, groupOf, leaves, neighbour, removeFromGroups, setRatio } from './group-layout';
import { DragTarget, TabDrag } from './tab-drag';
import { claudeLike, statusLabel } from './status';
import { FileDropEvent, shellPaths } from './drop';
import { AgentMenuAction, AgentMenuService } from './agent-menu.service';
import { closeTargets, rangeIds, toggled } from './tab-select';
import { WorkspaceMenuService } from './workspace-menu.service';
import { ProjectMenuComponent } from './project-menu.component';
import { NewAgentMenuComponent } from './new-agent-menu.component';
import { isCollapsed, mateColor, nextTarget, setCollapsed, trayState } from './team-tray';
import { chipState, subagentTitle } from './subagent-chips';
import { chipsFor, isTeammateTab, memberColor, reviewsOf, subsOf, topLevel } from './acp-subagents';
import { BgTasks } from './bg-tasks';
import { PaneLoading } from './pane-loading.service';
import { AgentIconComponent } from './agent-icon.component';
import { CommandPaletteComponent, PaletteEntry } from './command-palette.component';
import { PickerShortcuts } from './picker-shortcuts.service';
import { formatElapsed, nextWorkAnchor } from './elapsed';
import { initials, tileColour } from './rail';
import { tildePath } from './paths';
import { matchShortcut } from './shortcuts';
import { SettingsPanelComponent, SettingsSection } from './settings-panel.component';
import { UsageHistoryComponent } from './usage-history.component';
import { BoardComponent } from './board/board.component';
import { BoardService } from './board/board.service';
import { DEFAULT_SETTINGS, uiTextScale } from './settings';
import { applyTheme, mirrorTheme, readStoredTheme, resolveTheme, systemPrefersDark, watchSystemDark, type ResolvedTheme, type ThemeId } from './theme';
import { NotificationsComponent } from './notifications.component';
import { NotificationCenter } from './notifications.service';

/** Matches the backend limit (hmux-core `MAX_AGENT_NAME`). */
const MAX_NAME = 40;

/** macOS gets an overlay title bar (see tauri.conf.json): the tabs clear its traffic lights. */
const IS_MAC = typeof navigator !== 'undefined' && /Mac/.test(navigator.platform || navigator.userAgent);

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export { tildePath } from './paths';

/** Typing in a real text field (inline rename) owns the keyboard; xterm's helper textarea does not. */
/**
 * A form field that owns ⌘-digit etc. Not xterm's hidden textarea or a Claude
 * tab's message box (`data-app-shortcuts`): those always have focus in their
 * tab, so tab and workspace shortcuts must still work there.
 */
function typingInField(el: Element | null): boolean {
  if (el instanceof HTMLInputElement) return true;
  return el instanceof HTMLTextAreaElement && !el.classList.contains('xterm-helper-textarea') && !('appShortcuts' in el.dataset);
}

/** An agent alert toast with a local id for keyed rendering and timers, and its notification center entry. */
export type AgentToast = AgentToastEvent & { agentId: string; id: number; nid: number };

@Component({
  selector: 'app-root',
  imports: [NgTemplateOutlet, AgentCellComponent, GroupViewComponent, GroupGlyphComponent, ProjectMenuComponent, NewAgentMenuComponent, AgentIconComponent, CommandPaletteComponent, SettingsPanelComponent, UsageHistoryComponent, UsageMeterComponent, GitPillComponent, GitViewComponent, BoardComponent, NotificationsComponent, RemoteFolderDialogComponent],
  host: { '[class.mac]': 'mac', '[class.barred]': 'mac || !!workspace()', '(document:pointerdown)': 'onChromePointer($event)' },
  template: `
    @if (mac || workspace()) {
      <!-- Title bar: window controls (macOS), project switcher, agent tabs, palette and settings. -->
      <div class="chrome" data-strip data-tauri-drag-region>
        @if (workspace(); as w) {
          @if (editingWsId() === w.id) {
            <input
              #wsRename
              class="ws-rename"
              aria-label="Project name"
              [value]="w.name"
              [attr.maxlength]="maxName"
              (keydown.enter)="commitWsRename(w, wsRename.value)"
              (keydown.escape)="cancelWsRename()"
              (blur)="commitWsRename(w, wsRename.value)"
            />
          } @else {
            <hmx-project-menu
              [workspaces]="workspaces()"
              [selectedId]="w.id"
              (select)="pickWorkspace($event)"
              [remotes]="remoteChips()"
              (add)="addWorkspace($event)"
              (contextMenu)="openWorkspaceMenu($event)"
            />
          }
          @if (flavorTag(); as tag) {
            <span class="hmx-tag" [attr.data-tone]="tag.tone" [title]="tag.title">{{ tag.label }}</span>
          }
          <span class="divider" aria-hidden="true"></span>
          <div class="tabs-wrap">
            <div
              #strip
              class="tabs"
              data-strip
              role="tablist"
              aria-label="Agents"
              data-tauri-drag-region
              [class.fade-l]="stripScroll()?.atStart === false"
              [class.fade-r]="stripScroll()?.atEnd === false"
              (scroll)="measureStrip()"
              (wheel)="onStripWheel($event)"
            >
              <ng-template #tabTpl let-a let-i="i">
                <div class="grp" [class.tray]="a.teammates?.length || a.subagents?.length || hasSubTabs(w.agents, a)">
                <div
                  class="tab"
                  role="presentation"
                  [attr.data-tab]="a.id"
                  [class.marked]="marks().has(a.id)"
                  [class.dragging]="drag.state()?.agentId === a.id"
                  [class.drop-over]="drag.state() && dropTabId() === a.id"
                  (pointerdown)="onTabDown($event, a)"
                  [class.selected]="!boardOpen() && !gitOpen() && a.id === selectedId() && !focusedPane()[a.id] && !openSubFor(a)"
                  [class.editing]="editingId() === a.id"
                  [attr.data-status]="a.status"
                  [title]="tabTitle(a, i)"
                  (click)="onTabClick($event, a)"
                  (dblclick)="editingId.set(a.id)"
                  (contextmenu)="openMenu($event, a)"
                >
                  <hmx-agent-icon [agent]="a" [connecting]="paneLoading.ids().has(a.id)" />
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
                    @if (isClaude(a)) {
                      @if (chipState(a).running > 0) {
                        <span class="meta sub-badge mono" [title]="chipState(a).running + ' background agents running'" aria-hidden="true">◯ {{ chipState(a).running }}</span>
                      }
                      @if (bg.running(a.id); as n) {
                        <span class="meta sub-badge bg-badge mono" [title]="n + ' background ' + (n === 1 ? 'task' : 'tasks') + ' running'" aria-hidden="true"><svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><path d="M3 4.5l3.5 3.5L3 11.5M8.5 12H13"/></svg>{{ n }}</span>
                      }
                      @switch (a.status) {
                        @case ('running') {
                          @if (elapsed(a); as t) {
                            <span class="meta elapsed mono" aria-hidden="true">{{ t }}</span>
                          }
                        }
                        @case ('needs_you') {
                          <span class="meta pill" aria-hidden="true">!</span>
                        }
                        @case ('done') {
                          <svg class="meta check" aria-hidden="true" width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5 10 17 19 7"></path></svg>
                        }
                      }
                      @if (a.status !== 'running' && waitingOnBg(a) && elapsed(a); as t) {
                        <span class="meta elapsed mono" aria-hidden="true">{{ t }}</span>
                      }
                    }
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
              
                  @let ts = tray(a);
                  @if (ts.team) {
                    <button
                      type="button"
                      class="tray-toggle"
                      [attr.aria-expanded]="!isCol(a.id)"
                      [attr.aria-label]="(isCol(a.id) ? 'Show' : 'Hide') + ' teammates of ' + a.name"
                      (click)="toggleTray(a.id)"
                    >
                      <svg width="8" height="8" viewBox="0 0 8 8" aria-hidden="true"><path [attr.d]="isCol(a.id) ? 'M2.5 1.5L5.5 4l-3 2.5' : 'M1.5 2.5L4 5.5l2.5-3'" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>
                    </button>
                    @for (d of ts.dots; track $index) {
                      <span class="mini-dot" [attr.data-status]="d.status" [style.--c]="mateColor(d.color)" aria-hidden="true"></span>
                    }
                    @for (t of ts.visible; track t.paneId) {
                      <div
                        class="tab mate"
                        role="presentation"
                        [class.selected]="!boardOpen() && !gitOpen() && a.id === selectedId() && focusedPane()[a.id] === t.paneId"
                        [attr.data-status]="t.status"
                        [title]="t.name + ' — ' + (t.done ? 'finished' : t.status)"
                        (click)="pickTeammate(a, t.paneId)"
                      >
                        <span class="mate-dot" [attr.data-status]="t.status" [style.--c]="mateColor(t.color)" aria-hidden="true"></span>
                        <button type="button" class="tab-btn" role="tab" [attr.aria-selected]="a.id === selectedId() && focusedPane()[a.id] === t.paneId">
                          <span class="name">{{ t.name }}</span>
                          <span class="sr">{{ t.done ? 'finished' : t.status }}</span>
                        </button>
                        @if (t.done) {
                          <svg class="meta check" aria-hidden="true" width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5 10 17 19 7"></path></svg>
                        }
                      </div>
                    }
                  }
                  @for (s of openSubTabs(w.agents, a); track s.id) {
                    <div
                      class="tab mate sub"
                      role="presentation"
                      [class.selected]="!boardOpen() && !gitOpen() && s.id === selectedId()"
                      [attr.data-status]="s.status"
                      [title]="subTitle(a, s)"
                      (click)="pickAgent(s.id)"
                      (contextmenu)="openMenu($event, s)"
                    >
                      <span class="mate-dot" [attr.data-status]="s.status" [style.--c]="subColor(a, s)" aria-hidden="true"></span>
                      <button type="button" class="tab-btn" role="tab" [attr.aria-selected]="s.id === selectedId()">
                        <span class="name">{{ s.name }}</span>
                        <span class="sr">{{ statusText(s) }}</span>
                      </button>
                      @if (s.status === 'needs_you') {
                        <span class="meta pill" aria-hidden="true">!</span>
                      } @else if (s.reviewOf && s.status === 'running' && elapsed(s); as t) {
                        <span class="meta elapsed mono review-elapsed" aria-hidden="true">{{ t }}</span>
                      }
                      @if (!s.reviewOf) {
                        <button type="button" class="close" tabindex="-1" [attr.aria-label]="'Close ' + s.name" title="Close tab (the subagent keeps its conversation)" (click)="$event.stopPropagation(); closeSubTab(s)">
                          <svg width="8" height="8" viewBox="0 0 8 8" aria-hidden="true"><path d="M1 1l6 6M7 1L1 7" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/></svg>
                        </button>
                      }
                    </div>
                  }
                  @for (c of subChips(a); track c.id) {
                    <button type="button" class="chip sub-chip" [class.done]="!c.running" (click)="reopenSubTab(c.id)" (contextmenu)="openSubChipMenu($event, c.id)" [title]="c.name + (c.needsYou ? ' — needs you' : '')" [attr.aria-label]="'Open ' + c.name">
                      <span class="chip-dot" aria-hidden="true"></span>
                      <span class="name">{{ c.name }}</span>
                      @if (c.needsYou) {
                        <span class="meta pill" aria-hidden="true">!</span>
                      }
                    </button>
                  }
                  @let cs = chipState(a);
                  @if (cs.chips.length) {
                    @for (c of cs.chips; track c.id) {
                      <button type="button" class="chip" [class.done]="!c.running" [class.selected]="!boardOpen() && !gitOpen() && openSubFor(a)?.id === c.id" [attr.aria-pressed]="openSubFor(a)?.id === c.id" (click)="openSubagent(a, c)" [title]="subagentTitle(c)" [attr.aria-label]="subagentTitle(c)">
                        <span class="chip-dot" aria-hidden="true"></span>
                        <span class="name">{{ c.label || c.agentType }}</span>
                        @if (c.running) {
                          <span class="chip-time mono" aria-hidden="true">{{ sinceStart(c.startedMs) }}</span>
                        } @else {
                          <svg class="chip-check" aria-hidden="true" width="9" height="9" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5 10 17 19 7"></path></svg>
                        }
                      </button>
                    }
                    @if (cs.overflow.length) {
                      <span class="chip-more-wrap">
                        <button type="button" class="chip-more" [attr.aria-expanded]="chipsOpen() === a.id" aria-label="More subagents" (click)="chipsOpen.set(chipsOpen() === a.id ? null : a.id)">+{{ cs.overflow.length }}</button>
                        @if (chipsOpen() === a.id) {
                          <ul class="chip-pop hmx-pop">
                            @for (c of cs.overflow; track c.id) {
                              <li [title]="subagentTitle(c)" (click)="chipsOpen.set(null); openSubagent(a, c)">{{ c.label || c.agentType }} <span class="mono">{{ c.running ? sinceStart(c.startedMs) : '✓' }}</span></li>
                            }
                          </ul>
                        }
                      </span>
                    }
                  }
                </div>
              </ng-template>
              @for (item of stripItems(w.agents); track item.key) {
                @if (item.grouped) {
                  <div class="cluster" role="group" [attr.data-group]="item.key" [attr.aria-label]="'Split group of ' + item.members.length" [title]="'Split: ' + item.members.length + ' tabs side by side'">
                    <hmx-group-glyph class="cluster-glyph" [tree]="item.tree!" [focused]="activeGroup()?.id === item.key ? cellIdOf(selectedId()) : null" />
                    @for (m of item.members; track m.a.id) {
                      <ng-container *ngTemplateOutlet="tabTpl; context: { $implicit: m.a, i: m.i }" />
                    }
                  </div>
                } @else {
                  <ng-container *ngTemplateOutlet="tabTpl; context: { $implicit: item.members[0].a, i: item.members[0].i }" />
                }
              }
            </div>
            @if (stripScroll(); as sc) {
              <div class="scroll-ind" aria-hidden="true">
                <div class="thumb" [style.left.%]="sc.left" [style.width.%]="sc.width"></div>
              </div>
            }
          </div>
          @if (stripScroll()) {
            <div class="tlist-wrap">
              <button
                type="button"
                class="tlist-btn mono"
                title="All tabs"
                aria-label="All tabs"
                aria-haspopup="menu"
                [attr.aria-expanded]="tabListOpen()"
                (click)="tabListOpen.set(!tabListOpen()); moreOpen.set(false)"
              >
                {{ top(w.agents).length }}
                <svg width="8" height="8" viewBox="0 0 8 8" aria-hidden="true"><path d="M1.5 3l2.5 2.5L6.5 3" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/></svg>
              </button>
              @if (tabListOpen()) {
                <div class="hmx-pop tb-menu tlist" role="menu" aria-label="All tabs">
                  @for (a of shownTabs(w.agents); track a.id; let i = $index) {
                    <button type="button" role="menuitem" class="tb-mi" [class.on]="a.id === selectedId()" (click)="tabListOpen.set(false); pickLead(a)">
                      <hmx-agent-icon [agent]="a" [connecting]="false" />
                      <span class="tb-mn">{{ a.name }}</span>
                      @if (a.status === 'needs_you') { <span class="tb-dot" aria-label="needs you"></span> }
                      @if (i < 9) { <span class="tb-kh mono">⌘{{ i + 1 }}</span> }
                    </button>
                  }
                </div>
              }
            </div>
          }
          <hmx-new-agent-menu (pick)="newAgent($event)" />
          <div class="spacer" data-tauri-drag-region></div>
          @if (update(); as u) {
            <button
              type="button"
              class="hmx-pill update-btn"
              [class.busy]="updating()"
              [disabled]="updating()"
              [title]="updating() ? 'Downloading hmux ' + u.version + '; hmux restarts when it is installed' : 'hmux ' + u.version + ' is available. Click to install and restart'"
              [attr.aria-label]="updating() ? 'Updating hmux' : 'Update hmux to ' + u.version"
              (click)="installUpdate()"
            >
              <span class="update-mark" aria-hidden="true"></span>
              {{ updating() ? 'Updating' : 'Update' }}
            </button>
          }
          @if (workspace(); as gw) {
            <hmx-git-pill [workspaceId]="gw.id" [refresh]="gitTick()" [active]="gitOpen() && !settingsOpen()" (open)="openGit($event)" (repo)="gitRepo.set($event)" />
          }
          @if (settings().usageMeter) {
            <hmx-usage-meter [usage]="usage()" [status]="usageStatus()" (history)="openUsageHistory()" />
          }
          <button
            type="button"
            class="palette-btn"
            title="Command palette (⌘K)"
            aria-label="Command palette"
            aria-haspopup="dialog"
            [attr.aria-expanded]="paletteOpen()"
            (click)="togglePalette()"
          >
            <svg aria-hidden="true" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="11" cy="11" r="7"></circle><path d="m20 20-3.5-3.5"></path></svg>
            <span class="mono">⌘K</span>
          </button>
          @if (gitAvailable()) {
          <button
            type="button"
            class="icon-btn git-btn"
            [class.active]="gitOpen() && !settingsOpen()"
            title="Git (⌘G)"
            aria-label="Git"
            [attr.aria-pressed]="gitOpen() && !settingsOpen()"
            (click)="toggleGit()"
          >
            <svg width="17" height="17" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="4.5" cy="3.5" r="1.6"/><circle cx="4.5" cy="12.5" r="1.6"/><circle cx="11.5" cy="5.5" r="1.6"/><path d="M4.5 5.1v5.8M11.5 7.1c0 2.6-7 1.6-7 3.8"/></svg>
          </button>
          }
          @if (boardAvailable()) {
          <button
            type="button"
            class="icon-btn board-btn"
            [class.active]="boardOpen() && !settingsOpen()"
            title="Board (⌘B)"
            aria-label="Board"
            [attr.aria-pressed]="boardOpen() && !settingsOpen()"
            (click)="toggleBoard()"
          >
            <svg width="17" height="17" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="2" y="2.5" width="3.5" height="11" rx="1"/><rect x="6.25" y="2.5" width="3.5" height="7" rx="1"/><rect x="10.5" y="2.5" width="3.5" height="9" rx="1"/></svg>
          </button>
          }
          <button
            type="button"
            class="icon-btn settings"
            [class.active]="settingsOpen()"
            title="Settings (⌘,)"
            aria-label="Settings"
            [attr.aria-pressed]="settingsOpen()"
            (click)="toggleSettings()"
          >
            <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/>
              <circle cx="12" cy="12" r="3"/>
            </svg>
          </button>
          <hmx-notifications (openAgent)="focusAgent($event)" (openTicket)="openTicket($event.workspaceId, $event.ticketId)" />
          <div class="more-wrap">
            <button
              type="button"
              class="icon-btn more-btn"
              title="More"
              aria-label="More"
              aria-haspopup="menu"
              [attr.aria-expanded]="moreOpen()"
              (click)="moreOpen.set(!moreOpen()); tabListOpen.set(false)"
            >
              <svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><circle cx="3.5" cy="8" r="1.2"/><circle cx="8" cy="8" r="1.2"/><circle cx="12.5" cy="8" r="1.2"/></svg>
            </button>
            @if (moreOpen()) {
              <div class="hmx-pop tb-menu more" role="menu" aria-label="More">
                <button type="button" role="menuitem" class="tb-mi" (click)="moreOpen.set(false); togglePalette()">
                  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><circle cx="11" cy="11" r="7"></circle><path d="m20 20-3.5-3.5"></path></svg>
                  <span class="tb-mn">Search</span><span class="tb-kh mono">⌘K</span>
                </button>
                <button type="button" role="menuitem" class="tb-mi" (click)="moreOpen.set(false); toggleSettings()">
                  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M4.9 19.1 7 17M17 7l2.1-2.1"/></svg>
                  <span class="tb-mn">Settings</span><span class="tb-kh mono">⌘,</span>
                </button>
              </div>
            }
          </div>
        }
      </div>
    }
    @if (!workspace()) {
      @if (loaded()) {
      <div class="create">
        <img class="brand" src="icon.png" width="48" height="48" alt="" />
        <h1>hmux</h1>
        <p class="lede">Run AI agents and terminals side by side, one project at a time. Choose a project folder to get started.</p>
        <button type="button" class="primary" (click)="addWorkspace()">Choose folder…</button>
        @if (error(); as e) {
          <div class="error">{{ e }}</div>
        }
      </div>
      }
    } @else {
      <main>
        @if (drag.state(); as d) {
          <div class="drag-ghost" [style.left.px]="d.x + 12" [style.top.px]="d.y + 12">{{ dragName(d.agentId) }}</div>
          @if (stripDropLine(); as l) {
            <div class="strip-drop" [style.left.px]="l.left" [style.top.px]="l.top" [style.height.px]="l.height"></div>
          }
          @if (dropHighlight(); as r) {
            <div class="drop-hl" [style.left.px]="r.left" [style.top.px]="r.top" [style.width.px]="r.width" [style.height.px]="r.height"></div>
          }
        }
        @if (error(); as e) {
          <div class="error">{{ e }}</div>
        }
        <div data-under style="display: contents" [attr.inert]="boardOpen() || settingsOpen() || usageHistoryOpen() || gitOpen() ? '' : null">
          @if (activeGroup(); as g) {
            @for (gk of [g.id]; track gk) {
              <hmx-group-view
                [group]="g"
                [focusedId]="cellIdOf(selectedId())!"
                [shownChild]="shownChild()"
                [agents]="workspace()!.agents"
                [paneKey]="paneKeyFn"
                [leadName]="leadNameFn"
                [hasTeammates]="hasTeammatesFn"
                [elapsed]="elapsedFn"
                [waitingOnBg]="waitingOnBgFn"
                [openSub]="openSubFn"
                [fontSize]="settings().fontSize"
                [theme]="resolvedTheme()"
                [pathText]="tilde(workspace()!.path)"
                [pathTitle]="workspace()!.path"
                (focusCell)="onFocusCell($event)"
                (ratioChange)="onRatioChange(g, $event)"
                (login)="agentLogin($event)"
                (closeSub)="closeSub()"
                (messageLead)="messageViaLead($event.agent, $event.sub)"
              />
            }
          } @else if (selectedAgent(); as a) {
            <hmx-agent-cell
              #cell
              [attr.data-cell]="a.id"
              [agent]="a"
              [focused]="true"
              [paneKey]="paneKey(a.id)"
              [leadName]="leadNameOf(a)"
              [hasTeammates]="hasTeammates(a)"
              [fontSize]="settings().fontSize"
              [theme]="resolvedTheme()"
              [elapsed]="elapsed(a)"
              [waitingOnBg]="waitingOnBg(a)"
              [openSub]="openSubFor(a)"
              (login)="agentLogin(a)"
              (closeSub)="closeSub()"
              (messageLead)="messageViaLead(a, $event)"
            >
              <span class="ws-path mono" [title]="workspace()!.path">{{ tilde(workspace()!.path) }}</span>
            </hmx-agent-cell>
          } @else {
            <div class="status-line">
              <span class="ws-path mono" [title]="workspace()!.path">{{ tilde(workspace()!.path) }}</span>
            </div>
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
        </div>
        @if (boardOpen() && boardAvailable()) {
          @for (k of [workspace()!.id]; track k) {
            <hmx-board [workspaceId]="k" [workspaceName]="workspace()!.name" [agentSince]="agentSince()" [attr.inert]="settingsOpen() || usageHistoryOpen() || gitOpen() ? '' : null" (notify)="onBoardNotify($event)" (openTab)="focusAgent($event)" />
          }
        }
        @if (gitOpen() && gitAvailable() && workspace(); as gw) {
          @for (k of [gw.id]; track k) {
            <hmx-git-view [workspaceId]="k" [refresh]="gitTick()" [attr.inert]="settingsOpen() || usageHistoryOpen() ? '' : null" (closed)="closeGit()" (changed)="gitTick.set(gitTick() + 1)" (openTicket)="openTicket(k, $event)" />
          }
        }
        @if (folderBrowser(); as fb) {
          <hmx-remote-folder-dialog
            [connectionId]="fb.id"
            [remoteName]="fb.name"
            (chosen)="addRemoteWorkspace(fb.id, $event)"
            (cancelled)="folderBrowser.set(null)"
          />
        }
        @if (settingsOpen()) {
          <hmx-settings-panel
            [settings]="settings()"
            [version]="version()"
            [workspaces]="workspaces()"
            [initialSection]="settingsSection()"
            [initialBoardWorkspace]="workspace()!.id"
            (saved)="settings.set($event); themePreview.set(null)"
            (themePreview)="themePreview.set($event)"
            (close)="settingsOpen.set(false)"
          />
        }
        @if (usageHistoryOpen()) {
          <hmx-usage-history (close)="closeUsageHistory()" />
        }
      </main>
      @if (paletteOpen()) {
        <hmx-command-palette [items]="paletteItems()" (close)="paletteOpen.set(false)" />
      }
    }
    <div class="toast-stack" role="status" aria-live="polite">
      @for (t of agentToasts(); track t.id) {
        <div class="toast agent-toast" [class.needs]="t.kind === 'needs-you'" [class.done]="t.kind === 'done'"
             (mouseenter)="pauseAgentToast(t.id)" (mouseleave)="resumeAgentToast(t.id)"
             (focusin)="pauseAgentToast(t.id)" (focusout)="resumeAgentToast(t.id)">
          <span class="toast-mark" aria-hidden="true"></span>
          <button type="button" class="toast-body" (click)="openAgentToast(t)">
            <span class="toast-title">{{ t.title }}</span>
            <span class="toast-sub">{{ t.body }}</span>
          </button>
          <button type="button" class="toast-close" aria-label="Dismiss" (click)="closeAgentToast(t); $event.stopPropagation()">
            <svg aria-hidden="true" width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg>
          </button>
        </div>
      }
    </div>
    @if (toast(); as t) {
      <div class="toast" role="status">
        <span class="toast-mark" aria-hidden="true"></span>
        <span class="toast-text">{{ t }}</span>
        <button type="button" class="toast-close" aria-label="Dismiss" (click)="dismissToast()">
          <svg aria-hidden="true" width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg>
        </button>
      </div>
    }
  `,
  styles: [
    `
      :host { display: flex; flex-direction: column; position: relative; box-sizing: border-box; height: 100%; color: var(--text); background: var(--pane-bg); }
      /* A 52px title bar spans the window; on macOS the traffic lights sit
         in it (trafficLightPosition y 28.5 → centre 26 = half of 52). */
      :host(.barred) { padding-top: 52px; }
      .chrome {
        position: absolute; inset: 0 0 auto 0; z-index: 30; height: 52px; box-sizing: border-box;
        background: var(--pane-bg); border-bottom: 1px solid var(--hairline);
        display: flex; align-items: center; gap: 6px; padding: 0 12px 0 14px;
        user-select: none; -webkit-user-select: none; white-space: nowrap;
        /* The title bar gives way in steps as it narrows (its own width, so side panels count). */
        container: chrome / inline-size;
      }
      .more-wrap, .tlist-wrap { position: relative; display: flex; align-items: center; flex: none; height: 100%; }
      .more-wrap { display: none; }
      /* Clear of the traffic lights (x 20 + ~52pt of buttons, plus a 24px gap). */
      :host(.mac) .chrome { padding-left: 96px; }
      button { font: inherit; color: inherit; cursor: default; }
      .divider { flex: none; width: 1px; height: 18px; margin: 0 6px; background: var(--divider); }
      .spacer { flex: 1 1 0; min-width: 12px; align-self: stretch; }
      .ws-rename { width: 180px; min-height: 28px; box-sizing: border-box; font-weight: 600; }

      /* Agent tabs: they keep their size and the strip scrolls instead. The
         native scrollbar is an auto-hiding overlay on macOS, so a drawn
         indicator (and edge fades) show that more tabs exist. */
      .tabs-wrap { position: relative; flex: 0 1 auto; min-width: 0; height: 100%; display: flex; }
      .tabs {
        flex: 1; min-width: 0; height: 100%; box-sizing: border-box;
        display: flex; align-items: center; gap: 2px;
        overflow: auto hidden; overscroll-behavior-x: contain; scrollbar-width: none;
        --fl: #000; --fr: #000; /* theme-ok: alpha mask, not a colour */
        mask-image: linear-gradient(to right, var(--fl), #000 24px, #000 calc(100% - 24px), var(--fr)); /* theme-ok */
      }
      .tabs::-webkit-scrollbar { display: none; }
      .tabs.fade-l { --fl: transparent; }
      .tabs.fade-r { --fr: transparent; }
      .scroll-ind {
        position: absolute; left: 4px; right: 4px; bottom: 4px; height: 2px; border-radius: 1px;
        pointer-events: none;
      }
      .thumb {
        position: absolute; top: 0; height: 100%; border-radius: 1px;
        background: color-mix(in srgb, var(--wash) 12%, transparent); transition: background-color 120ms var(--ease);
      }
      .tabs-wrap:hover .thumb { background: color-mix(in srgb, var(--wash) 24%, transparent); }
      .tab {
        --icon-cut: var(--pane-bg);
        position: relative; flex: none; box-sizing: border-box;
        display: flex; align-items: center; gap: 8px;
        min-height: 30px; max-width: 260px; padding: 0 30px 0 12px;
        border-radius: 8px; color: var(--text-2); font-size: calc(13px * var(--text-scale, 1));
        transition: background-color 120ms var(--ease), color 120ms var(--ease);
      }
      .tab:hover { --icon-cut: var(--hover); background: var(--hover); color: var(--text); }
      .tab.marked { --icon-cut: var(--hover-strong); background: var(--hover-strong); color: var(--text); }
      .tab.selected { --icon-cut: var(--selected); background: var(--selected); color: var(--text); }
      .tab[data-status='needs_you'] { color: var(--text); }
      .tab:has(.tab-btn:focus-visible) { outline: 2px solid var(--accent); outline-offset: -1px; }
      .tab-btn {
        flex: 0 1 auto; min-width: 0; height: 100%; padding: 0; border: none; background: none; outline: none;
        display: flex; align-items: center; text-align: left;
      }
      .tab .name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
      .sr {
        position: absolute; width: 1px; height: 1px; overflow: hidden;
        clip: rect(0 0 0 0); clip-path: inset(50%); white-space: nowrap;
      }
      .meta { flex: none; }
      .elapsed { font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); font-variant-numeric: tabular-nums; }
      .pill {
        min-width: 16px; box-sizing: border-box; padding: 0 5px; border-radius: 999px; text-align: center;
        background: var(--st-needs-you); color: var(--on-needs-you); font-size: calc(11px * var(--text-scale, 1)); font-weight: 600; line-height: calc(16px * var(--text-scale, 1));
      }
      .check { color: var(--st-done); }
      /* × overlays the tab's right end on hover (no reserved gap), on the tab's own fill. */
      .close {
        position: absolute; top: 6px; right: 6px; display: grid; place-items: center; width: 18px; height: 18px; padding: 0;
        border: none; border-radius: 5px; background: var(--icon-cut); color: var(--text-3);
        box-shadow: -8px 0 8px var(--icon-cut);
        opacity: 0; transition: opacity 120ms var(--ease), background-color 120ms var(--ease), color 120ms var(--ease);
      }
      .tab:hover .close { opacity: 1; }
      .close:hover { background: var(--hover-strong); color: var(--text); }
      .tab.editing { padding-right: 12px; }
      .rename {
        flex: 1; min-width: 0; width: 140px; padding: 2px 4px; margin: 0 -4px; font-size: inherit;
        border-radius: 4px; user-select: text; -webkit-user-select: text;
      }
      .icon-btn {
        display: grid; place-items: center; width: 30px; height: 30px; padding: 0; flex: none;
        border: none; border-radius: 8px; background: transparent; color: var(--text-3);
        transition: background-color 120ms var(--ease), color 120ms var(--ease);
      }
      .icon-btn:hover { background: var(--hover); color: var(--text); }
      .icon-btn:active, .icon-btn.active { background: var(--selected); color: var(--text); }
      .palette-btn {
        flex: none; display: flex; align-items: center; gap: 8px; min-height: 30px; padding: 0 10px;
        border: 1px solid var(--border); border-radius: 8px; background: transparent; color: var(--text-3);
        transition: border-color 120ms var(--ease), color 120ms var(--ease);
      }
      .palette-btn .mono { font-size: calc(11px * var(--text-scale, 1)); }
      .palette-btn:hover { border-color: var(--field-border); color: var(--text-2); }
      .toast {
        position: fixed; right: 16px; bottom: 64px; z-index: 50; display: flex; align-items: center; gap: 10px;
        max-width: 320px; padding: 10px 10px 10px 14px; border: 1px solid var(--border); border-radius: 10px;
        background: var(--surface); color: var(--text); box-shadow: 0 8px 24px color-mix(in srgb, var(--shade) 45%, transparent);
        font-size: calc(13px * var(--text-scale, 1)); animation: toast-in 180ms var(--ease);
      }
      .toast-mark { flex: none; width: 7px; height: 7px; border-radius: 50%; background: var(--st-done); }
      .toast-text { flex: 1; min-width: 0; }
      .toast-close { flex: none; display: grid; place-items: center; width: 22px; height: 22px; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); cursor: pointer; }
      .toast-close:hover { background: var(--selected); color: var(--text); }
      @keyframes toast-in { from { opacity: 0; transform: translateY(6px); } }
      @media (prefers-reduced-motion: reduce) { .toast { animation: none; } }
      .update-btn { gap: 7px; cursor: pointer; }
      .update-btn:hover:not(:disabled) { color: var(--text-2); }
      .update-btn.busy { cursor: default; }
      .update-mark { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-done); box-sizing: border-box; }
      .update-btn.busy .update-mark {
        width: 10px; height: 10px; background: none;
        border: 1.5px solid var(--border); border-top-color: var(--text-2); animation: update-spin 0.8s linear infinite;
      }
      @keyframes update-spin { to { transform: rotate(360deg); } }

      /* Pane */
      main { position: relative; flex: 1; min-width: 0; min-height: 0; display: flex; flex-direction: column; background: var(--pane-bg); }
      .status-line {
        flex: none; display: flex; align-items: center; gap: 6px; box-sizing: border-box;
        min-height: 34px; padding: 0 24px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3);
        user-select: none; -webkit-user-select: none; white-space: nowrap; overflow: visible;
      }
      .ws-path { margin-left: auto; min-width: 0; font-size: calc(11.5px * var(--text-scale, 1)); overflow: hidden; text-overflow: ellipsis; }

      /* Empty states */
      .empty {
        flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center;
        gap: 8px; padding: 24px; text-align: center; user-select: none; -webkit-user-select: none;
      }
      .glyph { color: var(--text-3); margin-bottom: 4px; }
      .empty h2 { margin: 0; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
      .empty p { margin: 0 0 8px; color: var(--text-2); }
      .actions { display: flex; gap: 8px; }
      .secondary {
        min-height: 30px; padding: 0 12px; border-radius: 8px; border: 1px solid var(--border); background: transparent;
        color: var(--text); font-weight: 500; transition: background-color 120ms var(--ease), border-color 120ms var(--ease);
      }
      .secondary:hover { background: var(--hover); border-color: var(--field-border); }
      .secondary:active { background: var(--selected); }

      /* First run */
      .create {
        display: flex; flex-direction: column; gap: 12px; box-sizing: border-box;
        width: 380px; max-width: calc(100vw - 32px); padding: 28px; border-radius: 14px;
        background: var(--sidebar-bg); border: 1px solid var(--border);
        box-shadow: var(--shadow-pop);
        position: absolute; top: 50%; left: 50%; transform: translate(-50%, -50%);
      }
      .create h1 { margin: 0; font-size: calc(20px * var(--text-scale, 1)); font-weight: 600; letter-spacing: -0.01em; }
      .brand { display: block; margin-bottom: 4px; }
      .lede { margin: -4px 0 4px; color: var(--text-2); text-wrap: pretty; }
      input {
        font: inherit; font-size: calc(13px * var(--text-scale, 1)); color: var(--text); background: var(--pop-bg);
        border: 1px solid var(--field-border); border-radius: 6px; padding: 4px 8px; outline: none;
        transition: border-color 120ms var(--ease), box-shadow 120ms var(--ease);
      }
      input:focus { border-color: var(--focus-border); box-shadow: 0 0 0 3px var(--focus-ring); }
      .primary {
        min-height: 30px; padding: 0 12px; border-radius: 8px; border: none; background: var(--primary-bg); color: var(--primary-fg);
        font-weight: 500; transition: background-color 120ms var(--ease);
      }
      .create .primary { margin-top: 4px; min-height: 34px; align-self: stretch; }
      .primary:hover { background: var(--primary-hover); }
      .primary:active { background: var(--primary-active); }
      .icon-btn:focus-visible, .close:focus-visible, .primary:focus-visible, .secondary:focus-visible,
      .palette-btn:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
      .error { flex: none; color: var(--danger); white-space: pre-wrap; padding: 8px 24px; font-size: calc(12px * var(--text-scale, 1)); border-bottom: 1px solid var(--hairline); }
      .create .error { border: none; padding: 0; }
      @media (prefers-reduced-motion: reduce) {
        * { transition: none !important; }
      }
      /* Narrow title bar steps; last so they beat the base rules above. */
      @container chrome (max-width: 1280px) {
        .palette-btn { width: 30px; padding: 0; justify-content: center; border-color: transparent; }
        .palette-btn:hover { background: var(--hover); }
        .palette-btn .mono { display: none; }
      }
      @container chrome (max-width: 1100px) {
        .hmx-tag[data-tone='beta'] { display: none; }
      }
      @container chrome (max-width: 960px) {
        .palette-btn, .icon-btn.settings { display: none; }
        .more-wrap { display: flex; }
      }
    `,
  ],
})
export class AppComponent implements OnInit, OnDestroy {
  private readonly api = inject(HmuxApi);
  private readonly pickerShortcuts = inject(PickerShortcuts);
  private readonly remotes = inject(RemotesService);
  /** Remotes as the project menu shows them. */
  protected readonly remoteChips = computed<RemoteChip[]>(() =>
    this.remotes.remotes().map((r) => ({ id: r.id, name: r.name, state: this.remotes.status()[r.id]?.state ?? 'reconnecting' })),
  );
  /** The remote whose folder browser is open. */
  protected readonly folderBrowser = signal<{ id: string; name: string } | null>(null);
  /** Background tasks of the Claude tabs (badge, status line, panel). */
  protected readonly bg = inject(BgTasks);
  protected readonly paneLoading = inject(PaneLoading);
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
  private readonly paneRef = viewChild<AgentCellComponent>('cell');
  private readonly groupRef = viewChild(GroupViewComponent);
  private readonly injector = inject(Injector);
  private stripObserver: ResizeObserver | null = null;
  /** Title-bar menus for narrow windows: every tab, and the ⋯ overflow. */
  protected readonly tabListOpen = signal(false);
  protected readonly moreOpen = signal(false);

  protected onChromePointer(e: Event): void {
    const t = e.target as Element | null;
    if (this.tabListOpen() && !t?.closest?.('.tlist-wrap')) this.tabListOpen.set(false);
    if (this.moreOpen() && !t?.closest?.('.more-wrap')) this.moreOpen.set(false);
  }
  /** Tab strip overflow: thumb position/size in % of the strip, or null when it all fits. */
  readonly stripScroll = signal<{ left: number; width: number; atStart: boolean; atEnd: boolean } | null>(null);
  readonly workspaces = signal<WorkspaceDto[]>([]);
  /** The first state load finished (or failed): until then there is nothing to
   * show, and the first-run card must not flash while projects are on their way. */
  readonly loaded = signal(false);
  readonly selectedWorkspaceId = signal<string | null>(null);
  /** Selected agent of the selected workspace. */
  readonly selectedId = signal<string | null>(null);
  readonly error = signal<string | null>(null);
  readonly version = signal<string | null>(null);
  /** hmux Dev build (compile-time flavour): shows a DEV tag in the title bar. */
  /** Title-bar tag for the side-by-side builds (DEV / QA); none in prod. */
  readonly flavorTag = signal<{ label: string; tone: string; title: string } | null>(null);
  /** Settings is a modal over the pane (which stays mounted behind it). */
  readonly settingsOpen = signal(false);
  /** Usage history is a modal over the pane, like Settings (opened from the usage card or ⌘K). */
  readonly usageHistoryOpen = signal(false);
  /** The Settings section to open on (Board when arriving from the board's link). */
  protected readonly settingsSection = signal<SettingsSection | undefined>(undefined);
  /** The Git view (history graph and the main checkout's changes) replaces the tab area while open, like the board. */
  private readonly gitView = inject(GitViewService);
  readonly gitOpen = this.gitView.visible;
  /** Whether the current project is a git repo (reported by the pill). */
  readonly gitRepo = signal(false);
  /** Bumped after a commit or push so the pill refreshes at once. */
  protected readonly gitTick = signal(0);
  /** The ticket board replaces the tab area while open. */
  private readonly boardSvc = inject(BoardService);
  readonly boardOpen = this.boardSvc.visible;
  /** ⌘K command palette, also a modal over the pane. */
  readonly paletteOpen = signal(false);
  /** Wall clock for the running timers; ticks each second only while one is shown. */
  readonly now = signal(Date.now());
  /** Starts on the mirrored theme (not Dark) so the first settings-less frame keeps the pre-boot theme. */
  readonly settings = signal<SettingsDto>({ ...DEFAULT_SETTINGS, theme: readStoredTheme() });
  /** macOS is in dark appearance (live; drives the `system` theme). */
  private readonly systemDark = signal(systemPrefersDark());
  /** A theme being previewed in Settings' picker (not saved); null = show the saved one. */
  protected readonly themePreview = signal<ThemeId | null>(null);
  /** The theme the window and terminals render: preview, else saved, `system` resolved. */
  protected readonly resolvedTheme = computed<ResolvedTheme>(() =>
    resolveTheme((this.settingsOpen() ? this.themePreview() : null) ?? this.settings().theme, this.systemDark()),
  );
  /** Claude plan usage (title-bar meter); null until any was observed. */
  readonly usage = signal<UsageDto | null>(null);
  /** Usage poll state for the card's footer. */
  readonly usageStatus = signal<UsageStatusDto | null>(null);
  /** A newer hmux ready to install: shows the title bar's Update pill. */
  readonly update = signal<UpdateDto | null>(null);
  /** Bottom-right notice after an update ("Updated to hmux 0.3.8"); fades after a few seconds. */
  readonly toast = signal<string | null>(null);
  private toastTimer: ReturnType<typeof setTimeout> | undefined;
  /** The update/board toast's notification center entry. */
  private toastNid: number | undefined;
  private readonly notifications = inject(NotificationCenter);
  readonly agentToasts = signal<AgentToast[]>([]);
  private agentToastSeq = 0;
  private agentToastTimers = new Map<number, ReturnType<typeof setTimeout>>();
  /** Downloading and installing; the app relaunches when done. */
  readonly updating = signal(false);
  /** The workspace on screen: the selected one, else the first (never a stale id). */
  readonly workspace = computed(() => {
    const list = this.workspaces();
    const id = this.selectedWorkspaceId();
    return list.find((w) => w.id === id) ?? list[0] ?? null;
  });
  /** The board needs a git project: the home workspace has none, so no board there. */
  readonly boardAvailable = computed(() => {
    const w = this.workspace();
    return !!w && !w.isHome;
  });
  /** Git needs a project that is a repo: never the home workspace. */
  readonly gitAvailable = computed(() => {
    const w = this.workspace();
    return !!w && !w.isHome && this.gitRepo();
  });
  /** Agent id → last status change, for the board's ticket timers (they match the tabs). */
  protected readonly agentSince = computed(() => {
    const out: Record<string, number> = {};
    const anchors = this.workAnchors();
    for (const a of this.workspace()?.agents ?? []) {
      const since = anchors[a.id] ?? a.statusChangedMs;
      if (since != null) out[a.id] = since;
    }
    return out;
  });
  /**
   * The split group the selected tab belongs to (its focused cell), if two or
   * more of its members still exist. A non-member shows full-screen and leaves
   * every group untouched.
   */
  readonly activeGroup = computed(() => {
    const ws = this.workspace();
    const id = this.cellIdOf(this.selectedId());
    const g = ws && id ? groupOf(ws.groups ?? [], id) : null;
    if (!g || !ws) return null;
    const live = new Set(ws.agents.map((a) => a.id));
    return leaves(g.tree).filter((l) => live.has(l)).length >= 2 ? g : null;
  });
  /**
   * The cell a tab lives in: a subagent or reviewer tab shows inside its
   * lead's cell (so a group never changes shape), anything else is its own.
   */
  protected cellIdOf(id: string | null): string | null {
    if (!id) return null;
    const agents = this.workspace()?.agents ?? [];
    const a = agents.find((x) => x.id === id);
    const lead = a?.parentId ?? a?.reviewOf;
    return lead && agents.some((x) => x.id === lead) ? lead : id;
  }
  /** The selected subagent/reviewer tab and the lead cell it fills, if any. */
  protected readonly shownChild = computed(() => {
    const a = this.selectedAgent();
    const lead = a ? this.cellIdOf(a.id) : null;
    return a && lead && lead !== a.id ? { leadId: lead, agent: a } : null;
  });
  readonly selectedAgent = computed(() => {
    const id = this.selectedId();
    return this.workspace()?.agents.find((a) => a.id === id) ?? null;
  });
  /** String keys, so status events and refetches (new objects, same ids) don't re-run effects reading them. */
  private readonly workspaceKey = computed(() => this.workspace()?.id ?? null);
  private readonly selectedAgentKey = computed(() => this.selectedAgent()?.id ?? null);
  readonly mac = IS_MAC;
  /** ⌘K Model… / Effort… / Mode…: open that footer picker on the selected Claude tab. */
  private pickerEntries(): PaletteEntry[] {
    const a = this.selectedAgent();
    if (a?.kind !== 'acp') return [];
    const rows = [['model', 'Model…', '⌥P'], ['thought_level', 'Effort…', '⌥E'], ['mode', 'Mode…', '⌥M']] as const;
    return rows.map(([category, label, hint]) => ({ id: `picker:${category}`, group: 'Actions' as const, label, hint, run: () => this.pickerShortcuts.ask(a.id, category) }));
  }
  /** Everything ⌘K can do: switch agent (any project), switch project, actions. */
  readonly paletteItems = computed<PaletteEntry[]>(() => {
    const cur = this.workspace();
    const list = this.workspaces();
    const ordered = [...list.filter((w) => w.id === cur?.id), ...list.filter((w) => w.id !== cur?.id)];
    const agents: PaletteEntry[] = ordered.flatMap((w) =>
      w.agents.map((a) => ({
        id: `agent:${a.id}`,
        group: 'Agents' as const,
        label: a.name,
        detail: w.name,
        hint: this.paletteStatus(a),
        agent: a,
        run: () => this.focusAgent(a.id),
      })),
    );
    const projects: PaletteEntry[] = list.map((w, i) => ({
      id: `ws:${w.id}`,
      group: 'Projects' as const,
      label: w.name,
      detail: tildePath(w.path),
      hint: i < 9 ? `⌥⌘${i + 1}` : undefined,
      ...(w.isHome ? { icon: 'home' as const } : { tile: { initials: initials(w.name), colour: tileColour(w.id) } }),
      run: () => this.pickWorkspace(w.id),
    }));
    const actions: PaletteEntry[] = [
      { id: 'new:acp', group: 'Actions', label: 'New Claude tab', icon: 'claude', hint: '⌥⌘T', run: () => void this.newAgent('acp') },
      { id: 'new:cursor', group: 'Actions', label: 'New Cursor tab', icon: 'plus', run: () => void this.newAgent('cursor') },
      { id: 'new:claude', group: 'Actions', label: 'New Claude Code agent', icon: 'claude', hint: '⌘T', run: () => void this.newAgent('claude') },
      { id: 'new:shell', group: 'Actions', label: 'New Terminal', icon: 'terminal', hint: '⇧⌘T', run: () => void this.newAgent('shell') },
      { id: 'add', group: 'Actions', label: 'Add project…', icon: 'folder', run: () => void this.addWorkspace() },
      ...this.pickerEntries(),
      ...(this.boardAvailable() ? [{ id: 'board', group: 'Actions' as const, label: 'Board', hint: '⌘B', run: () => this.toggleBoard() }] : []),
      ...(this.settings().usageMeter ? [{ id: 'usage-history', group: 'Actions' as const, label: 'Usage history', run: () => this.openUsageHistory() }] : []),
      { id: 'settings', group: 'Actions', label: 'Settings', icon: 'gear', hint: '⌘,', run: () => this.openSettingsAt(undefined) },
      ...(this.gitAvailable() && cur
        ? [
            { id: 'git-history', group: 'Actions' as const, label: 'Git: History', hint: '⌘G', run: () => this.openGit('history') },
            { id: 'git', group: 'Actions' as const, label: 'Git: Changes', run: () => this.openGit('changes') },
          ]
        : []),
    ];
    return [...agents, ...projects, ...actions];
  });
  /** Last-selected agent per workspace (seeded from the backend's lastAgentId). */
  private lastAgent: Record<string, string> = {};
  /** Whether each workspace was on its board (not its tabs) when you left it. */
  private boardWas: Record<string, boolean> = {};
  /** A focus-agent event that arrived before the state did. */
  private pendingFocus: string | null = null;
  /** A ticket to open once the state has loaded (see `openTicket`). */
  private pendingTicket: TicketRef | null = null;
  /** Orders getState refetches: only the newest one is applied. */
  private stateSeq = 0;
  /** Workspace whose removal is in flight (its agent-removed events must not select a sibling). */
  private removingWs: string | null = null;
  /** Latest agent-status per agent, tagged with the refetch seq current when it arrived. */
  private readonly liveStatus = new Map<
    string,
    { status: string; statusChangedMs?: number; claudeActive?: boolean; seq: number }
  >();
  private unlisteners: (() => void)[] = [];
  private destroyed = false;

  /** When the account was last checked (ms), to throttle the checks. */
  private authCheckedAt = 0;

  /**
   * Ask Rust for the login status. It reloads the Claude tabs when the account
   * changed, so a login done in a Terminal tab or outside hmux is noticed even
   * with no chat pane mounted. At most once per 2 s; errors ignored.
   */
  private checkAccount(): void {
    const now = Date.now();
    if (now - this.authCheckedAt < 2000) return;
    this.authCheckedAt = now;
    try {
      this.api.authStatus().catch(() => {});
    } catch {
      // not available
    }
  }

  @HostListener('window:focus')
  protected onWindowFocus(): void {
    this.checkAccount();
  }

  @HostListener('document:visibilitychange')
  protected onVisibility(): void {
    if (document.visibilityState === 'visible') this.checkAccount();
  }

  constructor() {
    this.drag.onDrop = (id, target) => this.dropTab(id, target);
    // Appearance > Font size scales all UI text (CSS calc against --text-scale; see uiTextScale).
    effect(() => {
      document.documentElement.style.setProperty('--text-scale', String(uiTextScale(this.settings().fontSize)));
    });
    // Theme: `<html data-theme>` always holds the resolved id (previews included).
    effect(() => applyTheme(this.resolvedTheme()));
    // The saved setting (never a preview) is mirrored for the next launch's pre-boot apply.
    effect(() => mirrorTheme(this.settings().theme));
    // macOS appearance: follow live; tell the backend so new Claude Code tabs launch matching.
    const stopWatching = watchSystemDark((dark) => this.systemDark.set(dark));
    this.unlisteners.push(stopWatching);
    effect(() => void this.api.setSystemDark(this.systemDark()).catch(() => {}));
    // Tell the backend when the board or Settings covers the tabs, so a
    // pane under it still gets its toasts and banners.
    effect(() => {
      const open = this.boardOpen() || this.settingsOpen() || this.usageHistoryOpen() || this.gitOpen();
      untracked(() => this.api.setOverlayOpen(open).catch(() => {}));
    });
    // Looking at a tab or an open ticket reads its notifications (they stay in the center).
    effect(() => {
      const overlay = this.settingsOpen() || this.usageHistoryOpen() || this.gitOpen();
      if (overlay) return;
      const ws = this.workspaceKey();
      if (this.boardOpen()) {
        const t = ws ? this.boardSvc.selectedId(ws) : null;
        if (ws && t !== null) untracked(() => this.notifications.markTicketRead(ws, t));
        return;
      }
      const id = this.selectedAgentKey();
      if (id) untracked(() => this.notifications.markAgentRead(id));
    });
    // Landing on the home workspace takes the board with it (no board there).
    effect(() => {
      if (!this.boardAvailable()) untracked(() => this.boardOpen.set(false));
    });
    // Likewise Git: home, or a folder that is not a repo, closes it.
    effect(() => {
      if (!this.gitAvailable()) untracked(() => this.closeGit());
    });
    // The meter turning off takes its history view with it.
    effect(() => {
      if (!this.settings().usageMeter) this.usageHistoryOpen.set(false);
    });
    // Selecting a Claude tab: has the account changed meanwhile?
    effect(() => {
      if (this.selectedAgent()?.kind === 'acp' && this.selectedAgent()?.acpAgent !== 'cursor') untracked(() => this.checkAccount());
    });
    // Focus and select an inline rename field when it appears.
    effect(() => {
      const el = this.renameRef()?.nativeElement ?? this.wsRenameRef()?.nativeElement;
      if (el) {
        el.focus();
        el.select();
      }
    });
    // Settings or the palette closing hands the keyboard back to the terminal.
    let wasOpen = false;
    afterRenderEffect(() => {
      const open = this.settingsOpen() || this.paletteOpen() || this.boardOpen() || this.gitOpen();
      if (wasOpen && !open) this.focusMain();
      wasOpen = open;
    });
    // Keep the selected tab in view when the strip overflows (⌘N, banners).
    afterRenderEffect(() => {
      this.selectedId();
      const tab = this.stripRef()?.nativeElement.querySelector<HTMLElement>('.tab.selected');
      this.workspace();
      tab?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
      // Not tracked: measuring reads the scroll-indicator signal, and re-running
      // this effect on every scroll would snap the strip back to the selected tab.
      untracked(() => this.measureStrip());
    });
    // Keep each agent's working clock across a turn that ends while a background task runs.
    effect(() => {
      const prev = untracked(() => this.workAnchors());
      const next: Record<string, number> = {};
      for (const w of this.workspaces()) {
        for (const a of w.agents) {
          const v = nextWorkAnchor(prev[a.id], a.status, a.statusChangedMs ?? null, this.bg.running(a.id));
          if (v !== undefined) next[a.id] = v;
        }
      }
      const same = Object.keys(next).length === Object.keys(prev).length && Object.keys(next).every((k) => next[k] === prev[k]);
      if (!same) this.workAnchors.set(next);
    });
    // Tick once a second, but only while a running Claude tab (or a running
    // subagent chip) shows its timer.
    effect((onCleanup) => {
      const live = this.workspace()?.agents.some(
        (a) =>
          this.isClaude(a) &&
          ((a.status === 'running' && a.statusChangedMs != null) || this.waitingOnBg(a) || a.subagents?.some((s) => s.running)),
      );
      if (!live) return;
      this.now.set(Date.now());
      const t = setInterval(() => this.now.set(Date.now()), 1000);
      onCleanup(() => clearInterval(t));
    });
    afterNextRender(() => {
      if (typeof ResizeObserver === 'undefined') return;
      this.stripObserver = new ResizeObserver(() => this.measureStrip(true));
      effect(
        () => {
          this.workspace(); // tabs added, removed or changed: observe the new groups
          this.stripObserver?.disconnect();
          const el = this.stripRef()?.nativeElement;
          if (!el) return;
          this.stripObserver?.observe(el);
          // The strip's own width is fixed; what changes is its content (a
          // timer gaining a digit, a chip appearing), so watch the groups too.
          el.querySelectorAll('.grp').forEach((g) => this.stripObserver?.observe(g));
        },
        { injector: this.injector },
      );
    });
  }

  async ngOnInit(): Promise<void> {
    // Capture phase: runs before xterm's textarea handlers see the key.
    window.addEventListener('keydown', this.onKeydown, true);
    void this.remotes.init();
    const subs = await Promise.all([
      this.api.onAgentStatus((e) => this.setStatus(e.agentId, e.status, e.claudeActive)),
      this.api.onFocusAgent((e) => this.focusAgent(e.agentId)),
      this.api.onAgentToast((e) => this.addAgentToast(e)),
      this.api.onOpenTicket((e) => this.openTicket(e.workspaceId, e.ticketId)),
      this.api.onAgentRemoved((e) => this.dropAgent(e.agentId)),
      this.api.onAgentUpdated((e) => this.patchAgent(e.agentId, { name: e.name })),
      this.api.onAgentModel((e) =>
        this.patchAgent(
          e.agentId,
          {
            model: e.model,
            modelId: e.modelId,
            ...(e.modelChoice === undefined ? {} : { modelChoice: e.modelChoice }),
            ...(e.effort === undefined ? {} : { effort: e.effort }),
            ...(e.contextPct === undefined ? {} : { contextPct: e.contextPct }),
          },
        ),
      ),
      this.api.onTeammatesChanged((e) => this.onTeammates(e.agentId, e.teammates)),
      this.api.onSubagentsChanged((e) => this.patchAgent(e.agentId, { subagents: e.subagents })),
      this.api.onAcpSubagents((e) => void this.refreshSubs(e.agentId)),
      this.api.onWorkspacesChanged(() => void this.refetch()),
      // A remote came up, went away or reconnected: events may have been missed.
      this.api.onResync(() => void this.refetch()),
      // A remote's alert: its machine has no screen, so this one shows the banner.
      this.api.onRemoteBanner((b) => void this.api.showBanner(b).catch(() => {})),
      this.api.onFileDrop((e) => this.onFileDrop(e)),
      this.api.onWorkspaceRemoved((e) => this.dropWorkspace(e.workspaceId)),
      this.api.onSettingsChanged((s) => this.settings.set(s)),
      this.api.onUsageChanged((u) => this.usage.set(u)),
      this.api.onUsageStatus((s) => this.usageStatus.set(s)),
      this.api.onUpdateAvailable((u) => this.update.set(u)),
    ]);
    if (this.destroyed) subs.forEach((u) => u());
    else this.unlisteners.push(...subs);
    this.api.appVersion().then((v) => this.version.set(v), () => {});
    this.api.appFlavor().then(
      (f) => {
        this.flavorTag.set(
          f === 'dev'
            ? { label: 'Dev', tone: 'dev', title: 'hmux Dev build: separate data, tmux server and app from hmux' }
            : f === 'qa'
              ? { label: 'QA', tone: 'qa', title: 'hmux QA build: its own data, tmux server and app, for testing' }
              : { label: 'Beta', tone: 'beta', title: 'hmux is in beta' },
        );
      },
      () => {},
    );
    // Defaults until (or if never) loaded: a missing settings file is not an error.
    this.api.getSettings().then((s) => this.settings.set(s), () => {});
    this.api.getUsageStatus().then((s) => this.usageStatus.set(s), () => {});
    this.api.updateAvailable().then((u) => u && this.update.set(u), () => {});
    this.api.updatedTo().then((v) => v && this.showToast(`Updated to hmux ${v}`), () => {});
    // An event that raced ahead of this fetch is newer; keep it.
    this.api.getUsage().then((u) => {
      if (u && (this.usage()?.observedMs ?? -1) < u.observedMs) this.usage.set(u);
    }, () => {});
    await this.refetch();
  }

  private showToast(text: string): void {
    clearTimeout(this.toastTimer);
    this.toastNid = this.notifications.add({ kind: 'info', title: text, body: '' });
    this.toast.set(text);
    this.toastTimer = setTimeout(() => this.toast.set(null), 6000);
  }

  private addAgentToast(e: AgentToastEvent): void {
    const nid = this.notifications.add({ kind: e.kind, title: e.title, body: e.body, ...(e.agentId ? { agentId: e.agentId } : {}), ...(e.ticket ? { ticket: e.ticket } : {}) });
    // Raised while the owner was away (a macOS banner showed) or with banners
    // off, or about no tab: it waits in the notification center, no in-app toast.
    const agentId = e.agentId;
    if (e.toast === false || !agentId) return;
    const id = ++this.agentToastSeq;
    const next = [...this.agentToasts(), { ...e, agentId, id, nid }];
    next.slice(0, -3).forEach((t) => this.clearAgentToastTimer(t.id));
    this.agentToasts.set(next.slice(-3));
    this.startAgentToastTimer(id);
  }

  private startAgentToastTimer(id: number): void {
    this.clearAgentToastTimer(id);
    this.agentToastTimers.set(id, setTimeout(() => this.dismissAgentToast(id), 6000));
  }

  private clearAgentToastTimer(id: number): void {
    clearTimeout(this.agentToastTimers.get(id));
    this.agentToastTimers.delete(id);
  }

  /** Hover or focus inside a toast holds it open. */
  pauseAgentToast(id: number): void {
    this.clearAgentToastTimer(id);
  }

  resumeAgentToast(id: number): void {
    if (this.agentToasts().some((t) => t.id === id)) this.startAgentToastTimer(id);
  }

  dismissAgentToast(id: number): void {
    this.clearAgentToastTimer(id);
    this.agentToasts.update((l) => l.filter((t) => t.id !== id));
  }

  openAgentToast(t: AgentToast): void {
    this.notifications.markRead(t.nid);
    if (t.ticket) this.openTicket(t.ticket.workspaceId, t.ticket.ticketId);
    else this.focusAgent(t.agentId);
    this.dismissAgentToast(t.id);
  }

  /**
   * The toast's ×: seen, so read. A toast that times out or is pushed out by
   * newer ones stays unread in the notification center.
   */
  closeAgentToast(t: AgentToast): void {
    this.notifications.markRead(t.nid);
    this.dismissAgentToast(t.id);
  }

  dismissToast(): void {
    if (this.toastNid !== undefined) this.notifications.markRead(this.toastNid);
    clearTimeout(this.toastTimer);
    this.toast.set(null);
  }

  ngOnDestroy(): void {
    this.drag.cancel();
    clearTimeout(this.toastTimer);
    this.agentToastTimers.forEach(clearTimeout);
    this.agentToastTimers.clear();
    this.destroyed = true;
    window.removeEventListener('keydown', this.onKeydown, true);
    this.stripObserver?.disconnect();
    this.unlisteners.forEach((u) => u());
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

  /** The strip was scrolled to its end the last time it was measured. */
  private stripAtEnd = false;

  /**
   * Recompute the drawn scroll indicator for the tab strip. When the content
   * itself changed (`contentChanged`: a timer gained a digit, a chip came or
   * went) and the owner was at the end, stay at the end instead of letting
   * the growth push it out of reach.
   */
  measureStrip(contentChanged = false): void {
    const el = this.stripRef()?.nativeElement;
    if (!el || el.scrollWidth <= el.clientWidth + 1) {
      this.stripAtEnd = false;
      if (this.stripScroll()) this.stripScroll.set(null);
      return;
    }
    if (contentChanged && this.stripAtEnd) el.scrollLeft = el.scrollWidth - el.clientWidth;
    const { scrollLeft, scrollWidth, clientWidth } = el;
    const next = {
      left: (scrollLeft / scrollWidth) * 100,
      width: (clientWidth / scrollWidth) * 100,
      atStart: scrollLeft <= 1,
      atEnd: scrollLeft + clientWidth >= scrollWidth - 1,
    };
    this.stripAtEnd = next.atEnd;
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

  /** Presented as Claude: a Claude agent, or a Terminal running Claude Code. */
  isClaude(agent: AgentDto): boolean {
    return claudeLike(agent);
  }

  /** Shells have no needs-you/done states: they show a dot only when stopped. */
  showDot(agent: AgentDto): boolean {
    return this.isClaude(agent) || agent.status === 'stopped';
  }

  /** Status in words: Claude agents their status, shells "Terminal" (or Stopped). */
  statusText(agent: AgentDto): string {
    return this.showDot(agent) ? statusLabel(agent.status) : 'Terminal';
  }

  /** Running time since the last status change ("4:12"), or null when unknown. */
  /** Palette status: a running Claude agent also shows how long it has been running, like its tab. */
  private paletteStatus(a: AgentDto): string {
    const t = this.isClaude(a) && a.status === 'running' ? this.elapsed(a) : null;
    return t ? `${this.statusText(a)} · ${t}` : this.statusText(a);
  }

  elapsed(agent: AgentDto): string | null {
    const since = this.workAnchors()[agent.id] ?? agent.statusChangedMs;
    return since == null ? null : formatElapsed(this.now() - since);
  }

  /** Start of each agent's continuous working clock (see `nextWorkAnchor`). */
  private readonly workAnchors = signal<Record<string, number>>({});

  /** The turn ended but a background command (a test run) is still going: the agent is still working. */
  protected waitingOnBg(a: AgentDto): boolean {
    return this.workAnchors()[a.id] !== undefined && this.bg.running(a.id) > 0;
  }

  /** Download, install and relaunch. On success the app restarts, so this only returns on failure. */
  async installUpdate(): Promise<void> {
    if (this.updating()) return;
    this.updating.set(true);
    try {
      await this.api.installUpdate();
    } catch (e) {
      this.updating.set(false);
      this.error.set(String(e));
    }
  }

  togglePalette(): void {
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.settingsOpen.set(false);
    this.usageHistoryOpen.set(false);
    this.paletteOpen.update((o) => !o);
  }

  /** Tab tooltip: name, status, its ⌘N shortcut (first nine only) and the agent that opened it. */
  tabTitle(agent: AgentDto, index: number): string {
    const key = index < 9 ? ` · ⌘${index + 1}` : '';
    const by = agent.createdBy ? ` · created by ${agent.createdBy}` : '';
    return `${agent.name} — ${this.statusText(agent)}${key}${by}`;
  }

  /** Tab ×: same as the menu's Remove (confirm first). */
  closeTab(agent: AgentDto): Promise<void> {
    return this.onMenuAction('remove', agent);
  }

  /** Tab click: show it (closing settings). */
  /** Teammate pane shown in each lead's terminal (`null`/absent = the lead). */
  protected readonly focusedPane = signal<Record<string, string | null>>({});
  private readonly collapsedLeads = signal<Record<string, boolean>>({});

  protected tray(a: AgentDto) {
    return trayState(a, this.isCol(a.id));
  }
  protected readonly mateColor = mateColor;
  protected readonly chipState = chipState;
  protected readonly subagentTitle = subagentTitle;
  protected readonly chipsOpen = signal<string | null>(null);

  protected sinceStart(startedMs: number): string {
    return formatElapsed(this.now() - startedMs);
  }

  protected isCol(leadId: string): boolean {
    return this.collapsedLeads()[leadId] ?? isCollapsed(leadId);
  }

  protected toggleTray(leadId: string): void {
    const next = !this.isCol(leadId);
    setCollapsed(leadId, next);
    this.collapsedLeads.update((m) => ({ ...m, [leadId]: next }));
  }

  /** Click on a lead tab: select it and, if a teammate was showing, go back to the lead. */
  protected pickLead(a: AgentDto): void {
    this.pickAgent(a.id);
    // With a team, always ask: tmux's own zoom may have changed behind our back.
    if (a.teammates?.length) this.showPane(a.id, null, true);
  }

  protected pickTeammate(a: AgentDto, paneId: string): void {
    this.pickAgent(a.id);
    this.showPane(a.id, paneId, true);
  }

  /**
   * Show `paneId` (null = the lead) in the lead's terminal: hmux zooms one
   * pane at a time, so teammates are tabs, never tmux splits. `force` asks
   * tmux even if we think it already shows that pane.
   */
  private showPane(leadId: string, paneId: string | null, force = false): void {
    const current = this.focusedPane()[leadId] ?? null;
    if (current === paneId && !force) return;
    this.focusedPane.update((m) => ({ ...m, [leadId]: paneId }));
    this.api
      .focusTeammate(leadId, paneId)
      .catch((e: unknown) => this.error.set(`Could not switch pane: ${errText(e)}`));
  }

  /** teammates-changed: store them; a focused teammate that vanished sends the view back. */
  private onTeammates(leadId: string, teammates: AgentDto['teammates']): void {
    const before = this.workspaceOf(leadId)?.agents.find((a) => a.id === leadId)?.teammates ?? [];
    this.patchAgent(leadId, { teammates });
    const list = teammates ?? [];
    if (list.length === 0) {
      // The team is gone (tmux returns the lone pane to full size itself).
      this.focusedPane.update((m) => ({ ...m, [leadId]: null }));
      return;
    }
    const focused = this.focusedPane()[leadId] ?? null;
    const target = focused !== null && list.some((t) => t.paneId === focused) ? focused : null;
    // A new pane splits the window and unzooms it: show the current view again.
    const grew = list.some((t) => !before.some((b) => b.paneId === t.paneId));
    if (grew || target !== focused) this.showPane(leadId, target, true);
  }

  pickAgent(id: string): void {
    this.settingsOpen.set(false);
    this.boardOpen.set(false);
    this.gitView.hide();
    this.closeSub();
    this.bg.open.set(null);
    // A banner or chip can point at a subagent whose tab was closed.
    if (this.workspaceOf(id)?.agents.find((a) => a.id === id)?.parentId) this.openSubTabIds.update((s) => new Set(s).add(id));
    this.select(id);
  }

  /** hmux-owned subagents of each Claude tab, as the backend last listed them. */
  protected readonly acpSubs = signal<Record<string, AcpSubagentDto[]>>({});
  /** Subagents whose tab is open (a closed one is a chip). */
  private readonly openSubTabIds = signal<ReadonlySet<string>>(new Set());
  private readonly seenSubs = new Set<string>();
  protected readonly top = topLevel;

  protected hasSubTabs(agents: AgentDto[], lead: AgentDto): boolean {
    return subsOf(agents, lead.id).length > 0 || reviewsOf(agents, lead.id).length > 0;
  }

  protected openSubTabs(agents: AgentDto[], lead: AgentDto): AgentDto[] {
    const open = this.openSubTabIds();
    return [...subsOf(agents, lead.id).filter((s) => open.has(s.id)), ...reviewsOf(agents, lead.id)];
  }

  /** The lead has a teammate (its Tasks button shows). */
  protected hasTeammates(lead: AgentDto): boolean {
    return (this.acpSubs()[lead.id] ?? []).some((s) => s.teammate);
  }

  /** A teammate's tab dot colour, by its place on the team; none for a plain subagent. */
  protected subColor(lead: AgentDto, s: AgentDto): string | null {
    const mates = (this.acpSubs()[lead.id] ?? []).filter((m) => m.teammate);
    const i = mates.findIndex((m) => m.id === s.id);
    return i < 0 ? null : memberColor(i);
  }

  protected subTitle(lead: AgentDto, s: AgentDto): string {
    const branch = (this.acpSubs()[lead.id] ?? []).find((m) => m.id === s.id)?.worktreeBranch;
    return s.name + ' — ' + this.statusText(s) + (branch ? ` · ${branch}` : '');
  }

  protected subChips(lead: AgentDto) {
    // A subagent removed since the last listing has no agent here any more.
    const here = new Set((this.workspaceOf(lead.id)?.agents ?? []).map((a) => a.id));
    return chipsFor((this.acpSubs()[lead.id] ?? []).filter((s) => here.has(s.id)), this.openSubTabIds());
  }

  /** Right-click on a closed subagent's chip: the agent menu (Remove). */
  protected openSubChipMenu(ev: MouseEvent, id: string): void {
    const agent = this.workspaceOf(id)?.agents.find((a) => a.id === id);
    if (agent) this.openMenu(ev, agent);
  }

  protected leadNameOf(a: AgentDto): string | null {
    return a.parentId ? (this.workspaceOf(a.id)?.agents.find((x) => x.id === a.parentId)?.name ?? null) : null;
  }

  /** Close a subagent's tab: stop its process, keep its conversation, leave a chip. */
  protected closeSubTab(s: AgentDto, stop = true): void {
    this.openSubTabIds.update((o) => {
      const n = new Set(o);
      n.delete(s.id);
      return n;
    });
    if (stop) void this.api.stopAgent(s.id).catch(() => {});
    if (this.selectedId() === s.id && s.parentId) this.pickAgent(s.parentId);
  }

  protected reopenSubTab(id: string): void {
    this.pickAgent(id);
  }

  /** Ask for a Claude tab's subagents; add new ones as tabs, drop vanished ones. */
  private async refreshSubs(leadId: string): Promise<void> {
    let subs: AcpSubagentDto[];
    try {
      subs = await this.api.acpSubagents(leadId);
    } catch {
      return;
    }
    if (this.destroyed) return;
    const before = this.acpSubs()[leadId] ?? [];
    this.acpSubs.update((m) => ({ ...m, [leadId]: subs }));
    // Like Claude Code's subagents, a finished one ends: once hmux stops its process (a short
    // grace after it finishes, or after you look away from it) its tab tidies into a chip,
    // conversation kept.
    for (const s of subs) {
      const prev = before.find((b) => b.id === s.id);
      const wasUp = !!prev && prev.state.type !== 'not_started';
      if (!s.teammate && wasUp && s.state.type === 'not_started' && !s.ownerTouched && this.selectedId() !== s.id && this.openSubTabIds().has(s.id)) {
        // hmux already stopped its process; only the tab becomes a chip.
        this.closeSubTab(s.agent, false);
      }
    }
    const ws = this.workspaceOf(leadId);
    if (!ws) return;
    const known = new Set(ws.agents.map((a) => a.id));
    const fresh = subs.filter((s) => !known.has(s.id)).map((s) => s.agent);
    if (fresh.length) {
      this.workspaces.update((l) => l.map((w) => (w.id === ws.id ? { ...w, agents: [...w.agents, ...fresh] } : w)));
    }
    const fresh2 = subs.filter((s) => !this.seenSubs.has(s.id));
    fresh2.forEach((s) => this.seenSubs.add(s.id));
    // Only subagents that are working (or waiting for you) open as tabs. After a relaunch the
    // finished ones are chips, so the strip doesn't fill with every subagent ever spawned.
    const toOpen = fresh2.filter((s) => isTeammateTab(s) || s.running || s.needsYou || s.ownerTouched).map((s) => s.id);
    // A teammate that ended is a chip; one that starts again is a tab again.
    // Only the moment it ends: one the owner then opened from its chip stays open.
    const ended = subs.filter((s) => s.teammate && s.ended && before.some((b) => b.id === s.id && !b.ended)).map((s) => s.id);
    const back = subs.filter((s) => isTeammateTab(s) && !this.openSubTabIds().has(s.id) && before.some((b) => b.id === s.id && b.ended)).map((s) => s.id);
    toOpen.push(...back);
    for (const id of ended) if (this.selectedId() === id) this.pickAgent(leadId);
    if (toOpen.length || ended.length) {
      this.openSubTabIds.update((o) => {
        const n = new Set([...o, ...toOpen]);
        for (const id of ended) n.delete(id);
        return n;
      });
    }
    const live = new Set(subs.map((s) => s.id));
    for (const gone of subsOf(ws.agents, leadId).filter((a) => !live.has(a.id))) this.dropAgent(gone.id);
  }

  private refreshAllSubs(): void {
    for (const w of this.workspaces()) for (const a of topLevel(w.agents)) if (a.kind === 'acp' && a.acpAgent !== 'cursor') void this.refreshSubs(a.id);
    for (const w of this.workspaces()) for (const a of w.agents) if (a.kind === 'acp' && a.acpAgent !== 'cursor') void this.bg.refresh(a.id);
  }

  /** The subagent whose transcript panel is open (agent id + subagent id). */
  private readonly openSub = signal<{ agentId: string; subId: string } | null>(null);

  /** The open subagent for lead `a`, live from its list (null once it is gone). */
  protected openSubFor(a: AgentDto): SubagentDto | null {
    const o = this.openSub();
    return o && o.agentId === a.id ? (a.subagents ?? []).find((s) => s.id === o.subId) ?? null : null;
  }

  protected openSubagent(a: AgentDto, s: SubagentDto): void {
    this.pickAgent(a.id);
    this.bg.open.set(null);
    this.openSub.set({ agentId: a.id, subId: s.id });
  }

  protected closeSub(): void {
    this.openSub.set(null);
  }

  /** Type a prefix into the lead's prompt (no Enter) and go back to it. */
  protected messageViaLead(a: AgentDto, s: SubagentDto): void {
    const label = (s.label || s.agentType).replace(/[\u0000-\u001f\u007f-\u009f"]/g, ' ').trim().slice(0, 60);
    // Straight into the lead's tmux pane: the terminal view is not mounted while the panel is open.
    this.error.set(null);
    this.api
      .prefillLead(a.id, `Tell the "${label}" agent: `)
      .catch((e: unknown) => this.error.set(`Could not type into the lead: ${errText(e)}`));
    this.closeSub();
    setTimeout(() => this.focusPane());
  }

  /** Project menu pick: show it (closing settings, even for the tile already shown). */
  pickWorkspace(id: string): void {
    this.settingsOpen.set(false);
    this.switchWorkspace(id);
  }

  /** ⌘B: Tabs ⇄ Board (from Settings it goes to the Board). */
  toggleBoard(): void {
    this.setView(this.settingsOpen() ? true : !this.boardOpen());
  }

  showTabs(): void {
    this.setView(false);
  }

  showBoard(): void {
    this.setView(true);
  }

  private setView(board: boolean): void {
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.paletteOpen.set(false);
    this.settingsOpen.set(false);
    this.usageHistoryOpen.set(false);
    this.gitView.hide();
    this.boardOpen.set(board && this.boardAvailable());
  }

  /** Show the Git view (on History, Changes, or Changes with the push confirm). */
  openGit(what: GitTab | 'push' = 'history', branch?: string | null): void {
    if (!this.gitAvailable()) return;
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.paletteOpen.set(false);
    this.settingsOpen.set(false);
    this.usageHistoryOpen.set(false);
    this.boardOpen.set(false);
    this.gitView.show(what === 'push' ? { push: true } : { tab: what, branch });
  }

  closeGit(): void {
    this.gitView.hide();
  }

  /** ⌘G: Tabs ⇄ Git. */
  toggleGit(): void {
    if (this.gitOpen() && !this.settingsOpen()) this.closeGit();
    else if (this.gitAvailable()) this.openGit(this.gitOpen() ? this.gitView.tab() : 'history');
  }

  private openSettingsAt(section: SettingsSection | undefined): void {
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.paletteOpen.set(false);
    this.settingsSection.set(section);
    this.usageHistoryOpen.set(false);
    this.settingsOpen.set(true);
  }

  /** Open the usage history view (only while the usage meter is on). */
  openUsageHistory(): void {
    if (!this.settings().usageMeter) return;
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.paletteOpen.set(false);
    this.settingsOpen.set(false);
    this.usageHistoryOpen.set(true);
  }

  /** Close it and hand focus back to the usage pill (else the pane). */
  closeUsageHistory(): void {
    this.usageHistoryOpen.set(false);
    afterNextRender(
      () => {
        const pill = document.querySelector<HTMLElement>('hmx-usage-meter .pill');
        if (pill) pill.focus();
        else this.focusMain();
      },
      { injector: this.injector },
    );
  }

  onBoardNotify(text: string): void {
    this.showToast(text);
  }

  toggleSettings(): void {
    if (this.settingsOpen()) this.settingsOpen.set(false);
    else this.openSettingsAt(undefined);
  }

  /** Show another workspace. Its agents keep running; only the pane re-attaches. */
  switchWorkspace(id: string): void {
    if (id === this.workspace()?.id || !this.workspaces().some((w) => w.id === id)) return;
    this.editingId.set(null);
    this.editingWsId.set(null);
    this.error.set(null);
    const from = this.workspace()?.id;
    if (from) this.boardWas[from] = this.boardOpen();
    this.selectedWorkspaceId.set(id);
    this.selectedId.set(this.agentFor(id));
    this.boardOpen.set((this.boardWas[id] ?? false) && this.boardAvailable());
    this.api
      .selectWorkspace(id)
      .catch((e: unknown) => this.error.set(`Could not switch project: ${errText(e)}`));
  }

  /** "Add project…" and the first-run card: pick a folder, add it (or find it) and show it.
   *  With a remote's id the folder is chosen on that machine instead. */
  async addWorkspace(remoteId: string | null = null): Promise<void> {
    if (remoteId) {
      const r = this.remotes.remotes().find((x) => x.id === remoteId);
      if (r) this.folderBrowser.set({ id: r.id, name: r.name });
      return;
    }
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
    this.showAdded(ws);
  }

  /** The remote folder browser chose `path` on remote `id`. */
  async addRemoteWorkspace(id: string, path: string): Promise<void> {
    this.folderBrowser.set(null);
    let ws: WorkspaceDto;
    try {
      ws = await this.api.createWorkspace('', path, id);
    } catch (e) {
      this.error.set(`Could not add project: ${errText(e)}`);
      return;
    }
    this.showAdded({ ...ws, connectionId: id });
  }

  private showAdded(ws: WorkspaceDto): void {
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

  openWorkspaceMenu(ws: WorkspaceDto): void {
    this.wsMenu
      .open(ws, {
        rename: () => this.startWsRename(ws.id),
        reveal: () =>
          void this.api
            .revealWorkspace(ws.id)
            .catch((e: unknown) => this.error.set(`Could not reveal project: ${errText(e)}`)),
        remove: () => void this.removeWorkspace(ws.id),
        enableBoard: () => void this.enableBoard(ws),
      })
      .catch((e: unknown) => this.error.set(`Could not open menu: ${errText(e)}`));
  }

  /** A plain folder becomes a repo (after asking), so it gets the board and git panel. */
  private async enableBoard(ws: WorkspaceDto): Promise<void> {
    if (!(await this.wsMenu.confirmGitInit(ws))) return;
    try {
      await this.api.boardGitInit(ws.id);
    } catch (e) {
      this.error.set(`Could not enable the board: ${errText(e)}`);
      return;
    }
    await this.refetch();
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

  /** Rename edits the title-bar project name, so a hidden workspace (or settings' cover) gives way first. */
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

  async newAgent(kind: NewAgentKind = 'claude'): Promise<void> {
    const ws = this.workspace();
    if (!ws) return;
    let agent: AgentDto;
    try {
      agent = await this.api.createAgent(ws.id, undefined, kind);
    } catch (e) {
      this.error.set(`Could not start ${kind === 'shell' ? 'terminal' : 'agent'}: ${errText(e)}`);
      return;
    }
    this.addAndSelect(ws.id, agent);
  }

  /** A Claude tab isn't logged in: open a Terminal tab running Claude Code, where the user logs in. */
  async agentLogin(agent: AgentDto): Promise<void> {
    const ws = this.workspace();
    if (!ws) return;
    const cursor = agent.acpAgent === 'cursor';
    try {
      this.addAndSelect(ws.id, await this.api.acpLogin(ws.id, cursor ? 'cursor' : undefined));
    } catch (e) {
      this.error.set(`Could not open ${cursor ? 'cursor-agent' : 'Claude Code'} to log in: ${errText(e)}`);
    }
  }

  private addAndSelect(wsId: string, agent: AgentDto): void {
    this.error.set(null);
    this.settingsOpen.set(false);
    this.boardOpen.set(false);
    this.gitView.hide();
    this.workspaces.update((l) => l.map((w) => (w.id === wsId ? { ...w, agents: [...w.agents, agent] } : w)));
    this.select(agent.id);
  }

  /**
   * Files dropped on a terminal tab (Claude Code or Terminal): type their
   * escaped paths, as Terminal.app does. A Claude tab's chat pane handles
   * its own drops; an open subagent panel takes none.
   */
  private onFileDrop(e: FileDropEvent): void {
    const a = this.selectedAgent();
    if (this.boardOpen() || this.settingsOpen() || e.type !== 'drop' || !e.paths.length || !a || a.kind === 'acp' || this.openSubFor(a)) return;
    void this.api.writePane(a.id, shellPaths(e.paths)).catch((err: unknown) => this.error.set(`Could not drop files: ${errText(err)}`));
  }

  paneKey(id: string): string {
    return `${id}:${this.paneGen()[id] ?? 0}`;
  }

  /** Hand the keyboard back to the focused cell's terminal. */
  private focusMain(): void {
    (this.groupRef() ?? this.paneRef())?.focus();
  }

  // Per-cell lookups handed to the group view (stable references).
  protected readonly paneKeyFn = (id: string) => this.paneKey(id);
  protected readonly leadNameFn = (a: AgentDto) => this.leadNameOf(a);
  protected readonly hasTeammatesFn = (a: AgentDto) => this.hasTeammates(a);
  protected readonly elapsedFn = (a: AgentDto) => this.elapsed(a);
  protected readonly waitingOnBgFn = (a: AgentDto) => this.waitingOnBg(a);
  protected readonly openSubFn = (a: AgentDto) => this.openSubFor(a);

  /** The cell under the pointer or keyboard became the focused one. Idempotent: a click fires both pointerdown and focusin. */
  protected onFocusCell(id: string): void {
    if (this.cellIdOf(this.selectedId()) !== id) this.select(id);
  }

  protected readonly drag = inject(TabDrag);

  /**
   * Strip order: a group's members sit together (in layout order) where its
   * first member is; solo tabs stay put. A group with under two live top-level
   * members shows as plain tabs.
   */
  protected stripItems(agents: AgentDto[]): { key: string; grouped: boolean; tree?: LayoutNode; members: { a: AgentDto; i: number }[] }[] {
    const tops = this.top(agents);
    const groups = this.workspace()?.groups ?? [];
    const out: { key: string; grouped: boolean; tree?: LayoutNode; members: { a: AgentDto; i: number }[] }[] = [];
    const seen = new Set<string>();
    // `i` is the displayed position (what ⌘N and the tab list number), not the list index.
    let shown = 0;
    tops.forEach((a) => {
      if (seen.has(a.id)) return;
      const g = groupOf(groups, a.id);
      const members = g
        ? leaves(g.tree).flatMap((id) => {
            const t = tops.find((x) => x.id === id);
            return t ? [{ a: t, i: -1 }] : [];
          })
        : [];
      if (g && members.length >= 2) {
        members.forEach((m) => {
          seen.add(m.a.id);
          m.i = shown++;
        });
        out.push({ key: g.id, grouped: true, tree: g.tree, members });
      } else {
        seen.add(a.id);
        out.push({ key: a.id, grouped: false, members: [{ a, i: shown++ }] });
      }
    });
    return out;
  }

  /** Top-level tabs in the order the strip shows them (group members together). */
  protected shownTabs(agents: AgentDto[]): AgentDto[] {
    return this.stripItems(agents).flatMap((it) => it.members.map((m) => m.a));
  }

  protected dragName(id: string): string {
    return this.workspace()?.agents.find((a) => a.id === id)?.name ?? '';
  }

  /** The tab under the pointer while dragging, for its drop highlight. */
  protected dropTabId(): string | null {
    const o = this.drag.over();
    return o.kind === 'tab' ? o.agentId : null;
  }

  /** Insertion line after the last tab while a grouped tab hovers the title bar: releasing there takes it out of its split. */
  protected stripDropLine(): { left: number; top: number; height: number } | null {
    const d = this.drag.state();
    const ws = this.workspace();
    if (!d || !ws || this.drag.over().kind !== 'strip' || !groupOf(ws.groups ?? [], d.agentId)) return null;
    const tabs = document.querySelectorAll<HTMLElement>('.chrome .tabs [data-tab]');
    const last = tabs[tabs.length - 1];
    if (!last) return null;
    const r = last.getBoundingClientRect();
    return { left: r.right + 3, top: r.top + 2, height: r.height - 4 };
  }

  /** Where the dragged tab would land: the hovered cell's rect, narrowed to the zone's edge (all of it for center). */
  protected dropHighlight(): { left: number; top: number; width: number; height: number } | null {
    const o = this.drag.over();
    if (o.kind !== 'cell') return null;
    const el = document.querySelector<HTMLElement>(`[data-cell="${CSS.escape(o.agentId)}"]`);
    if (!el) return null;
    const r = el.getBoundingClientRect();
    const half = (n: number) => n / 2;
    switch (o.zone) {
      case 'left': return { left: r.left, top: r.top, width: half(r.width), height: r.height };
      case 'right': return { left: r.left + half(r.width), top: r.top, width: half(r.width), height: r.height };
      case 'top': return { left: r.left, top: r.top, width: r.width, height: half(r.height) };
      case 'bottom': return { left: r.left, top: r.top + half(r.height), width: r.width, height: half(r.height) };
      default: return { left: r.left, top: r.top, width: r.width, height: r.height };
    }
  }

  /** Press on a top-level tab: a click selects as ever; moving 6px starts a drag. */
  protected onTabDown(ev: PointerEvent, a: AgentDto): void {
    if (ev.button !== 0 || this.editingId() === a.id) return;
    const t = ev.target as HTMLElement | null;
    if (t?.closest('.close, input') || ev.shiftKey || ev.metaKey || ev.ctrlKey) return;
    this.drag.start(a.id, ev);
  }

  /** A tab was released over `target`: regroup, apply locally, save. Anything refused changes nothing. */
  private dropTab(dragId: string, target: DragTarget): void {
    const ws = this.workspace();
    if (!ws) return;
    const tops = this.top(ws.agents);
    // Same rule as the backend: an agent with a parent or reviewee is never a group member.
    const topLevelFn = (id: string) => tops.some((t) => t.id === id && !t.parentId && !t.reviewOf);
    if (!topLevelFn(dragId)) return;
    const cur = ws.groups ?? [];
    let next: GroupDto[] | null = null;
    if (target.kind === 'cell') {
      next = applyDrop(cur, dragId, { agentId: target.agentId, zone: target.zone }, topLevelFn);
    } else if (target.kind === 'tab') {
      // A solo tab pairs with the dragged one; a grouped tab takes it in beside it.
      next = applyDrop(cur, dragId, { agentId: target.agentId, zone: groupOf(cur, target.agentId) ? 'right' : 'center' }, topLevelFn);
    } else if (target.kind === 'strip' && groupOf(cur, dragId)) {
      next = removeFromGroups(cur, dragId);
    }
    if (!next) return;
    this.workspaces.update((l) => l.map((w) => (w.id === ws.id ? { ...w, groups: next! } : w)));
    this.saveGroups(ws.id, next);
  }

  /** Groups being saved, per workspace: a refetch landing meanwhile must not undo them. */
  private readonly pendingGroups = new Map<string, { groups: GroupDto[]; saves: number }>();

  /** Save groups already applied locally. A failure resyncs from the backend. */
  private saveGroups(wsId: string, groups: GroupDto[]): void {
    this.pendingGroups.set(wsId, { groups, saves: (this.pendingGroups.get(wsId)?.saves ?? 0) + 1 });
    const settle = () => {
      const p = this.pendingGroups.get(wsId);
      if (!p) return;
      if (p.saves <= 1) this.pendingGroups.delete(wsId);
      else this.pendingGroups.set(wsId, { ...p, saves: p.saves - 1 });
    };
    this.api.setGroups(wsId, groups).then(settle, (err: unknown) => {
      settle();
      this.error.set(`Could not save layout: ${errText(err)}`);
      void this.refetch();
    });
  }

  /** A divider drag ended: apply the ratio locally, then save the groups. */
  protected onRatioChange(g: GroupDto, e: { path: ('a' | 'b')[]; ratio: number }): void {
    const ws = this.workspace();
    if (!ws) return;
    const groups = ws.groups.map((x) => (x.id === g.id ? { ...x, tree: setRatio(x.tree, e.path, e.ratio) } : x));
    this.workspaces.update((l) => l.map((w) => (w.id === ws.id ? { ...w, groups } : w)));
    this.saveGroups(ws.id, groups);
  }

  /** Tabs ⌘/Ctrl- or Shift-clicked into a multiselection (always two or more, or empty). */
  protected readonly marks = signal<ReadonlySet<string>>(new Set());

  /** Marked tabs that are still in the strip, in strip order. */
  private markedIds(): string[] {
    const m = this.marks();
    return this.stripOrder().filter((id) => m.has(id));
  }

  private stripOrder(): string[] {
    return this.shownTabs(this.workspace()?.agents ?? []).map((a) => a.id);
  }

  /** Plain click shows the tab; ⌘/Ctrl toggles it in the selection, Shift selects the range from the shown tab. */
  protected onTabClick(ev: MouseEvent, a: AgentDto): void {
    if (!ev.metaKey && !ev.ctrlKey && !ev.shiftKey) {
      this.marks.set(new Set());
      this.pickLead(a);
      return;
    }
    const order = this.stripOrder();
    const shown = this.selectedId();
    const next = ev.shiftKey
      ? new Set(rangeIds(order, shown, a.id))
      : toggled(this.marks().size ? this.marks() : new Set(shown && order.includes(shown) ? [shown] : []), a.id);
    this.marks.set(next.size > 1 ? next : new Set());
  }

  /** Confirm once, then remove each agent; one failure stops the rest and reports. */
  private async removeMany(ids: string[]): Promise<void> {
    const agents = (this.workspace()?.agents ?? []).filter((a) => ids.includes(a.id));
    if (!agents.length || !(await this.menu.confirmRemoveMany(agents))) return;
    this.marks.set(new Set());
    await this.run('remove', async () => {
      for (const a of agents) {
        await this.api.removeAgent(a.id);
        this.dropAgent(a.id);
      }
    });
  }

  openMenu(ev: MouseEvent, agent: AgentDto): void {
    ev.preventDefault();
    const order = this.stripOrder();
    const marked = this.markedIds();
    if (marked.length > 1 && marked.includes(agent.id)) {
      this.menu
        .showMarked(marked.length, closeTargets(order, marked, 'others').length > 0, (action) =>
          void this.removeMany(action === 'remove' ? marked : closeTargets(order, marked, 'others')),
        )
        .catch((e: unknown) => this.error.set(`Could not open menu: ${errText(e)}`));
      return;
    }
    if (this.marks().size) this.marks.set(new Set());
    const close = order.includes(agent.id)
      ? {
          left: closeTargets(order, [agent.id], 'left').length > 0,
          right: closeTargets(order, [agent.id], 'right').length > 0,
          others: closeTargets(order, [agent.id], 'others').length > 0,
        }
      : undefined;
    this.menu
      .show(
        this.models.withChoice(agent),
        (action) => void this.onMenuAction(action, agent),
        (choice) => void this.switchModel(agent, choice),
        close,
      )
      .catch((e: unknown) => this.error.set(`Could not open menu: ${errText(e)}`));
  }

  private readonly models = inject(ModelSwitcher);

  /** Hand the keyboard back to the terminal (after the model picker). */
  focusPane(): void {
    this.focusMain();
  }

  /** Tab menu → Model ▸: show that agent (its pane must be attached), then type `/model`. */
  async switchModel(agent: AgentDto, choice: ModelChoice): Promise<void> {
    if (this.selectedAgent()?.id !== agent.id) this.focusAgent(agent.id);
    try {
      await this.models.choose(agent, choice);
    } catch (e) {
      this.error.set(`Could not switch model: ${errText(e)}`);
    }
    this.focusPane();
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
      case 'close-left':
      case 'close-right':
      case 'close-others': {
        const scope = action === 'close-left' ? 'left' : action === 'close-right' ? 'right' : 'others';
        return this.removeMany(closeTargets(this.stripOrder(), [agent.id], scope));
      }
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
   * ⌘1-9 -> agent N in the current workspace, ⌥⌘1-9 -> workspace N, ⌘T / ⇧⌘T / ⌥⌘T -> new agent / terminal / Claude tab, ⌘W -> close the selected tab
   * (not while typing in a field);
   * ⌘, toggles settings and ⌘K the palette anywhere; Esc closes settings unless a tab
   * rename field has it.
   */
  private readonly onKeydown = (e: KeyboardEvent): void => {
    const active = document.activeElement;
    // The notifications panel takes the first Esc (closes itself).
    if (e.key === 'Escape' && active?.closest('hmx-notifications .panel')) return;
    // An open dropdown takes the first Esc (closes itself; a theme preview reverts).
    if (e.key === 'Escape' && active?.closest('hmx-select .panel')) return;
    if (e.key === 'Escape' && (this.tabListOpen() || this.moreOpen())) {
      e.preventDefault();
      this.tabListOpen.set(false);
      this.moreOpen.set(false);
      return;
    }
    if (e.key === 'Escape' && this.gitOpen() && !this.paletteOpen()) {
      // The panel handles its own Esc (confirm first, then close).
      if (active?.closest('hmx-git-panel') || typingInField(active)) return;
      e.preventDefault();
      this.closeGit();
      return;
    }
    if (e.key === 'Escape' && this.usageHistoryOpen()) {
      e.preventDefault();
      this.closeUsageHistory();
      return;
    }
    if (e.key === 'Escape' && this.settingsOpen()) {
      if (typingInField(active) && !active?.closest('hmx-settings-panel')) return;
      e.preventDefault();
      this.settingsOpen.set(false);
      return;
    }
    if (e.key === 'Escape' && this.boardOpen() && !this.settingsOpen() && !this.paletteOpen()) {
      if (typingInField(active) && !active?.closest('hmx-board')) return;
      // The new-ticket draft takes the first Esc (collapses or cancels itself).
      // A ticket drawer does too.
      if (active?.closest('hmx-ticket-draft, hmx-ticket-drawer, hmx-review-drawer')) return;
      e.preventDefault();
      this.boardOpen.set(false);
      return;
    }
    const s = matchShortcut(e);
    if (!s) return;
    if (s.kind === 'git') {
      e.preventDefault();
      this.toggleGit();
      return;
    }
    if (s.kind === 'board') {
      e.preventDefault();
      if (this.boardAvailable()) this.toggleBoard();
      return;
    }
    if (s.kind === 'settings') {
      e.preventDefault();
      if (this.workspace()) this.toggleSettings();
      return;
    }
    if (s.kind === 'palette') {
      e.preventDefault();
      if (this.workspace()) this.togglePalette();
      return;
    }
    if (typingInField(active)) return;
    e.preventDefault();
    if (s.kind === 'new') {
      void this.newAgent(s.agent);
    } else if (s.kind === 'teammate') {
      const agent = this.selectedAgent();
      if (agent?.teammates?.length) {
        this.showPane(agent.id, nextTarget(agent, this.focusedPane()[agent.id] ?? null, s.dir), true);
      }
    } else if (s.kind === 'restart') {
      const agent = this.selectedAgent();
      if (agent) void this.onMenuAction('restart', agent);
    } else if (s.kind === 'close') {
      const agent = this.selectedAgent();
      if (agent) void this.closeTab(agent);
    } else if (s.kind === 'workspace') {
      const ws = this.workspaces()[s.index];
      if (ws) this.pickWorkspace(ws.id);
    } else {
      const agent = this.shownTabs(this.workspace()?.agents ?? [])[s.index];
      if (agent) this.pickAgent(agent.id);
    }
  };

  /**
   * Ticket toast or banner: show the ticket's project board with its drawer
   * open. Before the state has loaded it waits for it (like `pendingFocus`);
   * a ticket that is gone opens the board with no drawer.
   */
  openTicket(workspaceId: string, ticketId: number): void {
    if (!this.workspaces().some((w) => w.id === workspaceId)) {
      this.pendingTicket = { workspaceId, ticketId };
      return;
    }
    this.boardSvc.select(workspaceId, ticketId);
    this.settingsOpen.set(false);
    this.switchWorkspace(workspaceId);
    this.setView(true);
  }

  /** Banner click or tray: show the agent, switching workspace if needed. */
  focusAgent(agentId: string): void {
    const ws = this.workspaceOf(agentId);
    if (!ws) {
      this.pendingFocus = agentId;
      return;
    }
    this.settingsOpen.set(false);
    this.gitView.hide();
    this.switchWorkspace(ws.id);
    this.boardOpen.set(false);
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
      this.loaded.set(true);
      return;
    }
    if (seq !== this.stateSeq || this.destroyed) return;
    this.applyState(state, seq);
    this.loaded.set(true);
    this.refreshAllSubs();
  }

  private applyState(state: StateDto, appliedSeq: number): void {
    const list = state.workspaces.map((w) => {
      const saving = this.pendingGroups.get(w.id);
      return { ...w, agents: w.agents ?? [], ...(saving ? { groups: saving.groups } : {}) };
    });
    // agent-status events that arrived while this getState was in flight are
    // newer than its snapshot (events and invoke replies use separate channels).
    for (const w of list) {
      w.agents = w.agents.map((a) => {
        const s = this.liveStatus.get(a.id);
        if (!s || s.seq < appliedSeq) return a;
        return {
          ...a,
          status: s.status,
          // An event that beat the first load has no clock yet: keep the saved one while the status holds.
          statusChangedMs: s.statusChangedMs ?? (a.status === s.status ? a.statusChangedMs : Date.now()),
          claudeActive: s.claudeActive ?? a.claudeActive,
        };
      });
    }
    this.liveStatus.clear();
    // Saved notifications (from before a restart) can't open tabs that are gone.
    this.notifications.keepAgents(new Set(list.flatMap((w) => w.agents.map((a) => a.id))));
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
    const ticket = this.pendingTicket;
    this.pendingTicket = null;
    if (ticket && list.some((w) => w.id === ticket.workspaceId)) this.openTicket(ticket.workspaceId, ticket.ticketId);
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
    delete this.boardWas[id];
    if (this.editingWsId() === id) this.editingWsId.set(null);
    if (list[i].agents.some((a) => a.id === this.editingId())) this.editingId.set(null);
    for (const a of list[i].agents) this.notifications.forgetAgent(a.id);
    this.workspaces.set(list.filter((w) => w.id !== id));
    if (!shown) return;
    // The backend selected the same neighbour when it removed the workspace.
    this.selectedWorkspaceId.set(next?.id ?? null);
    this.selectedId.set(this.agentFor(next?.id ?? null));
  }

  /** Remove an agent row; if it was selected, select the next (else previous, else none) in its workspace. */
  private dropAgent(agentId: string): void {
    this.bg.forget(agentId);
    this.notifications.forgetAgent(agentId);
    const ws = this.workspaceOf(agentId);
    if (!ws) return;
    const i = ws.agents.findIndex((a) => a.id === agentId);
    const next = ws.agents[i + 1] ?? ws.agents[i - 1] ?? null;
    if (this.lastAgent[ws.id] === agentId) delete this.lastAgent[ws.id];
    if (this.editingId() === agentId) this.editingId.set(null);
    // A grouped leaf hands focus to its neighbour in the group, chosen from
    // the tree before the group is pruned below.
    const tree = groupOf(ws.groups ?? [], agentId)?.tree;
    const mate = tree ? neighbour(tree, agentId) : null;
    const focusNext = mate && ws.agents.some((a) => a.id === mate) ? mate : (next?.id ?? null);
    this.workspaces.update((l) =>
      l.map((w) =>
        w.id === ws.id
          ? { ...w, agents: w.agents.filter((a) => a.id !== agentId && a.parentId !== agentId), groups: removeFromGroups(w.groups ?? [], agentId) }
          : w,
      ),
    );
    if (this.selectedId() === agentId) this.select(ws.id === this.removingWs ? null : focusNext);
  }

  private patchAgent(agentId: string, patch: Partial<AgentDto>): void {
    this.workspaces.update((l) =>
      l.map((w) => ({
        ...w,
        agents: w.agents.map((a) => (a.id === agentId ? { ...a, ...patch } : a)),
      })),
    );
  }

  private setStatus(agentId: string, status: string, claudeActive?: boolean): void {
    const prev = this.workspaceOf(agentId)?.agents.find((a) => a.id === agentId);
    const statusChangedMs = prev ? (prev.status === status ? prev.statusChangedMs : Date.now()) : undefined;
    this.liveStatus.set(agentId, { status, statusChangedMs, claudeActive, seq: this.stateSeq });
    this.patchAgent(agentId, claudeActive === undefined ? { status, statusChangedMs } : { status, statusChangedMs, claudeActive });
  }
}
