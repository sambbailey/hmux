import { ChangeDetectionStrategy, Component, computed, inject, input, output, signal } from '@angular/core';
import type { ServerDto, StayConnected } from '../api.service';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import { TERMINAL_ICON } from '../terminal-icon';
import { ServerDialogComponent } from './server-dialog.component';
import { ServerStateComponent, serverAddress } from './server-state.component';
import { ServersService } from './servers.service';

const STAY: { id: StayConnected; label: string; note: string }[] = [
  { id: 'always', label: 'Always', note: 'Connects when hmux starts, and again after sleep.' },
  { id: 'afterFirstUse', label: 'After first use', note: 'Connects when you open the first shell there, then stays connected.' },
];

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** A saved server's own page: its state, address, when it connects, where shells start, Remove. */
@Component({
  selector: 'hmx-server-page',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ConfirmDialogComponent, ServerDialogComponent, ServerStateComponent],
  template: `
    <button type="button" class="hmx-back" (click)="back.emit()">
      <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M10 4L6 8l4 4"/></svg>Servers
    </button>
    @if (server(); as s) {
      <div class="head">
        <svg class="mark" width="20" height="20" viewBox="0 0 16 16" aria-hidden="true"><path [attr.d]="icon" fill="currentColor" fill-rule="evenodd"/></svg>
        <h2>{{ s.name }}</h2>
        <hmx-server-state [state]="s.state" />
        @if (s.state.kind === 'signIn') {
          <button type="button" class="hmx-gbtn" (click)="signIn.emit(s.id)">Sign in</button>
        } @else if (s.state.kind === 'offline' || s.state.kind === 'hostKeyChanged') {
          <button type="button" class="hmx-gbtn" (click)="run(svc.tryAgain(s.id))">Try again</button>
        }
      </div>
      @if (message(); as m) { <p class="why mono">{{ m }}</p> }
      <div class="hmx-set-group">
        <div class="hmx-set-row">
          <div class="hmx-set-text"><div>Address</div><div class="hmx-set-note mono">{{ address(s) }}</div></div>
          <button type="button" class="hmx-gbtn" aria-label="Edit address" (click)="editing.set('address')">Edit</button>
        </div>
        <div class="hmx-set-row">
          <div class="hmx-set-text"><div id="hmx-sp-stay">Stay connected</div><div class="hmx-set-note">{{ stayNote() }}</div></div>
          <div class="hmx-seg" role="group" aria-labelledby="hmx-sp-stay">
            @for (o of stay; track o.id) {
              <button type="button" [attr.aria-pressed]="s.stayConnected === o.id" [disabled]="busy()" (click)="setStay(s, o.id)">{{ o.label }}</button>
            }
          </div>
        </div>
        <div class="hmx-set-row">
          <div class="hmx-set-text"><div>Start in</div><div class="hmx-set-note" [class.mono]="s.folder">{{ s.folder || 'Home folder' }}</div></div>
          <button type="button" class="hmx-gbtn" aria-label="Edit start folder" (click)="editing.set('folder')">Edit</button>
        </div>
      </div>
      <div class="hmx-set-group">
        <div class="hmx-set-row">
          <div class="hmx-set-text"><div>Remove {{ s.name }}</div><div class="hmx-set-note">Closes its shells. Your SSH config stays as it is.</div></div>
          <button type="button" class="hmx-gbtn danger" [disabled]="busy()" (click)="ask()">Remove…</button>
        </div>
      </div>
      @if (error(); as e) { <p class="hmx-set-note err" role="alert">{{ e }}</p> }
      @if (editing(); as field) {
        <hmx-server-dialog [server]="s" [first]="field" (closed)="editing.set(null)" />
      }
      @if (asking()) {
        <hmx-confirm-dialog [title]="'Remove ' + s.name + '?'" [body]="removeBody(s)" confirmLabel="Remove" [danger]="true" (confirmed)="remove(s)" (cancelled)="asking.set(false)" />
      }
    }
  `,
  styles: `
    :host { display: block; }
    .head { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 12px; min-height: 28px; margin-bottom: 16px; padding-left: 2px; }
    h2 { flex: 1 1 0; min-width: 0; margin: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .mark { flex: none; color: var(--icon-dim); }
    hmx-server-state { margin: 0; }
    .why { margin: -8px 0 16px 2px; white-space: pre-wrap; overflow-wrap: anywhere; color: var(--text-2); font-size: calc(11.5px * var(--text-scale, 1)); line-height: 1.5; user-select: text; -webkit-user-select: text; }
    .hmx-set-row > :is(.hmx-gbtn, .hmx-seg) { flex: none; }
    @media (max-width: 760px) { .hmx-set-row { flex-wrap: wrap; } }
  `,
})
export class ServerPageComponent {
  readonly id = input.required<string>();
  /** To the list; also once the server is removed. */
  readonly back = output<void>();
  /** Open its terminal, where ssh asks. */
  readonly signIn = output<string>();

  protected readonly svc = inject(ServersService);
  protected readonly icon = TERMINAL_ICON;
  protected readonly address = serverAddress;
  protected readonly stay = STAY;
  protected readonly server = computed(() => this.svc.byId(this.id()));
  protected readonly stayNote = computed(() => STAY.find((o) => o.id === this.server()?.stayConnected)?.note);
  /** All that ssh said. */
  protected readonly message = computed(() => {
    const s = this.server()?.state;
    return s && 'message' in s ? s.message.trim() : '';
  });
  protected readonly editing = signal<'address' | 'folder' | null>(null);
  protected readonly asking = signal(false);
  protected readonly busy = signal(false);
  protected readonly error = signal('');

  /** Whether `work` went well; if not, the page says why. */
  protected async run(work: Promise<void>): Promise<boolean> {
    this.error.set('');
    this.busy.set(true);
    try {
      await work;
      return true;
    } catch (e) {
      this.error.set(errText(e));
      return false;
    } finally {
      this.busy.set(false);
    }
  }

  protected setStay(s: ServerDto, stayConnected: StayConnected): void {
    if (s.stayConnected === stayConnected) return;
    void this.run(this.svc.edit(s.id, { name: s.name, address: serverAddress(s), folder: s.folder, stayConnected }));
  }

  /** Asks with the number of shells open now. */
  protected async ask(): Promise<void> {
    await this.svc.refresh();
    this.asking.set(true);
  }

  protected removeBody(s: ServerDto): string {
    const shells = s.openTabs === 1 ? 'Closes its open shell. ' : s.openTabs ? `Closes its ${s.openTabs} open shells. ` : '';
    return `${shells}Your SSH config stays as it is.`;
  }

  protected async remove(s: ServerDto): Promise<void> {
    this.asking.set(false);
    if (await this.run(this.svc.remove(s.id))) this.back.emit();
  }
}
