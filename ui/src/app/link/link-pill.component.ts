import { afterRenderEffect, ChangeDetectionStrategy, Component, computed, ElementRef, inject, input, OnDestroy, output, signal, viewChild } from '@angular/core';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import { RemotesService } from '../remotes.service';
import { GitViewService } from '../git/git-view.service';
import { WorkspaceStore } from '../workspace-store';
import { LinkAction, linkView, pushWarning } from './link-view';
import { LinkService } from './link.service';

/** "Last seen 12 minutes ago" moves on while the card shows. */
/** The card's smallest distance from the window's edge. */
const EDGE = 8;
const TICK_MS = 30_000;

/**
 * Title-bar pill for a linked workspace: what the remote has finished, and
 * what became of bringing it in. Shown only while there is something to say.
 */
@Component({
  selector: 'hmx-link-pill',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ConfirmDialogComponent],
  host: {
    '[class.hidden]': '!view()',
    '(document:pointerdown)': 'onDocPointer($event)',
    '(document:keydown.escape)': 'close()',
    '(window:resize)': 'place()',
  },
  template: `
    @if (view(); as v) {
      <button type="button" class="hmx-pill pill" [class.open]="open()" aria-haspopup="dialog" [attr.aria-expanded]="open()" [attr.aria-label]="v.pill" [title]="v.pill" (click)="toggle()">
        <svg aria-hidden="true" width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2.5v8M4.5 7.5 8 11l3.5-3.5M3 13.5h10" /></svg>
        <span class="label">{{ v.pill }}</span>
      </button>
      @if (open()) {
        <div #card class="hmx-pop card" role="dialog" [attr.aria-label]="v.title">
          <div class="ph">
            @if (v.kind === 'working') {
              <span class="hmx-spin" aria-hidden="true"></span>
            } @else if (v.tone === 'off') {
              <span class="hmx-conn-dot" aria-hidden="true"></span>
            } @else if (v.tone) {
              <span class="dot" [class]="'dot ' + v.tone" aria-hidden="true"></span>
            }
            <span class="title">{{ v.title }}</span>
          </div>
          @if (v.text) {
            <div class="hmx-pop-muted text">{{ v.text }}</div>
          }
          @if (v.tickets?.length || v.files?.length) {
            <div class="list">
              @for (t of v.tickets; track t.id) {
                <div class="li">
                  <span class="id mono">{{ t.label }}</span>
                  <span class="name" [title]="t.title">{{ t.title }}</span>
                  <span class="stat mono"><span class="add">+{{ t.additions }}</span>&ngsp;<span class="del">−{{ t.deletions }}</span></span>
                </div>
              }
              @for (f of v.files; track f) {
                <div class="li mono file" [title]="f">{{ f }}</div>
              }
            </div>
          }
          @if (v.output) {
            <pre class="output mono">{{ v.output }}</pre>
          }
          @if (v.more) {
            <div class="hmx-pop-muted">{{ v.more }}</div>
          }
          @if (v.buttons.length) {
            <div class="acts">
              @for (b of v.buttons; track b.action; let last = $last) {
                <button type="button" class="hmx-gbtn" [class.primary]="last" (click)="act(b.action)">{{ b.text }}</button>
              }
            </div>
          }
        </div>
      }
    }
    @if (confirming()) {
      <hmx-confirm-dialog [title]="'Push ' + base() + '?'" [body]="warning()" confirmLabel="Push" (confirmed)="push()" (cancelled)="confirming.set(false)" />
    }
  `,
  styles: `
    :host { position: relative; display: flex; flex: none; align-items: center; height: 100%; }
    :host(.hidden) { display: none; }
    .pill { gap: 7px; color: var(--text); white-space: nowrap; font-variant-numeric: tabular-nums; }
    @container chrome (max-width: 760px) { .label { display: none; } }
    .card { position: absolute; top: calc(100% - 6px); right: 0; width: 360px; max-width: calc(100vw - 24px); padding: 12px; }
    .ph { display: flex; align-items: center; gap: 8px; margin-bottom: 2px; font-weight: 600; }
    .dot { flex: none; width: 6px; height: 6px; border-radius: 50%; }
    .dot.ok { background: var(--st-done); }
    .dot.warn { background: var(--st-needs-you); }
    .dot.bad { background: var(--danger); }
    .text { white-space: pre-wrap; overflow-wrap: anywhere; }
    .list { margin: 8px 0; padding: 4px 0; border: solid var(--hairline); border-width: 1px 0; max-height: 240px; overflow: auto; }
    .li { display: flex; gap: 8px; align-items: center; min-height: 28px; color: var(--text-2); }
    .id { flex: none; min-width: 36px; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .stat { flex: none; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .add { color: var(--st-done); }
    .del { color: var(--danger); }
    .file { font-size: calc(11.5px * var(--text-scale, 1)); overflow-wrap: anywhere; }
    .output { max-height: 180px; margin: 8px 0 0; padding: 8px; overflow: auto; border-radius: 6px; background: var(--pane-bg); color: var(--text-2); font-size: calc(11px * var(--text-scale, 1)); white-space: pre-wrap; overflow-wrap: anywhere; user-select: text; -webkit-user-select: text; }
    .mono { font-family: var(--font-mono); }
    .acts { display: flex; justify-content: flex-end; gap: 8px; margin-top: 10px; }
  `,
})
export class LinkPillComponent implements OnDestroy {
  readonly workspaceId = input.required<string>();
  /** Show the Git view (See changes). */
  readonly openGit = output<void>();
  /** Open the ticket Claude is fixing it on. */
  readonly openTicket = output<number>();

