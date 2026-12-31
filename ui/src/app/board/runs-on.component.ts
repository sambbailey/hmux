import { ChangeDetectionStrategy, Component, Injector, computed, effect, inject, input, signal, untracked } from '@angular/core';
import { HmuxApi, TicketDto } from '../api.service';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import { TicketMoveService } from '../link/ticket-move.service';
import { LinkedService } from '../linked.service';
import { WorkspaceStore } from '../workspace-store';
import { BoardService } from './board.service';
import { FarBoardService } from './far-board.service';
import { plannerOf } from './planning';
import { ticketLabel } from './ticket-card.component';
import { TicketEditorService } from './ticket-editor.service';
import { NEW_TICKET } from './ticket-tabs.service';

const listed = (names: string[]): string => (names.length < 2 ? names.join('') : `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`);

/**
 * Which machine of a linked workspace a ticket runs on, and moving it to the
 * other while it has not started. Nothing at all for an unlinked workspace,
 * except why a move failed: an unlink during a move takes the link away
 * before the move says so.
 */
@Component({
  selector: 'hmx-runs-on',
  imports: [ConfirmDialogComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '[hidden]': '!pair() && !error()' },
  template: `
    @if (pair(); as p) {
      <div class="line">
        <span class="k">Runs on</span>
        @if (fixed()) {
          <span class="where">{{ far() ? p.name : 'This Mac' }}</span>
        } @else {
          <div class="hmx-seg" role="group" aria-label="Runs on">
            <button type="button" [attr.aria-pressed]="!far()" [disabled]="disabled(p.home)" (click)="pick(p.home)">This Mac</button>
            <button type="button" [attr.aria-pressed]="far()" [disabled]="disabled(p.remote)" (click)="pick(p.remote)">{{ p.name }}</button>
          </div>
        }
      </div>
      @if (note(); as n) { <p class="note">{{ n }}</p> }
      @if (canKeep()) { <button type="button" class="hmx-gbtn" (click)="keep()">Keep it here</button> }
      @if (asking(); as a) {
        <hmx-confirm-dialog [title]="a.title" [body]="a.body" confirmLabel="Move" (confirmed)="confirmed()" (cancelled)="asking.set(null)" />
      }
    }
    @if (error()) { <p class="note err" role="alert">{{ error() }}</p> }
  `,
  styles: `
    :host { display: flex; flex-direction: column; align-items: flex-start; gap: 6px; font-size: calc(12px * var(--text-scale, 1)); }
    :host([hidden]) { display: none; }
    .line { display: flex; align-items: center; flex-wrap: wrap; gap: 10px; }
    .k { color: var(--text-3); }
    .where { color: var(--text); }
    .note { margin: 0; color: var(--text-3); }
    .err { color: var(--danger); }
  `,
})
export class RunsOnComponent {
  private readonly api = inject(HmuxApi);
  private readonly store = inject(WorkspaceStore);
  private readonly linked = inject(LinkedService);
  // Asked for only in a linked workspace: they reach for the other machine.
  private readonly injector = inject(Injector);
  private get moves(): TicketMoveService {
    return this.injector.get(TicketMoveService);
  }
  private get farBoard(): FarBoardService {
    return this.injector.get(FarBoardService);
  }
  private readonly editor = inject(TicketEditorService);
  private readonly board = inject(BoardService);

  readonly workspaceId = input.required<string>();
  /** null: the blank page, no ticket yet. */
  readonly ticketId = input<number | null>(null);
  readonly ticket = input<TicketDto | null>(null);
  /** The planning chat's agent, when the page knows it. */
  readonly planner = input<string | null>(null);

  protected readonly pair = computed(() => {
    const home = this.linked.homeOf(this.workspaceId());
    const link = this.store.workspaces().find((w) => w.id === home)?.link;
    return link ? { home, remote: link.remoteWorkspaceId, name: link.remoteName } : null;
  });
  protected readonly far = computed(() => this.pair()?.remote === this.workspaceId());
  private readonly blocked = computed(() => {
    const p = this.pair();
    return p ? this.moves.blocked(p.home)() : '';
  });
  /** It has started, or goes where its epic goes. */
  protected readonly fixed = computed(() => {
    const t = this.ticket();
    return !!t && (t.parentId != null || t.state !== 'backlog');
  });
  /** Uncommitted files here: they don't go with a ticket. */
  private readonly uncommitted = signal(0);
  private readonly busy = signal(false);
  protected readonly error = signal('');
  protected readonly asking = signal<{ title: string; body: string; id: number; to: string } | null>(null);

  protected readonly note = computed(() => {
    const p = this.pair();
    const t = this.ticket();
    if (!p) return '';
    if (t?.moving) return t.moving.out ? `Moving to ${t.moving.machine}. It finishes when ${t.moving.machine} is back.` : `Arriving from ${t.moving.machine}.`;
    if (this.fixed()) return t?.parentId != null ? 'Runs where its epic runs.' : '';
    if (this.blocked() === 'offline') return `${p.name} is offline.`;
    if (this.blocked() === 'older') return `Update hmux on ${p.name} to move tickets.`;
    if (!this.far()) return '';
    const n = this.uncommitted();
    const stay = n === 0 ? '' : n === 1 ? '; 1 uncommitted file stays here' : `; ${n} uncommitted files stay here`;
    return `Keeps going when your Mac is closed. Uses your last commit${stay}.`;
  });
  protected readonly canKeep = computed(() => !!this.ticket()?.moving && this.blocked() === 'offline');

