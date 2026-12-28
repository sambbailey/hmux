import { ChangeDetectionStrategy, Component, computed, effect, ElementRef, input, linkedSignal, output, untracked, viewChild } from '@angular/core';
import { Phase } from './server-state';
import { StartError } from './transport-server';

interface Card {
  title: string;
  why: string;
  agents: string;
  buttons: { label: string; does: 'retry' | 'loginItems' | 'quit' }[];
}

const RETRY = { label: 'Try again', does: 'retry' } as const;

/** The words of each reason, as on the canvas (docs/design/server-states-mock.html). */
function card(e: StartError | null, product: string): Card {
  const running = `Agents that were working may still be running. You’ll see them here once ${product} starts.`;
  switch (e?.code) {
    case 'off':
      return {
        title: `${product} is switched off in Login Items`,
        why: `${product} runs your agents in the background, and macOS is blocking that. In System Settings, open Login Items and switch ${product} on. Then come back and try again.`,
        agents: `No agent can start until ${product} is switched on.`,
        buttons: [{ label: 'Open Login Items', does: 'loginItems' }, RETRY],
      };
    case 'port': {
      const who = e.program ? `“${e.program}”` : 'Another program';
      return {
        title: 'Another program is in the way',
        why: `${who} is using port ${e.port} on this Mac, and ${product} needs it to start. Quit ${e.program ? who : 'it'}, then try again.`,
        agents: running,
        buttons: [RETRY],
      };
    }
    case 'newer':
      return {
        title: `This is an older ${product}`,
        why: `${product} ${e.server} is already running on this Mac, and this app is ${e.app}. Quit this one and open the newer app.`,
        agents: 'Your agents are still running.',
        buttons: [{ label: 'Quit this app', does: 'quit' }, RETRY],
      };
    case 'older':
      return {
        title: 'The update didn’t finish',
        why: `This app is ${product} ${e.app}, but the part that runs your agents is still ${e.server}. Try again to restart that part.`,
        agents: 'Your agents are still running, and a restart doesn’t stop them.',
        buttons: [RETRY],
      };
    default:
      return {
        title: `${product} didn’t start`,
        why: `${product} tried for 15 seconds and got no answer. Try again. If it keeps happening, the log may say why.`,
        agents: running,
        buttons: [RETRY],
      };
  }
}

