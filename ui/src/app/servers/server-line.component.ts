import { ChangeDetectionStrategy, Component, computed, inject, input, output } from '@angular/core';
import type { AgentDto } from '../api.service';
import { serverAddress, serverState } from './server-state.component';
import { ServersService } from './servers.service';

/** ssh's own exit code: the connection was lost, or never came up. */
const SSH_LOST = 255;

/** Under a server tab's terminal: which machine it is, how the connection is, and New shell once this one ended. */
@Component({
  selector: 'hmx-server-line',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (view(); as v) {
      @if (v.spin) { <span class="hmx-spin"></span> } @else if (v.tone) { <span class="hmx-set-dot" [attr.data-tone]="v.tone" aria-hidden="true"></span> }
      @if (v.name) { <span class="name">{{ v.name }}</span> }
      @if (v.address) { <span class="addr mono" [title]="v.address">{{ v.address }}</span> }
      <span class="note" role="status">{{ v.note }}</span>
      @if (v.ended) { <button type="button" class="hmx-gbtn" (click)="again.emit()">New shell</button> }
    }
  `,
  styles: `
    :host {
      flex: none; display: flex; align-items: center; gap: 8px; box-sizing: border-box; min-height: 38px; padding: 5px 16px 5px 24px;
      border-top: 1px solid var(--hairline); color: var(--text-2); font-size: calc(12px * var(--text-scale, 1));
      user-select: none; -webkit-user-select: none;
    }
    .name { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .addr { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .note { color: var(--text-3); }
    .hmx-gbtn { flex: none; margin-left: auto; }
    .hmx-set-dot[data-tone='busy'] { background: var(--st-idle); }
  `,
})
export class ServerLineComponent {
  readonly agent = input.required<AgentDto>();
  /** New shell, in the same tab. */
  readonly again = output<void>();
  private readonly svc = inject(ServersService);

  protected readonly view = computed(() => {
    const a = this.agent();
    const s = a.server && this.svc.byId(a.server.id);
    if (!s) return null;
    const { tone, label } = serverState(s.state);
    const kind = s.state.kind;
    const line = { spin: false, tone: null as string | null, name: s.name, address: '', note: '', ended: false };
    if (a.status !== 'stopped') {
      if (kind === 'signIn') return { ...line, tone, name: '', note: `Sign in once. Other shells on ${s.name} reuse it. hmux does not save it.` };
      return { ...line, tone, address: serverAddress(s), note: kind === 'connected' ? '' : label };
    }
    if (a.server!.exit === SSH_LOST) {
      if (kind === 'connecting' || kind === 'offline') return { ...line, spin: true, note: 'Connection lost. Reconnecting…' };
      if (kind === 'connected') return { ...line, tone, name: `${s.name} is back.`, note: 'This shell ended.', ended: true };
    }
    return { ...line, note: 'This shell ended.', ended: true };
  });
}
