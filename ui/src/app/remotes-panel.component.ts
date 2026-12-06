import { ChangeDetectionStrategy, Component, inject, signal } from '@angular/core';
import { ConfirmDialogComponent } from './confirm-dialog.component';
import { RemoteConnectDialogComponent, formatAddress } from './remote-connect-dialog.component';
import { RemoteDto, RemotesService } from './remotes.service';

const LABEL = { connected: 'Connected', reconnecting: 'Reconnecting', offline: 'Offline' } as const;

/**
 * Settings → Remotes: servers running `hmux-daemon`, reached through an SSH
 * tunnel. A quiet list with one actions menu per row; adding and editing
 * happen in the connect dialog, which checks the link before it closes.
 */
@Component({
  selector: 'hmx-remotes-panel',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ConfirmDialogComponent, RemoteConnectDialogComponent],
  host: { '(document:click)': 'onDocClick($event)', '(document:keydown.escape)': 'menu.set(null)' },
  template: `
    <div class="top">
      <h2>Remotes</h2>
      <button type="button" class="add" (click)="openDialog(null)">
        <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="M8 3v10M3 8h10"/></svg>
        Add remote
      </button>
    </div>
    @if (svc.remotes().length) {
      <ul class="group">
        @for (r of svc.remotes(); track r.id) {
          <li class="row">
            <span class="dot" [attr.data-state]="state(r.id)" aria-hidden="true"></span>
            <div class="text">
              <div class="rname">{{ r.name }}</div>
              @if (svc.status()[r.id]?.error; as err) {
                <div class="rerr">{{ err }}</div>
              } @else if (tests()[r.id]; as t) {
                <div class="rtest" [class.bad]="t !== 'ok' && t !== 'Testing…'">{{ t === 'ok' ? 'Works: the daemon answered.' : t }}</div>
              } @else {
                <div class="raddr mono">{{ addr(r) }}</div>
              }
            </div>
            <span class="chip" [attr.data-state]="state(r.id)">{{ label(r.id) }}</span>
            <div class="mwrap">
              <button type="button" class="more" [class.open]="menu() === r.id" [attr.aria-label]="'Actions for ' + r.name" aria-haspopup="menu" [attr.aria-expanded]="menu() === r.id" (click)="toggle(r.id, $event)">
                <svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><circle cx="3.5" cy="8" r="1.2"/><circle cx="8" cy="8" r="1.2"/><circle cx="12.5" cy="8" r="1.2"/></svg>
              </button>
              @if (menu() === r.id) {
                <div class="hmx-pop menu" role="menu">
                  <button type="button" role="menuitem" (click)="test(r)">Test connection</button>
                  <button type="button" role="menuitem" (click)="openDialog(r)">Edit…</button>
                  <hr />
                  <button type="button" role="menuitem" class="danger" (click)="askRemove(r)">Remove…</button>
                </div>
              }
            </div>
          </li>
        }
      </ul>
    } @else {
      <p class="empty">
        A remote is a server running <span class="mono">hmux-daemon serve</span>. hmux reaches it through an SSH
        tunnel, using your ssh keys, so nothing is opened to the network.
      </p>
    }
    @if (dialog(); as d) {
      <hmx-remote-connect-dialog [remote]="d.remote" (closed)="dialog.set(null)" />
    }
    @if (removing(); as r) {
      <hmx-confirm-dialog
        [title]="'Remove ' + r.name + '?'"
        body="hmux disconnects and forgets its token. Nothing on the server changes."
        confirmLabel="Remove"
        [danger]="true"
        (confirmed)="remove(r)"
        (cancelled)="removing.set(null)"
      />
    }
  `,
  styles: `
    :host { display: block; }
    .top { display: flex; align-items: center; justify-content: space-between; margin: 0 0 10px 2px; }
    h2 { margin: 0; font-size: calc(11px * var(--text-scale, 1)); font-weight: 600; color: var(--text-3); text-transform: uppercase; letter-spacing: 0.06em; }
    .add { display: inline-flex; align-items: center; gap: 6px; min-height: 26px; padding: 0 10px; border: 1px solid var(--field-border); border-radius: 6px; background: transparent; color: var(--text); font: inherit; font-size: calc(12px * var(--text-scale, 1)); transition: background-color 120ms var(--ease); }
    .add:hover { background: var(--hover); }
    .group { margin: 0; padding: 0; list-style: none; background: var(--surface); border: 1px solid var(--hairline); border-radius: 8px; }
    .row { display: flex; align-items: center; gap: 10px; min-height: 48px; box-sizing: border-box; padding: 8px 8px 8px 14px; }
    .row + .row { border-top: 1px solid var(--hairline); }
    .dot { flex: none; width: 7px; height: 7px; border-radius: 50%; background: var(--st-stopped); }
    .dot[data-state='connected'] { background: var(--st-done); }
    .dot[data-state='reconnecting'] { background: var(--st-needs-you); }
    .text { flex: 1; min-width: 0; }
    .rname { font-size: calc(13px * var(--text-scale, 1)); color: var(--text); }
    .raddr, .rtest, .rerr { margin-top: 2px; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .rerr, .rtest.bad { color: var(--danger); white-space: normal; }
    .chip { flex: none; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    .mwrap { position: relative; flex: none; }
    .more { display: grid; place-items: center; width: 28px; height: 28px; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); }
    .more:hover, .more.open { background: var(--hover-strong); color: var(--text); }
    .menu { position: absolute; right: 0; top: calc(100% + 4px); z-index: 20; min-width: 170px; padding: 4px; display: flex; flex-direction: column; }
    .menu button { display: block; width: 100%; min-height: 28px; padding: 0 10px; border: 0; border-radius: 6px; background: transparent; color: var(--text); font: inherit; font-size: calc(12.5px * var(--text-scale, 1)); text-align: left; }
    .menu button:hover, .menu button:focus-visible { background: var(--hover-strong); outline: none; }
    .menu .danger { color: var(--danger); }
    .menu hr { margin: 4px 6px; border: 0; border-top: 1px solid var(--hairline); }
    .add:focus-visible, .more:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .empty { margin: 0 0 12px 2px; max-width: 56ch; color: var(--text-3); font-size: calc(12.5px * var(--text-scale, 1)); line-height: 1.45; }
    @media (prefers-reduced-motion: reduce) { .add { transition: none; } }
  `,
})
export class RemotesPanelComponent {
  protected readonly svc = inject(RemotesService);
  protected readonly menu = signal<string | null>(null);
  protected readonly dialog = signal<{ remote: RemoteDto | null } | null>(null);
  protected readonly removing = signal<RemoteDto | null>(null);
  protected readonly tests = signal<Record<string, string>>({});

