import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, afterNextRender, computed, effect, inject, input, output, signal } from '@angular/core';
import { FileChangeDto, HmuxApi, TicketDetailDto, TicketDto } from '../api.service';
import { DiffRow, lineDiff } from '../diff';
import { DRAWER_STYLES, checkSummary, errText, isBusy } from './ticket-drawer.component';

/** What "Rebase first" sends back to the agent (the server requires notes). */
export const REBASE_NOTES = 'Rebase onto the base branch and resubmit.';

interface FileView {
  path: string;
  status: string;
  rows: DiffRow[] | null;
}

/** Rows to show for a changed file; null when the backend sent no text (binary or too large). */
function fileRows(f: FileChangeDto): DiffRow[] | null {
  if (f.status === 'D') {
    return f.old === null ? null : f.old.split('\n').map((text, i) => ({ kind: 'del', no: i + 1, text }));
  }
  return f.new === null ? null : lineDiff(f.old, f.new);
}

/**
 * Review panel for a ticket waiting on the owner: what changed (all, or since
 * the last review), the check result and the agent's summary, then Approve &
 * merge or Send back with notes.
 */
@Component({
  selector: 'hmx-review-drawer',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { tabindex: '-1', role: 'dialog', '[attr.aria-label]': '"Review T-" + ticket().id', '(keydown.escape)': 'onEscape($event)' },
  template: `
    <header class="head">
      <span class="id mono">T-{{ ticket().id }}</span>
      <span class="title">{{ ticket().title }}</span>
      <button type="button" class="close" title="Close (Esc)" aria-label="Close review" (click)="closed.emit()">
        <svg width="12" height="12" viewBox="0 0 10 10" aria-hidden="true"><path d="M1.5 1.5l7 7M8.5 1.5l-7 7" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>
      </button>
    </header>
    <div class="body">
      @if (loadError(); as e) {
        <div class="error" role="alert">{{ e }}</div>
      }
      @if (ticket().lastError; as e) {
        <section>
          <h3 class="sec-title">Merge failed</h3>
          <div class="error merge-error" role="alert">{{ e }}</div>
        </section>
      }
      @if (summary(); as s) {
        <section>
          <h3 class="sec-title">Agent summary</h3>
          <div class="summary">{{ s }}</div>
        </section>
      }
      @if (check(); as c) {
        <section>
          <details class="check">
            <summary>{{ checkText(c) }} <span class="muted mono">{{ c.command }}</span></summary>
            <pre>{{ c.outputTail || '(no output)' }}</pre>
          </details>
        </section>
      }
      <section>
        <div class="changes-head">
          <h3 class="sec-title">Changes</h3>
          <span class="spacer"></span>
          <div class="seg" role="group" aria-label="Changes to show">
            <button type="button" class="btn" [class.on]="!since()" [attr.aria-pressed]="!since()" (click)="setSince(false)">All changes</button>
            <button type="button" class="btn" [class.on]="since()" [attr.aria-pressed]="since()" [disabled]="!hasReviewed()" (click)="setSince(true)">Since last review</button>
          </div>
        </div>
        @if (files(); as fs) {
          @if (!fs.length && !loadError()) {
            <div class="muted">No changes.</div>
          }
          @for (f of fs; track f.path) {
            <details class="file" open>
              <summary><span class="st mono">{{ f.status }}</span> <span class="path mono">{{ f.path }}</span></summary>
              @if (f.rows; as rows) {
                @if (rows.length) {
                  <div class="diff mono">
                    @for (r of rows; track $index) {
                      @if (r.kind === 'gap') {
                        <div class="row gap">⋯</div>
                      } @else {
                        <div class="row" [class.add]="r.kind === 'add'" [class.del]="r.kind === 'del'">
                          <span class="no">{{ r.no }}</span><span class="sign">{{ r.kind === 'add' ? '+' : r.kind === 'del' ? '−' : ' ' }}</span><span class="txt">{{ r.text }}</span>
                        </div>
                      }
                    }
                  </div>
                } @else {
                  <div class="muted note">No line changes.</div>
                }
              } @else {
                <div class="muted note">Diff not shown (binary or too large).</div>
              }
            </details>
          }
        } @else {
          <div class="muted">Loading…</div>
        }
      </section>
      <section>
        <h3 class="sec-title">Send back</h3>
        <textarea class="notes" rows="3" placeholder="What should change?" aria-label="Notes for the agent" spellcheck="false"
          [value]="notes()" (input)="notes.set($any($event.target).value)"></textarea>
      </section>
      @if (actionError(); as e) {
        <div class="error" role="alert">{{ e }}</div>
      }
    </div>
    <footer class="foot">
      @if (ticket().agentId) {
        <button type="button" class="btn" (click)="openTab.emit(ticket().agentId!)">Open tab</button>
      }
      <span class="spacer"></span>
      @if (conflicts().length) {
        <span class="muted conflicts" [title]="conflicts().join('\n')">Conflicts with {{ ticket().baseBranch || 'the base branch' }}: {{ conflicts().join(', ') }}</span>
      } @else if (ticket().behindBase) {
        <span class="muted">Behind the base branch; merged in on approve.</span>
      }
      @if (confirmingDelete()) {
        <span class="muted">Stops its agent and deletes its worktree and branch, including any commits.</span>
        <button type="button" class="btn" (click)="confirmingDelete.set(false)">Cancel</button>
        <button type="button" class="btn danger" [disabled]="busy()" (click)="remove()">Confirm delete</button>
      } @else {
        @if (!isBusy(ticket())) {
          <button type="button" class="btn danger" (click)="confirmingDelete.set(true)">Delete</button>
        }
        <button type="button" class="btn" [disabled]="!notes().trim() || busy()" (click)="sendBack()">Send back</button>
        @if (conflicts().length) {
          <button type="button" class="btn primary" [disabled]="busy()" (click)="rebase()">Rebase first</button>
        } @else {
          <button type="button" class="btn primary" [disabled]="busy()" (click)="approve()">Approve &amp; merge</button>
        }
      }
    </footer>
  `,
  styles: `
    ${DRAWER_STYLES}
    :host { width: min(1100px, 100%); }
    .summary { color: var(--text-2); white-space: pre-wrap; overflow-wrap: anywhere; }
    .changes-head { display: flex; align-items: center; gap: 8px; margin-bottom: 6px; }
    .changes-head .sec-title { margin: 0; }
    .seg { display: flex; gap: 4px; }
    .seg .btn.on { background: var(--hover); color: var(--text); }
    .file { margin-bottom: 8px; }
    .file > summary { display: flex; gap: 8px; align-items: baseline; padding: 2px 0; }
    .st { color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .path { color: var(--text); overflow-wrap: anywhere; }
    .diff {
      margin-top: 4px; max-height: 320px; overflow: auto; background: var(--surface); border: 1px solid var(--hairline);
      border-radius: 6px; font-size: calc(11.5px * var(--text-scale, 1));
    }
    .row { display: flex; min-width: max-content; color: var(--text-2); }
    .row.add { color: var(--st-done); }
    .row.del { color: var(--danger); }
    .row.gap { color: var(--text-3); padding-left: 4.5em; }
    .no { flex: none; width: 3.5em; padding-right: 8px; text-align: right; color: var(--text-3); }
    .sign { flex: none; width: 1.5em; }
    .txt { white-space: pre; }
    .note { padding: 4px 0; }
  `,
})
export class ReviewDrawerComponent {
  private readonly api = inject(HmuxApi);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly destroyRef = inject(DestroyRef);

