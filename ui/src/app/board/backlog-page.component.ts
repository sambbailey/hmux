import { NgTemplateOutlet } from '@angular/common';
import { ChangeDetectionStrategy, Component, DestroyRef, Injector, afterNextRender, computed, effect, inject, input, linkedSignal, output, signal, untracked, viewChild } from '@angular/core';
import { AgentDto, HmuxApi, TicketDto } from '../api.service';
import { ChatFooterComponent, openedWith } from '../chat-footer.component';
import { ChatDrafts, ChatPaneComponent } from '../chat-pane.component';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import { agentLinks, mentionsIn, sendable, withoutAgents } from '../mentions';
import { MessageBoxComponent } from '../message-box.component';
import { WorkspaceStore } from '../workspace-store';
import { BoardService } from './board.service';
import { plannerOf } from './planning';
import { RunsOnComponent } from './runs-on.component';
import { TicketBarComponent } from './ticket-bar.component';
import { TicketEditorService, TicketField } from './ticket-editor.service';
import { TicketFieldsComponent } from './ticket-fields.component';
import { labelFor, autoPlanWords } from './ticket-card.component';
import { TicketMenuComponent } from './ticket-menu.component';
import { NEW_TICKET, TicketTabsService } from './ticket-tabs.service';
import { TicketView, ViewFacts, followView } from './ticket-view';

const errText = (e: unknown): string => (e instanceof Error ? e.message : String(e));

/**
 * A ticket until it starts, on one page with three views (`ticket-view`): the
 * first message, the talk with Claude under one line of the ticket, and the
 * ticket with Claude's box under it. The box and the chat are the same ones
 * throughout, so changing view loses nothing. Starting it swaps in the ticket view.
 */
