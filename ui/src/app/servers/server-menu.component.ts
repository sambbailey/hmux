import { ChangeDetectionStrategy, Component, ElementRef, afterRenderEffect, inject, input, output, signal, viewChild } from '@angular/core';
import { TERMINAL_ICON } from '../terminal-icon';
import { serverAddress, serverState } from './server-state.component';
import { ServersService } from './servers.service';

/**
 * The arrow beside Terminals' +: the saved servers with their connection, and
 * "Add server…". Arrows move, Enter opens a shell, Esc closes.
 */
@Component({
  selector: 'hmx-server-menu',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '(document:pointerdown)': 'onDocPointer($event)' },
  template: `
    <button #trigger type="button" class="new-term" [class.open]="open()" title="Open a server" aria-label="Servers" aria-haspopup="menu" [attr.aria-expanded]="open()" (click)="open.set(!open())">
      <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M7 10l5 5 5-5"/></svg>
    </button>
    @if (open()) {
      <div #panel class="hmx-pop panel" role="menu" aria-label="Servers" (keydown)="onKeydown($event)">
        <div class="cap" role="presentation">{{ svc.servers().length ? 'Servers' : 'No saved servers' }}</div>
        @for (s of svc.servers(); track s.id) {
          @let st = look(s.state);
          <button type="button" role="menuitem" tabindex="-1" [attr.data-server]="s.id" [title]="address(s)" (pointermove)="focusRow($event)" (click)="choose(s.id)">
            <span class="k" aria-hidden="true">
              <svg width="14" height="14" viewBox="0 0 16 16"><path [attr.d]="icon" fill="currentColor" fill-rule="evenodd"/></svg>
              <i class="hmx-set-dot" [attr.data-tone]="st.tone"></i>
            </span>
            <span class="name">{{ s.name }}</span>
            @if (st.tone === 'ok') { <span class="r mono">{{ address(s) }}</span> } @else { <span class="r">{{ st.label }}</span> }
          </button>
        }
        <div class="line" role="separator"></div>
        <button type="button" role="menuitem" tabindex="-1" class="add" (pointermove)="focusRow($event)" (click)="close(); add.emit()">
          <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M12 5v14M5 12h14"/></svg>
          <span class="name">Add server…</span>
        </button>
      </div>
    }
  `,
  styles: `
    :host { display: contents; }
    .panel { position: fixed; width: 300px; max-width: calc(100vw - 16px); max-height: calc(100vh - 16px); overflow-y: auto; padding: 4px; }
    .cap { padding: 8px 8px 4px; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .panel button {
      --cut: var(--pop-bg); display: flex; align-items: center; gap: 10px; width: 100%; height: 32px; padding: 0 8px; border: 0; border-radius: 6px;
      background: transparent; color: var(--text-2); font: inherit; text-align: left; outline: none; cursor: default;
    }
    .panel button:focus { --cut: var(--row-active); background: var(--row-active); color: var(--text); }
    .panel svg { display: block; flex: none; }
    .k { position: relative; flex: none; color: var(--icon-dim); }
    .k i { position: absolute; right: -3px; bottom: -3px; box-shadow: 0 0 0 2px var(--cut); }
    .k i[data-tone='busy'] { background: var(--st-idle); }
    .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .r { flex: none; max-width: 190px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    .line { height: 1px; margin: 6px 4px; background: var(--divider); }
  `,
})
export class ServerMenuComponent {
  /** Open a shell on this server. */
  readonly pick = output<string>();
  /** To Settings › Servers. */
  readonly add = output<void>();
  /** Under the arrow; else beside it (the collapsed sidebar). */
  readonly below = input(true);

  protected readonly svc = inject(ServersService);
  protected readonly open = signal(false);
  protected readonly icon = TERMINAL_ICON;
  protected readonly look = serverState;
  protected readonly address = serverAddress;

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly panel = viewChild<ElementRef<HTMLElement>>('panel');
  private readonly trigger = viewChild.required<ElementRef<HTMLButtonElement>>('trigger');

  constructor() {
    // Fixed, so the scrolling sidebar can't cut it off; kept inside the window.
    afterRenderEffect(() => {
      const panel = this.panel()?.nativeElement;
      if (!panel) return;
      const t = this.trigger().nativeElement.getBoundingClientRect();
      const [left, top] = this.below() ? [t.left - 4, t.bottom + 4] : [t.right + 8, t.top];
      const max = (size: number, room: number) => Math.max(8, room - 8 - size);
      panel.style.left = `${Math.min(left, max(panel.offsetWidth, window.innerWidth))}px`;
      panel.style.top = `${Math.min(top, max(panel.offsetHeight, window.innerHeight))}px`;
      this.rows()[0]?.focus({ preventScroll: true });
    });
  }

  private rows(): HTMLElement[] {
    return Array.from(this.panel()?.nativeElement.querySelectorAll<HTMLElement>('[role=menuitem]') ?? []);
  }

  protected close(refocus = false): void {
    this.open.set(false);
    if (refocus) this.trigger().nativeElement.focus();
  }

  protected choose(id: string): void {
    this.close();
    this.pick.emit(id);
  }

  protected focusRow(e: Event): void {
    (e.currentTarget as HTMLElement).focus({ preventScroll: true });
  }

  protected onKeydown(e: KeyboardEvent): void {
    if (e.key === 'Tab') return this.close();
    const rows = this.rows();
    const at = rows.indexOf(document.activeElement as HTMLElement);
    if (e.key === 'Escape') this.close(true);
    else if (e.key === 'ArrowDown') rows[(at + 1) % rows.length].focus();
    else if (e.key === 'ArrowUp') rows[(at - 1 + rows.length) % rows.length].focus();
    else if (e.key === 'Home') rows[0].focus();
    else if (e.key === 'End') rows[rows.length - 1].focus();
    else return;
    e.preventDefault();
    e.stopPropagation();
  }

  protected onDocPointer(e: PointerEvent): void {
    if (this.open() && !this.host.nativeElement.contains(e.target as Node)) this.close();
  }
}
