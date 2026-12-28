import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import { AgentDto, Heat } from './api.service';
import { commandState, effectiveKind, limitWaitMs } from './status';
import { BRAND_ICONS } from './brand-icons';
import { COMMAND_ICON, TERMINAL_ICON } from './terminal-icon';

/** The running ring's eight segments: a solid lit head, then a faint dotted tail. */
const RING = [1, 1, 1, 0.55, 0.35, 0.3, 0.3, 0.3].map((opacity, i) => ({
  opacity, dash: `${i < 2 ? 10 : 5} 80`, offset: -((8 - i) % 8) * 10,
}));

/**
 * Kind icon (the Claude logo, with a >_ badge for Claude Code; or the
 * Terminal tile, or a bolt for a saved command) with a status dot on its corner,
 * cut out of whatever surface it sits on (`--icon-cut`, default the pane).
 *
 * Dots: a running agent has a spinning ring instead (slower and grey when it is
 * slow), a running command pulses green, needs-you is amber with a soft ring, done is
 * green, idle a subtle grey, stopped red, a live shell a hollow ring (a shell
 * running Claude Code gets Claude's icon and dots, see `effectiveKind`), waiting
 * for the usage limit a still, thicker hollow dot. One gone quiet wears the
 * `.hmx-heat` dot from styles.css. While its pane connects the dot flashes.
 */
