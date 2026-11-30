import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import { AgentDto } from './api.service';
import { effectiveKind } from './status';

/**
 * Kind icon (Claude ✳ or Terminal >_) with a status dot on its corner,
 * cut out of whatever surface it sits on (`--icon-cut`, default the pane).
 *
 * Dots: running pulses white, needs-you is amber with a soft ring, idle is
 * a subtle grey, stopped red, a live shell a hollow ring (a shell running
 * Claude Code gets Claude's icon and dots, see `effectiveKind`). Done has no dot:
 * the tab shows a green check instead. While its pane connects the dot flashes.
 */
@Component({
  selector: 'hmx-agent-icon',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <span class="kind" [class.shell]="kind() === 'shell'">
      @if (kind() === 'shell') {
        <svg class="ic-shell" width="14" height="14" viewBox="0 0 16 16" aria-hidden="true">
          <path d="M2.5 4l4 4-4 4M8.5 12.5h5.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
        </svg>
      } @else {
        <svg class="ic-claude" width="14" height="14" viewBox="0 0 16 16" aria-hidden="true">
          <path d="M8 1.25v4.25M8 10.5v4.25M1.25 8H5.5M10.5 8h4.25M3.2 3.2l3 3M9.8 9.8l3 3M12.8 3.2l-3 3M6.2 9.8l-3 3" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/>
        </svg>
      }
      @if (dot(); as d) {
        <span class="dot" [attr.data-dot]="d" [class.pulse]="d === 'running' || connecting()"></span>
      }
    </span>
  `,
  styles: `
    :host { display: contents; }
    .kind { position: relative; flex: none; display: grid; place-items: center; width: 14px; height: 14px; color: #c96f50; }
    .kind.shell { color: #8a8a93; }
    .kind svg { display: block; }
    /* No colour transition: the dot must change with its label, not after it. */
    .dot {
      position: absolute; right: -3px; bottom: -3px; width: 6px; height: 6px; box-sizing: border-box;
      border-radius: 50%; background: var(--st-idle);
      box-shadow: 0 0 0 2px var(--icon-cut, var(--pane-bg));
    }
    .dot[data-dot='running'] { background: var(--st-running); }
    .dot[data-dot='needs_you'] {
      background: var(--st-needs-you);
      box-shadow: 0 0 0 2px var(--icon-cut, var(--pane-bg)), 0 0 0 4px rgba(245, 165, 36, 0.22);
    }
    .dot[data-dot='stopped'] { background: var(--st-stopped); }
    .dot[data-dot='shell'] { background: var(--icon-cut, var(--pane-bg)); border: 1px solid #5a5a63; }
    .pulse { animation: pulse 1.8s ease-in-out infinite; }
    @keyframes pulse { 50% { opacity: 0.3; } }
    @media (prefers-reduced-motion: reduce) { .pulse { animation: none; } }
  `,
})
export class AgentIconComponent {
  readonly agent = input.required<AgentDto>();
  /** The agent's pane is still connecting: the dot flashes whatever its status. */
  readonly connecting = input(false);

  /** Presented kind: a Terminal running Claude shows the Claude icon. */
  protected readonly kind = computed(() => effectiveKind(this.agent()));

  protected readonly dot = computed<string | null>(() => {
    const a = this.agent();
    if (a.status === 'stopped') return 'stopped';
    if (this.kind() === 'shell') return 'shell';
    if (a.status === 'done') return null;
    return ['running', 'needs_you', 'idle'].includes(a.status) ? a.status : 'idle';
  });
}
