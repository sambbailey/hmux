import { signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi, TicketDto } from '../api.service';
import { LinkedService } from '../linked.service';
import { TicketMoveService } from '../link/ticket-move.service';
import { WorkspaceStore } from '../workspace-store';
import { BoardService } from './board.service';
import { FarBoardService } from './far-board.service';
import { RunsOnComponent } from './runs-on.component';
import { TicketEditorService } from './ticket-editor.service';

const ticket = (id: number, over: Partial<TicketDto> = {}) => ({ id, title: `Ticket ${id}`, state: 'backlog', ...over }) as TicketDto;
const link = { remoteName: 'devbox', remoteWorkspaceId: 'r1' };

interface Opts {
  ws?: string;
  ticket?: TicketDto | null;
  others?: TicketDto[];
  linked?: boolean;
  blocked?: '' | 'offline' | 'older';
  files?: number;
  planner?: string | null;
  fail?: string;
}

async function setup(o: Opts = {}) {
  const ws = o.ws ?? 'w1';
  const t = o.ticket === undefined ? ticket(4) : o.ticket;
  const board = signal({ tickets: [...(t ? [t] : []), ...(o.others ?? [])] });
  const moves = {
    blocked: () => signal(o.blocked ?? ''),
    move: vi.fn(async (_from: string, _id: number, to: string) => {
      if (o.fail) throw new Error(o.fail);
      return { workspaceId: to, id: 1004 };
    }),
    keep: vi.fn(async () => {}),
  };
  const made = { id: null as number | null };
  const workspaces = signal([{ id: 'w1', link: o.linked === false ? undefined : link, agents: [] } as Record<string, unknown>]);
  const editor = {
    session: vi.fn(() => ({ flush: async () => made.id, id: () => made.id, state: () => 'saved', error: () => '' })),
    carryBlank: vi.fn(async () => {}),
    carryMessage: vi.fn(async () => {}),
    moved: signal<unknown>(null),
  };
  TestBed.configureTestingModule({
    providers: [
      { provide: HmuxApi, useValue: { gitStatus: vi.fn(async () => ({ files: Array.from({ length: o.files ?? 0 }) })) } },
      { provide: WorkspaceStore, useValue: { workspaces } },
      { provide: LinkedService, useValue: { homeOf: (id: string) => (id === 'r1' && o.linked !== false ? 'w1' : id) } },
      { provide: TicketMoveService, useValue: moves },
      { provide: TicketEditorService, useValue: editor },
      { provide: BoardService, useValue: { loadedFor: () => ws, board } },
      { provide: FarBoardService, useValue: { twin: () => null, board: () => null } },
    ],
  });
  const f = TestBed.createComponent(RunsOnComponent);
  f.componentRef.setInput('workspaceId', ws);
  f.componentRef.setInput('ticketId', t?.id ?? null);
  f.componentRef.setInput('ticket', t);
  f.componentRef.setInput('planner', o.planner ?? null);
  const settle = async () => {
    f.detectChanges();
    await new Promise((r) => setTimeout(r));
    f.detectChanges();
  };
  await settle();
  const el = f.nativeElement as HTMLElement;
  const seg = () => [...el.querySelectorAll<HTMLButtonElement>('.hmx-seg button')];
  const text = (sel: string) => el.querySelector(sel)?.textContent?.trim() ?? '';
  const press = async (i: number) => {
    seg()[i].click();
    await settle();
  };
  return { f, el, seg, text, press, moves, editor, settle, workspaces };
}

