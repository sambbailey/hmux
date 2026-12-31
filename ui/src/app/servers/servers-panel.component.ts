import { ChangeDetectionStrategy, Component, ElementRef, Injector, OnInit, afterNextRender, computed, inject, output, signal } from '@angular/core';
import { RemotesService } from '../remotes.service';
import { TERMINAL_ICON } from '../terminal-icon';
import { ServerDialogComponent } from './server-dialog.component';
import { ServerStateComponent } from './server-state.component';
import { ServersService } from './servers.service';

/**
 * Settings → Servers: machines hmux keeps an SSH connection to, so a terminal
 * there opens at the prompt. Nothing is installed on them. The saved ones on
 * top, then the remotes' machines and the ssh config's hosts to add. Mock: `docs/design/servers-mock.html`.
 */
@Component({
  selector: 'hmx-servers-panel',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ServerDialogComponent, ServerStateComponent],
  template: `
    @if (svc.servers().length) {
      <div class="hmx-set-group">
        @for (s of svc.servers(); track s.id) {
          <div class="hmx-set-line" [attr.data-server]="s.id">
            <button type="button" class="hmx-set-open" [attr.aria-label]="s.name + ' settings'" [attr.aria-describedby]="'server-st-' + s.id" (click)="open.emit(s.id)"></button>
            <svg class="mark" width="16" height="16" viewBox="0 0 16 16" aria-hidden="true"><path [attr.d]="icon" fill="currentColor" fill-rule="evenodd"/></svg>
            <div class="hmx-set-text">
              <div class="name">{{ s.name }}</div>
              <hmx-server-state [id]="'server-st-' + s.id" [state]="s.state" [reason]="true" />
            </div>
            @if (s.state.kind === 'signIn') {
              <button type="button" class="hmx-gbtn act" [attr.aria-label]="'Sign in to ' + s.name" (click)="signIn.emit(s.id)">Sign in</button>
            } @else if (s.state.kind === 'offline') {
              <button type="button" class="hmx-gbtn act" [attr.aria-label]="'Try again ' + s.name" (click)="retry(s.id, $event)">Try again</button>
            } @else {
              <svg class="hmx-set-chev" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 4l4 4-4 4"/></svg>
            }
          </div>
        }
      </div>
      @if (error(); as e) { <p class="hmx-set-note err" role="alert">{{ e }}</p> }
    } @else {
      <p class="empty">hmux keeps an SSH connection to each server open, so a terminal there opens at the prompt. Nothing is installed on the server.</p>
    }
    <h3 class="hmx-set-head">Available</h3>
    <div class="hmx-set-group">
      @for (h of available(); track $index) {
        <div class="hmx-set-line">
          <svg class="mark" width="16" height="16" viewBox="0 0 16 16" aria-hidden="true"><path [attr.d]="icon" fill="currentColor" fill-rule="evenodd"/></svg>
          <div class="hmx-set-text"><div class="name">{{ h.name }}</div><div class="hmx-set-st">{{ h.from }}</div></div>
          <button type="button" class="hmx-gbtn" [attr.data-host]="h.address" [attr.aria-label]="'Add ' + h.name" (click)="adding.set(h)">Add</button>
        </div>
      }
      <div class="hmx-set-line">
        <svg class="mark" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" aria-hidden="true"><path d="M8 3v10M3 8h10"/></svg>
        <div class="hmx-set-text"><div class="name">Another server</div><div class="hmx-set-st">Any machine you can reach with SSH</div></div>
        <button type="button" class="hmx-gbtn" data-host="" aria-label="Add another server" (click)="adding.set({ name: '', address: '' })">Add</button>
      </div>
    </div>
    @if (adding(); as a) {
      <hmx-server-dialog [startName]="a.name" [startAddress]="a.address" (closed)="added($event)" />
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
export class ServersPanelComponent implements OnInit {
  /** Show a server's page. */
  readonly open = output<string>();
  /** Open its terminal, where ssh asks. */
  readonly signIn = output<string>();

  protected readonly svc = inject(ServersService);
  private readonly remotes = inject(RemotesService);
  protected readonly icon = TERMINAL_ICON;
  /** What is not saved yet. A host that is a remote too is offered once, with the remote's name and user. */
  protected readonly available = computed(() => {
    const seen = new Set(this.svc.servers().map((s) => s.host));
    const remotes = this.remotes.remotes().filter((r) => !seen.has(r.sshHost) && seen.add(r.sshHost));
    const hosts = this.svc.available().filter((h) => !seen.has(h));
    return [
      ...remotes.map((r) => ({ name: r.name, address: r.sshUser ? `${r.sshUser}@${r.sshHost}` : r.sshHost, from: 'From your remotes' })),
      ...hosts.map((h) => ({ name: h, address: h, from: 'From your SSH config' })),
    ];
  });
  protected readonly adding = signal<{ name: string; address: string } | null>(null);
  protected readonly error = signal('');
  private readonly injector = inject(Injector);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef);

  ngOnInit(): void {
    this.svc.init();
    // The ssh config may have been edited.
    void this.svc.refresh();
  }

  /** The dialog gives focus back to the Add button; a host that was added has none any more: to the new server's row. */
  protected added(id: string | null): void {
    this.adding.set(null);
    if (!id) return;
    afterNextRender(
      () => {
        if (document.activeElement && document.activeElement !== document.body) return;
        const rows = Array.from(this.el.nativeElement.querySelectorAll<HTMLElement>('[data-server]'));
        rows.find((r) => r.dataset['server'] === id)?.querySelector<HTMLElement>('.hmx-set-open')?.focus({ preventScroll: true });
      },
      { injector: this.injector },
    );
  }

  protected async retry(id: string, e: MouseEvent): Promise<void> {
    // The button goes away: keep a keyboard user on the row. (A mouse press would leave a ring.)
    if (e.detail === 0) (e.currentTarget as Element).closest('[data-server]')?.querySelector<HTMLElement>('.hmx-set-open')?.focus();
    this.error.set('');
    try {
      await this.svc.tryAgain(id);
    } catch (err) {
      this.error.set(err instanceof Error ? err.message : String(err));
    }
  }
}