@Component({
  selector: 'hmx-backlog-page',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ChatFooterComponent, ChatPaneComponent, ConfirmDialogComponent, MessageBoxComponent, NgTemplateOutlet, RunsOnComponent, TicketBarComponent, TicketFieldsComponent, TicketMenuComponent],
  host: { '(keydown)': 'onKey($event)' },
  template: `
    <hmx-ticket-bar [label]="label()" [state]="status()" (closed)="closed.emit()">
      @if (id() !== null) { <hmx-ticket-menu [canQueue]="canQueue()" (queue)="queueForLater()" (remove)="confirmDelete.set(true)" /> }
      <button type="button" class="hmx-gbtn primary" [disabled]="!canStart()" (click)="start()">{{ hasPlan() ? 'Approve and start' : 'Start' }}</button>
    </hmx-ticket-bar>
    <ng-template #note>
      @if (line(); as l) {
        <div class="hmx-dockline" [class.full]="l.full" [attr.role]="l.kind === 'bad' ? 'alert' : 'status'">
          @if (l.kind) { <span class="dot" [attr.data-kind]="l.kind"></span> }
          <span class="t" [title]="l.text">{{ l.text }}</span>
          @if (l.retry) { <button type="button" class="hmx-tb strong" (click)="tryAgain()">Try again</button> }
          @if (agent()) {
            @if (view() === 'ticket') { <button type="button" class="hmx-tb" (click)="ask('planning')">Back to planning</button> }
            @else if (l.kind === 'ready' || l.kind === 'ask') { <button type="button" class="hmx-tb strong" (click)="ask('ticket')">Open ticket</button> }
          }
        </div>
      }
    </ng-template>
    <div class="page" [attr.data-view]="view()">
      @if (view() === 'start') { <h1>What needs to happen?</h1> }
      @if (view() === 'planning') {
        <div class="tline" [class.open]="unfolded()">
          @if (!unfolded()) {
            <span class="tt" [title]="lineTitle()">{{ lineTitle() }}</span>
            <span class="checks">{{ checks() }}</span>
          }
          <button type="button" class="hmx-tb" [attr.aria-expanded]="unfolded()" (click)="toggleTicket()">{{ unfolded() ? 'Close ticket' : 'Open ticket' }}</button>
        </div>
      }
      @if (view() === 'ticket' || (view() === 'planning' && unfolded())) {
        <div class="scroll">
          <hmx-ticket-fields class="doc" [workspaceId]="workspaceId()" [text]="session().text()" [screenshots]="session().screenshots()" [naming]="naming()" [ticket]="shownTicket()" [subtasks]="subtasks()"
            (changed)="edit($event.field, $event.value)" (focused)="onField($event)" (screenshotsChange)="session().setScreenshots($event)" (openMock)="openMock()">
            <hmx-runs-on runsOn [workspaceId]="workspaceId()" [ticketId]="id()" [ticket]="ticket()" [planner]="chatAgentId()" />
          </hmx-ticket-fields>
        </div>
      }
      @if (agent(); as a) {
        <hmx-chat-pane #chat class="talk" [agent]="a" [active]="true" [embedded]="true" [boxOnly]="view() === 'ticket'" [placeholder]="hasPlan() ? 'Ask for a change…' : null"
          [mock]="mockPath() !== null" (openMock)="openMock()" (sent)="messaged()" (draftChange)="onDraft($event)" (scrolledUp)="scrolledUp.set($event)">
          <ng-container [ngTemplateOutlet]="note" />
        </hmx-chat-pane>
      } @else {
        <div class="talk first">
          <div class="in">
            <ng-container [ngTemplateOutlet]="note" />
            <hmx-message-box #box [ownerKey]="boxKey()" [workspaceId]="workspaceId()" [placeholder]="view() === 'start' ? 'Describe it, paste a screenshot, or type @ to add a file or agent' : 'Or plan it with Claude. Type @ to add a file or agent'"
              [takesDrops]="takesDrops" [canSendEmpty]="hasTitle() && !opening()" [agentNeedsWords]="!hasText()" [leaveCmdEnter]="true" (sent)="plan($event.text, $event.files)" (draftChange)="onDraft($event)" />
            <hmx-chat-footer [agent]="null" [voiceKey]="boxKey()" [modes]="false" [held]="held()" (picked)="pick($event.category, $event.value)" />
            <div class="hint mono">⏎ plan with Claude · ⇧⏎ new line</div>
            @if (view() === 'start') { <hmx-runs-on [workspaceId]="workspaceId()" [ticketId]="id()" [ticket]="ticket()" /> }
            @if (view() === 'start') { <button type="button" class="hmx-tb byhand" (click)="writeMyself()">Write it myself</button> }
          </div>
        </div>
      }
    </div>
    @if (confirmDelete()) {
      <hmx-confirm-dialog [title]="'Delete T-' + id() + '?'" body="It is removed from the board." confirmLabel="Delete" [danger]="true"
        (confirmed)="confirmDelete.set(false); remove()" (cancelled)="confirmDelete.set(false)" />
    }
  `,
  styles: `
    :host { flex: 1; min-height: 0; min-width: 0; display: flex; flex-direction: column; container: ticket / inline-size; }
    /* A size container: what opens over the box is measured from the page. */
    .page { --chat-column: 760px; flex: 1; min-height: 0; display: flex; flex-direction: column; container-type: size; }
    .page[data-view='start'] { justify-content: center; }
    h1, .in { box-sizing: border-box; width: 100%; max-width: 800px; margin: 0 auto; padding: 0 20px; }
    h1 { padding-bottom: 20px; color: var(--text); font-size: calc(22px * var(--text-scale, 1)); font-weight: 600; line-height: 1.3; }
    .in { position: relative; }
    /* The lists open over the box, not over the line above it. */
    hmx-message-box { position: relative; }
    /* The box is half way down here, so there is less room over it. */
    [data-view='start'] hmx-message-box { --menu-room: max(120px, 50cqh - 165px); }
    .tline { flex: none; display: flex; align-items: center; gap: 12px; height: 44px; padding: 0 12px 0 16px; border-bottom: 1px solid var(--hairline); background: var(--surface); }
    .tline.open { border-bottom: 0; }
    .tline .tt { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text); font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; }
    .checks { flex: none; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .tline .hmx-tb { margin-left: auto; }
    .scroll { flex: 1; min-height: 0; overflow-y: auto; scrollbar-gutter: stable both-edges; }
    [data-view='planning'] > .scroll { flex: 0 1 auto; max-height: 50%; border-bottom: 1px solid var(--hairline); background: var(--surface); }
    .doc { box-sizing: border-box; width: 100%; max-width: 800px; margin: 0 auto; padding: 32px 20px; }
    [data-view='planning'] .doc { padding-top: 8px; padding-bottom: 24px; }
    hmx-chat-pane.talk { padding: 0 20px 8px; }
    .first { flex: none; padding-bottom: 8px; }
    [data-view='planning'] > .first { margin-top: auto; }
    .hint { margin-top: 6px; min-height: 26px; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); text-align: right; user-select: none; -webkit-user-select: none; }
    .byhand { margin: 16px 0 0 -8px; }
    h1, .tline, .scroll { animation: fade 160ms var(--ease); }
    @keyframes fade { from { opacity: 0; } }
    @media (prefers-reduced-motion: reduce) { h1, .tline, .scroll { animation: none; } }
    @container ticket (max-width: 640px) {
      h1, .in { padding-left: 12px; padding-right: 12px; }
      hmx-chat-pane.talk { padding-left: 12px; padding-right: 12px; }
      .doc { padding: 20px 16px 24px; }
      .checks { display: none; }
    }
  `,
})
export class BacklogPageComponent {
  private readonly api = inject(HmuxApi);
  private readonly store = inject(WorkspaceStore);
  private readonly tabs = inject(TicketTabsService);
  private readonly editor = inject(TicketEditorService);
  private readonly drafts = inject(ChatDrafts);
  private readonly board = inject(BoardService);
  private readonly injector = inject(Injector);

