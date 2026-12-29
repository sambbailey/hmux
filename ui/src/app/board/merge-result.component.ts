import { ChangeDetectionStrategy, Component, computed, effect, inject, input, signal } from '@angular/core';
import { HmuxApi, MergeViewDto } from '../api.service';
import { ConfirmDialogComponent } from '../confirm-dialog.component';

/** What the merger agent did with a ticket's conflict: its report, each file's change, and Apply / Send back / Undo. */
@Component({
  selector: 'hmx-merge-result',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ConfirmDialogComponent],
  template: `
    @if (view(); as v) {
      <section>
        <h3>Merger · level {{ v.level }} · {{ said() }}</h3>
        <div class="report">{{ v.report }}</div>
        @for (f of files(); track f.path) {
          <div class="path mono">{{ f.path }}</div>
          <pre class="mono">@for (l of f.lines; track $index) {<span [class]="l.kind">{{ l.text }}</span>}</pre>
        }
        @if (v.waiting) {
          <div class="acts">
            <button type="button" class="hmx-gbtn primary" [disabled]="busy()" (click)="apply()">Apply</button>
            <input type="text" placeholder="Note for the merger…" aria-label="Note for the merger" spellcheck="false"
              [value]="note()" (input)="note.set($any($event.target).value)" />
            <button type="button" class="hmx-gbtn" [disabled]="busy() || !note().trim()" (click)="sendBack()">Send back</button>
          </div>
        } @else if (v.canUndo) {
          <div class="acts"><button type="button" class="hmx-gbtn" [disabled]="busy()" (click)="confirming.set(true)">Undo</button></div>
        }
        @if (error(); as e) {
          <div class="error" role="alert">{{ e }}</div>
        }
      </section>
      @if (confirming()) {
        <hmx-confirm-dialog title="Undo the merger’s change?" confirmLabel="Undo" [danger]="true"
          body="Your version comes back. The ticket’s change to these files will show as removed until you add it again."
          (confirmed)="undo(v.id)" (cancelled)="confirming.set(false)" />
      }
    }
  `,
  styles: `
    :host { display: block; }
    h3 { margin: 0 0 6px; font-size: calc(12px * var(--text-scale, 1)); font-weight: 600; color: var(--text-2); }
    .report { white-space: pre-wrap; overflow-wrap: anywhere; }
    .path { margin-top: 10px; color: var(--text-3); overflow-wrap: anywhere; }
    pre { margin: 4px 0 0; padding: 8px; max-height: 260px; overflow: auto; border-radius: 6px; background: var(--hover); }
    pre span { display: block; min-height: 1em; }
    .add { background: color-mix(in srgb, var(--st-done) 10%, transparent); }
    .del { background: color-mix(in srgb, var(--danger) 10%, transparent); }
    .acts { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 10px; align-items: center; }
    input { flex: 1; min-width: 140px; height: 28px; padding: 0 8px; border: 1px solid var(--hairline); border-radius: 6px; background: transparent; color: var(--text); }
    input:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .error { margin-top: 8px; color: var(--danger); }
  `,
})
export class MergeResultComponent {
  private readonly api = inject(HmuxApi);
  readonly workspaceId = input.required<string>();
  readonly ticketId = input.required<number>();
  /** The ticket's last change: read the result again when it moves. */
  readonly version = input.required<number>();
  protected readonly view = signal<MergeViewDto | null>(null);
  protected readonly note = signal('');
  protected readonly busy = signal(false);
  protected readonly error = signal('');
  protected readonly confirming = signal(false);
  private readonly reload = signal(0);

  protected readonly said = computed(() => {
    const v = this.view();
    if (v?.waiting) return 'waiting for you';
    return v?.status === 'undone' ? 'undone' : v?.status === 'applied' ? 'applied' : 'not applied';
  });

  protected readonly files = computed(() =>
    (this.view()?.files ?? []).map((f) => ({
      path: f.path,
      lines: f.diff
        .replace(/\n$/, '')
        .split('\n')
        .map((text) => ({ text, kind: text.startsWith('+') ? 'add' : text.startsWith('-') ? 'del' : '' })),
    })),
  );

  constructor() {
    effect((onCleanup) => {
      const [workspaceId, id] = [this.workspaceId(), this.ticketId()];
      this.version();
      this.reload();
      let stale = false;
      onCleanup(() => (stale = true));
      // Started a tick later, so a failure of any kind only means nothing to show.
      Promise.resolve()
        .then(() => this.api.ticketMergeGet(workspaceId, id))
        .then(
          (v) => !stale && this.view.set(v),
          () => !stale && this.view.set(null),
        );
    });
  }

  protected apply(): void {
    void this.act(() => this.api.ticketMergeAccept(this.workspaceId(), this.ticketId()));
  }

  protected sendBack(): void {
    void this.act(async () => {
      await this.api.ticketMergeSendBack(this.workspaceId(), this.ticketId(), this.note().trim());
      this.note.set('');
    });
  }

  protected undo(mergeId: number): void {
    this.confirming.set(false);
    void this.act(() => this.api.ticketMergeUndo(this.workspaceId(), mergeId));
  }

  private async act(run: () => Promise<void>): Promise<void> {
    this.busy.set(true);
    this.error.set('');
    try {
      await run();
      this.reload.update((n) => n + 1);
    } catch (e) {
      this.error.set(e instanceof Error ? e.message : String(e));
    } finally {
      this.busy.set(false);
    }
  }
}