describe('RunsOnComponent', () => {
  it('shows nothing for a workspace that is not linked', async () => {
    const { el } = await setup({ linked: false });
    expect(el.textContent?.trim()).toBe('');
    expect(el.hidden).toBe(true);
  });

  it('offers both machines, the ticket’s own pressed', async () => {
    const { seg } = await setup();
    expect(seg().map((b) => [b.textContent!.trim(), b.getAttribute('aria-pressed')])).toEqual([['This Mac', 'true'], ['devbox', 'false']]);
  });

  it('says what stays behind for a ticket on the remote', async () => {
    const note = 'Keeps going when your Mac is closed. Uses your last commit';
    expect((await setup({ ws: 'r1', files: 2 })).text('.note')).toBe(`${note}; 2 uncommitted files stay here.`);
    TestBed.resetTestingModule();
    expect((await setup({ ws: 'r1', files: 1 })).text('.note')).toBe(`${note}; 1 uncommitted file stays here.`);
    TestBed.resetTestingModule();
    expect((await setup({ ws: 'r1' })).text('.note')).toBe(`${note}.`);
  });

  it('cannot move to a remote that is offline or older', async () => {
    const off = await setup({ blocked: 'offline' });
    expect([off.text('.note'), off.seg()[1].disabled]).toEqual(['devbox is offline.', true]);
    TestBed.resetTestingModule();
    const old = await setup({ blocked: 'older' });
    expect([old.text('.note'), old.seg()[1].disabled]).toEqual(['Update hmux on devbox to move tickets.', true]);
  });

  it('a started ticket and a sub-task only say where they are', async () => {
    const started = await setup({ ws: 'r1', ticket: ticket(4, { state: 'review' }) });
    expect([started.seg().length, started.text('.where'), started.text('.note')]).toEqual([0, 'devbox', '']);
    TestBed.resetTestingModule();
    const sub = await setup({ ticket: ticket(5, { parentId: 4 }) });
    expect([sub.seg().length, sub.text('.where'), sub.text('.note')]).toEqual([0, 'This Mac', 'Runs where its epic runs.']);
  });

  it('moves a plain ticket at once and says where it went', async () => {
    const { press, moves, editor } = await setup();
    await press(1);
    expect(moves.move).toHaveBeenCalledWith('w1', 4, 'r1');
    expect(editor.moved()).toEqual({ from: { ws: 'w1', id: 4 }, to: { ws: 'r1', id: 1004 } });
    expect(editor.carryMessage).toHaveBeenCalledWith({ ws: 'w1', id: 4 }, { ws: 'r1', id: 1004 }, null);
  });

  it('opens the moved ticket even when the message can’t follow', async () => {
    const { press, editor, text } = await setup();
    editor.carryMessage.mockRejectedValueOnce(new Error('gone'));
    await press(1);
    expect(editor.moved()).toEqual({ from: { ws: 'w1', id: 4 }, to: { ws: 'r1', id: 1004 } });
    expect(text('[role="alert"]')).toBe('gone');
  });

  it('asks first when a planning chat or a tie is lost', async () => {
    const { press, moves, el, settle } = await setup({
      planner: 'p1',
      ticket: ticket(4, { startsAfter: 2 }),
      others: [ticket(2), ticket(6, { startsAfter: 4 }), ticket(7, { startsAfter: 4 })],
    });
    await press(1);
    expect(moves.move).not.toHaveBeenCalled();
    const dialog = el.querySelector('hmx-confirm-dialog')!;
    expect(dialog.querySelector('h2')!.textContent).toBe('Move T-4 to devbox?');
    expect(dialog.querySelector('.body')!.textContent!.trim()).toBe(
      'It gets a new number there. Its planning chat is closed. It waits for T-2 and becomes a draft. T-6 and T-7 wait for it and become drafts.',
    );
    dialog.querySelectorAll<HTMLButtonElement>('.btn')[1].click();
    await settle();
    expect(moves.move).toHaveBeenCalledWith('w1', 4, 'r1');
  });

  it('shows why a move failed', async () => {
    const { press, text, editor } = await setup({ fail: 'Claude is planning it' });
    await press(1);
    expect(text('[role="alert"]')).toBe('Claude is planning it');
    expect(editor.moved()).toBeNull();
  });

  it('a ticket on its way can be kept here while the remote is away', async () => {
    const t = ticket(4, { moving: { machine: 'devbox', out: true } });
    const { seg, text, el, moves, settle } = await setup({ ticket: t, blocked: 'offline' });
    expect(seg().map((b) => b.disabled)).toEqual([true, true]);
    expect(text('.note')).toBe('Moving to devbox. It finishes when devbox is back.');
    el.querySelector<HTMLButtonElement>('.hmx-gbtn')!.click();
    await settle();
    expect(moves.keep).toHaveBeenCalledWith('w1', 4);
    TestBed.resetTestingModule();
    const on = await setup({ ticket: t });
    expect(on.el.querySelector('.hmx-gbtn')).toBeNull();
    TestBed.resetTestingModule();
    const coming = await setup({ ticket: ticket(4, { moving: { machine: 'devbox', out: false } }) });
    expect(coming.text('.note')).toBe('Arriving from devbox.');
  });

  it('says an unlink stopped the move, after the link has gone', async () => {
    const { el, seg, text, moves, settle, workspaces } = await setup();
    let fail!: (e: Error) => void;
    moves.move.mockImplementationOnce(() => new Promise((_, reject) => (fail = reject)));
    seg()[1].click();
    await settle();
    workspaces.set([{ id: 'w1', agents: [] }]);
    await settle();
    fail(new Error('Unlinked while moving. The ticket stays on this Mac.'));
    await settle();
    expect(text('[role="alert"]')).toBe('Unlinked while moving. The ticket stays on this Mac.');
    expect(el.hidden).toBe(false);
    expect(seg().length).toBe(0);
    expect(el.textContent).not.toContain('Runs on');
  });

  for (const change of ['ticket', 'workspace'] as const) {
    it(`a failure shown after an unlink clears when the ${change} changes`, async () => {
      const { f, el, text, press, workspaces, settle } = await setup({ fail: 'Unlinked while moving. The ticket stays on this Mac.' });
      await press(1);
      workspaces.set([{ id: 'w1', agents: [] }]);
      await settle();
      expect(text('[role="alert"]')).toBe('Unlinked while moving. The ticket stays on this Mac.');
      if (change === 'ticket') {
        f.componentRef.setInput('ticketId', 9);
        f.componentRef.setInput('ticket', ticket(9));
      } else f.componentRef.setInput('workspaceId', 'w2');
      await settle();
      expect(el.querySelector('[role="alert"]')).toBeNull();
      expect(el.hidden).toBe(true);
    });
  }

  it('with no ticket yet, takes the blank page across', async () => {
    const { press, moves, editor } = await setup({ ticket: null });
    await press(1);
    expect(moves.move).not.toHaveBeenCalled();
    expect(editor.carryBlank).toHaveBeenCalledWith('w1', 'r1');
    expect(editor.moved()).toEqual({ from: { ws: 'w1', id: 0 }, to: { ws: 'r1', id: 0 } });
  });
});