  protected addr(r: RemoteDto): string {
    return formatAddress(r);
  }

  protected state(id: string): string {
    return this.svc.status()[id]?.state ?? 'reconnecting';
  }

  protected label(id: string): string {
    return LABEL[this.svc.status()[id]?.state ?? 'reconnecting'];
  }

  protected toggle(id: string, e: MouseEvent): void {
    e.stopPropagation();
    this.menu.update((m) => (m === id ? null : id));
  }

  protected onDocClick(e: MouseEvent): void {
    if (this.menu() && !(e.target as Element | null)?.closest?.('.mwrap')) this.menu.set(null);
  }

  protected openDialog(remote: RemoteDto | null): void {
    this.menu.set(null);
    this.dialog.set({ remote });
  }

  protected askRemove(r: RemoteDto): void {
    this.menu.set(null);
    this.removing.set(r);
  }

  protected async remove(r: RemoteDto): Promise<void> {
    this.removing.set(null);
    try {
      await this.svc.remove(r.id);
    } catch (e) {
      this.tests.update((t) => ({ ...t, [r.id]: e instanceof Error ? e.message : String(e) }));
    }
  }

  protected async test(r: RemoteDto): Promise<void> {
    this.menu.set(null);
    this.tests.update((t) => ({ ...t, [r.id]: 'Testing…' }));
    const err = await this.svc.test(r.id);
    this.tests.update((t) => ({ ...t, [r.id]: err ?? 'ok' }));
  }
}
