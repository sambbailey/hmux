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

@Component({
  selector: 'agm-terminal-pane',
  template: `
    <div #host class="host"></div>
    @if (exited()) {
      <div class="ended">[session ended]</div>
    }
  `,
  styles: [
    `
      :host { display: flex; flex-direction: column; width: 100%; height: 100%; }
      .host { flex: 1; min-height: 0; }
      .ended { font-family: Menlo, monospace; padding: 4px; }
    `,
  ],
})
export class TerminalPaneComponent implements OnInit, OnDestroy {
  readonly agentId = input.required<string>();
  readonly exited = signal(false);

  private readonly api = inject(AgmenApi);
  private readonly hostRef = viewChild.required<ElementRef<HTMLElement>>('host');
  private term?: Terminal;
  private observer?: ResizeObserver;
  private resizeTimer?: ReturnType<typeof setTimeout>;
  private unlistenExit?: () => void;
  private destroyed = false;
  private id = '';

  ngOnInit(): void {
    const id = (this.id = this.agentId());
    const el = this.hostRef().nativeElement;
    const term = (this.term = new Terminal({
      fontFamily: 'Menlo, monospace',
      fontSize: 13,
      scrollback: 0,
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

    term.onData((d) => void this.api.writePane(id, d));
    term.textarea?.addEventListener('focus', () => void this.api.setFocusedAgent(id));
    term.textarea?.addEventListener('blur', () => void this.api.setFocusedAgent(null));

    this.observer = new ResizeObserver(() => {
      clearTimeout(this.resizeTimer);
      this.resizeTimer = setTimeout(() => {
        try {
          fit.fit();
        } catch {
          return;
        }
        void this.api.resizePane(id, term.cols, term.rows);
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

    void this.api.attachPane(id, term.cols, term.rows, (bytes) => term.write(bytes));
  }

  ngOnDestroy(): void {
    this.destroyed = true;
    clearTimeout(this.resizeTimer);
    this.observer?.disconnect();
    this.unlistenExit?.();
    void this.api.detachPane(this.id);
    this.term?.dispose();
  }
}