  readonly workspaceId = input.required<string>();
  /** 0 while there is no ticket yet. */
  readonly ticketId = input.required<number>();
  /** The ticket as the board has it; null until it does. */
  readonly ticket = input<TicketDto | null>(null);
  /** The bar's close. */
  readonly closed = output<void>();

  private readonly fields = viewChild(TicketFieldsComponent);
  private readonly box = viewChild<MessageBoxComponent>('box');
  private readonly chat = viewChild<ChatPaneComponent>('chat');

  /** The saved mock as `ticketDetail` last gave it: the board's ticket never has one. */
  private readonly mockOf = signal<{ ws: string; id: number; path: string } | null>(null);
  /** This page's ticket's mock; null while unknown or for another ticket. */
  protected readonly mockPath = computed<string | null>(() => {
    const m = this.mockOf();
    return m && m.ws === this.workspaceId() && m.id === this.id() ? m.path : null;
  });
  /** The board's ticket with its mock, for the fields' Open mock link. */
  protected readonly shownTicket = computed<TicketDto | null>(() => {
    const t = this.ticket();
    return t ? { ...t, mockPath: this.mockPath() } : null;
  });

  protected readonly session = computed(() => {
    const ws = this.workspaceId();
    const id = this.ticketId();
    return untracked(() => this.editor.session(ws, id));
  });
  /** The ticket's number, as soon as it has one. */
  protected readonly id = computed(() => this.session().id());
  protected readonly boxKey = computed(() => {
    const ws = this.workspaceId();
    const id = this.ticketId();
    return untracked(() => this.tabs.keyOf(ws, id));
  });

  protected readonly subtasks = signal<TicketDto[]>([]);
  protected readonly confirmDelete = signal(false);
  protected readonly opening = signal(false);
  /** Claude's box, whichever is there, holds something unsent. */
  protected readonly unsent = signal(false);
  protected readonly scrolledUp = signal(false);
  private readonly editing = signal(false);
  /** The owner chose to write the ticket themselves. */
  private readonly byHand = signal(false);
  /** The view the owner asked for; until a message goes out or a turn ends. */
  private readonly asked = signal<'planning' | 'ticket' | null>(null);
  /** The ticket's fields are open over the chat. */
  protected readonly unfolded = signal(false);
  /** A message is on its way: Claude doesn't show as working yet. */
  private readonly sending = signal(false);
  /** What the board's settings open a planner with, and what the owner picked instead. */
  private readonly defaults = signal<{ model: string | null; effort: string | null }>({ model: null, effort: null });
  private readonly picks = computed(() => (this.drafts.rev(), this.drafts.picks(this.boxKey())));
  protected readonly held = computed(() => ({ ...this.defaults(), ...this.picks() }));
  protected readonly takesDrops = (): boolean => !this.board.visible();
  private readonly acting = signal(false);
  /** The last action's failure. */
  private readonly error = signal('');
  /** Planning didn't get going; Try again plans. */
  private readonly planFailed = signal(false);
  /** Start had to wait; what the board said. */
  private readonly queued = signal('');
  /** The stopgap title of a ticket Claude is about to name, before the board has it. */
  private readonly stopgap = signal<string | null>(null);
  private readonly detailPlanner = signal<string | null>(null);
  private readonly detailLoaded = signal(false);
  private readonly opened = signal<string | null>(null);

