import { Component, input } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { AgentDto, HmuxApi, TicketDto, TicketEventDto } from '../api.service';
import { ChatPaneComponent } from '../chat-pane.component';
import { PlanPanelComponent } from './plan-panel.component';

@Component({ selector: 'hmx-chat-pane', template: '' })
class StubChat {
  agent = input.required<AgentDto>();
  readOnly = input(false);
  active = input(true);
  embedded = input(false);
}

function ticket(over: Partial<TicketDto> = {}): TicketDto {
  return {
    id: 4, title: 'Fix it', description: '', acceptance: '', state: 'backlog', subStatus: null, position: 0,
    blockedKind: null, blockedDetail: null, createdByLabel: null, proposed: false, progress: null, behindBase: false,
    createdMs: 0, updatedMs: 0, agentId: null, branch: null, diffStat: null, checksFailing: false, retries: 0, design: '', plan: [], planApprovedMs: null, planChange: null, planStage: 'talk', ...over,
  };
}

const edit = (id: number, before: object, after: object): TicketEventDto => ({ id, ms: id, kind: 'plan_edit', payload: { before, after } });
const text = (title: string, acceptance = '') => ({ title, description: '', acceptance });

async function setup(events: TicketEventDto[], t = ticket(), undo = vi.fn(async () => {}), ticketPlanApprove = vi.fn(async (): Promise<string | null> => null)) {
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { ticketPlanUndo: undo, ticketPlanApprove } }] });
  TestBed.overrideComponent(PlanPanelComponent, { remove: { imports: [ChatPaneComponent] }, add: { imports: [StubChat] } });
  const f = TestBed.createComponent(PlanPanelComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.componentRef.setInput('ticket', t);
  f.componentRef.setInput('agentId', 'pl');
  f.componentRef.setInput('events', events);
  f.detectChanges();
  await f.whenStable();
  return { f, el: f.nativeElement as HTMLElement, undo, ticketPlanApprove };
}

const rows = (el: HTMLElement) => [...el.querySelectorAll('.change')].map((r) => r.querySelector('.what')?.textContent?.trim());

describe('PlanPanelComponent', () => {
  it('lists the chat\'s changes that are not undone, newest first', async () => {
    const { el } = await setup([
      edit(1, text('A'), text('B')),
      edit(2, text('B', ''), text('B', '- x')),
      { id: 3, ms: 3, kind: 'plan_subtask', payload: { id: 7 } },
      { id: 4, ms: 4, kind: 'plan_undone', payload: { event: 1 } },
    ]);
    expect(el.querySelector('.changes-title')?.textContent?.trim()).toBe('Changes from chat');
    expect(rows(el)).toEqual(['Added sub-task T-7', 'Changed acceptance']);
  });

  it('Undo calls ticketPlanUndo with the event', async () => {
    const { f, el, undo } = await setup([edit(2, text('A'), text('B'))]);
    (el.querySelector('.change button') as HTMLButtonElement).click();
    await f.whenStable();
    expect(undo).toHaveBeenCalledWith('w1', 4, 2);
  });

  it('a refused undo shows why', async () => {
    const { f, el } = await setup([edit(2, text('A'), text('B'))], ticket(), vi.fn(async () => { throw new Error('T-4 changed since; undo it by hand'); }));
    (el.querySelector('.change button') as HTMLButtonElement).click();
    await f.whenStable();
    f.detectChanges();
    expect(el.querySelector('.change-error')?.textContent).toContain('changed since');
  });

  it('the chat is read-only once the ticket has left Backlog, and so are the changes', async () => {
    const { f, el } = await setup([edit(2, text('A'), text('B'))], ticket({ state: 'in_progress' }));
    const chat = f.debugElement.query((d) => d.name === 'hmx-chat-pane').componentInstance as StubChat;
    expect(chat.readOnly()).toBe(true);
    expect(chat.agent().id).toBe('pl');
    expect(el.querySelector('.change button')).toBeNull();
  });

  it('the chat never becomes the focused or last tab', async () => {
    const { f } = await setup([]);
    const chat = f.debugElement.query((d) => d.name === 'hmx-chat-pane').componentInstance as StubChat;
    expect(chat.active()).toBe(false);
  });

  it('labels each Undo with what it undoes', async () => {
    const { el } = await setup([edit(2, text('A'), text('B'))]);
    expect(el.querySelector('.change button')?.getAttribute('aria-label')).toBe('Undo: Changed title');
  });

  it('header says what it is and can hide the chat; the chat is embedded', async () => {
    const { f, el } = await setup([]);
    expect(el.querySelector('.plan-head')?.textContent?.replace(/\s+/g, ' ').trim()).toContain('Planning with Claude');
    const chat = f.debugElement.query((d) => d.name === 'hmx-chat-pane').componentInstance as StubChat;
    expect(chat.embedded()).toBe(true);
    let closed = 0;
    f.componentInstance.closed.subscribe(() => closed++);
    (el.querySelector('button[aria-label="Hide chat"]') as HTMLButtonElement).click();
    expect(closed).toBe(1);
  });
  describe('side card (Backlog)', () => {
    const plan = [{ n: 1, title: 'Do it', files: ['a.rs'], newFiles: [], check: '', sub: null, status: 'pending', note: '' }] as any;

    it('backlog_drawer_shows_approve', async () => {
      const { f, el, ticketPlanApprove } = await setup([], ticket({ design: 'The **design**', plan }));
      expect(el.querySelector('.sc .t-title')?.textContent).toContain('Fix it');
      expect(el.querySelector('.sc .md strong')?.textContent).toBe('design');
      expect(el.querySelector('.sc hmx-plan-steps')).toBeTruthy();
      const b = el.querySelector('.approve') as HTMLButtonElement;
      expect(b.disabled).toBe(false);
      b.click();
      await f.whenStable();
      expect(ticketPlanApprove).toHaveBeenCalledWith('w1', 4);
    });

    it('Approve waits for a plan', async () => {
      expect(((await setup([])).el.querySelector('.approve') as HTMLButtonElement).disabled).toBe(true);
    });

    it('a queue message is shown, not an error', async () => {
      const { f, el } = await setup([], ticket({ plan }), undefined, vi.fn(async () => 'Waiting for a free slot'));
      (el.querySelector('.approve') as HTMLButtonElement).click();
      await f.whenStable();
      f.detectChanges();
      expect(el.querySelector('.foot .note')?.textContent).toContain('Waiting for a free slot');
    });

    it('a started ticket has no card', async () => {
      expect((await setup([], ticket({ state: 'in_progress', plan }))).el.querySelector('.sc')).toBeNull();
    });
  });
});
