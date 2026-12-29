import { AgentKindListComponent } from './agent-kind-list.component';
import {
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  afterRenderEffect,
  booleanAttribute,
  inject,
  input,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { AGENT_IDS } from './agent-setup.service';
import { AgentId, NewAgentKind } from './api.service';

/**
 * Title-bar "+" button: opens a panel listing the added agents and Terminal,
 * each with a caption saying what it opens, and hmux's own icons (a native menu would get macOS's).
 * Arrows + Enter pick, Esc closes, a click outside closes.
 */
@Component({
  selector: 'hmx-new-agent-menu',
  imports: [AgentKindListComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '(document:pointerdown)': 'onDocPointer($event)' },
  template: `
    <button
      #trigger
      type="button"
      class="new"
      [class.open]="open()"
      [title]="agents().includes('claude') ? 'New Claude tab (⌘T) or terminal (⇧⌘T)' : 'New tab, or terminal (⇧⌘T)'"
      aria-label="New agent"
      aria-haspopup="menu"
      [attr.aria-expanded]="open()"
      (click)="toggle()"
    >
      <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M12 5v14M5 12h14"></path></svg>
    </button>
    @if (open()) {
      <div #panel class="panel" [style.position]="floating() ? 'fixed' : null" (keydown)="onKeydown($event)">
        <hmx-agent-kind-list #list aria-label="Agents" [agents]="agents()" [simulators]="simulators()" (addAgent)="close(); addAgent.emit()" (pick)="choose($event)" (simulator)="close(); simulator.emit()" />
      </div>
    }
  `,
  styles: `
    :host { position: relative; display: flex; flex: none; align-items: center; }
    button { font: inherit; color: inherit; cursor: default; }
    .new {
      display: grid; place-items: center; width: 30px; height: 30px; padding: 0; margin-left: 2px;
      border: none; border-radius: 8px; background: transparent; color: var(--text-2);
      transition: background-color 120ms var(--ease), color 120ms var(--ease);
    }
    .new:hover { background: var(--hover); color: var(--text); }
    .new:active, .new.open { background: var(--selected); color: var(--text); }
    .new:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .panel {
      position: absolute; z-index: 30; top: calc(100% + 4px); left: 0; width: 236px;
      box-sizing: border-box; padding: 4px;
      background: var(--pop-bg); border: 1px solid var(--border); border-radius: 10px;
      box-shadow: var(--shadow-pop); animation: pop 140ms var(--ease);
    }
    @keyframes pop { from { opacity: 0; transform: translateY(-4px); } }
    @media (prefers-reduced-motion: reduce) { .panel { animation: none; } }
  `,
})
export class NewAgentMenuComponent {
  readonly pick = output<NewAgentKind>();
  /** The added agents. */
  readonly agents = input<readonly AgentId[]>(AGENT_IDS);
  readonly addAgent = output<void>();
  /** The panel opened. */
  readonly opened = output<void>();
  /** Simulators can be opened here. */
  readonly simulators = input(false);
  readonly simulator = output<void>();

  /** In the scrolling sidebar: the panel is fixed beside the +, so the list cannot cut it off. */
  readonly floating = input(false, { transform: booleanAttribute });

  readonly open = signal(false);

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly panelRef = viewChild<ElementRef<HTMLElement>>('panel');
  private readonly listRef = viewChild<AgentKindListComponent>('list');
  private readonly listEl = viewChild('list', { read: ElementRef });
  private readonly triggerRef = viewChild.required<ElementRef<HTMLButtonElement>>('trigger');

  constructor() {
    // Focus the list when the panel opens so arrows / Enter / Esc reach it.
    afterRenderEffect(() => {
      const panel = this.panelRef()?.nativeElement;
      if (!panel) return;
      // Keep it inside the window (in the agent sidebar it opens beside the + wherever that sits).
      panel.style.translate = '';
      if (this.floating()) {
        const t = this.triggerRef().nativeElement.getBoundingClientRect();
        panel.style.left = `${t.right + 14}px`;
        panel.style.top = `${t.top}px`;
      }
      const r = panel.getBoundingClientRect();
      const shift = Math.max(Math.min(0, window.innerHeight - 8 - r.bottom), 8 - r.top);
      const across = Math.min(0, window.innerWidth - 8 - r.right);
      if (shift || across) panel.style.translate = `${across}px ${shift}px`;
      this.listRef()?.reset();
      (this.listEl()?.nativeElement as HTMLElement | undefined)?.focus({ preventScroll: true });
    });
  }

  toggle(): void {
    if (this.open()) this.close();
    else {
      this.open.set(true);
      this.opened.emit();
    }
  }

  close(refocus = false): void {
    this.open.set(false);
    if (refocus) this.triggerRef().nativeElement.focus();
  }

  choose(kind: NewAgentKind): void {
    this.close();
    this.pick.emit(kind);
  }

  protected onKeydown(e: KeyboardEvent): void {
    if (e.key === 'Escape') this.close(true);
    else if (e.key === 'Tab') {
      this.close();
      return;
    } else return;
    e.preventDefault();
    e.stopPropagation();
  }

  protected onDocPointer(e: PointerEvent): void {
    if (this.open() && !this.host.nativeElement.contains(e.target as Node)) this.close();
  }
}