  protected readonly label = computed(() => {
    const id = this.id();
    return id === null ? '' : labelFor(id, this.ticket());
  });
  protected readonly hasPlan = computed(() => !!this.ticket()?.plan.length);
  protected readonly hasTitle = computed(() => !!this.session().text().title.trim());
  protected readonly naming = computed(() => {
    const t = this.ticket();
    const title = this.session().text().title;
    if (this.planFailed()) return false;
    return t ? !!t.naming && title === t.title : this.stopgap() === title;
  });
  protected readonly status = computed(() => {
    if (this.id() === null) return 'New ticket';
    const t = this.ticket();
    if (t?.moving) return `${t.moving.out ? 'Moving to' : 'Arriving from'} ${t.moving.machine}`;
    if (t?.autoPlan) {
      // The open board may be another workspace's, with the same ids.
      const tickets = this.board.loadedFor() === this.workspaceId() ? this.board.board()?.tickets : undefined;
      return autoPlanWords(t, tickets?.find((x) => x.id === t.startsAfter));
    }
    return t && !t.proposed ? 'Queued' : 'Saved draft';
  });
  protected readonly canQueue = computed(() => !!this.ticket()?.proposed && !this.hasPlan() && !this.busy());

  private readonly agents = computed(() => this.store.workspaces().find((w) => w.id === this.workspaceId())?.agents ?? []);
  protected readonly agent = computed<AgentDto | null>(() => {
    const ticket = this.id();
    if (ticket === null || this.opening()) return null;
    const id = this.opened() ?? this.detailPlanner() ?? plannerOf(this.agents(), ticket)?.id;
    if (!id) return null;
    // Just opened, and not in the workspace's list yet.
    return this.agents().find((a) => a.id === id) ?? ({ id, name: 'Planning', status: 'running', kind: 'acp', planOf: `T-${ticket}` } as AgentDto);
  });
  /** The planning chat on this page, if there is one. */
  readonly chatAgentId = computed(() => this.agent()?.id ?? null);
  /** Claude is on a turn, or waits for an answer in one. */
  private readonly busy = computed(() => ['running', 'needs_you'].includes(this.agent()?.status ?? ''));
  /** Words in the fields; screenshots alone don't make a ticket. */
  protected readonly hasText = computed(() => Object.values(this.session().text()).some((v) => v.trim()));
  private readonly facts = computed<ViewFacts>(() => ({
    hasTicket: this.id() !== null,
    hasWords: this.hasText() || this.session().screenshots().length > 0,
    byHand: this.byHand(),
    opening: this.opening(),
    planner: this.agent() !== null,
    working: this.busy() || this.sending(),
    hasPlan: this.hasPlan(),
    unsent: this.unsent(),
    scrolledUp: this.scrolledUp(),
    editing: this.editing(),
    asked: this.asked(),
  }));
  protected readonly view = linkedSignal<ViewFacts, TicketView>({ source: this.facts, computation: (f, was) => followView(was, f) });
  protected readonly lineTitle = computed(() => (this.naming() ? '' : this.session().text().title.trim()) || 'Naming…');
  protected readonly checks = computed(() => {
    const n = this.session().text().acceptance.split('\n').filter((l) => l.trim()).length;
    return n === 0 ? 'No checks yet' : n === 1 ? '1 check' : `${n} checks`;
  });
  protected readonly canStart = computed(() => this.hasTitle() && !this.acting() && !this.opening() && !this.queued() && !this.ticket()?.moving && this.agent()?.status !== 'running');

