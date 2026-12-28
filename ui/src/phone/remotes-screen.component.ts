import { ChangeDetectionStrategy, Component, computed, inject, input, output, resource, signal } from '@angular/core';
import { invoke } from '@tauri-apps/api/core';
import { ConfirmDialogComponent } from '../app/confirm-dialog.component';
import { formatAddress, parseAddress } from '../app/remote-connect-dialog.component';
import { RemoteDto, RemotesService } from '../app/remotes.service';
import { Machine, QuestionsService } from './questions.service';

/** hmux's own server on a Mac. */
const MAC_PORT = 47600;

/** The machines this phone knows, one of them (or a new one) to edit, and the line that lets the phone in. */
@Component({
  selector: 'hmx-ph-remotes',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ConfirmDialogComponent],
  host: { class: 'ph-screen' },
  template: `
    <header class="ph-top back">
      @if (editing() && !remotes.remotes().length) { <span class="ph-ib"></span> } @else {
        <button type="button" class="ph-ib" aria-label="Back" (click)="back()">
          <svg class="ph-ic" viewBox="0 0 20 20" aria-hidden="true"><path d="M12 4l-6 6 6 6" /></svg>
        </button>
      }
      <h1>{{ !editing() ? 'Remotes' : editing()!.id ? 'Edit remote' : 'Add remote' }}</h1>
      @if (editing()) { <span class="ph-ib"></span> } @else {
        <button type="button" class="ph-ib" aria-label="Add remote" (click)="edit(null)">
          <svg class="ph-ic" viewBox="0 0 20 20" aria-hidden="true"><path d="M10 4v12M4 10h12" /></svg>
        </button>
      }
    </header>
    <div class="ph-scroll">
      @if (editing()) {
        <form class="ph-pad" id="remote" (submit)="$event.preventDefault(); save()">
          <label><div class="ph-lbl">Address</div>
            <input class="ph-f" inputmode="email" autocomplete="off" autocorrect="off" autocapitalize="off" spellcheck="false" placeholder="you@10.0.0.2:47600" [value]="address()" (input)="address.set($any($event.target).value)" /></label>
          <label><div class="ph-lbl">Token</div>
            <input class="ph-f" type="password" autocomplete="off" [placeholder]="editing()!.id ? 'Unchanged' : 'Server token'" [value]="token()" (input)="token.set($any($event.target).value)" /></label>
          <label><div class="ph-lbl">Name</div>
            <input class="ph-f" autocomplete="off" placeholder="MacBook" [value]="name()" (input)="name.set($any($event.target).value)" /></label>
        </form>
      } @else {
        @for (m of questions.machines(); track m.id) {
          <button type="button" class="ph-row" (click)="edit(m.id)">
            <span class="ph-dot" [class.ok]="m.up" [class.off]="!m.up" aria-hidden="true"></span>
            <div class="main"><div class="q">{{ m.name }}</div><div class="k">{{ state(m) }}</div></div>
            <svg class="ph-ic" viewBox="0 0 20 20" aria-hidden="true"><path d="M8 5l5 5-5 5" /></svg>
          </button>
        }
      }
      <div class="ph-pad">
        <div class="ph-lbl">This phone's key</div>
        <p class="ph-sub">Add this line to <span class="mono">~/.ssh/authorized_keys</span> on {{ editing() ? 'that machine' : 'each machine' }}. It only lets the phone reach hmux.</p>
        <pre class="ph-pre wrap">{{ line() }}</pre>
        <button type="button" class="ph-b" style="margin-top: 8px" [disabled]="!key.hasValue()" (click)="copy()">{{ copied() ? 'Copied' : 'Copy line' }}</button>
      </div>
    </div>
    @if (editing(); as e) {
      <footer class="ph-foot">
        @if (failed()) { <p class="ph-err" role="alert">{{ failed() }}</p> }
        <button type="submit" form="remote" class="ph-b p" [disabled]="busy() || !address().trim() || (!e.id && !token().trim())">{{ e.id ? 'Save' : 'Add' }}</button>
        @if (e.id) { <button type="button" class="ph-b d" [disabled]="busy()" (click)="removing.set(true)">Remove</button> }
      </footer>
    }
    @if (removing()) {
      <hmx-confirm-dialog [title]="'Remove ' + name() + '?'" body="Its questions no longer show here. Also delete this phone's line from authorized_keys on that machine." confirmLabel="Remove" [danger]="true"
        (confirmed)="remove()" (cancelled)="removing.set(false)" />
    }
  `,
})
export class RemotesScreenComponent {
  protected readonly remotes = inject(RemotesService);
  protected readonly questions = inject(QuestionsService);
  /** Open on the form: nothing is set up yet. */
  readonly first = input(false);
  readonly done = output<void>();

  protected readonly editing = signal<{ id: string | null } | null>(null);
  protected readonly address = signal('');
  protected readonly token = signal('');
  protected readonly name = signal('');
  protected readonly busy = signal(false);
  protected readonly failed = signal('');
  protected readonly removing = signal(false);
  protected readonly copied = signal(false);

  protected readonly key = resource({ loader: () => invoke<string>('phone_key') });
  protected readonly line = computed(() => {
    const port = (this.editing() && parseAddress(this.address())?.port) || MAC_PORT;
    return this.key.hasValue() ? `restrict,port-forwarding,permitopen="127.0.0.1:${port}" ${this.key.value()}` : '';
  });

  ngOnInit(): void {
    if (this.first()) this.edit(null);
  }

  protected state(m: Machine): string {
    return m.trouble ?? (m.up ? 'Connected' : 'Connecting…');
  }

  protected edit(id: string | null): void {
    const r: RemoteDto | undefined = this.remotes.remotes().find((x) => x.id === id);
    this.address.set(r ? formatAddress(r) : '');
    this.name.set(r?.name ?? '');
    this.token.set('');
    this.failed.set('');
    this.copied.set(false);
    this.editing.set({ id: r?.id ?? null });
  }

  protected back(): void {
    if (this.editing()) this.editing.set(null);
    else this.done.emit();
  }

  protected async save(): Promise<void> {
    const e = this.editing();
    const a = parseAddress(this.address());
    if (!e || this.busy()) return;
    if (!a?.user) {
      this.failed.set('Write it as user@address:port.');
      return;
    }
    const input = { name: this.name().trim() || a.host, sshHost: a.host, sshUser: a.user, daemonPort: a.port };
    const token = this.token().trim();
    await this.run(async () => {
      if (e.id) await this.remotes.update(e.id, input, token || undefined);
      else await this.remotes.add(input, token);
      this.editing.set(null);
    });
  }

  protected async remove(): Promise<void> {
    const id = this.editing()?.id;
    this.removing.set(false);
    if (!id) return;
    await this.run(async () => {
      await this.remotes.remove(id);
      if (this.remotes.remotes().length) this.editing.set(null);
      else this.edit(null);
    });
  }

  private async run(f: () => Promise<void>): Promise<void> {
    this.busy.set(true);
    this.failed.set('');
    try {
      await f();
    } catch (e) {
      this.failed.set(String(e));
    }
    this.busy.set(false);
  }

  protected async copy(): Promise<void> {
    await navigator.clipboard.writeText(this.line());
    this.copied.set(true);
  }
}
