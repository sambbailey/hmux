import {
  Component,
  ElementRef,
  OnDestroy,
  OnInit,
  inject,
  input,
  signal,
  viewChild,
} from '@angular/core';
import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import { WebglAddon } from '@xterm/addon-webgl';
import { AgmenApi } from './api.service';

/** Agent whose pane last reported focus to the backend (shared by panes). */
let focusedPane: string | null = null;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** Matches --pane-bg in styles.css. */
export const PANE_BG = '#1e1e1e';

export const TERMINAL_THEME = {
  background: PANE_BG,
  foreground: '#cccccc',
  cursor: '#aeafad',
  cursorAccent: PANE_BG,
  selectionBackground: 'rgba(38, 79, 120, 0.75)',
  black: '#000000',
  red: '#cd3131',
  green: '#0dbc79',
  yellow: '#e5e510',
  blue: '#2472c8',
  magenta: '#bc3fbc',
  cyan: '#11a8cd',
  white: '#e5e5e5',
  brightBlack: '#666666',
  brightRed: '#f14c4c',
  brightGreen: '#23d18b',
  brightYellow: '#f5f543',
  brightBlue: '#3b8eea',
  brightMagenta: '#d670d6',
  brightCyan: '#29b8db',
  brightWhite: '#e5e5e5',
};

@Component({
  selector: 'agm-terminal-pane',
  template: `
    <div #host class="host"></div>
    @if (exited()) {
      <div class="ended">[session ended]</div>
    }
    @if (error(); as e) {
      <div class="ended error">[could not attach: {{ e }}]</div>
    }
  `,
  styles: [
    `
      :host { display: flex; flex-direction: column; width: 100%; height: 100%; background: var(--pane-bg, #1e1e1e); }
      /* No padding or border: FitAddon measures this element. */
      .host { flex: 1; min-height: 0; padding: 0; border: 0; }
      .ended { font-family: Menlo, monospace; padding: 4px; color: #8a8d93; }
      .ended.error { color: #e5484d; }
    `,
  ],
})
export class TerminalPaneComponent implements OnInit, OnDestroy {
  readonly agentId = input.required<string>();
  readonly exited = signal(false);
  readonly error = signal<string | null>(null);

  private readonly api = inject(AgmenApi);
  private readonly hostRef = viewChild.required<ElementRef<HTMLElement>>('host');
  private term?: Terminal;
  private observer?: ResizeObserver;
  private resizeTimer?: ReturnType<typeof setTimeout>;
  private unlistenExit?: () => void;
  private unlistenFocus?: () => void;
  private attached = false;
  private destroyed = false;
  private id = '';

  ngOnInit(): void {
    const id = (this.id = this.agentId());
    const el = this.hostRef().nativeElement;
    const term = (this.term = new Terminal({
      fontFamily: '"SF Mono", Menlo, monospace',
      fontSize: 13,
      lineHeight: 1.15,
      scrollback: 0,
      theme: TERMINAL_THEME,
    }));
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(el);
    try {
      term.loadAddon(new WebglAddon());
    } catch {
      // fall back to the default renderer silently
    }
    try {
      fit.fit();
    } catch {
      // not laid out yet
    }

    term.onData((d) => {
      this.api.writePane(id, d).catch(() => {});
    });
    term.textarea?.addEventListener('focus', () => this.reportFocus());
    term.textarea?.addEventListener('blur', () => this.clearFocus());

    this.observer = new ResizeObserver(() => {
      clearTimeout(this.resizeTimer);
      this.resizeTimer = setTimeout(() => {
        try {
          fit.fit();
        } catch {
          return;
        }
        if (this.attached) this.api.resizePane(id, term.cols, term.rows).catch(() => {});
      }, 50);
    });
    this.observer.observe(el);

    void this.api
      .onPaneExited((e) => {
        if (e.agentId === id) this.exited.set(true);
      })
      .then((un) => {
        if (this.destroyed) un();
        else this.unlistenExit = un;
      });

    void this.api
      .onFocusAgent((e) => {
        if (e.agentId === id) this.term?.focus();
      })
      .then((un) => {
        if (this.destroyed) un();
        else this.unlistenFocus = un;
      });

    // The selected pane is the one the user is looking at: give it keyboard
    // focus and tell the backend, even before the textarea focus event.
    term.focus();
    this.reportFocus();

    this.api
      .attachPane(id, term.cols, term.rows, (bytes) => term.write(bytes))
      .then(() => {
        if (this.destroyed) return;
        this.attached = true;
        // A resize debounced before attach finished was dropped; send now.
        try {
          fit.fit();
        } catch {
          // not laid out
        }
        return this.api.resizePane(id, term.cols, term.rows).catch(() => {});
      })
      .catch((e: unknown) => {
        if (!this.destroyed) this.error.set(errText(e));
      });
  }

  private reportFocus(): void {
    focusedPane = this.id;
    this.api.setFocusedAgent(this.id).catch(() => {});
  }

  /** Clear backend focus only if this pane still owns it. */
  private clearFocus(): void {
    if (focusedPane !== this.id) return;
    focusedPane = null;
    this.api.setFocusedAgent(null).catch(() => {});
  }

  ngOnDestroy(): void {
    this.destroyed = true;
    clearTimeout(this.resizeTimer);
    this.observer?.disconnect();
    this.unlistenExit?.();
    this.unlistenFocus?.();
    this.clearFocus();
    this.api.detachPane(this.id).catch(() => {});
    this.term?.dispose();
  }
}