  /** What went wrong or is under way, and how the plan stands. */
  protected readonly line = computed<{ kind: 'run' | 'ask' | 'ready' | 'bad' | ''; text: string; retry: boolean; full?: boolean } | null>(() => {
    const s = this.session();
    if (s.state() === 'failed') return { kind: 'bad', text: s.error(), retry: true };
    if (this.opening()) return { kind: 'run', text: 'Starting Claude', retry: false };
    if (this.planFailed()) return { kind: 'bad', text: 'Claude couldn’t start. Your ticket is saved.', retry: true };
    if (this.error()) return { kind: 'bad', text: this.error(), retry: false };
    if (this.queued()) return { kind: '', text: this.queued(), retry: false };
    const t = this.ticket();
    const a = this.agent();
    const asking = t?.autoPlan === 'asking';
    // hmux's plan waits for the owner: the line says why.
    const why = t?.autoPlan === 'ready' && t.autoPlanWhy ? { kind: 'ask' as const, text: t.autoPlanWhy, retry: false, full: true } : null;
    // The chat's card has the planner's question. Without the chat, only the page can say it.
    if (!a) return asking && t.autoPlanQuestion ? { kind: 'ask', text: t.autoPlanQuestion, retry: false, full: true } : why;
    if (asking && !this.sending()) return this.view() === 'ticket' ? { kind: 'ask', text: 'Claude has a question', retry: false } : null;
    if (this.busy() || this.sending()) {
      // The chat says so itself where it shows.
      if (this.view() !== 'ticket') return null;
      return a.status === 'needs_you' ? { kind: 'ask', text: 'Claude has a question', retry: false } : { kind: 'run', text: 'Claude is working', retry: false };
    }
    return why ?? (this.hasPlan() ? { kind: 'ready', text: 'Plan ready', retry: false } : null);
  });

  constructor() {
    effect(() => {
      const t = this.ticket();
      const s = this.session();
      if (t) untracked(() => s.sync(t));
    });
    effect(() => {
      const ws = this.workspaceId();
      const id = this.id();
      untracked(() => void this.load(ws, id));
    });
    effect(() => {
      const ws = this.workspaceId();
      const text = (v: unknown): string | null => (typeof v === 'string' && v ? v : null);
      this.api.boardConfigGet(ws).then(({ effective: c }) => this.defaults.set({ model: text(c['planner_model']), effort: text(c['planner_effort']) }), () => {});
    });
    // Claude is at it, or done: what was asked for before that no longer holds.
    let wasBusy = false;
    effect(() => {
      const busy = this.busy();
      if (busy) this.sending.set(false);
      else if (wasBusy) this.asked.set(null);
      wasBusy = busy;
    });
    // WebKit sends no blur for a field that is taken away with the caret in it.
    effect(() => {
      if (!this.fields()) untracked(() => this.onField(null));
    });
    // Opened to plan (⌘K): plan, once it's known there is no planner yet.
    effect(() => {
      const ws = this.workspaceId();
      const id = this.ticketId();
      if (!this.tabs.wantsPlan(ws, id) || (id !== NEW_TICKET && !this.detailLoaded())) return;
      untracked(() => {
        this.tabs.clearPlan(ws, id);
        if (!this.agent()) this.planFromBox();
      });
    });
    const off = this.api.onBoardChanged((e) => {
      if (e.workspaceId === this.workspaceId()) void this.load(this.workspaceId(), this.id());
    });
    afterNextRender(() => {
      if (this.ticketId() === NEW_TICKET && !this.opening()) this.focusTitle();
    });
    inject(DestroyRef).onDestroy(() => {
      void off.then((f) => f());
      // Off screen: nothing holds the caret, and what's typed is saved.
      this.session().focus(null);
    });
  }

  /** The caret where writing starts: the title, or the message box while there is none. */
  focusTitle(): void {
    const fields = this.fields();
    if (fields) fields.focusTitle();
    else this.focusTalk();
  }

  private focusTalk(): void {
    (this.chat() ?? this.box())?.focus();
  }

  private afterRender(fn: () => void): void {
    afterNextRender(fn, { injector: this.injector });
  }

  /** Open ticket, once there is a plan, or Back to planning. */
  protected ask(view: 'planning' | 'ticket'): void {
    this.asked.set(view);
    this.unfolded.set(false);
    this.afterRender(() => this.focusTalk());
  }

  /** The ticket line's button. Before there is a plan the ticket opens over the chat. */
  protected toggleTicket(): void {
    if (this.hasPlan() && !this.unfolded()) this.ask('ticket');
    else this.unfolded.update((v) => !v);
  }