  readonly workspaceId = input.required<string>();
  readonly ticket = input.required<TicketDto>();
  readonly closed = output<void>();
  /** Show this agent's tab (and close the board). */
  readonly openTab = output<string>();

  protected readonly detail = signal<TicketDetailDto | null>(null);
  protected readonly files = signal<FileView[] | null>(null);
  protected readonly since = signal(false);
  protected readonly notes = signal('');
  protected readonly busy = signal(false);
  protected readonly confirmingDelete = signal(false);
  protected readonly isBusy = isBusy;
  protected readonly loadError = signal('');
  protected readonly actionError = signal('');
  protected readonly checkText = checkSummary;
  protected readonly conflicts = computed(() => this.ticket().baseConflicts ?? []);
  protected readonly check = computed(() => this.detail()?.checks.at(-1) ?? null);
  protected readonly hasReviewed = computed(() => !!this.detail()?.run?.reviewedSha);
  protected readonly summary = computed(() => {
    const e = [...(this.detail()?.events ?? [])].reverse().find((x) => x.kind === 'submit');
    const s = (e?.payload as { summary?: unknown } | undefined)?.summary;
    return typeof s === 'string' ? s : '';
  });
  private seq = 0;
  private alive = true;

  constructor() {
    afterNextRender(() => this.host.nativeElement.focus());
    this.destroyRef.onDestroy(() => (this.alive = false));
    // Reload when the board row changes or the all/since toggle flips.
    effect(() => {
      const t = this.ticket();
      void this.load(t, this.since());
    });
  }

  protected setSince(v: boolean): void {
    this.since.set(v);
  }

  private async load(t: TicketDto, since: boolean): Promise<void> {
    const seq = ++this.seq;
    try {
      const [d, changes] = await Promise.all([
        this.api.ticketDetail(this.workspaceId(), t.id),
        this.api.ticketChanges(this.workspaceId(), t.id, since),
      ]);
      if (!this.alive || seq !== this.seq) return;
      this.detail.set(d);
      this.files.set(changes.map((f) => ({ path: f.path, status: f.status, rows: fileRows(f) })));
      this.loadError.set('');
    } catch (e) {
      if (this.alive && seq === this.seq) {
        this.loadError.set(errText(e));
        this.files.update((f) => f ?? []);
      }
    }
  }

  protected onEscape(e: Event): void {
    e.stopPropagation();
    this.closed.emit();
  }

  protected approve(): Promise<void> {
    return this.act(() => this.api.ticketApprove(this.workspaceId(), this.ticket().id));
  }

  protected rebase(): Promise<void> {
    return this.act(() => this.api.ticketSendBack(this.workspaceId(), this.ticket().id, REBASE_NOTES));
  }

  protected sendBack(): Promise<void> {
    const notes = this.notes().trim();
    if (!notes) return Promise.resolve();
    return this.act(() => this.api.ticketSendBack(this.workspaceId(), this.ticket().id, notes));
  }

  protected remove(): Promise<void> {
    return this.act(() => this.api.ticketDelete(this.workspaceId(), this.ticket().id));
  }

  /** Run an action; success closes the drawer, a refusal shows its reason inline. */
  private async act(f: () => Promise<unknown>): Promise<void> {
    this.busy.set(true);
    this.actionError.set('');
    try {
      await f();
      this.closed.emit();
    } catch (e) {
      this.actionError.set(errText(e));
    } finally {
      this.busy.set(false);
    }
  }
}
