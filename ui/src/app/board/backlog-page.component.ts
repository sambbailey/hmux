import { ChangeDetectionStrategy, Component, DestroyRef, Injector, afterNextRender, computed, effect, inject, input, output, signal, untracked, viewChild } from '@angular/core';
import { AgentDto, HmuxApi, TicketDto } from '../api.service';
import { ChatDrafts, ChatPaneComponent } from '../chat-pane.component';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import { WorkspaceStore } from '../workspace-store';
import { PlanBoxComponent } from './plan-box.component';
import { plannerOf } from './planning';
import { TicketBarComponent } from './ticket-bar.component';
import { TicketEditorService, TicketField } from './ticket-editor.service';
import { TicketFieldsComponent } from './ticket-fields.component';
import { TicketMenuComponent } from './ticket-menu.component';
import { NEW_TICKET, TicketTabsService } from './ticket-tabs.service';

const errText = (e: unknown): string => (e instanceof Error ? e.message : String(e));

import { labelFor } from './ticket-card.component';
/**
 * A ticket until it starts, on one page (one-page ticket, frames A to A5): the
 * ticket itself, always editable, with Claude's box under it. Blank, saved,
 * being planned and ready to approve are the same page; only what is written
 * grows. Starting it swaps in the ticket view.
 */
@Component({
  selector: 'hmx-backlog-page',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ChatPaneComponent, ConfirmDialogComponent, PlanBoxComponent, TicketBarComponent, TicketFieldsComponent, TicketMenuComponent],
  host: { '(keydown)': 'onKey($event)' },
  template: `
    <hmx-ticket-bar [label]="label()" [state]="status()" (closed)="closed.emit()">
      @if (id() !== null) { <hmx-ticket-menu [canQueue]="canQueue()" (queue)="queueForLater()" (remove)="confirmDelete.set(true)" /> }
      <button type="button" class="hmx-gbtn primary" [disabled]="!canStart()" (click)="start()">{{ hasPlan() ? 'Approve and start' : 'Start' }}</button>
    </hmx-ticket-bar>
    <div class="page">
      <div class="scroll">
        <hmx-ticket-fields class="doc" [text]="session().text()" [screenshots]="session().screenshots()" [naming]="naming()" [ticket]="ticket()" [subtasks]="subtasks()"
          (changed)="edit($event.field, $event.value)" (focused)="onFocus($event)" (screenshotsChange)="session().setScreenshots($event)" (openMock)="openMock()" />
      </div>
      <div class="hmx-dock">
        <div class="in">
          @if (line(); as l) {
            <div class="hmx-dockline" [attr.role]="l.kind === 'bad' ? 'alert' : 'status'">
              @if (l.kind) { <span class="dot" [attr.data-kind]="l.kind"></span> }
              <span class="t" [title]="l.text">{{ l.text }}</span>
              @if (l.retry) { <button type="button" class="hmx-tb strong" (click)="tryAgain()">Try again</button> }
            </div>
          }
          @if (agent(); as a) {
            <hmx-chat-pane #chat layout="dock" [agent]="a" [active]="true" [embedded]="true" [placeholder]="hasPlan() ? 'Ask for a change' : 'Message Claude'" [readyLine]="readyLine()" [foldReply]="editing()"
              (sent)="messaged()" (draftChange)="unsent.set($event)" />
          } @else {
            <hmx-plan-box [ownerKey]="boxKey()" [hasTitle]="hasTitle()" [busy]="opening()" (plan)="plan($event.message, $event.files)" (hasTextChange)="unsent.set($event)" />
          }
        </div>
      </div>
    </div>
    @if (confirmDelete()) {
      <hmx-confirm-dialog [title]="'Delete T-' + id() + '?'" body="It is removed from the board." confirmLabel="Delete" [danger]="true"
        (confirmed)="confirmDelete.set(false); remove()" (cancelled)="confirmDelete.set(false)" />
    }
  `,
  styles: `
    :host { flex: 1; min-height: 0; min-width: 0; display: flex; flex-direction: column; container: ticket / inline-size; }
    /* A size container: the reply and the chat take at most 40% of it. */
    .page { flex: 1; min-height: 0; display: flex; flex-direction: column; container-type: size; }
    .scroll { flex: 1; min-height: 0; overflow-y: auto; scrollbar-gutter: stable both-edges; }
    .doc { box-sizing: border-box; width: 100%; max-width: 720px; margin: 0 auto; padding: 40px 20px 32px; }
    .in { width: 100%; max-width: 720px; box-sizing: border-box; margin: 0 auto; padding: 0 6px; }
    @container ticket (max-width: 640px) {
      .doc { padding: 20px 16px 24px; }
      .in { padding: 0; }
    }
  `,
})
export class BacklogPageComponent {
  private readonly api = inject(HmuxApi);
  private readonly store = inject(WorkspaceStore);
  private readonly tabs = inject(TicketTabsService);
  private readonly editor = inject(TicketEditorService);
  private readonly drafts = inject(ChatDrafts);

  readonly workspaceId = input.required<string>();
  /** 0 while there is no ticket yet. */
  readonly ticketId = input.required<number>();
  /** The ticket as the board has it; null until it does. */
  readonly ticket = input<TicketDto | null>(null);
  /** The bar's close. */
  readonly closed = output<void>();