  /** From the first message to the fields, taking along what was said. */
  protected writeMyself(): void {
    const { text, files } = this.box()!.take();
    this.byHand.set(true);
    if (text || files.length) this.editor.keepMessage(this.workspaceId(), this.id() ?? NEW_TICKET, text, files);
    this.afterRender(() => this.fields()?.focusTitle());
  }

  protected pick(category: 'model' | 'thought_level', value: string): void {
    this.drafts.setPicks(this.boxKey(), { ...this.picks(), [category === 'model' ? 'model' : 'effort']: value });
  }

  protected onDraft(unsent: boolean): void {
    this.unsent.set(unsent);
    // Typed on, or it came back.
    if (unsent) this.sending.set(false);
  }

  private async load(ws: string, id: number | null): Promise<void> {
    if (id === null) return;
    try {
      const d = await this.api.ticketDetail(ws, id);
      if (id !== this.id() || ws !== this.workspaceId()) return;
      this.mockOf.set(d.ticket.mockPath ? { ws, id, path: d.ticket.mockPath } : null);
      this.detailPlanner.set(d.planAgent ?? null);
      this.detailLoaded.set(true);
      if (d.ticket.subtaskIds?.length) {
        const b = await this.api.boardState(ws);
        this.subtasks.set(b.tickets.filter((t) => t.parentId === id));
      } else this.subtasks.set([]);
    } catch (e) {
      console.warn(errText(e));
    }
  }

  protected onField(field: TicketField | null): void {
    this.editing.set(field !== null);
    this.session().focus(field);
  }

  protected edit(field: TicketField, value: string): void {
    this.session().set(field, value);
    this.queued.set('');
    this.error.set('');
  }

  private planFromBox(): void {
    const key = this.boxKey();
    void this.plan(this.drafts.get(key).trim(), this.drafts.files(key));
  }

  /** Save the ticket, open Claude on it, then send the message, unless it became the ticket. */
  protected async plan(message: string, files: string[]): Promise<void> {
    const s = this.session();
    const words = this.hasText();
    if (this.opening() || (!words && !withoutAgents(message) && !files.length)) return;
    const ws = this.workspaceId();
    const key = this.boxKey();
    const wasBrief = s.id() === null && !words;
    this.box()?.cutVoice();
    this.opening.set(true);
    this.planFailed.set(false);
    this.error.set('');
    this.queued.set('');
    // Only what went: the owner may be typing the next thing already.
    const sent = (text: string, gone: string[]): void => {
      const now = this.drafts.get(key).trim();
      this.drafts.set(key, now.startsWith(text) ? now.slice(text.length).trimStart() : now);
      this.drafts.setFiles(key, this.drafts.files(key).filter((f) => !gone.includes(f)));
    };
    const agents = agentLinks(message);
    try {
      const id = await s.createForPlan(message, files);
      if (wasBrief) {
        this.stopgap.set(s.text().title);
        sent(message, files);
        // The agents stay until Claude is there to get them.
        if (agents) this.drafts.set(key, [agents, this.drafts.get(key)].filter(Boolean).join(' '));
      }
      // Nothing to say but files and agents: Claude gets them with the ticket, not after its first turn.
      const text = wasBrief || !withoutAgents(message) ? '' : message;
      const extras = wasBrief ? [] : files;
      const first = text
        ? null
        : await this.copied({ workspaceId: ws }, agents)
            .then((c) => [...extras, ...new Set(mentionsIn(c.text).map((m) => m.ref))])
            .catch(() => null);
      const extra = { ...this.picks(), ...(first?.length ? { files: first } : {}) };
      const planner = await (Object.keys(extra).length ? this.api.ticketPlanOpen(ws, id, extra) : this.api.ticketPlanOpen(ws, id));
      openedWith(planner, this.held());
      if (text) {
        await this.copied({ agentId: planner }, text)
          .then((m) => {
            const all = [...files, ...m.images.filter((i) => !files.includes(i))];
            return m.mentions.length ? this.api.acpPrompt(planner, m.text, all, m.mentions) : this.api.acpPrompt(planner, m.text, all);
          })
          .catch(() => this.leave(planner, text, files));
      } else if (!first) this.leave(planner, agents, extras);
      if (!wasBrief) sent(message, files);
      else sent(agents, []);
      // What was typed while Claude started goes on in the chat box, which takes over now.
      this.drafts.set(planner, [this.drafts.get(planner), this.drafts.get(key)].filter(Boolean).join('\n\n'));
      this.drafts.setFiles(planner, [...this.drafts.files(planner), ...this.drafts.files(key)]);
      this.drafts.set(key, '');
      this.drafts.setFiles(key, []);
      this.opened.set(planner);
    } catch {
      this.planFailed.set(true);
    } finally {
      this.opening.set(false);
    }
  }