/** Fills the window while the server starts, and when it cannot. */
@Component({
  selector: 'hmx-start-screen',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="bar" data-tauri-drag-region></div>
    <div class="center">
      @if (phase() === 'error') {
        <div #panel class="card" tabindex="-1">
          <img class="icon" src="icon.png" width="48" height="48" alt="" />
          <h4>{{ card().title }}</h4>
          <p>{{ card().why }}</p>
          <p class="agents">{{ card().agents }}</p>
          <div class="btns">
            @for (b of card().buttons; track b.label; let first = $first) {
              <button type="button" class="btn" [class.primary]="first" (click)="run(b.does)">{{ b.label }}</button>
            }
          </div>
          <div class="logbox">
            <div class="logh">
              <button type="button" class="toggle" [attr.aria-expanded]="open()" (click)="open.set(!open())">
                <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path [attr.d]="open() ? 'M4 6l4 4 4-4' : 'M6 4l4 4-4 4'" /></svg>
                {{ open() ? 'Log' : 'Show log' }}
              </button>
              @if (open()) {
                <span class="r">
                  <button type="button" (click)="copy.emit(log())">Copy</button>
                  <button type="button" (click)="showLog.emit()">Show in Finder</button>
                </span>
              }
            </div>
            @if (open() && shownLog()) {
              <div class="log mono"><div #logView class="lines" tabindex="0">{{ shownLog() }}</div></div>
            }
          </div>
        </div>
      } @else {
        <img class="icon" src="icon.png" width="48" height="48" alt="" />
        <div class="starting" role="status"><span class="hmx-spin" aria-hidden="true"></span>Starting {{ product() }}…</div>
        @if (phase() === 'slow') {
          <div class="long">This is taking longer than usual.</div>
        }
      }
    </div>
  `,
  styles: `
    :host { position: fixed; inset: 0; z-index: 1000; display: flex; flex-direction: column; background: var(--pane-bg); color: var(--text); font-size: calc(13px * var(--text-scale, 1)); line-height: 1.45; }
    .bar { flex: none; height: 52px; border-bottom: 1px solid var(--hairline); }
    .center { flex: 1; min-height: 0; overflow: auto; display: flex; flex-direction: column; align-items: center; justify-content: safe center; gap: 14px; text-align: center; }
    .starting { display: flex; align-items: center; gap: 10px; color: var(--text-2); animation: hmx-fade-in 160ms var(--ease); }
    .long { color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .card { box-sizing: border-box; outline: none; flex: none; width: min(480px, calc(100% - 32px)); margin: 16px 0; padding: 28px; display: flex; flex-direction: column; gap: 12px; background: var(--sidebar-bg); border: 1px solid var(--border); border-radius: 14px; box-shadow: var(--shadow-pop); text-align: left; }
    .card .icon { margin-left: -4px; }
    h4, p { margin: 0; }
    h4 { font-size: calc(17px * var(--text-scale, 1)); font-weight: 600; letter-spacing: -0.01em; text-wrap: balance; }
    p { color: var(--text-2); text-wrap: pretty; }
    .agents { color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    button { font: inherit; }
    .btns { display: flex; gap: 8px; margin-top: 4px; }
    .btn { min-height: 32px; padding: 0 14px; border-radius: 8px; border: 1px solid var(--border); background: transparent; color: var(--text-2); font-size: calc(12.5px * var(--text-scale, 1)); white-space: nowrap; }
    .btn:hover { background: var(--button-hover); color: var(--text); }
    .btn.primary { background: var(--primary-bg); border-color: transparent; color: var(--primary-fg); font-weight: 500; }
    .logbox { border-top: 1px solid var(--hairline); padding-top: 12px; display: flex; flex-direction: column; gap: 8px; }
    .logh { display: flex; align-items: center; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .logh button { border: 0; padding: 0; background: none; color: inherit; }
    .toggle { display: flex; align-items: center; gap: 7px; }
    .r { margin-left: auto; display: flex; gap: 14px; color: var(--text-2); }
    .logh button:hover { color: var(--text); }
    /* Four lines in view, the newest; the rest scrolls. */
    .log { padding: 10px 12px; border: 1px solid var(--border); border-radius: 8px; background: var(--input-bg); color: var(--text-2); font-size: calc(11px * var(--text-scale, 1)); line-height: 1.6; }
    .lines { max-height: 6.4em; overflow: auto; white-space: pre-wrap; overflow-wrap: anywhere; user-select: text; }
  `,
})
export class StartScreenComponent {
  readonly phase = input.required<Phase>();
  readonly error = input<StartError | null>(null);
  readonly product = input('hmux');

  readonly retry = output<void>();
  readonly loginItems = output<void>();
  readonly quit = output<void>();
  readonly showLog = output<void>();
  readonly copy = output<string>();

  protected readonly card = computed(() => card(this.error(), this.product()));
  protected readonly log = computed(() => {
    const e = this.error();
    return e ? e.log.join('\n') || e.message : '';
  });
  /** The log on screen: new lines wait while text in it is selected, as they would end the selection. */
  protected readonly shownLog = linkedSignal<string, string>({
    source: this.log,
    computation: (now, prev) => (prev && untracked(() => this.selecting()) ? prev.value : now),
  });
  private readonly code = computed(() => this.error()?.code ?? 'none');
  /** Open when the reason does not say what to do. The same reason, asked again, leaves it as it is. */
  protected readonly open = linkedSignal(() => this.code() === 'none');

  private readonly panel = viewChild<ElementRef<HTMLElement>>('panel');
  private readonly logView = viewChild<ElementRef<HTMLElement>>('logView');

  constructor() {
    // The keyboard leaves whatever is under the card; no button gets a ring at rest.
    effect(() => this.panel()?.nativeElement.focus());
    // The newest lines are in view, unless the user scrolled up. Runs before the new lines are drawn.
    let last: HTMLElement | undefined;
    effect(() => {
      this.shownLog();
      const el = this.logView()?.nativeElement;
      const follow = el !== last || (!!el && el.scrollHeight - el.scrollTop - el.clientHeight < 8);
      last = el;
      if (el && follow) queueMicrotask(() => (el.scrollTop = el.scrollHeight));
    });
  }

  private selecting(): boolean {
    const sel = window.getSelection();
    return !!sel && !sel.isCollapsed && !!this.logView()?.nativeElement.contains(sel.anchorNode);
  }

  protected run(does: 'retry' | 'loginItems' | 'quit'): void {
    this[does].emit();
  }
}