  private readonly fields = viewChild.required(TicketFieldsComponent);
  private readonly box = viewChild(PlanBoxComponent);
  private readonly chat = viewChild<ChatPaneComponent>('chat');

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
  /** The owner is in the middle of editing the ticket. */
  protected readonly editing = signal(false);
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
    return t && !t.proposed ? 'Queued' : 'Saved draft';
  });
  protected readonly canQueue = computed(() => !!this.ticket()?.proposed && !this.hasPlan() && !['running', 'needs_you'].includes(this.agent()?.status ?? ''));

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
  protected readonly canStart = computed(() => this.hasTitle() && !this.acting() && !this.opening() && !this.queued() && this.agent()?.status !== 'running');

  /** What went wrong or is under way; with a chat below, waiting for a slot reads on its own line. */
  protected readonly line = computed<{ kind: 'run' | 'bad' | ''; text: string; retry: boolean } | null>(() => {
    const s = this.session();
    if (s.state() === 'failed') return { kind: 'bad', text: s.error(), retry: true };
    if (this.opening()) return { kind: 'run', text: 'Starting Claude', retry: false };
    if (this.planFailed()) return { kind: 'bad', text: 'Claude couldn’t start. Your ticket is saved.', retry: true };
    if (this.error()) return { kind: 'bad', text: this.error(), retry: false };
    return this.queued() && !this.agent() ? { kind: '', text: this.queued(), retry: false } : null;
  });
  protected readonly readyLine = computed(() => this.queued() || (this.hasPlan() ? 'Plan ready' : ''));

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
    const injector = inject(Injector);
    afterNextRender(() => {
      if (this.ticketId() === NEW_TICKET && !this.opening()) this.fields().focusTitle();
    }, { injector });
    inject(DestroyRef).onDestroy(() => {
      void off.then((f) => f());
      // Off screen: nothing holds the caret, and what's typed is saved.
      this.session().focus(null);
    });
  }

  focusTitle(): void {
    this.fields().focusTitle();
  }

  private async load(ws: string, id: number | null): Promise<void> {
    if (id === null) return;
    try {
      const d = await this.api.ticketDetail(ws, id);
      if (id !== this.id()) return;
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

  protected edit(field: TicketField, value: string): void {
    this.session().set(field, value);
    this.editing.set(true);
    this.queued.set('');
    this.error.set('');
  }

  protected onFocus(field: TicketField | null): void {
    this.session().focus(field);
    if (field === null) this.editing.set(false);
  }

  private planFromBox(): void {
    const key = this.boxKey();
    void this.plan(this.drafts.get(key).trim(), this.drafts.files(key));
  }

  /** Save the ticket, open Claude on it, then send the message, unless it became the ticket. */
  protected async plan(message: string, files: string[]): Promise<void> {
    const s = this.session();
    const words = Object.values(s.text()).some((v) => v.trim());
    if (this.opening() || (!words && !message)) return;
    const ws = this.workspaceId();
    const key = this.boxKey();
    const wasBrief = s.id() === null && !words;
    this.opening.set(true);
    this.planFailed.set(false);
    this.error.set('');
    this.queued.set('');
    // Only what went: the owner may be typing the next thing already.
    const sent = (): void => {
      const now = this.drafts.get(key).trim();
      this.drafts.set(key, now.startsWith(message) ? now.slice(message.length).trimStart() : now);
      this.drafts.setFiles(key, this.drafts.files(key).filter((f) => !files.includes(f)));
    };
    try {
      const id = await s.createForPlan(message, files);
      if (wasBrief) {
        this.stopgap.set(s.text().title);
        sent();
      }
      const planner = await this.api.ticketPlanOpen(ws, id);
      if (!wasBrief && (message || files.length)) {
        await this.api.acpPrompt(planner, message, files).catch(() => {
          // Claude is there but didn't take it: it waits in the chat box.
          this.drafts.set(planner, message);
          this.drafts.setFiles(planner, files);
        });
        sent();
      }
      // What was typed while Claude started goes on in the chat box, which takes over now.
      const rest = [this.drafts.get(planner), this.drafts.get(key)].filter(Boolean).join('\n\n');
      this.drafts.set(planner, rest);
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

  protected tryAgain(): void {
    if (this.planFailed()) this.planFromBox();
    else void this.session().flush();
  }

  /** A message is going to Claude: a queued ticket must not start in the middle of it. */
  protected messaged(): void {
    const id = this.id();
    this.queued.set('');
    if (id !== null && this.ticket()?.proposed === false) void this.api.ticketPark(this.workspaceId(), id).catch(() => {});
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
    const key = this.boxKey();
    const { text, files } = this.agent() ? this.chat()!.takeDraft() : { text: this.drafts.get(key).trim(), files: this.drafts.files(key) };
    this.drafts.set(key, '');
    this.drafts.setFiles(key, []);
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
    if (id !== null) this.api.openTicketMock(this.workspaceId(), id).catch((e: unknown) => this.error.set(errText(e)));
  }

  /** ⌘↵ presses the primary button from anywhere on the page, but never over an unsent message. */
  protected onKey(e: KeyboardEvent): void {
    if (e.defaultPrevented || !(e.metaKey || e.ctrlKey) || e.key !== 'Enter' || e.isComposing || e.keyCode === 229 || this.confirmDelete()) return;
    e.preventDefault();
    if (!this.unsent()) this.start();
  }
}
