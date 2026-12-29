import { ChangeDetectionStrategy, Component, input } from '@angular/core';
import { RemoteStatus } from './remotes.service';

export interface RemoteView {
  text: string;
  dot: 'ok' | 'busy' | 'warn' | 'err';
  /** The button that fits, if any. */
  act?: 'retry' | 'edit';
}

/** What a remote's link says, its dot and its button. No status yet: still coming up. */
export function remoteView(s: RemoteStatus | undefined): RemoteView {
  if (s?.state === 'connected') return { text: 'Connected', dot: 'ok' };
  if (s?.state !== 'offline') return { text: 'Reconnecting…', dot: 'busy' };
  const why = s.error;
  if (why === 'wrong token') return { text: 'Wrong token', dot: 'warn', act: 'edit' };
  if (!why || why.startsWith('could not open the SSH tunnel')) return { text: 'Offline. Could not reach it over SSH', dot: 'err', act: 'retry' };
  return { text: `Offline. ${why}`, dot: 'err', act: why.includes('token is missing') ? 'edit' : 'retry' };
}

/** A remote's dot and words, under its name in the list and on its page. */
@Component({
  selector: 'hmx-remote-state',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { class: 'hmx-set-st', '[title]': "detail()", 'aria-live': 'polite' },
  template: `
    @if (view().dot === 'busy') { <span class="hmx-spin"></span> } @else { <span class="hmx-set-dot" [attr.data-tone]="view().dot"></span> }
    <span>{{ view().text }}{{ suffix() }}</span>
  `,
})
export class RemoteStateComponent {
  readonly view = input.required<RemoteView>();
  readonly suffix = input('');
  /** The whole reason, where the words shorten it. */
  readonly detail = input('');
}