  private readonly links = inject(LinkService);
  private readonly remotes = inject(RemotesService);
  private readonly store = inject(WorkspaceStore);
  private readonly gitView = inject(GitViewService);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);

  protected readonly open = signal(false);
  protected readonly confirming = signal(false);
  private readonly card = viewChild<ElementRef<HTMLElement>>('card');
  private readonly now = signal(Date.now());
  private readonly timer = setInterval(() => this.now.set(Date.now()), TICK_MS);

  private readonly link = computed(() => this.store.workspaces().find((w) => w.id === this.workspaceId() && !w.connectionId)?.link);
  private readonly state = computed(() => this.links.state(this.workspaceId())());
  protected readonly view = computed(() => {
    const link = this.link();
    if (!link) return null;
    const id = this.workspaceId();
    return linkView({ state: this.state(), name: link.remoteName, online: this.links.online(id)(), lastSeen: this.links.lastSeen(id)(), now: this.now() });
  });
  protected readonly base = computed(() => this.state()?.base ?? 'master');
  protected readonly warning = computed(() => pushWarning(this.base(), this.state()?.aheadOfOrigin ?? null));

  constructor() {
    afterRenderEffect(() => this.place());
  }

  /** The card hangs from the pill's right edge: push it back in when the pill is near the window's left. */
  protected place(): void {
    const card = this.card()?.nativeElement;
    if (!card) return;
    card.style.right = '0px';
    const over = EDGE - card.getBoundingClientRect().left;
    if (over > 0) card.style.right = `${-over}px`;
  }

  protected toggle(): void {
    this.open.set(!this.open());
    // The Git view may have committed or pushed since the last look.
    if (this.open()) void this.links.reread(this.workspaceId());
  }

  protected act(action: LinkAction): void {
    const id = this.workspaceId();
    switch (action) {
      case 'changes':
        this.open.set(false);
        this.openGit.emit();
        this.gitView.compare.set(id);
        return;
      case 'bringIn':
      case 'retry':
        void this.links.bringIn(id);
        return;
      case 'bringInAnyway':
        void this.links.bringIn(id, true);
        return;
      case 'undo':
        void this.links.undo(id);
        return;
      case 'push':
        this.confirming.set(true);
        return;
      case 'retryPush':
        void this.links.push(id);
        return;
      case 'fix':
        this.open.set(false);
        void this.links.fix(id).then(
          (ticket) => this.openTicket.emit(ticket),
          () => this.open.set(true),
        );
        return;
      case 'openFix': {
        const ticket = this.state()?.fixing;
        this.open.set(false);
        if (ticket) this.openTicket.emit(ticket.id);
        return;
      }
      case 'reconnect':
        void this.remotes.connect(this.link()!.remoteId);
    }
  }

  protected push(): void {
    this.confirming.set(false);
    void this.links.push(this.workspaceId());
  }

  /** Esc and a click outside close the card; a finished Bring in is then put away. */
  protected close(): void {
    if (!this.open() || this.confirming()) return;
    this.open.set(false);
    if (this.view()?.kind === 'done') void this.links.dismiss(this.workspaceId());
  }

  protected onDocPointer(e: Event): void {
    if (!this.host.nativeElement.contains(e.target as Node)) this.close();
  }

  ngOnDestroy(): void {
    clearInterval(this.timer);
  }
}
