import { afterRenderEffect, ChangeDetectionStrategy, Component, DestroyRef, effect, ElementRef, inject, input, signal, untracked, viewChild } from '@angular/core';
import { ServerCalls } from './server-calls.service';

const POLL_MS = 2_000;
/** Scrolled this near the end counts as at the end. */
const NEAR_END = 24;

/** A terminal tab's recent output as text. It never attaches: an attached pane would take the tab's size. */
@Component({
  selector: 'hmx-terminal-text',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (problem(); as p) {
      <p>{{ p }}</p>
    } @else {
      <pre #out class="mono" tabindex="0" aria-label="Recent output" (scroll)="onScroll(out)">{{ text() }}</pre>
    }
  `,
  styles: `
    :host { flex: 1 1 0; min-height: 0; display: flex; flex-direction: column; }
    pre { flex: 1 1 0; min-height: 0; margin: 0; padding: 14px 16px; overflow: auto; font-size: calc(11.5px * var(--text-scale, 1)); line-height: 1.5; color: var(--text-2); user-select: text; -webkit-user-select: text; }
    pre:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    p { margin: 0; padding: 16px; color: var(--text-3); font-size: calc(12.5px * var(--text-scale, 1)); text-wrap: pretty; }
  `,
})
export class TerminalTextComponent {
  readonly agentId = input.required<string>();
  /** The machine it runs on; null for this Mac. */
  readonly machine = input<string | null>(null);

  private readonly calls = inject(ServerCalls);
  private readonly out = viewChild<ElementRef<HTMLElement>>('out');
  protected readonly text = signal<string | null>(null);
  protected readonly problem = signal<string | null>(null);
  private atEnd = true;
  /** The look still out: one at a time, and a late answer about another tab is dropped. */
  private asking: { id: string } | null = null;

  constructor() {
    effect(() => {
      this.agentId();
      untracked(() => {
        this.text.set(null);
        this.problem.set(null);
        this.atEnd = true;
        void this.look();
      });
    });
    afterRenderEffect(() => {
      this.text();
      const el = this.out()?.nativeElement;
      if (el && this.atEnd) el.scrollTop = el.scrollHeight;
    });
    const timer = setInterval(() => void this.look(), POLL_MS);
    inject(DestroyRef).onDestroy(() => clearInterval(timer));
  }

  private async look(): Promise<void> {
    const id = this.agentId();
    if (this.asking?.id === id) return;
    const ask = (this.asking = { id });
    try {
      const text = await this.calls.terminalText(id);
      if (this.asking !== ask) return;
      this.text.set(text);
      this.problem.set(null);
    } catch (e) {
      if (this.asking !== ask) return;
      const why = typeof e === 'string' ? e : String((e as { message?: string } | null)?.message);
      if (why.includes('no such method')) this.problem.set(`Update hmux on ${this.machine() ?? 'this Mac'} to see this here.`);
      else if (this.text() === null) this.problem.set('No output: the terminal is not running.');
    } finally {
      if (this.asking === ask) this.asking = null;
    }
  }

  protected onScroll(el: HTMLElement): void {
    this.atEnd = el.scrollHeight - el.scrollTop - el.clientHeight < NEAR_END;
  }
}
