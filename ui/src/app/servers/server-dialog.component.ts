import { ChangeDetectionStrategy, Component, ElementRef, OnDestroy, OnInit, afterNextRender, inject, input, output, signal } from '@angular/core';
import type { ServerDto, ServerInput } from '../api.service';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import { serverAddress } from './server-state.component';
import { ServersService } from './servers.service';

const FOCUSABLE = 'button:not([disabled]), input:not([disabled])';

/** "The open shell on web-1 ends. Its tab stays." */
export function shellsEnd(n: number, name: string): string {
  return n === 1 ? `The open shell on ${name} ends. Its tab stays.` : `${n} open shells on ${name} end. Their tabs stay.`;
}

/** Add or edit a saved server: name, address and where its shells start. */
@Component({
  selector: 'hmx-server-dialog',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ConfirmDialogComponent],
  host: { class: 'hmx-modal-backdrop', '(click)': 'onBackdrop($event)', '(keydown)': 'onKey($event)' },
  template: `
    <form class="hmx-modal dlg" role="dialog" aria-modal="true" aria-labelledby="hmx-sd-title" (submit)="$event.preventDefault(); submit()">
      <h2 id="hmx-sd-title">{{ server() ? 'Edit ' + server()!.name : 'Add server' }}</h2>
      <label>
        <span>Name</span>
        <input data-field="name" autocomplete="off" spellcheck="false" [placeholder]="hostOf(address())" [value]="name()" [disabled]="busy()" (input)="name.set($any($event.target).value)" />
      </label>
      <label>
        <span>Address</span>
        <input data-field="address" class="mono" autocomplete="off" spellcheck="false" autocapitalize="off" placeholder="user@host or an ssh alias" [value]="address()" [disabled]="busy()"
          [attr.aria-invalid]="error() ? true : null" aria-describedby="hmx-sd-error" (input)="address.set($any($event.target).value)" />
        <span id="hmx-sd-error" class="err" role="alert">{{ error() }}</span>
      </label>
      <label>
        <span>Start in <i>(optional)</i></span>
        <input data-field="folder" class="mono" autocomplete="off" spellcheck="false" autocapitalize="off" placeholder="Home folder" [value]="folder()" [disabled]="busy()" (input)="folder.set($any($event.target).value)" />
      </label>
      <p>Keys, ports and jump hosts come from your SSH config.</p>
      <p>While connected, programs on this Mac, agents included, can open a shell there without a password.</p>
      <div class="acts">
        <button type="button" class="hmx-gbtn" [disabled]="busy()" (click)="closed.emit(null)">Cancel</button>
        <button type="submit" class="hmx-gbtn primary" [disabled]="busy() || !address().trim()">{{ server() ? 'Save' : 'Add' }}</button>
      </div>
    </form>
    @if (asking(); as n) {
      <hmx-confirm-dialog title="Change the address?" [body]="ends(n, server()!.name)" confirmLabel="Change address" [danger]="true" (confirmed)="asking.set(0); save()" (cancelled)="asking.set(0)" />
    }
  `,
  styles: `
    :host { z-index: 110; }
    .dlg { display: flex; flex-direction: column; gap: 12px; width: min(420px, 100%); height: auto; max-height: 100%; padding: 18px 20px; overflow: auto; background: var(--pop-bg); }
    h2 { margin: 0; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    label { display: flex; flex-direction: column; gap: 5px; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); }
    i { font-style: normal; color: var(--text-3); }
    input {
      box-sizing: border-box; width: 100%; padding: 7px 9px; border: 1px solid var(--field-border); border-radius: 6px; outline: none;
      background: var(--input-bg); color: var(--text); font: inherit; font-size: calc(12.5px * var(--text-scale, 1));
    }
    input.mono { font-family: var(--font-mono); font-size: calc(12px * var(--text-scale, 1)); }
    input::placeholder { color: var(--text-3); }
    input:focus { border-color: var(--focus-border); box-shadow: 0 0 0 3px var(--focus-ring); }
    input:disabled { color: var(--text-2); }
    .err { color: var(--danger); overflow-wrap: anywhere; }
    .err:empty { display: none; }
    p { margin: 0; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); line-height: 1.45; }
    .acts { display: flex; justify-content: flex-end; gap: 8px; margin-top: 4px; }
  `,
})
export class ServerDialogComponent implements OnInit, OnDestroy {
  /** The server to edit; none to add one. */
  readonly server = input<ServerDto | null>(null);
  /** What a new one starts from: a remote or an ssh config host. */
  readonly startName = input('');
  readonly startAddress = input('');
  /** The field that has the keyboard first. */
  readonly first = input<'name' | 'address' | 'folder'>('name');
  /** The server saved; null when none was. */
  readonly closed = output<string | null>();

  private readonly svc = inject(ServersService);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly opener = document.activeElement as HTMLElement | null;

  protected readonly name = signal('');
  protected readonly address = signal('');
  protected readonly folder = signal('');
  protected readonly error = signal('');
  protected readonly busy = signal(false);
  /** Open shells another address would end, while asking about them. */
  protected readonly asking = signal(0);
  protected readonly ends = shellsEnd;

  constructor() {
    afterNextRender(() => this.el.nativeElement.querySelector<HTMLInputElement>(`[data-field="${this.first()}"]`)?.focus({ preventScroll: true }));
  }

  ngOnInit(): void {
    const s = this.server();
    this.name.set(s?.name ?? this.startName());
    this.address.set(s ? serverAddress(s) : this.startAddress());
    this.folder.set(s?.folder ?? '');
  }

  ngOnDestroy(): void {
    if (this.opener?.isConnected) this.opener.focus({ preventScroll: true });
  }

  /** What a server without a name is called. */
  protected hostOf(address: string): string {
    return address.trim().split('@').at(-1) || 'web-1';
  }

  protected async submit(): Promise<void> {
    if (this.busy() || !this.address().trim()) return;
    const s = this.server();
    if (s && this.address().trim() !== serverAddress(s)) {
      this.busy.set(true);
      // Tabs may have opened or closed since.
      await this.svc.refresh();
      this.busy.set(false);
      const open = this.svc.byId(s.id)?.openTabs ?? 0;
      if (open) return this.asking.set(open);
    }
    await this.save();
  }

  protected async save(): Promise<void> {
    const s = this.server();
    const folder = this.folder().trim();
    const now = s && this.svc.byId(s.id);
    const input: ServerInput = {
      name: this.name().trim() || this.hostOf(this.address()),
      address: this.address().trim(),
      ...(folder ? { folder } : {}),
      stayConnected: now?.stayConnected ?? s?.stayConnected ?? 'always',
    };
    this.busy.set(true);
    this.error.set('');
    try {
      let id = s?.id;
      if (id) await this.svc.edit(id, input);
      else id = await this.svc.add(input);
      this.closed.emit(id);
    } catch (e) {
      this.error.set(e instanceof Error ? e.message : String(e));
      this.busy.set(false);
    }
  }

  protected onBackdrop(e: MouseEvent): void {
    if (e.target === this.el.nativeElement && !this.busy()) this.closed.emit(null);
  }

  protected onKey(e: KeyboardEvent): void {
    // The question on top has the keyboard.
    if (this.asking()) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      if (!this.busy()) this.closed.emit(null);
      return;
    }
    if (e.key !== 'Tab') return;
    const items = Array.from(this.el.nativeElement.querySelectorAll<HTMLElement>(FOCUSABLE));
    const [from, to] = e.shiftKey ? [items[0], items.at(-1)] : [items.at(-1), items[0]];
    if (document.activeElement !== from) return;
    e.preventDefault();
    to?.focus();
  }
}
