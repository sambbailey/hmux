import { ChangeDetectionStrategy, Component, inject, signal } from '@angular/core';
import { RemoteDto, RemoteInput, RemotesService } from './remotes.service';

interface Form {
  /** The remote being edited; none when adding. */
  id: string | null;
  name: string;
  sshHost: string;
  sshUser: string;
  daemonPort: string;
  token: string;
}

const LABEL = { connected: 'Connected', reconnecting: 'Reconnecting', offline: 'Offline' } as const;

/**
 * Settings → Remotes: servers running `hmux-daemon`, reached through an SSH
 * tunnel. Tokens are sent to the keychain and never shown again.
 */
@Component({
  selector: 'hmx-remotes-panel',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <h2>Remotes</h2>
    <div class="group">
      @for (r of svc.remotes(); track r.id) {
        <div class="row">
          <div class="text">
            <div class="rname">{{ r.name }}</div>
            <div class="raddr mono">{{ addr(r) }}</div>
            @if (svc.status()[r.id]?.error; as err) {
              <div class="rerr">{{ err }}</div>
            }
            @if (tests()[r.id]; as t) {
              <div class="rtest" [class.bad]="t !== 'ok'">{{ t === 'ok' ? 'Works: the daemon answered.' : t }}</div>
            }
          </div>
          <span class="chip" [attr.data-state]="state(r.id)"><span class="dot"></span>{{ label(r.id) }}</span>
          @if (confirming() === r.id) {
            <button type="button" class="btn danger" (click)="remove(r)">Yes, remove</button>
            <button type="button" class="btn" (click)="confirming.set(null)">Keep</button>
          } @else {
            <button type="button" class="btn" (click)="test(r)">Test</button>
            <button type="button" class="btn" (click)="edit(r)">Edit</button>
            <button type="button" class="btn" (click)="confirming.set(r.id)">Remove</button>
          }
        </div>
      } @empty {
        <p class="empty">
          A remote is a server running <span class="mono">hmux-daemon serve</span>. hmux reaches it through an SSH
          tunnel, using your ssh keys, so nothing is opened to the network.
        </p>
      }
    </div>
    @if (form(); as f) {
      <form class="form group" (submit)="$event.preventDefault(); save()">
        <label>Name <input aria-label="Name" [value]="f.name" (input)="set('name', $any($event.target).value)" /></label>
        <label>SSH host <input aria-label="SSH host" class="mono" placeholder="box.example.com or an ssh config alias" [value]="f.sshHost" (input)="set('sshHost', $any($event.target).value)" /></label>
        <label>SSH user <input aria-label="SSH user" class="mono" placeholder="optional" [value]="f.sshUser" (input)="set('sshUser', $any($event.target).value)" /></label>
        <label>Port <input aria-label="Port" class="mono" inputmode="numeric" [value]="f.daemonPort" (input)="set('daemonPort', $any($event.target).value)" /></label>
        <label>Token <input aria-label="Token" type="password" autocomplete="off" class="mono" [placeholder]="f.id ? 'unchanged' : 'from the daemon\\'s daemon-token file'" [value]="f.token" (input)="set('token', $any($event.target).value)" /></label>
        @if (formError(); as e) {
          <p class="ferr" role="alert">{{ e }}</p>
        }
        <div class="acts">
          <button type="button" class="btn" (click)="form.set(null)">Cancel</button>
          <button type="submit" class="btn" [disabled]="saving()">Save</button>
        </div>
      </form>
    } @else {
      <button type="button" class="btn add" (click)="add()">Add remote</button>
    }
  `,
  styles: `
    :host { display: block; }
    h2 { margin: 0 0 10px 2px; font-size: calc(11px * var(--text-scale, 1)); font-weight: 600; color: var(--text-3); text-transform: uppercase; letter-spacing: 0.06em; }
    .group { background: var(--surface); border: 1px solid var(--hairline); border-radius: 8px; }
    .row { display: flex; align-items: center; gap: 10px; padding: 12px 14px; }
    .row + .row { border-top: 1px solid var(--hairline); }
    .text { flex: 1; min-width: 0; }
    .rname { font-size: calc(13px * var(--text-scale, 1)); color: var(--text); }
    .raddr { font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .rerr, .rtest.bad, .ferr { margin: 4px 0 0; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--danger); }
    .rtest { margin-top: 4px; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    .chip { flex: none; display: inline-flex; align-items: center; gap: 6px; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-2); }
    .dot { width: 6px; height: 6px; border-radius: 50%; background: var(--st-stopped); }
    .chip[data-state='connected'] .dot { background: var(--st-done); }
    .chip[data-state='reconnecting'] .dot { background: var(--st-needs-you); }
    .empty { margin: 0; padding: 14px; color: var(--text-3); font-size: calc(12.5px * var(--text-scale, 1)); line-height: 1.45; }
    .form { display: flex; flex-direction: column; gap: 10px; margin-top: 12px; padding: 14px; }
    label { display: flex; flex-direction: column; gap: 4px; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    input { min-height: 28px; padding: 0 8px; border: 1px solid var(--field-border); border-radius: 6px; background: transparent; color: var(--text); font: inherit; font-size: calc(12.5px * var(--text-scale, 1)); }
    input:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .acts { display: flex; justify-content: flex-end; gap: 8px; }
    .btn { min-height: 28px; padding: 0 12px; border: 1px solid var(--hairline); border-radius: 6px; background: transparent; color: var(--text-2); font-size: calc(12.5px * var(--text-scale, 1)); }
    .btn:hover:not(:disabled) { background: var(--hover); color: var(--text); }
    .btn:disabled { opacity: 0.5; }
    .btn.danger { border-color: color-mix(in srgb, var(--danger) 50%, transparent); color: var(--danger); }
    .btn:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .add { margin-top: 12px; }
  `,
})
export class RemotesPanelComponent {
  protected readonly svc = inject(RemotesService);
  protected readonly form = signal<Form | null>(null);
  protected readonly formError = signal<string | null>(null);
  protected readonly saving = signal(false);
  protected readonly confirming = signal<string | null>(null);
  protected readonly tests = signal<Record<string, string>>({});

  protected addr(r: RemoteDto): string {
    return `${r.sshUser ? r.sshUser + '@' : ''}${r.sshHost} · port ${r.daemonPort}`;
  }

  protected state(id: string): string {
    return this.svc.status()[id]?.state ?? 'reconnecting';
  }

  protected label(id: string): string {
    return LABEL[this.svc.status()[id]?.state ?? 'reconnecting'];
  }

  protected add(): void {
    this.formError.set(null);
    this.form.set({ id: null, name: '', sshHost: '', sshUser: '', daemonPort: '7777', token: '' });
  }

  protected edit(r: RemoteDto): void {
    this.formError.set(null);
    this.form.set({ id: r.id, name: r.name, sshHost: r.sshHost, sshUser: r.sshUser ?? '', daemonPort: String(r.daemonPort), token: '' });
  }

  protected set(k: keyof Form, v: string): void {
    this.form.update((f) => (f ? { ...f, [k]: v } : f));
  }

  protected async save(): Promise<void> {
    const f = this.form();
    if (!f) return;
    const port = Number(f.daemonPort);
    if (!f.name.trim() || !f.sshHost.trim()) return this.formError.set('A remote needs a name and an SSH host.');
    if (!Number.isInteger(port) || port < 1 || port > 65535) return this.formError.set('The port must be 1-65535.');
    if (!f.id && !f.token.trim()) return this.formError.set('Paste the daemon token: it is in the daemon-token file on the server.');
    const input: RemoteInput = {
      name: f.name.trim(),
      sshHost: f.sshHost.trim(),
      ...(f.sshUser.trim() ? { sshUser: f.sshUser.trim() } : {}),
      daemonPort: port,
    };
    this.saving.set(true);
    try {
      if (f.id) await this.svc.update(f.id, input, f.token.trim() || undefined);
      else await this.svc.add(input, f.token.trim());
      this.form.set(null);
    } catch (e) {
      this.formError.set(e instanceof Error ? e.message : String(e));
    } finally {
      this.saving.set(false);
    }
  }

  protected async remove(r: RemoteDto): Promise<void> {
    this.confirming.set(null);
    try {
      await this.svc.remove(r.id);
    } catch (e) {
      this.tests.update((t) => ({ ...t, [r.id]: e instanceof Error ? e.message : String(e) }));
    }
  }

  protected async test(r: RemoteDto): Promise<void> {
    this.tests.update((t) => ({ ...t, [r.id]: 'Testing…' }));
    const err = await this.svc.test(r.id);
    this.tests.update((t) => ({ ...t, [r.id]: err ?? 'ok' }));
  }
}
