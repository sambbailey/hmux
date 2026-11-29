import { ChangeDetectionStrategy, Component, computed, input, output, signal } from '@angular/core';
import { WorkspaceDto } from './api.service';
import { initials, railState, tileColour } from './rail';
import { statusLabel } from './status';

interface Tile {
  ws: WorkspaceDto;
  initials: string;
  colour: string;
  state: ReturnType<typeof railState>['state'];
  needs: number;
  label: string;
}

@Component({
  selector: 'agm-workspace-rail',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <nav aria-label="Projects">
      @for (t of tiles(); track t.ws.id) {
        <button
          type="button"
          class="tile"
          [class.selected]="t.ws.id === selectedId()"
          [class.dragging]="dragId() === t.ws.id"
          [attr.data-state]="t.state"
          [style.--tint]="t.colour"
          [title]="t.ws.name"
          [attr.aria-label]="t.label"
          [attr.aria-current]="t.ws.id === selectedId() ? 'true' : null"
          draggable="true"
          (click)="select.emit(t.ws.id)"
          (contextmenu)="$event.preventDefault(); contextMenu.emit(t.ws)"
          (dragstart)="onDragStart($event, t.ws.id)"
          (dragover)="onDragOver($event)"
          (drop)="onDrop($event, t.ws.id)"
          (dragend)="dragId.set(null)"
        >
          <span class="pill" aria-hidden="true"></span>
          <span class="face">{{ t.initials }}</span>
          @if (t.state === 'working') {
            <span class="ring" aria-hidden="true"></span>
          }
          @if (t.state === 'needs_you') {
            <span class="badge" aria-hidden="true">{{ t.needs }}</span>
          }
          @if (t.state === 'done') {
            <span class="dot" aria-hidden="true"></span>
          }
        </button>
      }
      <button type="button" class="add" title="Add project" aria-label="Add project" (click)="add.emit()">＋</button>
    </nav>
    <div class="foot">
      <button
        type="button"
        class="settings"
        [class.active]="settingsOpen()"
        title="Settings (⌘,)"
        aria-label="Settings"
        [attr.aria-pressed]="settingsOpen()"
        (click)="openSettings.emit()"
      >
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/>
          <circle cx="12" cy="12" r="3"/>
        </svg>
      </button>
    </div>
  `,
  styles: `
    :host {
      display: flex;
      flex-direction: column;
      width: 56px;
      height: 100%;
      box-sizing: border-box;
      position: relative;
      /* The window controls straddle rail and sidebar: give the title-bar
         band the sidebar colour and no divider so they sit on one surface. */
      background: linear-gradient(var(--sidebar-bg) 0 var(--titlebar-h), #1b1c1f var(--titlebar-h));
      overflow: hidden;
    }
    :host::after {
      content: ''; position: absolute; right: 0; top: var(--titlebar-h); bottom: 0;
      width: 1px; background: var(--hairline); pointer-events: none;
    }
    /* Tiles scroll; the settings button stays pinned below them. */
    nav {
      flex: 1; min-height: 0; overflow: hidden auto;
      display: flex; flex-direction: column; align-items: center; gap: 8px;
      padding: calc(var(--titlebar-h) + 12px) 0 12px;
    }
    .foot { flex: none; display: flex; justify-content: center; padding: 8px 0 12px; }
    .settings {
      display: grid; place-items: center; width: 32px; height: 32px; border-radius: 8px;
      color: var(--text-3); transition: background-color 120ms var(--ease), color 120ms var(--ease);
    }
    .settings:hover { color: var(--text); background: var(--hover); }
    .settings.active { color: var(--text); background: var(--selected); }
    .settings:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    button { font: inherit; padding: 0; border: 0; background: none; color: inherit; cursor: default; }
    .tile {
      position: relative; width: 40px; height: 40px; border-radius: 12px;
      background: var(--surface); transition: border-radius 0.15s var(--ease), background 0.15s var(--ease);
      outline: 2px solid transparent; outline-offset: 1px;
    }
    .tile:hover { background: #35363b; border-radius: 10px; }
    /* Selection is a fill plus the pill; outlines and rings mean working only. */
    .tile.selected { background: color-mix(in srgb, var(--tint) 18%, var(--surface)); border-radius: 10px; }
    .tile:focus-visible { outline-color: var(--accent); }
    .tile.dragging { opacity: 0.4; }
    .face {
      display: flex; align-items: center; justify-content: center; width: 100%; height: 100%;
      color: var(--tint); font-size: 14px; font-weight: 600; letter-spacing: 0.02em;
    }
    .pill {
      position: absolute; left: -8px; top: 50%; width: 4px; height: 0; border-radius: 0 4px 4px 0;
      background: var(--tint); transform: translateY(-50%); transition: height 0.15s var(--ease);
    }
    .tile:hover .pill { height: 12px; }
    .tile.selected .pill { height: 24px; }
    .badge {
      position: absolute; z-index: 1; right: -6px; top: -6px; min-width: 16px; height: 16px; padding: 0 4px;
      box-sizing: border-box; border-radius: 8px; background: var(--st-needs-you); color: #1b1c1f;
      font-size: 11px; font-weight: 700; line-height: 16px; text-align: center;
      box-shadow: 0 0 0 2px #1b1c1f;
      animation: pulse 1.6s ease-in-out infinite;
    }
    /* Same gentle pulse as the sidebar's needs-you dots. */
    @keyframes pulse { 0%, 100% { opacity: 1; } 50% { opacity: 0.55; } }
    .dot {
      position: absolute; z-index: 1; right: -4px; bottom: -4px; width: 14px; height: 14px;
      box-sizing: border-box; border-radius: 50%;
      background: var(--st-done); border: 2px solid #1b1c1f;
    }
    /* Static box that breathes: rotating a rounded square distorts it and overflows the rail. */
    .ring {
      position: absolute; inset: -4px; border-radius: 16px; pointer-events: none;
      border: 2px solid rgba(76, 141, 255, 0.6);
      animation: ring-pulse 2s ease-in-out infinite;
    }
    @keyframes ring-pulse { 0%, 100% { opacity: 0.4; } 50% { opacity: 1; } }
    @media (prefers-reduced-motion: reduce) {
      .ring { animation: none; opacity: 1; }
      .badge { animation: none; }
      .tile, .pill { transition: none; }
    }
    .add {
      width: 40px; height: 40px; border-radius: 12px; border: 1px dashed #666972; /* 3.1:1 on the rail */
      color: var(--text-2); font-size: 18px; line-height: 1;
    }
    .add:hover { color: var(--text); background: var(--hover); border-style: solid; border-color: var(--text-2); }
    .add:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
  `,
})
export class WorkspaceRailComponent {
  readonly workspaces = input.required<WorkspaceDto[]>();
  readonly selectedId = input<string | null>(null);
  readonly select = output<string>();
  readonly add = output<void>();
  readonly reorder = output<string[]>();
  readonly contextMenu = output<WorkspaceDto>();
  /** Settings is on screen: the ⚙ shows as active. */
  readonly settingsOpen = input(false);
  readonly openSettings = output<void>();

  protected readonly dragId = signal<string | null>(null);

  protected readonly tiles = computed<Tile[]>(() =>
    this.workspaces().map((ws) => {
      const { state, needsCount } = railState(ws.agents);
      const desc =
        state === 'needs_you'
          ? `${needsCount} ${statusLabel('needs_you').toLowerCase()}`
          : state === 'working'
            ? 'working'
            : state === 'done'
              ? 'done'
              : 'quiet';
      return {
        ws,
        initials: initials(ws.name),
        colour: tileColour(ws.id),
        state,
        needs: needsCount,
        label: `${ws.name}, ${desc}`,
      };
    }),
  );

  protected onDragStart(e: DragEvent, id: string): void {
    this.dragId.set(id);
    if (e.dataTransfer) {
      e.dataTransfer.effectAllowed = 'move';
      e.dataTransfer.setData('text/plain', id);
    }
  }

  protected onDragOver(e: DragEvent): void {
    if (this.dragId() !== null) {
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = 'move';
    }
  }

  protected onDrop(e: DragEvent, targetId: string): void {
    e.preventDefault();
    const from = this.dragId();
    this.dragId.set(null);
    if (from === null || from === targetId) return;
    const ids = this.workspaces().map((w) => w.id);
    const fi = ids.indexOf(from);
    const ti = ids.indexOf(targetId);
    if (fi < 0 || ti < 0) return;
    ids.splice(fi, 1);
    ids.splice(ti, 0, from);
    this.reorder.emit(ids);
  }
}
