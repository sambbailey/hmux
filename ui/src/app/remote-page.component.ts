import { ChangeDetectionStrategy, Component, computed, inject, input, output, signal } from '@angular/core';
import { ConfirmDialogComponent } from './confirm-dialog.component';
import { RemoteConnectDialogComponent, formatAddress } from './remote-connect-dialog.component';
import { RemoteStateComponent, remoteView } from './remote-state.component';
import { RemoteDto, RemotesService } from './remotes.service';
import { RunClaudeOnComponent, runClaudeNote } from './run-claude-on.component';

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** A remote's own page: the way back, its state, where its Claude runs, its link, Remove. */
@Component({
  selector: 'hmx-remote-page',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ConfirmDialogComponent, RemoteConnectDialogComponent, RemoteStateComponent, RunClaudeOnComponent],
  template: `
    <button type="button" class="hmx-back" (click)="back.emit()">
      <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M10 4L6 8l4 4"/></svg>Remotes
    </button>
    @if (remote(); as r) {
      <div class="head">
        <svg class="mark" width="20" height="20" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="2" y="2.75" width="12" height="4.25" rx="1.2"/><rect x="2" y="9" width="12" height="4.25" rx="1.2"/><path d="M4.5 4.9v.1M4.5 11.1v.1"/></svg>
        <h2>{{ r.name }}</h2>
        <hmx-remote-state [view]="view()" [detail]="svc.status()[r.id]?.error ?? ''" />
      </div>
      <div class="hmx-set-group">
        <div class="hmx-set-row">
          <div class="hmx-set-text">
            <div>Run Claude on</div>
            <div class="hmx-set-note run-note">{{ unsupported() ? 'Update hmux on ' + r.name + ' to run Claude on this Mac.' : note(here(), r.name) }}</div>
            @if (saveError(); as e) { <div class="hmx-set-note err" role="alert">{{ e }}</div> }
          </div>
          <hmx-run-claude-on [here]="here()" [name]="r.name" [disabled]="unsupported()" (changed)="setHere(r, $event)" />
        </div>
        <div class="hmx-set-row">
          <div class="hmx-set-note">For new Claude tabs. Claude Code, Codex, Grok Build and terminals always run on {{ r.name }}.</div>
        </div>
      </div>
      <div class="hmx-set-group">
        <div class="hmx-set-row">
          <div class="hmx-set-text"><div>Address</div><div class="hmx-set-note mono">{{ address(r) }}</div></div>
          <button type="button" class="hmx-gbtn" (click)="editing.set(true)">Edit</button>
        </div>
        <div class="hmx-set-row">
          <div class="hmx-set-text">
            <div>Connection</div>
            <div class="hmx-set-note" [class.err]="tested() && tested() !== 'ok' && tested() !== 'testing'" aria-live="polite">
              @switch (tested()) {
                @case ('') { Checks SSH and that hmux answers on {{ r.name }}. }
                @case ('testing') { Testing… }
                @case ('ok') { Works: the daemon answered. }
                @default { {{ tested() }} }
              }
            </div>
          </div>
          <button type="button" class="hmx-gbtn" (click)="test(r)">Test</button>
        </div>
      </div>
      <div class="hmx-set-group">
        <div class="hmx-set-row">
          <div class="hmx-set-text">
            <div>Remove {{ r.name }} from hmux</div>
            <div class="hmx-set-note">Forgets its token. Nothing on {{ r.name }} changes.</div>
            @if (removeError(); as e) { <div class="hmx-set-note err" role="alert">{{ e }}</div> }
          </div>
          <button type="button" class="hmx-gbtn danger" (click)="asking.set(true)">Remove</button>
        </div>
      </div>
      @if (editing()) {
        <hmx-remote-connect-dialog [remote]="r" (closed)="editing.set(false); tested.set('')" />
      }
      @if (asking()) {
        <hmx-confirm-dialog
          [title]="'Remove ' + r.name + '?'"
          body="hmux disconnects and forgets its token. Nothing on the server changes."
          confirmLabel="Remove"
          [danger]="true"
          (confirmed)="remove(r)"
          (cancelled)="asking.set(false)"
        />
      }
    }
  `,
  styles: `
    :host { display: block; }
    .head { display: flex; flex-wrap: wrap; align-items: center; gap: 2px 12px; min-height: 28px; margin-bottom: 16px; padding-left: 2px; }
    .mark { flex: none; color: var(--icon-dim); }
    h2 { flex: 1; min-width: 0; margin: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    hmx-remote-state { margin: 0; }
    .hmx-set-row > .hmx-gbtn { flex: none; }
    @media (max-width: 760px) { .hmx-set-row { flex-wrap: wrap; } }
  `,
})
export class RemotePageComponent {
  readonly id = input.required<string>();
  /** To the list; also once the remote is removed. */
  readonly back = output<void>();

  protected readonly svc = inject(RemotesService);
  protected readonly note = runClaudeNote;
  protected readonly address = formatAddress;
  protected readonly remote = computed(() => this.svc.remotes().find((r) => r.id === this.id()));
  protected readonly view = computed(() => remoteView(this.svc.status()[this.id()]));
  /** It said it is too old; before it says anything, it isn't. */
  protected readonly unsupported = computed(() => this.svc.supportsClaudeHere()[this.id()] === false);
  /** The choice being saved. */
  private readonly saving = signal<boolean | null>(null);
  protected readonly here = computed(() => !this.unsupported() && (this.saving() ?? !!this.remote()?.claudeHere));
  protected readonly saveError = signal('');
  protected readonly tested = signal('');
  protected readonly editing = signal(false);
  protected readonly asking = signal(false);
  protected readonly removeError = signal('');

  protected async setHere(r: RemoteDto, claudeHere: boolean): Promise<void> {
    if (this.saving() !== null) return;
    this.saving.set(claudeHere);
    this.saveError.set('');
    const { id, ...input } = r;
    try {
      await this.svc.update(id, { ...input, claudeHere });
    } catch (e) {
      this.saveError.set(`Could not save: ${errText(e)}`);
    }
    this.saving.set(null);
  }

  protected async test(r: RemoteDto): Promise<void> {
    if (this.tested() === 'testing') return;
    this.tested.set('testing');
    this.tested.set((await this.svc.test(r.id)) ?? 'ok');
  }

  protected async remove(r: RemoteDto): Promise<void> {
    this.asking.set(false);
    this.removeError.set('');
    try {
      await this.svc.remove(r.id);
      this.back.emit();
    } catch (e) {
      this.removeError.set(`Could not remove ${r.name}: ${errText(e)}`);
    }
  }
}
