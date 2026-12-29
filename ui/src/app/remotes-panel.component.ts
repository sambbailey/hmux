import { ChangeDetectionStrategy, Component, ElementRef, Injector, OnInit, afterNextRender, computed, inject, output, signal } from '@angular/core';
import { RemoteConnectDialogComponent } from './remote-connect-dialog.component';
import { RemoteStateComponent, remoteView } from './remote-state.component';
import { RemoteDto, RemotesService } from './remotes.service';
import { ServerIconComponent } from './server-icon.component';

/**
 * Settings → Remotes: servers running `hmux-daemon`, reached through an SSH
 * tunnel. The added ones on top, each opening its page, then the hosts of the
 * ssh config to add. Mock: `docs/design/remotes-settings-mock.html`.
 */
@Component({
  selector: 'hmx-remotes-panel',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [RemoteConnectDialogComponent, RemoteStateComponent, ServerIconComponent],
  template: `
    @if (rows().length) {
      <div class="hmx-set-group">
        @for (r of rows(); track r.remote.id) {
          <div class="hmx-set-line" [attr.data-remote]="r.remote.id">
            <button type="button" class="hmx-set-open" [attr.aria-label]="r.remote.name + ' settings'" [attr.aria-describedby]="'remote-st-' + r.remote.id" (click)="open.emit(r.remote.id)"></button>
            <hmx-server-icon />
            <div class="hmx-set-text">
              <div class="name">{{ r.remote.name }}</div>
              <hmx-remote-state [id]="'remote-st-' + r.remote.id" [view]="r.view" [suffix]="r.suffix" />
            </div>
            @if (r.view.act === 'retry') {
              <button type="button" class="hmx-gbtn act" [attr.aria-label]="'Try again ' + r.remote.name" (click)="retry(r.remote, $event)">Try again</button>
            } @else if (r.view.act === 'edit') {
              <button type="button" class="hmx-gbtn act" [attr.aria-label]="'Edit ' + r.remote.name" (click)="dialog.set({ remote: r.remote, host: '' })">Edit</button>
            }
            <svg class="hmx-set-chev" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 4l4 4-4 4"/></svg>
          </div>
        }
      </div>
    } @else {
      <p class="empty">
        A remote is a server running <span class="mono">hmux-daemon serve</span>. hmux reaches it through an SSH
        tunnel, using your ssh keys, so nothing is opened to the network.
      </p>
    }
    <h3 class="hmx-set-head">Available</h3>
    <div class="hmx-set-group available">
      @for (h of hosts(); track h) {
        <div class="hmx-set-line">
          <hmx-server-icon />
          <div class="hmx-set-text"><div class="name">{{ h }}</div><div class="hmx-set-st">In your SSH config</div></div>
          <button type="button" class="hmx-gbtn" [attr.data-host]="h" [attr.aria-label]="'Add ' + h" (click)="dialog.set({ remote: null, host: h })">Add</button>
        </div>
      }
      <div class="hmx-set-line">
        <svg class="mark" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 3v10M3 8h10"/></svg>
        <div class="hmx-set-text"><div class="name">Another machine</div><div class="hmx-set-st">Any Mac or server you can reach over SSH</div></div>
        <button type="button" class="hmx-gbtn" aria-label="Add another machine" (click)="dialog.set({ remote: null, host: '' })">Add</button>
      </div>
    </div>
    @if (dialog(); as d) {
      <hmx-remote-connect-dialog [remote]="d.remote" [host]="d.host" (closed)="closeDialog(d.host, $event)" />
    }
  `,
  styles: `
    :host { display: block; }
    .hmx-set-line + .hmx-set-line { border-top: 1px solid var(--hairline); }
    .mark { flex: none; color: var(--icon-dim); }
    .name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .empty { margin: 0 0 0 2px; max-width: 56ch; color: var(--text-3); font-size: calc(12.5px * var(--text-scale, 1)); line-height: 1.45; }
  `,
})
export class RemotesPanelComponent implements OnInit {
  /** Show a remote's page. */
  readonly open = output<string>();

  private readonly svc = inject(RemotesService);
  private readonly injector = inject(Injector);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef);
  protected readonly dialog = signal<{ remote: RemoteDto | null; host: string } | null>(null);
  private readonly sshHosts = signal<string[]>([]);
  /** Those not added yet. */
  protected readonly hosts = computed(() => {
    const added = new Set(this.svc.remotes().map((r) => r.sshHost));
    return this.sshHosts().filter((h) => !added.has(h));
  });
  protected readonly rows = computed(() =>
    this.svc.remotes().map((remote) => {
      const view = remoteView(this.svc.status()[remote.id]);
      const suffix = view.dot === 'ok' && this.svc.claudeHere(remote.id) ? ' · Claude runs on this Mac' : '';
      return { remote, view, suffix };
    }),
  );

  ngOnInit(): void {
    void this.svc.sshHosts().then((h) => this.sshHosts.set(h));
  }

  /** The dialog gives focus back to what opened it. If that is gone: the remote's row, or the host that wasn't added. */
  protected closeDialog(host: string, id: string | null): void {
    this.dialog.set(null);
    afterNextRender(
      () => {
        if (document.activeElement && document.activeElement !== document.body) return;
        const buttons = Array.from(this.el.nativeElement.querySelectorAll<HTMLElement>('.hmx-set-open, [data-host]'));
        const row = (b: HTMLElement) => b.closest<HTMLElement>('[data-remote]')?.dataset['remote'];
        buttons.find((b) => (id ? row(b) === id : b.dataset['host'] === host))?.focus({ preventScroll: true });
      },
      { injector: this.injector },
    );
  }

  protected retry(r: RemoteDto, e: MouseEvent): void {
    // The button goes away: keep a keyboard user on the row. (A mouse press would leave a ring.)
    if (e.detail === 0) (e.currentTarget as Element).closest('[data-remote]')?.querySelector<HTMLElement>('.hmx-set-open')?.focus();
    void this.svc.connect(r.id);
  }
}
