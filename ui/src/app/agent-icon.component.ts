import { modelMark } from './local-models';
import { ChangeDetectionStrategy, Component, Injector, computed, inject, input } from '@angular/core';
import { AgentDto, Heat } from './api.service';
import { checksOf, commandState, effectiveKind, limitWaitMs } from './status';
import { BRAND_ICONS } from './brand-icons';
import { harnessOf } from './harness';
import { jobOf, mateDot } from './mate/job';
import { lookOf } from './mate/looks';
import { MateIconComponent } from './mate/mate-icon.component';
import { serverState } from './servers/server-state.component';
import { ServersService } from './servers/servers.service';
import { COMMAND_ICON, TERMINAL_ICON } from './terminal-icon';

/** A saved server's connection as its tabs' dot. */
const SERVER_DOT = { ok: 'done', warn: 'ask', err: 'stopped', busy: 'connecting', idle: 'idle' };

/**
 * Kind icon (the Claude logo, with a >_ badge for Claude Code; or the
 * Terminal tile, or a bolt for a saved command) with a status dot on its corner,
 * cut out of whatever surface it sits on (`--icon-cut`, default the pane).
 *
 * Dots: a running agent's is orange and throbs (at half speed when it is
 * slow), a running command pulses green, needs-you is amber with a soft ring, done is
 * green, idle a subtle grey, stopped red, a live shell a hollow ring (a shell
 * running Claude Code gets Claude's icon and dots, see `effectiveKind`; one on a
 * saved server has its connection's state), waiting
 * for the usage limit, or for a turn to run its ticket's checks, a still,
 * thicker hollow dot; running those checks a plain pulsing one. One gone quiet wears the
 * `.hmx-heat` dot from styles.css. While its pane connects the dot flashes.
 */