@Component({
  selector: 'hmx-agent-icon',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <span class="kind" [class.shell]="kind() === 'shell'" [class.cursor]="cursor()" [class.wide]="shownCount() > 9">
      @if (kind() === 'shell') {
        <svg class="ic-shell" width="14" height="14" viewBox="0 0 16 16" aria-hidden="true">
          @if (agent().runName) {
            <path [attr.d]="commandPath" fill="currentColor" stroke="currentColor" stroke-width="1" stroke-linejoin="round"/>
          } @else {
            <path [attr.d]="terminalPath" fill="currentColor" fill-rule="evenodd"/>
          }
        </svg>
      } @else if (cursor()) {
        <svg class="ic-cursor" width="14" height="14" viewBox="0 0 24 24" aria-hidden="true"><path [attr.d]="cursorPath" fill="currentColor"/></svg>
      } @else {
        <svg class="ic-claude" width="14" height="14" viewBox="0 0 24 24" aria-hidden="true">
          <path [attr.d]="claudePath" fill="currentColor"/>
        </svg>
      }
      @if (agent().planOf) {
        <span class="ic-plan" aria-hidden="true"><svg width="6" height="6" viewBox="0 0 6 6"><path d="M1 1.5h4M1 3h4M1 4.5h2.5" fill="none" stroke="currentColor" stroke-width="1" stroke-linecap="round"/></svg></span>
      } @else if (kind() === 'claude') {
        <span class="ic-term" aria-hidden="true"><svg width="6" height="6" viewBox="0 0 6 6"><path d="M1 1.2 2.6 3 1 4.8M3.4 5h1.8" fill="none" stroke="currentColor" stroke-width="1.1" stroke-linecap="round" stroke-linejoin="round"/></svg></span>
      }
      @if (ring()) {
        <span class="dot ring" data-dot="running" [attr.data-heat]="shownHeat()">
          <svg width="10" height="10" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true">
            @for (s of segments; track $index) {
              <circle cx="8" cy="8" r="6" pathLength="80" [attr.stroke-dasharray]="s.dash" [attr.stroke-dashoffset]="s.offset" [attr.opacity]="s.opacity"/>
            }
          </svg>
        </span>
      } @else if (dot(); as d) {
        <span class="dot" [attr.data-dot]="d" [attr.data-cmd]="isCommand() ? '' : null" [class.hmx-heat]="shownHeat()" [attr.data-heat]="shownHeat()" [class.pulse]="(d === 'running' && !shownHeat()) || connecting()"></span>
      }
      @if (shownCount() > 0) {
        <span class="count" aria-hidden="true">
          <!-- Tracked by value: a new number is a new element, so it rolls in. -->
          @for (n of [shownCount()]; track n) {
            <span class="n">{{ n }}</span>
          }
        </span>
      }
    </span>
  `,
  styles: `
    :host { display: contents; }
    .kind { position: relative; flex: none; display: grid; place-items: center; width: 14px; height: 14px; color: var(--brand-claude); }
    /* Two digits reach past the icon: keep them off the name. */
    .kind.wide { margin-right: 5px; }
    .kind.shell { color: var(--icon-dim); }
    .kind.cursor { color: var(--text-2); }
    .kind svg { display: block; }
    /* No colour transition: the dot must change with its label, not after it. */
    .dot {
      position: absolute; right: -3px; bottom: -3px; width: 6px; height: 6px; box-sizing: border-box;
      border-radius: 50%;
      box-shadow: 0 0 0 2px var(--icon-cut, var(--pane-bg));
    }
    .dot:not(.hmx-heat) { background: var(--st-idle); }
    .dot.hmx-heat[data-heat='quiet'] { width: 7px; height: 7px; background: var(--icon-cut, var(--pane-bg)); }
    /* Claude Code (the CLI in a terminal) wears a small >_ badge on the
       logo's top-left; hmux's own Claude tab has the plain logo. */
    /* A ticket's planning chat wears three short "plan lines" in the same slot. */
    .ic-term, .ic-plan {
      position: absolute; left: -3px; top: -3px; display: grid; place-items: center; width: 8px; height: 8px;
      border-radius: 2.5px; background: var(--icon-cut, var(--pane-bg)); color: var(--text-2);
    }
    .ic-term svg, .ic-plan svg { display: block; }
    .dot[data-dot='running']:not(.hmx-heat) { background: var(--st-running); }
    .dot.ring[data-dot='running'] {
      right: -6px; bottom: -6px; display: grid; place-items: center; width: 12px; height: 12px;
      background: var(--icon-cut, var(--pane-bg)); box-shadow: none; color: var(--st-running);
    }
    .dot.ring[data-dot='running'][data-heat='slow'] { color: var(--text-3); }
    .ring svg { animation: ring-spin 0.9s linear infinite; }
    .ring[data-heat='slow'] svg { animation-duration: 2.8s; }
    @keyframes ring-spin { to { transform: rotate(360deg); } }
    .dot[data-dot='done'] { background: var(--st-done); }
    /* A command still running is green; its pulse tells it from done. */
    .dot[data-cmd][data-dot='running']:not(.hmx-heat) { background: var(--st-done); }
    .dot[data-dot='needs_you'] {
      background: var(--st-needs-you);
      box-shadow: 0 0 0 2px var(--icon-cut, var(--pane-bg)), 0 0 0 4px color-mix(in srgb, var(--st-needs-you) 22%, transparent);
    }
    .dot[data-dot='stopped'] { background: var(--st-stopped); }
    .dot[data-dot='shell'] { background: var(--icon-cut, var(--pane-bg)); border: 1px solid var(--focus-border); }
    .dot[data-dot='limited'] { width: 7px; height: 7px; background: var(--icon-cut, var(--pane-bg)); border: 1.5px solid var(--text-3); }
    /* How many subagents work for this tab; the tab's own ! takes its place. */
    .count {
      position: absolute; left: 8px; top: -7px; min-width: 7px; padding: 0 2px; overflow: hidden; border-radius: 4px;
      background: var(--icon-cut, var(--pane-bg)); color: var(--text); font-family: var(--font-mono);
      font-size: calc(11px * var(--text-scale, 1)); line-height: 13px; text-align: center; font-variant-numeric: tabular-nums;
    }
    .n { display: block; animation: count-in 200ms var(--ease); }
    @keyframes count-in { from { transform: translateY(100%); } }
    .pulse { animation: pulse 1.8s ease-in-out infinite; }
    @keyframes pulse { 50% { opacity: 0.3; } }
    @media (prefers-reduced-motion: reduce) { .pulse, .n, .ring svg { animation: none; } }
  `,
})
export class AgentIconComponent {
  protected readonly claudePath = BRAND_ICONS.claude.path;
  protected readonly terminalPath = TERMINAL_ICON;
  protected readonly commandPath = COMMAND_ICON;
  readonly agent = input.required<AgentDto>();
  /** The agent's pane is still connecting: the dot flashes whatever its status. */
  readonly connecting = input(false);
  /** Its subagents working right now. */
  readonly count = input(0);
  protected readonly shownCount = computed(() => (this.agent().status === 'needs_you' ? 0 : this.count()));
  /** Whether it is active, slow or quiet; null: unknown, a plain running dot. */
  readonly heat = input<Heat | null>(null);
  protected readonly shownHeat = computed(() => (this.dot() === 'running' && !this.connecting() ? this.heat() : null));

  /** A working agent spins a ring; a command, a quiet agent or a connecting pane keeps its dot. */
  protected readonly ring = computed(() =>
    this.dot() === 'running' && !this.isCommand() && !this.connecting() && this.shownHeat() !== 'quiet');
  protected readonly segments = RING;

  protected readonly cursorPath = BRAND_ICONS.cursor.path;
  /** hmux's own Cursor tab: the Cursor mark instead of the Claude logo. */
  protected readonly cursor = computed(() => this.agent().kind === 'acp' && this.agent().acpAgent === 'cursor');

  /** Presented kind: a Terminal running Claude shows the Claude icon. */
  protected readonly kind = computed(() => effectiveKind(this.agent()));

  protected readonly isCommand = computed(() => commandState(this.agent()) !== null);

  protected readonly dot = computed<string>(() => {
    const a = this.agent();
    const c = commandState(a);
    if (c) return c === 'failed' ? 'stopped' : c;
    if (a.status === 'stopped') return 'stopped';
    if (this.kind() === 'shell') return 'shell';
    if (limitWaitMs(a) !== null) return 'limited';
    return ['running', 'needs_you', 'done', 'idle'].includes(a.status) ? a.status : 'idle';
  });
}
