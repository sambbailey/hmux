import {
  Component,
  ElementRef,
  OnDestroy,
  OnInit,
  effect,
  inject,
  input,
  signal,
  viewChild,
} from '@angular/core';
import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import { WebglAddon } from '@xterm/addon-webgl';
import { HoottyApi } from './api.service';
import { matchShortcut } from './shortcuts';

/** Agent whose pane last reported focus to the backend (shared by panes). */
let focusedPane: string | null = null;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** Matches --pane-bg in styles.css. */
export const PANE_BG = '#1e1e1e';

/**
 * ANSI palette tied to the app tokens (styles.css): status amber, red,
 * green and accent blue, so agent output and the UI read as one system.
 * brightBlack (dim text) meets AA on the pane.
 */
export const TERMINAL_THEME = {
  background: PANE_BG,
  foreground: '#d4d5d9',
  cursor: '#aeafad',
  cursorAccent: PANE_BG,
  selectionBackground: 'rgba(38, 79, 120, 0.75)',
  black: '#000000',
  red: '#e5484d',
  green: '#3ecf6e',
  yellow: '#e5b33a',
  blue: '#4c8dff',
  magenta: '#bc3fbc',
  cyan: '#11a8cd',
  white: '#e5e5e5',
  brightBlack: '#868a92',
  brightRed: '#ff6b6b',
  brightGreen: '#5fe08a',
  brightYellow: '#f5c451',
  brightBlue: '#74a7ff',
  brightMagenta: '#d670d6',
  brightCyan: '#29b8db',
  brightWhite: '#f2f3f5',
};

/** ui-monospace resolves to SF Mono in WKWebView even where the name does not. */
export const TERMINAL_FONT = 'ui-monospace, "SF Mono", Menlo, monospace';

/**
 * xterm captures keys through a hidden textarea; macOS treats it as a text
 * field and pops up "Write with Siri" / Writing Tools, autocorrect and
 * spellcheck over the terminal. Opt it out of all of them.
 */
export function quietTextInput(ta: HTMLTextAreaElement): void {
  ta.setAttribute('writingsuggestions', 'false');
  ta.setAttribute('autocorrect', 'off');
  ta.setAttribute('autocapitalize', 'off');
  ta.setAttribute('autocomplete', 'off');
  ta.spellcheck = false;
}

@Component({
  selector: 'hty-terminal-pane',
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
      .ended { font-family: ui-monospace, Menlo, monospace; padding: 4px; color: var(--text-2); }
      .ended.error { color: var(--danger); }
    `,
  ],
})
export class TerminalPaneComponent implements OnInit, OnDestroy {
  readonly agentId = input.required<string>();
  /** From Settings → Terminal; changes apply live (refit + resize). */
  readonly fontSize = input(13);
  readonly exited = signal(false);
  readonly error = signal<string | null>(null);

  private readonly api = inject(HoottyApi);
  private readonly hostRef = viewChild.required<ElementRef<HTMLElement>>('host');
  private term?: Terminal;
  private fit?: FitAddon;
  private observer?: ResizeObserver;
  private resizeTimer?: ReturnType<typeof setTimeout>;
  private unlistenExit?: () => void;
  private unlistenFocus?: () => void;
  private attached = false;
  /** Generation of this pane's attach; detach names it so a late detach
   * from a pane replaced on restart cannot close the new attach. */
  private gen: number | null = null;
  private destroyed = false;
  private id = '';

  constructor() {
    effect(() => {
      const size = this.fontSize();
      const term = this.term;
      if (!term || this.destroyed || term.options.fontSize === size) return;
      term.options.fontSize = size;
      try {
        this.fit?.fit();
      } catch {
        return;
      }
      if (this.attached) this.api.resizePane(this.id, term.cols, term.rows).catch(() => {});
    });
  }

  ngOnInit(): void {
    const id = (this.id = this.agentId());
    const el = this.hostRef().nativeElement;
    const term = (this.term = new Terminal({
      fontFamily: TERMINAL_FONT,
      fontSize: this.fontSize(),
      lineHeight: 1.15,
      scrollback: 0,
      theme: TERMINAL_THEME,
    }));
    const fit = (this.fit = new FitAddon());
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

    // ⌘1-9 / ⌥⌘1-9 / ⌘, belong to the app (window keydown handler): xterm must
    // not consume or echo them. Everything else goes to the terminal.
    term.attachCustomKeyEventHandler((e) => matchShortcut(e) === null);

    term.onData((d) => {
      this.api.writePane(id, d).catch(() => {});
    });
    if (term.textarea) quietTextInput(term.textarea);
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

    // Re-measure once fonts are ready so the cell size (and the WebGL
    // atlas) uses the real font, not a fallback measured at open().
    void (document as Document & { fonts?: FontFaceSet }).fonts?.ready.then(() => {
      if (this.destroyed) return;
      try {
        fit.fit();
      } catch {
        return;
      }
      if (this.attached) this.api.resizePane(id, term.cols, term.rows).catch(() => {});
    });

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
      .then((gen) => {
        this.gen = gen;
        if (this.destroyed) {
          // Destroyed while attaching: release the attach we just got.
          this.api.detachPane(id, gen).catch(() => {});
          return;
        }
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
  /** Give the terminal keyboard focus (e.g. when a modal over it closes). */
  focus(): void {
    this.term?.focus();
  }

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
    // Not attached yet: the attach continuation detaches when it lands.
    if (this.gen !== null) this.api.detachPane(this.id, this.gen).catch(() => {});
    this.term?.dispose();
  }
}