@Component({
  selector: 'hmx-agent-icon',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [MateIconComponent],
  template: `
    @if (agent().teammate) {
    <span class="kind mate"><hmx-mate-icon [job]="job()" [look]="look()" [dot]="still() ? null : teamDot()" /></span>
    } @else {
    <span class="kind" [class.shell]="kind() === 'shell'" [class.harness]="harness()">
      @if (kind() === 'shell') {
        <svg class="ic-shell" width="14" height="14" viewBox="0 0 16 16" aria-hidden="true">
          @if (agent().runName) {
            <path [attr.d]="commandPath" fill="currentColor" stroke="currentColor" stroke-width="1" stroke-linejoin="round"/>
          } @else {
            <path [attr.d]="terminalPath" fill="currentColor" fill-rule="evenodd"/>
          }
        </svg>
      } @else if (harness(); as h) {
        <svg [class]="'ic-' + h.id" width="14" height="14" viewBox="0 0 24 24" aria-hidden="true"><path [attr.d]="h.icon" fill="currentColor" fill-rule="evenodd"/></svg>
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
      @if (still()) {
        <!-- The icon alone. -->
      } @else if (working()) {
        <span class="dot throb" data-dot="running" [attr.data-heat]="shownHeat()"></span>
      } @else if (dot(); as d) {
        <span class="dot" [attr.data-dot]="d" [attr.data-cmd]="isCommand() ? '' : null" [class.hmx-heat]="shownHeat()" [attr.data-heat]="shownHeat()" [class.pulse]="(d === 'running' && !shownHeat()) || d === 'checks' || d === 'connecting' || connecting()"></span>
      }
    </span>
    }
  `,
  styles: `
    :host { display: contents; }
    .kind { position: relative; flex: none; display: grid; place-items: center; width: 14px; height: 14px; color: var(--brand-claude); }
    .kind.shell { color: var(--icon-dim); }
    .kind.harness { color: var(--text-2); }
    .kind svg { display: block; }
    .kind.mate { width: 20px; height: 20px; }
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
    /* A working agent: Claude orange, for every kind of agent. */
    .dot.throb[data-dot='running'] { background: var(--brand-claude); animation: throb 1.6s ease-in-out infinite; }
    .dot.throb[data-dot='running'][data-heat='slow'] { animation-duration: 3.2s; }
    @keyframes throb { 50% { opacity: 0.4; transform: scale(0.7); } }
    /* Its ticket's checks run: not orange, which is an agent at work. */
    .dot[data-dot='checks']:not(.hmx-heat) { background: var(--st-running); }
    .dot[data-dot='done'] { background: var(--st-done); }
    /* A command still running is green; its pulse tells it from done. */
    .dot[data-cmd][data-dot='running']:not(.hmx-heat) { background: var(--st-done); }
    .dot[data-dot='needs_you'] {
      background: var(--st-needs-you);
      box-shadow: 0 0 0 2px var(--icon-cut, var(--pane-bg)), 0 0 0 4px color-mix(in srgb, var(--st-needs-you) 22%, transparent);
    }
    /* A server that waits for a sign-in: no ring, it can wait. */
    .dot[data-dot='ask'] { background: var(--st-needs-you); }
    .dot[data-dot='stopped'] { background: var(--st-stopped); }
    .dot[data-dot='shell'] { background: var(--icon-cut, var(--pane-bg)); border: 1px solid var(--focus-border); }
    .dot[data-dot='limited'] { width: 7px; height: 7px; background: var(--icon-cut, var(--pane-bg)); border: 1.5px solid var(--text-3); }
    .pulse { animation: pulse 1.8s ease-in-out infinite; }
    @keyframes pulse { 50% { opacity: 0.3; } }
    @media (prefers-reduced-motion: reduce) { .pulse, .dot.throb[data-dot='running'] { animation: none; } }
  `,
})
export class AgentIconComponent {
  /** The servers are asked for only by a tab on one. */
  private readonly injector = inject(Injector);
  protected readonly job = computed(() => jobOf(this.agent()));
  protected readonly look = computed(() => lookOf(this.agent()));
  protected readonly teamDot = computed(() => mateDot(this.agent().status));
  protected readonly claudePath = BRAND_ICONS.claude.path;
  protected readonly terminalPath = TERMINAL_ICON;
  protected readonly commandPath = COMMAND_ICON;
  readonly agent = input.required<AgentDto>();
  /** The agent's pane is still connecting: the dot flashes whatever its status. */
  readonly connecting = input(false);
  /** Whether it is active, slow or quiet; null: unknown, a plain running dot. */
  readonly heat = input<Heat | null>(null);
  /** Names an agent in the past (a line in a chat): no dot, as its status is not what the line is about. */
  readonly still = input(false);
  protected readonly shownHeat = computed(() => (this.dot() === 'running' && !this.connecting() ? this.heat() : null));

  /** A working agent's dot throbs orange; a command, a quiet agent or a connecting pane keeps its dot. */
  protected readonly working = computed(() =>
    this.dot() === 'running' && !this.isCommand() && !this.connecting() && this.shownHeat() !== 'quiet');

  /** A Codex or Grok tab wears that agent's mark instead of the Claude logo. */
  protected readonly harness = computed(() => {
    const h = harnessOf(this.agent());
    // A Local tab's logo follows its model.
    return h?.id === 'local' ? { ...h, icon: modelMark(this.agent().acpModel).icon } : h;
  });

  /** Presented kind: a Terminal running Claude shows the Claude icon. */
  protected readonly kind = computed(() => effectiveKind(this.agent()));

  protected readonly isCommand = computed(() => commandState(this.agent()) !== null);

  protected readonly dot = computed<string>(() => {
    const a = this.agent();
    const c = commandState(a);
    if (c) return c === 'failed' ? 'stopped' : c;
    const on = a.server && this.kind() === 'shell' ? this.injector.get(ServersService).byId(a.server.id) : undefined;
    if (on) return SERVER_DOT[serverState(on.state).tone];
    if (a.status === 'stopped') return 'stopped';
    if (this.kind() === 'shell') return 'shell';
    const checks = checksOf(a);
    if (checks) return checks.state === 'running' ? 'checks' : 'limited';
    if (limitWaitMs(a) !== null) return 'limited';
    return ['running', 'needs_you', 'done', 'idle'].includes(a.status) ? a.status : 'idle';
  });
}
