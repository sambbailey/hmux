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
    @if (svc.remotes().length) {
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
                <div class="rtest" [class.bad]="t !== 'ok' && t !== 'Testing…'">{{ t === 'ok' ? 'Works: the daemon answered.' : t }}</div>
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
        }
      </div>
    } @else if (!form()) {
      <p class="empty">
        A remote is a server running <span class="mono">hmux-daemon serve</span>. hmux reaches it through an SSH
        tunnel, using your ssh keys, so nothing is opened to the network.
      </p>
    }
    @if (form(); as f) {
      <h3 class="sub">{{ f.id ? 'Edit remote' : 'New remote' }}</h3>
      <form class="group" (submit)="$event.preventDefault(); save()">
        <div class="frow">
          <label for="r-name">Name<span class="note">Shown in the sidebar.</span></label>
          <input id="r-name" aria-label="Name" autocomplete="off" placeholder="Build box" [value]="f.name" (input)="set('name', $any($event.target).value)" />
        </div>
        <div class="frow">
          <label for="r-host">SSH host<span class="note">Hostname or an ssh config alias.</span></label>
          <input id="r-host" aria-label="SSH host" class="mono" spellcheck="false" autocomplete="off" placeholder="box.example.com" [value]="f.sshHost" (input)="set('sshHost', $any($event.target).value)" />
        </div>
        <div class="frow">
          <label for="r-user">SSH user<span class="note">Optional.</span></label>
          <input id="r-user" aria-label="SSH user" class="mono" spellcheck="false" autocomplete="off" placeholder="same as your ssh config" [value]="f.sshUser" (input)="set('sshUser', $any($event.target).value)" />
        </div>
        <div class="frow">
          <label for="r-port">Port<span class="note">Where the daemon listens.</span></label>
          <input id="r-port" aria-label="Port" class="mono short" inputmode="numeric" [value]="f.daemonPort" (input)="set('daemonPort', $any($event.target).value)" />
        </div>
        <div class="frow">
          <label for="r-token">Token<span class="note">In the daemon-token file on the server. Kept in your Keychain.</span></label>
          <input id="r-token" aria-label="Token" type="password" autocomplete="off" class="mono" [placeholder]="f.id ? 'unchanged' : 'paste the token'" [value]="f.token" (input)="set('token', $any($event.target).value)" />
        </div>
        @if (formError(); as e) {
          <p class="ferr" role="alert">{{ e }}</p>
        }
        <div class="acts">
          <button type="button" class="btn" (click)="form.set(null)">Cancel</button>
          <button type="submit" class="btn primary" [disabled]="saving()">Save</button>
        </div>
      </form>
    } @else {
      <button type="button" class="btn add" (click)="add()">Add remote</button>
    }
  `,
  styles: `
    :host { display: block; }
    h2 { margin: 0 0 10px 2px; font-size: calc(11px * var(--text-scale, 1)); font-weight: 600; color: var(--text-3); text-transform: uppercase; letter-spacing: 0.06em; }
    h3.sub { margin: 16px 0 8px 2px; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .group { background: var(--surface); border: 1px solid var(--hairline); border-radius: 8px; }
    .row { display: flex; align-items: center; gap: 10px; min-height: 40px; box-sizing: border-box; padding: 10px 12px; }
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
    .empty { margin: 0 0 12px 2px; max-width: 56ch; color: var(--text-3); font-size: calc(12.5px * var(--text-scale, 1)); line-height: 1.45; }
    .frow { display: flex; align-items: center; justify-content: space-between; gap: 16px; min-height: 40px; box-sizing: border-box; padding: 10px 12px; }
    .frow + .frow { border-top: 1px solid var(--hairline); }
    label { display: flex; flex-direction: column; gap: 2px; flex: none; width: 210px; font-size: calc(13px * var(--text-scale, 1)); color: var(--text); }
    .note { font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    input { flex: 1; min-width: 0; max-width: 320px; box-sizing: border-box; padding: 6px 8px; border: 1px solid var(--field-border); border-radius: 6px; background: var(--input-bg); color: var(--text); font: inherit; font-size: calc(12.5px * var(--text-scale, 1)); outline: none; transition: border-color 120ms var(--ease), box-shadow 120ms var(--ease); }
    input.mono { font-size: calc(12px * var(--text-scale, 1)); }
    input.short { flex: none; width: 88px; }
    input::placeholder { color: var(--text-3); opacity: 0.8; }
    input:focus { border-color: var(--focus-border); box-shadow: 0 0 0 3px var(--focus-ring); }
    .ferr { padding: 0 12px; margin: 0 0 4px; }
    .acts { display: flex; justify-content: flex-end; gap: 8px; padding: 10px 12px; border-top: 1px solid var(--hairline); }
    .btn { flex: none; min-height: 28px; padding: 0 12px; border: 1px solid var(--field-border); border-radius: 6px; background: transparent; color: var(--text-2); font-size: calc(12.5px * var(--text-scale, 1)); transition: background-color 120ms var(--ease); }
    .btn:hover:not(:disabled) { background: var(--hover); color: var(--text); }
    .btn.primary { background: var(--selected); color: var(--text); }
    .btn.primary:hover:not(:disabled) { background: var(--button-hover); }
    .btn:disabled { opacity: 0.5; }
    .btn.danger { border-color: color-mix(in srgb, var(--danger) 50%, transparent); color: var(--danger); }
    .btn:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .add { margin-top: 12px; }
    @media (prefers-reduced-motion: reduce) { input, .btn { transition: none; } }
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