  /** Claude is there but didn't take it: it waits in the chat box. */
  private leave(planner: string, text: string, files: string[]): void {
    this.drafts.set(planner, text);
    this.drafts.setFiles(planner, files);
  }

  /** The message with each agent it mentions copied as its chat is now. */
  private copied(to: { agentId: string } | { workspaceId: string }, text: string) {
    return sendable(text, (id, name) =>
      this.api.chatCopy(to, id, name).catch((e: unknown) => {
        this.error.set(`Couldn’t read ${name}’s chat`);
        throw e;
      }),
    );
  }

  protected tryAgain(): void {
    if (this.planFailed()) this.planFromBox();
    else void this.session().flush();
  }

  /** A message is going to Claude: a queued ticket must not start in the middle of it. */
  protected messaged(): void {
    const id = this.id();
    this.queued.set('');
    this.error.set('');
    this.asked.set(null);
    if (!this.busy()) this.sending.set(true);
    // An answer to the planner is not a takeover: the ticket stays queued.
    const t = this.ticket();
    if (id !== null && t?.proposed === false && t.autoPlan !== 'asking') void this.api.ticketPark(this.workspaceId(), id).catch(() => {});
  }

  private async act(fn: (ws: string, id: number) => Promise<string | null | void>): Promise<void> {
    if (this.acting()) return;
    this.acting.set(true);
    this.error.set('');
    try {
      const id = await this.session().flush();
      if (id === null || this.session().state() === 'failed') return;
      this.queued.set((await fn(this.workspaceId(), id)) || '');
    } catch (e) {
      this.error.set(errText(e));
    } finally {
      this.acting.set(false);
    }
  }

  protected start(): void {
    if (!this.canStart()) return;
    this.keepUnsent();
    void this.act((ws, id) => (this.hasPlan() ? this.api.ticketPlanApprove(ws, id) : this.api.ticketStart(ws, id)));
  }

  /** The agent gets what Claude was never sent, as part of the ticket. */
  private keepUnsent(): void {
    const id = this.id() ?? NEW_TICKET;
    if (!this.unsent()) return;
    const { text, files } = (this.agent() ? this.chat()!.takeDraft() : this.box()?.take()) ?? { text: '', files: [] };
    this.editor.keepMessage(this.workspaceId(), id, text, files);
  }

  protected queueForLater(): void {
    void this.act((ws, id) => this.api.ticketReady(ws, id));
  }

  protected async remove(): Promise<void> {
    const ws = this.workspaceId();
    const id = this.id();
    if (id === null) return;
    try {
      await this.api.ticketDelete(ws, id);
      this.editor.discard(ws, id);
    } catch (e) {
      this.error.set(errText(e));
    }
  }

  protected openMock(): void {
    const id = this.id();
    if (id === null) return;
    this.error.set('');
    this.api.openTicketMock(this.workspaceId(), id).catch((e: unknown) => this.error.set(errText(e)));
  }

  /** ⌘↵ presses the primary button from anywhere on the page, but never over an unsent message. */
  protected onKey(e: KeyboardEvent): void {
    if (e.key === 'Escape' && !e.defaultPrevented && !e.isComposing && this.view() === 'planning' && this.unfolded() && (e.target as Element).closest('.tline, .scroll')) {
      e.preventDefault();
      e.stopPropagation();
      this.unfolded.set(false);
      this.afterRender(() => this.focusTalk());
      return;
    }
    if (e.defaultPrevented || !(e.metaKey || e.ctrlKey) || e.key !== 'Enter' || e.isComposing || e.keyCode === 229 || this.confirmDelete()) return;
    e.preventDefault();
    if (!this.unsent()) this.start();
  }
}
