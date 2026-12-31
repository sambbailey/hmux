import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import type { SavedServer, ServerState } from '../api.service';

export type ServerTone = 'ok' | 'warn' | 'err' | 'busy' | 'idle';

const STATES: Record<ServerState['kind'], { tone: ServerTone; label: string }> = {
  connected: { tone: 'ok', label: 'Connected' },
  connecting: { tone: 'busy', label: 'Connecting…' },
  // A code or a new host key too: ssh asks for it in the terminal.
  signIn: { tone: 'warn', label: 'Password needed' },
  hostKeyChanged: { tone: 'err', label: 'Host key changed' },
  offline: { tone: 'err', label: 'Offline' },
  idle: { tone: 'idle', label: 'Not connected' },
};

/** Dot and words for a connection's state; every place takes both from here. */
export function serverState(s: ServerState): { tone: ServerTone; label: string } {
  return STATES[s.kind];
}

/** `user@host`, as it is typed. */
export function serverAddress(s: Pick<SavedServer, 'user' | 'host'>): string {
  return s.user ? `${s.user}@${s.host}` : s.host;
}

/** The end of ssh's message: "ssh: connect to host web port 22: Operation timed out" is "Operation timed out". */
export function shortReason(message: string): string {
  const line = message.trim().split('\n').at(-1)!.trim();
  const said = line.slice(line.lastIndexOf(': ') + 1).replace(/^[\s:]+/, '');
  return said && said[0].toUpperCase() + said.slice(1);
}

/** A server's dot and words, under its name in Settings and on its page. */
@Component({
  selector: 'hmx-server-state',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { class: 'hmx-set-st', 'aria-live': 'polite' },
  template: `
    @if (view().tone === 'busy') { <span class="hmx-spin"></span> } @else { <span class="hmx-set-dot" [attr.data-tone]="view().tone"></span> }
    <span>{{ view().label }}{{ why() }}</span>
  `,
})
export class ServerStateComponent {
  readonly state = input.required<ServerState>();
  /** Say why it is offline, in short. */
  readonly reason = input(false);
  protected readonly view = computed(() => serverState(this.state()));
  protected readonly why = computed(() => {
    const s = this.state();
    const said = this.reason() && s.kind === 'offline' ? shortReason(s.message) : '';
    return said && `. ${said}`;
  });
}
