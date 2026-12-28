import { TERMINAL_FALLBACK_FONT, TERMINAL_FONT, loadTerminalFont, terminalFontReady } from './terminal-font';
import { keepAltScreenTrimmed } from './terminal-alt-screen';
import { TERMINAL_THEMES } from './terminal-themes';
import type { ResolvedTheme } from './theme';
import {
  Component,
  ElementRef,
  OnDestroy,
  OnInit,
  computed,
  effect,
  inject,
  input,
  signal,
  untracked,
  viewChild,
} from '@angular/core';
import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import { WebglAddon } from '@xterm/addon-webgl';
import { WebLinksAddon } from '@xterm/addon-web-links';
import { SAFE_HREF } from './markdown';
import { HmuxApi } from './api.service';
import { matchShortcut } from './shortcuts';
import { PaneClipboard, decodeOsc52, isCopyKey, isPasteKey } from './clipboard';
import { PaneLoading } from './pane-loading.service';
import { claimPaneFocus, releasePaneFocus } from './pane-focus';
import { BoardConfirmStackComponent } from './board/board-confirm-stack.component';
import { VoiceBarComponent } from './voice-bar.component';
import { VoiceService } from './voice.service';
import { isVoiceHotkey } from './voice';
import { Findable, NO_MATCH } from './find';
import { TerminalFind } from './terminal-find';
import { NATIVE_SCROLLBACK, swallowQueries, writeChunked } from './terminal-native';

/** How long "Connecting…" stays after attach when the pane prints nothing. */
const LOADING_MAX_MS = 1500;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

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

const MODIFIER_KEYS = new Set(['Alt', 'Shift', 'Meta', 'Control', 'CapsLock', 'Fn']);

@Component({
  selector: 'hmx-terminal-pane',
  imports: [BoardConfirmStackComponent, VoiceBarComponent],
  template: `
    <div #host class="host"></div>
    @if (loading()) {
      <div class="loading" role="status" aria-live="polite"><span class="spinner" aria-hidden="true"></span>Connecting…</div>
    }
    @if (exited() && endNote()) {
      <div class="ended">[session ended]</div>
    }
    @for (n of copiedFlash(); track n) {
      <div class="copied" role="status">Copied</div>
    }
    @if (error(); as e) {
      <div class="ended error">[could not attach: {{ e }}]</div>
    }
    <hmx-board-confirm-stack [agentId]="agentId()" />
    @if (dictating()) {
      <hmx-voice-bar />
    }
  `,
  styles: [
    `
      :host { position: relative; box-sizing: border-box; display: flex; flex-direction: column; width: 100%; height: 100%; padding: 2px; background: var(--pane-bg); }
      /* No padding or border: FitAddon measures this element (the 2px are on :host). */
      .host { flex: 1; min-height: 0; padding: 0; border: 0; }
      .loading {
        position: absolute; inset: 0; z-index: 4; display: flex; align-items: center; justify-content: center; gap: 10px;
        pointer-events: none; color: var(--text-3); font: calc(12px * var(--text-scale, 1)) system-ui, sans-serif; background: var(--pane-bg);
      }
      .spinner {
        width: 12px; height: 12px; border-radius: 50%; border: 2px solid var(--border); border-top-color: var(--text-3);
        animation: hmx-spin 0.8s linear infinite;
      }
      @keyframes hmx-spin { to { transform: rotate(360deg); } }
      @media (prefers-reduced-motion: reduce) { .spinner { animation: none; } }
      .ended { font-family: ui-monospace, Menlo, monospace; padding: 4px; color: var(--text-2); }
      .ended.error { color: var(--danger); }
      .copied {
        position: absolute; top: 8px; right: 12px; z-index: 5; pointer-events: none;
        padding: 2px 8px; border-radius: 4px; font: 500 calc(11px * var(--text-scale, 1))/calc(18px * var(--text-scale, 1)) system-ui, sans-serif;
        color: var(--text); background: var(--surface);
        border: 1px solid var(--border);
        animation: hmx-copied 1.2s ease-out forwards;
      }
      @keyframes hmx-copied { 0%, 70% { opacity: 1; } 100% { opacity: 0; } }
    `,
  ],
})
export class TerminalPaneComponent implements OnInit, OnDestroy, Findable {
  readonly agentId = input.required<string>();
  /** From Settings → Terminal; changes apply live (refit + resize). */
  readonly fontSize = input(13);
  /** The resolved UI theme; the xterm palette follows it live. */
  readonly theme = input<ResolvedTheme>('dark');
  /**
   * False for an unfocused cell of a split group: it must neither take keyboard
   * focus nor report focus to the backend (several panes are created together
   * and the last would win). Becoming true takes both.
   */
  readonly active = input(true);
  /** Dictation allowed here (every terminal but a local Claude Code one, which has `/voice`). */
  readonly voice = input(false);
  private readonly voiceSvc = inject(VoiceService);
  protected readonly dictating = computed(() => this.voiceSvc.phase() !== 'idle' && this.voiceSvc.ownerId() === this.agentId() && this.voiceSvc.target() === 'pane');
  /** Say "[session ended]" here; a command tab says how it ended below instead. */
  readonly endNote = input(true);
  readonly exited = signal(false);
  readonly error = signal<string | null>(null);
  /** True from creation until the pane shows something (first output, a failed
   * attach, or a short wait after attach when the pane prints nothing). */
  readonly loading = signal(true);
  /** Brief "Copied" flash after a copy reached the clipboard; a new id per
   * copy so a repeat copy restarts the animation. */
  readonly copiedFlash = signal<number[]>([]);
  private copies = 0;

