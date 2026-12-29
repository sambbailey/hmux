import { ChangeDetectionStrategy, Component, OnDestroy, computed, inject, input, output, signal } from '@angular/core';
import { ConfirmDialogComponent } from './confirm-dialog.component';
import { RemoteConnectDialogComponent, formatAddress } from './remote-connect-dialog.component';
import { RemoteStateComponent, remoteView } from './remote-state.component';
import { RemoteDto, RemotesService } from './remotes.service';
import { RunClaudeOnComponent, runClaudeNote, updateHmuxNote } from './run-claude-on.component';
import { ServerIconComponent } from './server-icon.component';

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** A remote's own page: the way back, its state, where its Claude runs, its link, Remove. */
@Component({
  selector: 'hmx-remote-page',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ConfirmDialogComponent, RemoteConnectDialogComponent, RemoteStateComponent, RunClaudeOnComponent, ServerIconComponent],
  template: `
    <button type="button" class="hmx-back" (click)="back.emit()">
      <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M10 4L6 8l4 4"/></svg>Remotes
    </button>
    @if (remote(); as r) {
      <div class="head">
        <hmx-server-icon [size]="20" />
        <h2>{{ r.name }}</h2>
        <hmx-remote-state [view]="view()" />
        @if (view().detail; as why) { <div class="hmx-set-note why">{{ why }}</div> }
      </div>
      <div class="hmx-set-group">
        <div class="hmx-set-row">
          <div class="hmx-set-text">
            <div>Run Claude on</div>
            <div class="hmx-set-note run-note">{{ unsupported() ? updateNote(r.name) : note(here(), r.name) }}</div>
            @if (saveError(); as e) { <div class="hmx-set-note err" role="alert">{{ e }}</div> }
          </div>
          <hmx-run-claude-on [here]="here()" [name]="r.name" [disabled]="unsupported()" [saving]="saving() !== null" (changed)="setHere(r, $event)" />
        </div>
        <div class="hmx-set-row">
          <div class="hmx-set-note">For new Claude tabs. Claude Code, Codex, Grok Build and terminals always run on {{ r.name }}.</div>
        </div>
      </div>
      <div class="hmx-set-group">
        <div class="hmx-set-row">
          <div class="hmx-set-text"><div>Address</div><div class="hmx-set-note mono">{{ address(r) }}</div></div>
          <button type="button" class="hmx-gbtn" (click)="dropTest(); editing.set(true)">Edit</button>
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
        <hmx-remote-connect-dialog [remote]="r" (closed)="dropTest(); editing.set(false)" />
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
    /* Its own width first: a long reason goes under the name instead of squeezing it. */
    h2 { flex: 1 0 auto; max-width: calc(100% - 32px); margin: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    hmx-remote-state { margin: 0; }
    .why { flex-basis: 100%; margin: 0; }
    .hmx-set-row > .hmx-gbtn { flex: none; }
    @media (max-width: 760px) { .hmx-set-row { flex-wrap: wrap; } }
  `,
})
export class RemotePageComponent implements OnDestroy {
  readonly id = input.required<string>();
  /** To the list; also once the remote is removed. */
  readonly back = output<void>();
  /** Told when a save fails after the page is gone (an output would be gone too): the remote and why. */
  readonly failedLate = input<(text: string) => void>(() => {});

  protected readonly svc = inject(RemotesService);
  protected readonly note = runClaudeNote;
  protected readonly updateNote = updateHmuxNote;
  protected readonly address = formatAddress;
  protected readonly remote = computed(() => this.svc.remotes().find((r) => r.id === this.id()));
  protected readonly view = computed(() => remoteView(this.svc.status()[this.id()]));
  /** It said it is too old; before it says anything, it isn't. */
  protected readonly unsupported = computed(() => this.svc.supportsClaudeHere()[this.id()] === false);
  /** The choice being saved. */
  protected readonly saving = signal<boolean | null>(null);
  protected readonly here = computed(() => !this.unsupported() && (this.saving() ?? !!this.remote()?.claudeHere));
  protected readonly saveError = signal('');
  protected readonly tested = signal('');
  protected readonly editing = signal(false);
  protected readonly asking = signal(false);
  protected readonly removeError = signal('');

  /** Counts tests, so an answer to one that no longer matters is dropped. */
  private testRun = 0;
  private destroyed = false;

  ngOnDestroy(): void {
    this.destroyed = true;
  }

  protected async setHere(r: RemoteDto, claudeHere: boolean): Promise<void> {
    if (this.saving() !== null) return;
    this.saving.set(claudeHere);
    this.saveError.set('');
    try {
      await this.svc.setClaudeHere(r.id, claudeHere);
    } catch (e) {
      if (this.destroyed) this.failedLate()(`${r.name}: ${errText(e)}`);
      else this.saveError.set(`Could not save: ${errText(e)}`);
    }
    this.saving.set(null);
  }

  protected async test(r: RemoteDto): Promise<void> {
    if (this.tested() === 'testing') return;
    const run = ++this.testRun;
    const address = formatAddress(r);
    this.tested.set('testing');
    const err = await this.svc.test(r.id);
    if (run !== this.testRun) return;
    const now = this.remote();
    this.tested.set(now && formatAddress(now) === address ? (err ?? 'ok') : '');
  }

  /** The remote may be edited: what a test said, or will say, is about the old one. */
  protected dropTest(): void {
    this.testRun++;
    this.tested.set('');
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