  constructor() {
    // An error belongs to the ticket it was shown for.
    effect(() => {
      this.workspaceId();
      this.ticketId();
      untracked(() => this.error.set(''));
    });
    effect(() => {
      const p = this.pair();
      if (!p || !this.far()) return;
      untracked(() => void this.api.gitStatus(p.home).then((s) => this.uncommitted.set(s?.files.length ?? 0), () => {}));
    });
  }

  protected disabled(to: string): boolean {
    return this.busy() || !!this.ticket()?.moving || (to !== this.workspaceId() && this.blocked() !== '');
  }

  protected async pick(to: string): Promise<void> {
    const ws = this.workspaceId();
    if (to === ws || this.busy()) return;
    this.busy.set(true);
    this.error.set('');
    try {
      // What's typed is saved first: it moves with the ticket.
      const s = this.editor.session(ws, this.ticketId() ?? NEW_TICKET);
      await s.flush();
      if (s.state() === 'failed') throw new Error(s.error());
      const id = this.ticketId() ?? s.id();
      if (id === null) {
        await this.editor.carryBlank(ws, to);
        this.editor.moved.set({ from: { ws, id: NEW_TICKET }, to: { ws: to, id: NEW_TICKET } });
        return;
      }
      const question = this.question(id, to);
      if (question) this.asking.set(question);
      else await this.move(id, to);
    } catch (e) {
      this.error.set(e instanceof Error ? e.message : String(e));
    } finally {
      this.busy.set(false);
    }
  }

  protected async confirmed(): Promise<void> {
    const a = this.asking();
    this.asking.set(null);
    if (!a) return;
    this.busy.set(true);
    try {
      await this.move(a.id, a.to);
    } catch (e) {
      this.error.set(e instanceof Error ? e.message : String(e));
    } finally {
      this.busy.set(false);
    }
  }

  protected keep(): void {
    const id = this.ticketId();
    if (id !== null) void this.moves.keep(this.workspaceId(), id).catch((e: unknown) => this.error.set(String(e)));
  }

  private planningChat(id: number): string | null {
    const agents = this.store.workspaces().find((w) => w.id === this.workspaceId())?.agents ?? [];
    return this.planner() ?? plannerOf(agents, id)?.id ?? null;
  }

  /** Asked only when the move loses something: the planning chat, or a "Start after" tie. */
  private question(id: number, to: string): { title: string; body: string; id: number; to: string } | null {
    const ws = this.workspaceId();
    const board = this.board.loadedFor() === ws ? this.board.board() : this.farBoard.twin()?.ws === ws ? this.farBoard.board() : null;
    const all = board?.tickets ?? [];
    const t = all.find((x) => x.id === id) ?? this.ticket();
    // An epic takes its sub-tasks along: ties among them stay.
    const goes = (x: TicketDto): boolean => x.id === id || x.parentId === id;
    const open = all.filter((x) => x.state !== 'done');
    // What a ticket still waits for. An older server names one ticket at most.
    const ties = (m: TicketDto): { id: number | null; label: string }[] =>
      m.waitsFor
        ? m.waitsFor.filter((w) => !w.done).map((w) => ({ id: w.ticketId, label: w.label }))
        : open.filter((x) => x.id === m.startsAfter).map((x) => ({ id: x.id, label: ticketLabel(x) }));
    const moves = (other: number | null): boolean => all.some((m) => goes(m) && m.id === other);
    const waitsFor = [...new Set(open.filter(goes).flatMap(ties).filter((w) => !moves(w.id)).map((w) => w.label))];
    const waiting = open.filter((x) => !goes(x) && ties(x).some((w) => moves(w.id)));
    const chat = this.planningChat(id);
    if (!chat && !waitsFor.length && !waiting.length) return null;
    const body = ['It gets a new number there.'];
    if (chat) body.push('Its planning chat is closed.');
    if (waitsFor.length) body.push(`It waits for ${listed(waitsFor)} and becomes a draft.`);
    if (waiting.length) {
      body.push(`${listed(waiting.map(ticketLabel))} ${waiting.length === 1 ? 'waits for it and becomes a draft' : 'wait for it and become drafts'}.`);
    }
    const p = this.pair()!;
    const label = t ? ticketLabel(t) : `T-${id}`;
    return { title: `Move ${label} to ${to === p.remote ? p.name : 'This Mac'}?`, body: body.join(' '), id, to };
  }

  private async move(id: number, to: string): Promise<void> {
    const ws = this.workspaceId();
    const chat = this.planningChat(id);
    const there = await this.moves.move(ws, id, to);
    const from = { ws, id };
    const next = { ws: there.workspaceId, id: there.id };
    try {
      await this.editor.carryMessage(from, next, chat);
    } finally {
      // The ticket has moved, whatever became of the message.
      // Kept on a service: this page may be gone already, its ticket having left the board.
      this.editor.moved.set({ from, to: next });
    }
  }
}