  private readonly api = inject(HmuxApi);
  private readonly clipboard = inject(PaneClipboard);
  private readonly paneLoading = inject(PaneLoading);
  private copiedTimer?: ReturnType<typeof setTimeout>;
  private loadingTimer?: ReturnType<typeof setTimeout>;
  /** When ⌘V last pasted from the keyboard path (dedupes a menu paste). */
  private keyPasteAt = 0;
  private readonly hostRef = viewChild.required<ElementRef<HTMLElement>>('host');
  private term?: Terminal;
  /** ⌘F; made on first use. */
  private readonly finder = signal<TerminalFind | null>(null);
  readonly findState = computed(() => this.finder()?.state() ?? NO_MATCH);
  private fit?: FitAddon;
  private observer?: ResizeObserver;
  private resizeTimer?: ReturnType<typeof setTimeout>;
  private unlistenExit?: () => void;
  private unlistenFocus?: () => void;
  private attached = false;
  /** The stream is the program's own output (see `Attached.native`). */
  private native = false;
  /** Generation of this pane's attach; detach names it so a late detach
   * from a pane replaced on restart cannot close the new attach. */
  private gen: number | null = null;
  private destroyed = false;
  private id = '';

  constructor() {
    // Switching away from the tab ends its dictation (the text is kept).
    effect(() => {
      if (!this.active() && untracked(this.dictating)) this.voiceSvc.stop();
    });
    // A cell gaining focus in a split group: take the keyboard and tell the
    // backend. The textarea may already hold DOM focus (the user clicked into
    // it while inactive), in which case no focus event fires again.
    let wasActive = this.active();
    effect(() => {
      const now = this.active();
      const gained = now && !wasActive;
      wasActive = now;
      if (!gained || !this.term || this.destroyed) return;
      this.term.focus();
      this.reportFocus();
    });
    effect(() => {
      const palette = TERMINAL_THEMES[this.theme()];
      const term = this.term;
      if (!term || this.destroyed) return;
      term.options.theme = palette;
      untracked(() => {
        this.sendColors();
        this.finder()?.repaint();
      });
    });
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

  /** ⌘-click opens a web or mail link in the browser (as in Ghostty and iTerm); a plain
   *  click only selects. */
  private openLink(e: MouseEvent, uri: string): void {
    if (e.metaKey && SAFE_HREF.test(uri)) void this.api.openUrl(uri).catch(() => {});
  }

  ngOnInit(): void {
    const id = (this.id = this.agentId());
    this.paneLoading.set(id, true);
    const el = this.hostRef().nativeElement;
    const term = (this.term = new Terminal({
      fontFamily: TERMINAL_FONT,
      fontSize: this.fontSize(),
      lineHeight: 1,
      scrollback: NATIVE_SCROLLBACK,
      // Find marks its matches with decorations.
      allowProposedApi: true,
      theme: TERMINAL_THEMES[this.theme()],
      // A program that takes the mouse (vim, or tmux on a classic stream) gets
      // the drag; ⌥-drag selects here anyway, copied with ⌘C.
      macOptionClickForcesSelection: true,
      // OSC 8 hyperlinks (Claude Code prints its links as these).
      linkHandler: { activate: (e, uri) => this.openLink(e, uri) },
    }));
    keepAltScreenTrimmed(term);
    const fit = (this.fit = new FitAddon());
    term.loadAddon(fit);
    // Output can arrive before the attach says which kind it is: start native.
    const swallowed = swallowQueries(term);
    // Plain URLs in the output.
    term.loadAddon(new WebLinksAddon((e, uri) => this.openLink(e, uri)));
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
    term.attachCustomKeyEventHandler((e) => this.onKey(e));

    // OSC 52: tmux forwards its copies (mouse selections) this way, and apps
    // like Claude Code use it to copy. Writes only; reads are refused.
    term.parser.registerOscHandler(52, (data) => {
      const text = decodeOsc52(data);
      if (text !== null) this.copyText(text);
      return true;
    });

    // ⌘V is handled on keydown (onKey). If the Edit menu's Paste still fires
    // a paste event for the same keystroke, drop it so text lands once; a
    // paste from the menu with the mouse goes through xterm as usual.
    el.addEventListener(
      'paste',
      (ev) => {
        this.takeOver();
        if (Date.now() - this.keyPasteAt < 1000) {
          ev.preventDefault();
          ev.stopImmediatePropagation();
        }
      },
      { capture: true },
    );

    el.addEventListener('mousedown', () => this.takeOver(), { capture: true });

    // Not a detach signal: xterm also sends focus and cursor reports through here.
    term.onData((d) => {
      this.api.writePane(id, d).catch(() => {});
    });
    // Mouse reports in the old encoding, which programs without SGR mouse ask for.
    term.onBinary((d) => {
      this.api.writePane(id, d, true).catch(() => {});
    });
    if (term.textarea) quietTextInput(term.textarea);
    term.textarea?.addEventListener('focus', () => {
      if (this.active()) this.reportFocus();
    });
    term.textarea?.addEventListener('blur', () => {
      this.spaceHeld = false;
      this.clearFocus();
    });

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

    // Opened before the font was loaded: measure the cells and draw again.
    if (!terminalFontReady()) {
      void loadTerminalFont().then(() => {
        if (this.destroyed) return;
        // xterm measures only when the font setting changes.
        term.options.fontFamily = TERMINAL_FALLBACK_FONT;
        term.options.fontFamily = TERMINAL_FONT;
        term.clearTextureAtlas();
        try {
          fit.fit();
        } catch {
          return;
        }
        if (this.attached) this.api.resizePane(id, term.cols, term.rows).catch(() => {});
      });
    }

    void this.api
      .onPaneExited((e) => {
        if (e.agentId !== id) return;
        if (e.message === undefined) this.exited.set(true);
        else {
          this.stopLoading();
          this.error.set(e.message);
        }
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
    if (this.active()) {
      term.focus();
      this.reportFocus();
    }

    this.api
      .attachPane(
        id,
        term.cols,
        term.rows,
        (bytes) => {
          this.stopLoading();
          writeChunked(term, bytes);
        },
        () => !this.destroyed,
      )
      .then(({ gen, native }) => {
        this.gen = gen;
        if (this.destroyed) {
          // Destroyed while attaching: release the attach we just got.
          this.api.detachPane(id, gen).catch(() => {});
          return;
        }
        this.attached = true;
        this.native = native;
        if (native) {
          this.sendColors();
        } else {
          // tmux draws the screen, keeps the history and passes no questions on.
          term.options.scrollback = 0;
          swallowed.dispose();
        }
        // A pane that prints nothing must not stay "Connecting…".
        this.loadingTimer = setTimeout(() => this.stopLoading(), LOADING_MAX_MS);
        // A resize debounced before attach finished was dropped; send now.
        try {
          fit.fit();
        } catch {
          // not laid out
        }
        return this.api.resizePane(id, term.cols, term.rows).catch(() => {});
      })
      .catch((e: unknown) => {
        this.stopLoading();
        if (!this.destroyed) this.error.set(errText(e));
      });
  }

  /**
   * xterm key filter: false means xterm ignores the key. ⌘1-9 / ⌥⌘1-9 / ⌘,
   * etc. belong to the app (window keydown handler). ⌘C copies a native
   * (⌥-drag) selection, passes a page text selection through to the native
   * copy, and swallows ⌘C when there is nothing to copy (no error beep); ⌘V pastes the clipboard via
   * term.paste() so bracketed paste reaches the app.
   */
  /** The user is using the pane: live dictation stops rewriting it. */
  private takeOver(): void {
    if (this.dictating()) this.voiceSvc.detach();
  }

  /** The Space that started dictation is still down. */
  private spaceHeld = false;

  /** Hold ⌥Space to dictate, release to type it, Esc to drop it. True = handled. */
  private onVoiceKey(e: KeyboardEvent): boolean {
    if (isVoiceHotkey(e)) {
      e.preventDefault();
      this.spaceHeld = e.type !== 'keyup';
      if (e.type === 'keydown' && !e.repeat) void this.voiceSvc.start(this.agentId(), 'pane');
      else if (e.type === 'keyup') this.voiceSvc.stop();
      return true;
    }
    // ⌥ let go before Space: its auto-repeat must not type spaces, even once dictation has ended.
    if (this.spaceHeld && e.code === 'Space') {
      if (e.type === 'keydown' && e.repeat) {
        e.preventDefault();
        return true;
      }
      this.spaceHeld = false;
    }
    if (!this.dictating()) return false;
    if (e.type === 'keyup' && (e.code === 'Space' || e.key === 'Alt')) {
      this.voiceSvc.stop();
      return true;
    }
    if (e.type === 'keydown' && e.key === 'Escape') {
      e.preventDefault();
      this.voiceSvc.cancel();
      return true;
    }
    // App shortcuts and copy send the pane nothing.
    if (e.type === 'keydown' && !MODIFIER_KEYS.has(e.key) && matchShortcut(e) === null && !isCopyKey(e)) this.takeOver();
    return false;
  }

  private onKey(e: KeyboardEvent): boolean {
    if (this.voice() && this.onVoiceKey(e)) return false;
    const term = this.term;
    if (term && isCopyKey(e) && term.hasSelection()) {
      if (e.type === 'keydown') {
        e.preventDefault();
        this.copyText(term.getSelection());
      }
      return false;
    }
    // ⌘C with nothing to copy: no xterm selection (e.g. a tmux mouse
    // selection, which tmux already sent through OSC 52) and no page text
    // selection. macOS disables the native Copy item then, and an unhandled
    // key makes it play the error beep, so the key is swallowed here. A page
    // text selection still passes through to the native copy.
    if (term && isCopyKey(e) && window.getSelection()?.isCollapsed !== false) {
      if (e.type === 'keydown') e.preventDefault();
      return false;
    }
    if (term && isPasteKey(e)) {
      if (e.type === 'keydown') {
        e.preventDefault();
        this.keyPasteAt = Date.now();
        this.clipboard
          .readText()
          .then((text) => {
            if (text && !this.destroyed) this.term?.paste(text);
          })
          .catch(() => {});
      }
      return false;
    }
    // ⌃⌫ sends a bare ^H, which apps read as a single backspace. ^W is the
    // delete-word-back every shell and Claude Code's input honour.
    if (term && e.key === 'Backspace' && e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey) {
      if (e.type === 'keydown') {
        e.preventDefault();
        term.input('\x17', true);
      }
      return false;
    }
    // ⌥← / ⌥→: xterm.js sends CSI 1;3 D/C, which shells and Claude Code don't
    // bind (a stray "D" lands in the line). Terminal.app and iTerm send ESC b /
    // ESC f, the word-back / word-forward every readline-style input honours.
    // Both keydown and keyup are swallowed so xterm never echoes the combo.
    if (term && (e.key === 'ArrowLeft' || e.key === 'ArrowRight') && e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey) {
      if (e.type === 'keydown') {
        e.preventDefault();
        term.input(e.key === 'ArrowLeft' ? '\x1bb' : '\x1bf', true);
      }
      return false;
    }
    return matchShortcut(e) === null;
  }

  /** Programs that ask for the colours get the theme's; an older daemon does not know the call. */
  private sendColors(): void {
    if (!this.native || this.destroyed) return;
    const { foreground, background } = TERMINAL_THEMES[this.theme()];
    if (foreground && background) this.api.paneColors(this.id, foreground, background).catch(() => {});
  }

  private copyText(text: string): void {
    if (!text) return;
    this.clipboard
      .writeText(text)
      .then(() => {
        if (this.destroyed) return;
        clearTimeout(this.copiedTimer);
        this.copiedFlash.set([++this.copies]);
        this.copiedTimer = setTimeout(() => this.copiedFlash.set([]), 1200);
      })
      .catch(() => {});
  }

  private reportFocus(): void {
    claimPaneFocus(this.api, this.id);
  }

  /** Give the terminal keyboard focus (e.g. when a modal over it closes). */
  focus(): void {
    this.term?.focus();
  }

  find(query: string): void {
    if (!this.term) return;
    if (!this.finder()) this.finder.set(new TerminalFind(this.term, () => TERMINAL_THEMES[this.theme()], () => !this.native));
    this.finder()!.find(query);
  }

  findStep(dir: 1 | -1): void {
    this.finder()?.step(dir);
  }

  findClear(): void {
    this.finder()?.clear();
  }

  /** Clear backend focus only if this pane still owns it. */
  private clearFocus(): void {
    releasePaneFocus(this.api, this.id);
  }

  private stopLoading(): void {
    this.loading.set(false);
    this.paneLoading.set(this.id, false);
  }

  ngOnDestroy(): void {
    this.destroyed = true;
    clearTimeout(this.resizeTimer);
    clearTimeout(this.copiedTimer);
    clearTimeout(this.loadingTimer);
    this.stopLoading();
    this.observer?.disconnect();
    this.unlistenExit?.();
    this.unlistenFocus?.();
    this.clearFocus();
    // Not attached yet: the attach continuation detaches when it lands.
    if (this.gen !== null) this.api.detachPane(this.id, this.gen).catch(() => {});
    this.finder()?.dispose();
    this.term?.dispose();
  }
}
