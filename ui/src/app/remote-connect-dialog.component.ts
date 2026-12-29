import { ChangeDetectionStrategy, Component, ElementRef, OnDestroy, OnInit, afterNextRender, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { RemoteDto, RemoteInput, RemotesService } from './remotes.service';
import { RunClaudeOnComponent, runClaudeNote, updateHmuxNote } from './run-claude-on.component';

export const DEFAULT_PORT = 7777;

export interface Address {
  user?: string;
  host: string;
  port: number;
}

/** `user@host:port`, `host:port`, `host` or an ssh alias; null when it is none of those. */
export function parseAddress(text: string): Address | null {
  const m = /^(?:([^@\s:]+)@)?([^@\s:]+)(?::(\d{1,5}))?$/.exec(text.trim());
  if (!m) return null;
  const port = m[3] ? Number(m[3]) : DEFAULT_PORT;
  if (port < 1 || port > 65535) return null;
  return { ...(m[1] ? { user: m[1] } : {}), host: m[2], port };
}

export function formatAddress(r: Pick<RemoteDto, 'sshUser' | 'sshHost' | 'daemonPort'>): string {
  return `${r.sshUser ? r.sshUser + '@' : ''}${r.sshHost}${r.daemonPort === DEFAULT_PORT ? '' : ':' + r.daemonPort}`;
}

type StepState = 'wait' | 'run' | 'ok' | 'bad';
interface Step {
  label: string;
  state: StepState;
  note?: string;
}

const FOCUSABLE = 'button:not([disabled]):not([tabindex="-1"]), input:not([disabled])';

/**
 * Add or edit a remote. One address field, a token, an optional name; Connect
 * saves, then checks the tunnel and the daemon in place. A new remote that
 * never connected is forgotten again on Cancel.
 */
@Component({
  selector: 'hmx-remote-connect-dialog',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [RunClaudeOnComponent],
  host: { class: 'hmx-modal-backdrop', '(click)': 'onBackdrop($event)', '(keydown)': 'onKey($event)' },
  template: `
    <form class="hmx-modal dlg" role="dialog" aria-modal="true" aria-labelledby="rcd-title" (submit)="$event.preventDefault(); primary()">
      <div class="head">
        <h2 id="rcd-title">{{ record() ? 'Edit ' + record()!.name : 'Add a remote' }}</h2>
        <p class="lede">A machine running <span class="mono">hmux-daemon</span>, reached over SSH with your own keys. Nothing is opened to the network.</p>
      </div>
      <div class="fields">
        <label class="f">
          <span class="lbl">Address</span>
          <input aria-label="Address" class="mono" spellcheck="false" autocomplete="off" placeholder="user@host or an ssh alias" [value]="address()" [disabled]="busy()" (input)="address.set($any($event.target).value)" />
          <span class="hint">
            @if (parsed(); as p) {
              @if (p.user) { user <span class="mono">{{ p.user }}</span> · }
              host <span class="mono">{{ p.host }}</span> · port <span class="mono">{{ p.port }}</span>
            } @else if (address().trim()) {
              <span class="bad">Use user&#64;host, host:port or an ssh alias.</span>
            } @else {
              Port {{ defaultPort }} unless you add <span class="mono">:port</span>.
            }
          </span>
        </label>
        <label class="f">
          <span class="lbl">Token</span>
          <input aria-label="Token" type="password" class="mono" autocomplete="off" [placeholder]="remote() || created() ? 'unchanged' : 'paste the token'" [value]="token()" [disabled]="busy()" (input)="token.set($any($event.target).value)" />
          <span class="hint">In the <span class="mono">daemon-token</span> file on {{ parsed()?.host ?? 'the remote' }}. Kept in your Keychain.</span>
        </label>
        <label class="f">
          <span class="lbl">Name <span class="opt">optional</span></span>
          <input aria-label="Name" autocomplete="off" [placeholder]="parsed()?.host ?? 'Build box'" [value]="name()" [disabled]="busy()" (input)="name.set($any($event.target).value)" />
        </label>
        <div class="f">
          <span class="lbl">Run Claude on</span>
          <hmx-run-claude-on class="wide" [here]="here()" [name]="machine() || 'The remote'" [disabled]="busy() || unsupported()" (changed)="picked.set($event)" />
          <span class="hint">{{ unsupported() ? updateNote(record()?.name ?? machine()) : note(here(), machine() || 'the remote') }}</span>
        </div>
        @if (steps().length) {
          <ol class="checks" aria-live="polite">
            @for (s of steps(); track s.label) {
              <li [attr.data-state]="s.state">
                <span class="mark" aria-hidden="true">
                  @switch (s.state) {
                    @case ('ok') { <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m3.5 8.5 3 3 6-7"/></svg> }
                    @case ('bad') { <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="m4.5 4.5 7 7m0-7-7 7"/></svg> }
                    @default { <span class="dot"></span> }
                  }
                </span>
                <span class="sl">{{ s.label }}</span>
                @if (s.note) { <span class="sn mono">{{ s.note }}</span> }
              </li>
            }
          </ol>
        }
        @if (error(); as e) {
          <p class="err" role="alert">{{ e }}</p>
        }
      </div>
      <div class="acts">
        <button type="button" class="btn ghost" (click)="cancel()">{{ done() ? 'Close' : 'Cancel' }}</button>
        <button type="submit" class="btn pri" [disabled]="busy()">{{ primaryLabel() }}</button>
      </div>
    </form>
  `,
  styles: `
    :host { z-index: 110; }
    .dlg { width: min(420px, 100%); height: auto; max-height: 100%; overflow: auto; background: var(--pop-bg); }
    .head { padding: 18px 20px 4px; }
    h2 { margin: 0; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .lede { margin: 4px 0 0; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); line-height: 1.45; }
    .fields { display: flex; flex-direction: column; gap: 14px; padding: 14px 20px 16px; }
    .f { display: flex; flex-direction: column; gap: 5px; }
    .lbl { font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); }
    .opt, .hint { color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .hint { line-height: 1.4; }
    .bad, .err { color: var(--danger); }
    input { box-sizing: border-box; width: 100%; padding: 7px 9px; border: 1px solid var(--field-border); border-radius: 6px; background: var(--input-bg); color: var(--text); font: inherit; font-size: calc(12.5px * var(--text-scale, 1)); outline: none; transition: border-color 120ms var(--ease), box-shadow 120ms var(--ease); }
    input.mono { font-family: var(--font-mono); font-size: calc(12px * var(--text-scale, 1)); }
    input::placeholder { color: var(--text-3); opacity: 0.8; }
    input:focus { border-color: var(--focus-border); box-shadow: 0 0 0 3px var(--focus-ring); }
    input:disabled { color: var(--text-2); }
    .checks { margin: 0; padding: 10px 12px; list-style: none; display: flex; flex-direction: column; gap: 7px; background: var(--surface); border: 1px solid var(--hairline); border-radius: 8px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text); }
    .checks li { display: flex; align-items: center; gap: 8px; }
    .checks li[data-state='wait'] { color: var(--text-3); }
    .mark { flex: none; width: 14px; display: grid; place-items: center; }
    [data-state='ok'] .mark { color: var(--st-done); }
    [data-state='bad'] .mark { color: var(--danger); }
    .dot { width: 6px; height: 6px; border-radius: 50%; background: var(--field-border); }
    [data-state='run'] .dot { background: var(--st-needs-you); animation: rcd-pulse 1.2s ease-in-out infinite; }
    .sl { flex: 1; }
    .sn { color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .err { margin: 0; font-size: calc(11.5px * var(--text-scale, 1)); overflow-wrap: anywhere; }
    .acts { display: flex; justify-content: flex-end; gap: 8px; padding: 12px 20px; border-top: 1px solid var(--hairline); }
    .btn { min-height: 28px; padding: 0 14px; border: 1px solid var(--field-border); border-radius: 6px; background: transparent; color: var(--text-2); font: inherit; font-size: calc(12.5px * var(--text-scale, 1)); }
    .btn.ghost { border-color: transparent; }
    .btn:hover:not(:disabled) { background: var(--hover); color: var(--text); }
    .btn.pri { border-color: var(--text); background: var(--text); color: var(--pane-bg); font-weight: 500; }
    .btn.pri:hover:not(:disabled) { background: var(--text); color: var(--pane-bg); opacity: 0.88; }
    .btn:disabled { opacity: 0.6; }
    .btn:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    @keyframes rcd-pulse { 50% { opacity: 0.35; } }
    @media (prefers-reduced-motion: reduce) { input { transition: none; } [data-state='run'] .dot { animation: none; } }
  `,
})
export class RemoteConnectDialogComponent implements OnInit, OnDestroy {
  /** The remote to edit; none to add one. */
  readonly remote = input<RemoteDto | null>(null);
  /** The ssh config host a new one starts from. */
  readonly host = input('');
  /** The remote edited or added; null when none was. */
  readonly closed = output<string | null>();

  private readonly svc = inject(RemotesService);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly opener = document.activeElement as HTMLElement | null;

  protected readonly defaultPort = DEFAULT_PORT;
  protected readonly address = signal('');
  protected readonly token = signal('');
  protected readonly name = signal('');
  protected readonly steps = signal<Step[]>([]);
  protected readonly error = signal<string | null>(null);
  protected readonly busy = signal(false);
  protected readonly done = signal(false);
  /** A remote this dialog added that has not connected yet. */
  protected readonly created = signal<string | null>(null);
  /** A remote this dialog added, connected or not. */
  private readonly addedId = signal<string | null>(null);
  /** The remote being edited, as last read. */
  protected readonly record = signal<RemoteDto | null>(null);
  /** Resolves true once the fields hold the saved record. */
  private reading = Promise.resolve(true);
  private readonly savedId = computed(() => this.remote()?.id ?? this.addedId());
  /** This dialog saved it with Claude on this Mac. */
  private readonly savedHere = signal(false);
  protected readonly parsed = computed(() => parseAddress(this.address()));
  /** What was picked here; null leaves a saved remote's choice alone. */
  protected readonly picked = signal<boolean | null>(null);
  protected readonly note = runClaudeNote;
  protected readonly updateNote = updateHmuxNote;
  protected readonly unsupported = computed(() => this.svc.supportsClaudeHere()[this.savedId() ?? ''] === false);
  /** New remotes start on this Mac. */
  protected readonly here = computed(() => !this.unsupported() && (this.picked() ?? (this.record() ? !!this.record()!.claudeHere : true)));
  protected readonly machine = computed(() => this.name().trim() || this.parsed()?.host || '');
  protected readonly primaryLabel = computed(() =>
    this.done() ? 'Done' : this.busy() ? 'Connecting…' : this.steps().some((s) => s.state === 'bad') ? 'Try again' : this.remote() ? 'Save and connect' : 'Connect',
  );

  constructor() {
    // With the address filled in, the token is next.
    afterNextRender(() => this.el.nativeElement.querySelectorAll<HTMLInputElement>('input')[this.host() ? 1 : 0]?.focus({ preventScroll: true }));
    // Only a connected remote can say it is too old, after This Mac was saved.
    effect(() => {
      const id = this.savedId();
      if (id && this.unsupported() && this.savedHere() && !this.busy()) untracked(() => void this.putBack(id));
    });
  }

  ngOnInit(): void {
    const r = this.remote();
    if (r) {
      this.fill(r);
      this.reading = this.read(r.id);
    } else {
      this.address.set(this.host());
    }
  }

  /** Show `r`, leaving a field that was typed in as it is. */
  private fill(r: RemoteDto): void {
    const was = this.record();
    if (this.address() === (was ? formatAddress(was) : '')) this.address.set(formatAddress(r));
    if (this.name() === (was?.name ?? '')) this.name.set(r.name);
    this.record.set(r);
  }

  /** This window's list loads at startup: saving from it could undo another window's edit. */
  private async read(id: string): Promise<boolean> {
    try {
      const saved = await this.svc.saved(id);
      if (saved) {
        this.fill(saved);
        return true;
      }
      this.error.set('This remote was removed from hmux in another window.');
    } catch (e) {
      this.error.set(`Couldn't read this remote: ${e instanceof Error ? e.message : String(e)}`);
    }
    return false;
  }

  ngOnDestroy(): void {
    if (this.opener?.isConnected) this.opener.focus({ preventScroll: true });
  }

  protected async primary(): Promise<void> {
    if (this.done()) return this.closed.emit(this.savedId());
    if (this.busy()) return;
    const edited = this.remote();
    if (edited) {
      this.busy.set(true);
      let read = await this.reading;
      // Tried once more: it may have failed only then.
      if (!read) read = await (this.reading = this.read(edited.id));
      this.busy.set(false);
      if (!read) return;
    }
    const p = this.parsed();
    if (!p) return this.error.set('Enter an address: user@host, host:port or an ssh alias.');
    const id = this.remote()?.id ?? this.created();
    if (!id && !this.token().trim()) return this.error.set('Paste the daemon token: it is in the daemon-token file on the server.');
    this.error.set(null);
    const input: RemoteInput = { name: this.name().trim() || p.host, sshHost: p.host, ...(p.user ? { sshUser: p.user } : {}), daemonPort: p.port };
    // What is shown is saved, but a saved remote keeps its choice unless one was picked.
    if (!this.remote() || this.picked() !== null) input.claudeHere = this.here();
    const token = this.token().trim() || undefined;
    this.busy.set(true);
    this.steps.set([
      { label: `SSH tunnel to ${p.host}`, state: 'run' },
      { label: 'Daemon answered', state: 'wait' },
    ]);
    let target: string;
    try {
      target = id ? (await this.svc.update(id, input, token)).id : (await this.svc.add(input, token!)).id;
      if (!id) {
        this.created.set(target);
        this.addedId.set(target);
      }
      if (input.claudeHere !== undefined) this.savedHere.set(input.claudeHere);
    } catch (e) {
      this.busy.set(false);
      this.steps.set([]);
      return this.error.set(e instanceof Error ? e.message : String(e));
    }
    const t0 = performance.now();
    let t1 = t0;
    const err = await this.svc.test(target, () => {
      t1 = performance.now();
      this.mark(0, 'ok', ms(t1 - t0));
      this.mark(1, 'run');
    });
    this.busy.set(false);
    if (err) {
      this.mark(this.steps()[0].state === 'ok' ? 1 : 0, 'bad');
      this.error.set(err);
      return;
    }
    this.mark(1, 'ok', ms(performance.now() - t1));
    this.created.set(null);
    this.done.set(true);
  }

  protected async cancel(): Promise<void> {
    const created = this.created();
    let id = this.savedId();
    if (created) id = await this.svc.remove(created).then(() => null, () => created);
    this.closed.emit(id);
  }

  /** The remote is too old to run its Claude here: save what the choice now shows. */
  private async putBack(id: string): Promise<void> {
    this.savedHere.set(false);
    this.picked.set(false);
    try {
      await this.svc.setClaudeHere(id, false);
    } catch (e) {
      this.error.set(`Could not save where Claude runs: ${e instanceof Error ? e.message : String(e)}`);
    }
  }

  private mark(i: number, state: StepState, note?: string): void {
    this.steps.update((l) => l.map((s, j) => (j === i ? { ...s, state, note } : s)));
  }

  protected onBackdrop(e: MouseEvent): void {
    if (e.target === this.el.nativeElement && !this.busy()) void this.cancel();
  }

  protected onKey(e: KeyboardEvent): void {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      if (!this.busy()) void this.cancel();
      return;
    }
    if (e.key !== 'Tab') return;
    const items = Array.from(this.el.nativeElement.querySelectorAll<HTMLElement>(FOCUSABLE));
    if (!items.length) return;
    const first = items[0];
    const last = items[items.length - 1];
    if (e.shiftKey && document.activeElement === first) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    }
  }
}

function ms(n: number): string {
  return `${Math.max(1, Math.round(n))} ms`;
}
